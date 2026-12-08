//! Scrolling: mouse wheel, drag-select auto-scroll and the scrollbar.

use glyphon::Cursor;

use crate::editor::Editor;
use crate::view::WindowState;
use crate::view::layout::{
    SCROLLBAR_WIDTH, TOP_BAR_HEIGHT, max_scroll_line, scroll_line_for_thumb_y, scrollbar_thumb,
    visible_rows,
};

impl WindowState {
    /// Scroll the document vertically by `d_lines` logical lines (positive =
    /// toward the end of the document). Sub-line deltas accumulate in
    /// `wheel_accum` so trackpad scrolling is smooth. Clamped to the
    /// view's scroll range.
    pub(crate) fn scroll_by(&mut self, d_lines: f32) {
        self.views[self.active].wheel_accum += d_lines;
        let whole = self.views[self.active].wheel_accum.trunc();
        self.views[self.active].wheel_accum -= whole;
        if whole == 0.0 {
            return; // not a full line yet — wait for more delta
        }
        let mut scroll = self.views[self.active].text_buffer.scroll();
        let max_line = self.views[self.active].max_scroll as i64;
        let new_line = (scroll.line as i64 + whole as i64).clamp(0, max_line);
        scroll.line = new_line as usize;
        scroll.vertical = 0.0; // wheel scrolling snaps to line boundaries
        self.views[self.active].text_buffer.set_scroll(scroll);
        self.views[self.active]
            .text_buffer
            .shape_until_scroll(&mut self.font_system, false);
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

    /// Scrollbar geometry in absolute screen coordinates:
    /// (column x, track top, thumb top, thumb height), or `None` when the
    /// document fits the viewport and no scrollbar is needed.
    pub(crate) fn scrollbar_geometry(&self, n_lines: usize) -> Option<(f32, f32, f32, f32)> {
        let track_x = self.surface_config.width as f32 - SCROLLBAR_WIDTH;
        let track_y = TOP_BAR_HEIGHT;
        let track_h = self.doc_viewport_height();
        let scroll_line = self.views[self.active].text_buffer.scroll().line;
        let max_scroll = self.views[self.active].max_scroll;
        let (thumb_y, thumb_h) = scrollbar_thumb(track_h, n_lines, max_scroll, scroll_line)?;
        Some((track_x, track_y, track_y + thumb_y, thumb_h))
    }

    /// Recompute view `idx`'s scroll range (`DocView::max_scroll`) from its
    /// current layout, and pull the scroll position back inside it. Called
    /// whenever the text, the viewport size or the font size changed —
    /// each of them changes how the last lines wrap.
    pub(crate) fn update_scroll_range(&mut self, idx: usize) {
        let visible = visible_rows(self.text_viewport_height(), self.line_height);
        let font_system = &mut self.font_system;
        let buffer = &mut self.views[idx].text_buffer;
        let n_lines = buffer.lines.len();
        let rows_from_end = (0..n_lines).rev().map(|i| {
            buffer
                .line_layout(font_system, i)
                .map_or(1, |rows| rows.len())
        });
        let max_scroll = max_scroll_line(rows_from_end, n_lines, visible);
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

    /// Jump the document scroll to `line` at the top of the viewport
    /// (snapped to whole lines, like wheel scrolling). Used by the scrollbar.
    pub(crate) fn set_scroll_line(&mut self, line: usize) {
        let mut scroll = self.views[self.active].text_buffer.scroll();
        if scroll.line == line {
            return;
        }
        scroll.line = line;
        scroll.vertical = 0.0;
        self.views[self.active].text_buffer.set_scroll(scroll);
        self.views[self.active]
            .text_buffer
            .shape_until_scroll(&mut self.font_system, false);
    }

    /// Left press inside the scrollbar column: on the thumb, begin a drag
    /// (recording where inside the thumb the grab happened, so it doesn't
    /// jump to the cursor); on the track, jump so the clicked spot lands at
    /// the same place in the viewport. Returns true when the press was
    /// consumed by the scrollbar.
    pub(crate) fn scrollbar_press(&mut self, x: f32, y: f32, n_lines: usize) -> bool {
        let Some((track_x, track_y, thumb_y, thumb_h)) = self.scrollbar_geometry(n_lines) else {
            return false; // no overflow — the column is just empty space
        };
        let track_h = self.doc_viewport_height();
        if x < track_x || y < track_y || y > track_y + track_h {
            return false;
        }
        if y >= thumb_y && y <= thumb_y + thumb_h {
            // Grabbed the thumb: remember the offset inside it.
            self.scrollbar_drag = Some(y - thumb_y);
        } else {
            // Track click: center the clicked position in the viewport.
            let rel = (y - track_y - thumb_h / 2.0).max(0.0);
            let max_scroll = self.views[self.active].max_scroll;
            if let Some(line) = scroll_line_for_thumb_y(track_h, n_lines, max_scroll, rel) {
                self.set_scroll_line(line);
            }
        }
        true
    }

    /// While dragging: move the thumb so its top follows `y - grab_offset`.
    pub(crate) fn scrollbar_drag_to(&mut self, y: f32, n_lines: usize) {
        let Some(grab) = self.scrollbar_drag else {
            return;
        };
        let track_h = self.doc_viewport_height();
        let thumb_y = (y - grab - TOP_BAR_HEIGHT).clamp(0.0, track_h);
        let max_scroll = self.views[self.active].max_scroll;
        if let Some(line) = scroll_line_for_thumb_y(track_h, n_lines, max_scroll, thumb_y) {
            self.set_scroll_line(line);
        }
    }
}
