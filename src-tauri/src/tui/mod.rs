// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! The terminal interface, started with `--tui`.

mod app;
mod config_form;
mod log;
mod monitor;
mod paths;
mod theme;

use crate::controller::RelayController;
use app::{App, Event};
use log::LogBuffer;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::Terminal;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;
use tracing_subscriber::{layer::SubscriberExt, reload, util::SubscriberInitExt, EnvFilter};

/// Longest wait between checks for relay events and new log lines.
const TICK: Duration = Duration::from_millis(200);

/// Run the interface until the user quits; returns the exit code.
pub fn run(config: Option<PathBuf>) -> i32 {
    #[cfg(all(windows, not(debug_assertions), feature = "gui"))]
    open_console();

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!(
            "fatal: --tui needs an interactive terminal; use --no-gui to run the relay without one"
        );
        return 2;
    }
    match run_in_terminal(config.unwrap_or_else(paths::default_config)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("fatal: {e}");
            1
        }
    }
}

fn run_in_terminal(config_path: PathBuf) -> io::Result<()> {
    if let Some(dir) = config_path.parent() {
        std::fs::create_dir_all(dir)?;
    }

    let logs = LogBuffer::default();
    let (filter, handle) = reload::Layer::new(EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_target(false)
                .with_timer(log::UtcClock)
                .with_writer(logs.clone()),
        )
        .init();

    let runtime = tokio::runtime::Runtime::new()?;
    let (events_tx, events) = mpsc::channel();
    let quit_tx = events_tx.clone();
    runtime.spawn(async move {
        crate::relay::wait_for_shutdown_signal().await;
        let _ = quit_tx.send(Event::Quit);
    });

    let controller =
        RelayController::new(config_path).with_log_setter(crate::log_level_setter(handle));
    let mut app = App::new(controller, runtime.handle().clone(), events_tx, logs);

    let _restore = TerminalSession::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    while !app.finished() {
        app.refresh();
        terminal.draw(|frame| app.draw(frame))?;
        if event::poll(app.next_refresh().min(TICK))? {
            app.on_input(event::read()?);
            // Handle everything already queued before drawing again.
            while event::poll(Duration::ZERO)? {
                app.on_input(event::read()?);
            }
        }
        for event in events.try_iter() {
            app.on_event(event);
        }
    }
    Ok(())
}

/// Puts the terminal in full-screen mode, and back when dropped.
struct TerminalSession;

impl TerminalSession {
    fn enter() -> io::Result<Self> {
        // A panic on this thread ends the program, so restore the terminal
        // before the message is printed. Panics elsewhere (relay tasks) are
        // survivable and go to the log panel instead.
        let ui_thread = std::thread::current().id();
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == ui_thread {
                restore_terminal();
                default_hook(info);
            } else {
                tracing::error!("{info}");
            }
        }));
        let session = Self;
        enable_raw_mode()?;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste
        )?;
        Ok(session)
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn restore_terminal() {
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen,
        ratatui::crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
}

/// Release builds with the GUI start without a console on Windows, so the
/// terminal interface has to open its own.
#[cfg(all(windows, not(debug_assertions), feature = "gui"))]
fn open_console() {
    use std::os::windows::io::IntoRawHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn AllocConsole() -> i32;
        fn SetStdHandle(which: u32, handle: *mut std::ffi::c_void) -> i32;
    }
    const STDIN: u32 = -10i32 as u32;
    const STDOUT: u32 = -11i32 as u32;
    const STDERR: u32 = -12i32 as u32;

    // SAFETY: takes no arguments, and fails harmlessly when the process
    // already has a console.
    if unsafe { AllocConsole() } == 0 {
        return;
    }
    // Handles inherited from the parent still point elsewhere.
    for (which, name) in [(STDIN, "CONIN$"), (STDOUT, "CONOUT$"), (STDERR, "CONOUT$")] {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name);
        if let Ok(console) = opened {
            // SAFETY: the handle is valid, and stays open for the rest of
            // the program because into_raw_handle gives up ownership.
            unsafe { SetStdHandle(which, console.into_raw_handle().cast()) };
        }
    }
}
