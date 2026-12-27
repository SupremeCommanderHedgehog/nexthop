// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

// Prevents a console window from appearing with the GUI on Windows in
// release builds. Builds without the GUI are ordinary console programs.
#![cfg_attr(
    all(not(debug_assertions), feature = "gui"),
    windows_subsystem = "windows"
)]

fn main() {
    nexthop_lib::run();
}
