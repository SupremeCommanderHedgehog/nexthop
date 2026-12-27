// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! One input and its own outputs: their statistics, the destination
//! supervisor, and the source that feeds it. Each route runs on its own,
//! so one that fails leaves the others alone.

use super::{
    build_dest_stats, run_source, spawn_combined_shutdown_rx, DestSupervisor, LiveChannels,
    LiveStats, SharedLimiter,
};
use crate::config::{EndpointConfig, EndpointMode, RateLimitConfig, RouteConfig};
use crate::error::Result;
use crate::rate_limiter::RateLimiter;
use crate::stats::Stats;
use arc_swap::ArcSwap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, RwLock};
use tokio::sync::{mpsc, watch, Mutex};
use tracing::{error, info};

/// What an input is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum RouteState {
    Running,
    /// Switched off in the config, or stopped.
    Off,
    /// Ended on its own, and why.
    Failed(String),
}

/// One input as seen from outside the relay.
#[derive(Clone)]
pub struct RouteView {
    pub label: String,
    state: Arc<RwLock<RouteState>>,
    /// The source first, then its destinations in config order. Empty for
    /// an input that is switched off.
    pub stats: LiveStats,
}

/// Every input in config order, swapped whole when the set changes.
pub type LiveRoutes = Arc<ArcSwap<Vec<RouteView>>>;

impl RouteView {
    pub(super) fn new(label: String, state: RouteState, stats: Vec<Arc<Stats>>) -> Self {
        Self {
            label,
            state: Arc::new(RwLock::new(state)),
            stats: Arc::new(ArcSwap::from_pointee(stats)),
        }
    }

    pub fn state(&self) -> RouteState {
        self.state.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn set_state(&self, state: RouteState) {
        *self.state.write().unwrap_or_else(|p| p.into_inner()) = state;
    }
}

/// What a runner needs from the relay around it.
pub(super) struct RouteContext {
    pub channel_capacity: usize,
    pub max_payload: usize,
    pub stats_interval_secs: Arc<AtomicU64>,
    pub global_limiter: SharedLimiter,
    pub shutdown_rx: watch::Receiver<bool>,
    /// Told how each input ended, after its state is updated.
    pub ended: mpsc::UnboundedSender<Result<()>>,
}

/// An input and its outputs, ready to start.
pub(super) struct RouteRunner {
    cfg: RouteConfig,
    pub view: RouteView,
    pub source_stats: Arc<Stats>,
    /// In config order. Only the starting set: once running, the
    /// supervisor keeps the view's statistics up to date instead.
    pub dest_stats: Vec<Arc<Stats>>,
}

/// Handles to a started route, for changing it while it runs.
pub(crate) struct RunningRoute {
    pub label: String,
    /// The input's own rate limit, for destinations without one.
    pub limiter: SharedLimiter,
    pub supervisor: Arc<Mutex<DestSupervisor>>,
}

impl RouteRunner {
    pub fn new(cfg: RouteConfig) -> Self {
        let label = cfg.label();
        let source_stats = Arc::new(build_source_stats(&cfg.source).with_route(&label));
        let dest_stats: Vec<Arc<Stats>> = cfg
            .destinations
            .iter()
            .map(|d| Arc::new(build_dest_stats(d).with_route(&label)))
            .collect();
        // Stats are pure data, so they can be read before the start.
        let initial_stats = std::iter::once(&source_stats)
            .chain(&dest_stats)
            .cloned()
            .collect();
        Self {
            view: RouteView::new(label, RouteState::Running, initial_stats),
            cfg,
            source_stats,
            dest_stats,
        }
    }

    /// Start the route. The returned task ends when the input does.
    pub fn start(self, ctx: &RouteContext) -> (RunningRoute, tokio::task::JoinHandle<()>) {
        let Self {
            cfg,
            view,
            source_stats,
            dest_stats,
        } = self;
        let label = view.label.clone();
        // Fires when this input ends or the whole relay shuts down.
        let (stop_tx, stop_rx) = watch::channel(false);
        let shutdown_rx = spawn_combined_shutdown_rx(stop_rx, ctx.shutdown_rx.clone());

        // The supervisor owns the reporters of the destinations; this one
        // covers the source.
        let reporter = tokio::spawn(crate::stats::run_reporter(
            Arc::clone(&source_stats),
            Arc::clone(&ctx.stats_interval_secs),
            shutdown_rx.clone(),
        ));

        // Destinations first, so the source's first packet sees them all.
        let limiter = Arc::new(RwLock::new(build_limiter(cfg.rate_limit.as_ref())));
        let live_channels: LiveChannels = Arc::new(ArcSwap::from_pointee(Vec::new()));
        let mut supervisor = DestSupervisor::new(
            Arc::clone(&source_stats),
            Arc::clone(&live_channels),
            Arc::clone(&view.stats),
            ctx.channel_capacity,
            Arc::clone(&ctx.stats_interval_secs),
            Arc::clone(&ctx.global_limiter),
            shutdown_rx.clone(),
        )
        .with_route_limiter(Arc::clone(&limiter));
        supervisor.spawn_initial(&cfg.destinations, &dest_stats);

        info!(input = %label, proto = ?cfg.source.protocol, mode = ?cfg.source.mode, "source starting");
        let mut stopped = shutdown_rx.clone();
        let source = run_source(
            cfg.source,
            live_channels,
            Arc::clone(&source_stats),
            ctx.max_payload,
            shutdown_rx,
        );
        // Stop at once, even while connecting or waiting for a full queue,
        // so that the port is free again.
        let source = tokio::spawn(async move {
            tokio::select! {
                result = source => result,
                _ = stopped.changed() => Ok(()),
            }
        });
        let ended = ctx.ended.clone();
        let task = tokio::spawn(async move {
            let result = match source.await {
                Ok(result) => result,
                Err(e) => Err(std::io::Error::other(format!("the input crashed: {e}")).into()),
            };
            view.set_state(match &result {
                Ok(()) => RouteState::Off,
                Err(e) => {
                    error!(input = %view.label, error = %e, "source stopped with error");
                    source_stats.add_error();
                    RouteState::Failed(e.to_string())
                }
            });
            let _ = stop_tx.send(true);
            let _ = ended.send(result);
            // Writes the final statistics.
            let _ = reporter.await;
        });
        let running = RunningRoute {
            label,
            limiter,
            supervisor: Arc::new(Mutex::new(supervisor)),
        };
        (running, task)
    }
}

pub(super) fn build_limiter(cfg: Option<&RateLimitConfig>) -> Option<Arc<RateLimiter>> {
    cfg.map(|rl| Arc::new(RateLimiter::new(rl.bytes_per_second, rl.burst_size)))
}

fn build_source_stats(cfg: &EndpointConfig) -> Stats {
    let (local, peer) = match cfg.mode {
        EndpointMode::Server => (cfg.address.as_str(), "(any)"),
        EndpointMode::Client => ("(auto)", cfg.address.as_str()),
    };
    Stats::new(format!("source({})", cfg.display_name()), local, peer)
}
