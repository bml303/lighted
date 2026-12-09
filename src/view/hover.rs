//! The hover popup: what the language server says about the symbol under
//! the mouse (or the cursor), shown next to it. The text is Markdown, laid
//! out like a preview's. (When to ask is in `app::navigate`.)

use glyphon::{Buffer, Cursor, Metrics, Wrap};

use crate::markdown::Line;
use crate::view::WindowState;
use crate::view::doc::mark_changed;
use crate::view::layout::{MenuRect, TOP_BAR_HEIGHT};
use crate::view::preview::preview_line;

/// The popup's text size and line height.
const FONT: f32 = 13.0;
const LINE_HEIGHT: f32 = 18.0;
/// The widest and tallest the popup gets; longer text wraps, then scrolls.
const MAX_WIDTH: f32 = 640.0;
const MAX_HEIGHT: f32 = 320.0;
/// Space between the box's edge and its text.
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 6.0;
/// Space between the box and the line of text it is about.
const GAP: f32 = 2.0;

/// The popup while it is open.
pub(crate) struct Hover {
    /// The stretch of the active document the text is about: the popup
    /// sits at its start, and stays while the mouse is over it.
    pub(crate) range: (Cursor, Cursor),
    /// It shows the signature of the call being typed (see
    /// `app::symbols`) rather than what is under the mouse.
    pub(crate) signature: bool,
    /// The text, shaped, and how much room it takes.
    pub(crate) buffer: Buffer,
    width: f32,
    height: f32,
    /// How far the text is scrolled up, in pixels.
    scroll: f32,
}

impl WindowState {
    /// Show `lines` (see `markdown::render`) as the description of `range`
    /// in the active document.
    pub(crate) fn show_hover(&mut self, lines: &[Line], range: (Cursor, Cursor)) {
        // Blank lines at the end would only make the box taller.
        let used = lines
            .iter()
            .rposition(|line| !line.text.trim().is_empty())
            .map_or(0, |last| last + 1);
        if used == 0 {
            self.close_hover();
            return;
        }
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(FONT, LINE_HEIGHT));
        let room = (self.width() - 2.0 * PAD_X - 8.0).clamp(80.0, MAX_WIDTH);
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(Some(room), None);
        buffer.lines = lines[..used]
            .iter()
            .map(|line| preview_line(line, &self.theme, FONT, LINE_HEIGHT))
            .collect();
        mark_changed(&mut buffer);
        buffer.shape_until_scroll(&mut self.font_system, false);
        let (width, height) = buffer.layout_runs().fold((0.0f32, 0.0f32), |(w, h), run| {
            (w.max(run.line_w), h.max(run.line_top + run.line_height))
        });
        self.hover = Some(Hover {
            range,
            signature: false,
            buffer,
            width: width.ceil(),
            height: height.ceil(),
            scroll: 0.0,
        });
        self.window.request_redraw();
    }

    /// Show `lines` as the signature of the call being typed at `at`. A
    /// signature already showing for that line stays where it is.
    pub(crate) fn show_signature(&mut self, lines: &[Line], at: Cursor) {
        let anchor = self
            .hover
            .as_ref()
            .filter(|hover| hover.signature)
            .map(|hover| hover.range.0)
            .filter(|start| start.line == at.line && start.index <= at.index)
            .unwrap_or(at);
        self.show_hover(lines, (anchor, at));
        if let Some(hover) = self.hover.as_mut() {
            hover.signature = true;
        }
    }

    /// Whether the popup is open and shows a signature.
    pub(crate) fn signature_open(&self) -> bool {
        self.hover.as_ref().is_some_and(|hover| hover.signature)
    }

    pub(crate) fn close_hover(&mut self) {
        if self.hover.take().is_some() {
            self.window.request_redraw();
        }
    }

    /// The popup's box: above the start of what it describes, or below
    /// that line when there is no room above. `None` when the popup is
    /// closed or that position is scrolled out of view.
    pub(crate) fn hover_rect(&self) -> Option<MenuRect> {
        let hover = self.hover.as_ref()?;
        let (ox, oy) = self.text_origin();
        let (cx, cy) = self.views[self.active]
            .text_buffer
            .cursor_position(&hover.range.0)?;
        let w = hover.width + 2.0 * PAD_X;
        let above_room = oy + cy - GAP - TOP_BAR_HEIGHT;
        let below = oy + cy + self.line_height + GAP;
        let below_room = self.doc_bottom() - below;
        let wanted = (hover.height + 2.0 * PAD_Y).min(MAX_HEIGHT);
        // Above if it fits there, otherwise wherever there is more room.
        let (y, h) = if wanted <= above_room || above_room >= below_room {
            let h = wanted.min(above_room.max(LINE_HEIGHT));
            (oy + cy - GAP - h, h)
        } else {
            (below, wanted.min(below_room.max(LINE_HEIGHT)))
        };
        let x = (ox + cx - PAD_X).min(self.width() - w - 4.0).max(0.0);
        Some((x, y, w, h))
    }

    /// Where the popup's text goes (it may be scrolled up, out of the
    /// box), and the part of the box it may show in.
    pub(crate) fn hover_text(&self) -> Option<((f32, f32), MenuRect)> {
        let (x, y, w, h) = self.hover_rect()?;
        let scroll = self.hover.as_ref()?.scroll;
        Some((
            (x + PAD_X, y + PAD_Y - scroll),
            (x + 1.0, y + 1.0, w - 2.0, h - 2.0),
        ))
    }

    /// Whether `(x, y)` is on the popup.
    pub(crate) fn in_hover(&self, x: f32, y: f32) -> bool {
        self.hover_rect()
            .is_some_and(|(rx, ry, rw, rh)| x >= rx && x < rx + rw && y >= ry && y < ry + rh)
    }

    /// Scroll the popup's text by `lines` (down if positive), as far as
    /// there is text.
    pub(crate) fn scroll_hover(&mut self, lines: f32) {
        let Some((_, _, _, h)) = self.hover_rect() else {
            return;
        };
        if let Some(hover) = self.hover.as_mut() {
            let max = (hover.height + 2.0 * PAD_Y - h).max(0.0);
            hover.scroll = (hover.scroll + lines * LINE_HEIGHT).clamp(0.0, max);
            self.window.request_redraw();
        }
    }

    /// The position in the active document under the point `(x, y)`, if
    /// that is on a character of its text — not in the margins, past a
    /// line's end, or under something drawn over the text.
    pub(crate) fn text_position_at(&self, x: f32, y: f32) -> Option<Cursor> {
        if self.palette.is_some() || self.open_menu.is_some() || self.completion.is_some() {
            return None;
        }
        if y < TOP_BAR_HEIGHT || self.pane_at(x, y) != Some(self.focused_pane()) {
            return None;
        }
        let view = &self.views[self.active];
        if view.preview_code.is_some() || x < self.text_left_of(self.active) {
            return None;
        }
        let (ox, oy) = self.text_origin();
        let (lx, ly) = (x - ox, y - oy);
        let run = view
            .text_buffer
            .layout_runs()
            .find(|run| ly >= run.line_top && ly < run.line_top + run.line_height)?;
        if lx < 0.0 || lx >= run.line_w {
            return None;
        }
        let hit = view.text_buffer.hit(lx, ly)?;
        Some(Cursor::new(hit.line, hit.index))
    }
}
