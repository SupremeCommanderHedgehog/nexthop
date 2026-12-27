// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

use crate::controller::RelayController;
use std::path::PathBuf;

pub struct AppState {
    pub controller: RelayController,
    pub prefs_path: PathBuf,
}
