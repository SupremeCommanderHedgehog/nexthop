// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Start, stop and observe a relay on behalf of a user interface.
//!
//! Holds everything an interactive front end needs that is not about
//! drawing, so the front ends stay thin and share one behaviour.

use crate::config::{self, RelayConfig};
use crate::form;
use crate::relay::{noop_log_setter, LiveRoutes, LogLevelSetter, Relay, RouteState};
use crate::stats::StatsSnapshot;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// One consistent reading of an input and its outputs.
pub struct RouteStats {
    pub label: String,
    pub state: RouteState,
    /// `None` when the input is switched off.
    pub source: Option<StatsSnapshot>,
    pub destinations: Vec<StatsSnapshot>,
}

/// The relay run currently in progress.
struct Run {
    /// Caller-supplied id. Lets a finishing run clear its own entry
    /// without clobbering a newer one.
    id: String,
    shutdown_tx: Arc<watch::Sender<bool>>,
    live_routes: LiveRoutes,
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
    pub fn with_log_setter(mut self, setter: LogLevelSetter) -> Self {
        self.log_setter = setter;
        self
    }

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

    /// The settings of a config file for nexthop 0.8 or older, or `None` if
    /// the file is not one. Saving converts it and keeps the original.
    pub fn load_old_config(&self) -> Option<Result<RelayConfig, String>> {
        let text = self.old_file()?;
        Some(config::from_old_format(&text).map_err(|e| e.to_string()))
    }

    fn old_file(&self) -> Option<String> {
        let text = std::fs::read_to_string(&self.config_path).ok()?;
        config::is_old_format(&text).then_some(text)
    }

    /// What saving would do to the current file that the user should know:
    /// convert it, or lose comments or contents that could not be read.
    pub fn warning_on_save(&self) -> Option<String> {
        if !self.config_path.exists() {
            None
        } else if self.old_file().is_some() {
            let backup = self.free_backup_path();
            let name = backup.file_name().unwrap_or_default().to_string_lossy();
            Some(format!(
                "Convert this old file (y/n)? The original and its comments are kept in {name}."
            ))
        } else if self.load_config().is_err() {
            Some(
                "The current config file is not valid and will be replaced. Save anyway? y/n"
                    .into(),
            )
        } else {
            std::fs::read_to_string(&self.config_path)
                .is_ok_and(|text| form::has_comments(&text))
                .then(|| "The comments in the config file will be lost. Save anyway? y/n".into())
        }
    }

    /// The first of `nexthop.toml.bak`, `.bak2`, `.bak3`... not in use.
    fn free_backup_path(&self) -> PathBuf {
        let name = |n: u32| {
            let mut path = self.config_path.clone().into_os_string();
            path.push(if n == 1 {
                ".bak".into()
            } else {
                format!(".bak{n}")
            });
            PathBuf::from(path)
        };
        let mut n = 1;
        while name(n).symlink_metadata().is_ok() {
            n += 1;
        }
        name(n)
    }

    fn back_up(&self, text: &str) -> std::io::Result<()> {
        use std::io::Write;
        let path = self.free_backup_path();
        let mut file = std::fs::File::create_new(&path)?;
        // The original may be readable by its owner only.
        file.set_permissions(std::fs::metadata(&self.config_path)?.permissions())?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    }

    /// Validate `config` and write it to the config file. A file for
    /// nexthop 0.8 or older is copied to a backup first.
    pub fn save_config(&self, config: &RelayConfig) -> Result<(), String> {
        config.validate().map_err(|e| e.to_string())?;
        if let Some(text) = self.old_file() {
            self.back_up(&text)
                .map_err(|e| format!("cannot keep a copy of the old file: {e}"))?;
        }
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
            live_routes: Arc::clone(&relay.live_routes),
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
    #[cfg(test)]
    pub fn run_id(&self) -> Option<String> {
        lock(&self.run).as_ref().map(|r| r.id.clone())
    }

    /// Every input in config order.
    pub fn stats(&self) -> Result<Vec<RouteStats>, String> {
        let run = lock(&self.run);
        let run = run.as_ref().ok_or("relay is not running")?;
        let routes = run.live_routes.load();
        let read = routes.iter().map(|route| {
            let stats = route.stats.load();
            let mut snapshots = stats.iter().map(|s| s.snapshot());
            RouteStats {
                label: route.label.clone(),
                state: route.state(),
                source: snapshots.next(),
                destinations: snapshots.collect(),
            }
        });
        Ok(read.collect())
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
        cfg.routes[0].source.address = "127.0.0.1:0".into();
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
        assert_eq!(c.stats().unwrap()[0].destinations.len(), 1);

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
        cfg.routes[0].source.protocol = config::Protocol::Tcp;
        cfg.routes[0].source.address = taken.local_addr().unwrap().to_string();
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
        cfg.routes[0].destinations.clear();
        assert!(f.0.save_config(&cfg).is_err());
        assert!(!f.0.config_path.exists());
    }

    #[test]
    fn old_files_are_converted_and_kept_beside_the_new_one() {
        const OLD: &str = "# mine\n[general]\n[source]\nprotocol = \"udp\"\n\
            mode = \"server\"\naddress = \"127.0.0.1:0\"\n[[destinations]]\n\
            protocol = \"udp\"\nmode = \"client\"\naddress = \"127.0.0.1:9\"\n";
        let f = Fixture::new("convert");
        let path = f.0.config_path.clone();
        let backup = |suffix| PathBuf::from(format!("{}{suffix}", path.display()));
        let (first, second) = (backup(".bak"), backup(".bak2"));
        std::fs::write(&first, "an earlier backup").unwrap();
        let _ = std::fs::remove_file(&second);
        std::fs::write(&path, OLD).unwrap();

        assert!(f.0.load_config().is_err());
        assert!(f.0.warning_on_save().unwrap().contains(".bak2"));
        let config = f.0.load_old_config().unwrap().unwrap();
        f.0.save_config(&config).unwrap();
        assert_eq!(f.0.load_config().unwrap(), config);
        assert!(f.0.load_old_config().is_none());
        // Saving again leaves the backups alone.
        f.0.save_config(&config).unwrap();

        let read = |p| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(&first), "an earlier backup");
        assert_eq!(read(&second), OLD);
        std::fs::remove_file(first).unwrap();
        std::fs::remove_file(second).unwrap();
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
