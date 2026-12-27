// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon
//
// nexthop - TCP / UDP - Unicast / Multicast / Broadcast
// Architect: Patrick S Connallon
// Built by:  Anthropic Claude (Sonnet 4.6)

use crate::error::{RelayError, Result};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

// ── Top-level configuration ────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RelayConfig {
    pub general: GeneralConfig,
    /// Shared by every input that has no limit of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit: Option<RateLimitConfig>,
    pub routes: Vec<RouteConfig>,
}

/// One input and the outputs it feeds.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RouteConfig {
    #[serde(default = "defaults::enabled")]
    pub enabled: bool,
    pub source: EndpointConfig,
    /// Replaces the global rate limit for this input's destinations.
    /// Shared by those without a limit of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit: Option<RateLimitConfig>,
    pub destinations: Vec<DestConfig>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GeneralConfig {
    #[serde(default = "defaults::log_level")]
    pub log_level: String,
    #[serde(default = "defaults::stats_interval")]
    pub stats_interval_secs: u64,
    #[serde(default = "defaults::channel_capacity")]
    pub channel_capacity: usize,
    #[serde(default = "defaults::max_payload")]
    pub max_payload_size: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_port: Option<u16>,
    /// Bind address for the health/stats/metrics HTTP server.
    ///
    /// `None` (the default) binds **both** `0.0.0.0` and `::` so the
    /// server is reachable on every interface over IPv4 and IPv6.
    /// `Some("0.0.0.0")` restricts to IPv4 only; `Some("::")` restricts
    /// to IPv6 only; any specific IP (e.g. `"127.0.0.1"`) limits to
    /// that interface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_bind_addr: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RateLimitConfig {
    pub bytes_per_second: u64,
    #[serde(default = "defaults::burst")]
    pub burst_size: u64,
}

// ── Endpoint (source or destination) ───────────────────────────────

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct EndpointConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub protocol: Protocol,
    pub mode: EndpointMode,
    pub address: String,
    #[serde(default)]
    pub cast_mode: CastMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicast_interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicast_interface_index: Option<u32>,
    #[serde(default = "defaults::multicast_ttl")]
    pub multicast_ttl: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconnect_delay_ms: Option<u64>,
}

/// A destination endpoint.  Extends [`EndpointConfig`] with `overflow_policy`,
/// which only makes sense for outbound queues, not for the source.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct DestConfig {
    #[serde(flatten)]
    pub base: EndpointConfig,
    #[serde(default)]
    pub overflow_policy: OverflowPolicy,
    /// Per-destination rate limit. When set, it gates writes to this
    /// destination only and overrides the global `[rate_limit]` for
    /// this destination. When unset, the destination falls back to the
    /// global limiter (shared across all destinations without their
    /// own override). See MANUAL.md "Rate limiting" for the
    /// precedence rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit: Option<RateLimitConfig>,
    /// Optional ordered list of per-destination payload transforms. See
    /// `MANUAL.md` "Transforms" and ADR 0002. Transforms run on each
    /// payload after the source fan-out and before rate-limit
    /// acquisition; the pipeline is rebuilt (destination respawned)
    /// whenever this list changes across hot-reloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transforms: Vec<TransformConfig>,
}

/// One stage of a destination's transform pipeline. The `type` tag
/// selects the transform; remaining fields are transform-specific.
/// See ADR 0002.
#[derive(Debug, Clone, Hash, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransformConfig {
    /// Drop payloads strictly smaller than `n_bytes`. Payloads of
    /// exactly `n_bytes` pass.
    DropSmallerThan { n_bytes: usize },
    /// Drop payloads strictly larger than `n_bytes`. Payloads of
    /// exactly `n_bytes` pass.
    DropLargerThan { n_bytes: usize },
    /// Reverse byte order within each 16-bit word. Payloads whose
    /// length is not a multiple of 2 are dropped.
    // The derived name lacks the last underscore; earlier versions
    // accepted only that spelling.
    #[serde(rename = "byte_swap_16", alias = "byte_swap16")]
    ByteSwap16,
    /// Reverse byte order within each 32-bit word. Payloads whose
    /// length is not a multiple of 4 are dropped.
    #[serde(rename = "byte_swap_32", alias = "byte_swap32")]
    ByteSwap32,
    /// Prepend an 8-byte big-endian u64 timestamp to the payload.
    /// `clock` selects which clock source the timestamp is read from.
    PrependTimestamp { clock: TimestampClock },
    /// Match the payload against a byte regex; drop based on `action`.
    /// The pattern is compiled once at config-load time; a malformed
    /// pattern is rejected by [`RelayConfig::validate`] before any
    /// runtime tasks spawn.
    RegexFilter {
        pattern: String,
        action: RegexAction,
    },
}

/// Outcome selector for [`TransformConfig::RegexFilter`].
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RegexAction {
    /// Drop payloads whose bytes match the pattern.
    DropMatch,
    /// Drop payloads whose bytes do not match the pattern.
    DropNonMatch,
}

/// Clock source for [`TransformConfig::PrependTimestamp`].
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimestampClock {
    /// Nanoseconds since the Unix epoch (`SystemTime::now()`). Read
    /// from the system clock, so subject to NTP slews and manual
    /// changes. Payloads are dropped if the clock is before the
    /// Unix epoch.
    EpochNs,
    /// Nanoseconds since the transform's first use. Read from
    /// `Instant::now()` and anchored once on the first packet so
    /// every later timestamp is a non-decreasing offset from that
    /// anchor — independent of wall-clock adjustments.
    MonotonicNs,
}

impl std::ops::Deref for DestConfig {
    type Target = EndpointConfig;
    fn deref(&self) -> &EndpointConfig {
        &self.base
    }
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EndpointMode {
    Server,
    Client,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CastMode {
    #[default]
    Unicast,
    Broadcast,
    Multicast,
}

/// What to do when a destination's queue is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverflowPolicy {
    #[default]
    DropNewest,
    Block,
}

// ── Helpers ────────────────────────────────────────────────────────

impl EndpointConfig {
    pub fn socket_addr(&self) -> Result<SocketAddr> {
        self.address.parse::<SocketAddr>().map_err(Into::into)
    }

    /// Whether both would open the same socket or connection.
    pub fn is_same_endpoint(&self, other: &Self) -> bool {
        let key = |e: &Self| {
            (
                e.protocol,
                e.mode,
                e.address.clone(),
                e.cast_mode,
                e.multicast_interface.clone(),
                e.multicast_interface_index,
            )
        };
        key(self) == key(other)
    }

    pub fn display_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.address.clone())
    }

    pub fn reconnect_delay(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.reconnect_delay_ms.unwrap_or(2000))
    }
}

/// Shown for files written for nexthop 0.8 and older.
const OLD_FORMAT: &str = "this file has a single [source], the format of nexthop 0.8 and \
    older. Open it in the terminal interface (without --no-gui) to convert it, or see \
    \"Files from version 0.8 and older\" in MANUAL.md";

impl RelayConfig {
    /// Load and validate from a TOML file.
    pub fn from_file(path: &str) -> Result<Self> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| RelayError::Config(format!("cannot read '{path}': {e}")))?;
        let cfg = Self::parse(&content)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Parse without validating.
    pub fn parse(content: &str) -> Result<Self> {
        if is_old_format(content) {
            return Err(RelayError::Config(OLD_FORMAT.into()));
        }
        if has_top_level(content, &["source", "destinations"]) {
            return Err(RelayError::Config(
                "[source] and [[destinations]] have to be part of a [[routes]] entry".into(),
            ));
        }
        Ok(toml::from_str(content)?)
    }

    pub fn validate(&self) -> Result<()> {
        let err = |msg: String| Err(RelayError::Config(msg));
        if self.routes.is_empty() {
            return err("at least one [[routes]] entry is required".into());
        }
        for (i, route) in self.routes.iter().enumerate() {
            let label = route.label();
            if let Err(e) = route.validate() {
                let e = match e {
                    RelayError::Config(msg) => msg,
                    other => other.to_string(),
                };
                return err(format!("input '{label}': {e}"));
            }
            for earlier in &self.routes[..i] {
                if earlier.source.is_same_endpoint(&route.source) {
                    return err(format!(
                        "inputs '{}' and '{label}' use the same address",
                        earlier.label()
                    ));
                }
                if earlier.label() == label {
                    return err(format!("two inputs are named '{label}'"));
                }
            }
        }
        if !self.routes.iter().any(|route| route.enabled) {
            return err("every input is switched off (enabled = false)".into());
        }

        check_rate_limit(self.rate_limit.as_ref())?;

        if self.general.max_payload_size == 0 {
            return err("general.max_payload_size must be > 0".into());
        }

        if let Some(ref addr) = self.general.health_bind_addr {
            addr.parse::<std::net::IpAddr>().map_err(|e| {
                RelayError::Config(format!(
                    "general.health_bind_addr '{addr}' is not a valid IP address: {e}"
                ))
            })?;
        }

        Ok(())
    }
}

/// Whether this is a config from before routes, with one top-level source.
pub fn is_old_format(content: &str) -> bool {
    has_top_level(content, &["source", "destinations"]) && !has_top_level(content, &["routes"])
}

fn has_top_level(content: &str, keys: &[&str]) -> bool {
    toml::from_str::<toml::Table>(content).is_ok_and(|t| keys.iter().any(|k| t.contains_key(*k)))
}

/// Read a file for nexthop 0.8 or older as a config with a single input.
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub fn from_old_format(content: &str) -> Result<RelayConfig> {
    #[derive(Deserialize)]
    struct OldConfig {
        general: GeneralConfig,
        source: EndpointConfig,
        rate_limit: Option<RateLimitConfig>,
        destinations: Vec<DestConfig>,
    }
    let old: OldConfig = toml::from_str(content)?;
    let config = RelayConfig {
        general: old.general,
        rate_limit: old.rate_limit,
        routes: vec![RouteConfig {
            enabled: true,
            source: old.source,
            rate_limit: None,
            destinations: old.destinations,
        }],
    };
    config.validate()?;
    Ok(config)
}

fn check_rate_limit(rate: Option<&RateLimitConfig>) -> Result<()> {
    match rate {
        Some(rl) if rl.bytes_per_second == 0 => Err(RelayError::Config(
            "rate_limit.bytes_per_second must be > 0".into(),
        )),
        _ => Ok(()),
    }
}

/// The rules shared by sources and destinations. `what` names the endpoint.
fn check_endpoint(e: &EndpointConfig, what: &str) -> Result<()> {
    e.socket_addr().map_err(|err| {
        RelayError::Config(format!("{what}: invalid address '{}': {err}", e.address))
    })?;
    if e.protocol == Protocol::Tcp && e.cast_mode != CastMode::Unicast {
        return Err(RelayError::Config(format!(
            "{what}: broadcast/multicast requires protocol = \"udp\""
        )));
    }
    if e.cast_mode == CastMode::Multicast {
        if let Some(ref iface) = e.multicast_interface {
            if !iface.is_empty() && iface.parse::<std::net::Ipv4Addr>().is_err() {
                return Err(RelayError::Config(format!(
                    "{what}: multicast_interface '{iface}' is not a valid IPv4 address \
                     (use an IP address, not an interface name)"
                )));
            }
        }
    }
    Ok(())
}

impl RouteConfig {
    /// What the input is called in logs, statistics and messages: its
    /// name, or its protocol and address. Unique within a valid config.
    pub fn label(&self) -> String {
        self.source.name.clone().unwrap_or_else(|| {
            let protocol = match self.source.protocol {
                Protocol::Tcp => "tcp",
                Protocol::Udp => "udp",
            };
            format!("{protocol} {}", self.source.address)
        })
    }

    fn validate(&self) -> Result<()> {
        check_endpoint(&self.source, "source")?;
        check_rate_limit(self.rate_limit.as_ref())?;
        if self.destinations.is_empty() {
            return Err(RelayError::Config(
                "at least one [[routes.destinations]] entry is required".into(),
            ));
        }
        for (i, d) in self.destinations.iter().enumerate() {
            check_endpoint(d, &format!("destination[{i}]"))?;
            if d.rate_limit
                .as_ref()
                .is_some_and(|rl| rl.bytes_per_second == 0)
            {
                return Err(RelayError::Config(format!(
                    "destination[{i}]: rate_limit.bytes_per_second must be > 0"
                )));
            }
            for (j, t) in d.transforms.iter().enumerate() {
                if let TransformConfig::RegexFilter { pattern, .. } = t {
                    regex::bytes::Regex::new(pattern).map_err(|e| {
                        RelayError::Config(format!(
                            "destination[{i}].transforms[{j}]: regex_filter pattern '{pattern}' failed to compile: {e}"
                        ))
                    })?;
                }
            }
        }
        Ok(())
    }
}

// ── TOML serialisation ─────────────────────────────────────────────
//
// We build the TOML string manually instead of using toml::to_string_pretty
// because toml 0.8 does not reliably handle #[serde(flatten)] inside
// [[array-of-tables]] during serialisation.

fn toml_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn write_transform(out: &mut String, t: &TransformConfig) {
    out.push_str("\n[[routes.destinations.transforms]]\n");
    let fields = match t {
        TransformConfig::DropSmallerThan { n_bytes } => {
            format!("type = \"drop_smaller_than\"\nn_bytes = {n_bytes}\n")
        }
        TransformConfig::DropLargerThan { n_bytes } => {
            format!("type = \"drop_larger_than\"\nn_bytes = {n_bytes}\n")
        }
        TransformConfig::ByteSwap16 => "type = \"byte_swap_16\"\n".into(),
        TransformConfig::ByteSwap32 => "type = \"byte_swap_32\"\n".into(),
        TransformConfig::PrependTimestamp { clock } => {
            let clock = match clock {
                TimestampClock::EpochNs => "epoch_ns",
                TimestampClock::MonotonicNs => "monotonic_ns",
            };
            format!("type = \"prepend_timestamp\"\nclock = \"{clock}\"\n")
        }
        TransformConfig::RegexFilter { pattern, action } => {
            let action = match action {
                RegexAction::DropMatch => "drop_match",
                RegexAction::DropNonMatch => "drop_non_match",
            };
            let pattern = toml_str(pattern);
            format!("type = \"regex_filter\"\npattern = {pattern}\naction = \"{action}\"\n")
        }
    };
    out.push_str(&fields);
}

fn write_endpoint_fields(out: &mut String, e: &EndpointConfig) {
    if let Some(ref name) = e.name {
        out.push_str(&format!("name = {}\n", toml_str(name)));
    }
    let proto = match e.protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    };
    out.push_str(&format!("protocol = {}\n", toml_str(proto)));
    let mode = match e.mode {
        EndpointMode::Server => "server",
        EndpointMode::Client => "client",
    };
    out.push_str(&format!("mode = {}\n", toml_str(mode)));
    out.push_str(&format!("address = {}\n", toml_str(&e.address)));
    if e.cast_mode != CastMode::Unicast {
        let cast = match e.cast_mode {
            CastMode::Unicast => "unicast",
            CastMode::Broadcast => "broadcast",
            CastMode::Multicast => "multicast",
        };
        out.push_str(&format!("cast_mode = {}\n", toml_str(cast)));
    }
    if let Some(ref iface) = e.multicast_interface {
        out.push_str(&format!("multicast_interface = {}\n", toml_str(iface)));
    }
    if let Some(idx) = e.multicast_interface_index {
        out.push_str(&format!("multicast_interface_index = {idx}\n"));
    }
    if e.multicast_ttl != defaults::multicast_ttl() {
        out.push_str(&format!("multicast_ttl = {}\n", e.multicast_ttl));
    }
    if let Some(ms) = e.reconnect_delay_ms {
        out.push_str(&format!("reconnect_delay_ms = {ms}\n"));
    }
}

/// Serialise a [`RelayConfig`] to a TOML string suitable for writing to disk.
pub fn to_toml_string(cfg: &RelayConfig) -> String {
    let mut out = String::new();

    // [general]
    out.push_str("[general]\n");
    out.push_str(&format!(
        "log_level = {}\n",
        toml_str(&cfg.general.log_level)
    ));
    out.push_str(&format!(
        "stats_interval_secs = {}\n",
        cfg.general.stats_interval_secs
    ));
    out.push_str(&format!(
        "channel_capacity = {}\n",
        cfg.general.channel_capacity
    ));
    out.push_str(&format!(
        "max_payload_size = {}\n",
        cfg.general.max_payload_size
    ));
    if let Some(port) = cfg.general.health_port {
        out.push_str(&format!("health_port = {port}\n"));
    }
    if let Some(ref addr) = cfg.general.health_bind_addr {
        out.push_str(&format!("health_bind_addr = {}\n", toml_str(addr)));
    }
    out.push('\n');

    let rate_limit = |out: &mut String, header: &str, rl: &Option<RateLimitConfig>| {
        if let Some(rl) = rl {
            out.push_str(&format!(
                "{header}\nbytes_per_second = {}\nburst_size = {}\n\n",
                rl.bytes_per_second, rl.burst_size
            ));
        }
    };
    rate_limit(&mut out, "[rate_limit]", &cfg.rate_limit);

    for route in &cfg.routes {
        write_route(&mut out, route, rate_limit);
    }
    out
}

fn write_route(
    out: &mut String,
    route: &RouteConfig,
    rate_limit: impl Fn(&mut String, &str, &Option<RateLimitConfig>),
) {
    out.push_str("[[routes]]\n");
    if !route.enabled {
        out.push_str("enabled = false\n");
    }
    out.push_str("\n[routes.source]\n");
    write_endpoint_fields(out, &route.source);
    out.push('\n');
    rate_limit(out, "[routes.rate_limit]", &route.rate_limit);

    for dest in &route.destinations {
        out.push_str("[[routes.destinations]]\n");
        write_endpoint_fields(out, &dest.base);
        if dest.overflow_policy != OverflowPolicy::DropNewest {
            out.push_str("overflow_policy = \"block\"\n");
        }
        if let Some(ref rl) = dest.rate_limit {
            // Inline table keeps the dest grouped in array-of-tables.
            out.push_str(&format!(
                "rate_limit = {{ bytes_per_second = {}, burst_size = {} }}\n",
                rl.bytes_per_second, rl.burst_size
            ));
        }
        for transform in &dest.transforms {
            write_transform(out, transform);
        }
        out.push('\n');
    }
}

mod defaults {
    pub fn enabled() -> bool {
        true
    }
    pub fn log_level() -> String {
        "info".into()
    }
    pub fn stats_interval() -> u64 {
        30
    }
    pub fn channel_capacity() -> usize {
        1024
    }
    pub fn max_payload() -> usize {
        65535
    }
    pub fn multicast_ttl() -> u32 {
        16
    }
    pub fn burst() -> u64 {
        131_072
    }
}

// ── Unit tests ─────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_cfg(src_proto: &str, dst_proto: &str) -> String {
        format!(
            r#"
[general]
[[routes]]
[routes.source]
protocol = "{src_proto}"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol = "{dst_proto}"
mode     = "client"
address  = "127.0.0.1:20000"
"#
        )
    }

    /// Two inputs, with `edit` applied to the second.
    fn two_routes(edit: impl FnOnce(&mut RouteConfig)) -> RelayConfig {
        let mut cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "udp")).unwrap();
        let mut second = cfg.routes[0].clone();
        second.source.address = "127.0.0.1:10001".into();
        edit(&mut second);
        cfg.routes.push(second);
        cfg
    }

    fn problem(cfg: &RelayConfig) -> String {
        cfg.validate().unwrap_err().to_string()
    }

    #[test]
    fn several_inputs_are_valid_and_survive_saving() {
        let cfg = two_routes(|r| {
            r.enabled = false;
            r.source.name = Some("second".into());
            r.rate_limit = Some(RateLimitConfig {
                bytes_per_second: 5,
                burst_size: 6,
            });
        });
        cfg.validate().unwrap();
        assert_eq!(cfg.routes[0].label(), "tcp 127.0.0.1:10000");
        assert_eq!(cfg.routes[1].label(), "second");
        assert_eq!(RelayConfig::parse(&to_toml_string(&cfg)).unwrap(), cfg);
    }

    #[test]
    fn inputs_must_differ_in_address_and_name() {
        let cfg = two_routes(|r| {
            r.source.address = "127.0.0.1:10000".into();
            r.source.name = Some("other".into());
        });
        assert!(problem(&cfg).contains("use the same address"));

        let mut cfg = two_routes(|r| r.source.name = Some("x".into()));
        cfg.routes[0].source.name = Some("x".into());
        assert!(problem(&cfg).contains("two inputs are named 'x'"));

        // The same port over TCP and UDP is fine.
        let cfg = two_routes(|r| {
            r.source.address = "127.0.0.1:10000".into();
            r.source.protocol = Protocol::Udp;
        });
        cfg.validate().unwrap();
    }

    #[test]
    fn problems_name_the_input() {
        let cfg = two_routes(|r| r.destinations.clear());
        let text = problem(&cfg);
        assert!(text.contains("input 'tcp 127.0.0.1:10001'"), "{text}");
        let cfg = two_routes(|r| {
            r.rate_limit = Some(RateLimitConfig {
                bytes_per_second: 0,
                burst_size: 1,
            })
        });
        assert!(problem(&cfg).contains("bytes_per_second must be > 0"));
    }

    #[test]
    fn at_least_one_input_must_be_on() {
        let mut cfg = two_routes(|r| r.enabled = false);
        cfg.validate().unwrap();
        cfg.routes[0].enabled = false;
        assert!(problem(&cfg).contains("switched off"));
        cfg.routes.clear();
        assert!(problem(&cfg).contains("at least one [[routes]]"));
    }

    #[test]
    fn old_files_convert_without_losing_a_setting() {
        // The same settings in both forms, with every optional section.
        let new = "[general]\nlog_level = \"warn\"\nhealth_port = 9000\n\
                   [rate_limit]\nbytes_per_second = 7\n[[routes]]\n[routes.source]\n\
                   name = \"in\"\nprotocol = \"udp\"\nmode = \"server\"\n\
                   address = \"239.1.1.1:1\"\ncast_mode = \"multicast\"\n\
                   [[routes.destinations]]\nprotocol = \"udp\"\nmode = \"client\"\n\
                   address = \"127.0.0.1:2\"\noverflow_policy = \"block\"\n\
                   rate_limit = { bytes_per_second = 9 }\n\
                   [[routes.destinations.transforms]]\ntype = \"byte_swap_16\"\n\
                   [[routes.destinations]]\nprotocol = \"tcp\"\nmode = \"server\"\n\
                   address = \"127.0.0.1:3\"\n";
        let old = new.replace("[[routes]]\n", "").replace("routes.", "");
        assert!(is_old_format(&old));
        let expected = RelayConfig::parse(new).unwrap();
        assert_eq!(from_old_format(&old).unwrap(), expected);
    }

    #[test]
    fn old_files_get_an_explanation() {
        let old = "[general]\n[source]\nprotocol = \"udp\"\nmode = \"server\"\n\
                   address = \"127.0.0.1:1\"\n[[destinations]]\nprotocol = \"udp\"\n\
                   mode = \"client\"\naddress = \"127.0.0.1:2\"\n";
        let text = RelayConfig::parse(old).unwrap_err().to_string();
        assert!(text.contains("0.8 and older"), "{text}");
        assert!(!is_old_format(&minimal_cfg("udp", "udp")));

        // Converting a file with both would lose the routes.
        let both = format!(
            "{old}{}",
            minimal_cfg("udp", "udp").replace("[general]", "")
        );
        assert!(!is_old_format(&both));
        let text = RelayConfig::parse(&both).unwrap_err().to_string();
        assert!(text.contains("part of a [[routes]]"), "{text}");
    }

    #[test]
    fn parse_minimal_tcp_tcp() {
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "tcp")).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.routes[0].destinations.len(), 1);
    }

    #[test]
    fn parse_cross_protocol() {
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "udp")).unwrap();
        cfg.validate().unwrap();
    }

    #[test]
    fn reject_empty_destinations() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
"#;
        let result: std::result::Result<RelayConfig, _> = toml::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn reject_tcp_multicast_destination() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol  = "tcp"
mode      = "client"
address   = "127.0.0.1:20000"
cast_mode = "multicast"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn reject_tcp_multicast_source() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol  = "tcp"
mode      = "server"
address   = "127.0.0.1:10000"
cast_mode = "multicast"
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn reject_zero_rate() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[rate_limit]
bytes_per_second = 0
[[routes.destinations]]
protocol = "tcp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn default_values_applied() {
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("udp", "udp")).unwrap();
        assert_eq!(cfg.general.max_payload_size, 65535);
        assert_eq!(cfg.general.channel_capacity, 1024);
        assert_eq!(cfg.general.stats_interval_secs, 30);
    }

    #[test]
    fn roundtrip_toml() {
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "udp")).unwrap();
        let toml_str = to_toml_string(&cfg);
        let cfg2: RelayConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(cfg, cfg2);
    }

    fn default_endpoint() -> EndpointConfig {
        EndpointConfig {
            name: None,
            protocol: Protocol::Tcp,
            mode: EndpointMode::Server,
            address: "127.0.0.1:10000".into(),
            cast_mode: CastMode::Unicast,
            multicast_interface: None,
            multicast_interface_index: None,
            multicast_ttl: 2,
            reconnect_delay_ms: None,
        }
    }

    #[test]
    fn display_name_uses_name_field() {
        let e = EndpointConfig {
            name: Some("my-source".into()),
            ..default_endpoint()
        };
        assert_eq!(e.display_name(), "my-source");
    }

    #[test]
    fn display_name_falls_back_to_address() {
        let e = EndpointConfig {
            name: None,
            ..default_endpoint()
        };
        assert_eq!(e.display_name(), e.address);
    }

    #[test]
    fn reconnect_delay_default_is_2000ms() {
        let e = EndpointConfig {
            reconnect_delay_ms: None,
            ..default_endpoint()
        };
        assert_eq!(e.reconnect_delay(), std::time::Duration::from_millis(2000));
    }

    #[test]
    fn reconnect_delay_custom() {
        let e = EndpointConfig {
            reconnect_delay_ms: Some(500),
            ..default_endpoint()
        };
        assert_eq!(e.reconnect_delay(), std::time::Duration::from_millis(500));
    }

    #[test]
    fn socket_addr_parses_ipv4() {
        let e = EndpointConfig {
            address: "127.0.0.1:8080".into(),
            ..default_endpoint()
        };
        assert!(e.socket_addr().is_ok());
    }

    #[test]
    fn socket_addr_parses_ipv6() {
        let e = EndpointConfig {
            address: "[::1]:8080".into(),
            ..default_endpoint()
        };
        assert!(e.socket_addr().is_ok());
    }

    #[test]
    fn socket_addr_rejects_invalid() {
        let e = EndpointConfig {
            address: "not-an-address".into(),
            ..default_endpoint()
        };
        assert!(e.socket_addr().is_err());
    }

    #[test]
    fn reject_zero_max_payload() {
        let raw = r#"
[general]
max_payload_size = 0
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol = "tcp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn reject_invalid_multicast_iface_source() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "udp"
mode = "server"
address = "224.0.0.1:9000"
cast_mode = "multicast"
multicast_interface = "eth0"
[[routes.destinations]]
protocol = "udp"
mode = "client"
address = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn reject_invalid_multicast_iface_dest() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode = "server"
address = "127.0.0.1:10000"
[[routes.destinations]]
protocol = "udp"
mode = "client"
address = "224.0.0.1:9000"
cast_mode = "multicast"
multicast_interface = "eth0"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn from_file_missing_returns_error() {
        assert!(RelayConfig::from_file("/nonexistent/path/nexthop_test.toml").is_err());
    }

    #[test]
    fn reject_invalid_regex_filter_pattern() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "udp"
mode = "server"
address = "0.0.0.0:10000"
[[routes.destinations]]
protocol = "udp"
mode = "client"
address = "127.0.0.1:20000"

[[routes.destinations.transforms]]
type = "regex_filter"
pattern = "[unclosed"
action = "drop_match"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        let err = cfg
            .validate()
            .expect_err("malformed regex should fail validation");
        let msg = format!("{err}");
        assert!(
            msg.contains("regex_filter") && msg.contains("[unclosed"),
            "error should name the offending pattern: {msg}"
        );
    }

    #[test]
    fn byte_swap_names_match_the_manual_and_older_configs() {
        for (name, expected) in [
            ("byte_swap_16", TransformConfig::ByteSwap16),
            ("byte_swap16", TransformConfig::ByteSwap16),
            ("byte_swap_32", TransformConfig::ByteSwap32),
            ("byte_swap32", TransformConfig::ByteSwap32),
        ] {
            let parsed: TransformConfig = toml::from_str(&format!("type = \"{name}\"")).unwrap();
            assert_eq!(parsed, expected);
        }
    }

    #[test]
    fn accept_valid_regex_filter_pattern() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "udp"
mode = "server"
address = "0.0.0.0:10000"
[[routes.destinations]]
protocol = "udp"
mode = "client"
address = "127.0.0.1:20000"

[[routes.destinations.transforms]]
type = "regex_filter"
pattern = "^heartbeat:"
action = "drop_match"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        cfg.validate().expect("valid regex should pass validation");
    }

    #[test]
    fn toml_string_escapes_quotes_in_name() {
        let mut cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "tcp")).unwrap();
        cfg.routes[0].source.name = Some(r#"my "named" source"#.into());
        let s = to_toml_string(&cfg);
        let cfg2: RelayConfig = toml::from_str(&s).unwrap();
        assert_eq!(
            cfg2.routes[0].source.name.clone().unwrap(),
            r#"my "named" source"#
        );
    }

    #[test]
    fn dest_config_deref_reaches_base() {
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "tcp")).unwrap();
        let dest = &cfg.routes[0].destinations[0];
        assert!(dest.socket_addr().is_ok());
    }

    // ── Additional coverage ────────────────────────────────────────────

    #[test]
    fn cast_mode_default_is_unicast() {
        assert_eq!(CastMode::default(), CastMode::Unicast);
    }

    #[test]
    fn overflow_policy_default_is_drop_newest() {
        assert_eq!(OverflowPolicy::default(), OverflowPolicy::DropNewest);
    }

    #[test]
    fn reject_tcp_broadcast_source() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol  = "tcp"
mode      = "server"
address   = "0.0.0.0:10000"
cast_mode = "broadcast"
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn reject_tcp_broadcast_destination() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol  = "tcp"
mode      = "client"
address   = "127.0.0.1:20000"
cast_mode = "broadcast"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn valid_multicast_interface_ip_passes() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol             = "udp"
mode                 = "server"
address              = "224.0.0.1:9000"
cast_mode            = "multicast"
multicast_interface  = "192.168.1.1"
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn valid_multicast_dest_interface_ip_passes() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol             = "udp"
mode                 = "client"
address              = "224.0.0.1:9000"
cast_mode            = "multicast"
multicast_interface  = "10.0.0.1"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn toml_string_includes_rate_limit() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[rate_limit]
bytes_per_second = 1000000
burst_size       = 131072
[[routes.destinations]]
protocol = "tcp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        let out = to_toml_string(&cfg);
        assert!(
            out.contains("bytes_per_second"),
            "missing bytes_per_second:\n{out}"
        );
        assert!(out.contains("burst_size"), "missing burst_size:\n{out}");
        let cfg2: RelayConfig = toml::from_str(&out).unwrap();
        assert_eq!(cfg, cfg2);
    }

    #[test]
    fn toml_string_includes_health_port() {
        let raw = r#"
[general]
health_port = 9090
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol = "tcp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        let out = to_toml_string(&cfg);
        assert!(out.contains("health_port"), "missing health_port:\n{out}");
        let cfg2: RelayConfig = toml::from_str(&out).unwrap();
        assert_eq!(cfg.general.health_port, cfg2.general.health_port);
    }

    #[test]
    fn toml_string_includes_multicast_fields() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol              = "udp"
mode                  = "server"
address               = "224.0.0.1:9000"
cast_mode             = "multicast"
multicast_interface   = "192.168.1.1"
multicast_ttl         = 32
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        let out = to_toml_string(&cfg);
        let cfg2: RelayConfig = toml::from_str(&out).unwrap();
        assert_eq!(
            cfg.routes[0].source.cast_mode,
            cfg2.routes[0].source.cast_mode
        );
        assert_eq!(
            cfg.routes[0].source.multicast_interface,
            cfg2.routes[0].source.multicast_interface
        );
        assert_eq!(
            cfg.routes[0].source.multicast_ttl,
            cfg2.routes[0].source.multicast_ttl
        );
    }

    #[test]
    fn toml_string_includes_reconnect_delay() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol           = "tcp"
mode               = "client"
address            = "127.0.0.1:10000"
reconnect_delay_ms = 500
[[routes.destinations]]
protocol = "tcp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        let out = to_toml_string(&cfg);
        assert!(out.contains("reconnect_delay_ms"), "missing field:\n{out}");
        let cfg2: RelayConfig = toml::from_str(&out).unwrap();
        assert_eq!(
            cfg.routes[0].source.reconnect_delay_ms,
            cfg2.routes[0].source.reconnect_delay_ms
        );
    }

    #[test]
    fn toml_string_includes_overflow_block() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol         = "tcp"
mode             = "client"
address          = "127.0.0.1:20000"
overflow_policy  = "block"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        let out = to_toml_string(&cfg);
        assert!(
            out.contains("overflow_policy"),
            "missing overflow_policy:\n{out}"
        );
        let cfg2: RelayConfig = toml::from_str(&out).unwrap();
        assert_eq!(
            cfg.routes[0].destinations[0].overflow_policy,
            cfg2.routes[0].destinations[0].overflow_policy
        );
    }

    #[test]
    fn burst_default_is_131072() {
        // Verify defaults::burst() matches documented constant.
        assert_eq!(defaults::burst(), 131_072);
    }

    #[test]
    fn multicast_ttl_default_is_16() {
        assert_eq!(defaults::multicast_ttl(), 16);
    }

    #[test]
    fn multiple_destinations_roundtrip() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "udp"
mode     = "server"
address  = "0.0.0.0:5000"
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "10.0.0.1:5001"
[[routes.destinations]]
protocol = "tcp"
mode     = "client"
address  = "10.0.0.2:5002"
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "10.0.0.3:5003"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert_eq!(cfg.routes[0].destinations.len(), 3);
        let out = to_toml_string(&cfg);
        let cfg2: RelayConfig = toml::from_str(&out).unwrap();
        assert_eq!(cfg, cfg2);
    }

    #[test]
    fn dest_config_display_name_via_deref() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
name     = "my-dest"
protocol = "tcp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert_eq!(cfg.routes[0].destinations[0].display_name(), "my-dest");
    }

    #[test]
    fn dest_config_reconnect_delay_via_deref() {
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol = "tcp"
mode     = "server"
address  = "127.0.0.1:10000"
[[routes.destinations]]
protocol           = "tcp"
mode               = "client"
address            = "127.0.0.1:20000"
reconnect_delay_ms = 750
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert_eq!(
            cfg.routes[0].destinations[0].reconnect_delay(),
            std::time::Duration::from_millis(750)
        );
    }

    #[test]
    fn serde_protocol_lowercase() {
        let json = serde_json::to_string(&Protocol::Tcp).unwrap();
        assert_eq!(json, r#""tcp""#);
        let json = serde_json::to_string(&Protocol::Udp).unwrap();
        assert_eq!(json, r#""udp""#);
    }

    #[test]
    fn serde_endpoint_mode_lowercase() {
        assert_eq!(
            serde_json::to_string(&EndpointMode::Server).unwrap(),
            r#""server""#
        );
        assert_eq!(
            serde_json::to_string(&EndpointMode::Client).unwrap(),
            r#""client""#
        );
    }

    #[test]
    fn serde_cast_mode_lowercase() {
        assert_eq!(
            serde_json::to_string(&CastMode::Unicast).unwrap(),
            r#""unicast""#
        );
        assert_eq!(
            serde_json::to_string(&CastMode::Broadcast).unwrap(),
            r#""broadcast""#
        );
        assert_eq!(
            serde_json::to_string(&CastMode::Multicast).unwrap(),
            r#""multicast""#
        );
    }

    #[test]
    fn serde_overflow_policy_snake_case() {
        assert_eq!(
            serde_json::to_string(&OverflowPolicy::DropNewest).unwrap(),
            r#""drop_newest""#
        );
        assert_eq!(
            serde_json::to_string(&OverflowPolicy::Block).unwrap(),
            r#""block""#
        );
    }

    #[test]
    fn toml_str_helper_escapes_backslash_and_newline() {
        // Use to_toml_string to exercise escaping through a real round-trip.
        let mut cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "tcp")).unwrap();
        cfg.routes[0].source.name = Some("path\\to\nsomething".into());
        let s = to_toml_string(&cfg);
        let cfg2: RelayConfig = toml::from_str(&s).unwrap();
        assert_eq!(
            cfg2.routes[0].source.name.clone().unwrap(),
            "path\\to\nsomething"
        );
    }

    #[test]
    fn omitting_rate_limit_produces_no_section() {
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("tcp", "tcp")).unwrap();
        let out = to_toml_string(&cfg);
        assert!(!out.contains("[rate_limit]"), "unexpected section:\n{out}");
    }

    #[test]
    fn cast_mode_unicast_omitted_from_toml() {
        // unicast is default, should not appear in output
        let cfg: RelayConfig = toml::from_str(&minimal_cfg("udp", "udp")).unwrap();
        let out = to_toml_string(&cfg);
        assert!(!out.contains("cast_mode"), "unexpected field:\n{out}");
    }

    #[test]
    fn multicast_ttl_default_omitted_from_toml() {
        // default TTL (16) should be omitted (equality check in write_endpoint_fields)
        let raw = r#"
[general]
[[routes]]
[routes.source]
protocol   = "udp"
mode       = "server"
address    = "224.0.0.1:9000"
cast_mode  = "multicast"
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "127.0.0.1:20000"
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert_eq!(cfg.routes[0].source.multicast_ttl, 16);
        let out = to_toml_string(&cfg);
        assert!(
            !out.contains("multicast_ttl"),
            "default TTL should be omitted:\n{out}"
        );
    }

    // ── Property tests ─────────────────────────────────────────────
    //
    // The tabular tests above pin specific shapes; the strategies below
    // generate configs across the *valid* input domain and assert two
    // load-bearing invariants — round-trip stability of TOML
    // serialization, and parser robustness against arbitrary input.

    use proptest::prelude::*;

    fn log_level_strategy() -> impl Strategy<Value = String> {
        prop::sample::select(vec!["trace", "debug", "info", "warn", "error"])
            .prop_map(|s| s.to_string())
    }

    fn bind_addr_strategy() -> impl Strategy<Value = Option<String>> {
        prop::option::of(
            prop::sample::select(vec!["127.0.0.1", "0.0.0.0", "::1", "::"])
                .prop_map(|s| s.to_string()),
        )
    }

    fn general_strategy() -> impl Strategy<Value = GeneralConfig> {
        (
            log_level_strategy(),
            1u64..3600,
            1usize..2048,
            1usize..65_536,
            prop::option::of(1024u16..65535),
            bind_addr_strategy(),
        )
            .prop_map(
                |(
                    log_level,
                    stats_interval_secs,
                    channel_capacity,
                    max_payload_size,
                    health_port,
                    health_bind_addr,
                )| GeneralConfig {
                    log_level,
                    stats_interval_secs,
                    channel_capacity,
                    max_payload_size,
                    health_port,
                    health_bind_addr,
                },
            )
    }

    fn rate_limit_strategy() -> impl Strategy<Value = RateLimitConfig> {
        (1u64..1_000_000, 1u64..1_000_000).prop_map(|(bps, burst)| RateLimitConfig {
            bytes_per_second: bps,
            burst_size: burst,
        })
    }

    // Generate addresses we know the validator accepts: loopback IPv4 with
    // a non-zero port. Multicast / broadcast paths have a richer validation
    // surface and would need their own dedicated strategies to stay
    // round-trip-safe; the round-trip property here covers the common case.
    fn address_strategy() -> impl Strategy<Value = String> {
        (1u16..=u16::MAX).prop_map(|port| format!("127.0.0.1:{port}"))
    }

    fn name_strategy() -> impl Strategy<Value = Option<String>> {
        // ASCII letters/digits + a hyphen, so we never trip the TOML
        // string-escape edge cases that the manual serializer handles
        // (the round-trip property tests the parser/serializer pair, not
        // the escape implementation, which has dedicated tabular tests).
        prop::option::of("[A-Za-z0-9-]{1,16}".prop_map(|s| s.to_string()))
    }

    fn unicast_endpoint_strategy() -> impl Strategy<Value = EndpointConfig> {
        (
            name_strategy(),
            prop::sample::select(vec![Protocol::Tcp, Protocol::Udp]),
            prop::sample::select(vec![EndpointMode::Server, EndpointMode::Client]),
            address_strategy(),
            prop::option::of(100u64..10_000),
        )
            .prop_map(|(name, protocol, mode, address, reconnect_delay_ms)| {
                EndpointConfig {
                    name,
                    protocol,
                    mode,
                    address,
                    cast_mode: CastMode::Unicast,
                    multicast_interface: None,
                    multicast_interface_index: None,
                    multicast_ttl: defaults::multicast_ttl(),
                    reconnect_delay_ms,
                }
            })
    }

    fn transform_strategy() -> impl Strategy<Value = TransformConfig> {
        prop_oneof![
            (0usize..100_000).prop_map(|n_bytes| TransformConfig::DropSmallerThan { n_bytes }),
            (0usize..100_000).prop_map(|n_bytes| TransformConfig::DropLargerThan { n_bytes }),
            Just(TransformConfig::ByteSwap16),
            Just(TransformConfig::ByteSwap32),
            prop::sample::select(vec![TimestampClock::EpochNs, TimestampClock::MonotonicNs])
                .prop_map(|clock| TransformConfig::PrependTimestamp { clock }),
            (
                // Escapes that matter to both the regex and the TOML string.
                prop::sample::select(vec![
                    r"^\x00\d+",
                    "say \"hi\"",
                    "tab\tnl\ncr\r",
                    "\u{1}\u{7f}é"
                ]),
                prop::sample::select(vec![RegexAction::DropMatch, RegexAction::DropNonMatch]),
            )
                .prop_map(|(pattern, action)| TransformConfig::RegexFilter {
                    pattern: pattern.to_string(),
                    action,
                }),
        ]
    }

    fn dest_strategy() -> impl Strategy<Value = DestConfig> {
        (
            unicast_endpoint_strategy(),
            prop::sample::select(vec![OverflowPolicy::DropNewest, OverflowPolicy::Block]),
            prop::option::of(rate_limit_strategy()),
            prop::collection::vec(transform_strategy(), 0..4),
        )
            .prop_map(
                |(base, overflow_policy, rate_limit, transforms)| DestConfig {
                    base,
                    overflow_policy,
                    rate_limit,
                    transforms,
                },
            )
    }

    fn route_strategy() -> impl Strategy<Value = RouteConfig> {
        (
            any::<bool>(),
            unicast_endpoint_strategy(),
            prop::option::of(rate_limit_strategy()),
            prop::collection::vec(dest_strategy(), 1..4),
        )
            .prop_map(|(enabled, source, rate_limit, destinations)| RouteConfig {
                enabled,
                source,
                rate_limit,
                destinations,
            })
    }

    fn relay_config_strategy() -> impl Strategy<Value = RelayConfig> {
        (
            general_strategy(),
            prop::option::of(rate_limit_strategy()),
            prop::collection::vec(route_strategy(), 1..4),
        )
            .prop_map(|(general, rate_limit, mut routes)| {
                // At least one input has to be on.
                routes[0].enabled = true;
                RelayConfig {
                    general,
                    rate_limit,
                    routes,
                }
            })
    }

    proptest! {
        // Modest case count: the generators are cheap but each round-trip
        // does two TOML conversions, so 64 keeps the suite snappy.
        #![proptest_config(ProptestConfig { cases: 64, .. ProptestConfig::default() })]

        /// Any config produced by our strategy must survive
        /// `to_toml_string → toml::from_str` unchanged. This guards
        /// against drift between the hand-rolled emitter (`to_toml_string`)
        /// and the serde-derived parser.
        #[test]
        fn prop_valid_config_roundtrips_through_toml(cfg in relay_config_strategy()) {
            // Pre-condition: the strategy only emits configs the validator
            // accepts. Bail out cleanly if a future widening violates that
            // so the property failure points at the real issue.
            prop_assume!(cfg.validate().is_ok());
            let serialized = to_toml_string(&cfg);
            let parsed: RelayConfig = toml::from_str(&serialized)
                .map_err(|e| TestCaseError::fail(format!("re-parse failed: {e}\n--- TOML ---\n{serialized}")))?;
            prop_assert_eq!(cfg, parsed);
        }

        /// Arbitrary UTF-8 strings must never panic the parser. They will
        /// usually fail to parse — that's fine — but the failure must
        /// always come back as an `Err`, never an unwrap or arithmetic
        /// crash.
        #[test]
        fn prop_arbitrary_toml_does_not_panic(s in "\\PC{0,512}") {
            // Result intentionally discarded; the test passes if no
            // panic propagates out.
            let _ = toml::from_str::<RelayConfig>(&s);
        }

        /// `validate()` must reject every config whose
        /// `rate_limit.bytes_per_second` is zero, regardless of what
        /// the rest of the config looks like.
        #[test]
        fn prop_zero_global_rate_is_rejected(mut cfg in relay_config_strategy()) {
            cfg.rate_limit = Some(RateLimitConfig {
                bytes_per_second: 0,
                burst_size: 1,
            });
            prop_assert!(cfg.validate().is_err());
        }

        /// Same for per-destination rate limit: a zero rate on any
        /// destination must surface as a validation error.
        #[test]
        fn prop_zero_per_dest_rate_is_rejected(
            mut cfg in relay_config_strategy(),
            idx in 0usize..16,
        ) {
            let i = idx % cfg.routes[0].destinations.len();
            cfg.routes[0].destinations[i].rate_limit = Some(RateLimitConfig {
                bytes_per_second: 0,
                burst_size: 1,
            });
            prop_assert!(cfg.validate().is_err());
        }
    }
}
