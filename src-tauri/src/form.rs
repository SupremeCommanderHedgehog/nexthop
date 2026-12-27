// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Rules behind the configuration form: defaults, which fields apply,
//! and how one choice affects the others. Nothing here draws anything.

use crate::config::{
    CastMode, DestConfig, EndpointConfig, EndpointMode, GeneralConfig, OverflowPolicy, Protocol,
    RateLimitConfig, RelayConfig, RouteConfig,
};
use std::net::{IpAddr, SocketAddr};

/// Which side of the relay an endpoint is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Source,
    Destination,
}

/// How the host part of an address is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostInput {
    /// Typed in.
    Text,
    /// Picked from this machine's own addresses.
    LocalAddress,
    /// Picked from this machine's broadcast addresses.
    BroadcastAddress,
}

// ── Defaults ───────────────────────────────────────────────────────

/// The config offered when no config file exists yet.
pub fn default_config() -> RelayConfig {
    RelayConfig {
        general: GeneralConfig {
            log_level: "info".into(),
            stats_interval_secs: 30,
            channel_capacity: 1024,
            max_payload_size: 65535,
            health_port: None,
            health_bind_addr: None,
        },
        rate_limit: None,
        routes: vec![default_route()],
    }
}

pub fn default_route() -> RouteConfig {
    RouteConfig {
        enabled: true,
        source: default_endpoint(EndpointMode::Server, "0.0.0.0:5000"),
        rate_limit: None,
        destinations: vec![default_destination()],
    }
}

/// Another input for `config`. Its ports are ones no address in the config
/// uses, so that it does not pick up what another input sends.
pub fn new_route(config: &RelayConfig) -> RouteConfig {
    let taken: Vec<String> = config
        .routes
        .iter()
        .flat_map(|r| {
            let destinations = r.destinations.iter().map(|d| &d.base);
            std::iter::once(&r.source).chain(destinations)
        })
        .map(|e| split_address(&e.address).1)
        .collect();
    let mut free = (5000..=u16::MAX)
        .map(|port| port.to_string())
        .filter(|port| !taken.contains(port));
    let mut route = default_route();
    let endpoints = [&mut route.source, &mut route.destinations[0].base];
    for (endpoint, port) in endpoints.into_iter().zip(&mut free) {
        let (host, _) = split_address(&endpoint.address);
        endpoint.address = join_address(&host, &port);
    }
    route
}

pub fn default_destination() -> DestConfig {
    DestConfig {
        base: default_endpoint(EndpointMode::Client, "127.0.0.1:5001"),
        overflow_policy: OverflowPolicy::DropNewest,
        rate_limit: None,
        transforms: Vec::new(),
    }
}

/// The limits filled in when rate limiting is switched on.
pub fn default_rate_limit() -> RateLimitConfig {
    RateLimitConfig {
        bytes_per_second: 10_000_000,
        burst_size: 131_072,
    }
}

fn default_endpoint(mode: EndpointMode, address: &str) -> EndpointConfig {
    EndpointConfig {
        name: None,
        protocol: Protocol::Udp,
        mode,
        address: address.into(),
        cast_mode: CastMode::Unicast,
        multicast_interface: None,
        multicast_interface_index: None,
        multicast_ttl: 16,
        reconnect_delay_ms: None,
    }
}

fn default_host(cast: CastMode, role: Role, broadcast_ips: &[String]) -> String {
    match (cast, role) {
        (CastMode::Multicast, _) => "224.0.0.1".into(),
        (CastMode::Broadcast, _) => broadcast_ips
            .first()
            .cloned()
            .unwrap_or_else(|| "255.255.255.255".into()),
        (CastMode::Unicast, Role::Source) => "0.0.0.0".into(),
        (CastMode::Unicast, Role::Destination) => "127.0.0.1".into(),
    }
}

// ── Addresses ──────────────────────────────────────────────────────

/// Split `host:port`, dropping the brackets around an IPv6 host. Without
/// a port the second part is empty.
pub fn split_address(address: &str) -> (String, String) {
    if let Some((host, rest)) = address
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    {
        let port = rest.strip_prefix(':').unwrap_or(rest);
        return (host.into(), port.into());
    }
    match address.rsplit_once(':') {
        Some((host, port)) => (host.into(), port.into()),
        None => (address.into(), String::new()),
    }
}

/// Join a host and port, adding the brackets an IPv6 host needs.
pub fn join_address(host: &str, port: &str) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Whether `host` can be used with this cast mode. The relay takes IP
/// addresses only, so a host name is not valid.
pub fn host_is_valid(host: &str, cast: CastMode) -> bool {
    match join_address(host, "1").parse::<SocketAddr>() {
        Ok(addr) => cast != CastMode::Multicast || addr.ip().is_multicast(),
        Err(_) => false,
    }
}

/// Whether `port` is a number from 1 to 65535.
pub fn port_is_valid(port: &str) -> bool {
    port.parse::<u16>().is_ok_and(|p| p > 0)
}

/// Whether TOML text contains comments: a `#` outside any string.
pub fn has_comments(toml: &str) -> bool {
    let mut rest = toml;
    while let Some(at) = rest.find(['#', '"', '\'']) {
        let found = &rest[at..];
        if found.starts_with('#') {
            return true;
        }
        let quote = &found[..1];
        let triple = quote.repeat(3);
        let delimiter = if found.starts_with(&triple) {
            triple.as_str()
        } else {
            quote
        };
        // Skip to the end of the string. Only double-quoted strings have
        // escapes.
        let mut body = &found[delimiter.len()..];
        while !body.is_empty() && !body.starts_with(delimiter) {
            let mut chars = body.chars();
            if chars.next() == Some('\\') && quote == "\"" {
                chars.next();
            }
            body = chars.as_str();
        }
        rest = body.strip_prefix(delimiter).unwrap_or("");
    }
    false
}

// ── Fields that depend on each other ───────────────────────────────

/// Cast modes offered for an endpoint.
pub fn cast_modes(role: Role) -> &'static [CastMode] {
    match role {
        Role::Source => &[CastMode::Unicast, CastMode::Multicast],
        Role::Destination => &[CastMode::Unicast, CastMode::Broadcast, CastMode::Multicast],
    }
}

/// Switch the cast mode and bring the other fields in line: a suitable
/// host (the port is kept), UDP where it is required, and subscriber mode
/// for a multicast source.
pub fn set_cast_mode(
    endpoint: &mut EndpointConfig,
    role: Role,
    cast: CastMode,
    broadcast_ips: &[String],
) {
    let (_, port) = split_address(&endpoint.address);
    endpoint.address = join_address(&default_host(cast, role, broadcast_ips), &port);
    endpoint.cast_mode = cast;
    if cast != CastMode::Unicast {
        endpoint.protocol = Protocol::Udp;
    }
    if cast == CastMode::Multicast && role == Role::Source {
        endpoint.mode = EndpointMode::Server;
    }
}

/// Broadcast and multicast only work over UDP.
pub fn protocol_is_editable(endpoint: &EndpointConfig) -> bool {
    endpoint.cast_mode == CastMode::Unicast
}

/// A multicast source is always a subscriber.
pub fn mode_is_editable(endpoint: &EndpointConfig, role: Role) -> bool {
    !(role == Role::Source && endpoint.cast_mode == CastMode::Multicast)
}

pub fn mode_label(mode: EndpointMode, cast: CastMode) -> &'static str {
    match (mode, cast) {
        (EndpointMode::Client, CastMode::Multicast) => "publisher",
        (EndpointMode::Server, CastMode::Multicast) => "subscriber",
        (EndpointMode::Client, _) => "client",
        (EndpointMode::Server, _) => "server",
    }
}

pub fn host_input(endpoint: &EndpointConfig) -> HostInput {
    match (endpoint.cast_mode, endpoint.mode) {
        (CastMode::Multicast, _) => HostInput::Text,
        (CastMode::Broadcast, _) => HostInput::BroadcastAddress,
        (CastMode::Unicast, EndpointMode::Server) => HostInput::LocalAddress,
        (CastMode::Unicast, EndpointMode::Client) => HostInput::Text,
    }
}

pub fn shows_multicast_fields(endpoint: &EndpointConfig) -> bool {
    endpoint.cast_mode == CastMode::Multicast
}

/// Whether the endpoint's address is an IPv6 one.
pub fn is_ipv6(endpoint: &EndpointConfig) -> bool {
    split_address(&endpoint.address).0.contains(':')
}

pub fn shows_reconnect_delay(endpoint: &EndpointConfig) -> bool {
    endpoint.mode == EndpointMode::Client
}

/// Local addresses usable as a multicast interface, which the relay
/// takes as a specific IPv4 address.
pub fn multicast_interfaces(local_ips: &[String]) -> Vec<String> {
    local_ips
        .iter()
        .filter(|ip| matches!(ip.parse(), Ok(IpAddr::V4(v4)) if !v4.is_unspecified()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        default_config().validate().unwrap();
    }

    #[test]
    fn addresses_split_and_join() {
        for (address, host, port) in [
            ("127.0.0.1:5000", "127.0.0.1", "5000"),
            ("[::1]:5000", "::1", "5000"),
            ("[fe80::1%2]:80", "fe80::1%2", "80"),
            ("10.0.0.1:", "10.0.0.1", ""),
        ] {
            assert_eq!(split_address(address), (host.into(), port.into()));
            assert_eq!(join_address(host, port), address);
        }
        assert_eq!(split_address("10.0.0.1"), ("10.0.0.1".into(), "".into()));
        // As written by the old GUI, which left the brackets out.
        assert_eq!(split_address("::1:5000"), ("::1".into(), "5000".into()));
    }

    #[test]
    fn host_validity_follows_what_the_relay_accepts() {
        use CastMode::*;
        for (host, cast, ok) in [
            ("127.0.0.1", Unicast, true),
            ("::1", Unicast, true),
            ("example.com", Unicast, false),
            ("256.0.0.1", Unicast, false),
            ("", Unicast, false),
            ("239.1.2.3", Multicast, true),
            ("ff02::1", Multicast, true),
            ("10.0.0.1", Multicast, false),
        ] {
            assert_eq!(host_is_valid(host, cast), ok, "{host} {cast:?}");
        }
    }

    #[test]
    fn comments_are_told_apart_from_strings() {
        for (toml, expected) in [
            ("a = 1", false),
            ("a = 1 # note", true),
            ("# note\na = 1", true),
            ("a = \"#1\"", false),
            ("a = \"\\\"#\" # note", true),
            ("a = \"\\\"#\"", false),
            (r"a = 'C:\' # note", true),
            ("a = \"\"\"x\"#\n#\"\"\"", false),
            ("a = \"\" # note", true),
        ] {
            assert_eq!(has_comments(toml), expected, "{toml}");
        }
        let written = crate::config::to_toml_string(&default_config());
        assert!(!has_comments(&written));
    }

    #[test]
    fn port_validity() {
        assert!(port_is_valid("1") && port_is_valid("65535"));
        for bad in ["", "0", "65536", "-1", "http"] {
            assert!(!port_is_valid(bad), "{bad}");
        }
    }

    #[test]
    fn multicast_source_becomes_a_udp_subscriber_and_keeps_its_port() {
        let mut e = default_endpoint(EndpointMode::Client, "10.0.0.1:7000");
        e.protocol = Protocol::Tcp;
        set_cast_mode(&mut e, Role::Source, CastMode::Multicast, &[]);
        assert_eq!(e.address, "224.0.0.1:7000");
        assert_eq!(e.protocol, Protocol::Udp);
        assert_eq!(e.mode, EndpointMode::Server);
        assert!(!protocol_is_editable(&e));
        assert!(!mode_is_editable(&e, Role::Source));
        assert!(mode_is_editable(&e, Role::Destination));
        assert_eq!(mode_label(e.mode, e.cast_mode), "subscriber");
        assert!(shows_multicast_fields(&e));
    }

    #[test]
    fn multicast_destination_keeps_its_mode() {
        let mut e = default_destination().base;
        set_cast_mode(&mut e, Role::Destination, CastMode::Multicast, &[]);
        assert_eq!(e.mode, EndpointMode::Client);
        assert_eq!(mode_label(e.mode, e.cast_mode), "publisher");
    }

    #[test]
    fn broadcast_uses_the_first_known_address() {
        let mut e = default_destination().base;
        let known = ["10.0.0.255".to_string()];
        set_cast_mode(&mut e, Role::Destination, CastMode::Broadcast, &known);
        assert_eq!(e.address, "10.0.0.255:5001");
        set_cast_mode(&mut e, Role::Destination, CastMode::Broadcast, &[]);
        assert_eq!(e.address, "255.255.255.255:5001");
        assert_eq!(host_input(&e), HostInput::BroadcastAddress);
        assert!(!cast_modes(Role::Source).contains(&CastMode::Broadcast));
    }

    #[test]
    fn back_to_unicast_restores_a_usable_host() {
        for (role, address) in [
            (Role::Source, "0.0.0.0:5001"),
            (Role::Destination, "127.0.0.1:5001"),
        ] {
            let mut e = default_destination().base;
            set_cast_mode(&mut e, role, CastMode::Multicast, &[]);
            set_cast_mode(&mut e, role, CastMode::Unicast, &[]);
            assert_eq!(e.address, address);
            assert!(protocol_is_editable(&e));
        }
    }

    #[test]
    fn mode_decides_host_input_and_reconnect_delay() {
        let mut e = default_destination().base;
        assert_eq!(host_input(&e), HostInput::Text);
        assert!(shows_reconnect_delay(&e));
        e.mode = EndpointMode::Server;
        assert_eq!(host_input(&e), HostInput::LocalAddress);
        assert!(!shows_reconnect_delay(&e));
    }

    #[test]
    fn multicast_interfaces_are_specific_ipv4_addresses() {
        let ips = ["0.0.0.0", "127.0.0.1", "::", "::1", "10.0.0.5"].map(String::from);
        assert_eq!(multicast_interfaces(&ips), ["127.0.0.1", "10.0.0.5"]);
    }
}
