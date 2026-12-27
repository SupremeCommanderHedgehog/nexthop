// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

use ratatui::style::{Color, Modifier, Style};

/// Colours for one of the two themes. Uses the fixed 256-colour palette
/// so the result does not depend on the terminal's own colour scheme.
#[derive(Clone, Copy)]
pub struct Theme {
    pub base: Style,
    pub muted: Style,
    pub accent: Style,
    pub good: Style,
    pub warn: Style,
    pub bad: Style,
    /// The focused or active item.
    pub selected: Style,
    /// A text field with the cursor in it.
    pub editing: Style,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        let [bg, fg, muted, accent, good, warn, bad] = if dark {
            [234, 252, 245, 75, 78, 221, 203]
        } else {
            [231, 235, 242, 25, 28, 130, 160]
        }
        .map(Color::Indexed);
        let base = Style::new().bg(bg).fg(fg);
        Self {
            base,
            muted: base.fg(muted),
            accent: base.fg(accent),
            good: base.fg(good),
            warn: base.fg(warn),
            bad: base.fg(bad),
            selected: Style::new().bg(accent).fg(bg).add_modifier(Modifier::BOLD),
            editing: base.fg(accent).add_modifier(Modifier::UNDERLINED),
        }
    }
}
