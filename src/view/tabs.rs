//! Tab labels and the window title.

use glyphon::{Attrs, Buffer, Cursor, Family, Metrics, Shaping};

use crate::editor::Editor;
use crate::view::WindowState;
use crate::view::layout::{TAB_LABEL_FONT, TAB_PADDING_X, TabHit, tab_strip};

impl WindowState {
    /// Recompute the screen rectangles used to hit-test the tab bars.
    pub(crate) fn update_tab_hit_rects(&mut self) {
        self.tab_hit_rects.clear();
        for (p, pane) in self.panes.list.iter().enumerate() {
            let (pane_x, pane_w) = self.pane_rect(p);
            let tabs: Vec<(usize, f32)> = pane
                .tabs
                .iter()
                .filter_map(|&index| Some((index, *self.tab_widths.get(index)?)))
                .collect();
            let widths: Vec<f32> = tabs.iter().map(|(_, width)| *width).collect();
            let current = tabs.iter().position(|(index, _)| *index == pane.current);
            for (place, x, w, whole, cut) in tab_strip(&widths, current, pane_w) {
                self.tab_hit_rects.push(TabHit {
                    index: tabs[place].0,
                    x: pane_x + x,
                    w,
                    label_x: pane_x + whole,
                    cut,
                });
            }
        }
    }

    /// Rebuild the label buffers + measured widths for every tab (view).
    pub(crate) fn rebuild_tabs(&mut self, editors: &[Editor]) {
        self.tab_buffers.clear();
        self.tab_widths.clear();
        let metrics = Metrics::new(TAB_LABEL_FONT, TAB_LABEL_FONT * 1.5);
        for idx in 0..self.views.len() {
            let editor = &editors[self.views[idx].doc];
            // A preliminary tab that is edited is there to stay.
            self.views[idx].transient &= !editor.dirty;
            let label = editor.label();
            let attrs = Attrs::new().family(Family::Monospace);
            let attrs = if self.views[idx].transient {
                attrs.style(glyphon::Style::Italic)
            } else {
                attrs
            };
            let mut buf = Buffer::new(&mut self.font_system, metrics);
            buf.set_size(None, None); // no wrapping: tabs size to their label
            buf.set_text(&label, &attrs, Shaping::Advanced, None);
            buf.shape_until_scroll(&mut self.font_system, false);
            // Measure the label: cursor position at end-of-text.
            let text_w = buf
                .cursor_position(&Cursor::new(0, label.len()))
                .map(|(x, _)| x)
                .unwrap_or(0.0);
            // The label already ends in " ×", so the tab is just the label
            // plus padding; the close hit zone (`CLOSE_ZONE`) is the tab's
            // right end, where that × is drawn.
            self.tab_widths.push(text_w + TAB_PADDING_X * 2.0);
            self.tab_buffers.push(buf);
        }
    }

    /// Update the OS window title for the active editor.
    pub(crate) fn update_title(&mut self, editor: &Editor) {
        // (The title then says that nothing is drawn any more.)
        if self.graphics_lost {
            return;
        }
        let dot = if editor.dirty { " ●" } else { "" };
        let title = format!("lighted — {}{}", editor.title(), dot);
        self.window.set_title(&title);
        self.set_title_bar_text(&title);
    }
}
