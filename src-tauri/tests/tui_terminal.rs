// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Drives the terminal interface in a real pseudo-terminal: start the relay,
//! quit, and check that the terminal is left as it was found.
//! `scripts/tui-smoke.ps1` does the same on Windows.
#![cfg(all(unix, feature = "tui"))]

mod common;

use common::*;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);

struct Tui {
    child: Child,
    keyboard: File,
    /// Kept open so its settings can be checked after the program exits.
    terminal: OwnedFd,
    output: Arc<Mutex<Vec<u8>>>,
    dir: std::path::PathBuf,
}

impl Tui {
    fn start() -> Self {
        let dir = std::env::temp_dir().join(format!("nexthop-tui-pty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("nexthop.toml");
        write_config(
            &config,
            &ConfigSpec::new(
                EndpointSpec::udp_server(ephemeral_udp_port()),
                vec![DestSpec::from_endpoint(EndpointSpec::udp_client(
                    ephemeral_udp_port(),
                ))],
            ),
        );

        let (mut master, mut slave) = (0, 0);
        let mut size = libc::winsize {
            ws_row: 40,
            ws_col: 120,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: the out-pointers are valid, and null means "default" for
        // the name and terminal settings.
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut size,
            )
        };
        assert_eq!(opened, 0, "openpty: {}", std::io::Error::last_os_error());
        // SAFETY: openpty returned two new descriptors that nothing else owns.
        let (keyboard, terminal) =
            unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };

        // A shell owns the terminal and outlives the program, as in real
        // use. Without it, macOS revokes the terminal when the program
        // exits, and its settings can no longer be read.
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(r#""$0" "$@"; echo "exit code $?."; read -r _"#)
            .arg(env!("CARGO_BIN_EXE_nexthop"))
            // The default file name must mean this folder's file, not the
            // one in the user's data folder.
            .args(["--config", "nexthop.toml"])
            .current_dir(&dir)
            .env("TERM", "xterm-256color")
            .stdin(terminal.try_clone().unwrap())
            .stdout(terminal.try_clone().unwrap())
            .stderr(terminal.try_clone().unwrap());
        // SAFETY: both calls are async-signal-safe. They make the
        // pseudo-terminal the child's controlling terminal.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().expect("spawn nexthop");

        let output = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&output);
        let mut screen = keyboard.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = screen.read(&mut buf) {
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Self {
            child,
            keyboard,
            terminal,
            output,
            dir,
        }
    }

    fn press(&mut self, keys: &str) {
        self.keyboard.write_all(keys.as_bytes()).unwrap();
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, text: &str) {
        let deadline = Instant::now() + TIMEOUT;
        while !self.output().contains(text) {
            assert!(
                Instant::now() < deadline,
                "{text:?} did not appear in:\n{}",
                self.output().escape_debug()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether the terminal echoes and edits lines, as a shell expects.
    fn is_in_normal_mode(&self) -> bool {
        // SAFETY: an all-zero termios is valid, and tcgetattr fills it in.
        let settings = unsafe {
            let mut settings: libc::termios = std::mem::zeroed();
            let read = libc::tcgetattr(self.terminal.as_raw_fd(), &mut settings);
            assert_eq!(read, 0, "tcgetattr: {}", std::io::Error::last_os_error());
            settings
        };
        settings.c_lflag & (libc::ICANON | libc::ECHO) == libc::ICANON | libc::ECHO
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn runs_in_a_terminal_and_restores_it() {
    let mut tui = Tui::start();
    tui.wait_for("Data source");
    tui.wait_for("Config: nexthop.toml");
    assert!(!tui.is_in_normal_mode());

    tui.press("\x12"); // Ctrl-R
    tui.wait_for("Running");
    tui.press("\x0e"); // Ctrl-N
    tui.wait_for("Uptime");
    tui.press("q");
    tui.wait_for("Stop it and quit?");
    tui.press("y");

    tui.wait_for("exit code 0.");
    tui.wait_for("\x1b[?1049l"); // leaves the alternate screen
    assert!(tui.is_in_normal_mode());
}
