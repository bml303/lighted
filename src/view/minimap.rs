//! The minimap: a narrow strip at a pane's right edge, left of the
//! scrollbar, with every line of the document drawn as small strokes in
//! its colors, and a box over the lines that are on screen. A click or a
//! drag in it scrolls there.
//!
//! One line is `ROW` high and one character `COLUMN` wide. A document
//! longer than the strip has room for scrolls the strip along with it, in
//! proportion, so its first and last lines show at the top and the bottom.

use crate::editor::Editor;
use crate::view::WindowState;
use crate::view::layout::{SCROLLBAR_WIDTH, TOP_BAR_HEIGHT};
use crate::view::style::rgba;

/// How wide the strip is.
pub(crate) const MINIMAP_WIDTH: f32 = 100.0;
/// How high one line is, and how wide one character.
const ROW: f32 = 2.0;
const COLUMN: f32 = 1.0;
/// Panes narrower than this have no minimap: the text needs the room.
const NARROWEST_PANE: f32 = 520.0;
/// The columns a tab advances to the next multiple of, as in the text.
const TAB_COLUMNS: usize = 8;

/// A rectangle, `(x, y, w, h)`, and its color.
type ColoredRect = ((f32, f32, f32, f32), [f32; 4]);

/// The line at the strip's top, for a document of `lines` lines in a strip
/// of `rows` rows, scrolled to `scroll` of `max_scroll`.
pub(crate) fn first_row(lines: usize, rows: usize, scroll: usize, max_scroll: usize) -> usize {
    if lines <= rows || max_scroll == 0 {
        return 0;
    }
    let share = scroll.min(max_scroll) as f32 / max_scroll as f32;
    ((lines - rows) as f32 * share).round() as usize
}

/// The strokes of one line: the column where each starts, how many
/// columns it takes, and its color, for the runs of characters that are
/// not blank. `color_at` gives the color of the character at a byte.
/// Nothing past `columns`.
pub(crate) fn strokes<C: Copy + PartialEq>(
    line: &str,
    columns: usize,
    mut color_at: impl FnMut(usize) -> C,
) -> Vec<(usize, usize, C)> {
    let mut out: Vec<(usize, usize, C)> = Vec::new();
    let mut column = 0;
    let mut joined = false; // the last character went into the last stroke
    for (byte, c) in line.char_indices() {
        if column >= columns {
            break;
        }
        if c == '\t' {
            column = (column / TAB_COLUMNS + 1) * TAB_COLUMNS;
            joined = false;
            continue;
        }
        if c.is_whitespace() {
            column += 1;
            joined = false;
            continue;
        }
        let color = color_at(byte);
        match out.last_mut() {
            Some((start, len, last)) if joined && *last == color && *start + *len == column => {
                *len += 1;
            }
            _ => out.push((column, 1, color)),
        }
        joined = true;
        column += 1;
    }
    out
}

impl WindowState {
    /// How wide pane `pane`'s minimap is: none when it is off, or the pane
    /// too narrow.
    pub(crate) fn minimap_width(&self, pane: usize) -> f32 {
        let (_, pane_w) = self.pane_rect(pane);
        if self.minimap && pane_w >= NARROWEST_PANE {
            MINIMAP_WIDTH
        } else {
            0.0
        }
    }

    /// What a pane keeps at its right edge, beside the text: the
    /// scrollbar, and the minimap.
    pub(crate) fn right_gutter(&self, pane: usize) -> f32 {
        SCROLLBAR_WIDTH + self.minimap_width(pane)
    }

    /// What view `idx` keeps at its pane's right edge, beside its text:
    /// the scrollbar, and the minimap if the view has one. (A preview has
    /// none, and its text is laid out into that room: clipping it at the
    /// pane's `right_gutter` cut its lines off.)
    pub(crate) fn view_right_gutter(&self, idx: usize) -> f32 {
        SCROLLBAR_WIDTH + self.minimap_rect(idx).map_or(0.0, |(_, _, width, _)| width)
    }

    /// Where view `idx`'s minimap is, as `(x, y, w, h)`, if it has one
    /// (documents do, previews don't).
    pub(crate) fn minimap_rect(&self, idx: usize) -> Option<(f32, f32, f32, f32)> {
        let pane = self.panes.of(idx);
        let width = self.minimap_width(pane);
        let view = &self.views[idx];
        if width == 0.0 || view.preview_code.is_some() || view.picture.is_some() {
            return None;
        }
        let (pane_x, pane_w) = self.pane_rect(pane);
        let x = pane_x + pane_w - SCROLLBAR_WIDTH - width;
        Some((x, TOP_BAR_HEIGHT, width, self.doc_viewport_height()))
    }

    /// The line at the top of view `idx`'s minimap, and how many rows it
    /// has, for `lines` lines.
    fn minimap_rows(&self, idx: usize, lines: usize) -> (usize, usize) {
        let height = self.doc_viewport_height();
        let rows = (height / ROW).floor().max(1.0) as usize;
        let view = &self.views[idx];
        let scroll = view.text_buffer.scroll().line;
        (first_row(lines, rows, scroll, view.max_scroll), rows)
    }

    /// The first and last line on screen in view `idx`.
    fn lines_on_screen(&self, idx: usize) -> (usize, usize) {
        let mut runs = self.views[idx].text_buffer.layout_runs().map(|r| r.line_i);
        let first = runs.next().unwrap_or(0);
        (first, runs.last().unwrap_or(first))
    }

    /// What view `idx`'s minimap draws: the box over the lines on screen,
    /// then each line's strokes, as rectangles with their colors.
    pub(crate) fn minimap_rects(&self, idx: usize, editor: &Editor) -> Vec<ColoredRect> {
        let Some((x, y, w, h)) = self.minimap_rect(idx) else {
            return Vec::new();
        };
        let lines = editor.lines();
        let (first, rows) = self.minimap_rows(idx, lines.len());
        let mut rects = Vec::new();

        // The box over what is on screen.
        let (top, bottom) = self.lines_on_screen(idx);
        let box_top = y + top.saturating_sub(first) as f32 * ROW;
        let box_h = ((bottom + 1).saturating_sub(top.max(first)) as f32 * ROW).max(ROW);
        if box_top < y + h {
            let mut shade = rgba(self.theme.foreground);
            shade[3] = 0.08;
            rects.push(((x, box_top, w, box_h.min(y + h - box_top)), shade));
        }

        // The lines, in their colors (or the text's, without highlighting).
        let view = &self.views[idx];
        let plain = self.theme.foreground;
        let columns = (w / COLUMN) as usize;
        for (row, line) in lines.iter().enumerate().skip(first).take(rows) {
            let spans = view.highlighter.line(row);
            let color_at = |byte: usize| {
                spans
                    .iter()
                    .find(|span| span.range.contains(&byte))
                    .map_or(plain, |span| span.color)
            };
            let top = y + (row - first) as f32 * ROW;
            for (column, len, color) in strokes(line, columns, color_at) {
                let mut color = rgba(color);
                color[3] = 0.7;
                let rect = (
                    x + column as f32 * COLUMN,
                    top,
                    len as f32 * COLUMN,
                    ROW * 0.75,
                );
                rects.push((rect, color));
            }
        }
        rects
    }

    /// The minimap of the view at `(x, y)`, if a press there is on one:
    /// start following the mouse, and scroll there.
    pub(crate) fn minimap_press(&mut self, x: f32, y: f32, editors: &[Editor]) -> bool {
        let Some(pane) = self.pane_at(x, y) else {
            return false;
        };
        let idx = self.panes.list[pane].current;
        let Some((mx, my, mw, mh)) = self.minimap_rect(idx) else {
            return false;
        };
        if x < mx || x >= mx + mw || y < my || y >= my + mh {
            return false;
        }
        self.minimap_drag = Some(idx);
        self.minimap_drag_to(y, editors);
        true
    }

    /// While the mouse is held on a minimap: scroll its view so that the
    /// line under the mouse is in the middle of the screen.
    pub(crate) fn minimap_drag_to(&mut self, y: f32, editors: &[Editor]) {
        let Some(idx) = self.minimap_drag else {
            return;
        };
        // (Its view may be gone: a tab closed by a key while the mouse
        // is held.)
        let Some(editor) = self.views.get(idx).and_then(|view| editors.get(view.doc)) else {
            self.minimap_drag = None;
            return;
        };
        let Some((_, my, _, mh)) = self.minimap_rect(idx) else {
            return;
        };
        let lines = editor.lines().len();
        let (first, rows) = self.minimap_rows(idx, lines);
        let at = ((y - my).clamp(0.0, mh) / ROW) as usize;
        // A document longer than the strip: by where on the strip, so the
        // whole document is in reach.
        let line = if lines > rows {
            ((y - my).clamp(0.0, mh) / mh * lines as f32) as usize
        } else {
            first + at
        };
        let (top, bottom) = self.lines_on_screen(idx);
        let half = bottom.saturating_sub(top).div_ceil(2);
        let target = line.saturating_sub(half).min(self.views[idx].max_scroll);
        self.set_scroll_line(idx, target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_scrolls_in_proportion() {
        // Short documents start at the top.
        assert_eq!(first_row(50, 100, 10, 20), 0);
        // Long ones show their start at the start and their end at the end.
        assert_eq!(first_row(1000, 100, 0, 900), 0);
        assert_eq!(first_row(1000, 100, 900, 900), 900);
        assert_eq!(first_row(1000, 100, 450, 900), 450);
    }

    #[test]
    fn strokes_are_runs_of_text_in_one_color() {
        // Words, split at blanks; indentation by tabs and spaces.
        let words = strokes("  let x = 1;", 100, |_| 'a');
        assert_eq!(words, [(2, 3, 'a'), (6, 1, 'a'), (8, 1, 'a'), (10, 2, 'a')]);
        assert_eq!(strokes("\tx", 100, |_| 'a'), [(8, 1, 'a')]);
        // A change of color starts a stroke.
        let colored = strokes("ab.cd", 100, |byte| if byte < 2 { 'k' } else { 'p' });
        assert_eq!(colored, [(0, 2, 'k'), (2, 3, 'p')]);
        // Nothing past the strip's width.
        assert_eq!(strokes("abcdef", 3, |_| 'a'), [(0, 3, 'a')]);
        assert!(strokes("   ", 100, |_| 'a').is_empty());
    }
}
