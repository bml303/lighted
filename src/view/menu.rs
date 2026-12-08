//! The main menu bar: its static definition, and the dropdown's state and
//! geometry on `WindowState`.

use glyphon::{Attrs, Buffer, Cursor, Family, Metrics, Shaping};

use crate::view::WindowState;
use crate::view::layout::{MENU_BAR_HEIGHT, MENU_FONT, MENU_PADDING_X, MENU_ROW_HEIGHT, MenuRect};

/// An action a menu item can trigger. Only things that actually exist yet.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum MenuAction {
    NewTab,
    OpenFile,
    OpenFolder,
    Save,
    SaveAs,
    CloseTab,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    Replace,
    ToggleSidebar,
}

/// One menu-bar title and its dropdown items.
pub(crate) struct MenuDef {
    pub(crate) title: &'static str,
    pub(crate) items: &'static [(&'static str, MenuAction)],
}

/// The main menu. (Deliberately limited to implemented actions.)
pub(crate) const MENUS: &[MenuDef] = &[
    MenuDef {
        title: "File",
        items: &[
            ("New Tab", MenuAction::NewTab),
            ("Open File…", MenuAction::OpenFile),
            ("Open Folder…", MenuAction::OpenFolder),
            ("Save", MenuAction::Save),
            ("Save As…", MenuAction::SaveAs),
            ("Close Tab", MenuAction::CloseTab),
            ("Quit", MenuAction::Quit),
        ],
    },
    MenuDef {
        title: "Edit",
        items: &[
            ("Undo", MenuAction::Undo),
            ("Redo", MenuAction::Redo),
            ("Cut", MenuAction::Cut),
            ("Copy", MenuAction::Copy),
            ("Paste", MenuAction::Paste),
            ("Select All", MenuAction::SelectAll),
            ("Find", MenuAction::Find),
            ("Replace", MenuAction::Replace),
        ],
    },
    MenuDef {
        title: "View",
        items: &[("Toggle Sidebar", MenuAction::ToggleSidebar)],
    },
];

impl WindowState {
    /// Open the dropdown for menu `idx`, or close the menu if `idx` is None
    /// or the same menu is already open. Rebuilds the dropdown's text buffer.
    pub(crate) fn open_menu_at(&mut self, idx: Option<usize>) {
        // Toggle: clicking the already-open title closes it.
        self.open_menu = match (self.open_menu, idx) {
            (Some(open), Some(want)) if open == want => None,
            (_, want) => want,
        };

        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
        );
        let mut max_w: f32 = 0.0;
        if let Some(mi) = self.open_menu {
            let labels: Vec<&str> = MENUS[mi].items.iter().map(|(l, _)| *l).collect();
            // Measure the widest item so the dropdown box fits its content.
            let base = Attrs::new().family(Family::Monospace);
            for label in &labels {
                let mut m = Buffer::new(
                    &mut self.font_system,
                    Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
                );
                m.set_size(None, None);
                m.set_text(label, &base, Shaping::Advanced, None);
                m.shape_until_scroll(&mut self.font_system, false);
                if let Some((w, _)) = m.cursor_position(&Cursor::new(0, label.len())) {
                    max_w = max_w.max(w);
                }
            }
            buf.set_size(None, None);
            buf.set_text(&labels.join("\n"), &base, Shaping::Advanced, None);
        }
        self.dropdown_width = if self.open_menu.is_some() {
            max_w + MENU_PADDING_X * 2.0
        } else {
            0.0
        };
        buf.shape_until_scroll(&mut self.font_system, false);
        self.dropdown_buffer = buf;
        self.window.request_redraw();
    }

    /// Screen-space geometry of the open dropdown: the box `(x, y, w, h)` and
    /// one full-width `(x, y, w, h)` rect per item (for hit-testing). Empty
    /// when no menu is open.
    pub(crate) fn dropdown_geometry(&self) -> (Option<MenuRect>, Vec<MenuRect>) {
        let Some(mi) = self.open_menu else {
            return (None, Vec::new());
        };
        let Some(title) = self.menu_hit_rects.get(mi).copied() else {
            return (None, Vec::new());
        };
        let n = MENUS[mi].items.len();
        let pad = 4.0;
        let box_rect = (
            title.x,
            MENU_BAR_HEIGHT,
            self.dropdown_width,
            n as f32 * MENU_ROW_HEIGHT + pad * 2.0,
        );
        let items = (0..n)
            .map(|i| {
                (
                    box_rect.0,
                    box_rect.1 + pad + i as f32 * MENU_ROW_HEIGHT,
                    box_rect.2,
                    MENU_ROW_HEIGHT,
                )
            })
            .collect();
        (Some(box_rect), items)
    }
}
