// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Interface state, and how input and relay events change it.

use super::config_form::{ConfigForm, Request};
use super::log::{LogBuffer, LogPanel};
use super::monitor::Monitor;
use super::theme::Theme;
use crate::controller::RelayController;
use crate::form;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Configuration,
    Monitoring,
    Preferences,
}

const TABS: [(Tab, &str); 3] = [
    (Tab::Configuration, " F1 Configuration "),
    (Tab::Monitoring, " F2 Monitoring "),
    (Tab::Preferences, " F3 Preferences "),
];

/// What a mouse click on a part of the screen does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Show(Tab),
    StartStop,
    DismissStatus,
    SetDark(bool),
    SavePrefs,
}

/// A yes/no question, and what to do on yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Quit,
    Save,
    Start,
    /// Save the converted form of an old file.
    Convert,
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
    tab: Tab,
    form: ConfigForm,
    prefs: Prefs,
    theme: Theme,
    monitor: Monitor,
    log: LogPanel,
    log_view: LogView,
    status: Option<Status>,
    confirm: Option<(Confirm, String)>,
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
        let mut problems = Vec::new();
        let prefs = Prefs::load(&prefs_path(&controller)).unwrap_or_else(|e| {
            problems.push(e);
            Prefs::default()
        });
        let old = controller.load_old_config();
        let loaded = old.clone().unwrap_or_else(|| controller.load_config());
        let config = loaded.unwrap_or_else(|e| {
            problems.push(e);
            form::default_config()
        });
        let confirm = match old {
            Some(Ok(_)) => controller.warning_on_save(),
            _ => None,
        };
        let status = (!problems.is_empty()).then(|| Status {
            text: problems.join("; "),
            is_error: true,
        });
        Self {
            controller,
            runtime,
            events,
            phase: Phase::Stopped,
            run_count: 0,
            run_id: String::new(),
            tab: Tab::Configuration,
            form: ConfigForm::new(config),
            theme: Theme::new(prefs.dark_mode),
            prefs,
            monitor: Monitor::new(),
            log: LogPanel::new(logs),
            log_view: LogView::Panel,
            status,
            confirm: confirm.map(|question| (Confirm::Convert, question)),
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
            Phase::Stopped => self.start(false),
            Phase::Running => self.stop(),
            Phase::Stopping => {}
        }
    }

    /// Start with what the form shows, saving it first if it was changed.
    fn start(&mut self, confirmed: bool) {
        if self.controller.load_old_config().is_some() {
            if !confirmed && self.needs_confirming(Confirm::Start) {
                return;
            }
        } else if !self.form.is_dirty() {
            // Pick up edits made to the file in the meantime.
            match self.controller.load_config() {
                Ok(config) => self.form.load(config),
                Err(e) => return self.error(e),
            }
        } else if !confirmed && self.needs_confirming(Confirm::Start) {
            return;
        }
        let config = match self.form.finish() {
            Ok(config) => config,
            Err(e) => return self.reject_form(e),
        };
        self.run_count += 1;
        let run_id = self.run_count.to_string();
        let exited_id = run_id.clone();
        let events = self.events.clone();
        let on_exit = move |error| {
            let _ = events.send(Event::RelayExited {
                run_id: exited_id,
                error,
            });
        };
        match self
            .controller
            .start(&self.runtime, config, run_id.clone(), on_exit)
        {
            Ok(()) => {
                self.form.mark_saved();
                self.run_id = run_id;
                self.phase = Phase::Running;
                self.info("Relay started.");
            }
            Err(e) => self.error(e),
        }
    }

    fn save(&mut self, confirmed: bool) {
        if self.phase != Phase::Stopped {
            return self.error("Stop the relay before saving the configuration.");
        }
        let config = match self.form.finish() {
            Ok(config) => config,
            Err(e) => return self.reject_form(e),
        };
        if !confirmed && self.needs_confirming(Confirm::Save) {
            return;
        }
        match self.controller.save_config(&config) {
            Ok(()) => {
                self.form.mark_saved();
                self.info("Configuration saved.");
            }
            Err(e) => self.error(e),
        }
    }

    fn reject_form(&mut self, problem: String) {
        self.tab = Tab::Configuration;
        self.error(problem);
    }

    /// Ask first if saving would convert or destroy something in the file.
    fn needs_confirming(&mut self, then: Confirm) -> bool {
        match self.controller.warning_on_save() {
            Some(question) => {
                self.confirm = Some((then, question));
                true
            }
            None => false,
        }
    }

    fn save_prefs(&mut self) {
        match self.prefs.save(&prefs_path(&self.controller)) {
            Ok(()) => self.info("Preferences saved."),
            Err(e) => self.error(e),
        }
    }

    fn set_dark(&mut self, dark: bool) {
        self.prefs.dark_mode = dark;
        self.theme = Theme::new(dark);
    }

    fn show(&mut self, tab: Tab) {
        self.tab = tab;
        if tab == Tab::Configuration && !self.form.is_dirty() {
            // A running relay reloads the file when it changes; keep up.
            if let Ok(config) = self.controller.load_config() {
                self.form.load(config);
            }
        }
    }

    /// Switch to the next or previous tab, wrapping around.
    fn step_tab(&mut self, by: usize) {
        let at = TABS.iter().position(|(t, _)| *t == self.tab).unwrap_or(0);
        self.show(TABS[(at + by) % TABS.len()].0);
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
        let question = match (self.phase == Phase::Running, self.form.is_dirty()) {
            (true, true) => "Stop the relay and quit without saving your changes? y/n",
            (true, false) => "The relay is running. Stop it and quit? y/n",
            (false, true) => "Quit without saving your changes? y/n",
            (false, false) => return self.quit(),
        };
        self.confirm = Some((Confirm::Quit, question.into()));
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
            Input::Paste(text) if self.form_has_input() => self.form.on_paste(&text),
            _ => {}
        }
    }

    /// Whether keys and clicks currently reach the form.
    fn form_has_input(&self) -> bool {
        self.tab == Tab::Configuration && self.confirm.is_none() && !self.quitting
    }

    fn on_form_request(&mut self, request: Option<Request>) {
        if request == Some(Request::Save) {
            self.save(false);
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        let ctrl = |c| key.code == KeyCode::Char(c) && key.modifiers == KeyModifiers::CONTROL;
        if self.quitting {
            self.quit_now |= ctrl('c');
            return;
        }
        if let Some((action, _)) = self.confirm.take() {
            if matches!(key.code, KeyCode::Char('y' | 'Y')) {
                match action {
                    Confirm::Quit => self.quit(),
                    Confirm::Save | Confirm::Convert => self.save(true),
                    Confirm::Start => self.start(true),
                }
            } else if action == Confirm::Convert {
                self.info("Not converted. The form shows its settings; saving will convert it.");
            }
            return;
        }
        // These work everywhere, also while typing in the form.
        match key.code {
            _ if ctrl('c') || ctrl('q') => return self.ask_to_quit(),
            _ if ctrl('s') && self.tab == Tab::Preferences => return self.save_prefs(),
            _ if ctrl('s') => return self.save(false),
            _ if ctrl('r') => return self.start_stop(),
            _ if ctrl('n') => return self.step_tab(1),
            _ if ctrl('p') => return self.step_tab(TABS.len() - 1),
            KeyCode::F(5) => return self.start_stop(),
            KeyCode::F(n @ 1..=3) => return self.show(TABS[usize::from(n) - 1].0),
            KeyCode::Esc if !self.form.has_popup() => {
                self.status = None;
                return;
            }
            _ => {}
        }
        match self.tab {
            Tab::Configuration => {
                let request = self.form.on_key(key);
                self.on_form_request(request);
            }
            Tab::Monitoring => self.on_monitoring_key(key.code),
            Tab::Preferences => match key.code {
                KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right => {
                    self.set_dark(!self.prefs.dark_mode);
                }
                KeyCode::Enter => self.save_prefs(),
                _ => self.on_letter(key.code),
            },
        }
    }

    /// Single-letter shortcuts, for tabs without text fields.
    fn on_letter(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('s') => self.start_stop(),
            KeyCode::Char('q') => self.ask_to_quit(),
            _ => {}
        }
    }

    fn on_monitoring_key(&mut self, code: KeyCode) {
        match code {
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
            _ => self.on_letter(code),
        }
    }

    fn on_click(&mut self, at: Position) {
        if self.quitting || self.confirm.is_some() {
            return;
        }
        let hit = self.clickable.iter().find(|(area, _)| area.contains(at));
        match hit.map(|(_, action)| *action) {
            Some(Action::Show(tab)) => self.show(tab),
            Some(Action::StartStop) => self.start_stop(),
            Some(Action::DismissStatus) => self.status = None,
            Some(Action::SetDark(dark)) => self.set_dark(dark),
            Some(Action::SavePrefs) => self.save_prefs(),
            None if self.tab == Tab::Configuration => {
                let request = self.form.on_click(at);
                self.on_form_request(request);
            }
            None => {}
        }
    }

    fn scroll(&mut self, by: isize) {
        match self.tab {
            Tab::Configuration => self.form.scroll(by),
            Tab::Monitoring if self.log_view == LogView::Full => self.log.scroll(by),
            Tab::Monitoring => self.monitor.scroll(by),
            Tab::Preferences => {}
        }
    }

    // ── Drawing ────────────────────────────────────────────────────

    pub fn draw(&mut self, frame: &mut Frame) {
        self.clickable.clear();
        let theme = self.theme;
        frame.render_widget(Block::new().style(theme.base), frame.area());
        let [header, body, status, hints] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        self.draw_header(frame, header);
        match self.tab {
            Tab::Configuration => self.form.draw(frame, body, &theme),
            Tab::Monitoring => self.draw_monitoring(frame, body),
            Tab::Preferences => self.draw_preferences(frame, body),
        }
        self.draw_status(frame, status);
        let hints_text = match self.tab {
            Tab::Configuration => {
                " ↑↓ move   ←→ change   Enter list/open   ^S save   ^R start/stop   ^N next tab   ^Q quit"
            }
            Tab::Monitoring => {
                " s start/stop   +/- refresh rate   ↑↓ scroll   l log   ^N next tab   q quit"
            }
            Tab::Preferences => " Space change theme   Enter save   ^N next tab   q quit",
        };
        frame.render_widget(Paragraph::new(hints_text).style(theme.muted), hints);
    }

    fn draw_header(&mut self, frame: &mut Frame, area: Rect) {
        let theme = self.theme;
        let (state, style, button) = match self.phase {
            Phase::Stopped => ("● Stopped", theme.muted, "[ Start ]"),
            Phase::Running => ("● Running", theme.good, "[ Stop ]"),
            Phase::Stopping => ("● Stopping", theme.warn, "[ ... ]"),
        };
        let [top, path, tabs] = Layout::vertical([Constraint::Length(1); 3]).areas(area);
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

        // The marker has its own space, so a long path cannot hide it.
        let marker = if self.form.is_dirty() {
            "(unsaved changes) "
        } else {
            ""
        };
        let [path, marker_area] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(marker.len() as u16)])
                .areas(path);
        let config_path = format!(" Config: {}", self.controller.config_path().display());
        frame.render_widget(Span::styled(config_path, theme.muted), path);
        frame.render_widget(Span::styled(marker, theme.warn), marker_area);

        let mut x = tabs.x + 1;
        for (tab, title) in TABS {
            let width = title.len() as u16;
            let title_area = Rect::new(x, tabs.y, width, 1).intersection(tabs);
            let style = if tab == self.tab {
                theme.selected
            } else {
                theme.muted
            };
            frame.render_widget(Span::styled(title, style), title_area);
            self.clickable.push((title_area, Action::Show(tab)));
            x += width + 1;
        }
    }

    fn draw_preferences(&mut self, frame: &mut Frame, area: Rect) {
        let theme = self.theme;
        let style = |on: bool| if on { theme.selected } else { theme.muted };
        let line = |y: u16, x: u16, width: u16| {
            Rect::new(area.x + x, area.y + y, width, 1).intersection(area)
        };
        let dark = self.prefs.dark_mode;
        frame.render_widget(Span::styled("Appearance", theme.accent), line(0, 0, 10));
        frame.render_widget(Span::styled("Theme", theme.muted), line(1, 4, 5));
        for (area, text, style, action) in [
            (
                line(1, 14, 7),
                " Light ",
                style(!dark),
                Action::SetDark(false),
            ),
            (line(1, 22, 6), " Dark ", style(dark), Action::SetDark(true)),
            (
                line(3, 4, 20),
                "[ Save preferences ]",
                theme.accent,
                Action::SavePrefs,
            ),
        ] {
            frame.render_widget(Span::styled(text, style), area);
            self.clickable.push((area, action));
        }
    }

    fn draw_monitoring(&mut self, frame: &mut Frame, area: Rect) {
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
        if let Some((_, question)) = &self.confirm {
            let text = format!(" {question} ");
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

fn prefs_path(controller: &RelayController) -> String {
    let path = controller.config_path().with_file_name("preferences.toml");
    path.to_string_lossy().into_owned()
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
            let mut config = form::default_config();
            config.routes[0].source.address = "127.0.0.1:0".into();
            let mut harness = Self::with_file(label, &crate::config::to_toml_string(&config));
            harness.app.show(Tab::Monitoring);
            harness
        }

        fn with_file(label: &str, text: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("nexthop-tui-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("nexthop.toml"), text).unwrap();
            let controller = RelayController::new(dir.join("nexthop.toml"));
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

        fn ctrl(&mut self, c: char) {
            let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
            self.app.on_input(Input::Key(key));
        }

        fn saved_text(&self) -> String {
            std::fs::read_to_string(self.dir.join("nexthop.toml")).unwrap()
        }

        /// Type into the source's name field, a visible unsaved change.
        fn rename_source(&mut self, text: &str) {
            self.app.show(Tab::Configuration);
            for _ in 0..5 {
                self.key(KeyCode::Down);
            }
            for c in text.chars() {
                self.key(KeyCode::Char(c));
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

    const OLD_FILE: &str = "# mine\n[general]\n[source]\nname = \"old\"\n\
        protocol = \"udp\"\nmode = \"server\"\naddress = \"127.0.0.1:0\"\n\
        [[destinations]]\nprotocol = \"udp\"\nmode = \"client\"\n\
        address = \"127.0.0.1:9\"\n";

    #[test]
    fn offers_to_convert_an_old_file() {
        let mut h = Harness::with_file("convert", OLD_FILE);
        let screen = h.screen(100, 40);
        assert!(screen.contains("Convert this old file (y/n)?"), "{screen}");
        assert!(screen.contains("nexthop.toml.bak"), "{screen}");
        h.key(KeyCode::Char('y'));
        assert!(h.screen(100, 40).contains("Configuration saved."));
        assert!(h.saved_text().contains("[routes.source]\nname = \"old\""));
        let backup = std::fs::read_to_string(h.dir.join("nexthop.toml.bak")).unwrap();
        assert_eq!(backup, OLD_FILE);
    }

    #[test]
    fn an_old_file_is_not_touched_without_a_yes() {
        let mut h = Harness::with_file("keep-old", OLD_FILE);
        h.key(KeyCode::Char('n'));
        assert!(h.screen(100, 40).contains("Not converted."));
        // Starting asks again, and starts once agreed.
        h.key(KeyCode::F(5));
        assert_eq!(h.app.phase, Phase::Stopped);
        assert_eq!(h.saved_text(), OLD_FILE);
        h.key(KeyCode::Char('y'));
        assert_eq!(h.app.phase, Phase::Running);
        assert!(h.saved_text().contains("[[routes]]"));
        assert!(h.dir.join("nexthop.toml.bak").exists());
        h.key(KeyCode::F(5));
        h.wait_for_exit();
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
        config.routes[0].source.protocol = Protocol::Tcp;
        config.routes[0].source.address = taken.local_addr().unwrap().to_string();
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
        for (action, check) in [
            (Action::Show(Tab::Preferences), Tab::Preferences),
            (Action::StartStop, Tab::Preferences),
        ] {
            let hit = h.app.clickable.iter().find(|(_, a)| *a == action);
            let at = hit.unwrap().0.as_position();
            h.app.on_click(at);
            assert_eq!(h.app.tab, check);
        }
        assert_eq!(h.app.phase, Phase::Running);
    }

    #[test]
    fn draws_at_any_size() {
        let mut h = Harness::new("sizes");
        h.key(KeyCode::Char('s'));
        for _log_view in 0..3 {
            for (w, height) in [(1, 1), (10, 5), (40, 12), (80, 24), (250, 80)] {
                for (tab, _) in TABS {
                    h.app.show(tab);
                    h.screen(w, height);
                }
            }
            h.app.show(Tab::Monitoring);
            h.key(KeyCode::Char('l'));
        }
    }

    #[test]
    fn letters_typed_in_the_form_are_not_shortcuts() {
        let mut h = Harness::new("typing");
        h.rename_source("sql q");
        assert_eq!(h.app.phase, Phase::Stopped);
        assert!(h.app.confirm.is_none() && !h.app.finished());
        assert!(h.screen(110, 40).contains("(unsaved changes)"));
        h.ctrl('s');
        assert!(h.saved_text().contains("name = \"sql q\""));
        assert!(!h.app.form.is_dirty());
        assert!(h.screen(110, 40).contains("Configuration saved."));
    }

    #[test]
    fn a_long_config_path_does_not_hide_unsaved_changes() {
        let mut h = Harness::new(&"long".repeat(30));
        assert!(!h.screen(80, 24).contains("unsaved"));
        h.rename_source("x");
        assert!(h.screen(80, 24).contains("(unsaved changes)"));
    }

    #[test]
    fn saving_over_comments_asks_first() {
        let mut h = Harness::new("comments");
        let text = format!("# mine\n{}", h.saved_text());
        std::fs::write(h.dir.join("nexthop.toml"), &text).unwrap();
        h.rename_source("x");
        h.ctrl('s');
        assert!(h.screen(110, 40).contains("comments in the config file"));
        h.key(KeyCode::Char('n'));
        assert_eq!(h.saved_text(), text);
        h.ctrl('r');
        assert_eq!(h.app.phase, Phase::Stopped);
        h.key(KeyCode::Char('y'));
        assert_eq!(h.app.phase, Phase::Running);
        assert!(h.saved_text().contains("name = \"x\""));
    }

    #[test]
    fn saving_is_refused_while_running() {
        let mut h = Harness::new("saverunning");
        let before = h.saved_text();
        h.key(KeyCode::Char('s'));
        h.rename_source("x");
        h.ctrl('s');
        assert!(h.screen(110, 40).contains("Stop the relay before saving"));
        assert_eq!(h.saved_text(), before);
    }

    #[test]
    fn an_invalid_form_is_not_started() {
        let mut h = Harness::new("invalidform");
        h.app.show(Tab::Configuration);
        for _ in 0..4 {
            h.key(KeyCode::Down);
        }
        h.key(KeyCode::Char('x'));
        h.app.show(Tab::Monitoring);
        h.key(KeyCode::Char('s'));
        assert_eq!(h.app.phase, Phase::Stopped);
        assert_eq!(h.app.tab, Tab::Configuration);
        assert!(h.screen(110, 40).contains("Port: must be a port"));
    }

    #[test]
    fn quitting_with_unsaved_changes_asks_first() {
        let mut h = Harness::new("quitdirty");
        h.rename_source("x");
        h.ctrl('q');
        assert!(!h.app.finished());
        assert!(h.screen(110, 40).contains("without saving"));
        h.key(KeyCode::Char('y'));
        assert!(h.app.finished());
    }

    #[test]
    fn edits_to_the_file_show_up_in_an_unchanged_form() {
        let mut h = Harness::new("external");
        let text = h.saved_text().replace("5001", "5999");
        std::fs::write(h.dir.join("nexthop.toml"), text).unwrap();
        h.app.show(Tab::Configuration);
        assert!(h.screen(110, 60).contains("5999"));
    }

    #[test]
    fn preferences_apply_at_once_and_are_saved_on_request() {
        let mut h = Harness::new("prefs");
        let path = h.dir.join("preferences.toml");
        h.key(KeyCode::F(3));
        h.key(KeyCode::Char(' '));
        assert_eq!(h.app.theme.base, Theme::new(false).base);
        assert!(!path.exists());
        h.key(KeyCode::Enter);
        assert!(!Prefs::load(path.to_str().unwrap()).unwrap().dark_mode);
        assert!(h.screen(80, 24).contains("Preferences saved."));
        h.ctrl('n');
        assert_eq!(h.app.tab, Tab::Configuration);
        h.ctrl('p');
        assert_eq!(h.app.tab, Tab::Preferences);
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
