// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

#[cfg(any(feature = "gui", feature = "tui"))]
mod addresses;
#[cfg(feature = "gui")]
mod app_state;
#[cfg(feature = "gui")]
mod commands;
pub mod config;
#[cfg(any(feature = "gui", feature = "tui"))]
mod controller;
pub mod error;
pub mod form;
#[cfg(any(feature = "gui", feature = "tui"))]
mod prefs;
mod rate_limiter;
mod relay;
mod stats;
mod transport;
#[cfg(feature = "tui")]
mod tui;

use clap::Parser;
use std::sync::Arc;
use tracing_subscriber::{layer::SubscriberExt, reload, util::SubscriberInitExt, EnvFilter};

#[derive(clap::ValueEnum, Debug, Clone, Default)]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

/// Raw TCP/UDP relay with cross-protocol, multicast, and rate-limit support.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Cli {
    /// Path to the TOML configuration file.
    #[arg(short, long, default_value = DEFAULT_CONFIG)]
    config: String,

    /// Log output format.
    #[arg(long, value_enum, default_value_t = LogFormat::Text)]
    log_format: LogFormat,

    /// Disable the GUI and run in headless / command-line mode.
    #[arg(long)]
    no_gui: bool,

    /// Run the interactive terminal interface instead of the GUI.
    #[arg(long, conflicts_with = "no_gui")]
    tui: bool,
}

const DEFAULT_CONFIG: &str = "nexthop.toml";

impl Cli {
    /// The config path the user asked for, if they gave one.
    #[cfg(any(feature = "gui", feature = "tui"))]
    fn explicit_config(&self) -> Option<std::path::PathBuf> {
        (self.config != DEFAULT_CONFIG).then(|| self.config.clone().into())
    }
}

pub fn run() {
    let cli = Cli::parse();
    if cli.no_gui {
        run_headless(cli);
        return;
    }
    if cli.tui {
        #[cfg(feature = "tui")]
        std::process::exit(tui::run(cli.explicit_config()));
        #[cfg(not(feature = "tui"))]
        {
            eprintln!("fatal: this build was compiled without the `tui` feature");
            std::process::exit(2);
        }
    }
    #[cfg(feature = "gui")]
    run_tauri(cli);
    #[cfg(not(feature = "gui"))]
    {
        eprintln!(
            "fatal: this build was compiled without the `gui` feature; pass --no-gui to run \
             the relay in headless mode"
        );
        std::process::exit(2);
    }
}

/// Swaps the live `EnvFilter`, so a hot reload can change the log level
/// without re-initializing the subscriber. The setter returns false on a
/// parse error or if the subscriber has gone away.
fn log_level_setter(
    handle: reload::Handle<EnvFilter, tracing_subscriber::Registry>,
) -> relay::LogLevelSetter {
    Arc::new(move |new_level: &str| match EnvFilter::try_new(new_level) {
        Ok(new_filter) => handle.modify(|f| *f = new_filter).is_ok(),
        Err(_) => false,
    })
}

fn run_headless(cli: Cli) {
    let cfg = match config::RelayConfig::from_file(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("fatal: {e}");
            std::process::exit(1);
        }
    };

    let initial_filter =
        EnvFilter::try_new(&cfg.general.log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    let (filter_layer, reload_handle) = reload::Layer::new(initial_filter);

    match cli.log_format {
        LogFormat::Text => {
            tracing_subscriber::registry()
                .with(filter_layer)
                .with(tracing_subscriber::fmt::layer().with_target(false))
                .init();
        }
        LogFormat::Json => {
            tracing_subscriber::registry()
                .with(filter_layer)
                .with(tracing_subscriber::fmt::layer().json())
                .init();
        }
    }

    let log_setter = log_level_setter(reload_handle);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");

    let relay = relay::Relay::with_log_setter(cfg, cli.config, log_setter);
    if let Err(e) = rt.block_on(relay.run()) {
        tracing::error!(error = %e, "relay terminated with error");
        std::process::exit(1);
    }
}

#[cfg(feature = "gui")]
fn run_tauri(cli: Cli) {
    use app_state::AppState;
    use tauri::Manager;

    let explicit_config = cli.explicit_config();

    // GUI mode has no log output, so this cannot be a log line. The
    // window shows a notice as well.
    eprintln!(
        "warning: the desktop GUI is deprecated and may be removed as early as 0.8.0; \
         use the terminal interface instead: nexthop --tui"
    );

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::save_config,
            commands::start_relay,
            commands::stop_relay,
            commands::get_relay_status,
            commands::get_stats,
            commands::get_local_ips,
            commands::get_broadcast_ips,
            commands::get_prefs,
            commands::save_prefs,
        ])
        .setup(move |app| {
            let config_path = match explicit_config {
                Some(ref p) => p.clone(),
                None => {
                    let data_dir = app.path().app_data_dir()?;
                    std::fs::create_dir_all(&data_dir)?;
                    data_dir.join("nexthop.toml")
                }
            };
            let prefs_path = config_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("preferences.toml");
            app.manage(AppState {
                controller: controller::RelayController::new(config_path),
                prefs_path,
            });
            #[cfg(debug_assertions)]
            if let Some(window) = app.get_webview_window("main") {
                window.open_devtools();
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
