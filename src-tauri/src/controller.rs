// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Start, stop and observe a relay on behalf of a user interface.
//!
//! Holds everything an interactive front end needs that is not about
//! drawing, so the front ends stay thin and share one behaviour.

use crate::config::{self, RelayConfig};
use crate::form;
use crate::relay::{noop_log_setter, LiveStats, LogLevelSetter, Relay};
use crate::stats::StatsSnapshot;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// One consistent reading of every endpoint's counters.
#[derive(Serialize)]
pub struct StatsPayload {
    pub source: StatsSnapshot,
    pub destinations: Vec<StatsSnapshot>,
}

/// The relay run currently in progress.
struct Run {
    /// Caller-supplied id. Lets a finishing run clear its own entry
    /// without clobbering a newer one.
    id: String,
    shutdown_tx: Arc<watch::Sender<bool>>,
    /// Source stats first, then each destination in current config
    /// order. The supervisor swaps the inner Vec on every add/remove.
    live_stats: LiveStats,
}

type RunSlot = Arc<Mutex<Option<Run>>>;

fn lock(slot: &RunSlot) -> MutexGuard<'_, Option<Run>> {
    slot.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct RelayController {
    run: RunSlot,
    config_path: PathBuf,
    log_setter: LogLevelSetter,
}

/// Clears a run's entry and reports its end when its task finishes: on a
/// normal return, an error, or a panic. Being a drop guard, it runs
/// exactly once.
struct ExitGuard<F: FnOnce(Option<String>)> {
    run: RunSlot,
    run_id: String,
    error: Option<String>,
    on_exit: Option<F>,
}

impl<F: FnOnce(Option<String>)> Drop for ExitGuard<F> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.error = Some("the relay crashed; see the log for details".into());
        }
        // The lock is released before the callback runs.
        {
            let mut run = lock(&self.run);
            if run.as_ref().is_some_and(|r| r.id == self.run_id) {
                *run = None;
            }
        }
        if let Some(on_exit) = self.on_exit.take() {
            on_exit(self.error.take());
        }
    }
}

impl RelayController {
    pub fn new(config_path: PathBuf) -> Self {
        Self {
            run: Arc::new(Mutex::new(None)),
            config_path,
            log_setter: noop_log_setter(),
        }
    }

    /// Apply each run's configured log level, and later changes to it,
    /// through `setter`.
    #[cfg_attr(not(feature = "tui"), allow(dead_code))]
    pub fn with_log_setter(mut self, setter: LogLevelSetter) -> Self {
        self.log_setter = setter;
        self
    }

    #[cfg_attr(not(feature = "tui"), allow(dead_code))]
    pub fn config_path(&self) -> &std::path::Path {
        &self.config_path
    }

    /// Load the config file, or the defaults when it does not exist yet.
    pub fn load_config(&self) -> Result<RelayConfig, String> {
        if !self.config_path.exists() {
            return Ok(form::default_config());
        }
        let path = self.config_path.to_str().ok_or("invalid config path")?;
        RelayConfig::from_file(path).map_err(|e| e.to_string())
    }

    /// What saving would destroy in the current file, if anything:
    /// comments, or contents that could not be read as a config.
    #[cfg_attr(not(feature = "tui"), allow(dead_code))]
    pub fn loss_on_save(&self) -> Option<&'static str> {
        if !self.config_path.exists() {
            None
        } else if self.load_config().is_err() {
            Some("The current config file is not valid and will be replaced.")
        } else {
            std::fs::read_to_string(&self.config_path)
                .is_ok_and(|text| form::has_comments(&text))
                .then_some("The comments in the config file will be lost.")
        }
    }

    /// Validate `config` and write it to the config file.
    pub fn save_config(&self, config: &RelayConfig) -> Result<(), String> {
        config.validate().map_err(|e| e.to_string())?;
        std::fs::write(&self.config_path, config::to_toml_string(config)).map_err(|e| e.to_string())
    }

    /// Validate and save `config`, then run a relay with it on `runtime`.
    /// A file that already holds this config is left as it is, so starting
    /// alone does not discard comments.
    ///
    /// `on_exit` is called once when the run ends, with `None` after a
    /// requested stop or a message when the relay ended on its own.
    pub fn start(
        &self,
        runtime: &tokio::runtime::Handle,
        config: RelayConfig,
        run_id: String,
        on_exit: impl FnOnce(Option<String>) + Send + 'static,
    ) -> Result<(), String> {
        // Held until the run is recorded, so a run that ends at once
        // cannot clear its entry before it exists.
        let mut run = lock(&self.run);
        if run.is_some() {
            return Err("relay is already running".into());
        }
        let on_disk = self.config_path.exists().then(|| self.load_config());
        if !matches!(on_disk, Some(Ok(ref saved)) if *saved == config) {
            self.save_config(&config)?;
        }

        (self.log_setter)(&config.general.log_level);
        let relay = Relay::with_log_setter(
            config,
            self.config_path.to_string_lossy().into_owned(),
            Arc::clone(&self.log_setter),
        );
        let new_run = Run {
            id: run_id.clone(),
            shutdown_tx: relay.shutdown_sender(),
            live_stats: Arc::clone(&relay.live_stats),
        };
        let exit = ExitGuard {
            run: Arc::clone(&self.run),
            run_id,
            error: None,
            on_exit: Some(on_exit),
        };
        runtime.spawn(async move {
            // Moves the whole guard in; naming only a field would capture
            // just that field and drop the guard right away.
            let mut exit = exit;
            if let Err(e) = relay.run().await {
                tracing::error!(error = %e, "relay terminated with error");
                exit.error = Some(e.to_string());
            }
        });
        *run = Some(new_run);
        Ok(())
    }

    /// Ask the current run, if any, to shut down.
    pub fn stop(&self) {
        if let Some(run) = lock(&self.run).take() {
            let _ = run.shutdown_tx.send(true);
        }
    }

    /// Id of the current run, or `None` when stopped.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn run_id(&self) -> Option<String> {
        lock(&self.run).as_ref().map(|r| r.id.clone())
    }

    pub fn stats(&self) -> Result<StatsPayload, String> {
        let run = lock(&self.run);
        let run = run.as_ref().ok_or("relay is not running")?;
        let live = run.live_stats.load_full();
        let (source, destinations) = live.split_first().ok_or("relay is starting up")?;
        Ok(StatsPayload {
            source: source.snapshot(),
            destinations: destinations.iter().map(|s| s.snapshot()).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::runtime::Handle;
    use tokio::sync::oneshot;

    /// A controller on its own temp config file, removed on drop.
    struct Fixture(RelayController);

    impl Fixture {
        fn new(label: &str) -> Self {
            let name = format!("nexthop-controller-{label}-{}.toml", std::process::id());
            let path = std::env::temp_dir().join(name);
            let _ = std::fs::remove_file(&path);
            Self(RelayController::new(path))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0.config_path);
        }
    }

    fn loopback_config() -> RelayConfig {
        let mut cfg = form::default_config();
        cfg.source.address = "127.0.0.1:0".into();
        cfg
    }

    fn exit_channel() -> (
        impl FnOnce(Option<String>) + Send + 'static,
        oneshot::Receiver<Option<String>>,
    ) {
        let (tx, rx) = oneshot::channel();
        (move |e| drop(tx.send(e)), rx)
    }

    async fn exit_of(rx: oneshot::Receiver<Option<String>>) -> Option<String> {
        tokio::time::timeout(Duration::from_secs(10), rx)
            .await
            .expect("relay did not exit")
            .expect("exit callback dropped without being called")
    }

    #[tokio::test]
    async fn start_then_stop_reports_a_clean_exit() {
        let f = Fixture::new("clean");
        let c = &f.0;
        let (on_exit, exited) = exit_channel();
        c.start(&Handle::current(), loopback_config(), "a".into(), on_exit)
            .unwrap();
        assert_eq!(c.run_id().as_deref(), Some("a"));
        assert_eq!(c.stats().unwrap().destinations.len(), 1);

        let second = c.start(&Handle::current(), loopback_config(), "b".into(), |_| {});
        assert_eq!(second.unwrap_err(), "relay is already running");

        c.stop();
        assert_eq!(c.run_id(), None);
        assert_eq!(exit_of(exited).await, None);
        assert!(c.stats().is_err());
    }

    #[tokio::test]
    async fn failed_bind_reports_the_error_and_frees_the_slot() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let f = Fixture::new("bind");
        let mut cfg = loopback_config();
        cfg.source.protocol = config::Protocol::Tcp;
        cfg.source.address = taken.local_addr().unwrap().to_string();
        let (on_exit, exited) = exit_channel();
        f.0.start(&Handle::current(), cfg, "a".into(), on_exit)
            .unwrap();
        assert!(exit_of(exited).await.is_some());
        assert_eq!(f.0.run_id(), None);
    }

    #[tokio::test]
    async fn late_exit_of_an_old_run_keeps_the_new_one() {
        let f = Fixture::new("late");
        let c = &f.0;
        let (on_exit, exited) = exit_channel();
        c.start(&Handle::current(), loopback_config(), "old".into(), on_exit)
            .unwrap();
        c.stop();
        c.start(&Handle::current(), loopback_config(), "new".into(), |_| {})
            .unwrap();
        exit_of(exited).await;
        assert_eq!(c.run_id().as_deref(), Some("new"));
        c.stop();
    }

    #[tokio::test]
    async fn panic_in_the_run_is_reported_as_an_error() {
        let (on_exit, exited) = exit_channel();
        let guard = ExitGuard {
            run: Arc::new(Mutex::new(None)),
            run_id: "a".into(),
            error: None,
            on_exit: Some(on_exit),
        };
        let task = tokio::spawn(async move {
            let _guard = guard;
            panic!("expected by this test");
        });
        assert!(task.await.is_err());
        assert!(exit_of(exited).await.unwrap().contains("crashed"));
    }

    #[tokio::test]
    async fn starting_an_unchanged_config_leaves_the_file_alone() {
        let f = Fixture::new("untouched");
        let cfg = loopback_config();
        let text = format!("# my notes\n{}", config::to_toml_string(&cfg));
        std::fs::write(&f.0.config_path, &text).unwrap();
        f.0.start(&Handle::current(), cfg, "a".into(), |_| {})
            .unwrap();
        f.0.stop();
        assert_eq!(std::fs::read_to_string(&f.0.config_path).unwrap(), text);
    }

    #[test]
    fn invalid_config_is_neither_saved_nor_started() {
        let f = Fixture::new("invalid");
        let mut cfg = loopback_config();
        cfg.destinations.clear();
        assert!(f.0.save_config(&cfg).is_err());
        assert!(!f.0.config_path.exists());
    }

    #[test]
    fn config_defaults_until_saved_then_round_trips() {
        let f = Fixture::new("roundtrip");
        assert_eq!(f.0.load_config().unwrap(), form::default_config());
        let cfg = loopback_config();
        f.0.save_config(&cfg).unwrap();
        assert_eq!(f.0.load_config().unwrap(), cfg);
    }
}
