// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! The Configuration tab: a form covering the config file.
//!
//! The rows are rebuilt from the config on every use, so a field appears
//! or disappears as soon as another one makes it relevant.

use super::theme::Theme;
use crate::addresses;
use crate::config::{
    EndpointConfig, EndpointMode, OverflowPolicy, Protocol, RateLimitConfig, RegexAction,
    RelayConfig, RouteConfig, TimestampClock, TransformConfig,
};
use crate::form::{self, HostInput, Role};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;
use std::collections::HashMap;

const LABEL_WIDTH: usize = 26;
const MIN_TEXT_WIDTH: usize = 24;

const PROTOCOLS: [Protocol; 2] = [Protocol::Udp, Protocol::Tcp];
const MODES: [EndpointMode; 2] = [EndpointMode::Server, EndpointMode::Client];
const OVERFLOW: [OverflowPolicy; 2] = [OverflowPolicy::DropNewest, OverflowPolicy::Block];
const LOG_LEVELS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];
const DEFAULT_INTERFACE: &str = "(default)";
const CLOCKS: [TimestampClock; 2] = [TimestampClock::EpochNs, TimestampClock::MonotonicNs];
const REGEX_ACTIONS: [RegexAction; 2] = [RegexAction::DropMatch, RegexAction::DropNonMatch];
const TRANSFORMS: [&str; 6] = [
    "drop if smaller",
    "drop if larger",
    "swap bytes (16-bit)",
    "swap bytes (32-bit)",
    "prepend timestamp",
    "filter by regex",
];
/// Extra entry on a transform's pick list.
const REMOVE_TRANSFORM: &str = "(remove)";

// ── Fields ─────────────────────────────────────────────────────────

/// One side of the relay: the source, or a destination by position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    Source,
    Dest(usize),
}

impl End {
    fn role(self) -> Role {
        match self {
            End::Source => Role::Source,
            End::Dest(_) => Role::Destination,
        }
    }
}

/// Whose rate limit: the one shared by all, this input's or a destination's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Limit {
    Global,
    Route,
    Dest(usize),
}

/// Everything in the form that can hold the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// Which input the form shows.
    Route,
    Enabled,
    AddRoute,
    RemoveRoute,
    Cast(End),
    Protocol(End),
    Mode(End),
    Host(End),
    Port(End),
    Name(End),
    Interface(End),
    InterfaceIndex(End),
    Ttl(End),
    Reconnect(End),
    /// A destination's summary line, which folds its fields.
    Summary(usize),
    Overflow(usize),
    Remove(usize),
    /// A transform, by destination and position, and its settings.
    Transform(usize, usize),
    TransformBytes(usize, usize),
    TransformClock(usize, usize),
    TransformPattern(usize, usize),
    TransformAction(usize, usize),
    AddTransform(usize),
    Add,
    LogLevel,
    StatsInterval,
    ChannelCapacity,
    MaxPayload,
    HealthPort,
    HealthBind,
    RateLimit(Limit),
    RateBytes(Limit),
    RateBurst(Limit),
    Save,
}

impl Field {
    /// Which destination the field belongs to.
    fn dest(self) -> Option<usize> {
        use Field::*;
        match self {
            Cast(End::Dest(i))
            | Protocol(End::Dest(i))
            | Mode(End::Dest(i))
            | Host(End::Dest(i))
            | Port(End::Dest(i))
            | Name(End::Dest(i))
            | Interface(End::Dest(i))
            | InterfaceIndex(End::Dest(i))
            | Ttl(End::Dest(i))
            | Reconnect(End::Dest(i))
            | Summary(i)
            | Overflow(i)
            | Remove(i)
            | Transform(i, _)
            | TransformBytes(i, _)
            | TransformClock(i, _)
            | TransformPattern(i, _)
            | TransformAction(i, _)
            | AddTransform(i) => Some(i),
            RateLimit(Limit::Dest(i)) | RateBytes(Limit::Dest(i)) | RateBurst(Limit::Dest(i)) => {
                Some(i)
            }
            _ => None,
        }
    }

    /// Whether the field is shared by all inputs.
    fn is_general(self) -> bool {
        use Field::*;
        matches!(
            self,
            LogLevel
                | StatsInterval
                | ChannelCapacity
                | MaxPayload
                | HealthPort
                | HealthBind
                | RateLimit(Limit::Global)
                | RateBytes(Limit::Global)
                | RateBurst(Limit::Global)
        )
    }

    fn label(self) -> &'static str {
        use Field::*;
        match self {
            Route => "Show input",
            Enabled => "Run this input",
            Cast(_) => "Cast mode",
            Protocol(_) => "Protocol",
            Mode(_) => "Mode",
            Host(_) => "Address",
            Port(_) => "Port",
            Name(_) => "Name",
            Interface(_) => "Multicast interface",
            InterfaceIndex(_) => "Interface index",
            Ttl(_) => "Multicast TTL",
            Reconnect(_) => "Reconnect delay (ms)",
            Overflow(_) => "When the queue is full",
            LogLevel => "Log level",
            StatsInterval => "Stats interval (s)",
            ChannelCapacity => "Queue size (messages)",
            MaxPayload => "Max payload (bytes)",
            HealthPort => "Health port",
            HealthBind => "Health address",
            RateLimit(Limit::Global) => "Limit the rate",
            RateLimit(_) => "Own rate limit",
            RateBytes(_) => "Bytes per second",
            RateBurst(_) => "Burst size (bytes)",
            Transform(..) => "Transform",
            TransformBytes(..) => "  Size (bytes)",
            TransformClock(..) => "  Clock",
            TransformPattern(..) => "  Pattern",
            TransformAction(..) => "  Drop",
            Summary(_) | Remove(_) | AddTransform(_) | Add | AddRoute | RemoveRoute | Save => "",
        }
    }

    /// Shown next to the field while it has the focus.
    fn help(self) -> &'static str {
        use Field::*;
        match self {
            Route => "←/→ for the next one, Delete to remove",
            Name(_) => "optional, used in logs and statistics",
            Reconnect(_) => "optional, 2000 if empty",
            HealthPort => "optional, off if empty",
            HealthBind => "optional, every interface if empty",
            InterfaceIndex(_) => "optional, chosen by the system if empty",
            Enabled => "off keeps it in the file without running it",
            RateLimit(Limit::Global) => "shared by inputs and destinations without their own",
            RateLimit(Limit::Route) => "for this input's destinations, instead of the global one",
            RateLimit(Limit::Dest(_)) => "instead of the input's or global one",
            Transform(..) => "Shift+↑/↓ to reorder, Delete to remove",
            Overflow(_) => "drop new messages, or make the source wait",
            Summary(_) => "Enter to show or hide, Delete to remove",
            _ => "",
        }
    }
}

/// How a field is shown and edited.
enum Widget {
    Text(String),
    Choice(String),
    Toggle(bool),
    Button(&'static str),
    Summary(String),
}

enum Row {
    Blank,
    Heading(&'static str),
    Field(Field),
    /// Shown for context, but set by another field.
    Locked(Field),
}

/// An open pick list.
struct Popup {
    field: Field,
    options: Vec<String>,
    selected: usize,
    /// Screen area of the options and the first one shown.
    area: Rect,
    first: usize,
}

/// A field and the input it is about, or `None` for a general setting.
type DraftKey = (Option<usize>, Field);

/// What the form asks the application to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Save,
}

pub struct ConfigForm {
    config: RelayConfig,
    /// The input being edited, by index.
    route: usize,
    /// The config as last loaded or saved.
    saved: RelayConfig,
    /// Text that is not a valid value yet, kept as typed, by input.
    drafts: HashMap<DraftKey, String>,
    /// Which destinations show all their fields.
    expanded: Vec<bool>,
    focus: Field,
    /// Position in the focused text, in characters.
    cursor: usize,
    /// The focused text is selected as a whole, so typing replaces it.
    selected: bool,
    popup: Option<Popup>,
    top: usize,
    /// Bring the focused row into view on the next draw.
    follow_focus: bool,
    /// Fields on screen in the last drawn frame.
    clickable: Vec<(Rect, Field)>,
}

impl ConfigForm {
    pub fn new(config: RelayConfig) -> Self {
        let mut form = Self {
            saved: config.clone(),
            expanded: Vec::new(),
            config,
            route: 0,
            drafts: HashMap::new(),
            focus: Field::Cast(End::Source),
            cursor: 0,
            selected: false,
            popup: None,
            top: 0,
            follow_focus: true,
            clickable: Vec::new(),
        };
        form.fold_destinations();
        form
    }

    /// Replace the contents, for example after the file changed on disk.
    pub fn load(&mut self, config: RelayConfig) {
        if config != self.config {
            // Keep showing the same input if it is still there.
            let shown = self.current().label();
            self.config = config.clone();
            let same = self.config.routes.iter().position(|r| r.label() == shown);
            self.route = same.unwrap_or(self.route.min(self.config.routes.len() - 1));
            self.drafts.clear();
            self.popup = None;
            self.fold_destinations();
            self.settle_focus();
        }
        self.saved = config;
    }

    /// The input being shown.
    fn current(&self) -> &RouteConfig {
        &self.config.routes[self.route]
    }

    fn current_mut(&mut self) -> &mut RouteConfig {
        &mut self.config.routes[self.route]
    }

    /// A copy of the form showing everything about one input.
    fn unfolded(&self, route: usize) -> Self {
        let mut copy = Self::new(self.config.clone());
        copy.show_route(route);
        copy.expanded.fill(true);
        copy.drafts = self.drafts.clone();
        copy
    }

    fn show_route(&mut self, route: usize) {
        self.route = route;
        self.fold_destinations();
    }

    fn draft_key(&self, field: Field) -> DraftKey {
        ((!field.is_general()).then_some(self.route), field)
    }

    /// Show a single destination in full, but only the summaries of more.
    fn fold_destinations(&mut self) {
        let n = self.current().destinations.len();
        self.expanded = vec![n == 1; n];
    }

    pub fn is_dirty(&self) -> bool {
        !self.drafts.is_empty() || self.config != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.config.clone();
    }

    /// The finished config, or the reason it cannot be used. Moves the
    /// focus to the first invalid field.
    pub fn finish(&mut self) -> Result<RelayConfig, String> {
        let first = (0..self.config.routes.len()).find_map(|route| {
            let all = self.unfolded(route);
            let mut fields = all.focusable().into_iter();
            fields.find_map(|f| Some((route, f, all.problem(f)?)))
        });
        if let Some((route, field, problem)) = first {
            if route != self.route {
                self.show_route(route);
            }
            if let Some(i) = field.dest() {
                self.expanded[i] = true;
            }
            self.focus_on(field);
            self.selected = false;
            let mut place = String::new();
            if self.config.routes.len() > 1 && !field.is_general() {
                place = format!("Input {}, ", route + 1);
            }
            if let Some(i) = field.dest() {
                place.push_str(&format!("Destination {}, ", i + 1));
            }
            return Err(format!("{place}{}: {problem}", field.label().trim()));
        }
        self.config.validate().map_err(|e| e.to_string())?;
        Ok(self.config.clone())
    }

    // ── Rows ───────────────────────────────────────────────────────

    fn endpoint(&self, end: End) -> &EndpointConfig {
        match end {
            End::Source => &self.current().source,
            End::Dest(i) => &self.current().destinations[i].base,
        }
    }

    fn endpoint_mut(&mut self, end: End) -> &mut EndpointConfig {
        match end {
            End::Source => &mut self.current_mut().source,
            End::Dest(i) => &mut self.current_mut().destinations[i].base,
        }
    }

    fn endpoint_rows(&self, end: End) -> Vec<Row> {
        let e = self.endpoint(end);
        let lockable = |field, editable| {
            if editable {
                Row::Field(field)
            } else {
                Row::Locked(field)
            }
        };
        let mut rows = vec![
            Row::Field(Field::Cast(end)),
            lockable(Field::Protocol(end), form::protocol_is_editable(e)),
            lockable(Field::Mode(end), form::mode_is_editable(e, end.role())),
            Row::Field(Field::Host(end)),
            Row::Field(Field::Port(end)),
            Row::Field(Field::Name(end)),
        ];
        if form::shows_multicast_fields(e) {
            // The relay uses an index for IPv6, an address and TTL for IPv4.
            if form::is_ipv6(e) {
                rows.push(Row::Field(Field::InterfaceIndex(end)));
            } else {
                rows.push(Row::Field(Field::Interface(end)));
                rows.push(Row::Field(Field::Ttl(end)));
            }
        }
        if form::shows_reconnect_delay(e) {
            rows.push(Row::Field(Field::Reconnect(end)));
        }
        rows
    }

    fn rate_rows(&self, limit: Limit) -> Vec<Row> {
        let mut rows = vec![Row::Field(Field::RateLimit(limit))];
        if self.rate(limit).is_some() {
            rows.extend([Field::RateBytes(limit), Field::RateBurst(limit)].map(Row::Field));
        }
        rows
    }

    fn transform_rows(&self, i: usize) -> Vec<Row> {
        let mut rows = Vec::new();
        for (j, t) in self.current().destinations[i].transforms.iter().enumerate() {
            rows.push(Row::Field(Field::Transform(i, j)));
            match t {
                TransformConfig::DropSmallerThan { .. }
                | TransformConfig::DropLargerThan { .. } => {
                    rows.push(Row::Field(Field::TransformBytes(i, j)));
                }
                TransformConfig::ByteSwap16 | TransformConfig::ByteSwap32 => {}
                TransformConfig::PrependTimestamp { .. } => {
                    rows.push(Row::Field(Field::TransformClock(i, j)));
                }
                TransformConfig::RegexFilter { .. } => {
                    rows.push(Row::Field(Field::TransformPattern(i, j)));
                    rows.push(Row::Field(Field::TransformAction(i, j)));
                }
            }
        }
        rows.push(Row::Field(Field::AddTransform(i)));
        rows
    }

    fn rate(&self, limit: Limit) -> &Option<RateLimitConfig> {
        match limit {
            Limit::Global => &self.config.rate_limit,
            Limit::Route => &self.current().rate_limit,
            Limit::Dest(i) => &self.current().destinations[i].rate_limit,
        }
    }

    fn rate_mut(&mut self, limit: Limit) -> &mut Option<RateLimitConfig> {
        match limit {
            Limit::Global => &mut self.config.rate_limit,
            Limit::Route => &mut self.current_mut().rate_limit,
            Limit::Dest(i) => &mut self.current_mut().destinations[i].rate_limit,
        }
    }

    fn transform(&self, i: usize, j: usize) -> &TransformConfig {
        &self.current().destinations[i].transforms[j]
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![
            Row::Heading("Input"),
            Row::Field(Field::Route),
            Row::Field(Field::Enabled),
        ];
        rows.extend(self.rate_rows(Limit::Route));
        rows.push(Row::Field(Field::AddRoute));
        if self.config.routes.len() > 1 {
            rows.push(Row::Field(Field::RemoveRoute));
        }
        rows.extend([Row::Blank, Row::Heading("Data source")]);
        rows.extend(self.endpoint_rows(End::Source));
        rows.extend([Row::Blank, Row::Heading("Data destinations")]);
        for i in 0..self.current().destinations.len() {
            rows.push(Row::Field(Field::Summary(i)));
            if self.expanded[i] {
                rows.extend(self.endpoint_rows(End::Dest(i)));
                rows.push(Row::Field(Field::Overflow(i)));
                rows.extend(self.rate_rows(Limit::Dest(i)));
                rows.extend(self.transform_rows(i));
                rows.push(Row::Field(Field::Remove(i)));
            }
        }
        rows.push(Row::Field(Field::Add));
        rows.extend([Row::Blank, Row::Heading("General settings")]);
        rows.extend(
            [
                Field::LogLevel,
                Field::StatsInterval,
                Field::ChannelCapacity,
                Field::MaxPayload,
                Field::HealthPort,
            ]
            .map(Row::Field),
        );
        let general = &self.config.general;
        if general.health_port.is_some() || general.health_bind_addr.is_some() {
            rows.push(Row::Field(Field::HealthBind));
        }
        rows.extend([Row::Blank, Row::Heading("Rate limit")]);
        rows.extend(self.rate_rows(Limit::Global));
        rows.extend([Row::Blank, Row::Field(Field::Save)]);
        rows
    }

    fn focusable(&self) -> Vec<Field> {
        self.rows()
            .into_iter()
            .filter_map(|row| match row {
                Row::Field(f) => Some(f),
                _ => None,
            })
            .collect()
    }

    // ── Values ─────────────────────────────────────────────────────

    fn widget(&self, field: Field) -> Widget {
        use Field::*;
        match field {
            Host(end) if form::host_input(self.endpoint(end)) != HostInput::Text => {
                Widget::Choice(self.value(field))
            }
            Route | Cast(_) | Protocol(_) | Mode(_) | Interface(_) | Overflow(_) | LogLevel
            | Transform(..) | TransformClock(..) | TransformAction(..) => {
                Widget::Choice(self.value(field))
            }
            RateLimit(limit) => Widget::Toggle(self.rate(limit).is_some()),
            Enabled => Widget::Toggle(self.current().enabled),
            AddRoute => Widget::Button("[ + Add an input ]"),
            RemoveRoute => Widget::Button("[ Remove this input ]"),
            Summary(i) => Widget::Summary(self.summary(i)),
            Remove(_) => Widget::Button("[ Remove this destination ]"),
            AddTransform(_) => Widget::Button("[ + Add a transform ]"),
            Add => Widget::Button("[ + Add a destination ]"),
            Save => Widget::Button("[ Save configuration ]"),
            _ => Widget::Text(self.text(field)),
        }
    }

    fn summary(&self, i: usize) -> String {
        let e = self.endpoint(End::Dest(i));
        let arrow = if self.expanded[i] { '▾' } else { '▸' };
        let dest = &self.current().destinations[i];
        let mut extras = String::new();
        if dest.rate_limit.is_some() {
            extras.push_str("  +rate limit");
        }
        if !dest.transforms.is_empty() {
            extras.push_str(&format!("  +{} transform", dest.transforms.len()));
            if dest.transforms.len() > 1 {
                extras.push('s');
            }
        }
        format!(
            "{arrow} {}. {:<5} {:<11} {:<10} {:<24} {}{extras}",
            i + 1,
            protocol_name(e.protocol),
            form::mode_label(e.mode, e.cast_mode),
            cast_name(e.cast_mode),
            e.address,
            e.name.as_deref().unwrap_or("")
        )
    }

    /// An input on the pick list. The number tells apart equal names.
    fn route_option(&self, i: usize) -> String {
        let route = &self.config.routes[i];
        let off = if route.enabled { "" } else { " (off)" };
        format!("{}. {}{off}", i + 1, route.label())
    }

    /// The text being edited: what was typed, even if not valid.
    fn text(&self, field: Field) -> String {
        match self.drafts.get(&self.draft_key(field)) {
            Some(draft) => draft.clone(),
            None => self.value(field),
        }
    }

    /// The field's current value in the config, as text.
    fn value(&self, field: Field) -> String {
        use Field::*;
        let optional = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_default();
        let general = &self.config.general;
        match field {
            Route => self.route_option(self.route),
            Cast(end) => cast_name(self.endpoint(end).cast_mode).into(),
            Protocol(end) => protocol_name(self.endpoint(end).protocol).into(),
            Mode(end) => {
                let e = self.endpoint(end);
                form::mode_label(e.mode, e.cast_mode).into()
            }
            Host(end) => form::split_address(&self.endpoint(end).address).0,
            Port(end) => form::split_address(&self.endpoint(end).address).1,
            Name(end) => self.endpoint(end).name.clone().unwrap_or_default(),
            Interface(end) => match &self.endpoint(end).multicast_interface {
                Some(ip) if !ip.is_empty() => ip.clone(),
                _ => DEFAULT_INTERFACE.into(),
            },
            InterfaceIndex(end) => {
                optional(self.endpoint(end).multicast_interface_index.map(u64::from))
            }
            Ttl(end) => self.endpoint(end).multicast_ttl.to_string(),
            Reconnect(end) => optional(self.endpoint(end).reconnect_delay_ms),
            Overflow(i) => overflow_name(self.current().destinations[i].overflow_policy).into(),
            LogLevel => general.log_level.clone(),
            StatsInterval => general.stats_interval_secs.to_string(),
            ChannelCapacity => general.channel_capacity.to_string(),
            MaxPayload => general.max_payload_size.to_string(),
            HealthPort => optional(general.health_port.map(u64::from)),
            HealthBind => general.health_bind_addr.clone().unwrap_or_default(),
            RateBytes(limit) => optional(self.rate(limit).as_ref().map(|r| r.bytes_per_second)),
            RateBurst(limit) => optional(self.rate(limit).as_ref().map(|r| r.burst_size)),
            Transform(i, j) => transform_name(self.transform(i, j)).into(),
            TransformBytes(i, j) => match self.transform(i, j) {
                TransformConfig::DropSmallerThan { n_bytes }
                | TransformConfig::DropLargerThan { n_bytes } => n_bytes.to_string(),
                _ => String::new(),
            },
            TransformClock(i, j) => match self.transform(i, j) {
                TransformConfig::PrependTimestamp { clock } => clock_name(*clock).into(),
                _ => String::new(),
            },
            TransformPattern(i, j) => match self.transform(i, j) {
                TransformConfig::RegexFilter { pattern, .. } => pattern.clone(),
                _ => String::new(),
            },
            TransformAction(i, j) => match self.transform(i, j) {
                TransformConfig::RegexFilter { action, .. } => action_name(*action).into(),
                _ => String::new(),
            },
            Enabled | AddRoute | RemoveRoute | RateLimit(_) | Summary(_) | Remove(_)
            | AddTransform(_) | Add | Save => String::new(),
        }
    }

    /// Store typed text in the config, or say why it is not valid.
    fn set_text(&mut self, field: Field, text: &str) -> Result<(), &'static str> {
        use Field::*;
        match field {
            Host(end) => {
                let e = self.endpoint_mut(end);
                if !form::host_is_valid(text, e.cast_mode) {
                    return Err(match e.cast_mode {
                        crate::config::CastMode::Multicast => "not a multicast IP address",
                        _ => "not an IP address",
                    });
                }
                let (_, port) = form::split_address(&e.address);
                e.address = form::join_address(text, &port);
            }
            Port(end) => {
                if !form::port_is_valid(text) {
                    return Err(PORT_RANGE);
                }
                let e = self.endpoint_mut(end);
                let (host, _) = form::split_address(&e.address);
                e.address = form::join_address(&host, text);
            }
            Name(end) => {
                self.endpoint_mut(end).name = (!text.is_empty()).then(|| text.to_owned());
            }
            Ttl(end) => match text.parse() {
                Ok(ttl @ 1..=255) => self.endpoint_mut(end).multicast_ttl = ttl,
                _ => return Err("must be from 1 to 255"),
            },
            InterfaceIndex(end) => {
                self.endpoint_mut(end).multicast_interface_index = match text {
                    "" => None,
                    _ => Some(whole_number(text, 0)?),
                };
            }
            HealthBind => {
                self.config.general.health_bind_addr = match text {
                    "" => None,
                    _ if text.parse::<std::net::IpAddr>().is_ok() => Some(text.to_owned()),
                    _ => return Err("not an IP address"),
                };
            }
            TransformBytes(i, j) => {
                let n = whole_number(text, 0)?;
                if let TransformConfig::DropSmallerThan { n_bytes }
                | TransformConfig::DropLargerThan { n_bytes } =
                    &mut self.current_mut().destinations[i].transforms[j]
                {
                    *n_bytes = n;
                }
            }
            TransformPattern(i, j) => {
                if text.is_empty() {
                    return Err("enter a pattern");
                }
                if regex::bytes::Regex::new(text).is_err() {
                    return Err("not a valid regular expression");
                }
                if let TransformConfig::RegexFilter { pattern, .. } =
                    &mut self.current_mut().destinations[i].transforms[j]
                {
                    *pattern = text.to_owned();
                }
            }
            Reconnect(end) => {
                self.endpoint_mut(end).reconnect_delay_ms = match text {
                    "" => None,
                    _ => Some(whole_number(text, 0)?),
                };
            }
            StatsInterval => self.config.general.stats_interval_secs = whole_number(text, 1)?,
            ChannelCapacity => self.config.general.channel_capacity = whole_number(text, 1)?,
            MaxPayload => self.config.general.max_payload_size = whole_number(text, 1)?,
            HealthPort => {
                self.config.general.health_port = match text {
                    "" => None,
                    _ if form::port_is_valid(text) => text.parse().ok(),
                    _ => return Err(PORT_RANGE),
                };
            }
            RateBytes(limit) | RateBurst(limit) => {
                let n = whole_number(text, 1)?;
                if let Some(rate) = self.rate_mut(limit) {
                    if field == RateBytes(limit) {
                        rate.bytes_per_second = n;
                    } else {
                        rate.burst_size = n;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Why the field's text is not valid, if it is not.
    fn problem(&self, field: Field) -> Option<&'static str> {
        let draft = match self.drafts.get(&self.draft_key(field)) {
            Some(draft) => draft.as_str(),
            // A new regex filter starts out empty. That would match, and
            // drop, every message, so a pattern has to be entered.
            None if matches!(field, Field::TransformPattern(..))
                && self.value(field).is_empty() =>
            {
                ""
            }
            None => return None,
        };
        // Checks against a copy; a draft is by definition not stored.
        self.unfolded(self.route).set_text(field, draft).err()
    }

    fn options(&self, field: Field) -> Vec<String> {
        use Field::*;
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        let current = self.value(field);
        let mut options: Vec<String> = match field {
            Route => (0..self.config.routes.len())
                .map(|i| self.route_option(i))
                .collect(),
            Cast(end) => form::cast_modes(end.role())
                .iter()
                .map(|c| cast_name(*c).into())
                .collect(),
            Protocol(_) => PROTOCOLS.map(|p| protocol_name(p).into()).into(),
            Mode(end) => {
                let cast = self.endpoint(end).cast_mode;
                MODES.map(|m| form::mode_label(m, cast).into()).into()
            }
            Host(end) => match form::host_input(self.endpoint(end)) {
                HostInput::BroadcastAddress => addresses::broadcast_ips(),
                _ => addresses::local_ips(),
            },
            Interface(_) => {
                let mut list = vec![DEFAULT_INTERFACE.to_string()];
                list.extend(form::multicast_interfaces(&addresses::local_ips()));
                list
            }
            Overflow(_) => OVERFLOW.map(|o| overflow_name(o).into()).into(),
            LogLevel => names(&LOG_LEVELS),
            Transform(..) => {
                let mut list: Vec<String> = names(&TRANSFORMS);
                list.push(REMOVE_TRANSFORM.into());
                list
            }
            TransformClock(..) => CLOCKS.map(|c| clock_name(c).into()).into(),
            TransformAction(..) => REGEX_ACTIONS.map(|a| action_name(a).into()).into(),
            _ => Vec::new(),
        };
        // Keep a value from the file that is not on the usual list, such
        // as an address this machine does not have right now.
        if !options.contains(&current) {
            options.insert(0, current);
        }
        options
    }

    fn choose(&mut self, field: Field, option: &str) {
        use Field::*;
        match field {
            Route => {
                let routes = 0..self.config.routes.len();
                if let Some(i) = routes.into_iter().find(|i| self.route_option(*i) == option) {
                    self.show_route(i);
                }
            }
            Cast(end) => {
                let casts = form::cast_modes(end.role());
                if let Some(cast) = casts.iter().find(|c| cast_name(**c) == option) {
                    if self.endpoint(end).cast_mode != *cast {
                        let broadcast = addresses::broadcast_ips();
                        form::set_cast_mode(self.endpoint_mut(end), end.role(), *cast, &broadcast);
                        self.drafts.remove(&self.draft_key(Host(end)));
                    }
                }
            }
            Protocol(end) => {
                if let Some(p) = PROTOCOLS.iter().find(|p| protocol_name(**p) == option) {
                    self.endpoint_mut(end).protocol = *p;
                }
            }
            Mode(end) => {
                let cast = self.endpoint(end).cast_mode;
                if let Some(m) = MODES.iter().find(|m| form::mode_label(**m, cast) == option) {
                    self.endpoint_mut(end).mode = *m;
                    // The address may have become a pick list.
                    self.drafts.remove(&self.draft_key(Host(end)));
                }
            }
            Host(end) => {
                let _ = self.set_text(Host(end), option);
            }
            Interface(end) => {
                self.endpoint_mut(end).multicast_interface =
                    (option != DEFAULT_INTERFACE).then(|| option.to_owned());
            }
            Overflow(i) => {
                if let Some(o) = OVERFLOW.iter().find(|o| overflow_name(**o) == option) {
                    self.current_mut().destinations[i].overflow_policy = *o;
                }
            }
            LogLevel => self.config.general.log_level = option.to_owned(),
            Transform(i, j) if option == REMOVE_TRANSFORM => self.remove_transform(i, j),
            Transform(i, j) => {
                if option != transform_name(self.transform(i, j)) {
                    // Switching between the two size limits keeps the size.
                    let n_bytes = match self.transform(i, j) {
                        TransformConfig::DropSmallerThan { n_bytes }
                        | TransformConfig::DropLargerThan { n_bytes } => Some(*n_bytes),
                        _ => None,
                    };
                    if let Some(new) = new_transform(option, n_bytes) {
                        self.current_mut().destinations[i].transforms[j] = new;
                        self.forget_transform_drafts(i);
                    }
                }
            }
            TransformClock(i, j) => {
                if let TransformConfig::PrependTimestamp { clock } =
                    &mut self.current_mut().destinations[i].transforms[j]
                {
                    if let Some(c) = CLOCKS.iter().find(|c| clock_name(**c) == option) {
                        *clock = *c;
                    }
                }
            }
            TransformAction(i, j) => {
                if let TransformConfig::RegexFilter { action, .. } =
                    &mut self.current_mut().destinations[i].transforms[j]
                {
                    if let Some(a) = REGEX_ACTIONS.iter().find(|a| action_name(**a) == option) {
                        *action = *a;
                    }
                }
            }
            _ => {}
        }
        self.drop_hidden_drafts();
    }

    /// Forget invalid text in fields that no longer apply; it could not be
    /// seen or corrected.
    fn drop_hidden_drafts(&mut self) {
        let applicable = self.unfolded(self.route).focusable();
        let shown = self.route;
        self.drafts.retain(|(route, field), _| {
            route.is_some_and(|r| r != shown) || applicable.contains(field)
        });
    }

    /// Fields are identified by position, so when transforms change place
    /// their invalid text would end up on the wrong one.
    fn forget_transform_drafts(&mut self, dest: usize) {
        let shown = Some(self.route);
        self.drafts.retain(|(route, field), _| {
            *route != shown
                || !matches!(field, Field::TransformBytes(i, _) | Field::TransformPattern(i, _) if *i == dest)
        });
    }

    fn remove_transform(&mut self, i: usize, j: usize) {
        self.current_mut().destinations[i].transforms.remove(j);
        self.forget_transform_drafts(i);
        let left = self.current().destinations[i].transforms.len();
        self.focus_on(match left {
            0 => Field::AddTransform(i),
            _ => Field::Transform(i, j.min(left - 1)),
        });
    }

    /// Move the focused transform earlier or later in its pipeline.
    fn move_transform(&mut self, by: isize) {
        let Field::Transform(i, j) = self.focus else {
            return;
        };
        let transforms = &mut self.current_mut().destinations[i].transforms;
        let to = j.saturating_add_signed(by).min(transforms.len() - 1);
        transforms.swap(j, to);
        self.forget_transform_drafts(i);
        self.focus_on(Field::Transform(i, to));
    }

    // ── Focus ──────────────────────────────────────────────────────

    fn focus_on(&mut self, field: Field) {
        self.focus = field;
        self.cursor = self.text(field).chars().count();
        self.selected = true;
        self.follow_focus = true;
    }

    /// Where typing goes: the text and cursor, emptied if it was selected.
    fn take_text(&mut self) -> (Vec<char>, usize) {
        if std::mem::take(&mut self.selected) {
            return (Vec::new(), 0);
        }
        let text: Vec<char> = self.text(self.focus).chars().collect();
        let at = self.cursor.min(text.len());
        (text, at)
    }

    fn move_cursor(&mut self, to: usize) {
        self.selected = false;
        self.cursor = to.min(self.text(self.focus).chars().count());
    }

    fn move_focus(&mut self, by: isize) {
        let fields = self.focusable();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = at.saturating_add_signed(by).min(fields.len() - 1);
        self.focus_on(fields[next]);
    }

    /// Move the focus off a field that is no longer there.
    fn settle_focus(&mut self) {
        let fields = self.focusable();
        if !fields.contains(&self.focus) {
            let fallback = self
                .focus
                .dest()
                .map(|i| i.min(self.current().destinations.len().saturating_sub(1)))
                .map(Field::Summary)
                .filter(|f| fields.contains(f))
                .unwrap_or(Field::Cast(End::Source));
            self.focus_on(fallback);
        }
        self.cursor = self.cursor.min(self.text(self.focus).chars().count());
    }

    // ── Input ──────────────────────────────────────────────────────

    pub fn on_key(&mut self, key: KeyEvent) -> Option<Request> {
        if self.popup.is_some() {
            self.on_popup_key(key.code);
            return None;
        }
        let is_text = matches!(self.widget(self.focus), Widget::Text(_));
        let is_choice = matches!(self.widget(self.focus), Widget::Choice(_));
        match key.code {
            KeyCode::Up if key.modifiers == KeyModifiers::SHIFT => self.move_transform(-1),
            KeyCode::Down if key.modifiers == KeyModifiers::SHIFT => self.move_transform(1),
            KeyCode::Up | KeyCode::BackTab => self.move_focus(-1),
            KeyCode::Down | KeyCode::Tab => self.move_focus(1),
            KeyCode::PageUp => self.move_focus(-10),
            KeyCode::PageDown => self.move_focus(10),
            KeyCode::Enter if is_text => self.move_focus(1),
            KeyCode::Enter => return self.activate(),
            KeyCode::Char(c)
                if is_text
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.insert(&c.to_string());
            }
            KeyCode::Char(' ') => return self.activate(),
            KeyCode::Left if is_text => self.move_cursor(self.cursor.saturating_sub(1)),
            KeyCode::Right if is_text => self.move_cursor(self.cursor + 1),
            KeyCode::Home if is_text => self.move_cursor(0),
            KeyCode::End if is_text => self.move_cursor(usize::MAX),
            KeyCode::Backspace | KeyCode::Delete if is_text && self.selected => {
                self.selected = false;
                self.store(String::new());
            }
            KeyCode::Backspace if is_text && self.cursor > 0 => self.erase(self.cursor - 1),
            KeyCode::Delete if is_text => self.erase(self.cursor),
            KeyCode::Left if is_choice => self.step_choice(-1),
            KeyCode::Right if is_choice => self.step_choice(1),
            KeyCode::Delete => match self.focus {
                Field::Summary(i) => self.remove_destination(i),
                Field::Route if self.config.routes.len() > 1 => self.remove_route(),
                Field::Transform(i, j) => self.remove_transform(i, j),
                _ => {}
            },
            _ => {}
        }
        None
    }

    /// Insert pasted text into the focused field.
    pub fn on_paste(&mut self, text: &str) {
        if self.popup.is_none() && matches!(self.widget(self.focus), Widget::Text(_)) {
            self.insert(text.trim());
        }
    }

    fn insert(&mut self, new: &str) {
        let new: Vec<char> = new.chars().filter(|c| !c.is_control()).collect();
        if new.is_empty() {
            return;
        }
        let (mut text, at) = self.take_text();
        text.splice(at..at, new.iter().copied());
        self.cursor = at + new.len();
        self.store(text.into_iter().collect());
    }

    fn erase(&mut self, at: usize) {
        let mut text: Vec<char> = self.text(self.focus).chars().collect();
        if at < text.len() {
            text.remove(at);
            self.cursor = at;
            self.store(text.into_iter().collect());
        }
    }

    fn store(&mut self, text: String) {
        let field = self.focus;
        if self.set_text(field, &text).is_ok() {
            self.drafts.remove(&self.draft_key(field));
        } else {
            self.drafts.insert(self.draft_key(field), text);
        }
        // The stored form can be shorter, such as "7" for "07".
        self.cursor = self.cursor.min(self.text(field).chars().count());
        self.follow_focus = true;
    }

    /// Enter, Space or a click on the focused field.
    fn activate(&mut self) -> Option<Request> {
        match self.focus {
            Field::Summary(i) => self.expanded[i] = !self.expanded[i],
            Field::Remove(i) => self.remove_destination(i),
            Field::Enabled => {
                let route = self.current_mut();
                route.enabled = !route.enabled;
            }
            Field::AddRoute => {
                self.config.routes.push(form::new_route(&self.config));
                self.show_route(self.config.routes.len() - 1);
                self.focus_on(Field::Cast(End::Source));
            }
            Field::RemoveRoute => self.remove_route(),
            Field::Add => {
                self.current_mut()
                    .destinations
                    .push(form::default_destination());
                self.expanded.push(true);
                let new = self.current().destinations.len() - 1;
                self.focus_on(Field::Cast(End::Dest(new)));
            }
            Field::RateLimit(limit) => {
                // Bring back the saved limits rather than the defaults.
                let source = &self.current().source;
                let route = self.saved.routes.iter().find(|r| r.source == *source);
                let saved = match limit {
                    Limit::Global => self.saved.rate_limit.clone(),
                    Limit::Route => route.and_then(|r| r.rate_limit.clone()),
                    Limit::Dest(i) => route
                        .and_then(|r| r.destinations.get(i))
                        .and_then(|d| d.rate_limit.clone()),
                };
                let rate = self.rate_mut(limit);
                *rate = match rate {
                    Some(_) => None,
                    None => saved.or_else(|| Some(form::default_rate_limit())),
                };
                self.drop_hidden_drafts();
            }
            Field::AddTransform(i) => {
                let transforms = &mut self.current_mut().destinations[i].transforms;
                transforms.push(TransformConfig::DropSmallerThan { n_bytes: 1 });
                let new = transforms.len() - 1;
                self.focus_on(Field::Transform(i, new));
            }
            Field::Save => return Some(Request::Save),
            field => {
                if let Widget::Choice(current) = self.widget(field) {
                    let options = self.options(field);
                    self.popup = Some(Popup {
                        field,
                        selected: options.iter().position(|o| *o == current).unwrap_or(0),
                        options,
                        area: Rect::ZERO,
                        first: 0,
                    });
                }
            }
        }
        None
    }

    fn remove_route(&mut self) {
        let gone = self.route;
        self.config.routes.remove(gone);
        // Later inputs move up by one, and their invalid text with them.
        self.drafts = std::mem::take(&mut self.drafts)
            .into_iter()
            .filter(|((route, _), _)| *route != Some(gone))
            .map(|((route, field), text)| {
                let route = route.map(|r| if r > gone { r - 1 } else { r });
                ((route, field), text)
            })
            .collect();
        self.show_route(gone.min(self.config.routes.len() - 1));
        self.focus_on(Field::Route);
    }

    fn remove_destination(&mut self, i: usize) {
        self.current_mut().destinations.remove(i);
        self.expanded.remove(i);
        // Fields are identified by position, so drafts after the removed
        // destination would end up on the wrong one.
        let shown = Some(self.route);
        self.drafts
            .retain(|(route, f), _| *route != shown || f.dest().is_none_or(|d| d < i));
        self.focus = Field::Summary(i);
        self.settle_focus();
        self.follow_focus = true;
    }

    fn step_choice(&mut self, by: isize) {
        let mut options = self.options(self.focus);
        // Removing takes a deliberate choice from the list.
        options.retain(|o| o != REMOVE_TRANSFORM);
        let current = self.value(self.focus);
        let at = options.iter().position(|o| *o == current).unwrap_or(0);
        let next = at.saturating_add_signed(by).min(options.len() - 1);
        self.choose(self.focus, &options[next]);
    }

    fn on_popup_key(&mut self, code: KeyCode) {
        let Some(popup) = &mut self.popup else { return };
        let last = popup.options.len() - 1;
        match code {
            KeyCode::Up => popup.selected = popup.selected.saturating_sub(1),
            KeyCode::Down => popup.selected = (popup.selected + 1).min(last),
            KeyCode::Home | KeyCode::PageUp => popup.selected = 0,
            KeyCode::End | KeyCode::PageDown => popup.selected = last,
            KeyCode::Enter | KeyCode::Char(' ') => self.accept_popup(),
            KeyCode::Esc | KeyCode::Tab | KeyCode::BackTab => self.popup = None,
            _ => {}
        }
    }

    fn accept_popup(&mut self) {
        if let Some(popup) = self.popup.take() {
            self.choose(popup.field, &popup.options[popup.selected]);
        }
    }

    pub fn has_popup(&self) -> bool {
        self.popup.is_some()
    }

    pub fn on_click(&mut self, at: Position) -> Option<Request> {
        if let Some(popup) = &mut self.popup {
            if popup.area.contains(at) {
                popup.selected = popup.first + usize::from(at.y - popup.area.y);
                self.accept_popup();
            } else {
                self.popup = None;
            }
            return None;
        }
        let (_, field) = *self.clickable.iter().find(|(area, _)| area.contains(at))?;
        self.focus_on(field);
        self.selected = false;
        match self.widget(field) {
            Widget::Text(_) => None,
            _ => self.activate(),
        }
    }

    pub fn scroll(&mut self, by: isize) {
        match &mut self.popup {
            Some(popup) => {
                let last = popup.options.len() - 1;
                popup.selected = popup.selected.saturating_add_signed(by).min(last);
            }
            None => self.top = self.top.saturating_add_signed(by * 3),
        }
    }

    // ── Drawing ────────────────────────────────────────────────────

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        self.clickable.clear();
        let rows = self.rows();
        let height = usize::from(area.height);
        let focused_row = rows
            .iter()
            .position(|r| matches!(r, Row::Field(f) if *f == self.focus))
            .unwrap_or(0);
        if self.follow_focus && height > 0 {
            // Also show the heading above the first field of a section.
            let above = focused_row.saturating_sub(1);
            self.top = self
                .top
                .min(above)
                .max((focused_row + 1).saturating_sub(height));
        }
        self.follow_focus = false;
        self.top = self.top.min(rows.len().saturating_sub(height));

        let mut focused_line = Rect::ZERO;
        for (row, y) in rows.iter().skip(self.top).zip(area.top()..area.bottom()) {
            let line = Rect::new(area.x, y, area.width, 1);
            match row {
                Row::Blank => {}
                Row::Heading(text) => {
                    frame.render_widget(Span::styled(*text, theme.accent), line);
                }
                Row::Locked(field) => {
                    let text = format!("    {:<LABEL_WIDTH$}{}", field.label(), self.value(*field));
                    frame.render_widget(Span::styled(text, theme.muted), line);
                }
                Row::Field(field) => {
                    if *field == self.focus {
                        focused_line = line;
                    }
                    self.draw_field(frame, line, *field, theme);
                    self.clickable.push((line, *field));
                }
            }
        }
        self.draw_popup(frame, area, focused_line, theme);
    }

    fn draw_field(&self, frame: &mut Frame, line: Rect, field: Field, theme: &Theme) {
        let focused = field == self.focus && self.popup.is_none();
        let problem = self.problem(field);
        let editing = !self.selected && matches!(self.widget(field), Widget::Text(_));
        let style = match (focused, problem) {
            (true, _) if editing => theme.editing,
            (true, _) => theme.selected,
            (false, Some(_)) => theme.bad,
            (false, None) => theme.base,
        };
        let label = match self.widget(field) {
            Widget::Summary(_) => "  ".to_string(),
            Widget::Button(_) => "    ".to_string(),
            _ => {
                let label = match field {
                    Field::Transform(_, j) => format!("Transform {}", j + 1),
                    _ => field.label().to_string(),
                };
                format!("    {label:<LABEL_WIDTH$}")
            }
        };
        let value_x = label.chars().count() as u16;
        let value = match self.widget(field) {
            Widget::Text(text) => {
                let room = usize::from(line.width.saturating_sub(value_x + 1));
                let cursor = if focused { self.cursor } else { 0 };
                let (shown, column) = visible_part(&text, cursor, room);
                if focused && column < line.width.saturating_sub(value_x) {
                    frame.set_cursor_position((line.x + value_x + column, line.y));
                }
                format!("{shown:<MIN_TEXT_WIDTH$}")
            }
            Widget::Choice(text) => format!("{text} ▾"),
            Widget::Toggle(on) => (if on { "[x] yes" } else { "[ ] no" }).to_string(),
            Widget::Button(text) => text.to_string(),
            Widget::Summary(text) => text,
        };
        let mut spans = vec![Span::styled(label, theme.muted), Span::styled(value, style)];
        if let Some(problem) = problem {
            spans.push(Span::styled(format!("  {problem}"), theme.bad));
        } else if focused {
            spans.push(Span::styled(format!("  {}", field.help()), theme.muted));
        }
        frame.render_widget(Line::from(spans), line);
    }

    fn draw_popup(&mut self, frame: &mut Frame, area: Rect, field: Rect, theme: &Theme) {
        let Some(popup) = &mut self.popup else { return };
        let widest = popup.options.iter().map(|o| o.chars().count()).max();
        let width = (widest.unwrap_or(0) as u16 + 4).min(area.width);
        let height = (popup.options.len() as u16 + 2).min(area.height);
        // Below the field if there is room, otherwise as low as fits.
        let x = (field.x + 4 + LABEL_WIDTH as u16).min(area.right() - width);
        let y = (field.y + 1).min(area.bottom() - height).max(area.y);
        let outer = Rect::new(x, y, width, height);
        let block = Block::bordered()
            .border_style(theme.accent)
            .style(theme.base);
        popup.area = block.inner(outer);
        let visible = usize::from(popup.area.height);
        popup.first = (popup.selected + 1).saturating_sub(visible);
        let lines: Vec<Line> = popup
            .options
            .iter()
            .enumerate()
            .skip(popup.first)
            .take(visible)
            .map(|(i, option)| {
                let style = if i == popup.selected {
                    theme.selected
                } else {
                    theme.base
                };
                Line::styled(format!(" {option} "), style)
            })
            .collect();
        frame.render_widget(Clear, outer);
        frame.render_widget(Paragraph::new(lines).block(block), outer);
    }
}

const PORT_RANGE: &str = "must be a port from 1 to 65535";

/// Parse a whole number of at least `min`. TOML integers stop at
/// `i64::MAX`, so a larger one could not be read back.
fn whole_number<T: TryFrom<i64>>(text: &str, min: i64) -> Result<T, &'static str> {
    text.parse::<i64>()
        .ok()
        .filter(|n| *n >= min)
        .and_then(|n| T::try_from(n).ok())
        .ok_or(if min > 0 {
            "must be a whole number above 0"
        } else {
            "must be a whole number"
        })
}

/// The part of `text` to show in `room` columns so that the cursor stays
/// visible, and the cursor's column within it.
fn visible_part(text: &str, cursor: usize, room: usize) -> (String, u16) {
    let width = |s: &str| Span::raw(s).width();
    let split = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(at, _)| at);
    let (before, after) = text.split_at(split);
    let mut start = 0;
    for (at, c) in before.char_indices() {
        if width(&before[start..]) <= room {
            break;
        }
        start = at + c.len_utf8();
    }
    let column = width(&before[start..]) as u16;
    (format!("{}{after}", &before[start..]), column)
}

fn protocol_name(p: Protocol) -> &'static str {
    match p {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    }
}

fn cast_name(c: crate::config::CastMode) -> &'static str {
    use crate::config::CastMode::*;
    match c {
        Unicast => "unicast",
        Broadcast => "broadcast",
        Multicast => "multicast",
    }
}

fn overflow_name(o: OverflowPolicy) -> &'static str {
    match o {
        OverflowPolicy::DropNewest => "drop newest",
        OverflowPolicy::Block => "block",
    }
}

fn transform_name(t: &TransformConfig) -> &'static str {
    TRANSFORMS[match t {
        TransformConfig::DropSmallerThan { .. } => 0,
        TransformConfig::DropLargerThan { .. } => 1,
        TransformConfig::ByteSwap16 => 2,
        TransformConfig::ByteSwap32 => 3,
        TransformConfig::PrependTimestamp { .. } => 4,
        TransformConfig::RegexFilter { .. } => 5,
    }]
}

/// The transform with this name, with harmless settings where it can.
fn new_transform(name: &str, n_bytes: Option<usize>) -> Option<TransformConfig> {
    Some(match TRANSFORMS.iter().position(|t| *t == name)? {
        0 => TransformConfig::DropSmallerThan {
            n_bytes: n_bytes.unwrap_or(1),
        },
        1 => TransformConfig::DropLargerThan {
            n_bytes: n_bytes.unwrap_or(65535),
        },
        2 => TransformConfig::ByteSwap16,
        3 => TransformConfig::ByteSwap32,
        4 => TransformConfig::PrependTimestamp {
            clock: TimestampClock::EpochNs,
        },
        _ => TransformConfig::RegexFilter {
            pattern: String::new(),
            action: RegexAction::DropMatch,
        },
    })
}

fn clock_name(c: TimestampClock) -> &'static str {
    match c {
        TimestampClock::EpochNs => "time of day (ns since 1970)",
        TimestampClock::MonotonicNs => "elapsed (ns since first message)",
    }
}

fn action_name(a: RegexAction) -> &'static str {
    match a {
        RegexAction::DropMatch => "messages that match",
        RegexAction::DropNonMatch => "messages that do not match",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CastMode;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    const SRC: End = End::Source;
    const D0: End = End::Dest(0);

    fn new_form() -> ConfigForm {
        ConfigForm::new(form::default_config())
    }

    fn press(f: &mut ConfigForm, code: KeyCode) -> Option<Request> {
        f.on_key(code.into())
    }

    /// Replace the contents of a text field by typing.
    fn retype(f: &mut ConfigForm, field: Field, text: &str) {
        f.focus_on(field);
        while !f.text(field).is_empty() {
            press(f, KeyCode::Backspace);
        }
        for c in text.chars() {
            press(f, KeyCode::Char(c));
        }
    }

    fn pick(f: &mut ConfigForm, field: Field, option: &str) {
        f.focus_on(field);
        press(f, KeyCode::Enter);
        let popup = f.popup.as_mut().expect("no pick list");
        popup.selected = popup
            .options
            .iter()
            .position(|o| o == option)
            .unwrap_or_else(|| panic!("{option} not in {:?}", popup.options));
        press(f, KeyCode::Enter);
        assert!(f.popup.is_none());
    }

    fn screen(f: &mut ConfigForm, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| f.draw(frame, frame.area(), &Theme::new(true)))
            .unwrap();
        terminal.backend().to_string()
    }

    /// A form with inputs named "a", "b" and "c", showing the first.
    fn three_inputs() -> ConfigForm {
        let mut config = form::default_config();
        for _ in 0..2 {
            let route = form::new_route(&config);
            config.routes.push(route);
        }
        for (route, name) in config.routes.iter_mut().zip(["a", "b", "c"]) {
            route.source.name = Some(name.into());
        }
        ConfigForm::new(config)
    }

    #[test]
    fn inputs_can_be_added_edited_and_removed() {
        let mut f = new_form();
        assert!(!f.focusable().contains(&Field::RemoveRoute));
        f.focus_on(Field::AddRoute);
        press(&mut f, KeyCode::Enter);
        assert_eq!(f.value(Field::Route), "2. udp 0.0.0.0:5002");
        retype(&mut f, Field::Name(SRC), "second");
        retype(&mut f, Field::Port(D0), "7777");
        f.focus_on(Field::Enabled);
        press(&mut f, KeyCode::Char(' '));
        f.focus_on(Field::RateLimit(Limit::Route));
        press(&mut f, KeyCode::Char(' '));
        retype(&mut f, Field::RateBytes(Limit::Route), "123");

        let config = f.finish().unwrap();
        assert_eq!(config.routes[0], form::default_route());
        let second = &config.routes[1];
        assert_eq!(second.label(), "second");
        assert_eq!(second.destinations[0].address, "127.0.0.1:7777");
        assert!(!second.enabled);
        assert_eq!(second.rate_limit.as_ref().unwrap().bytes_per_second, 123);
        assert_eq!(config.rate_limit, None);
        assert!(screen(&mut f, 100, 50).contains("2. second (off)"));

        f.focus_on(Field::RemoveRoute);
        press(&mut f, KeyCode::Enter);
        assert_eq!(f.finish().unwrap(), form::default_config());
        // The last one stays.
        press(&mut f, KeyCode::Delete);
        assert_eq!(f.config.routes.len(), 1);
    }

    #[test]
    fn switching_inputs_shows_their_own_values_and_text() {
        let mut f = three_inputs();
        retype(&mut f, Field::Port(SRC), "x");
        f.focus_on(Field::Route);
        press(&mut f, KeyCode::Right);
        assert_eq!(f.text(Field::Name(SRC)), "b");
        assert_ne!(f.text(Field::Port(SRC)), "x");
        // Changing things here leaves the text of the other input alone.
        pick(&mut f, Field::Cast(SRC), "multicast");
        f.focus_on(Field::Route);
        press(&mut f, KeyCode::Left);
        assert_eq!(f.text(Field::Port(SRC)), "x");
        assert!(f.problem(Field::Port(SRC)).is_some());
        assert_eq!(f.value(Field::Cast(SRC)), "unicast");
    }

    #[test]
    fn a_problem_in_another_input_is_shown() {
        let mut f = three_inputs();
        pick(&mut f, Field::Route, "3. c");
        retype(&mut f, Field::Port(D0), "70000");
        pick(&mut f, Field::Route, "1. a");
        let problem = f.finish().unwrap_err();
        assert!(
            problem.starts_with("Input 3, Destination 1, Port: "),
            "{problem}"
        );
        assert_eq!((f.route, f.focus), (2, Field::Port(D0)));

        // General settings belong to no input.
        retype(&mut f, Field::Port(D0), "7000");
        retype(&mut f, Field::HealthPort, "x");
        assert!(f.finish().unwrap_err().starts_with("Health port: "));
    }

    #[test]
    fn invalid_text_stays_with_its_input_when_another_is_removed() {
        let mut f = three_inputs();
        for (input, text) in [("2. b", "bad b"), ("3. c", "bad c")] {
            pick(&mut f, Field::Route, input);
            retype(&mut f, Field::Port(SRC), text);
        }
        pick(&mut f, Field::Route, "2. b");
        press(&mut f, KeyCode::Delete);
        assert_eq!(f.text(Field::Name(SRC)), "c");
        assert_eq!(f.text(Field::Port(SRC)), "bad c");
        assert_eq!(f.drafts.len(), 1);
    }

    #[test]
    fn reloading_keeps_showing_the_same_input() {
        let mut f = three_inputs();
        pick(&mut f, Field::Route, "3. c");
        let mut config = f.config.clone();
        config.routes.remove(0);
        f.load(config.clone());
        assert_eq!(f.value(Field::Route), "2. c");
        config.routes.remove(1);
        f.load(config);
        assert_eq!(f.value(Field::Route), "1. b");
    }

    #[test]
    fn every_text_field_can_be_edited() {
        let mut f = new_form();
        f.focus_on(Field::RateLimit(Limit::Global));
        press(&mut f, KeyCode::Char(' '));
        pick(&mut f, Field::Mode(SRC), "client");
        for (field, text) in [
            (Field::Host(SRC), "10.1.2.3"),
            (Field::Port(SRC), "6000"),
            (Field::Name(SRC), "in \"quoted\""),
            (Field::Reconnect(SRC), "250"),
            (Field::Host(D0), "::1"),
            (Field::Port(D0), "7000"),
            (Field::StatsInterval, "5"),
            (Field::ChannelCapacity, "64"),
            (Field::MaxPayload, "1500"),
            (Field::HealthPort, "9090"),
            (Field::RateBytes(Limit::Global), "1000"),
            (Field::RateBurst(Limit::Global), "2000"),
        ] {
            retype(&mut f, field, text);
            assert_eq!(f.text(field), text, "{field:?}");
        }
        let c = f.finish().unwrap();
        assert_eq!(c.routes[0].source.address, "10.1.2.3:6000");
        assert_eq!(c.routes[0].source.name.as_deref(), Some("in \"quoted\""));
        assert_eq!(c.routes[0].source.reconnect_delay_ms, Some(250));
        assert_eq!(c.routes[0].destinations[0].address, "[::1]:7000");
        assert_eq!(c.general.stats_interval_secs, 5);
        assert_eq!(c.general.channel_capacity, 64);
        assert_eq!(c.general.max_payload_size, 1500);
        assert_eq!(c.general.health_port, Some(9090));
        let rate = c.rate_limit.clone().unwrap();
        assert_eq!((rate.bytes_per_second, rate.burst_size), (1000, 2000));

        let text = crate::config::to_toml_string(&c);
        assert_eq!(toml::from_str::<RelayConfig>(&text).unwrap(), c);
    }

    #[test]
    fn optional_fields_can_be_emptied() {
        let mut f = new_form();
        for field in [Field::Name(D0), Field::Reconnect(D0), Field::HealthPort] {
            retype(&mut f, field, "9");
            retype(&mut f, field, "");
        }
        assert_eq!(f.finish().unwrap(), form::default_config());
        assert!(!f.is_dirty());
    }

    #[test]
    fn invalid_text_is_kept_shown_and_blocks_saving() {
        let mut f = new_form();
        for (field, text) in [
            (Field::Host(D0), "example.com"),
            (Field::Port(D0), "70000"),
            (Field::StatsInterval, "0"),
            (Field::MaxPayload, "99999999999999999999"),
        ] {
            let before = f.config.clone();
            retype(&mut f, field, text);
            assert_eq!(f.text(field), text);
            assert!(f.problem(field).is_some(), "{field:?}");
            assert!(f.is_dirty());
            f.focus_on(Field::Save);
            assert!(f.finish().unwrap_err().contains(field.label()));
            assert_eq!(f.focus, field);
            f.load(before);
            f.drafts.clear();
        }
        retype(&mut f, Field::Host(D0), "nope");
        assert!(screen(&mut f, 100, 60).contains("not an IP address"));
    }

    #[test]
    fn invalid_field_of_a_folded_destination_is_revealed() {
        let mut f = new_form();
        retype(&mut f, Field::Port(D0), "0");
        f.focus_on(Field::Summary(0));
        press(&mut f, KeyCode::Enter);
        assert!(!f.expanded[0]);
        assert!(f.finish().unwrap_err().starts_with("Destination 1, Port"));
        assert_eq!(f.focus, Field::Port(D0));
    }

    #[test]
    fn multicast_changes_the_fields_on_offer() {
        let mut f = new_form();
        retype(&mut f, Field::Port(SRC), "6000");
        pick(&mut f, Field::Cast(SRC), "multicast");
        assert_eq!(f.config.routes[0].source.address, "224.0.0.1:6000");
        let fields = f.focusable();
        assert!(fields.contains(&Field::Interface(SRC)) && fields.contains(&Field::Ttl(SRC)));
        assert!(!fields.contains(&Field::Protocol(SRC)) && !fields.contains(&Field::Mode(SRC)));
        assert!(screen(&mut f, 100, 60).contains("subscriber"));
        retype(&mut f, Field::Ttl(SRC), "300");
        retype(&mut f, Field::Host(SRC), "10.0.0.1");
        assert_eq!(
            f.problem(Field::Host(SRC)),
            Some("not a multicast IP address")
        );

        // Going back drops what was typed into fields that are gone.
        pick(&mut f, Field::Cast(SRC), "unicast");
        assert!(f.drafts.is_empty());
        assert_eq!(f.config.routes[0].source.address, "0.0.0.0:6000");
        f.finish().unwrap();
    }

    #[test]
    fn broadcast_is_only_for_destinations() {
        let mut f = new_form();
        assert!(!f.options(Field::Cast(SRC)).contains(&"broadcast".into()));
        pick(&mut f, Field::Cast(D0), "broadcast");
        assert_eq!(
            f.config.routes[0].destinations[0].cast_mode,
            CastMode::Broadcast
        );
        assert!(matches!(f.widget(Field::Host(D0)), Widget::Choice(_)));
    }

    #[test]
    fn choices_step_with_the_arrow_keys() {
        let mut f = new_form();
        f.focus_on(Field::Overflow(0));
        press(&mut f, KeyCode::Right);
        assert_eq!(
            f.config.routes[0].destinations[0].overflow_policy,
            OverflowPolicy::Block
        );
        press(&mut f, KeyCode::Right);
        press(&mut f, KeyCode::Left);
        assert_eq!(f.config, form::default_config());
    }

    #[test]
    fn values_missing_from_a_list_are_kept_on_it() {
        let mut config = form::default_config();
        config.routes[0].source.address = "203.0.113.9:5000".into();
        config.general.log_level = "nexthop=debug".into();
        let f = ConfigForm::new(config);
        assert_eq!(f.options(Field::Host(SRC))[0], "203.0.113.9");
        assert_eq!(f.options(Field::LogLevel)[0], "nexthop=debug");
    }

    #[test]
    fn destinations_can_be_added_and_removed() {
        let mut f = new_form();
        f.focus_on(Field::Add);
        press(&mut f, KeyCode::Enter);
        f.focus_on(Field::Add);
        press(&mut f, KeyCode::Enter);
        assert_eq!(f.focus, Field::Cast(End::Dest(2)));
        for i in 0..3 {
            retype(&mut f, Field::Name(End::Dest(i)), &format!("d{i}"));
        }
        retype(&mut f, Field::Port(End::Dest(0)), "x");
        retype(&mut f, Field::Port(End::Dest(2)), "y");
        f.focus_on(Field::Remove(1));
        press(&mut f, KeyCode::Enter);
        let names: Vec<_> = f.config.routes[0]
            .destinations
            .iter()
            .map(|d| d.name.clone().unwrap())
            .collect();
        assert_eq!(names, ["d0", "d2"]);
        assert_eq!(f.drafts.len(), 1, "only the draft before it is kept");
        assert_eq!(f.focus, Field::Summary(1));

        press(&mut f, KeyCode::Delete);
        press(&mut f, KeyCode::Delete);
        assert_eq!(f.focus, Field::Cast(SRC));
        assert!(f.finish().unwrap_err().contains("at least one"));
    }

    fn add_transform(f: &mut ConfigForm, kind: &str) -> usize {
        f.focus_on(Field::AddTransform(0));
        press(f, KeyCode::Enter);
        let Field::Transform(0, j) = f.focus else {
            panic!("focus is on {:?}", f.focus)
        };
        pick(f, Field::Transform(0, j), kind);
        j
    }

    #[test]
    fn every_transform_can_be_built() {
        let mut f = new_form();
        for (j, kind) in TRANSFORMS.iter().enumerate() {
            assert_eq!(add_transform(&mut f, kind), j);
        }
        retype(&mut f, Field::TransformBytes(0, 0), "16");
        retype(&mut f, Field::TransformBytes(0, 1), "1400");
        pick(&mut f, Field::TransformClock(0, 4), clock_name(CLOCKS[1]));
        retype(&mut f, Field::TransformPattern(0, 5), r"^\d+");
        pick(
            &mut f,
            Field::TransformAction(0, 5),
            action_name(REGEX_ACTIONS[1]),
        );
        let config = f.finish().unwrap();
        assert_eq!(
            config.routes[0].destinations[0].transforms,
            [
                TransformConfig::DropSmallerThan { n_bytes: 16 },
                TransformConfig::DropLargerThan { n_bytes: 1400 },
                TransformConfig::ByteSwap16,
                TransformConfig::ByteSwap32,
                TransformConfig::PrependTimestamp {
                    clock: TimestampClock::MonotonicNs
                },
                TransformConfig::RegexFilter {
                    pattern: r"^\d+".into(),
                    action: RegexAction::DropNonMatch
                },
            ]
        );
        let text = crate::config::to_toml_string(&config);
        assert_eq!(toml::from_str::<RelayConfig>(&text).unwrap(), config);
        f.focus_on(Field::Summary(0));
        press(&mut f, KeyCode::Enter);
        assert!(screen(&mut f, 140, 60).contains("+6 transforms"));
    }

    #[test]
    fn a_regex_filter_needs_a_valid_pattern() {
        let mut f = new_form();
        add_transform(&mut f, "filter by regex");
        assert!(f.finish().unwrap_err().ends_with("enter a pattern"));
        assert_eq!(f.focus, Field::TransformPattern(0, 0));
        retype(&mut f, Field::TransformPattern(0, 0), "[open");
        assert!(f.finish().unwrap_err().contains("not a valid regular"));
        // Still refused when the invalid text is forgotten by a move.
        add_transform(&mut f, "swap bytes (16-bit)");
        f.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
        assert!(f.finish().unwrap_err().ends_with("enter a pattern"));
        assert_eq!(f.focus, Field::TransformPattern(0, 1));
    }

    #[test]
    fn transforms_can_be_reordered_and_removed() {
        let mut f = new_form();
        for kind in [
            "drop if larger",
            "swap bytes (16-bit)",
            "swap bytes (32-bit)",
        ] {
            add_transform(&mut f, kind);
        }
        let names = |f: &ConfigForm| {
            let transforms = &f.config.routes[0].destinations[0].transforms;
            transforms.iter().map(transform_name).collect::<Vec<_>>()
        };
        for _ in 0..3 {
            f.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
        }
        assert_eq!(f.focus, Field::Transform(0, 0));
        assert_eq!(names(&f), [TRANSFORMS[3], TRANSFORMS[1], TRANSFORMS[2]]);
        press(&mut f, KeyCode::Delete);
        pick(&mut f, Field::Transform(0, 1), REMOVE_TRANSFORM);
        assert_eq!(f.focus, Field::Transform(0, 0));
        press(&mut f, KeyCode::Delete);
        assert_eq!(f.focus, Field::AddTransform(0));
        assert!(names(&f).is_empty());
    }

    #[test]
    fn switching_the_size_limit_keeps_the_size() {
        let mut f = new_form();
        add_transform(&mut f, "drop if smaller");
        retype(&mut f, Field::TransformBytes(0, 0), "42");
        pick(&mut f, Field::Transform(0, 0), "drop if larger");
        assert_eq!(f.text(Field::TransformBytes(0, 0)), "42");
    }

    #[test]
    fn a_destination_can_have_its_own_rate_limit() {
        let mut f = new_form();
        let own = Limit::Dest(0);
        f.focus_on(Field::RateLimit(own));
        press(&mut f, KeyCode::Enter);
        retype(&mut f, Field::RateBytes(own), "500");
        retype(&mut f, Field::RateBurst(own), "600");
        let config = f.finish().unwrap();
        assert_eq!(config.rate_limit, None);
        let rate = config.routes[0].destinations[0]
            .rate_limit
            .as_ref()
            .unwrap();
        assert_eq!((rate.bytes_per_second, rate.burst_size), (500, 600));

        // Off and on again brings back what was saved.
        f.mark_saved();
        f.focus_on(Field::RateLimit(own));
        press(&mut f, KeyCode::Enter);
        assert!(f.is_dirty());
        press(&mut f, KeyCode::Enter);
        assert!(!f.is_dirty());
    }

    #[test]
    fn ipv6_multicast_uses_an_interface_index() {
        let mut f = new_form();
        pick(&mut f, Field::Cast(SRC), "multicast");
        retype(&mut f, Field::Host(SRC), "ff02::1");
        let fields = f.focusable();
        assert!(!fields.contains(&Field::Interface(SRC)) && !fields.contains(&Field::Ttl(SRC)));
        retype(&mut f, Field::InterfaceIndex(SRC), "3");
        let config = f.finish().unwrap();
        assert_eq!(config.routes[0].source.address, "[ff02::1]:5000");
        assert_eq!(config.routes[0].source.multicast_interface_index, Some(3));
        retype(&mut f, Field::InterfaceIndex(SRC), "");
        assert_eq!(
            f.finish().unwrap().routes[0]
                .source
                .multicast_interface_index,
            None
        );
    }

    #[test]
    fn the_health_address_appears_with_the_port() {
        let mut f = new_form();
        assert!(!f.focusable().contains(&Field::HealthBind));
        retype(&mut f, Field::HealthPort, "9090");
        retype(&mut f, Field::HealthBind, "localhost");
        assert!(f.finish().unwrap_err().contains("Health address"));
        retype(&mut f, Field::HealthBind, "::1");
        let general = f.finish().unwrap().general;
        assert_eq!(general.health_bind_addr.as_deref(), Some("::1"));
    }

    #[test]
    fn other_settings_survive_editing() {
        let mut config = form::default_config();
        config.general.health_bind_addr = Some("127.0.0.1".into());
        config.routes[0].destinations[0].rate_limit = Some(form::default_rate_limit());
        config.routes[0].destinations[0].transforms =
            vec![crate::config::TransformConfig::ByteSwap16];
        let mut f = ConfigForm::new(config.clone());
        retype(&mut f, Field::Port(D0), "7");
        config.routes[0].destinations[0].base.address = "127.0.0.1:7".into();
        let finished = f.finish().unwrap();
        assert_eq!(finished, config);
        let text = crate::config::to_toml_string(&finished);
        assert_eq!(toml::from_str::<RelayConfig>(&text).unwrap(), config);
    }

    #[test]
    fn typing_replaces_a_field_reached_by_keyboard() {
        let mut f = new_form();
        f.focus_on(Field::Host(D0));
        press(&mut f, KeyCode::Down);
        press(&mut f, KeyCode::Char('8'));
        press(&mut f, KeyCode::Char('0'));
        assert_eq!(f.text(Field::Port(D0)), "80");
        // Moving the cursor first edits the existing text instead.
        press(&mut f, KeyCode::Up);
        press(&mut f, KeyCode::End);
        press(&mut f, KeyCode::Char('9'));
        assert_eq!(f.text(Field::Host(D0)), "127.0.0.19");
        press(&mut f, KeyCode::Down);
        press(&mut f, KeyCode::Up);
        press(&mut f, KeyCode::Backspace);
        assert_eq!(f.text(Field::Host(D0)), "");
    }

    #[test]
    fn typing_happens_at_the_cursor_and_paste_is_cleaned() {
        let mut f = new_form();
        retype(&mut f, Field::Name(SRC), "ac");
        press(&mut f, KeyCode::Left);
        press(&mut f, KeyCode::Char('b'));
        press(&mut f, KeyCode::Home);
        press(&mut f, KeyCode::Delete);
        f.on_paste("  x\u{1b}y\n");
        assert_eq!(f.text(Field::Name(SRC)), "xybc");
    }

    #[test]
    fn clicking_focuses_fields_and_picks_options() {
        let mut f = new_form();
        screen(&mut f, 100, 60);
        let area_of = |f: &ConfigForm, field| {
            let found = f.clickable.iter().find(|(_, x)| *x == field);
            found.unwrap().0.as_position()
        };
        let at = area_of(&f, Field::Port(SRC));
        f.on_click(at);
        assert_eq!(f.focus, Field::Port(SRC));
        let at = area_of(&f, Field::LogLevel);
        f.on_click(at);
        screen(&mut f, 100, 60);
        let popup = f.popup.as_ref().unwrap();
        let first = popup.area.as_position();
        assert_eq!(popup.options[0], "trace");
        f.on_click(first);
        assert_eq!(f.config.general.log_level, "trace");
        let at = area_of(&f, Field::Save);
        assert_eq!(f.on_click(at), Some(Request::Save));
    }

    #[test]
    fn focus_stays_visible_and_any_size_draws() {
        let mut f = new_form();
        for _ in 0..40 {
            press(&mut f, KeyCode::Down);
            screen(&mut f, 80, 8);
            assert!(f.clickable.iter().any(|(_, x)| *x == f.focus));
        }
        assert_eq!(f.focus, Field::Save);
        f.focus_on(Field::LogLevel);
        press(&mut f, KeyCode::Enter);
        for (w, h) in [(1, 1), (5, 2), (30, 4), (80, 24), (200, 70)] {
            screen(&mut f, w, h);
        }
        press(&mut f, KeyCode::Esc);
        retype(&mut f, Field::Name(SRC), "日本語 and a rather long name");
        for (w, h) in [(1, 1), (31, 3), (32, 4), (40, 9)] {
            screen(&mut f, w, h);
        }
    }

    #[test]
    fn long_text_scrolls_with_the_cursor() {
        assert_eq!(visible_part("abcdef", 6, 3), ("def".into(), 3));
        assert_eq!(visible_part("abcdef", 0, 3), ("abcdef".into(), 0));
        assert_eq!(visible_part("日本語", 3, 4), ("本語".into(), 4));
    }
}
