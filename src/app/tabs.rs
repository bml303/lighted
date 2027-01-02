//! Tabs and the file tree: opening, switching and closing documents.

use winit::keyboard::KeyCode;

use crate::app::{Application, PendingAction};
use crate::editor::Editor;
use crate::view::bars::BarButton;
use crate::view::layout::{
    MENU_BAR_HEIGHT, TOP_BAR_HEIGHT, TabDrag, TabDragPreview, TabDropTarget, TabHit,
};

const TAB_DRAG_THRESHOLD: f32 = 4.0;
use crate::view::sidebar::SidebarEntry;

fn tab_drag_active(drag: TabDrag, x: f32, y: f32) -> bool {
    let start = drag.start();
    (x - start.0).abs() >= TAB_DRAG_THRESHOLD || (y - start.1).abs() >= TAB_DRAG_THRESHOLD
}

impl Application {
    /// Clear the visual drag state, if there is one, and repaint once.
    pub(crate) fn clear_tab_drag_preview(&mut self) {
        if let Some(state) = self.window_state.as_mut()
            && state.tab_drag_preview.take().is_some()
        {
            state.window.request_redraw();
        }
    }

    /// Update the visual feedback for the current pointer position. The
    /// actual tab order is not changed until the button is released.
    pub(crate) fn update_tab_drag_preview(&mut self, x: f32, y: f32) {
        let Some(drag) = self.tab_drag else {
            self.clear_tab_drag_preview();
            return;
        };
        if !tab_drag_active(drag, x, y) {
            self.clear_tab_drag_preview();
            return;
        }
        let target = match drag {
            TabDrag::Editor { view, .. } => self.editor_tab_drop_target(view, x, y),
            TabDrag::Terminal { index, .. } => self.terminal_tab_drop_target(index, x, y),
        };
        let preview = Some(TabDragPreview { drag, target });
        if let Some(state) = self.window_state.as_mut()
            && state.tab_drag_preview != preview
        {
            state.tab_drag_preview = preview;
            state.window.request_redraw();
        }
    }

    /// Drop a tab held by the mouse at `(x, y)`. A press without a real
    /// drag is just a click, so it never changes the tab order.
    pub(crate) fn finish_tab_drag(&mut self, drag: TabDrag, x: f32, y: f32) {
        self.clear_tab_drag_preview();
        if !tab_drag_active(drag, x, y) {
            return;
        }
        match drag {
            TabDrag::Editor { view, .. } => self.drop_editor_tab(view, x, y),
            TabDrag::Terminal { index, .. } => self.drop_terminal_tab(index, x, y),
        }
    }

    /// Calculate where editor tab `view` would be dropped, including the
    /// x coordinate of its insertion marker. This is shared by the preview
    /// and the actual drop so they cannot disagree.
    fn editor_tab_drop_target(&mut self, view: usize, x: f32, y: f32) -> Option<TabDropTarget> {
        if y <= MENU_BAR_HEIGHT || y > TOP_BAR_HEIGHT {
            return None;
        }
        let state = self.window_state.as_mut()?;
        // Activation on press may have moved the strip to show the dragged
        // tab. Lay it out again before using its rectangles.
        state.update_tab_hit_rects();
        let target = state.pane_at(x, y)?;
        let source = state
            .panes
            .list
            .iter()
            .position(|pane| pane.tabs.contains(&view))?;
        let same_pane = source == target;
        let tabs = &state.panes.list[target].tabs;
        let mut visible: Vec<(usize, TabHit)> = state
            .tab_hit_rects
            .iter()
            .filter(|hit| tabs.contains(&hit.index))
            .map(|hit| {
                let place = tabs.iter().position(|at| *at == hit.index).unwrap();
                (place, *hit)
            })
            .collect();
        visible.sort_by_key(|(place, _)| *place);
        if same_pane && !visible.iter().any(|(_, hit)| hit.index == view) {
            return None;
        }

        // Tabs before the visible strip stay where they are. Within the
        // visible tabs, the drop is after every other tab whose midpoint
        // is left of the pointer. For a same-pane move, `view` is not
        // counted: `move_view` expects a position after its removal.
        let (to, visible_before) = if let Some((first, _)) = visible.first() {
            let first = *first;
            let mut to = tabs[..first].iter().filter(|at| **at != view).count();
            let mut visible_before = 0;
            for (_, hit) in &visible {
                if hit.index != view && x > hit.x + hit.w / 2.0 {
                    to += 1;
                    visible_before += 1;
                }
            }
            (to, visible_before)
        } else if same_pane {
            return None;
        } else {
            (tabs.len(), 0)
        };

        let others: Vec<TabHit> = visible
            .iter()
            .filter(|(_, hit)| hit.index != view)
            .map(|(_, hit)| *hit)
            .collect();
        let (pane_x, pane_w) = state.pane_rect(target);
        let fallback = if same_pane {
            visible
                .iter()
                .find(|(_, hit)| hit.index == view)
                .map(|(_, hit)| hit.x + hit.w / 2.0)
                .unwrap_or(pane_x)
        } else {
            pane_x + pane_w / 2.0
        };
        let marker_x = if others.is_empty() {
            fallback
        } else if visible_before == 0 {
            others[0].x
        } else if visible_before >= others.len() {
            let last = others.last().unwrap();
            last.x + last.w
        } else {
            others[visible_before].x
        };
        let marker_x = marker_x.clamp(pane_x, (pane_x + pane_w - 2.0).max(pane_x));
        Some(TabDropTarget::Editor {
            pane: target,
            to: to.min(tabs.len()),
            x: marker_x,
        })
    }

    /// Put editor tab `view` where the pointer is in a pane's tab bar. A
    /// drop in another pane moves the view there; a drop in its own pane
    /// only changes the order. View identities and document state stay put.
    fn drop_editor_tab(&mut self, view: usize, x: f32, y: f32) {
        let Some(TabDropTarget::Editor { pane, to, .. }) = self.editor_tab_drop_target(view, x, y)
        else {
            return;
        };
        let moved = self
            .window_state
            .as_mut()
            .is_some_and(|state| state.panes.move_view(view, pane, to));
        if !moved {
            return;
        }
        self.sync_active_tab();
        if let Some(state) = self.window_state.as_mut() {
            state.reflow_text();
            state.update_tab_hit_rects();
            state.window.request_redraw();
        }
    }

    /// Give the keyboard to tab (view) `idx`.
    pub(crate) fn activate_tab(&mut self, idx: usize) {
        match self.window_state.as_mut() {
            Some(state) if idx < state.views.len() => state.active = idx,
            _ => return,
        }
        self.sync_active_tab();
    }

    /// A tab showing document `doc`: the active one if it does, else one in
    /// the focused pane, else any.
    pub(crate) fn view_of(&self, doc: usize) -> Option<usize> {
        let state = self.window_state.as_ref()?;
        let views = state.views_of(doc);
        let focused = &state.panes.list[state.focused_pane()].tabs;
        views
            .iter()
            .find(|v| **v == state.active)
            .or_else(|| views.iter().find(|v| focused.contains(v)))
            .or(views.first())
            .copied()
    }

    /// Give the keyboard to a tab showing document `doc`.
    pub(crate) fn activate_doc(&mut self, doc: usize) {
        if let Some(view) = self.view_of(doc) {
            self.activate_tab(view);
        }
    }

    /// Show the document just pushed onto `editors` in a new tab of the
    /// focused pane, and give it the keyboard.
    pub(crate) fn show_new_document(&mut self) {
        let doc = self.editors.len() - 1;
        // (With what a lighted that stopped left unsaved in it.)
        self.restore_backup(doc);
        if let Some(state) = self.window_state.as_mut() {
            state.active = state.add_view(&self.editors[doc], doc);
        }
        self.sync_active_tab();
    }

    pub(crate) fn new_tab(&mut self) {
        self.editors.push(Editor::new_empty());
        self.show_new_document();
    }

    pub(crate) fn close_tab(&mut self) {
        let active = self.window_state.as_ref().map_or(0, |s| s.active);
        self.close_tab_at(active);
    }

    /// Close a tab — unless that would lose unsaved changes, in which case
    /// the user is asked first (see `ask`). Nothing is lost while the
    /// document is still open in another tab.
    pub(crate) fn close_tab_at(&mut self, idx: usize) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let Some(doc) = state.views.get(idx).map(|view| view.doc) else {
            return;
        };
        let editor = &self.editors[doc];
        if editor.dirty && state.views_of(doc).len() == 1 {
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

    /// Close a tab without asking. Its document goes with it — unsaved
    /// changes included — unless another tab still shows it.
    pub(crate) fn force_close_tab_at(&mut self, idx: usize) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let Some(doc) = state.views.get(idx).map(|view| view.doc) else {
            return;
        };
        if state.views.len() == 1 {
            // Never end up with zero tabs: reset the only document instead.
            self.editors[doc] = Editor::new_empty();
            state.reset_view(0, &self.editors[doc]);
            state.active = 0;
        } else {
            // Closing the active tab moves on to the one shown in its
            // place; closing another leaves the active one active.
            let next = state.remove_view(idx);
            state.active = match state.active {
                active if active == idx => next,
                active if active > idx => active - 1,
                active => active,
            };
            if state.views_of(doc).is_empty() {
                self.editors.remove(doc);
                state.doc_removed(doc);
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

    /// Alt-1 … Alt-9: show the tab at a one-based position in visible
    /// order: panes from left to right, then their tabs from left to right.
    pub(crate) fn select_tab(&mut self, number: usize) {
        let Some(at) = number.checked_sub(1) else {
            return;
        };
        let view = self.window_state.as_ref().and_then(|state| {
            state
                .panes
                .list
                .iter()
                .flat_map(|pane| pane.tabs.iter())
                .nth(at)
                .copied()
        });
        let Some(view) = view else {
            return;
        };
        // A numbered tab switch is an editor action even when a shell or the
        // file tree had the keyboard. It gives the keyboard back to the tab.
        if let Some(state) = self.window_state.as_mut() {
            state.terminal.focused = false;
            state.sidebar_focused = false;
        }
        self.activate_tab(view);
    }

    /// Ctrl+\: open a pane right of the focused one, showing the active
    /// document a second time — at the same place, to be scrolled and
    /// edited independently.
    pub(crate) fn split_right(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let (from, doc) = (state.active, state.active_doc());
        if self.editors[doc].read_only {
            return; // a preview is shown once
        }
        let new = state.add_view(&self.editors[doc], doc);
        let scroll = state.views[from].text_buffer.scroll();
        state.views[new].text_buffer.set_scroll(scroll);
        state.panes.split(new);
        state.active = new;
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
    /// Moved right from the last pane, it gets a new pane of its own.
    pub(crate) fn move_tab_to_pane(&mut self, dir: i32) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if state.panes.move_to_neighbor(state.active, dir)
            || (dir > 0 && state.panes.split(state.active))
        {
            state.reflow_text();
            self.sync_active_tab();
        }
    }

    /// Open a file: switch to its tab if already open, otherwise open it
    /// in a new tab. Either way the tab is a lasting one.
    pub(crate) fn open_file(&mut self, path: std::path::PathBuf) {
        self.open_file_as(path, false);
    }

    /// Open a file to look at it, in a preliminary tab: one that the next
    /// file opened this way replaces (see `DocView::transient`). A file
    /// that is already open is just shown.
    pub(crate) fn open_file_transient(&mut self, path: std::path::PathBuf) {
        self.open_file_as(path, true);
    }

    /// Make the active tab a lasting one.
    pub(crate) fn keep_active_tab(&mut self) {
        if let Some(state) = self.window_state.as_mut()
            && state.views[state.active].transient
        {
            state.views[state.active].transient = false;
            state.rebuild_tabs(&self.editors);
            state.window.request_redraw();
        }
    }

    fn open_file_as(&mut self, path: std::path::PathBuf, transient: bool) {
        // Compare canonical paths, so `src/main.rs` from the command line
        // and `/abs/…/src/main.rs` from a dialog are the same document.
        // Opening a file means wanting to see it: typing goes there.
        if let Some(state) = self.window_state.as_mut() {
            state.terminal.focused = false;
        }
        let canonical = crate::platform::canonicalize(&path).ok();
        let same_file = |e: &Editor| {
            e.source.as_deref().is_some_and(|s| {
                let s = std::path::Path::new(s);
                s == path
                    || (canonical.is_some() && crate::platform::canonicalize(s).ok() == canonical)
            })
        };
        if let Some(doc) = self.editors.iter().position(same_file) {
            self.activate_doc(doc);
            if !transient {
                self.keep_active_tab();
            }
            return;
        }
        // The focused pane's preliminary tab, which a new one replaces:
        // the view, and where among the pane's tabs it is.
        let replaced = self
            .window_state
            .as_ref()
            .filter(|_| transient)
            .and_then(|s| {
                let tabs = &s.panes.list[s.focused_pane()].tabs;
                let at = tabs.iter().position(|v| s.views[*v].transient)?;
                Some((tabs[at], at))
            });
        self.editors.push(Editor::load(Some(path.as_path())));
        self.show_new_document();
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.views[state.active].transient = transient;
        match replaced {
            Some((old, at)) => {
                self.force_close_tab_at(old);
                // The new tab takes the old one's place in the tab bar.
                if let Some(state) = self.window_state.as_mut() {
                    let pane = state.focused_pane();
                    let tabs = &mut state.panes.list[pane].tabs;
                    if let Some(from) = tabs.iter().position(|v| *v == state.active) {
                        let tab = tabs.remove(from);
                        tabs.insert(at.min(tabs.len()), tab);
                    }
                    state.window.request_redraw();
                }
            }
            None => state.rebuild_tabs(&self.editors),
        }
    }

    /// New Window: another lighted, in a window of its own, which offers
    /// the folders opened before (see `cli::Invocation::NewWindow`). A
    /// process of its own, as each window is: windows find each other
    /// through their sockets (see `mcp::bridge`).
    pub(crate) fn new_window(&mut self) {
        let started = std::env::current_exe().map(|exe| {
            let mut command = std::process::Command::new(exe);
            command
                .arg("--new-window")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null());
            command
        });
        // (A scenario's app starts none: it would be one outside of the
        // sandbox, with the user's own files.)
        #[cfg(any(test, feature = "self-test"))]
        if self.dialog_answers.is_some() {
            let command = started.expect("the path of this program");
            let arguments = command.get_args().map(Into::into).collect();
            self.new_windows.push(arguments);
            return;
        }
        let started = started.and_then(|mut command| {
            // (Not stopped along with this one by a Ctrl+C in the terminal
            // it was started from.)
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
            command.spawn()
        });
        match started {
            Ok(mut child) => {
                crate::platform::allow_foreground(u64::from(child.id()));
                // (Waited for, so that it leaves no zombie when it ends
                // before this one.)
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(err) => self.notify(format!("Could not open a new window: {err}")),
        }
    }

    /// A folder chosen to open (Open Folder, a recent folder): if another
    /// lighted window has it open, that window comes to the front instead,
    /// since a folder is open in one window only (its session and the
    /// unsaved changes kept for it are the folder's).
    ///
    /// The other windows are asked on a thread, and `drain_folders` goes
    /// on from their answer: each is given up to 3 s for it, and one that
    /// is busy, starting or stopped takes them. (Asked from here, that
    /// was the window not answering after a click.)
    pub(crate) fn open_folder_chosen(&mut self, path: std::path::PathBuf) {
        let (tx, wake) = (self.folder_tx.clone(), self.lsp_wakeup.clone());
        let asked = path.clone();
        let spawned = std::thread::Builder::new()
            .name("folder".into())
            .spawn(move || {
                let elsewhere = crate::mcp::bridge::instance_with_folder(&asked)
                    .is_some_and(|open| crate::mcp::bridge::bring_forward(&open));
                let _ = tx.send((asked, elsewhere));
                if let Some(wake) = wake {
                    let _ = wake.send_event(());
                }
            });
        if spawned.is_err() {
            self.open_folder(path);
        }
    }

    /// Open the folders chosen that no other window has (see
    /// `open_folder_chosen`; woken by `user_event`).
    pub(crate) fn drain_folders(&mut self) {
        while let Ok((path, elsewhere)) = self.folder_rx.try_recv() {
            if elsewhere {
                self.notify(format!("{} is open in another window", path.display()));
            } else {
                self.open_folder(path);
            }
        }
    }

    /// Open the folder `path` in the file tree, with the tabs it had (see
    /// `app::session`). Moving on from another folder closes its tabs
    /// first — they belong to the project being left, whose session keeps
    /// them. With hot exit, what is unsaved in its files is kept for it
    /// and documents without a file come along; otherwise lighted asks
    /// about unsaved changes first.
    pub(crate) fn open_folder(&mut self, path: std::path::PathBuf) {
        let absolute = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
        let leaving = self
            .session_folder
            .as_ref()
            .is_some_and(|old| *old != absolute);
        if leaving {
            self.next_folder = Some(path);
            self.perform_unless_unsaved(PendingAction::OpenFolder);
        } else {
            self.show_folder(path);
        }
    }

    /// Close every tab, whatever is unsaved, leaving one empty document
    /// in one pane; the language servers go too.
    pub(crate) fn close_all_tabs(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        while state.views.len() > 1 {
            state.remove_view(state.views.len() - 1);
        }
        self.editors = vec![Editor::new_empty()];
        state.views[0].doc = 0;
        state.reset_view(0, &self.editors[0]);
        state.active = 0;
        // The servers were analyzing the project being left. (Dropping a
        // client stops its server.)
        self.lsp_clients.clear();
        self.mcp_servers_stopped();
        self.lsp_open.clear();
        self.problems.clear();
        self.hints_pending.clear();
        self.lsp_server = None;
        self.lsp_uri = None;
        self.definition_pending = None;
        self.places.clear();
        self.sync_active_tab();
    }

    /// Make `path` the root of the file tree and show it.
    pub(crate) fn show_folder(&mut self, path: std::path::PathBuf) {
        self.folder_opened(&path);
        let absolute = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
        let entering = self.session_folder.as_ref() != Some(&absolute);
        // (The tree's folder first: a terminal the folder's session opens
        // starts in it.)
        if let Some(state) = self.window_state.as_mut() {
            state.sidebar_root = Some(path.clone());
        }
        // The global settings are the base; this folder may override the
        // safe subset in `.lighted/settings.toml`.
        self.load_settings(false);
        if entering {
            self.session_folder = Some(absolute.clone());
            self.restore_folder_session(&absolute);
            // (And what was kept unsaved when it was left.)
            self.restore_left(false);
        }
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_root = Some(path);
        state.sidebar_selected = 0;
        state.sidebar_top = 0;
        let was_open = state.sidebar_open;
        state.sidebar_open = true;
        state.focus_sidebar();
        // (At the start the tree was just made for this folder: git need
        // not be asked twice, three programs each time.)
        state.rebuild_sidebar_reusing_git();
        if !was_open {
            state.reflow_text(); // the text area just got narrower
        }
        state.window.request_redraw();
        if entering {
            self.terminals_follow(&absolute);
        }
    }

    /// Re-sync everything that depends on which tab is active: cursor and
    /// selection, line numbers, find matches, tab labels, window title, git
    /// markers. The document's text itself lives in its own view and is not
    /// touched. Called after any tab change.
    pub(crate) fn sync_active_tab(&mut self) {
        self.close_completion(); // it belonged to the previous document
        self.close_hover();
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let doc = state.active_doc();
        // The document may be open in another tab that had the cursor.
        state.take_cursor(active, &mut self.editors[doc]);
        state.sync_cursor(&self.editors[doc]);
        state.panes.show(active);
        state.find_refresh(&self.editors[doc]);
        state.rebuild_tabs(&self.editors);
        state.update_title(&self.editors[doc]);
        // (A file outside the folder's repository has nothing else to
        // tell of a commit made there.)
        state.ask_gutter(doc, &self.editors[doc]);
        state.window.request_redraw();
        // Keep the language servers in step with the open documents.
        self.ensure_lsp();
    }

    /// Ctrl+B: toggle the file-tree sidebar. With no folder open it lists
    /// the active file's project, or, for a document without a file,
    /// nothing but that no folder is open. It takes the keyboard (arrow
    /// keys then drive the tree until you click back into the doc).
    pub(crate) fn toggle_sidebar(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_open = !state.sidebar_open;
        if state.sidebar_open {
            state.focus_sidebar();
        } else {
            state.sidebar_focused = false;
        }
        state.sidebar_selected = 0;
        if state.sidebar_open && state.sidebar_root.is_none() {
            state.sidebar_root = self.editors[state.active_doc()]
                .source
                .as_deref()
                .and_then(|p| std::path::absolute(p).ok())
                .and_then(|p| p.parent().map(crate::project::project_root));
        }
        if state.sidebar_open {
            state.rebuild_sidebar();
        }
        state.reflow_text();
        state.window.request_redraw();
    }

    /// A click on a status-bar button: show what it is for, or hide it if
    /// it is showing. The file tree and the source-control list share the
    /// sidebar, so one of them replaces the other.
    pub(crate) fn press_bar_button(&mut self, button: BarButton) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let on = state.button_on(button);
        match button {
            BarButton::Terminal => self.toggle_terminal(),
            _ if on => self.toggle_sidebar(),
            BarButton::Changes => self.show_changes(),
            BarButton::Files if state.sidebar_open => {
                // The source-control list is showing: the tree replaces it.
                state.sidebar_changes = false;
                state.focus_sidebar();
                state.sidebar_selected = 0;
                state.sidebar_top = 0;
                state.rebuild_sidebar();
                state.window.request_redraw();
            }
            BarButton::Files => {
                state.sidebar_changes = false;
                self.toggle_sidebar();
            }
        }
    }

    /// Keyboard navigation while the sidebar is focused. Returns true if the
    /// key was consumed. `Enter` opens the selected row.
    /// Open the file tree's selected entry: a directory opens or closes in
    /// place, a file opens in a tab, which gets the keyboard.
    pub(crate) fn open_sidebar_entry(&mut self) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        let Some(entry) = state.sidebar_entries.get(state.sidebar_selected).cloned() else {
            return false;
        };
        // (A note, such as that no folder is open, opens nothing.)
        if matches!(entry.change, Some(crate::view::sidebar::ChangeRow::Note)) {
            return true;
        }
        if entry.is_dir {
            state.toggle_sidebar_dir(&entry.path);
            state.sidebar_reveal_selected();
        } else {
            state.sidebar_focused = false;
            self.open_file(entry.path);
        }
        true
    }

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
        // In the source-control list Enter acts on the row and Space
        // stages the file (or takes it back).
        if let Some((change, path)) = entry
            .as_ref()
            .and_then(|entry| Some((entry.change?, entry.path.clone())))
        {
            match key_code {
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    self.change_row_picked(change, &path, false);
                    return true;
                }
                KeyCode::Space => {
                    self.change_row_picked(change, &path, true);
                    return true;
                }
                KeyCode::ArrowLeft | KeyCode::ArrowRight => return true,
                _ => {}
            }
        }
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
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
                // On a file it opens it, as Enter does.
                Some(entry) if !entry.is_dir => return self.open_sidebar_entry(),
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
            KeyCode::Enter | KeyCode::NumpadEnter => return self.open_sidebar_entry(),
            // Escape (or clicking back into the doc) returns control to the editor.
            KeyCode::Escape => state.sidebar_focused = false,
            _ => return false,
        }
        state.sidebar_reveal_selected();
        true
    }
}
