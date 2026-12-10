//! The terminal panel: a strip along the bottom of the document area that
//! shows a terminal's screen (see `crate::terminal`). Its text is a grid of
//! monospace cells — one buffer line per screen row — with cell
//! backgrounds and the cursor drawn as rectangles.

use glyphon::cosmic_text::{Style as FontStyle, Weight};
use glyphon::{Attrs, Buffer, Color, Shaping, Wrap};

use crate::editor::PADDING;
use crate::terminal::ansi_rgb;
use crate::theme::Rgb;
use crate::view::WindowState;
use crate::view::layout::{MenuRect, STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT};

/// Space between the panel's top edge and its first row.
const TOP_PAD: f32 = 4.0;
/// The panel is never lower than this, and leaves the documents this much.
const MIN_HEIGHT: f32 = 60.0;
const MIN_DOCUMENT_HEIGHT: f32 = 80.0;
/// How close (in pixels) the mouse must be to the panel's top edge to
/// grab it.
const RESIZE_GRIP: f32 = 4.0;

pub(crate) struct TerminalView {
    /// The panel is showing.
    pub(crate) open: bool,
    /// Keys go to the terminal rather than the document.
    pub(crate) focused: bool,
    /// The panel's height, and whether its top edge is being dragged.
    pub(crate) height: f32,
    pub(crate) resizing: bool,
    /// The screen's text, one line per row.
    pub(crate) buffer: Buffer,
    /// Cells with a background of their own: (row, column, cells, color).
    backgrounds: Vec<(u16, u16, u16, Rgb)>,
    /// The cursor's (row, column), unless hidden.
    cursor: Option<(u16, u16)>,
    /// Fractional remainder of wheel scrolling over the panel.
    pub(crate) wheel: f32,
}

impl TerminalView {
    pub(crate) fn new(buffer: Buffer) -> Self {
        TerminalView {
            open: false,
            focused: false,
            height: 240.0,
            resizing: false,
            buffer,
            backgrounds: Vec::new(),
            cursor: None,
            wheel: 0.0,
        }
    }
}

/// A cell's foreground and background, resolved against the defaults
/// (`None` background: the panel's own).
fn cell_colors(cell: &vt100::Cell, fg: Rgb, bg: Rgb) -> (Rgb, Option<Rgb>) {
    let resolve = |color: vt100::Color| match color {
        vt100::Color::Default => None,
        vt100::Color::Idx(i) => Some(ansi_rgb(i)),
        vt100::Color::Rgb(r, g, b) => Some((r, g, b)),
    };
    let (mut front, mut back) = (resolve(cell.fgcolor()), resolve(cell.bgcolor()));
    if cell.inverse() {
        (front, back) = (Some(back.unwrap_or(bg)), Some(front.unwrap_or(fg)));
    }
    let mut front = front.unwrap_or(fg);
    if cell.dim() {
        let toward = back.unwrap_or(bg);
        let mix = |a: u8, b: u8| ((a as u16 + b as u16) / 2) as u8;
        front = (
            mix(front.0, toward.0),
            mix(front.1, toward.1),
            mix(front.2, toward.2),
        );
    }
    (front, back)
}

impl WindowState {
    /// Height the panel takes from the document area.
    pub(crate) fn terminal_space(&self) -> f32 {
        if self.terminal.open {
            let most = self.height() - TOP_BAR_HEIGHT - STATUS_BAR_HEIGHT - MIN_DOCUMENT_HEIGHT;
            self.terminal.height.min(most).max(MIN_HEIGHT)
        } else {
            0.0
        }
    }

    /// The panel's rectangle: below the documents, right of the sidebar.
    pub(crate) fn terminal_rect(&self) -> Option<MenuRect> {
        if !self.terminal.open {
            return None;
        }
        let x = self.doc_left();
        Some((
            x,
            self.doc_bottom(),
            self.width() - x,
            self.terminal_space(),
        ))
    }

    /// Where the screen's first cell is drawn.
    pub(crate) fn terminal_origin(&self) -> Option<(f32, f32)> {
        let (x, y, _, _) = self.terminal_rect()?;
        Some((x + PADDING, y + TOP_PAD))
    }

    /// How many rows and columns of cells fit the panel.
    pub(crate) fn terminal_grid(&self) -> (u16, u16) {
        let (_, _, w, h) = self.terminal_rect().unwrap_or((0.0, 0.0, 0.0, 0.0));
        let rows = ((h - TOP_PAD) / self.terminal_line_height).floor();
        let cols = ((w - 2.0 * PADDING) / self.terminal_char_width).floor();
        (
            rows.clamp(2.0, 500.0) as u16,
            cols.clamp(10.0, 1000.0) as u16,
        )
    }

    /// The cell (row, column) at `x`, `y`, kept inside the screen.
    pub(crate) fn terminal_cell_at(&self, x: f32, y: f32) -> (u16, u16) {
        let (ox, oy) = self.terminal_origin().unwrap_or((0.0, 0.0));
        let (rows, cols) = self.terminal_grid();
        let row = ((y - oy) / self.terminal_line_height).floor().max(0.0) as u16;
        let col = ((x - ox) / self.terminal_char_width).floor().max(0.0) as u16;
        (row.min(rows - 1), col.min(cols - 1))
    }

    pub(crate) fn in_terminal(&self, x: f32, y: f32) -> bool {
        self.terminal_rect()
            .is_some_and(|(tx, ty, tw, th)| x >= tx && x < tx + tw && y >= ty && y < ty + th)
    }

    /// Is the mouse on the panel's top edge, where it can be resized?
    pub(crate) fn on_terminal_edge(&self, x: f32, y: f32) -> bool {
        self.terminal_rect()
            .is_some_and(|(tx, ty, _, _)| x >= tx && (y - ty).abs() <= RESIZE_GRIP)
    }

    /// Drag the panel's top edge to `y`.
    pub(crate) fn set_terminal_top(&mut self, y: f32) {
        let height = (self.height() - STATUS_BAR_HEIGHT - y).round();
        let most = self.height() - TOP_BAR_HEIGHT - STATUS_BAR_HEIGHT - MIN_DOCUMENT_HEIGHT;
        let height = height.min(most).max(MIN_HEIGHT);
        if height != self.terminal.height {
            self.terminal.height = height;
            self.reflow_text(); // the documents got taller or lower
            self.window.request_redraw();
        }
    }

    /// Show or hide the panel.
    pub(crate) fn set_terminal_open(&mut self, open: bool) {
        self.terminal.open = open;
        self.terminal.focused = open;
        self.reflow_text();
        self.window.request_redraw();
    }

    /// Make the panel show `screen`.
    pub(crate) fn set_terminal_screen(&mut self, screen: &vt100::Screen) {
        let (rows, cols) = screen.size();
        let (fg, bg) = (self.theme.foreground, self.theme.background);
        let base = crate::view::style::document_attrs().color(Color::rgb(fg.0, fg.1, fg.2));

        // Runs of cells that look alike become one span of text.
        let mut spans: Vec<(String, Attrs)> = Vec::new();
        let mut backgrounds = Vec::new();
        for row in 0..rows.get() {
            let mut run: Option<(String, (Rgb, bool, bool))> = None;
            let mut back_run: Option<(u16, u16, Rgb)> = None;
            let mut end_run = |run: &mut Option<(String, (Rgb, bool, bool))>| {
                if let Some((text, (color, bold, italic))) = run.take() {
                    let mut attrs = base.clone().color(Color::rgb(color.0, color.1, color.2));
                    if bold {
                        attrs = attrs.weight(Weight::BOLD);
                    }
                    if italic {
                        attrs = attrs.style(FontStyle::Italic);
                    }
                    spans.push((text, attrs));
                }
            };
            for col in 0..cols.get() {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                let (front, back) = cell_colors(cell, fg, bg);
                match (back, back_run.as_mut()) {
                    (Some(color), Some((_, len, last))) if *last == color => *len += 1,
                    _ => {
                        if let Some((start, len, color)) = back_run.take() {
                            backgrounds.push((row, start, len, color));
                        }
                        back_run = back.map(|color| (col, 1, color));
                    }
                }
                if cell.is_wide_continuation() {
                    continue; // the second half of a wide character
                }
                let look = (front, cell.bold(), cell.italic());
                if run.as_ref().is_some_and(|(_, last)| *last != look) {
                    end_run(&mut run);
                }
                let (text, _) = run.get_or_insert_with(|| (String::new(), look));
                match cell.contents() {
                    "" => text.push(' '),
                    contents => text.push_str(contents),
                }
            }
            end_run(&mut run);
            if let Some((start, len, color)) = back_run {
                backgrounds.push((row, start, len, color));
            }
            if row + 1 < rows.get() {
                spans.push(("\n".to_string(), base.clone()));
            }
        }

        let buffer = &mut self.terminal.buffer;
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        buffer.set_rich_text(
            spans
                .iter()
                .map(|(text, attrs)| (text.as_str(), attrs.clone())),
            &base,
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut self.font_system, false);
        self.terminal.backgrounds = backgrounds;
        // Scrolled back, the cursor is somewhere below what is shown.
        let shown = !screen.hide_cursor() && screen.scrollback() == 0;
        self.terminal.cursor = shown.then(|| screen.cursor_position());
        self.window.request_redraw();
    }

    /// The rectangle of `cells` cells starting at (`row`, `col`).
    fn terminal_cells(&self, row: u16, col: u16, cells: u16) -> Option<MenuRect> {
        let (ox, oy) = self.terminal_origin()?;
        Some((
            ox + col as f32 * self.terminal_char_width,
            oy + row as f32 * self.terminal_line_height,
            cells as f32 * self.terminal_char_width,
            self.terminal_line_height,
        ))
    }

    /// The backgrounds of the cells that have one, with their colors.
    pub(crate) fn terminal_backgrounds(&self) -> Vec<(MenuRect, Rgb)> {
        self.terminal
            .backgrounds
            .iter()
            .filter_map(|(row, col, cells, color)| {
                Some((self.terminal_cells(*row, *col, *cells)?, *color))
            })
            .collect()
    }

    /// The cursor's cell, if it is showing.
    pub(crate) fn terminal_cursor(&self) -> Option<MenuRect> {
        let (row, col) = self.terminal.cursor?;
        self.terminal_cells(row, col, 1)
    }
}
