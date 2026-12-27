// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! One input and its own outputs: their statistics, the destination
//! supervisor, and the source that feeds it.

use super::{build_dest_stats, run_source, DestSupervisor, LiveChannels, LiveStats, SharedLimiter};
use crate::config::{DestConfig, EndpointConfig, EndpointMode};
use crate::error::Result;
use crate::stats::Stats;
use arc_swap::ArcSwap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use tokio::sync::{watch, Mutex};
use tracing::info;

/// What a runner needs from the relay around it.
pub(super) struct RouteContext {
    pub channel_capacity: usize,
    pub max_payload: usize,
    pub stats_interval_secs: Arc<AtomicU64>,
    pub global_limiter: SharedLimiter,
    pub shutdown_rx: watch::Receiver<bool>,
}

/// An input and its outputs, ready to start.
pub(super) struct RouteRunner {
    source: EndpointConfig,
    destinations: Vec<DestConfig>,
    pub source_stats: Arc<Stats>,
    /// In config order. Only the starting set: once running, the
    /// supervisor keeps `live_stats` up to date instead.
    pub dest_stats: Vec<Arc<Stats>>,
    pub live_stats: LiveStats,
    /// Empty until the runner starts, which needs a tokio runtime.
    live_channels: LiveChannels,
}

/// A started route. The source runs only while `source` is polled, and
/// stops when it is dropped.
pub(super) struct RunningRoute {
    pub source: Pin<Box<dyn Future<Output = Result<()>> + Send>>,
    pub supervisor: Arc<Mutex<DestSupervisor>>,
    /// Logs the source's statistics until shutdown.
    pub reporter: tokio::task::JoinHandle<()>,
}

impl RouteRunner {
    pub fn new(source: EndpointConfig, destinations: Vec<DestConfig>) -> Self {
        let source_stats = Arc::new(build_source_stats(&source));
        let dest_stats: Vec<Arc<Stats>> = destinations
            .iter()
            .map(|d| Arc::new(build_dest_stats(d)))
            .collect();
        // Stats are pure data, so they can be read before the start.
        let initial_stats: Vec<Arc<Stats>> = std::iter::once(&source_stats)
            .chain(&dest_stats)
            .cloned()
            .collect();
        Self {
            source,
            destinations,
            source_stats,
            dest_stats,
            live_stats: Arc::new(ArcSwap::from_pointee(initial_stats)),
            live_channels: Arc::new(ArcSwap::from_pointee(Vec::new())),
        }
    }

    pub fn start(self, ctx: &RouteContext) -> RunningRoute {
        // The supervisor owns the reporters of the destinations; this one
        // covers the source.
        let reporter = tokio::spawn(crate::stats::run_reporter(
            Arc::clone(&self.source_stats),
            Arc::clone(&ctx.stats_interval_secs),
            ctx.shutdown_rx.clone(),
        ));

        // Destinations first, so the source's first packet sees them all.
        let mut supervisor = DestSupervisor::new(
            Arc::clone(&self.source_stats),
            Arc::clone(&self.live_channels),
            self.live_stats,
            ctx.channel_capacity,
            Arc::clone(&ctx.stats_interval_secs),
            Arc::clone(&ctx.global_limiter),
            ctx.shutdown_rx.clone(),
        );
        supervisor.spawn_initial(&self.destinations, &self.dest_stats);

        info!(source = %self.source.display_name(), proto = ?self.source.protocol, mode = ?self.source.mode, "source starting");
        RunningRoute {
            source: Box::pin(run_source(
                self.source,
                self.live_channels,
                self.source_stats,
                ctx.max_payload,
                ctx.shutdown_rx.clone(),
            )),
            supervisor: Arc::new(Mutex::new(supervisor)),
            reporter,
        }
    }
}

fn build_source_stats(cfg: &EndpointConfig) -> Stats {
    let (local, peer) = match cfg.mode {
        EndpointMode::Server => (cfg.address.as_str(), "(any)"),
        EndpointMode::Client => ("(auto)", cfg.address.as_str()),
    };
    Stats::new(format!("source({})", cfg.display_name()), local, peer)
}
