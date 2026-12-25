//! The text an input method is composing (the "preedit"): on a Mac, the
//! accent of a dead key (^, ¨, ´, `, ~) until the letter that takes it is
//! typed, or what is held for the accent menu. It is not in the document
//! yet: it is drawn over the text at the cursor, underlined, the way the
//! Mac's own text fields show it, and goes when the input method commits
//! it (see `app::input::ime_commit`) or gives it up.
//!
//! The palette and the find bar show it in their input instead. Wherever
//! it is, the system is told where the cursor is, so that its pop-ups —
//! the accent menu, an input method's candidates, the emoji picker —
//! open next to it.

use glyphon::cosmic_text::Cursor;
use glyphon::{Buffer, Shaping};

use crate::view::WindowState;
use crate::view::style::{base_attrs, rgb};
use crate::view::terminal::terminal_palette;

impl WindowState {
    /// Is the preedit drawn in the terminal rather than another input?
    fn preedit_in_terminal(&self) -> bool {
        self.terminal.focused
            && self.palette.is_none()
            && !self.find.as_ref().is_some_and(|find| find.focused)
    }

    /// The input method's text changed (empty: there is none).
    pub(crate) fn set_preedit(&mut self, text: String) {
        if self.preedit == text {
            return;
        }
        self.preedit = text;
        // In the font and colors of where it is typed. The palette and find
        // bar have their own input styling even if the terminal has focus.
        let in_terminal = self.preedit_in_terminal();
        let metrics = if in_terminal {
            self.terminal.buffer.metrics()
        } else {
            self.views[self.active].text_buffer.metrics()
        };
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_size(None, None);
        let attrs = base_attrs(&self.theme);
        let attrs = if in_terminal {
            attrs.color(rgb(terminal_palette().foreground))
        } else {
            attrs
        };
        buffer.set_text(&self.preedit, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);
        self.preedit_buffer = buffer;
        if self.palette.is_some() {
            self.palette_rebuild();
        }
        self.window.request_redraw();
    }

    /// Where text typed now goes, on the screen: `(x, y, height)` of the
    /// cursor in the document or the terminal. `None` in the palette and
    /// the find bar (they show the preedit in their input) and in a
    /// preview (nothing is typed there).
    pub(crate) fn typing_place(&self) -> Option<(f32, f32, f32)> {
        if self.palette.is_some() || self.find.as_ref().is_some_and(|f| f.focused) {
            return None;
        }
        if self.terminal.focused {
            let (x, y, _, h) = self.terminal_cursor()?;
            return Some((x, y, h));
        }
        let view = &self.views[self.active];
        if view.preview_code.is_some() {
            return None;
        }
        let (ox, oy) = self.text_origin();
        let (cx, cy) = view
            .text_buffer
            .cursor_position(&Cursor::new(self.cursor_line, self.cursor_index))?;
        Some((ox + cx, oy + cy, self.line_height))
    }

    /// The preedit's box on the screen, `(x, y, w, h)`, when it is drawn
    /// over the text (see `typing_place`).
    pub(crate) fn preedit_rect(&self) -> Option<(f32, f32, f32, f32)> {
        if self.preedit.is_empty() {
            return None;
        }
        let (x, y, h) = self.typing_place()?;
        let w = self
            .preedit_buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        Some((x, y, w, h))
    }

    /// Tell the system where the cursor is, for its pop-ups (when it
    /// moved since last time).
    pub(crate) fn update_ime_area(&mut self) {
        let place = self.typing_place();
        if place == self.ime_area {
            return;
        }
        self.ime_area = place;
        if let Some((x, y, h)) = place {
            let scale = self.scale();
            self.window.set_ime_cursor_area(
                winit::dpi::PhysicalPosition::new(x * scale, y * scale),
                winit::dpi::PhysicalSize::new(scale, h * scale),
            );
        }
    }
}
