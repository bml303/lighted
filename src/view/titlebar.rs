//! lighted's own title bar (the setting `custom_title_bar`): the menu bar
//! takes the place of the system's title bar. The window's buttons sit at
//! its ends, where the desktop puts them, and the window's title in its
//! middle. Its empty part moves the window (a double click maximizes it,
//! a right click opens the system's window menu), and the window's edges
//! resize it.
//!
//! On a Mac the window keeps its own buttons and frame, under a
//! transparent title bar: the bar here brings the menus (also in the
//! screen's menu bar) next to the buttons, and the title.

use glyphon::{FontSystem, Metrics};
use winit::window::{CursorIcon, ResizeDirection};

use crate::view::WindowState;
use crate::view::bars::Label;
use crate::view::layout::{MENU_BAR_HEIGHT, MENU_FONT};

/// The width of a window button (as wide as the system's, on Windows).
pub(crate) const BUTTON_WIDTH: f32 = if cfg!(windows) { 46.0 } else { 40.0 };

/// On a Mac, the room the window's own buttons (red, yellow, green) take
/// at the title bar's left end.
const MAC_BUTTONS_WIDTH: f32 = 76.0;

/// How far in from the window's edge a press resizes the window.
const RESIZE_BAND: f32 = 5.0;

/// How far along an edge from a corner a press resizes from the corner.
const CORNER: f32 = 16.0;

/// A button of the window's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// The title bar's own state.
pub(crate) struct TitleBar {
    /// The buttons at the left end, then those at the right end, each in
    /// order from left to right.
    left: Vec<WindowButton>,
    right: Vec<WindowButton>,
    /// The window's title, shaped, and the text it was shaped from.
    pub(crate) title: Label,
    title_text: String,
    /// The close button's ×.
    pub(crate) close: Label,
    /// The button under the mouse.
    pub(crate) hover: Option<WindowButton>,
}

/// GNOME's `button-layout`, such as `'appmenu:minimize,maximize,close'`:
/// the buttons before the colon go at the left end, those after it at the
/// right end. Anything but the three buttons (`appmenu`, `icon`,
/// `spacer`) is left out.
pub(crate) fn button_layout(text: &str) -> (Vec<WindowButton>, Vec<WindowButton>) {
    let text = text.trim().trim_matches('\'');
    let (left, right) = text.split_once(':').unwrap_or(("", text));
    let parse = |side: &str| {
        side.split(',')
            .filter_map(|name| match name.trim() {
                "minimize" => Some(WindowButton::Minimize),
                "maximize" => Some(WindowButton::Maximize),
                "close" => Some(WindowButton::Close),
                _ => None,
            })
            .collect()
    };
    (parse(left), parse(right))
}

/// Where the desktop puts the window's buttons. GNOME says so in its
/// settings; elsewhere they are at the right end.
fn desktop_layout() -> (Vec<WindowButton>, Vec<WindowButton>) {
    // (A Mac draws its own.)
    if cfg!(target_os = "macos") {
        return (Vec::new(), Vec::new());
    }
    const USUAL: &str = ":minimize,maximize,close";
    let gnome = std::env::var("XDG_CURRENT_DESKTOP")
        .is_ok_and(|desktop| desktop.split(':').any(|d| d.eq_ignore_ascii_case("gnome")));
    if !gnome {
        return button_layout(USUAL);
    }
    let output = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.wm.preferences", "button-layout"])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            button_layout(&String::from_utf8_lossy(&output.stdout))
        }
        _ => button_layout(USUAL),
    }
}

/// Which edge or corner of a window `width` by `height` a press at
/// `(x, y)` resizes from, if any.
pub(crate) fn resize_direction(x: f32, y: f32, width: f32, height: f32) -> Option<ResizeDirection> {
    let near = |at: f32, end: f32, band: f32| {
        if at < band {
            -1
        } else if at >= end - band {
            1
        } else {
            0
        }
    };
    let (h, v) = (near(x, width, RESIZE_BAND), near(y, height, RESIZE_BAND));
    // Near an edge, and close enough to a corner: that corner.
    let (h, v) = match (h, v) {
        (0, 0) => return None,
        (0, v) => (near(x, width, CORNER), v),
        (h, 0) => (h, near(y, height, CORNER)),
        both => both,
    };
    Some(match (h, v) {
        (-1, -1) => ResizeDirection::NorthWest,
        (1, -1) => ResizeDirection::NorthEast,
        (-1, 1) => ResizeDirection::SouthWest,
        (1, 1) => ResizeDirection::SouthEast,
        (-1, _) => ResizeDirection::West,
        (1, _) => ResizeDirection::East,
        (_, -1) => ResizeDirection::North,
        _ => ResizeDirection::South,
    })
}

/// The mouse pointer for resizing in `direction`.
pub(crate) fn resize_cursor(direction: ResizeDirection) -> CursorIcon {
    match direction {
        ResizeDirection::North => CursorIcon::NResize,
        ResizeDirection::South => CursorIcon::SResize,
        ResizeDirection::East => CursorIcon::EResize,
        ResizeDirection::West => CursorIcon::WResize,
        ResizeDirection::NorthEast => CursorIcon::NeResize,
        ResizeDirection::NorthWest => CursorIcon::NwResize,
        ResizeDirection::SouthEast => CursorIcon::SeResize,
        ResizeDirection::SouthWest => CursorIcon::SwResize,
    }
}

fn title_metrics() -> Metrics {
    Metrics::new(MENU_FONT, MENU_FONT * 1.5)
}

impl TitleBar {
    fn new(font_system: &mut FontSystem) -> TitleBar {
        let (left, right) = desktop_layout();
        TitleBar {
            left,
            right,
            title: Label::new(font_system, title_metrics(), ""),
            title_text: String::new(),
            close: Label::new(font_system, Metrics::new(18.0, 18.0), "×"),
            hover: None,
        }
    }
}

impl WindowState {
    /// Make the menu bar the title bar (the window was opened without the
    /// system's). The menus move right of any buttons at the left end.
    pub(crate) fn use_title_bar(&mut self) {
        let bar = TitleBar::new(&mut self.font_system);
        // (A Mac's menus are in the window only here.)
        if self.menu_buffers.is_empty() {
            (self.menu_buffers, self.menu_hit_rects) =
                crate::view::menu::menu_titles(&mut self.font_system);
        }
        let mut shift = bar.left.len() as f32 * BUTTON_WIDTH;
        if cfg!(target_os = "macos") {
            shift += MAC_BUTTONS_WIDTH;
        }
        for rect in &mut self.menu_hit_rects {
            rect.x += shift;
        }
        self.title_bar = Some(bar);
    }

    /// On a Mac, have the title bar's text and buttons drawn for a dark
    /// or a light window, as the theme is, over the strip they share with
    /// lighted's own colors.
    pub(crate) fn follow_theme(&self) {
        #[cfg(target_os = "macos")]
        self.window.set_theme(Some(if self.theme.is_dark() {
            winit::window::Theme::Dark
        } else {
            winit::window::Theme::Light
        }));
    }

    /// Show `title` in the title bar.
    pub(crate) fn set_title_bar_text(&mut self, title: &str) {
        let Some(bar) = self.title_bar.as_mut() else {
            return;
        };
        if bar.title_text != title {
            bar.title = Label::new(&mut self.font_system, title_metrics(), title);
            bar.title_text = title.to_string();
            self.window.request_redraw();
        }
    }

    /// Each window button with the left edge of its place.
    pub(crate) fn window_buttons(&self) -> Vec<(WindowButton, f32)> {
        let Some(bar) = &self.title_bar else {
            return Vec::new();
        };
        let right_start = self.width() - bar.right.len() as f32 * BUTTON_WIDTH;
        let left = bar.left.iter().enumerate().map(|(i, &b)| (b, i as f32));
        let right = bar
            .right
            .iter()
            .enumerate()
            .map(|(i, &b)| (b, i as f32 + right_start / BUTTON_WIDTH));
        left.chain(right)
            .map(|(b, slot)| (b, slot * BUTTON_WIDTH))
            .collect()
    }

    /// The window button at `(x, y)`, if any.
    pub(crate) fn window_button_at(&self, x: f32, y: f32) -> Option<WindowButton> {
        if y >= MENU_BAR_HEIGHT {
            return None;
        }
        self.window_buttons()
            .into_iter()
            .find(|&(_, left)| x >= left && x < left + BUTTON_WIDTH)
            .map(|(b, _)| b)
    }

    /// Where the buttons at the title bar's right end start: the right
    /// end of the space for the rest (the window's width without the bar).
    pub(crate) fn title_bar_end(&self) -> f32 {
        let buttons = self.title_bar.as_ref().map_or(0, |bar| bar.right.len());
        self.width() - buttons as f32 * BUTTON_WIDTH
    }

    /// Where the window title goes: its left edge, or `None` when it does
    /// not fit between the menus and `end`.
    pub(crate) fn title_left(&self, end: f32) -> Option<f32> {
        let bar = self.title_bar.as_ref()?;
        let menus_end = self.menu_hit_rects.last().map_or(0.0, |r| r.x + r.w);
        let width = bar.title.width;
        // In the middle of the window, or as near it as there is room.
        let left = ((self.width() - width) / 2.0)
            .max(menus_end + MENU_FONT)
            .min(end - MENU_FONT - width);
        (left >= menus_end + MENU_FONT).then_some(left)
    }

    /// Is the press at `(x, y)` on the title bar's empty part, which
    /// moves the window? (On a Mac the top strip is under the system's
    /// transparent title bar, which mostly moves the window itself.)
    pub(crate) fn on_title_bar(&self, x: f32, y: f32) -> bool {
        (self.title_bar.is_some() || cfg!(target_os = "macos"))
            && y < MENU_BAR_HEIGHT
            && self.window_button_at(x, y).is_none()
            && !self
                .menu_hit_rects
                .iter()
                .any(|t| x >= t.x && x < t.x + t.w)
    }

    /// The edge or corner a press at `(x, y)` resizes the window from:
    /// only with lighted's own title bar, and not while the window is
    /// maximized.
    pub(crate) fn resize_edge(&self, x: f32, y: f32) -> Option<ResizeDirection> {
        // (A Mac's window keeps its frame, which resizes it.)
        if self.title_bar.is_none() || self.window.is_maximized() || cfg!(target_os = "macos") {
            return None;
        }
        resize_direction(x, y, self.width(), self.height())
    }

    /// The mouse moved to `(x, y)`: the window button under it. True when
    /// that changed and the bar needs drawing again.
    pub(crate) fn update_window_button_hover(&mut self, x: f32, y: f32) -> bool {
        let hover = self.window_button_at(x, y);
        match self.title_bar.as_mut() {
            Some(bar) if bar.hover != hover => {
                bar.hover = hover;
                true
            }
            _ => false,
        }
    }

    /// A window button's symbol, as rectangles (left, top, width, height):
    /// a line for minimize, a square for maximize (two, overlapping, while
    /// maximized). The close button's × is text.
    pub(crate) fn window_button_icon(
        &self,
        button: WindowButton,
        left: f32,
    ) -> Vec<(f32, f32, f32, f32)> {
        const SIZE: f32 = 10.0;
        const LINE: f32 = 1.0;
        let x = left + (BUTTON_WIDTH - SIZE) / 2.0;
        let y = (MENU_BAR_HEIGHT - SIZE) / 2.0;
        let square = |x: f32, y: f32, size: f32| {
            vec![
                (x, y, size, LINE),
                (x, y + size - LINE, size, LINE),
                (x, y, LINE, size),
                (x + size - LINE, y, LINE, size),
            ]
        };
        match button {
            WindowButton::Minimize => vec![(x, y + SIZE / 2.0, SIZE, LINE)],
            WindowButton::Maximize if self.window.is_maximized() => {
                // The front window, and the top and right edges of the
                // one behind it.
                let mut rects = square(x, y + 2.0, SIZE - 2.0);
                rects.push((x + 2.0, y, SIZE - 2.0, LINE));
                rects.push((x + SIZE - LINE, y, LINE, SIZE - 2.0));
                rects
            }
            WindowButton::Maximize => square(x, y, SIZE),
            WindowButton::Close => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_layouts() {
        use WindowButton::*;
        assert_eq!(
            button_layout("'appmenu:minimize,maximize,close'\n"),
            (vec![], vec![Minimize, Maximize, Close])
        );
        assert_eq!(button_layout("'appmenu:close'"), (vec![], vec![Close]));
        assert_eq!(
            button_layout("'close,minimize,maximize:appmenu'"),
            (vec![Close, Minimize, Maximize], vec![])
        );
        assert_eq!(button_layout("close"), (vec![], vec![Close]));
    }

    #[test]
    fn resize_edges() {
        let at = |x, y| resize_direction(x, y, 800.0, 600.0);
        assert_eq!(at(400.0, 300.0), None);
        assert_eq!(at(1.0, 300.0), Some(ResizeDirection::West));
        assert_eq!(at(799.0, 300.0), Some(ResizeDirection::East));
        assert_eq!(at(400.0, 0.0), Some(ResizeDirection::North));
        assert_eq!(at(400.0, 598.0), Some(ResizeDirection::South));
        // Near a corner along either edge.
        assert_eq!(at(10.0, 2.0), Some(ResizeDirection::NorthWest));
        assert_eq!(at(797.0, 590.0), Some(ResizeDirection::SouthEast));
        assert_eq!(at(2.0, 590.0), Some(ResizeDirection::SouthWest));
    }
}
