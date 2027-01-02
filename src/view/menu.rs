//! The main menu bar: its static definition, and the dropdown's state and
//! geometry on `WindowState`.

use glyphon::{Attrs, Buffer, Cursor, Family, FontSystem, Metrics, Shaping};

use crate::command::{Command, Keymap};
use crate::view::WindowState;
use crate::view::layout::{
    MENU_BAR_HEIGHT, MENU_FONT, MENU_PADDING_X, MENU_ROW_HEIGHT, MenuRect, TabHit,
};

/// One menu-bar title and the commands in its dropdown.
pub(crate) struct MenuDef {
    pub(crate) title: &'static str,
    pub(crate) items: &'static [Command],
}

/// The main menu. Item labels come from `Command::title`, shortcuts from
/// the keymap (see `set_menu_labels`).
pub(crate) const MENUS: &[MenuDef] = &[
    MenuDef {
        title: "File",
        items: &[
            Command::NewTab,
            Command::NewWindow,
            Command::OpenFile,
            Command::OpenFolder,
            Command::OpenRecentFolder,
            Command::FindFile,
            Command::NewFile,
            Command::NewFolder,
            Command::RenameFile,
            Command::DeleteFile,
            Command::Save,
            Command::SaveAs,
            Command::SaveAll,
            Command::CloseTab,
            Command::OpenSettings,
            Command::OpenProjectSettings,
            Command::OpenKeymap,
            Command::OpenSnippets,
            Command::GetLanguagePack,
            Command::RunTask,
            Command::Quit,
        ],
    },
    MenuDef {
        title: "Edit",
        items: &[
            Command::Undo,
            Command::Redo,
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::SelectAll,
            Command::ExpandSelection,
            Command::ShrinkSelection,
            Command::SelectNextOccurrence,
            Command::AddCursorAbove,
            Command::AddCursorBelow,
            Command::ToggleComment,
            Command::CodeActions,
            Command::RenameSymbol,
            Command::FormatDocument,
            Command::FormatSelection,
            Command::Find,
            Command::Replace,
            Command::FindInFiles,
        ],
    },
    MenuDef {
        title: "Go",
        items: &[
            Command::FindFile,
            Command::GotoSymbol,
            Command::GotoProjectSymbol,
            Command::GotoDefinition,
            Command::GoBack,
            Command::GotoBracket,
            Command::FindReferences,
            Command::ShowProblems,
            Command::NextProblem,
            Command::PrevProblem,
            Command::ShowHover,
            Command::SignatureHelp,
            Command::NextTab,
            Command::PrevTab,
        ],
    },
    MenuDef {
        title: "Git",
        items: &[
            Command::ShowChanges,
            Command::ShowDiff,
            Command::StageFile,
            Command::StageAll,
            Command::Commit,
            Command::SwitchBranch,
            Command::NextChange,
            Command::PrevChange,
            Command::RevertChange,
            Command::BlameLine,
            Command::AcceptChange,
            Command::RejectChange,
            Command::RejectChangeWithReason,
        ],
    },
    MenuDef {
        title: "View",
        items: &[
            Command::ShowPalette,
            Command::ToggleSidebar,
            Command::ToggleTerminal,
            Command::ToggleWordWrap,
            Command::Fold,
            Command::Unfold,
            Command::FoldAll,
            Command::UnfoldAll,
            Command::TogglePreview,
            Command::SplitRight,
            Command::FocusNextPane,
            Command::MoveTabRight,
            Command::MoveTabLeft,
            Command::ZoomIn,
            Command::ZoomOut,
            Command::ZoomReset,
        ],
    },
];

/// The menu titles, shaped once (menus are static), and where each is in
/// the menu bar, from its left end.
pub(crate) fn menu_titles(font_system: &mut FontSystem) -> (Vec<Buffer>, Vec<TabHit>) {
    let metrics = Metrics::new(MENU_FONT, MENU_FONT * 1.5);
    let mut buffers = Vec::new();
    let mut rects = Vec::new();
    let mut x = 0.0;
    for (index, menu) in MENUS.iter().enumerate() {
        let mut buf = Buffer::new(font_system, metrics);
        buf.set_size(None, None);
        buf.set_text(
            menu.title,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        buf.shape_until_scroll(font_system, false);
        let text_w = buf
            .cursor_position(&Cursor::new(0, menu.title.len()))
            .map(|(x, _)| x)
            .unwrap_or(0.0);
        let w = text_w + MENU_PADDING_X * 2.0;
        rects.push(TabHit {
            index,
            x,
            w,
            label_x: x,
            cut: false,
        });
        x += w;
        buffers.push(buf);
    }
    (buffers, rects)
}

impl WindowState {
    /// Build the dropdown rows for every menu: each command's title, with
    /// its key binding (if it has one) in a second, aligned column. The
    /// menu font is monospace, so padding with spaces lines the column up.
    pub(crate) fn set_menu_labels(&mut self, keymap: &Keymap) {
        self.replace_all_key = keymap.key_name(Command::ReplaceAll);
        self.menu_labels = MENUS
            .iter()
            .map(|menu| {
                let title_w = menu
                    .items
                    .iter()
                    .map(|c| c.title().chars().count())
                    .max()
                    .unwrap_or(0);
                menu.items
                    .iter()
                    .map(|command| match keymap.chord_for(*command) {
                        Some(chord) => {
                            format!("{:<title_w$}    {}", command.title(), chord.label())
                        }
                        None => command.title().to_string(),
                    })
                    .collect()
            })
            .collect();
    }

    /// Open the dropdown for menu `idx`, or close the menu if `idx` is None
    /// or the same menu is already open. Rebuilds the dropdown's text buffer.
    pub(crate) fn open_menu_at(&mut self, idx: Option<usize>) {
        // Toggle: clicking the already-open title closes it.
        if idx.is_some() {
            self.palette = None; // a dropdown and the palette never coexist
        }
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
            let labels: Vec<&str> = self
                .menu_labels
                .get(mi)
                .map(|rows| rows.iter().map(String::as_str).collect())
                .unwrap_or_default();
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

    /// The mouse moved to `(x, y)`: work out which menu title or dropdown
    /// row it is over. With a dropdown open, moving onto another title
    /// switches to that menu. Returns true when the highlight changed and
    /// the window needs a redraw.
    pub(crate) fn update_menu_hover(&mut self, x: f32, y: f32) -> bool {
        let title = if y < MENU_BAR_HEIGHT {
            self.menu_hit_rects
                .iter()
                .find(|t| x >= t.x && x < t.x + t.w)
                .map(|t| t.index)
        } else {
            None
        };
        if let (Some(open), Some(over)) = (self.open_menu, title)
            && open != over
        {
            self.open_menu_at(Some(over));
        }
        let (_, items) = self.dropdown_geometry();
        let row = items
            .iter()
            .position(|(ix, iy, iw, ih)| x >= *ix && x < ix + iw && y >= *iy && y < iy + ih);
        let hover = (title, row);
        let changed = hover != self.menu_hover;
        self.menu_hover = hover;
        changed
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
