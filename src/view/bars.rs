//! The small things at the ends of the bars: the version at the right end
//! of the menu bar, and the buttons in the status bar that show and hide
//! the file tree and the source-control list (at its left end) and the
//! terminal (at its right end).

use glyphon::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

use crate::editor::PADDING;
use crate::view::WindowState;
use crate::view::layout::{MENU_BAR_HEIGHT, MENU_FONT, STATUS_BAR_HEIGHT};

/// Space on each side of a status-bar button's symbol.
const BUTTON_PADDING: f32 = 6.0;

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
            BarButton::Files => "◧",
            BarButton::Changes => "±",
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
    fn new(font_system: &mut FontSystem, metrics: Metrics, text: &str) -> Label {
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
            concat!("lighted ", env!("CARGO_PKG_VERSION")),
        );
        let status = Metrics::new(13.0, STATUS_BAR_HEIGHT - 4.0);
        let buttons = BarButton::ALL.map(|b| Label::new(font_system, status, b.symbol()));
        BarLabels { version, buttons }
    }
}

impl WindowState {
    /// Where the version goes in the menu bar: its left and top.
    pub(crate) fn version_origin(&self) -> (f32, f32) {
        (
            self.width() - PADDING - self.bar_labels.version.width,
            (MENU_BAR_HEIGHT - MENU_FONT * 1.5) / 2.0,
        )
    }

    /// The left edge and width of a status-bar button. The file tree's and
    /// the source-control list's are at the left end, the terminal's at the
    /// right end.
    pub(crate) fn button_span(&self, button: BarButton) -> (f32, f32) {
        let width = |b: BarButton| self.bar_labels.buttons[b.index()].width + 2.0 * BUTTON_PADDING;
        match button {
            BarButton::Files => (0.0, width(BarButton::Files)),
            BarButton::Changes => (width(BarButton::Files), width(BarButton::Changes)),
            BarButton::Terminal => {
                let w = width(BarButton::Terminal);
                (self.width() - w, w)
            }
        }
    }

    /// Where the status message starts: after the buttons at the left end.
    pub(crate) fn status_text_left(&self) -> f32 {
        let (left, width) = self.button_span(BarButton::Changes);
        left + width + PADDING / 2.0
    }

    /// The right end of the space for the branch name: before the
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
