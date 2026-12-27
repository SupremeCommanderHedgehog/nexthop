// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Interface state, and how input and relay events change it.

use super::log::{LogBuffer, LogPanel};
use super::monitor::Monitor;
use super::theme::Theme;
use crate::controller::RelayController;
use crate::prefs::Prefs;
use ratatui::crossterm::event::{
    Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::sync::mpsc::Sender;
use std::time::Duration;
use tokio::runtime::Handle;

/// Something that happened outside the interface.
pub enum Event {
    /// A run ended, with a message if it was not asked to.
    RelayExited {
        run_id: String,
        error: Option<String>,
    },
    /// The process was asked to terminate.
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Stopped,
    Running,
    /// Asked to stop, still finishing. Starting again has to wait, or the
    /// new run could find its ports still taken.
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogView {
    Panel,
    Full,
    Hidden,
}

/// What a mouse click on a part of the screen does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    StartStop,
    DismissStatus,
}

struct Status {
    text: String,
    is_error: bool,
}

pub struct App {
    controller: RelayController,
    runtime: Handle,
    events: Sender<Event>,
    phase: Phase,
    run_count: u64,
    run_id: String,
    theme: Theme,
    monitor: Monitor,
    log: LogPanel,
    log_view: LogView,
    status: Option<Status>,
    confirming_quit: bool,
    quitting: bool,
    /// Skip the wait for a running relay to finish.
    quit_now: bool,
    /// Clickable areas of the last drawn frame.
    clickable: Vec<(Rect, Action)>,
}

impl App {
    pub fn new(
        controller: RelayController,
        runtime: Handle,
        events: Sender<Event>,
        logs: LogBuffer,
    ) -> Self {
        let prefs_path = controller.config_path().with_file_name("preferences.toml");
        let (prefs, status) = match Prefs::load(&prefs_path.to_string_lossy()) {
            Ok(prefs) => (prefs, None),
            Err(text) => (
                Prefs::default(),
                Some(Status {
                    text,
                    is_error: true,
                }),
            ),
        };
        Self {
            controller,
            runtime,
            events,
            phase: Phase::Stopped,
            run_count: 0,
            run_id: String::new(),
            theme: Theme::new(prefs.dark_mode),
            monitor: Monitor::new(),
            log: LogPanel::new(logs),
            log_view: LogView::Panel,
            status,
            confirming_quit: false,
            quitting: false,
            quit_now: false,
            clickable: Vec::new(),
        }
    }

    pub fn finished(&self) -> bool {
        self.quit_now || (self.quitting && self.phase == Phase::Stopped)
    }

    // ── Relay ──────────────────────────────────────────────────────

    fn start_stop(&mut self) {
        match self.phase {
            Phase::Stopped => self.start(),
            Phase::Running => self.stop(),
            Phase::Stopping => {}
        }
    }

    fn start(&mut self) {
        self.run_count += 1;
        let run_id = self.run_count.to_string();
        let events = self.events.clone();
        let exited_id = run_id.clone();
        let result = self.controller.load_config().and_then(|config| {
            self.controller
                .start(&self.runtime, config, run_id.clone(), move |error| {
                    let _ = events.send(Event::RelayExited {
                        run_id: exited_id,
                        error,
                    });
                })
        });
        match result {
            Ok(()) => {
                self.run_id = run_id;
                self.phase = Phase::Running;
                self.info("Relay started.");
            }
            Err(e) => self.error(e),
        }
    }

    fn stop(&mut self) {
        self.controller.stop();
        self.phase = Phase::Stopping;
        self.monitor.clear();
        self.info("Stopping the relay...");
    }

    pub fn on_event(&mut self, event: Event) {
        match event {
            Event::RelayExited { run_id, error } if run_id == self.run_id => {
                let expected = self.phase == Phase::Stopping;
                self.phase = Phase::Stopped;
                self.monitor.clear();
                match error {
                    Some(e) => self.error(format!("Relay stopped unexpectedly: {e}")),
                    None if expected => self.info("Relay stopped."),
                    None => self.info("Relay stopped: the source closed."),
                }
            }
            Event::RelayExited { .. } => {}
            Event::Quit => self.quit(),
        }
    }

    /// Read new statistics if they are due.
    pub fn refresh(&mut self) {
        if self.phase == Phase::Running && self.monitor.due_in().is_zero() {
            self.monitor.update(self.controller.stats().ok());
        }
    }

    pub fn next_refresh(&self) -> Duration {
        match self.phase {
            Phase::Running => self.monitor.due_in(),
            _ => Duration::MAX,
        }
    }

    /// Leave, stopping the relay first.
    fn quit(&mut self) {
        self.quitting = true;
        if self.phase == Phase::Running {
            self.stop();
        }
    }

    fn ask_to_quit(&mut self) {
        if self.phase == Phase::Running {
            self.confirming_quit = true;
        } else {
            self.quit();
        }
    }

    fn info(&mut self, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            is_error: false,
        });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            is_error: true,
        });
    }

    // ── Input ──────────────────────────────────────────────────────

    pub fn on_input(&mut self, input: Input) {
        match input {
            // Windows also reports key releases.
            Input::Key(key) if key.kind != KeyEventKind::Release => self.on_key(key),
            Input::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    self.on_click(Position::new(mouse.column, mouse.row));
                }
                MouseEventKind::ScrollUp => self.scroll(-1),
                MouseEventKind::ScrollDown => self.scroll(1),
                _ => {}
            },
            _ => {}
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        let ctrl_c = key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL;
        if self.quitting {
            self.quit_now |= ctrl_c;
            return;
        }
        if self.confirming_quit {
            self.confirming_quit = false;
            if ctrl_c || matches!(key.code, KeyCode::Char('y') | KeyCode::Enter) {
                self.quit();
            }
            return;
        }
        match key.code {
            _ if ctrl_c => self.ask_to_quit(),
            KeyCode::Char('q') => self.ask_to_quit(),
            KeyCode::Char('s') => self.start_stop(),
            KeyCode::Char('l') => {
                self.log_view = match self.log_view {
                    LogView::Panel => LogView::Full,
                    LogView::Full => LogView::Hidden,
                    LogView::Hidden => LogView::Panel,
                }
            }
            KeyCode::Char('+' | '=') => self.monitor.adjust_interval(true),
            KeyCode::Char('-') => self.monitor.adjust_interval(false),
            KeyCode::Up => self.scroll(-1),
            KeyCode::Down => self.scroll(1),
            KeyCode::PageUp => self.scroll(-10),
            KeyCode::PageDown => self.scroll(10),
            KeyCode::Esc => self.status = None,
            _ => {}
        }
    }

    fn on_click(&mut self, at: Position) {
        if self.quitting || self.confirming_quit {
            return;
        }
        let hit = self.clickable.iter().find(|(area, _)| area.contains(at));
        match hit.map(|(_, action)| *action) {
            Some(Action::StartStop) => self.start_stop(),
            Some(Action::DismissStatus) => self.status = None,
            None => {}
        }
    }

    fn scroll(&mut self, by: isize) {
        if self.log_view == LogView::Full {
            self.log.scroll(by);
        } else {
            self.monitor.scroll(by);
        }
    }

    // ── Drawing ────────────────────────────────────────────────────

    pub fn draw(&mut self, frame: &mut Frame) {
        self.clickable.clear();
        let theme = self.theme;
        frame.render_widget(Block::new().style(theme.base), frame.area());
        let [header, body, status, hints] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        self.draw_header(frame, header);
        self.draw_body(frame, body);
        self.draw_status(frame, status);
        let hints_text =
            " s start/stop   +/- refresh rate   ↑↓ scroll   l log   Esc dismiss   q quit";
        frame.render_widget(Paragraph::new(hints_text).style(theme.muted), hints);
    }

    fn draw_header(&mut self, frame: &mut Frame, area: Rect) {
        let theme = self.theme;
        let (state, style, button) = match self.phase {
            Phase::Stopped => ("● Stopped", theme.muted, "[ Start ]"),
            Phase::Running => ("● Running", theme.good, "[ Stop ]"),
            Phase::Stopping => ("● Stopping", theme.warn, "[ ... ]"),
        };
        let [top, path] = Layout::vertical([Constraint::Length(1); 2]).areas(area);
        let [name, state_area, button_area] = Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(12),
            Constraint::Length(button.len() as u16 + 1),
        ])
        .areas(top);
        let name_line = Line::from(vec![
            Span::styled(" nexthop ", theme.accent),
            Span::styled(env!("CARGO_PKG_VERSION"), theme.muted),
        ]);
        frame.render_widget(name_line, name);
        frame.render_widget(Span::styled(state, style), state_area);
        frame.render_widget(Span::styled(button, theme.accent), button_area);
        self.clickable.push((button_area, Action::StartStop));

        let config_path = format!(" Config: {}", self.controller.config_path().display());
        frame.render_widget(Span::styled(config_path, theme.muted), path);
    }

    fn draw_body(&mut self, frame: &mut Frame, area: Rect) {
        let theme = self.theme;
        let log_height = match self.log_view {
            LogView::Panel => Constraint::Length((area.height / 3).min(10)),
            LogView::Full => Constraint::Percentage(100),
            LogView::Hidden => Constraint::Length(0),
        };
        let [main, log] = Layout::vertical([Constraint::Min(0), log_height]).areas(area);
        if self.log_view != LogView::Hidden {
            self.log.draw(frame, log, &theme);
        }
        if self.log_view != LogView::Full {
            let title = format!(
                " Monitoring, every {:.1} s ",
                self.monitor.interval().as_secs_f32()
            );
            let block = Block::bordered().title(title).border_style(theme.muted);
            let inner = block.inner(main);
            frame.render_widget(block, main);
            let running = self.phase == Phase::Running;
            self.monitor.draw(frame, inner, &theme, running);
        }
    }

    fn draw_status(&mut self, frame: &mut Frame, area: Rect) {
        if self.confirming_quit {
            let text = " The relay is running. Stop it and quit? y/n";
            frame.render_widget(Span::styled(text, self.theme.selected), area);
        } else if let Some(status) = &self.status {
            let style = if status.is_error {
                self.theme.bad
            } else {
                self.theme.good
            };
            frame.render_widget(Span::styled(format!(" {}", status.text), style), area);
            self.clickable.push((area, Action::DismissStatus));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Protocol;
    use crate::form;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::path::PathBuf;
    use std::sync::mpsc::{channel, Receiver};
    use tokio::runtime::Runtime;

    /// An app on its own temp folder and runtime, drawn to a fake screen.
    struct Harness {
        app: App,
        events: Receiver<Event>,
        dir: PathBuf,
        _runtime: Runtime,
    }

    impl Harness {
        fn new(label: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("nexthop-tui-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let controller = RelayController::new(dir.join("nexthop.toml"));
            let mut config = form::default_config();
            config.source.address = "127.0.0.1:0".into();
            controller.save_config(&config).unwrap();
            let runtime = Runtime::new().unwrap();
            let (tx, events) = channel();
            let app = App::new(
                controller,
                runtime.handle().clone(),
                tx,
                LogBuffer::default(),
            );
            Self {
                app,
                events,
                dir,
                _runtime: runtime,
            }
        }

        fn key(&mut self, code: KeyCode) {
            self.app.on_input(Input::Key(code.into()));
        }

        fn wait_for_exit(&mut self) {
            let event = self
                .events
                .recv_timeout(Duration::from_secs(10))
                .expect("no event from the relay");
            self.app.on_event(event);
        }

        fn screen(&mut self, width: u16, height: u16) -> String {
            self.app.refresh();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| self.app.draw(f)).unwrap();
            terminal.backend().to_string()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn start_shows_stats_and_stop_waits_for_the_relay() {
        let mut h = Harness::new("startstop");
        let screen = h.screen(100, 40);
        assert!(screen.contains("● Stopped") && screen.contains("not running"));

        h.key(KeyCode::Char('s'));
        let screen = h.screen(100, 40);
        assert!(screen.contains("● Running"), "{screen}");
        assert!(
            screen.contains("source(") && screen.contains("dest("),
            "{screen}"
        );
        assert!(screen.contains("Uptime"), "{screen}");

        h.key(KeyCode::Char('s'));
        assert_eq!(h.app.phase, Phase::Stopping);
        h.key(KeyCode::Char('s')); // ignored until it has stopped
        assert_eq!(h.app.phase, Phase::Stopping);
        h.wait_for_exit();
        assert_eq!(h.app.phase, Phase::Stopped);
        assert!(h.screen(100, 40).contains("Relay stopped."));
    }

    #[test]
    fn failed_start_is_reported() {
        let mut h = Harness::new("failure");
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = form::default_config();
        config.source.protocol = Protocol::Tcp;
        config.source.address = taken.local_addr().unwrap().to_string();
        h.app.controller.save_config(&config).unwrap();
        h.key(KeyCode::Char('s'));
        h.wait_for_exit();
        assert_eq!(h.app.phase, Phase::Stopped);
        assert!(h.screen(120, 30).contains("Relay stopped unexpectedly"));
        h.key(KeyCode::Esc);
        assert!(!h.screen(120, 30).contains("unexpectedly"));
    }

    #[test]
    fn unreadable_config_is_reported() {
        let mut h = Harness::new("badconfig");
        std::fs::write(h.dir.join("nexthop.toml"), "not toml [").unwrap();
        h.key(KeyCode::Char('s'));
        assert_eq!(h.app.phase, Phase::Stopped);
        assert!(h.app.status.as_ref().unwrap().is_error);
    }

    #[test]
    fn quitting_while_running_asks_then_stops_the_relay() {
        let mut h = Harness::new("quit");
        h.key(KeyCode::Char('s'));
        h.key(KeyCode::Char('q'));
        assert!(h.screen(100, 30).contains("Stop it and quit?"));
        h.key(KeyCode::Char('n'));
        assert_eq!(h.app.phase, Phase::Running);

        h.key(KeyCode::Char('q'));
        h.key(KeyCode::Char('y'));
        assert!(!h.app.finished(), "must wait for the relay to stop");
        h.wait_for_exit();
        assert!(h.app.finished());
    }

    #[test]
    fn quitting_while_stopped_is_immediate() {
        let mut h = Harness::new("quitstopped");
        h.key(KeyCode::Char('q'));
        assert!(h.app.finished());
    }

    #[test]
    fn the_button_can_be_clicked() {
        let mut h = Harness::new("click");
        h.screen(100, 30);
        let (area, _) = h.app.clickable[0];
        h.app.on_click(area.as_position());
        assert_eq!(h.app.phase, Phase::Running);
    }

    #[test]
    fn draws_at_any_size() {
        let mut h = Harness::new("sizes");
        h.key(KeyCode::Char('s'));
        for _log_view in 0..3 {
            for (w, height) in [(1, 1), (10, 5), (40, 12), (80, 24), (250, 80)] {
                h.screen(w, height);
            }
            h.key(KeyCode::Char('l'));
        }
    }

    #[test]
    fn theme_comes_from_the_saved_preferences() {
        let mut h = Harness::new("theme");
        let path = h.dir.join("preferences.toml");
        Prefs { dark_mode: false }
            .save(path.to_str().unwrap())
            .unwrap();
        let app = App::new(
            RelayController::new(h.dir.join("nexthop.toml")),
            h.app.runtime.clone(),
            h.app.events.clone(),
            LogBuffer::default(),
        );
        assert_eq!(app.theme.base, Theme::new(false).base);
        h.key(KeyCode::Char('q'));
    }
}
