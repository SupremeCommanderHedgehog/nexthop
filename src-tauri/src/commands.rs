// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Tauri commands: thin wrappers over the shared, GUI-independent code.

use crate::addresses;
use crate::app_state::AppState;
use crate::config::RelayConfig;
use crate::controller::StatsPayload;
use crate::prefs::Prefs;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

/// Emitted to the frontend when the relay task exits. `run_id` is the
/// client-supplied id of the run that stopped, so the UI can ignore a late event
/// from a prior run; `error` is `None` for a graceful stop (user-initiated
/// shutdown) and `Some(msg)` when the relay terminated on its own with an error.
/// Lets the UI react to unexpected stops without polling.
#[derive(Clone, Serialize)]
struct RelayStoppedPayload {
    run_id: String,
    error: Option<String>,
}

#[tauri::command]
pub fn get_config(state: State<AppState>) -> Result<RelayConfig, String> {
    state.controller.load_config()
}

#[tauri::command]
pub fn save_config(config: RelayConfig, state: State<AppState>) -> Result<(), String> {
    state.controller.save_config(&config)
}

#[tauri::command]
pub fn start_relay(
    config: RelayConfig,
    run_id: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let runtime = tauri::async_runtime::handle();
    let stopped_id = run_id.clone();
    state
        .controller
        .start(runtime.inner(), config, run_id, move |error| {
            let payload = RelayStoppedPayload {
                run_id: stopped_id,
                error,
            };
            let _ = app.emit("relay-stopped", payload);
        })
}

#[tauri::command]
pub fn stop_relay(state: State<AppState>) {
    state.controller.stop();
}

/// The current run's id (for the frontend to correlate `relay-stopped`
/// events) or `None` when stopped.
#[tauri::command]
pub fn get_relay_status(state: State<AppState>) -> Option<String> {
    state.controller.run_id()
}

#[tauri::command]
pub fn get_stats(state: State<AppState>) -> Result<StatsPayload, String> {
    state.controller.stats()
}

#[tauri::command]
pub fn get_local_ips() -> Vec<String> {
    addresses::local_ips()
}

#[tauri::command]
pub fn get_broadcast_ips() -> Vec<String> {
    addresses::broadcast_ips()
}

#[tauri::command]
pub fn get_prefs(state: State<AppState>) -> Result<Prefs, String> {
    let path = state.prefs_path.to_str().ok_or("invalid prefs path")?;
    Prefs::load(path)
}

#[tauri::command]
pub fn save_prefs(prefs: Prefs, state: State<AppState>) -> Result<(), String> {
    let path = state.prefs_path.to_str().ok_or("invalid prefs path")?;
    prefs.save(path)
}
