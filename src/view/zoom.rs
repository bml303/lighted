//! Zoom: one factor for the whole window, and the document's font size.

use glyphon::{Metrics, Shaping};

use crate::view::WindowState;
use crate::view::layout::{LINE_NUMBER_GAP, MAX_FONT_SIZE, MIN_FONT_SIZE};
use crate::view::style::base_attrs;

/// Line height for a font size: 1.25×, on whole pixels so rows stay crisp.
pub(crate) fn line_height_for(font_size: f32) -> f32 {
    (font_size * 1.25).round()
}

/// The zoom factors Ctrl+= / Ctrl+- step through.
const ZOOM_STEP: f32 = 0.1;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 3.0;

impl WindowState {
    /// Zoom in (`steps` > 0) or out by that many steps of 10%.
    pub(crate) fn zoom_by(&mut self, steps: f32) {
        self.set_ui_scale(self.ui_scale + steps * ZOOM_STEP);
    }

    /// Back to 100%.
    pub(crate) fn zoom_reset(&mut self) {
        self.set_ui_scale(1.0);
    }

    /// Set the zoom factor (clamped, on whole steps) for the whole window:
    /// document, menus, tabs, file tree and status bar alike. Nothing is
    /// re-measured — sizes are logical — but the window now holds more or
    /// fewer logical pixels, so everything that fills it is laid out again.
    pub(crate) fn set_ui_scale(&mut self, scale: f32) {
        let scale = ((scale / ZOOM_STEP).round() * ZOOM_STEP).clamp(MIN_ZOOM, MAX_ZOOM);
        if scale == self.ui_scale {
            return;
        }
        self.ui_scale = scale;
        self.scale_changed();
    }

    /// The display's scale factor is now `dpi`: the window was moved to a
    /// monitor of another scale (125% to 150%), or its scale was changed.
    /// Laid out anew as a zoom is.
    pub(crate) fn set_dpi(&mut self, dpi: f32) {
        if dpi == self.dpi {
            return;
        }
        self.dpi = dpi;
        self.scale_changed();
    }

    /// Lay out anew for a changed `scale` (the zoom or the display's).
    fn scale_changed(&mut self) {
        // The window may have become too narrow for the sidebar's width.
        self.set_sidebar_width(self.sidebar_width);
        self.reflow_text();
        self.sidebar_scroll_by(0);
        self.reshape_sidebar();
        self.palette_rebuild();
        self.window.request_redraw();
    }

    /// Set the terminal's font size, in percent of the document's (see
    /// `set_font_size`, which applies it).
    pub(crate) fn set_terminal_percent(&mut self, percent: f32) {
        self.terminal_percent = percent;
        self.set_font_size(self.font_size);
    }

    /// Does the system (or the app) have a font of family `name`?
    pub(crate) fn font_installed(&self, name: &str) -> bool {
        self.font_system.db().faces().any(|face| {
            face.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(name))
        })
    }

    /// The advance width of one monospace digit at `metrics`, in `attrs`.
    fn measure_char(&mut self, metrics: Metrics, attrs: &glyphon::Attrs) -> f32 {
        let mut probe = glyphon::Buffer::new(&mut self.font_system, metrics);
        probe.set_size(None, None);
        probe.set_text("0", attrs, Shaping::Advanced, None);
        probe.shape_until_scroll(&mut self.font_system, false);
        probe
            .layout_runs()
            .next()
            .map(|run| run.line_w)
            .filter(|w| *w > 0.0)
            .unwrap_or(metrics.font_size * 0.6)
    }

    /// Set the document font size (clamped) and re-lay-out everything that
    /// depends on it: every tab's text, the line-number column and its
    /// width. (Zooming does not go through here; it scales everything.)
    pub(crate) fn set_font_size(&mut self, font_size: f32) {
        self.font_size = font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.line_height = line_height_for(self.font_size);
        let metrics = Metrics::new(self.font_size, self.line_height);

        // Measure one monospace digit at the new size; the line-number
        // column width derives from it.
        let attrs = base_attrs(&self.theme);
        self.char_width = self.measure_char(metrics, &attrs);

        // The terminal's text is a size of its own.
        let terminal_size = (self.font_size * self.terminal_percent / 100.0).max(4.0);
        self.terminal_line_height = line_height_for(terminal_size);
        let terminal_metrics = Metrics::new(terminal_size, self.terminal_line_height);
        let attrs = crate::view::style::terminal_attrs();
        self.terminal_char_width = self.measure_char(terminal_metrics, &attrs);
        self.terminal.buffer.set_metrics(terminal_metrics);
        for view in &mut self.views {
            view.text_buffer.set_metrics(metrics);
            view.line_number_buffer.set_metrics(metrics);
            view.hint_buffer.set_metrics(metrics);
            view.sticky_buffer.set_metrics(metrics);
            view.sticky_key = (Vec::new(), u64::MAX);
            view.hint_key = String::new();
            view.line_number_key = (Vec::new(), usize::MAX);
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
