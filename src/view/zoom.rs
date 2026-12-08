//! Zoom: the document font size, shared by every tab.

use glyphon::{Metrics, Shaping};

use crate::view::WindowState;
use crate::view::layout::{DEFAULT_FONT_SIZE, LINE_NUMBER_GAP, MAX_FONT_SIZE, MIN_FONT_SIZE};
use crate::view::style::base_attrs;

/// Line height for a font size: 1.25×, on whole pixels so rows stay crisp.
pub(crate) fn line_height_for(font_size: f32) -> f32 {
    (font_size * 1.25).round()
}

impl WindowState {
    /// Change the font size by `delta` pixels, within the allowed range.
    pub(crate) fn zoom_by(&mut self, delta: f32) {
        self.set_font_size(self.font_size + delta);
    }

    /// Back to the default font size.
    pub(crate) fn zoom_reset(&mut self) {
        self.set_font_size(DEFAULT_FONT_SIZE);
    }

    /// Set the document font size (clamped) and re-lay-out everything that
    /// depends on it: every tab's text, the line-number column and its
    /// width. Chrome (menus, tabs, file tree, status bar) keeps its size.
    pub(crate) fn set_font_size(&mut self, font_size: f32) {
        self.font_size = font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = line_height_for(self.font_size);
        let metrics = Metrics::new(self.font_size, self.line_height);

        // Measure one monospace digit at the new size; the line-number
        // column width derives from it. (This borrows the line-number
        // buffer, so its cache key is cleared to force a rebuild.)
        self.line_number_buffer.set_metrics(metrics);
        self.line_number_buffer
            .set_text("0", &base_attrs(&self.theme), Shaping::Advanced, None);
        self.line_number_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.char_width = self
            .line_number_buffer
            .layout_runs()
            .next()
            .map(|run| run.line_w)
            .filter(|w| *w > 0.0)
            .unwrap_or(self.font_size * 0.6);
        self.line_number_key = (Vec::new(), usize::MAX);

        for view in &mut self.views {
            view.text_buffer.set_metrics(metrics);
            view.line_number_width =
                view.line_number_digits as f32 * self.char_width + LINE_NUMBER_GAP;
        }
        self.reflow_text();
        self.window.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_height_is_whole_pixels() {
        assert_eq!(line_height_for(16.0), 20.0);
        assert_eq!(line_height_for(17.0), 21.0);
        assert_eq!(line_height_for(8.0), 10.0);
    }
}
