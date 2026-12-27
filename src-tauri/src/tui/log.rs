// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Recent log lines, kept in memory for the log panel.

use super::theme::Theme;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing_subscriber::fmt::{format::Writer, time::FormatTime, MakeWriter};

const MAX_LINES: usize = 2000;

#[derive(Clone, Default)]
pub struct LogBuffer(Arc<Mutex<VecDeque<String>>>);

impl LogBuffer {
    fn lock(&self) -> MutexGuard<'_, VecDeque<String>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn push(&self, line: &str) {
        let mut lines = self.lock();
        if lines.len() == MAX_LINES {
            lines.pop_front();
        }
        lines.push_back(line.to_owned());
    }
}

impl<'a> MakeWriter<'a> for LogBuffer {
    type Writer = EventWriter;

    fn make_writer(&'a self) -> EventWriter {
        EventWriter {
            logs: self.clone(),
            text: Vec::new(),
        }
    }
}

/// Collects one log event and stores its lines when dropped.
pub struct EventWriter {
    logs: LogBuffer,
    text: Vec<u8>,
}

impl io::Write for EventWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for EventWriter {
    fn drop(&mut self) {
        for line in String::from_utf8_lossy(&self.text).lines() {
            self.logs.push(line);
        }
    }
}

/// Time of day in UTC; the full timestamp would fill half the panel.
pub struct UtcClock;

impl FormatTime for UtcClock {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let s = now.as_secs() % 86_400;
        write!(w, "{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
    }
}

/// The scrollable view of a [`LogBuffer`]. Follows new lines unless
/// scrolled back.
pub struct LogPanel {
    logs: LogBuffer,
    /// Lines scrolled back from the newest.
    back: usize,
}

impl LogPanel {
    pub fn new(logs: LogBuffer) -> Self {
        Self { logs, back: 0 }
    }

    /// Positive scrolls towards newer lines.
    pub fn scroll(&mut self, by: isize) {
        self.back = self.back.saturating_add_signed(-by);
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let lines = self.logs.lock();
        let height = usize::from(area.height.saturating_sub(2));
        self.back = self.back.min(lines.len().saturating_sub(height));
        let end = lines.len() - self.back;
        let shown: Vec<_> = lines
            .range(end.saturating_sub(height)..end)
            .map(|line| {
                let style = match line.split_whitespace().nth(1) {
                    Some("ERROR") => theme.bad,
                    Some("WARN") => theme.warn,
                    _ => theme.base,
                };
                ratatui::text::Line::styled(line.as_str(), style)
            })
            .collect();
        let title = match self.back {
            0 => " Log ".to_string(),
            n => format!(" Log ({n} newer below) "),
        };
        let block = Block::bordered().title(title).border_style(theme.muted);
        frame.render_widget(Paragraph::new(shown).block(block), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn events_become_lines_and_old_ones_are_dropped() {
        let logs = LogBuffer::default();
        logs.make_writer().write_all(b"one\ntwo\n").unwrap();
        assert_eq!(*logs.lock(), ["one", "two"]);
        for i in 0..MAX_LINES {
            logs.push(&i.to_string());
        }
        assert_eq!(logs.lock().len(), MAX_LINES);
        assert_eq!(logs.lock()[0], "0");
    }
}
