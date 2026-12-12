//! Scrolling: mouse wheel, drag-select auto-scroll and the scrollbar.

use glyphon::{Cursor, Wrap};

use crate::editor::Editor;
use crate::view::WindowState;
use crate::view::layout::{
    SCROLLBAR_WIDTH, TOP_BAR_HEIGHT, max_scroll_line, scroll_line_for_thumb_y, scrollbar_thumb,
    visible_rows,
};

impl WindowState {
    /// Scroll the active document (see `scroll_view_by`).
    pub(crate) fn scroll_by(&mut self, d_lines: f32) {
        self.scroll_view_by(self.active, d_lines);
    }

    /// Scroll view `idx` vertically by `d_lines` logical lines (positive =
    /// toward the end of the document). Sub-line deltas accumulate in
    /// `wheel_accum` so trackpad scrolling is smooth. Clamped to the
    /// view's scroll range.
    pub(crate) fn scroll_view_by(&mut self, idx: usize, d_lines: f32) {
        let view = &mut self.views[idx];
        view.wheel_accum += d_lines;
        let whole = view.wheel_accum.trunc();
        view.wheel_accum -= whole;
        if whole == 0.0 {
            return; // not a full line yet — wait for more delta
        }
        let mut scroll = view.text_buffer.scroll();
        // Line by line, passing over what is folded away.
        let mut line = scroll.line.min(view.max_scroll);
        for _ in 0..whole.abs() as usize {
            let next = if whole > 0.0 {
                let next = line + 1;
                Some(view.folds.span(next).map_or(next, |(_, last)| last + 1))
                    .filter(|next| *next <= view.max_scroll)
            } else {
                let next = line.checked_sub(1);
                next.map(|next| view.folds.span(next).map_or(next, |(first, _)| first - 1))
            };
            match next {
                Some(next) => line = next,
                None => break,
            }
        }
        scroll.line = line;
        scroll.vertical = 0.0; // wheel scrolling snaps to line boundaries
        view.text_buffer.set_scroll(scroll);
        view.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    /// What the setting means for a document's text buffer.
    pub(crate) fn wrap(&self) -> Wrap {
        if self.word_wrap {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        }
    }

    /// Turn word wrap on or off for every document (previews keep it).
    pub(crate) fn set_word_wrap(&mut self, on: bool) {
        self.word_wrap = on;
        let wrap = self.wrap();
        for view in &mut self.views {
            if view.preview_code.is_some() || view.hex {
                continue;
            }
            view.text_buffer.set_wrap(wrap);
            let mut scroll = view.text_buffer.scroll();
            scroll.horizontal = 0.0;
            view.text_buffer.set_scroll(scroll);
            view.line_number_key.1 = usize::MAX; // rows changed: rebuild
        }
        self.reflow_text();
        self.window.request_redraw();
    }

    /// Scroll view `idx` sideways by `dx` pixels (positive = toward the
    /// ends of the lines). Only with word wrap off; stops when the longest
    /// line in view ends at the right edge.
    pub(crate) fn scroll_view_sideways(&mut self, idx: usize, dx: f32) {
        if self.word_wrap || self.views[idx].preview_code.is_some() {
            return;
        }
        let width = self.text_width_in(self.panes.of(idx), self.views[idx].line_number_width);
        let view = &mut self.views[idx];
        let longest = view
            .text_buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        // A little room after the end, for the cursor.
        let max = (longest + self.char_width * 2.0 - width).max(0.0);
        let mut scroll = view.text_buffer.scroll();
        // Already further right (a longer line was in view): don't jump back.
        let max = max.max(scroll.horizontal);
        scroll.horizontal = (scroll.horizontal + dx).clamp(0.0, max);
        view.text_buffer.set_scroll(scroll);
    }

    /// Drag selection: move the cursor to the text position under the mouse,
    /// leaving the anchor where the press put it. Dragging past the top or
    /// bottom edge of the document area scrolls one line per mouse move, so
    /// a selection can extend beyond what's visible.
    pub(crate) fn drag_select_to(&mut self, editor: &mut Editor, mx: f32, my: f32) {
        let (ox, oy) = self.text_origin();
        let top = TOP_BAR_HEIGHT;
        let bottom = TOP_BAR_HEIGHT + self.doc_viewport_height();
        if my < top {
            self.scroll_by(-1.0);
        } else if my >= bottom {
            self.scroll_by(1.0);
        }
        // Hit-test inside the visible text rows only: above the first row
        // cosmic-text would snap to the row's start, below the last it finds
        // nothing.
        let y = (my - oy).clamp(0.0, (bottom - oy - 1.0).max(0.0));
        let x = (mx - ox).max(0.0);
        editor.cursor = match self.views[self.active].text_buffer.hit(x, y) {
            // Drop the hit's affinity: it must not leak into editor state.
            Some(hit) => Cursor::new(hit.line, hit.index),
            // No row under the mouse: it is below the last line of a
            // document shorter than the viewport — select to the very end.
            None => {
                let last = editor.lines().len() - 1;
                Cursor::new(last, editor.lines()[last].len())
            }
        };
        self.sync_cursor(editor);
    }

    /// Geometry of view `idx`'s scrollbar in absolute screen coordinates:
    /// (column x, track top, thumb top, thumb height), or `None` when the
    /// document fits the viewport and no scrollbar is needed.
    pub(crate) fn scrollbar_geometry(
        &self,
        idx: usize,
        n_lines: usize,
    ) -> Option<(f32, f32, f32, f32)> {
        let (pane_x, pane_w) = self.pane_rect(self.panes.of(idx));
        let track_x = pane_x + pane_w - SCROLLBAR_WIDTH;
        let track_y = TOP_BAR_HEIGHT;
        let track_h = self.doc_viewport_height();
        let scroll_line = self.views[idx].text_buffer.scroll().line;
        let max_scroll = self.views[idx].max_scroll;
        let (thumb_y, thumb_h) = scrollbar_thumb(track_h, n_lines, max_scroll, scroll_line)?;
        Some((track_x, track_y, track_y + thumb_y, thumb_h))
    }

    /// Recompute view `idx`'s scroll range (`DocView::max_scroll`) from its
    /// current layout, and pull the scroll position back inside it. Called
    /// whenever the text, the viewport size or the font size changed —
    /// each of them changes how the last lines wrap.
    pub(crate) fn update_scroll_range(&mut self, idx: usize) {
        // A document's rows are all one height, so its last page is
        // counted in rows. A preview's rows differ (headings are taller):
        // there it is measured in pixels.
        let in_pixels = self.views[idx].preview_code.is_some();
        let line_height = self.line_height;
        let visible = if in_pixels {
            self.text_viewport_height().floor() as usize
        } else {
            visible_rows(self.text_viewport_height(), line_height)
        };
        let font_system = &mut self.font_system;
        let buffer = &mut self.views[idx].text_buffer;
        let n_lines = buffer.lines.len();
        let rows_from_end = (0..n_lines).rev().map(|i| {
            let rows = buffer.line_layout(font_system, i);
            if in_pixels {
                let height = |rows: &[glyphon::cosmic_text::LayoutLine]| -> f32 {
                    rows.iter()
                        .map(|row| row.line_height_opt.unwrap_or(line_height))
                        .sum()
                };
                rows.map_or(line_height, height).ceil() as usize
            } else {
                // (A line folded away is a row of no height: none.)
                rows.map_or(1, |rows| {
                    rows.iter()
                        .filter(|row| row.line_height_opt != Some(0.0))
                        .count()
                })
            }
        });
        let max_scroll = max_scroll_line(rows_from_end, n_lines, visible);
        // (Should that be a line folded away: the first one in sight
        // after it is what is on top then.)
        let max_scroll = match self.views[idx].folds.span(max_scroll) {
            Some((_, last)) if last + 1 < n_lines => last + 1,
            Some((first, _)) => first - 1,
            None => max_scroll,
        };
        self.views[idx].max_scroll = max_scroll;

        let mut scroll = self.views[idx].text_buffer.scroll();
        if scroll.line > max_scroll {
            scroll.line = max_scroll;
            scroll.vertical = 0.0;
            self.views[idx].text_buffer.set_scroll(scroll);
            self.views[idx]
                .text_buffer
                .shape_until_scroll(&mut self.font_system, false);
        }
    }

    /// Jump view `idx`'s scroll to `line` at the top of the viewport
    /// (snapped to whole lines, like wheel scrolling). Used by the scrollbar.
    pub(crate) fn set_scroll_line(&mut self, idx: usize, line: usize) {
        let view = &mut self.views[idx];
        let mut scroll = view.text_buffer.scroll();
        if scroll.line == line {
            return;
        }
        scroll.line = line;
        scroll.vertical = 0.0;
        view.text_buffer.set_scroll(scroll);
        view.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    /// Left press inside a pane's scrollbar column: on the thumb, begin a
    /// drag (recording where inside the thumb the grab happened, so it
    /// doesn't jump to the cursor); on the track, jump so the clicked spot
    /// lands at the same place in the viewport. Returns true when the press
    /// was consumed by the scrollbar. The pane need not be the focused one.
    pub(crate) fn scrollbar_press(&mut self, x: f32, y: f32, editors: &[Editor]) -> bool {
        let Some(pane) = self.pane_at(x, y) else {
            return false;
        };
        let idx = self.panes.list[pane].current;
        let n_lines = editors[self.views[idx].doc].lines().len();
        let Some((track_x, track_y, thumb_y, thumb_h)) = self.scrollbar_geometry(idx, n_lines)
        else {
            return false; // no overflow — the column is just empty space
        };
        let track_h = self.doc_viewport_height();
        if x < track_x || x >= track_x + SCROLLBAR_WIDTH || y < track_y || y > track_y + track_h {
            return false;
        }
        if y >= thumb_y && y <= thumb_y + thumb_h {
            // Grabbed the thumb: remember the offset inside it.
            self.scrollbar_drag = Some((idx, y - thumb_y));
        } else {
            // Track click: center the clicked position in the viewport.
            let rel = (y - track_y - thumb_h / 2.0).max(0.0);
            let max_scroll = self.views[idx].max_scroll;
            if let Some(line) = scroll_line_for_thumb_y(track_h, n_lines, max_scroll, rel) {
                self.set_scroll_line(idx, line);
            }
        }
        true
    }

    /// While dragging: move the thumb so its top follows `y - grab_offset`.
    pub(crate) fn scrollbar_drag_to(&mut self, y: f32, editors: &[Editor]) {
        let Some((idx, grab)) = self.scrollbar_drag else {
            return;
        };
        let Some(editor) = self.views.get(idx).and_then(|view| editors.get(view.doc)) else {
            return;
        };
        let n_lines = editor.lines().len();
        let track_h = self.doc_viewport_height();
        let thumb_y = (y - grab - TOP_BAR_HEIGHT).clamp(0.0, track_h);
        let max_scroll = self.views[idx].max_scroll;
        if let Some(line) = scroll_line_for_thumb_y(track_h, n_lines, max_scroll, thumb_y) {
            self.set_scroll_line(idx, line);
        }
    }
}
