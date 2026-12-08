//! Tabs and the file tree: opening, switching and closing documents.

use winit::keyboard::KeyCode;

use crate::app::{Application, PendingAction};
use crate::editor::Editor;
use crate::view::sidebar::SidebarEntry;

impl Application {
    pub(crate) fn activate_tab(&mut self, idx: usize) {
        if idx >= self.editors.len() {
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.active = idx;
        }
        self.sync_active_tab();
    }

    pub(crate) fn new_tab(&mut self) {
        self.editors.push(Editor::new_empty());
        if let Some(state) = self.window_state.as_mut() {
            state.add_view(&self.editors[self.editors.len() - 1]);
            state.active = self.editors.len() - 1;
        }
        self.sync_active_tab();
    }

    pub(crate) fn close_tab(&mut self) {
        let active = self.window_state.as_ref().map_or(0, |s| s.active);
        self.close_tab_at(active);
    }

    /// Close a tab — unless it has unsaved changes, in which case the user
    /// is asked first (see `ask`).
    pub(crate) fn close_tab_at(&mut self, idx: usize) {
        let Some(editor) = self.editors.get(idx) else {
            return;
        };
        if editor.dirty {
            let (id, title) = (editor.id, editor.title());
            self.activate_tab(idx); // show what the question is about
            self.ask(
                PendingAction::CloseTab(id),
                format!("{title} has unsaved changes"),
            );
            return;
        }
        self.force_close_tab_at(idx);
    }

    /// Close a tab without asking, discarding any unsaved changes.
    pub(crate) fn force_close_tab_at(&mut self, idx: usize) {
        if self.editors.len() == 1 {
            // Never end up with zero tabs: reset the only document instead.
            self.editors[0] = Editor::new_empty();
            if let Some(state) = self.window_state.as_mut() {
                state.reset_view(0, &self.editors[0]);
                state.active = 0;
            }
        } else {
            self.editors.remove(idx);
            if let Some(state) = self.window_state.as_mut() {
                // Closing the active document moves on to the tab shown in
                // its place; closing another leaves the active one active.
                let next = state.remove_view(idx);
                state.active = match state.active {
                    active if active == idx => next,
                    active if active > idx => active - 1,
                    active => active,
                };
            }
        }
        self.sync_active_tab();
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab. `dir` is +1 or -1; wraps around.
    pub(crate) fn cycle_tab(&mut self, dir: i32) {
        if let Some(state) = self.window_state.as_mut() {
            // Through the tabs of the focused pane.
            let tabs = &state.panes.list[state.focused_pane()].tabs;
            let Some(at) = tabs.iter().position(|d| *d == state.active) else {
                return;
            };
            state.active = tabs[(at as i32 + dir).rem_euclid(tabs.len() as i32) as usize];
        }
        self.sync_active_tab();
    }

    /// Ctrl+\: open a pane right of the focused one, and move the active
    /// tab into it — or, if that is its pane's only tab, start a new
    /// document there.
    pub(crate) fn split_right(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if state.panes.list[state.focused_pane()].tabs.len() < 2 {
            self.editors.push(Editor::new_empty());
            state.add_view(&self.editors[self.editors.len() - 1]);
            state.active = self.editors.len() - 1;
        }
        state.panes.split(state.active);
        state.reflow_text();
        self.sync_active_tab();
    }

    /// Give the keyboard to the pane left (−1) or right (+1) of the
    /// focused one, wrapping around.
    pub(crate) fn focus_pane(&mut self, dir: i32) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let n = state.panes.list.len() as i32;
        let pane = (state.focused_pane() as i32 + dir).rem_euclid(n) as usize;
        state.active = state.panes.list[pane].current;
        state.sidebar_focused = false;
        self.sync_active_tab();
    }

    /// Move the active tab to the pane left (−1) or right (+1) of its own.
    pub(crate) fn move_tab_to_pane(&mut self, dir: i32) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if state.panes.move_to_neighbor(state.active, dir) {
            state.reflow_text();
            self.sync_active_tab();
        }
    }

    /// Open a file from the sidebar: switch to its tab if already open,
    /// otherwise open it in a new tab.
    pub(crate) fn open_file(&mut self, path: std::path::PathBuf) {
        // Compare canonical paths, so `src/main.rs` from the command line
        // and `/abs/…/src/main.rs` from a dialog are the same document.
        let canonical = std::fs::canonicalize(&path).ok();
        let same_file = |e: &Editor| {
            e.source.as_deref().is_some_and(|s| {
                let s = std::path::Path::new(s);
                s == path || (canonical.is_some() && std::fs::canonicalize(s).ok() == canonical)
            })
        };
        if let Some(idx) = self.editors.iter().position(same_file) {
            self.activate_tab(idx);
            return;
        }
        self.editors.push(Editor::load(Some(path.as_path())));
        if let Some(state) = self.window_state.as_mut() {
            state.add_view(&self.editors[self.editors.len() - 1]);
            state.active = self.editors.len() - 1;
        }
        self.sync_active_tab();
    }

    /// Make `path` the root of the file tree and show it.
    pub(crate) fn open_folder(&mut self, path: std::path::PathBuf) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_root = Some(path);
        state.sidebar_selected = 0;
        state.sidebar_top = 0;
        let was_open = state.sidebar_open;
        state.sidebar_open = true;
        state.sidebar_focused = true;
        state.rebuild_sidebar();
        if !was_open {
            state.reflow_text(); // the text area just got narrower
        }
        state.window.request_redraw();
    }

    /// Re-sync everything that depends on which tab is active: cursor and
    /// selection, line numbers, find matches, tab labels, window title, git
    /// markers. The document's text itself lives in its own view and is not
    /// touched. Called after any tab change.
    pub(crate) fn sync_active_tab(&mut self) {
        self.close_completion(); // it belonged to the previous document
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        debug_assert_eq!(state.views.len(), self.editors.len());
        let active = state.active;
        state.sync_cursor(&self.editors[active]);
        state.panes.show(active);
        state.find_refresh(&self.editors[active]);
        state.rebuild_tabs(&self.editors);
        state.update_title(&self.editors[active]);
        state.update_gutter(&self.editors[active]);
        state.window.request_redraw();
        // Keep the language server in sync with the active document.
        self.ensure_lsp();
    }

    /// Ctrl+B: toggle the file-tree sidebar. First open lists the active
    /// file's directory (or the cwd for untitled documents) and focuses it
    /// (arrow keys then drive the tree until you click back into the doc).
    pub(crate) fn toggle_sidebar(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_open = !state.sidebar_open;
        state.sidebar_focused = state.sidebar_open;
        state.sidebar_selected = 0;
        if state.sidebar_open && state.sidebar_root.is_none() {
            let root = self.editors[state.active]
                .source
                .as_deref()
                .and_then(|p| std::path::Path::new(p).parent().map(|p| p.to_path_buf()))
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            state.sidebar_root = Some(root);
        }
        if state.sidebar_open {
            state.rebuild_sidebar();
        }
        state.reflow_text();
        state.window.request_redraw();
    }

    /// Keyboard navigation while the sidebar is focused. Returns true if the
    /// key was consumed. `Enter` opens the selected row.
    pub(crate) fn sidebar_key(&mut self, key_code: KeyCode) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        if !state.sidebar_open || !state.sidebar_focused {
            return false;
        }
        let entry = state.sidebar_entries.get(state.sidebar_selected).cloned();
        let last = state.sidebar_entries.len().saturating_sub(1);
        let page = state.sidebar_visible_rows().saturating_sub(1).max(1);
        let is_open = |state: &crate::view::WindowState, entry: &SidebarEntry| {
            state.sidebar_expanded.contains(&entry.path)
        };
        match key_code {
            KeyCode::ArrowUp => state.sidebar_selected = state.sidebar_selected.saturating_sub(1),
            KeyCode::ArrowDown => state.sidebar_selected = (state.sidebar_selected + 1).min(last),
            KeyCode::PageUp => {
                state.sidebar_selected = state.sidebar_selected.saturating_sub(page);
            }
            KeyCode::PageDown => state.sidebar_selected = (state.sidebar_selected + page).min(last),
            KeyCode::Home => state.sidebar_selected = 0,
            KeyCode::End => state.sidebar_selected = last,
            // Right opens a directory; Left closes it, or — on a file or a
            // closed directory — moves to the directory it is in.
            KeyCode::ArrowRight => match entry {
                Some(entry) if entry.is_dir && !is_open(state, &entry) => {
                    state.toggle_sidebar_dir(&entry.path);
                }
                _ => {}
            },
            KeyCode::ArrowLeft => match entry {
                Some(entry) if entry.is_dir && is_open(state, &entry) => {
                    state.toggle_sidebar_dir(&entry.path);
                }
                Some(entry) => {
                    let parent = entry.path.parent();
                    if let Some(row) = state
                        .sidebar_entries
                        .iter()
                        .position(|e| Some(e.path.as_path()) == parent)
                    {
                        state.sidebar_selected = row;
                    }
                }
                None => {}
            },
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let Some(entry) = entry else {
                    return false;
                };
                if entry.is_dir {
                    state.toggle_sidebar_dir(&entry.path);
                } else {
                    // Hand control back to the editor and open the file.
                    state.sidebar_focused = false;
                    self.open_file(entry.path);
                    return true;
                }
            }
            // Escape (or clicking back into the doc) returns control to the editor.
            KeyCode::Escape => state.sidebar_focused = false,
            _ => return false,
        }
        state.sidebar_reveal_selected();
        true
    }
}
