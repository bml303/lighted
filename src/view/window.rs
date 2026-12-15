//! The window lighted draws in, or none: tests make a `WindowState`
//! without one (see `app::testkit`), drawn into a picture instead (see
//! `render::Target`). Without a window, what would change it is noted
//! here for tests to look at (a frame asked for), and what it is asked is
//! answered as a plain window would: its size, not maximized, in front.

use std::cell::Cell;
use std::sync::Arc;

use winit::dpi::{PhysicalPosition, PhysicalSize, Position, Size};
use winit::error::ExternalError;
use winit::window::{CursorIcon, ResizeDirection, Theme, UserAttentionType, Window};

pub(crate) struct AppWindow {
    window: Option<Arc<Window>>,
    /// Without a window: its size in physical pixels, and whether a frame
    /// was asked for since the last one was drawn.
    size: PhysicalSize<u32>,
    redraw: Cell<bool>,
}

impl AppWindow {
    pub(crate) fn new(window: Arc<Window>) -> Self {
        Self {
            window: Some(window),
            size: PhysicalSize::new(0, 0),
            redraw: Cell::new(false),
        }
    }

    /// No window, `size` physical pixels large.
    #[cfg(test)]
    pub(crate) fn none(size: PhysicalSize<u32>) -> Self {
        Self {
            window: None,
            size,
            redraw: Cell::new(true),
        }
    }

    /// The window itself, if there is one (for its surface).
    pub(crate) fn winit(&self) -> Option<&Arc<Window>> {
        self.window.as_ref()
    }

    /// Without a window: whether a frame was asked for since this was last
    /// asked (and it is asked for no more).
    #[cfg(test)]
    pub(crate) fn take_redraw(&self) -> bool {
        self.redraw.replace(false)
    }

    pub(crate) fn request_redraw(&self) {
        match &self.window {
            Some(window) => window.request_redraw(),
            None => self.redraw.set(true),
        }
    }

    pub(crate) fn inner_size(&self) -> PhysicalSize<u32> {
        self.window
            .as_ref()
            .map_or(self.size, |window| window.inner_size())
    }

    pub(crate) fn scale_factor(&self) -> f64 {
        self.window
            .as_ref()
            .map_or(1.0, |window| window.scale_factor())
    }

    pub(crate) fn is_maximized(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.is_maximized())
    }

    pub(crate) fn has_focus(&self) -> bool {
        self.window.as_ref().is_none_or(|window| window.has_focus())
    }

    pub(crate) fn set_title(&self, title: &str) {
        if let Some(window) = &self.window {
            window.set_title(title);
        }
    }

    pub(crate) fn set_minimized(&self, minimized: bool) {
        if let Some(window) = &self.window {
            window.set_minimized(minimized);
        }
    }

    pub(crate) fn set_maximized(&self, maximized: bool) {
        if let Some(window) = &self.window {
            window.set_maximized(maximized);
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn set_visible(&self, visible: bool) {
        if let Some(window) = &self.window {
            window.set_visible(visible);
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn set_theme(&self, theme: Option<Theme>) {
        if let Some(window) = &self.window {
            window.set_theme(theme);
        }
    }

    pub(crate) fn set_ime_cursor_area<P: Into<Position>, S: Into<Size>>(
        &self,
        position: P,
        size: S,
    ) {
        if let Some(window) = &self.window {
            window.set_ime_cursor_area(position, size);
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn set_ime_allowed(&self, allowed: bool) {
        if let Some(window) = &self.window {
            window.set_ime_allowed(allowed);
        }
    }

    pub(crate) fn set_cursor(&self, cursor: CursorIcon) {
        if let Some(window) = &self.window {
            window.set_cursor(cursor);
        }
    }

    pub(crate) fn focus_window(&self) {
        if let Some(window) = &self.window {
            window.focus_window();
        }
    }

    pub(crate) fn request_user_attention(&self, attention: Option<UserAttentionType>) {
        if let Some(window) = &self.window {
            window.request_user_attention(attention);
        }
    }

    pub(crate) fn drag_window(&self) -> Result<(), ExternalError> {
        match &self.window {
            Some(window) => window.drag_window(),
            None => Ok(()),
        }
    }

    pub(crate) fn drag_resize_window(
        &self,
        direction: ResizeDirection,
    ) -> Result<(), ExternalError> {
        match &self.window {
            Some(window) => window.drag_resize_window(direction),
            None => Ok(()),
        }
    }

    pub(crate) fn show_window_menu(&self, position: PhysicalPosition<f64>) {
        if let Some(window) = &self.window {
            window.show_window_menu(position);
        }
    }
}
