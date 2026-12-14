//! The small things at the ends of the bars: the version ("v" and the
//! number) at the right end of the menu bar, and the buttons in the
//! status bar that show and hide the file tree and the source-control
//! list (at its left end) and the terminal (at its right end).

use glyphon::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

use crate::editor::PADDING;
use crate::view::WindowState;
use crate::view::layout::{MENU_BAR_HEIGHT, MENU_FONT, STATUS_BAR_HEIGHT};

/// Space on each side of a status-bar button's symbol.
const BUTTON_PADDING: f32 = 6.0;
/// The least space right of the terminal's button, branch name or not:
/// the window's corner is hard to click in a Mac's full screen (its hot
/// corner and the Dock are there), and the button stays where it is when
/// the branch name comes.
const CORNER_MARGIN: f32 = 32.0;

/// A button in the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarButton {
    /// The file tree in the sidebar.
    Files,
    /// The source-control list in the sidebar.
    Changes,
    /// The terminal panel.
    Terminal,
}

impl BarButton {
    pub(crate) const ALL: [BarButton; 3] =
        [BarButton::Files, BarButton::Changes, BarButton::Terminal];

    fn symbol(self) -> &'static str {
        match self {
            // (Drawn, not characters: see `icon`. The spaces keep their
            // room.)
            BarButton::Files | BarButton::Changes => "  ",
            BarButton::Terminal => ">_",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// A short text shaped once, with its width.
pub(crate) struct Label {
    pub(crate) buffer: Buffer,
    pub(crate) width: f32,
}

impl Label {
    pub(crate) fn new(font_system: &mut FontSystem, metrics: Metrics, text: &str) -> Label {
        let mut buffer = Buffer::new(font_system, metrics);
        buffer.set_size(None, None);
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(font_system, false);
        let width = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        Label { buffer, width }
    }
}

/// The version label and the status-bar buttons, shaped.
pub(crate) struct BarLabels {
    pub(crate) version: Label,
    pub(crate) buttons: [Label; 3],
}

impl BarLabels {
    pub(crate) fn new(font_system: &mut FontSystem) -> BarLabels {
        let version = Label::new(
            font_system,
            Metrics::new(MENU_FONT, MENU_FONT * 1.5),
            concat!("v", env!("CARGO_PKG_VERSION")),
        );
        let status = Metrics::new(13.0, STATUS_BAR_HEIGHT - 4.0);
        let buttons = BarButton::ALL.map(|b| Label::new(font_system, status, b.symbol()));
        BarLabels { version, buttons }
    }
}

/// The left edges and widths of the two buttons at the status bar's left
/// end, `files` and `changes` wide: a button's width in from the window's
/// edge. In the very corner of a window that fills the screen, the first
/// one could not be clicked: the corner is the system's.
fn left_buttons(files: f32, changes: f32) -> [(f32, f32); 2] {
    let margin = files;
    [(margin, files), (margin + files, changes)]
}

impl WindowState {
    /// Where the version goes in the menu bar: its left and top. (With
    /// lighted's own title bar, before the window's buttons.)
    pub(crate) fn version_origin(&self) -> (f32, f32) {
        (
            self.title_bar_end() - PADDING - self.bar_labels.version.width,
            (MENU_BAR_HEIGHT - MENU_FONT * 1.5) / 2.0,
        )
    }

    /// The left edge and width of a status-bar button. The file tree's and
    /// the source-control list's are at the left end (see `left_buttons`),
    /// the terminal's at the right end, before the branch name and at least `CORNER_MARGIN` from
    /// the window's corner.
    pub(crate) fn button_span(&self, button: BarButton) -> (f32, f32) {
        let width = |b: BarButton| self.bar_labels.buttons[b.index()].width + 2.0 * BUTTON_PADDING;
        let [files, changes] = left_buttons(width(BarButton::Files), width(BarButton::Changes));
        match button {
            BarButton::Files => files,
            BarButton::Changes => changes,
            BarButton::Terminal => {
                let w = width(BarButton::Terminal);
                let right = self
                    .branch_left()
                    .map_or(self.width(), |left| left - PADDING / 2.0)
                    .min(self.width() - CORNER_MARGIN);
                (right - w, w)
            }
        }
    }

    /// What a click on the status message copies, while the notice that
    /// offers it shows.
    pub(crate) fn notice_copies(&self) -> Option<&str> {
        let (notice, copy) = self.notice_copy.as_ref()?;
        (self.notice.as_ref() == Some(notice)).then_some(copy.as_str())
    }

    /// Is `(x, y)` on the status message (between the buttons at the left
    /// and the terminal's button)?
    pub(crate) fn on_status_message(&self, x: f32, y: f32) -> bool {
        y >= self.height() - STATUS_BAR_HEIGHT
            && x >= self.status_text_left()
            && x < self.status_right()
    }

    /// Where the status message starts: after the buttons at the left end.
    pub(crate) fn status_text_left(&self) -> f32 {
        let (left, width) = self.button_span(BarButton::Changes);
        left + width + PADDING / 2.0
    }

    /// The right end of the space for the status message: before the
    /// terminal's button.
    pub(crate) fn status_right(&self) -> f32 {
        self.button_span(BarButton::Terminal).0
    }

    /// Is the panel `button` shows and hides showing now?
    pub(crate) fn button_on(&self, button: BarButton) -> bool {
        match button {
            BarButton::Files => self.sidebar_open && !self.sidebar_changes,
            BarButton::Changes => self.sidebar_open && self.sidebar_changes,
            BarButton::Terminal => self.terminal.open,
        }
    }

    /// Where each button's symbol goes (its index into
    /// `bar_labels.buttons`, left, top), and whether what it shows is
    /// showing.
    pub(crate) fn button_places(&self) -> Vec<(usize, f32, f32, bool)> {
        let top = self.height() - STATUS_BAR_HEIGHT + 4.0;
        BarButton::ALL
            .into_iter()
            .map(|b| {
                let (left, _) = self.button_span(b);
                (b.index(), left + BUTTON_PADDING, top, self.button_on(b))
            })
            .collect()
    }

    /// A drawn button's symbol, as rectangles (left, top, width, height):
    /// the file tree's is a small tree, the source-control list's a
    /// branch. The fonts have no such symbols. The terminal's is text.
    pub(crate) fn icon(&self, button: BarButton) -> Vec<(f32, f32, f32, f32)> {
        const SIZE: f32 = 12.0;
        const LINE: f32 = 1.5;
        let (left, width) = self.button_span(button);
        let x = left + (width - SIZE) / 2.0;
        let y = self.height() - STATUS_BAR_HEIGHT + (STATUS_BAR_HEIGHT - SIZE) / 2.0;
        match button {
            BarButton::Files => {
                let node = |nx: f32, ny: f32| (x + nx, y + ny, 6.0, 3.0);
                vec![
                    // The folder at the top, and the stem down from it…
                    node(0.0, 0.0),
                    (x + 1.0, y + 3.0, LINE, 7.5),
                    // …with two entries branching off.
                    (x + 1.0, y + 5.25, 4.0, LINE),
                    node(5.0, 4.5),
                    (x + 1.0, y + 9.75, 4.0, LINE),
                    node(5.0, 9.0),
                ]
            }
            BarButton::Changes => {
                let commit = |cx: f32, cy: f32| (x + cx, y + cy, 4.0, 4.0);
                vec![
                    // A line with two commits…
                    commit(0.5, 0.0),
                    (x + 1.75, y + 4.0, LINE, 4.0),
                    commit(0.5, 8.0),
                    // …and a branch off it, joining in between.
                    commit(7.5, 0.0),
                    (x + 8.75, y + 4.0, LINE, 2.5),
                    (x + 3.25, y + 5.0, 5.5, LINE),
                ]
            }
            BarButton::Terminal => Vec::new(),
        }
    }

    /// The status-bar button at `(x, y)`, if any.
    pub(crate) fn button_at(&self, x: f32, y: f32) -> Option<BarButton> {
        if y < self.height() - STATUS_BAR_HEIGHT {
            return None;
        }
        BarButton::ALL.into_iter().find(|&b| {
            let (left, width) = self.button_span(b);
            x >= left && x < left + width
        })
    }
}

#[cfg(test)]
mod tests {
    use super::left_buttons;

    #[test]
    fn the_first_button_is_not_in_the_window_s_corner() {
        let [files, changes] = left_buttons(24.0, 26.0);
        // A button's width of nothing, then the two side by side.
        assert_eq!(files, (24.0, 24.0));
        assert_eq!(changes, (48.0, 26.0));
    }
}
