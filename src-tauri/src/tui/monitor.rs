// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! The Monitoring tab: one card per endpoint.

use super::theme::Theme;
use crate::controller::StatsPayload;
use crate::stats::StatsSnapshot;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::time::{Duration, Instant};

const MIN_CARD_WIDTH: u16 = 38;

pub struct Monitor {
    pub stats: Option<StatsPayload>,
    /// Seconds between refreshes, in tenths.
    interval_tenths: u32,
    refreshed: Option<Instant>,
    /// First visible row of cards.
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

    pub fn update(&mut self, stats: Option<StatsPayload>) {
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

        let cards: Vec<Card> = std::iter::once(Card::new(&stats.source, true, theme))
            .chain(
                stats
                    .destinations
                    .iter()
                    .map(|d| Card::new(d, false, theme)),
            )
            .collect();
        let columns = usize::from((area.width / MIN_CARD_WIDTH).max(1));
        let rows: Vec<&[Card]> = cards.chunks(columns).collect();
        self.top_row = self.top_row.min(rows.len() - 1);

        let mut rest = area;
        for row in &rows[self.top_row..] {
            if rest.height == 0 {
                break;
            }
            let height = row.iter().map(Card::height).max().unwrap_or(0);
            let [line, below] =
                Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(rest);
            let cells = Layout::horizontal(vec![Constraint::Fill(1); columns]).split(line);
            for (card, cell) in row.iter().zip(cells.iter()) {
                card.draw(frame, *cell, theme);
            }
            rest = below;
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
    fn formats_match_the_gui() {
        assert_eq!(fmt_bytes(999), "999 B");
        assert_eq!(fmt_bytes(1_500), "1.50 KB");
        assert_eq!(fmt_bytes(2_000_000), "2.00 MB");
        assert_eq!(fmt_bytes(3_210_000_000), "3.21 GB");
        assert_eq!(fmt_uptime(3_725), "1h 02m 05s");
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
