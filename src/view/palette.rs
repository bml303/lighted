//! The command palette's view state: the query, the matching commands, the
//! selection, and the overlay's geometry. (Key and click handling is in
//! `app::palette`; the matching in `command::fuzzy_score`.)

use glyphon::{Attrs, Buffer, Family, Metrics, Shaping};

use crate::command::{Command, Keymap, fuzzy_score};
use crate::view::WindowState;
use crate::view::layout::{MENU_FONT, MENU_PADDING_X, MENU_ROW_HEIGHT, MenuRect, TOP_BAR_HEIGHT};

/// Widest the palette gets, in physical pixels (narrower in small windows).
const PALETTE_WIDTH: f32 = 520.0;
/// How many commands are listed at once; the rest scroll.
const PALETTE_ROWS: usize = 12;
/// Space between the box's edge and its rows.
const PALETTE_PAD: f32 = 4.0;

/// The palette while it is open.
pub(crate) struct Palette {
    /// What the user typed.
    pub(crate) query: String,
    /// Commands matching the query, best match first.
    pub(crate) matches: Vec<Command>,
    /// Index into `matches` of the highlighted command.
    pub(crate) selected: usize,
    /// Index into `matches` of the first listed row (the list scrolls to
    /// keep the selection visible).
    pub(crate) top: usize,
}

impl WindowState {
    /// Build the palette's row text for every command: its title, with its
    /// key binding (if any) in an aligned second column. Called once, with
    /// the keymap.
    pub(crate) fn set_palette_labels(&mut self, keymap: &Keymap) {
        let title_w = Command::ALL
            .iter()
            .map(|c| c.title().chars().count())
            .max()
            .unwrap_or(0);
        self.palette_labels = Command::ALL
            .iter()
            .filter(|c| **c != Command::ShowPalette)
            .map(|command| {
                let label = match keymap.chord_for(*command) {
                    Some(chord) => format!("{:<title_w$}    {}", command.title(), chord.label()),
                    None => command.title().to_string(),
                };
                (*command, label)
            })
            .collect();
    }

    /// Open the palette with an empty query (all commands listed).
    pub(crate) fn open_palette(&mut self) {
        self.open_menu_at(None); // the palette and a dropdown never coexist
        self.palette = Some(Palette {
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            top: 0,
        });
        self.palette_refresh();
    }

    pub(crate) fn close_palette(&mut self) {
        self.palette = None;
        self.window.request_redraw();
    }

    /// The query changed: recompute the matches (best first; ties keep the
    /// command list's order) and select the first.
    pub(crate) fn palette_refresh(&mut self) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        let mut scored: Vec<(i32, Command)> = self
            .palette_labels
            .iter()
            .filter_map(|(command, _)| {
                fuzzy_score(&palette.query, command.title()).map(|score| (score, *command))
            })
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score)); // stable
        palette.matches = scored.into_iter().map(|(_, command)| command).collect();
        palette.selected = 0;
        palette.top = 0;
        self.palette_rebuild();
    }

    /// Move the selection by `delta` rows, wrapping around.
    pub(crate) fn palette_move(&mut self, delta: i32) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        let n = palette.matches.len() as i32;
        if n == 0 {
            return;
        }
        palette.selected = (palette.selected as i32 + delta).rem_euclid(n) as usize;
        self.palette_rebuild();
    }

    /// Select the listed row `row` (0 = first visible), e.g. on mouse hover.
    /// Returns true if the selection changed.
    pub(crate) fn palette_select_row(&mut self, row: usize) -> bool {
        let Some(palette) = self.palette.as_mut() else {
            return false;
        };
        let idx = palette.top + row;
        if idx >= palette.matches.len() || idx == palette.selected {
            return false;
        }
        palette.selected = idx;
        self.palette_rebuild();
        true
    }

    /// The highlighted command, if the list isn't empty.
    pub(crate) fn palette_selected(&self) -> Option<Command> {
        let palette = self.palette.as_ref()?;
        palette.matches.get(palette.selected).copied()
    }

    /// Re-shape the palette's text: the input row, then the listed rows.
    /// Also scrolls the list so the selection is visible.
    pub(crate) fn palette_rebuild(&mut self) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        if palette.selected < palette.top {
            palette.top = palette.selected;
        } else if palette.selected >= palette.top + PALETTE_ROWS {
            palette.top = palette.selected + 1 - PALETTE_ROWS;
        }
        let mut text = format!("> {}▏", palette.query);
        if palette.matches.is_empty() {
            text.push_str("\n  no matching commands");
        }
        for command in palette.matches.iter().skip(palette.top).take(PALETTE_ROWS) {
            let label = self
                .palette_labels
                .iter()
                .find(|(c, _)| c == command)
                .map_or("", |(_, label)| label.as_str());
            text.push_str("\n  ");
            text.push_str(label);
        }
        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
        );
        buffer.set_size(None, None);
        buffer.set_text(
            &text,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut self.font_system, false);
        self.palette_buffer = buffer;
        self.window.request_redraw();
    }

    /// Screen-space geometry of the open palette: the whole box, and one
    /// rect per listed command row (the input row is the strip above them).
    /// `None` when the palette is closed.
    pub(crate) fn palette_geometry(&self) -> Option<(MenuRect, Vec<MenuRect>)> {
        let palette = self.palette.as_ref()?;
        let window_w = self.surface_config.width as f32;
        let w = PALETTE_WIDTH.min(window_w - 40.0).max(100.0);
        let x = ((window_w - w) / 2.0).round();
        let y = TOP_BAR_HEIGHT + 6.0;
        let listed = palette
            .matches
            .len()
            .saturating_sub(palette.top)
            .min(PALETTE_ROWS);
        // One row for the input, then the list (or the "no matches" line).
        let rows = 1 + listed.max(1);
        let h = rows as f32 * MENU_ROW_HEIGHT + PALETTE_PAD * 2.0;
        let items = (0..listed)
            .map(|i| {
                (
                    x,
                    y + PALETTE_PAD + (i + 1) as f32 * MENU_ROW_HEIGHT,
                    w,
                    MENU_ROW_HEIGHT,
                )
            })
            .collect();
        Some(((x, y, w, h), items))
    }

    /// Which listed row (0 = first visible) is at `(x, y)`, if any.
    pub(crate) fn palette_row_at(&self, x: f32, y: f32) -> Option<usize> {
        let (_, items) = self.palette_geometry()?;
        items
            .iter()
            .position(|(ix, iy, iw, ih)| x >= *ix && x < ix + iw && y >= *iy && y < iy + ih)
    }

    /// Where the palette's text goes: the top-left corner of its first row.
    pub(crate) fn palette_text_origin(&self) -> Option<(f32, f32)> {
        let ((x, y, _, _), _) = self.palette_geometry()?;
        Some((x + MENU_PADDING_X, y + PALETTE_PAD))
    }
}
