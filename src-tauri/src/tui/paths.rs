// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Where the config lives when no `--config` is given: the same folder
//! the GUI uses, so settings made there carry over.

use std::path::PathBuf;

/// Must match `identifier` in `tauri.conf.json`.
const APP_ID: &str = "me.krypte.nexthop";

pub fn default_config() -> PathBuf {
    data_dir(|name| std::env::var_os(name).map(PathBuf::from))
        .unwrap_or_default()
        .join(crate::DEFAULT_CONFIG)
}

/// The per-user data folder for nexthop on this OS, given a way to look
/// up environment variables.
fn data_dir(env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let absolute = |name: &str| env(name).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        absolute("APPDATA")
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
    };
    base.map(|base| base.join(APP_ID))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_id_matches_the_gui() {
        let conf = include_str!("../../tauri.conf.json");
        assert!(conf.contains(&format!("\"identifier\": \"{APP_ID}\"")));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_follows_xdg_then_home() {
        let env = |xdg: Option<&'static str>| {
            move |name: &str| match name {
                "XDG_DATA_HOME" => xdg.map(PathBuf::from),
                "HOME" => Some(PathBuf::from("/home/u")),
                _ => None,
            }
        };
        let home = PathBuf::from("/home/u/.local/share").join(APP_ID);
        assert_eq!(data_dir(env(None)), Some(home.clone()));
        assert_eq!(data_dir(env(Some("relative"))), Some(home));
        assert_eq!(
            data_dir(env(Some("/data"))),
            Some(PathBuf::from("/data").join(APP_ID))
        );
        assert_eq!(data_dir(|_| None), None);
    }
}
