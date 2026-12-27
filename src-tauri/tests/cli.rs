// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Started without a terminal and without `--no-gui`, nexthop must say
//! what to do and exit with code 2 instead of waiting for input.

use std::process::{Command, Stdio};

#[test]
fn needs_a_terminal_unless_no_gui_is_given() {
    for args in [&[][..], &["--tui"][..]] {
        let output = Command::new(env!("CARGO_BIN_EXE_nexthop"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(message.contains("--no-gui"), "{args:?}: {message}");
    }
}
