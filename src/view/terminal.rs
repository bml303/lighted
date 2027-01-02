//! The terminal panel: a strip along the bottom of the document area that
//! shows a terminal's screen (see `crate::terminal`). Its text is a grid of
//! monospace cells — one buffer line per screen row — with cell
//! backgrounds and the cursor drawn as rectangles. Along its top, a row of
//! tabs, one per terminal, with `+` for another.

use std::sync::LazyLock;

use glyphon::cosmic_text::{AttrsList, BufferLine, LayoutGlyph, LineEnding};
use glyphon::cosmic_text::{Style as FontStyle, Weight};
use glyphon::{Attrs, Buffer, Color, Shaping, Wrap};

use crate::editor::PADDING;
use crate::terminal::ansi_rgb;
use crate::theme::{Rgb, Theme};
use crate::view::WindowState;
use crate::view::layout::{MENU_FONT, MenuRect, STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT};

/// Space between the tab row and the screen's first row.
const TOP_PAD: f32 = 4.0;
/// The height of the row of tabs along the panel's top (that of the
/// documents' tab bar).
pub(crate) const TAB_ROW_HEIGHT: f32 = crate::view::layout::TAB_BAR_HEIGHT;
/// A tab's name takes at least this many characters (a short one is
/// padded), so that a tab is easy to hit and to see.
const MIN_TAB_NAME: usize = 20;
/// The panel is never lower than this, and leaves the documents this much.
const MIN_HEIGHT: f32 = 60.0;
const MIN_DOCUMENT_HEIGHT: f32 = 80.0;
/// How close (in pixels) the mouse must be to the panel's top edge to
/// grab it.
const RESIZE_GRIP: f32 = 4.0;

#[derive(Clone, Copy)]
pub(crate) struct TerminalPalette {
    pub(crate) background: Rgb,
    pub(crate) foreground: Rgb,
}

/// The integrated terminal keeps lighted's default dark palette in every
/// editor theme. ANSI colors set by a program still take precedence over the
/// defaults.
static TERMINAL_PALETTE: LazyLock<TerminalPalette> = LazyLock::new(|| {
    let theme = Theme::default();
    TerminalPalette {
        background: theme.background,
        foreground: theme.foreground,
    }
});

pub(crate) fn terminal_palette() -> TerminalPalette {
    *TERMINAL_PALETTE
}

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
    /// The row of tabs: its text, and what is where along it (x from the
    /// panel's left, width).
    pub(crate) tab_buffer: Buffer,
    tab_places: Vec<(f32, f32, TabHit)>,
    /// Where the showing terminal's tab is (x, width), to draw it lit.
    active_tab: Option<(f32, f32)>,
    /// What the row of tabs was last made from (it is made again only
    /// when that changes).
    tabs_shown: Option<TerminalTabsShown>,
    /// Text selected with the mouse: where the press was and where the
    /// mouse is (row, column of the cells showing), and whether the
    /// button is still down.
    pub(crate) selection: Option<((u16, u16), (u16, u16))>,
    pub(crate) selecting: bool,
    /// The cell the mouse was last pressed on.
    pub(crate) press: (u16, u16),
    /// A button held down over a program that takes the mouse: which (0
    /// left, 1 middle, 2 right), and the cell it was last reported over.
    pub(crate) reporting: Option<(u8, (u16, u16))>,
    /// The cell a move with no button held was last reported over.
    pub(crate) hover: Option<(u16, u16)>,
    /// The link under the mouse while the key that follows it is held
    /// (see `app::links`): the cells it takes, as (row, column, cells) for
    /// each row it is on, to underline them.
    pub(crate) link: Option<Vec<(u16, u16, u16)>>,
    /// The mouse has left the window since it last moved in it (where it
    /// last was is still known, and is not where it is).
    pub(crate) mouse_away: bool,
}

/// What a click on the row of tabs is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabHit {
    /// The tab of the terminal at this index.
    Show(usize),
    /// Its ×.
    Close(usize),
    /// The `+` after the tabs.
    New,
}

/// A terminal's tab, as the row of tabs shows it.
pub(crate) struct TabLabel {
    pub(crate) name: String,
    /// Something happened in it that the user has not seen (an agent's
    /// command ran there).
    pub(crate) marked: bool,
}

/// Everything that affects the terminal tab text's appearance. Keeping the
/// colors in the key makes a theme change rebuild the tabs even when the
/// foreground happens to stay the same.
#[derive(Debug, PartialEq)]
struct TerminalTabsShown {
    labels: String,
    active: usize,
    foreground: Rgb,
    background: Rgb,
}

impl TerminalTabsShown {
    fn new(tabs: &[TabLabel], active: usize, theme: &Theme) -> Self {
        Self {
            labels: tabs
                .iter()
                .map(|tab| format!("{}{}\n", tab.name, if tab.marked { "●" } else { "" }))
                .collect(),
            active,
            foreground: theme.foreground,
            background: theme.background,
        }
    }
}

impl TerminalView {
    pub(crate) fn new(buffer: Buffer, tab_buffer: Buffer) -> Self {
        TerminalView {
            open: false,
            focused: false,
            height: 240.0,
            resizing: false,
            buffer,
            backgrounds: Vec::new(),
            cursor: None,
            wheel: 0.0,
            tab_buffer,
            tab_places: Vec::new(),
            active_tab: None,
            tabs_shown: None,
            selection: None,
            selecting: false,
            press: (0, 0),
            reporting: None,
            hover: None,
            link: None,
            mouse_away: false,
        }
    }
}

/// Move a terminal row's glyphs onto its cells, at `column × width`.
/// Shaped as a line of text, a character is as wide as its font says: one
/// from a fallback font (`❯` is not in Fira Code) pushed the rest of the
/// row off the grid the cursor is drawn on, which then sat on the last
/// character typed. `cells` is where each cell starts in the row's text,
/// with its column, in order. All glyphs of a cell (a base and its accents)
/// move by as much as its first one, so they keep their places to it.
fn snap_to_cells(glyphs: &mut [LayoutGlyph], cells: &[(usize, u16)], width: f32) {
    let mut moved: Option<(usize, f32)> = None;
    for glyph in glyphs {
        // The cell of the glyph's character: the last one starting at or
        // before it.
        let cell = cells
            .partition_point(|&(start, _)| start <= glyph.start)
            .saturating_sub(1);
        let shift = match moved {
            Some((last, shift)) if last == cell => shift,
            _ => {
                let column = cells.get(cell).map_or(0, |&(_, column)| column);
                let shift = column as f32 * width - glyph.x;
                moved = Some((cell, shift));
                shift
            }
        };
        glyph.x += shift;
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

    /// Where the screen's first cell is drawn (below the row of tabs).
    pub(crate) fn terminal_origin(&self) -> Option<(f32, f32)> {
        let (x, y, _, _) = self.terminal_rect()?;
        Some((x + PADDING, y + TAB_ROW_HEIGHT + TOP_PAD))
    }

    /// Show `tabs` in the row of tabs, `active` lit.
    pub(crate) fn set_terminal_tabs(&mut self, tabs: &[TabLabel], active: usize) {
        let shown = TerminalTabsShown::new(tabs, active, &self.theme);
        if self.terminal.tabs_shown.as_ref() == Some(&shown) {
            return;
        }
        self.terminal.tabs_shown = Some(shown);
        let (fg, bg) = (self.theme.foreground, self.theme.background);
        let mix = |a: u8, b: u8| ((a as u16 + b as u16) / 2) as u8;
        let dim = Color::rgb(mix(fg.0, bg.0), mix(fg.1, bg.1), mix(fg.2, bg.2));
        let bright = Color::rgb(fg.0, fg.1, fg.2);
        let base = Attrs::new().color(dim);
        // The text, and the byte range of each part a click can be on.
        let mut text = String::new();
        let mut parts: Vec<(std::ops::Range<usize>, TabHit, bool)> = Vec::new();
        for (index, tab) in tabs.iter().enumerate() {
            let start = text.len();
            text.push_str("  ");
            let name = if tab.marked {
                format!("● {}", tab.name)
            } else {
                tab.name.clone()
            };
            text.push_str(&format!("{name:^MIN_TAB_NAME$} "));
            let name_end = text.len();
            text.push_str("×  "); // as much room after it as before the name
            parts.push((start..name_end, TabHit::Show(index), index == active));
            parts.push((name_end..text.len(), TabHit::Close(index), index == active));
        }
        let start = text.len();
        text.push_str("  +  ");
        parts.push((start..text.len(), TabHit::New, false));

        // The showing terminal's tab: bright and bold, the others dim.
        let spans = parts.iter().map(|(range, _, lit)| {
            let attrs = match lit {
                true => base.clone().color(bright).weight(Weight::BOLD),
                false => base.clone(),
            };
            (&text[range.clone()], attrs)
        });
        let buffer = &mut self.terminal.tab_buffer;
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        buffer.set_rich_text(spans, &base, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);

        // Where each part is, from the glyphs' places.
        let glyphs: Vec<(usize, f32, f32)> = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| (g.start, g.x, g.w)))
            .collect();
        let mut places = Vec::new();
        let mut active_tab: Option<(f32, f32)> = None;
        for (range, hit, _) in &parts {
            let inside: Vec<&(usize, f32, f32)> = glyphs
                .iter()
                .filter(|(at, _, _)| range.contains(at))
                .collect();
            let (Some(first), Some(last)) = (inside.first(), inside.last()) else {
                continue;
            };
            let (x, w) = (first.1, last.1 + last.2 - first.1);
            places.push((x, w, *hit));
            if let TabHit::Show(index) | TabHit::Close(index) = hit
                && *index == active
            {
                active_tab = Some(match active_tab {
                    Some((ax, _)) => (ax, x + w - ax),
                    None => (x, w),
                });
            }
        }
        self.terminal.tab_places = places;
        self.terminal.active_tab = active_tab;
        self.window.request_redraw();
    }

    /// Where the row of tabs' text is drawn.
    pub(crate) fn terminal_tabs_origin(&self) -> Option<(f32, f32)> {
        let (x, y, _, _) = self.terminal_rect()?;
        Some((x + 4.0, y + (TAB_ROW_HEIGHT - MENU_FONT * 1.3) / 2.0))
    }

    /// The lit tab's rectangle.
    pub(crate) fn terminal_active_tab(&self) -> Option<MenuRect> {
        let (ox, _) = self.terminal_tabs_origin()?;
        let (_, y, _, _) = self.terminal_rect()?;
        let (x, w) = self.terminal.active_tab?;
        Some((ox + x, y + 1.0, w, TAB_ROW_HEIGHT - 1.0))
    }

    /// The whole rectangle of terminal tab `index`, including its ×.
    pub(crate) fn terminal_tab_rect(&self, index: usize) -> Option<MenuRect> {
        let (ox, _) = self.terminal_tabs_origin()?;
        let (_, top, _, _) = self.terminal_rect()?;
        let mut bounds: Option<(f32, f32)> = None;
        for (x, w, hit) in &self.terminal.tab_places {
            let at = match hit {
                TabHit::Show(at) | TabHit::Close(at) => *at,
                TabHit::New => continue,
            };
            if at != index {
                continue;
            }
            let left = ox + x;
            let right = left + w;
            bounds = Some(match bounds {
                Some((first, last)) => (first.min(left), last.max(right)),
                None => (left, right),
            });
        }
        let (left, right) = bounds?;
        Some((left, top + 1.0, right - left, TAB_ROW_HEIGHT - 1.0))
    }

    /// What, on the row of tabs, is at `x`, `y`.
    pub(crate) fn terminal_tab_at(&self, x: f32, y: f32) -> Option<TabHit> {
        let (_, top, _, _) = self.terminal_rect()?;
        if !(top..top + TAB_ROW_HEIGHT).contains(&y) {
            return None;
        }
        let (ox, _) = self.terminal_tabs_origin()?;
        self.terminal
            .tab_places
            .iter()
            .find(|(px, pw, _)| (ox + px..ox + px + pw).contains(&x))
            .map(|(_, _, hit)| *hit)
    }

    /// How many rows and columns of cells fit the panel.
    pub(crate) fn terminal_grid(&self) -> (u16, u16) {
        let (_, _, w, h) = self.terminal_rect().unwrap_or((0.0, 0.0, 0.0, 0.0));
        let rows = ((h - TAB_ROW_HEIGHT - TOP_PAD) / self.terminal_line_height).floor();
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

    /// Is `x`, `y` over the screen of the terminal (below its row of
    /// tabs)?
    pub(crate) fn in_terminal_screen(&self, x: f32, y: f32) -> bool {
        self.in_terminal(x, y)
            && self
                .terminal_rect()
                .is_some_and(|(_, top, _, _)| y >= top + TAB_ROW_HEIGHT)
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
        let palette = terminal_palette();
        let (fg, bg) = (palette.foreground, palette.background);
        let base = crate::view::style::terminal_attrs().color(Color::rgb(fg.0, fg.1, fg.2));

        // Each row is a line of its own; runs of cells that look alike
        // become one span of it. Only the rows that look different from
        // before are shaped again: a program redrawing a line or two (a
        // spinner, a progress bar) costs a line or two.
        let mut lines: Vec<(String, AttrsList)> = Vec::with_capacity(rows.get() as usize);
        // Where each row's cells start in its text, with their columns.
        let mut row_cells: Vec<Vec<(usize, u16)>> = Vec::with_capacity(rows.get() as usize);
        let mut backgrounds = Vec::new();
        for row in 0..rows.get() {
            let mut text = String::new();
            let mut cells = Vec::with_capacity(cols.get() as usize);
            let mut attrs_list = AttrsList::new(&base);
            let mut run: Option<(usize, (Rgb, bool, bool))> = None;
            let mut back_run: Option<(u16, u16, Rgb)> = None;
            let end_run = |run: &mut Option<(usize, (Rgb, bool, bool))>,
                           text: &str,
                           attrs_list: &mut AttrsList| {
                if let Some((start, (color, bold, italic))) = run.take() {
                    let mut attrs = base.clone().color(Color::rgb(color.0, color.1, color.2));
                    if bold {
                        attrs = attrs.weight(Weight::BOLD);
                    }
                    if italic {
                        attrs = attrs.style(FontStyle::Italic);
                    }
                    attrs_list.add_span(start..text.len(), &attrs);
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
                    end_run(&mut run, &text, &mut attrs_list);
                }
                run.get_or_insert((text.len(), look));
                cells.push((text.len(), col));
                match cell.contents() {
                    "" => text.push(' '),
                    contents => text.push_str(contents),
                }
            }
            end_run(&mut run, &text, &mut attrs_list);
            if let Some((start, len, color)) = back_run {
                backgrounds.push((row, start, len, color));
            }
            lines.push((text, attrs_list));
            row_cells.push(cells);
        }

        let buffer = &mut self.terminal.buffer;
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        if buffer.lines.len() == lines.len() {
            // (`set_text` leaves a line that looks the same alone.)
            for (line, (text, attrs_list)) in buffer.lines.iter_mut().zip(lines) {
                line.set_text(&text, LineEnding::default(), attrs_list);
            }
        } else {
            buffer.lines = lines
                .into_iter()
                .map(|(text, attrs_list)| {
                    BufferLine::new(text, LineEnding::default(), attrs_list, Shaping::Advanced)
                })
                .collect();
        }
        crate::view::doc::mark_changed(buffer);
        buffer.shape_until_scroll(&mut self.font_system, false);
        // Each glyph on its cell, where the cursor and the cells' colors
        // are drawn. (A row shaped before is already there: no harm.)
        for (line, cells) in buffer.lines.iter_mut().zip(&row_cells) {
            for layout in line.layout_opt_mut().into_iter().flatten() {
                snap_to_cells(&mut layout.glyphs, cells, self.terminal_char_width);
            }
        }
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

    /// The selection, first cell to last (both in it), if any.
    pub(crate) fn terminal_selected(&self) -> Option<((u16, u16), (u16, u16))> {
        let (a, b) = self.terminal.selection?;
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// The selection's rectangles: row by row, from the first cell to the
    /// end of its row, whole rows between, and the last row up to the last
    /// cell.
    pub(crate) fn terminal_selection_rects(&self) -> Vec<MenuRect> {
        let Some(((r0, c0), (r1, c1))) = self.terminal_selected() else {
            return Vec::new();
        };
        let (_, cols) = self.terminal_grid();
        (r0..=r1)
            .filter_map(|row| {
                let from = if row == r0 { c0 } else { 0 };
                let to = if row == r1 { c1 } else { cols - 1 };
                (to >= from).then(|| self.terminal_cells(row, from, to - from + 1))?
            })
            .collect()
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

    /// The lines under the link the mouse is on (see `TerminalView::link`).
    pub(crate) fn terminal_link_rects(&self) -> Vec<MenuRect> {
        let spans = self.terminal.link.iter().flatten();
        spans
            .filter_map(|(row, col, cells)| {
                let (x, y, w, h) = self.terminal_cells(*row, *col, *cells)?;
                Some((x, y + h - 2.0, w, 1.0))
            })
            .collect()
    }

    /// The cursor's cell, if it is showing.
    pub(crate) fn terminal_cursor(&self) -> Option<MenuRect> {
        let (row, col) = self.terminal.cursor?;
        self.terminal_cells(row, col, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphon::{FontSystem, Metrics};

    #[test]
    fn terminal_tab_cache_includes_the_theme_background() {
        let tabs = [TabLabel {
            name: "fish".to_string(),
            marked: false,
        }];
        let first = crate::theme::Theme::default();
        let second = crate::theme::Theme {
            background: (
                first.background.0.wrapping_add(1),
                first.background.1,
                first.background.2,
            ),
            ..first.clone()
        };
        assert_eq!(first.foreground, second.foreground);
        assert_ne!(
            TerminalTabsShown::new(&tabs, 0, &first),
            TerminalTabsShown::new(&tabs, 0, &second)
        );
    }

    /// Shaped as text, a row's glyphs sit where their fonts put them; on
    /// the cells, each cell's first glyph starts at `column × width`, and
    /// the glyphs of one cell keep their places to each other.
    #[test]
    fn glyphs_are_moved_onto_their_cells() {
        let mut font_system = FontSystem::new();
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(None, None);
        // A fallback font's prompt, a space, an accented letter as a base
        // and a combining accent in one cell, and two letters.
        let text = "❯ e\u{301}zz";
        buffer.set_text(text, &Attrs::new(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut font_system, false);
        let cells = [(0, 0), (3, 1), (4, 2), (7, 3), (8, 4)];
        // No font is this wide: only moving puts the glyphs there.
        let width = 13.0;

        let layout = &mut buffer.lines[0].layout_opt_mut().unwrap()[0];
        let before: Vec<(usize, f32)> = layout.glyphs.iter().map(|g| (g.start, g.x)).collect();
        snap_to_cells(&mut layout.glyphs, &cells, width);

        let cell_of = |start: usize| cells.iter().rposition(|&(at, _)| at <= start).unwrap();
        // Each cell's first glyph: where it was, and where it is now.
        let mut firsts: Vec<(usize, f32, f32)> = Vec::new();
        for (glyph, &(start, was)) in layout.glyphs.iter().zip(&before) {
            let cell = cell_of(start);
            match firsts.iter().find(|(c, _, _)| *c == cell) {
                None => {
                    assert_eq!(glyph.x, cells[cell].1 as f32 * width, "cell {cell}");
                    firsts.push((cell, was, glyph.x));
                }
                // As far from the cell's first glyph as before.
                Some(&(_, first_was, first_is)) => {
                    assert!((glyph.x - first_is - (was - first_was)).abs() < 0.01);
                }
            }
        }
        let shown: Vec<usize> = firsts.iter().map(|(c, _, _)| *c).collect();
        assert_eq!(shown, [0, 1, 2, 3, 4]);
    }
}
