// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! This machine's own addresses, for the form's pick lists.

use if_addrs::{get_if_addrs, IfAddr};

fn with_found(fixed: &[&str], found: impl Iterator<Item = String>) -> Vec<String> {
    let mut ips: Vec<String> = fixed.iter().map(|s| s.to_string()).collect();
    for ip in found {
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    ips
}

/// The wildcard and loopback addresses, then every interface address.
pub fn local_ips() -> Vec<String> {
    let ifaces = get_if_addrs().unwrap_or_default();
    with_found(
        &["0.0.0.0", "127.0.0.1", "::", "::1"],
        ifaces.iter().map(|i| i.ip().to_string()),
    )
}

/// The limited broadcast address, then each interface's own.
pub fn broadcast_ips() -> Vec<String> {
    let ifaces = get_if_addrs().unwrap_or_default();
    with_found(
        &["255.255.255.255"],
        ifaces.iter().filter_map(|i| match &i.addr {
            IfAddr::V4(v4) => v4.broadcast.map(|b| b.to_string()),
            IfAddr::V6(_) => None,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_addresses_come_first_without_duplicates() {
        let found = ["10.0.0.5", "127.0.0.1", "10.0.0.5"].map(String::from);
        assert_eq!(
            with_found(&["0.0.0.0", "127.0.0.1"], found.into_iter()),
            ["0.0.0.0", "127.0.0.1", "10.0.0.5"]
        );
        assert_eq!(local_ips()[0], "0.0.0.0");
        assert_eq!(broadcast_ips()[0], "255.255.255.255");
    }
}
