// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! The Monitoring tab: one card per endpoint.

use super::theme::Theme;
use crate::controller::RouteStats;
use crate::relay::RouteState;
use crate::stats::StatsSnapshot;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::time::{Duration, Instant};

const MIN_CARD_WIDTH: u16 = 38;

pub struct Monitor {
    pub stats: Option<Vec<RouteStats>>,
    /// Seconds between refreshes, in tenths.
    interval_tenths: u32,
    refreshed: Option<Instant>,
    /// First visible row.
    top_row: usize,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            stats: None,
            interval_tenths: 10,
            refreshed: None,
            top_row: 0,
        }
    }

    pub fn interval(&self) -> Duration {
        Duration::from_millis(u64::from(self.interval_tenths) * 100)
    }

    /// Time left until the next refresh is due.
    pub fn due_in(&self) -> Duration {
        match self.refreshed {
            Some(at) => self.interval().saturating_sub(at.elapsed()),
            None => Duration::ZERO,
        }
    }

    pub fn update(&mut self, stats: Option<Vec<RouteStats>>) {
        self.stats = stats;
        self.refreshed = Some(Instant::now());
    }

    pub fn clear(&mut self) {
        self.stats = None;
        self.refreshed = None;
        self.top_row = 0;
    }

    /// Lengthen or shorten the interval between 0.1 s and 60 s, in finer
    /// steps below one second.
    pub fn adjust_interval(&mut self, longer: bool) {
        let t = self.interval_tenths;
        let next = match (longer, t) {
            (true, 0..10) => t + 1,
            (true, _) => t + 10,
            (false, 0..=10) => t.saturating_sub(1),
            (false, _) => t - 10,
        };
        self.interval_tenths = next.clamp(1, 600);
    }

    pub fn scroll(&mut self, by: isize) {
        self.top_row = self.top_row.saturating_add_signed(by);
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme, running: bool) {
        let Some(stats) = &self.stats else {
            let text = if running {
                "Loading statistics..."
            } else {
                "The relay is not running. Press s to start it."
            };
            frame.render_widget(Paragraph::new(text).style(theme.muted).centered(), area);
            return;
        };

        let columns = usize::from((area.width / MIN_CARD_WIDTH).max(1));
        let rows: Vec<Row> = stats
            .iter()
            .flat_map(|route| Row::of_route(route, columns, theme))
            .collect();
        self.top_row = self.top_row.min(rows.len().saturating_sub(1));

        let mut rest = area;
        for row in &rows[self.top_row..] {
            if rest.height == 0 {
                break;
            }
            let [line, below] =
                Layout::vertical([Constraint::Length(row.height()), Constraint::Min(0)])
                    .areas(rest);
            match row {
                Row::Heading(text) => frame.render_widget(text, line),
                Row::Cards(cards) => {
                    let cells = Layout::horizontal(vec![Constraint::Fill(1); columns]).split(line);
                    for (card, cell) in cards.iter().zip(cells.iter()) {
                        card.draw(frame, *cell, theme);
                    }
                }
            }
            rest = below;
        }
    }
}

/// One line of the tab: the state of an input, or some of its cards.
enum Row {
    Heading(Line<'static>),
    Cards(Vec<Card>),
}

impl Row {
    fn of_route(route: &RouteStats, columns: usize, theme: &Theme) -> Vec<Self> {
        let (state, style) = match &route.state {
            RouteState::Running => ("running".to_string(), theme.good),
            RouteState::Off => ("off".to_string(), theme.muted),
            RouteState::Failed(why) => (format!("failed: {why}"), theme.bad),
        };
        let mut rows = vec![Self::Heading(Line::from(vec![
            Span::styled(format!("{}  ", route.label), theme.accent),
            Span::styled(state, style),
        ]))];
        let source = route.source.iter().map(|s| Card::new(s, true, theme));
        let destinations = route.destinations.iter();
        let mut cards = source.chain(destinations.map(|d| Card::new(d, false, theme)));
        loop {
            let row: Vec<Card> = cards.by_ref().take(columns).collect();
            if row.is_empty() {
                return rows;
            }
            rows.push(Self::Cards(row));
        }
    }

    fn height(&self) -> u16 {
        match self {
            Self::Heading(_) => 1,
            Self::Cards(cards) => cards.iter().map(Card::height).max().unwrap_or(0),
        }
    }
}

struct Card {
    title: String,
    title_style: Style,
    addresses: String,
    fields: Vec<(&'static str, String, Style)>,
}

impl Card {
    fn new(s: &StatsSnapshot, is_source: bool, theme: &Theme) -> Self {
        let nonzero = |n: u64, style: Style| if n > 0 { style } else { theme.muted };
        let (traffic, bytes) = if is_source {
            ("RX", s.rx_bytes)
        } else {
            ("TX", s.tx_bytes)
        };
        let mut fields = vec![
            (traffic, fmt_bytes(bytes), theme.base),
            ("Messages", s.messages.to_string(), theme.base),
            (
                "Active connections",
                s.active_connections.to_string(),
                nonzero(s.active_connections, theme.good),
            ),
            (
                "Total connections",
                s.total_connections.to_string(),
                theme.base,
            ),
            ("Errors", s.errors.to_string(), nonzero(s.errors, theme.bad)),
        ];
        // The source counts drops too: oversized or arriving too fast.
        if !is_source || s.dropped > 0 {
            fields.push((
                "Dropped",
                s.dropped.to_string(),
                nonzero(s.dropped, theme.warn),
            ));
            for (label, n) in [
                ("  queue full", s.dropped_overflow),
                ("  too large", s.dropped_oversize),
                ("  filtered", s.dropped_validation),
                ("  write error", s.dropped_write_error),
            ] {
                if n > 0 {
                    fields.push((label, n.to_string(), theme.warn));
                }
            }
        }
        fields.push(("Uptime", fmt_uptime(s.uptime_s), theme.base));
        Self {
            title: format!(" {} ", s.label),
            title_style: if is_source { theme.accent } else { theme.good },
            addresses: format!("{} ↔ {}", s.local_addr, s.peer_addr),
            fields,
        }
    }

    /// Borders, the address line and one line per field.
    fn height(&self) -> u16 {
        self.fields.len() as u16 + 3
    }

    fn draw(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let width = usize::from(area.width.saturating_sub(2));
        let mut lines = vec![Line::styled(self.addresses.as_str(), theme.muted)];
        for (label, value, style) in &self.fields {
            let gap = width.saturating_sub(label.len() + value.len()).max(1);
            lines.push(Line::from(vec![
                Span::styled(*label, theme.muted),
                Span::raw(" ".repeat(gap)),
                Span::styled(value.as_str(), *style),
            ]));
        }
        let block = Block::bordered()
            .title(Span::styled(self.title.as_str(), self.title_style))
            .border_style(theme.muted);
        frame.render_widget(Paragraph::new(lines).block(block), area);
    }
}

fn fmt_bytes(n: u64) -> String {
    let f = n as f64;
    match n {
        1_000_000_000.. => format!("{:.2} GB", f / 1e9),
        1_000_000.. => format!("{:.2} MB", f / 1e6),
        1_000.. => format!("{:.2} KB", f / 1e3),
        _ => format!("{n} B"),
    }
}

fn fmt_uptime(s: u64) -> String {
    format!("{}h {:02}m {:02}s", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_values() {
        assert_eq!(fmt_bytes(999), "999 B");
        assert_eq!(fmt_bytes(1_500), "1.50 KB");
        assert_eq!(fmt_bytes(2_000_000), "2.00 MB");
        assert_eq!(fmt_bytes(3_210_000_000), "3.21 GB");
        assert_eq!(fmt_uptime(3_725), "1h 02m 05s");
    }

    #[test]
    fn groups_cards_under_the_state_of_their_input() {
        use ratatui::{backend::TestBackend, Terminal};
        let route = |label: &str, state, on: bool| RouteStats {
            label: label.into(),
            state,
            source: on.then(|| crate::stats::Stats::new("source(x)", "a", "b").snapshot()),
            destinations: Vec::new(),
        };
        let mut m = Monitor::new();
        m.update(Some(vec![
            route("first", RouteState::Running, true),
            route("second", RouteState::Failed("port in use".into()), true),
            route("third", RouteState::Off, false),
        ]));
        let mut terminal = Terminal::new(TestBackend::new(60, 40)).unwrap();
        terminal
            .draw(|f| m.draw(f, f.area(), &Theme::new(true), true))
            .unwrap();
        let screen = terminal.backend().to_string();
        let at = |text: &str| {
            screen
                .find(text)
                .unwrap_or_else(|| panic!("{text}: {screen}"))
        };
        assert!(at("first  running") < at("source(x)"));
        assert!(at("source(x)") < at("second  failed: port in use"));
        assert!(at("second") < at("third  off"));
    }

    #[test]
    fn interval_steps_stay_between_a_tenth_and_a_minute() {
        let mut m = Monitor::new();
        assert_eq!(m.interval(), Duration::from_secs(1));
        m.adjust_interval(true);
        assert_eq!(m.interval(), Duration::from_secs(2));
        m.adjust_interval(false);
        m.adjust_interval(false);
        assert_eq!(m.interval(), Duration::from_millis(900));
        for _ in 0..100 {
            m.adjust_interval(false);
        }
        assert_eq!(m.interval(), Duration::from_millis(100));
        for _ in 0..100 {
            m.adjust_interval(true);
        }
        assert_eq!(m.interval(), Duration::from_secs(60));
    }
}
