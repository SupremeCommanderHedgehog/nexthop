// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! The Configuration tab: a form covering the config file.
//!
//! The rows are rebuilt from the config on every use, so a field appears
//! or disappears as soon as another one makes it relevant.

use super::theme::Theme;
use crate::addresses;
use crate::config::{EndpointConfig, EndpointMode, OverflowPolicy, Protocol, RelayConfig};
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

/// Everything in the form that can hold the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Cast(End),
    Protocol(End),
    Mode(End),
    Host(End),
    Port(End),
    Name(End),
    Interface(End),
    Ttl(End),
    Reconnect(End),
    /// A destination's summary line, which folds its fields.
    Summary(usize),
    Overflow(usize),
    Remove(usize),
    Add,
    LogLevel,
    StatsInterval,
    ChannelCapacity,
    MaxPayload,
    HealthPort,
    RateLimit,
    RateBytes,
    RateBurst,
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
            | Ttl(End::Dest(i))
            | Reconnect(End::Dest(i))
            | Summary(i)
            | Overflow(i)
            | Remove(i) => Some(i),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        use Field::*;
        match self {
            Cast(_) => "Cast mode",
            Protocol(_) => "Protocol",
            Mode(_) => "Mode",
            Host(_) => "Address",
            Port(_) => "Port",
            Name(_) => "Name",
            Interface(_) => "Multicast interface",
            Ttl(_) => "Multicast TTL",
            Reconnect(_) => "Reconnect delay (ms)",
            Overflow(_) => "When the queue is full",
            LogLevel => "Log level",
            StatsInterval => "Stats interval (s)",
            ChannelCapacity => "Queue size (messages)",
            MaxPayload => "Max payload (bytes)",
            HealthPort => "Health port",
            RateLimit => "Limit the rate",
            RateBytes => "Bytes per second",
            RateBurst => "Burst size (bytes)",
            Summary(_) | Remove(_) | Add | Save => "",
        }
    }

    /// Shown next to the field while it has the focus.
    fn help(self) -> &'static str {
        use Field::*;
        match self {
            Name(_) => "optional, used in logs and statistics",
            Reconnect(_) => "optional, 2000 if empty",
            HealthPort => "optional, off if empty",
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

/// What the form asks the application to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Save,
}

pub struct ConfigForm {
    config: RelayConfig,
    /// The config as last loaded or saved.
    saved: RelayConfig,
    /// Text that is not a valid value yet, kept as typed.
    drafts: HashMap<Field, String>,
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
            self.config = config.clone();
            self.drafts.clear();
            self.popup = None;
            self.fold_destinations();
            self.settle_focus();
        }
        self.saved = config;
    }

    /// Show a single destination in full, but only the summaries of more.
    fn fold_destinations(&mut self) {
        let n = self.config.destinations.len();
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
        let invalid = self
            .drafts
            .keys()
            .filter_map(|f| f.dest())
            .collect::<Vec<_>>();
        for i in invalid {
            self.expanded[i] = true;
        }
        let first = self
            .focusable()
            .into_iter()
            .find(|f| self.drafts.contains_key(f));
        if let Some(field) = first {
            self.focus_on(field);
            self.selected = false;
            let problem = self.problem(field).unwrap_or("not valid");
            let place = match field.dest() {
                Some(i) => format!("Destination {}, ", i + 1),
                None => String::new(),
            };
            return Err(format!("{place}{}: {problem}", field.label()));
        }
        self.config.validate().map_err(|e| e.to_string())?;
        Ok(self.config.clone())
    }

    // ── Rows ───────────────────────────────────────────────────────

    fn endpoint(&self, end: End) -> &EndpointConfig {
        match end {
            End::Source => &self.config.source,
            End::Dest(i) => &self.config.destinations[i].base,
        }
    }

    fn endpoint_mut(&mut self, end: End) -> &mut EndpointConfig {
        match end {
            End::Source => &mut self.config.source,
            End::Dest(i) => &mut self.config.destinations[i].base,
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
            rows.push(Row::Field(Field::Interface(end)));
            rows.push(Row::Field(Field::Ttl(end)));
        }
        if form::shows_reconnect_delay(e) {
            rows.push(Row::Field(Field::Reconnect(end)));
        }
        rows
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Heading("Data source")];
        rows.extend(self.endpoint_rows(End::Source));
        rows.extend([Row::Blank, Row::Heading("Data destinations")]);
        for i in 0..self.config.destinations.len() {
            rows.push(Row::Field(Field::Summary(i)));
            if self.expanded[i] {
                rows.extend(self.endpoint_rows(End::Dest(i)));
                rows.push(Row::Field(Field::Overflow(i)));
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
        rows.extend([
            Row::Blank,
            Row::Heading("Rate limit"),
            Row::Field(Field::RateLimit),
        ]);
        if self.config.rate_limit.is_some() {
            rows.extend([Field::RateBytes, Field::RateBurst].map(Row::Field));
        }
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
            Cast(_) | Protocol(_) | Mode(_) | Interface(_) | Overflow(_) | LogLevel => {
                Widget::Choice(self.value(field))
            }
            RateLimit => Widget::Toggle(self.config.rate_limit.is_some()),
            Summary(i) => Widget::Summary(self.summary(i)),
            Remove(_) => Widget::Button("[ Remove this destination ]"),
            Add => Widget::Button("[ + Add a destination ]"),
            Save => Widget::Button("[ Save configuration ]"),
            _ => Widget::Text(self.text(field)),
        }
    }

    fn summary(&self, i: usize) -> String {
        let e = self.endpoint(End::Dest(i));
        let arrow = if self.expanded[i] { '▾' } else { '▸' };
        format!(
            "{arrow} {}. {:<5} {:<11} {:<10} {:<24} {}",
            i + 1,
            protocol_name(e.protocol),
            form::mode_label(e.mode, e.cast_mode),
            cast_name(e.cast_mode),
            e.address,
            e.name.as_deref().unwrap_or("")
        )
    }

    /// The text being edited: what was typed, even if not valid.
    fn text(&self, field: Field) -> String {
        match self.drafts.get(&field) {
            Some(draft) => draft.clone(),
            None => self.value(field),
        }
    }

    /// The field's current value in the config, as text.
    fn value(&self, field: Field) -> String {
        use Field::*;
        let optional = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_default();
        let general = &self.config.general;
        let rate = self.config.rate_limit.as_ref();
        match field {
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
            Ttl(end) => self.endpoint(end).multicast_ttl.to_string(),
            Reconnect(end) => optional(self.endpoint(end).reconnect_delay_ms),
            Overflow(i) => overflow_name(self.config.destinations[i].overflow_policy).into(),
            LogLevel => general.log_level.clone(),
            StatsInterval => general.stats_interval_secs.to_string(),
            ChannelCapacity => general.channel_capacity.to_string(),
            MaxPayload => general.max_payload_size.to_string(),
            HealthPort => optional(general.health_port.map(u64::from)),
            RateBytes => optional(rate.map(|r| r.bytes_per_second)),
            RateBurst => optional(rate.map(|r| r.burst_size)),
            RateLimit | Summary(_) | Remove(_) | Add | Save => String::new(),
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
            RateBytes | RateBurst => {
                let n = whole_number(text, 1)?;
                if let Some(rate) = &mut self.config.rate_limit {
                    if field == RateBytes {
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

    /// Why the field's typed text is not valid, if it is not.
    fn problem(&self, field: Field) -> Option<&'static str> {
        let draft = self.drafts.get(&field)?;
        // Checks against a copy; a draft is by definition not stored.
        let mut copy = Self::new(self.config.clone());
        copy.set_text(field, draft).err()
    }

    fn options(&self, field: Field) -> Vec<String> {
        use Field::*;
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        let current = self.value(field);
        let mut options: Vec<String> = match field {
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
            Cast(end) => {
                let casts = form::cast_modes(end.role());
                if let Some(cast) = casts.iter().find(|c| cast_name(**c) == option) {
                    if self.endpoint(end).cast_mode != *cast {
                        let broadcast = addresses::broadcast_ips();
                        form::set_cast_mode(self.endpoint_mut(end), end.role(), *cast, &broadcast);
                        self.drafts.remove(&Host(end));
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
                    self.drafts.remove(&Host(end));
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
                    self.config.destinations[i].overflow_policy = *o;
                }
            }
            LogLevel => self.config.general.log_level = option.to_owned(),
            _ => {}
        }
        self.drop_hidden_drafts();
    }

    /// Forget invalid text in fields that no longer apply; it could not be
    /// seen or corrected.
    fn drop_hidden_drafts(&mut self) {
        let mut copy = Self::new(self.config.clone());
        copy.expanded.fill(true);
        let applicable = copy.focusable();
        self.drafts.retain(|field, _| applicable.contains(field));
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
                .map(|i| i.min(self.config.destinations.len().saturating_sub(1)))
                .map(Field::Summary)
                .filter(|f| fields.contains(f))
                .unwrap_or(fields[0]);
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
            KeyCode::Delete => {
                if let Field::Summary(i) = self.focus {
                    self.remove_destination(i);
                }
            }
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
            self.drafts.remove(&field);
        } else {
            self.drafts.insert(field, text);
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
            Field::Add => {
                self.config.destinations.push(form::default_destination());
                self.expanded.push(true);
                let new = self.config.destinations.len() - 1;
                self.focus_on(Field::Cast(End::Dest(new)));
            }
            Field::RateLimit => {
                self.config.rate_limit = match self.config.rate_limit {
                    Some(_) => None,
                    // Bring back the saved limits rather than the defaults.
                    None => self
                        .saved
                        .rate_limit
                        .clone()
                        .or_else(|| Some(form::default_rate_limit())),
                };
                self.drop_hidden_drafts();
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

    fn remove_destination(&mut self, i: usize) {
        self.config.destinations.remove(i);
        self.expanded.remove(i);
        // Fields are identified by position, so drafts after the removed
        // destination would end up on the wrong one.
        self.drafts.retain(|f, _| f.dest().is_none_or(|d| d < i));
        self.focus = Field::Summary(i);
        self.settle_focus();
        self.follow_focus = true;
    }

    fn step_choice(&mut self, by: isize) {
        let options = self.options(self.focus);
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
            _ => format!("    {:<LABEL_WIDTH$}", field.label()),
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

    #[test]
    fn every_text_field_can_be_edited() {
        let mut f = new_form();
        f.focus_on(Field::RateLimit);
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
            (Field::RateBytes, "1000"),
            (Field::RateBurst, "2000"),
        ] {
            retype(&mut f, field, text);
            assert_eq!(f.text(field), text, "{field:?}");
        }
        let c = f.finish().unwrap();
        assert_eq!(c.source.address, "10.1.2.3:6000");
        assert_eq!(c.source.name.as_deref(), Some("in \"quoted\""));
        assert_eq!(c.source.reconnect_delay_ms, Some(250));
        assert_eq!(c.destinations[0].address, "[::1]:7000");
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
        assert_eq!(f.config.source.address, "224.0.0.1:6000");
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
        assert_eq!(f.config.source.address, "0.0.0.0:6000");
        f.finish().unwrap();
    }

    #[test]
    fn broadcast_is_only_for_destinations() {
        let mut f = new_form();
        assert!(!f.options(Field::Cast(SRC)).contains(&"broadcast".into()));
        pick(&mut f, Field::Cast(D0), "broadcast");
        assert_eq!(f.config.destinations[0].cast_mode, CastMode::Broadcast);
        assert!(matches!(f.widget(Field::Host(D0)), Widget::Choice(_)));
    }

    #[test]
    fn choices_step_with_the_arrow_keys() {
        let mut f = new_form();
        f.focus_on(Field::Overflow(0));
        press(&mut f, KeyCode::Right);
        assert_eq!(
            f.config.destinations[0].overflow_policy,
            OverflowPolicy::Block
        );
        press(&mut f, KeyCode::Right);
        press(&mut f, KeyCode::Left);
        assert_eq!(f.config, form::default_config());
    }

    #[test]
    fn values_missing_from_a_list_are_kept_on_it() {
        let mut config = form::default_config();
        config.source.address = "203.0.113.9:5000".into();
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
        let names: Vec<_> = f
            .config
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

    #[test]
    fn hidden_settings_survive_editing() {
        let mut config = form::default_config();
        config.general.health_bind_addr = Some("127.0.0.1".into());
        config.destinations[0].rate_limit = Some(form::default_rate_limit());
        config.destinations[0].transforms = vec![crate::config::TransformConfig::ByteSwap16];
        let mut f = ConfigForm::new(config.clone());
        retype(&mut f, Field::Port(D0), "7");
        config.destinations[0].base.address = "127.0.0.1:7".into();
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
