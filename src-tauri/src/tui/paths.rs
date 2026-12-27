// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Where the config lives when no `--config` is given: the folder the
//! former desktop app used, so settings made there carry over.

use std::path::PathBuf;

/// The former desktop app's identifier. Changing it would orphan configs.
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

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;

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
