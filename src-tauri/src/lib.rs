// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

#[cfg(feature = "tui")]
mod addresses;
pub mod config;
#[cfg(feature = "tui")]
mod controller;
pub mod error;
pub mod form;
#[cfg(feature = "tui")]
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
    /// Path to the TOML configuration file. Default: nexthop.toml in the
    /// current folder with --no-gui, otherwise in your user data folder.
    #[arg(short, long)]
    config: Option<String>,

    /// Log output format, with --no-gui.
    #[arg(long, value_enum, default_value_t = LogFormat::Text)]
    log_format: LogFormat,

    /// Run the relay without the terminal interface, for services and scripts.
    #[arg(long)]
    no_gui: bool,

    /// Run the terminal interface. This is the default.
    #[arg(long, conflicts_with = "no_gui")]
    tui: bool,
}

const DEFAULT_CONFIG: &str = "nexthop.toml";

pub fn run() {
    let cli = Cli::parse();
    if cli.no_gui {
        run_headless(cli);
        return;
    }
    #[cfg(feature = "tui")]
    std::process::exit(tui::run(cli.config.map(Into::into)));
    #[cfg(not(feature = "tui"))]
    {
        eprintln!(
            "fatal: this build has no terminal interface; pass --no-gui to run the relay without one"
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
    let config_path = cli.config.unwrap_or_else(|| DEFAULT_CONFIG.into());
    let cfg = match config::RelayConfig::from_file(&config_path) {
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

    let relay = relay::Relay::with_log_setter(cfg, config_path, log_setter);
    if let Err(e) = rt.block_on(relay.run()) {
        tracing::error!(error = %e, "relay terminated with error");
        std::process::exit(1);
    }
}
