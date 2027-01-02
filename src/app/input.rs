//! Input routing: which part of the UI a key press or mouse click goes to.

use glyphon::Cursor;
use winit::event::ElementState;

use crate::key::KeyPress;
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::app::{Application, DialogKind};
use crate::command::{Chord, Command, Mods};
use crate::editor::Editor;
use crate::view::layout::{
    CLOSE_ZONE, MENU_BAR_HEIGHT, STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT, TabDrag,
};
use crate::view::menu::MENUS;
use crate::view::search::FindJump;
use crate::view::titlebar::WindowButton;

impl Application {
    pub(crate) fn on_key(&mut self, mut key_event: KeyPress) {
        if key_event.state == ElementState::Pressed {
            self.ime_committed = false;
        } else if std::mem::take(&mut self.ime_committed) && acts(&key_event) {
            // An accent followed by a key it does not combine with (^ then
            // Backspace, Enter, an arrow): the Mac commits the accent, then
            // asks for the key's action, which winit drops after a commit.
            // Only the key's release arrives, so it stands in for the press.
            key_event.state = ElementState::Pressed;
        } else {
            return;
        }
        // A signature popup stays while typing goes on in its call: the
        // key, once it reached the document, asks for it anew (see
        // `signature_after_key`). Anything else the key does ends it.
        self.signature_asked = false;
        let held = self.altgr_typed(&key_event);
        self.route_key(key_event);
        if let (Some(held), Some(state)) = (held, self.window_state.as_mut()) {
            state.modifiers = held;
        }
        if !self.signature_asked
            && self
                .window_state
                .as_ref()
                .is_some_and(|s| s.signature_open())
        {
            self.close_hover();
        }
    }

    /// Text the system's input method has finished: an accent with the
    /// letter typed after it (^ then e is ê), or what an input method for
    /// Japanese, say, composed. It goes where a typed character would go.
    /// (The keys that made it never reach `on_key`.)
    pub(crate) fn ime_commit(&mut self, text: &str) {
        if text.is_empty() || text.chars().any(char::is_control) {
            return;
        }
        self.ime_committed = true;
        // The unsaved-changes prompt answers keys, not text.
        if self.prompt.is_some() {
            return;
        }
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.set_preedit(String::new());
        if let Some(palette) = state.palette.as_mut() {
            palette.input.insert(text);
            state.palette_refresh();
            self.ask_project_symbols();
            return;
        }
        if state.terminal.open && state.terminal.focused {
            if let Some(terminal) = self.terminal() {
                let scrolled = terminal.screen().scrollback() > 0;
                terminal.send(text.as_bytes());
                if scrolled {
                    self.refresh_terminal();
                }
            }
            return;
        }
        if state.notice.take().is_some() {
            state.window.request_redraw();
        }
        if state.open_menu.is_some() {
            state.open_menu_at(None);
        }
        let signature = state.signature_open();
        if !signature {
            self.close_hover();
        }
        if self.find_type(text) {
            return;
        }
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        if self.editors[doc].read_only {
            return;
        }
        self.editors[doc].for_each_cursor(|editor| editor.type_text(text));
        state.sync_text_buffer(&self.editors[doc]);
        state.rebuild_tabs(&self.editors);
        state.update_title(&self.editors[doc]);
        state.window.request_redraw();
        self.notify_doc_change();
        self.signature_asked = false;
        self.completion_after_key(None, Some(text));
        self.signature_after_key(None, Some(text));
        if !self.signature_asked
            && self
                .window_state
                .as_ref()
                .is_some_and(|s| s.signature_open())
        {
            self.close_hover();
        }
    }

    /// On Windows, AltGr arrives as Ctrl+Alt: on many layouts it types
    /// `@ # | [ ] { } \ €`. A key pressed with both that types a character
    /// and is not bound in the keymap is typing, so for it the two are let
    /// go of (and the modifiers held returned, to be put back after it).
    /// Elsewhere AltGr is a modifier of its own, and this does nothing.
    fn altgr_typed(&mut self, key_event: &KeyPress) -> Option<winit::keyboard::ModifiersState> {
        use winit::keyboard::ModifiersState;
        if !cfg!(windows) {
            return None;
        }
        let state = self.window_state.as_mut()?;
        let held = state.modifiers;
        let mods = Mods::from_state(held);
        let text = key_event.text.as_deref()?;
        if !(mods.ctrl && mods.alt) || !is_altgr_text(text) {
            return None;
        }
        let bound =
            Chord::from_event(key_event, mods).is_some_and(|c| self.keymap.lookup(&c).is_some());
        if bound {
            return None;
        }
        state.modifiers = held - ModifiersState::CONTROL - ModifiersState::ALT;
        Some(held)
    }

    fn route_key(&mut self, key_event: KeyPress) {
        // The unsaved-changes prompt is modal: it sees every key first.
        if self.prompt_key(&key_event) {
            return;
        }
        // So is the command palette.
        if self.palette_key(&key_event) {
            return;
        }
        // The sidebar and terminal never both own the keyboard. If an old
        // transition left both flags set, the sidebar wins.
        if let Some(state) = self.window_state.as_mut()
            && state.sidebar_open
            && state.sidebar_focused
        {
            state.terminal.focused = false;
        }
        // While the terminal has the keyboard, keys are the shell's.
        if self.terminal_key(&key_event) {
            return;
        }
        let PhysicalKey::Code(key_code) = key_event.physical_key else {
            return;
        };
        let key_code = crate::command::main_key(key_code);
        // Typing ends the hover popup; holding a modifier (on the way to
        // Ctrl+click, say) does not. (A signature is `on_key`'s business.)
        use KeyCode::{AltLeft, AltRight, ControlLeft, ControlRight, ShiftLeft, ShiftRight};
        let signature = self
            .window_state
            .as_ref()
            .is_some_and(|s| s.signature_open());
        if !signature
            && !matches!(
                key_code,
                AltLeft | AltRight | ControlLeft | ControlRight | ShiftLeft | ShiftRight
            )
        {
            self.close_hover();
        }
        // Any key press dismisses a status-bar notice.
        if let Some(state) = self.window_state.as_mut()
            && state.notice.take().is_some()
        {
            state.window.request_redraw();
        }

        // In the file tree, F2 renames the selected entry, and Delete or
        // Backspace (also with Cmd, as in the Finder) deletes it, after
        // asking — before the keymap, where those keys edit the document.
        // On a Mac, as in the Finder, Enter renames too, and Cmd+↓ opens.
        let in_tree = self
            .window_state
            .as_ref()
            .is_some_and(|s| s.sidebar_open && s.sidebar_focused && !s.sidebar_changes);
        if in_tree {
            let mods = self
                .window_state
                .as_ref()
                .map_or(Mods::default(), |s| Mods::from_state(s.modifiers));
            let plain = !(mods.ctrl || mods.alt || mods.shift);
            match key_code {
                KeyCode::F2 if plain && !mods.cmd => {
                    self.rename_file();
                    return;
                }
                KeyCode::Delete | KeyCode::Backspace if plain => {
                    self.delete_file();
                    return;
                }
                KeyCode::Enter | KeyCode::NumpadEnter
                    if cfg!(target_os = "macos") && plain && !mods.cmd =>
                {
                    self.rename_file();
                    return;
                }
                KeyCode::ArrowDown if cfg!(target_os = "macos") && plain && mods.cmd => {
                    self.open_sidebar_entry();
                    return;
                }
                _ => {}
            }
        }

        // A picture or a PDF: the arrows and Page Up/Down scroll it, and
        // + - 0 1 zoom it — before the keymap, where they move the cursor.
        if let Some(state) = self.window_state.as_mut()
            && !(state.sidebar_open && state.sidebar_focused)
        {
            let mods = Mods::from_state(state.modifiers);
            if !(mods.ctrl || mods.cmd || mods.alt) && state.picture_key(&key_event.logical_key) {
                state.window.request_redraw();
                return;
            }
        }

        // Shortcuts: a key press that is bound in the keymap runs its
        // command, whatever has focus. (Bindings use the *logical* key for
        // characters, so they follow the keyboard layout — see `Chord`.)
        let mods = self
            .window_state
            .as_ref()
            .map_or(Mods::default(), |s| Mods::from_state(s.modifiers));
        let (shift, alt) = (mods.shift, mods.alt);
        let chord = Chord::from_event(&key_event, mods);
        if let Some(command) = chord.and_then(|c| self.keymap.lookup(&c)) {
            self.run_command(command);
            return;
        }
        // An unbound Ctrl (or Cmd) combination must not type its letter.
        // (Option on a Mac types characters: Option+7 is | on some layouts.)
        if mods.ctrl || mods.cmd {
            return;
        }

        // Escape closes an open menu before anything else sees the key.
        if key_code == KeyCode::Escape
            && self
                .window_state
                .as_ref()
                .is_some_and(|s| s.open_menu.is_some())
        {
            if let Some(state) = self.window_state.as_mut() {
                state.open_menu_at(None);
            }
            return;
        }

        // The find bar (when open) gets the next look at the key.
        if self.find_key(key_code, key_event.text.as_deref(), shift) {
            return;
        }

        // Sidebar navigation intercepts Up/Down/Enter while it's focused.
        if self.sidebar_key(key_code) {
            return;
        }

        // The completion popup (when open) takes the keys that drive it.
        if self.completion_key(key_code) {
            return;
        }
        // Tab moves through the stops of a snippet, or expands one of
        // the user's; Escape is done with the snippet.
        if key_code == KeyCode::Tab && !alt && self.snippet_tab(shift) {
            return;
        }
        if key_code == KeyCode::Escape {
            self.end_snippet();
        }
        // Escape goes back to a single cursor.
        if key_code == KeyCode::Escape
            && let Some(state) = self.window_state.as_mut()
            && self.editors[state.active_doc()].clear_extras()
        {
            state.window.request_redraw();
            return;
        }

        let text = typed_text(key_event.text.as_deref());
        // In a read-only document (a preview) keys only move the cursor.
        let read_only = self
            .window_state
            .as_ref()
            .is_some_and(|s| self.editors[s.active_doc()].read_only);
        if read_only {
            use KeyCode::*;
            // Escape in a review tab rejects the proposed change.
            if key_code == Escape
                && self.window_state.as_ref().is_some_and(|s| {
                    let diff = self.editors[s.active_doc()].diff.as_ref();
                    diff.is_some_and(|d| d.proposal.is_some())
                })
            {
                self.decide_active_proposal(false);
                return;
            }
            // Tab and Shift+Tab in a diff go to the next and the previous
            // change (in a read-only tab they have nothing else to do).
            if key_code == Tab
                && self.window_state.as_ref().is_some_and(|s| {
                    let mods = s.modifiers;
                    self.editors[s.active_doc()].diff.is_some()
                        && !(mods.control_key() || mods.alt_key() || mods.super_key())
                })
            {
                let back = self
                    .window_state
                    .as_ref()
                    .is_some_and(|s| s.modifiers.shift_key());
                self.step_change(!back);
                return;
            }
            // Enter in a diff goes to that line of the file; in a review
            // tab it would leave the proposal, so it says how to decide.
            if matches!(key_code, Enter | NumpadEnter) {
                if let Some(line) = self.proposal_status_line() {
                    self.notify(line);
                    return;
                }
                if self.diff_goto_file() {
                    return;
                }
            }
            let moves = matches!(
                key_code,
                ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End | PageUp | PageDown
            );
            if !moves {
                return;
            }
        }
        let text = text.filter(|_| !read_only);
        // Typing goes to the document also while the file tree has the
        // keyboard (a click on a file opens it and leaves it with the
        // tree, for the arrows). It takes the keyboard with it: the next
        // Backspace is then to take back what was typed. It asked to
        // delete the file instead, a question that Enter answers.
        if let Some(state) = self.window_state.as_mut()
            && typing_leaves_the_tree(state.sidebar_open && state.sidebar_focused, text.as_deref())
        {
            state.sidebar_focused = false;
            state.window.request_redraw();
        }
        let typed = text.clone();
        let changed = {
            let Some(state) = self.window_state.as_mut() else {
                return;
            };
            let doc = state.active_doc();
            state.handle_key(&mut self.editors[doc], key_code, text, state.modifiers)
        };
        if changed {
            let Some(state) = self.window_state.as_mut() else {
                return;
            };
            let doc = state.active_doc();
            state.sync_text_buffer(&self.editors[doc]);
            // The dirty dot in the tab label may have appeared/disappeared.
            state.rebuild_tabs(&self.editors);
            state.update_title(&self.editors[doc]);
            state.window.request_redraw();
            // Tell the language server about the edit.
            self.notify_doc_change();
        }
        // Then see whether the key calls for completions (the server must
        // know the new text first).
        self.completion_after_key(Some(key_code), typed.as_deref());
        // And whether it is typed among the arguments of a call.
        self.signature_after_key(Some(key_code), typed.as_deref());
    }

    /// A press on one of the window's buttons in lighted's own title bar.
    fn press_window_button(&mut self, button: WindowButton) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        match button {
            WindowButton::Minimize => state.window.set_minimized(true),
            WindowButton::Maximize => state.window.set_maximized(!state.window.is_maximized()),
            // The same guard as File > Quit.
            WindowButton::Close => self.request_quit(),
        }
    }

    pub(crate) fn on_click(&mut self, mx: f32, my: f32, clicks: u16) {
        self.tab_drag = None;
        self.clear_tab_drag_preview();
        // A missing language server's notice: copy its install command.
        // (Before the click dismisses the notice.)
        if let Some(command) = self.window_state.as_ref().and_then(|s| {
            s.on_status_message(mx, my)
                .then(|| s.notice_copies().map(str::to_string))
                .flatten()
        }) {
            if self.set_clipboard(command.clone()) {
                self.notify(format!("Copied: {command}"));
            }
            return;
        }
        // A click answers the unsaved-changes prompt with "cancel" and
        // dismisses any status-bar notice, then acts as a normal click.
        self.end_prompt();
        self.close_hover();
        // The command palette takes the click while it is open.
        if self.palette_click(mx, my) {
            return;
        }
        // A click on the completion popup inserts that entry; a click
        // anywhere else closes it and counts as a normal click.
        if self.completion_click(mx, my) {
            return;
        }
        // 0. An open dropdown menu? Decide: item click, menu-bar click
        //    (toggle/switch), or dismiss.
        if self
            .window_state
            .as_ref()
            .is_some_and(|s| s.open_menu.is_some())
        {
            // Clicked a dropdown item?
            let clicked = self.window_state.as_ref().and_then(|s| {
                let mi = s.open_menu?;
                let (_, items) = s.dropdown_geometry();
                let row = items.iter().position(|(ix, iy, iw, ih)| {
                    mx >= *ix && mx < ix + iw && my >= *iy && my < iy + ih
                })?;
                Some((mi, row))
            });
            if let Some((mi, row)) = clicked {
                let command = MENUS[mi].items[row];
                if let Some(s) = self.window_state.as_mut() {
                    s.open_menu_at(None); // close the menu
                }
                self.run_command(command);
                return;
            }
            // Menu-bar clicks fall through to the toggle/switch below; clicks
            // anywhere else dismiss the menu and are consumed.
            if my > MENU_BAR_HEIGHT {
                if let Some(s) = self.window_state.as_mut() {
                    s.open_menu_at(None);
                }
                return;
            }
        }

        // 1. Menu bar? Open (or toggle) the clicked title's dropdown.
        if my <= MENU_BAR_HEIGHT {
            // With lighted's own title bar, the window's buttons are in it…
            let button = self
                .window_state
                .as_ref()
                .and_then(|s| s.window_button_at(mx, my));
            if let Some(button) = button {
                if let Some(s) = self.window_state.as_mut() {
                    s.open_menu_at(None);
                }
                self.press_window_button(button);
                return;
            }
            if let Some(state) = self.window_state.as_mut() {
                // …and its empty part moves the window, or maximizes it
                // with a double click (unless the press closes a menu).
                if state.open_menu.is_none() && state.on_title_bar(mx, my) {
                    if clicks == 2 {
                        state.window.set_maximized(!state.window.is_maximized());
                    } else {
                        let _ = state.window.drag_window();
                    }
                    return;
                }
                let idx = state
                    .menu_hit_rects
                    .iter()
                    .find(|t| mx >= t.x && mx < t.x + t.w)
                    .map(|t| t.index);
                state.open_menu_at(idx); // None (no title hit) closes the menu
            }
            return;
        }

        // A click on a tab gives the keyboard back to the documents.
        if my <= TOP_BAR_HEIGHT
            && let Some(s) = self.window_state.as_mut()
        {
            s.terminal.focused = false;
        }

        // 2. Tab bar? (sits below the menu bar)
        if my <= TOP_BAR_HEIGHT {
            let hit = self.window_state.as_ref().and_then(|s| {
                s.tab_hit_rects
                    .iter()
                    .find(|t| mx >= t.x && mx < t.x + t.w)
                    // (The end of a tab that is cut off is not where its
                    // × is: a click there shows the tab, and closed it.)
                    .map(|t| (t.index, !t.cut && mx >= t.x + t.w - CLOSE_ZONE))
            });
            if let Some((idx, in_close_zone)) = hit {
                if let Some(s) = self.window_state.as_mut() {
                    s.sidebar_focused = false;
                }
                if in_close_zone {
                    self.close_tab_at(idx);
                } else {
                    self.activate_tab(idx);
                    self.tab_drag = Some(TabDrag::Editor {
                        view: idx,
                        start: (mx, my),
                    });
                    // A double click on a preliminary tab keeps it.
                    if clicks >= 2 {
                        self.keep_active_tab();
                    }
                }
            }
            return;
        }

        // A button in the status bar: show or hide what it is for.
        if let Some(button) = self.window_state.as_ref().and_then(|s| s.button_at(mx, my)) {
            self.press_bar_button(button);
            return;
        }

        // The status line while an agent's question waits: answer it.
        if self.question_status_line().is_some()
            && self.window_state.as_ref().is_some_and(|s| {
                my >= s.height() - STATUS_BAR_HEIGHT
                    && mx >= s.status_text_left()
                    && mx < s.status_right()
            })
        {
            self.open_question();
            return;
        }

        // The branch name in the status bar: switch branches.
        if self
            .window_state
            .as_ref()
            .is_some_and(|s| s.on_branch(mx, my))
        {
            self.branch_prompt();
            return;
        }

        // The terminal panel: a press on its top edge starts resizing it,
        // a click inside gives it the keyboard.
        if let Some(s) = self.window_state.as_mut()
            && s.on_terminal_edge(mx, my)
        {
            s.terminal.resizing = true;
            return;
        }
        if self.click_terminal_tabs(mx, my) {
            return;
        }
        if let Some(s) = self.window_state.as_mut() {
            let inside = s.in_terminal(mx, my);
            if s.terminal.focused != inside {
                s.terminal.focused = inside;
                s.window.request_redraw();
            }
            if inside {
                s.sidebar_focused = false;
                let cell = s.terminal_cell_at(mx, my);
                self.terminal_press(cell, clicks);
                return;
            }
        }

        // 3. Sidebar (when open). A press on its right edge starts
        //    resizing it; a row click opens a file, or opens/closes a
        //    directory in the tree; anywhere else in it just focuses it.
        if let Some(s) = self.window_state.as_mut()
            && s.on_sidebar_edge(mx, my)
        {
            s.sidebar_resizing = true;
            return;
        }
        let in_sidebar = self
            .window_state
            .as_ref()
            .is_some_and(|s| s.sidebar_open && mx < s.sidebar_width && my >= TOP_BAR_HEIGHT);
        let sidebar_click = self
            .window_state
            .as_ref()
            .filter(|_| in_sidebar)
            .and_then(|s| Some((s.sidebar_row_at(my)?, s)))
            .map(|(row, s)| (row, s.sidebar_entries[row].clone()));
        if in_sidebar && sidebar_click.is_none() {
            if let Some(s) = self.window_state.as_mut() {
                s.focus_sidebar();
                s.window.request_redraw();
            }
            return;
        }
        if let Some((row, entry)) = sidebar_click {
            if let Some(s) = self.window_state.as_mut() {
                s.focus_sidebar();
                s.sidebar_selected = row;
                s.window.request_redraw();
            }
            // A row of the source-control list: a click acts on it, a
            // double click stages the file (or takes it back).
            if let Some(change) = entry.change {
                self.change_row_picked(change, &entry.path, clicks >= 2);
                return;
            }
            if entry.is_dir {
                if let Some(s) = self.window_state.as_mut() {
                    s.toggle_sidebar_dir(&entry.path);
                }
            } else {
                // One click looks at the file, in a preliminary tab; a
                // double click opens it to stay.
                if clicks == 1 {
                    self.open_file_transient(entry.path);
                } else {
                    self.open_file(entry.path);
                }
                if let Some(s) = self.window_state.as_mut() {
                    s.window.request_redraw();
                }
            }
            return;
        }

        // 4. Document area. A click in a pane that is not focused focuses
        //    it first, then counts as a click in its document.
        let other_pane = self.window_state.as_ref().and_then(|s| {
            let doc = s.panes.list[s.pane_at(mx, my)?].current;
            (doc != s.active).then_some(doc)
        });
        if let Some(doc) = other_pane {
            self.activate_tab(doc);
        }
        //    Position the cursor via cosmic-text hit-testing. Double-click
        //    selects the word; triple-click selects the line.
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.sidebar_focused = false;
        // Clicking into the document hands typing back to it; the find bar
        // stays open (Ctrl+F re-focuses it, Esc closes it).
        if let Some(find) = state.find.as_mut() {
            find.focused = false;
        }
        let shift = state.modifiers.shift_key();
        // Alt+click adds a cursor; any other click leaves just one.
        let add = clicks == 1 && state.modifiers.alt_key() && !shift;
        if !add {
            self.editors[state.active_doc()].clear_extras();
        }
        // Ctrl+click (Cmd+click on a Mac) goes to the definition of what
        // was clicked.
        let follow_key = if cfg!(target_os = "macos") {
            state.modifiers.super_key()
        } else {
            state.modifiers.control_key()
        };
        let follow = clicks == 1 && follow_key && !shift;
        // A single press starts a drag selection; it ends on button release.
        // (Double/triple clicks select a word/line and don't drag, so mouse
        // jitter can't shrink that selection.)
        state.selecting = clicks == 1 && !follow;
        // A click on a line stuck at the top goes to it.
        if let Some(line) = state.sticky_line_at(state.active, mx, my) {
            state.selecting = false;
            self.remember_place();
            self.select_in_active(line, 0, 0);
            return;
        }
        // A click on the dots that stand for folded lines brings them back,
        // as does one on the marked line numbers around them.
        if let Some(header) = state
            .fold_mark_at(state.active, mx, my)
            .or_else(|| state.fold_number_at(state.active, mx, my))
        {
            state.selecting = false;
            let editor = &self.editors[state.active_doc()];
            state.unfold_header(state.active, header, editor);
            return;
        }
        let (ox, oy) = state.text_origin();
        if let Some(hit) = state.views[state.active].text_buffer.hit(mx - ox, my - oy) {
            // Drop the hit's affinity: it must not leak into editor state.
            let cursor = Cursor::new(hit.line, hit.index);
            let editor = &mut self.editors[state.active_doc()];

            match clicks {
                2 => {
                    // Double-click: select the word under the cursor.
                    select_word(editor, cursor);
                }
                3 => {
                    // Triple-click: select the entire line.
                    editor.anchor = Cursor::new(cursor.line, 0);
                    let line_len = editor.lines()[cursor.line].len();
                    editor.cursor = Cursor::new(cursor.line, line_len);
                }
                _ if add => editor.add_cursor(cursor, cursor),
                _ => {
                    // Single click: position the cursor. Shift+click keeps
                    // the anchor, extending the selection to the click.
                    editor.cursor = cursor;
                    if !shift {
                        editor.anchor = cursor;
                    }
                }
            }

            state.sync_cursor(editor);
            // Keep the cursor in view after a click (only scrolls if needed).
            let cursor = Cursor::new(state.cursor_line, state.cursor_index);
            state.views[state.active].text_buffer.shape_until_cursor(
                &mut state.font_system,
                cursor,
                false,
            );
        }
        state.window.request_redraw();
        if follow {
            self.goto_definition();
        }
    }

    /// Run a menu action (shared by dropdown clicks and Ctrl+Q).
    /// Alt+Z: long lines wrap, or run on to the right.
    /// Fold the block the cursor is in, or (`close` false) open the fold
    /// of its line — or do so for `all` there are.
    fn fold(&mut self, close: bool, all: bool) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let editor = &mut self.editors[state.active_doc()];
        let done = match (close, all) {
            (true, false) => state.fold_at_cursor(editor),
            (true, true) => state.fold_all(editor),
            (false, false) => state.unfold_at_cursor(editor),
            (false, true) => state.unfold_all(editor),
        };
        if done {
            // Keep the cursor on screen in the new layout.
            state.sync_text_buffer(editor);
            state.window.request_redraw();
        } else {
            self.notify(
                match (close, all) {
                    (true, _) => "Nothing to fold here",
                    (false, false) => "No fold on this line",
                    (false, true) => "Nothing is folded",
                }
                .to_string(),
            );
        }
    }

    fn toggle_word_wrap(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        state.set_word_wrap(!state.word_wrap);
        // Keep the cursor on screen in the new layout.
        let cursor = self.editors[state.active_doc()].cursor;
        state.views[state.active].text_buffer.shape_until_cursor(
            &mut state.font_system,
            cursor,
            false,
        );
        let on = if state.word_wrap { "on" } else { "off" };
        self.notify(format!("Word wrap {on}"));
        self.save_settings();
    }

    /// Zoom the whole window in or out by `delta` steps, or back to 100%
    /// for `None`, and say what the zoom is now.
    fn zoom(&mut self, delta: Option<f32>) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        match delta {
            Some(d) => state.zoom_by(d),
            None => state.zoom_reset(),
        }
        // Keep the cursor on screen at the new size.
        let active = state.active;
        let doc = state.active_doc();
        let cursor = self.editors[doc].cursor;
        state.views[active]
            .text_buffer
            .shape_until_cursor(&mut state.font_system, cursor, false);
        let percent = (state.ui_scale * 100.0).round();
        self.notify(format!("Zoom {percent}%"));
        self.save_settings();
    }

    /// Run a command — the single entry point for everything the menu bar
    /// and the keymap can trigger.
    pub(crate) fn run_command(&mut self, command: Command) {
        #[cfg(feature = "self-test")]
        crate::app::selftest::note_command(command);
        use glyphon::cosmic_text::Motion;
        // Whatever the command does, the completion popup's moment is over
        // (unless the command is the one that asks for it).
        if command != Command::Complete {
            self.close_completion();
        }
        // With the file tree focused, a file clipboard is pasted there.
        // This is before the read-only document guard: copying files does
        // not edit the preview. With no files, Paste falls through to the
        // document (or the find field) as before. Menus use this same entry
        // point, so macOS Cmd+V and the Paste menu item behave alike.
        if command == Command::Paste && self.paste_into_tree() {
            return;
        }
        // A preview is read-only and is no file: nothing that edits or
        // saves applies to it.
        // (A document shown broken up can be formatted: see
        // `Editor::broken`.)
        let active = self
            .window_state
            .as_ref()
            .map(|s| &self.editors[s.active_doc()]);
        let read_only = active.is_some_and(|editor| editor.read_only);
        let broken = active.is_some_and(|editor| editor.broken.is_some());
        if read_only
            && !(broken && command == Command::FormatDocument)
            && matches!(
                command,
                Command::Save
                    | Command::SaveAs
                    | Command::Undo
                    | Command::Redo
                    | Command::Cut
                    | Command::Paste
                    | Command::Replace
                    | Command::ReplaceAll
                    | Command::Complete
                    | Command::RenameSymbol
                    | Command::FormatDocument
                    | Command::FormatSelection
                    | Command::CodeActions
                    | Command::DeleteWordLeft
                    | Command::DeleteToLineStart
                    | Command::ToggleComment
                    | Command::MoveLineUp
                    | Command::MoveLineDown
            )
        {
            return;
        }
        let find_focused = self
            .window_state
            .as_ref()
            .and_then(|s| s.find.as_ref())
            .is_some_and(|f| f.focused);
        match command {
            Command::NewTab => self.new_tab(),
            Command::NewWindow => self.new_window(),
            Command::CloseTab => self.close_tab(),
            Command::NextTab => self.cycle_tab(1),
            Command::PrevTab => self.cycle_tab(-1),
            Command::SelectTab(number) => self.select_tab(number),
            Command::TogglePreview => self.toggle_preview(),
            Command::SplitRight => self.split_right(),
            Command::FocusNextPane => self.focus_pane(1),
            Command::FocusPrevPane => self.focus_pane(-1),
            Command::MoveTabRight => self.move_tab_to_pane(1),
            Command::MoveTabLeft => self.move_tab_to_pane(-1),
            Command::OpenFile => self.request_dialog(DialogKind::OpenFile),
            Command::OpenFolder => self.request_dialog(DialogKind::OpenFolder),
            Command::OpenRecentFolder => {
                self.open_recent_folder();
            }
            Command::NewFile => self.new_file(false),
            Command::NewFolder => self.new_file(true),
            Command::RenameFile => self.rename_file(),
            Command::DeleteFile => self.delete_file(),
            Command::Save => self.save_active(),
            Command::SaveAs => self.request_dialog(DialogKind::SaveAs),
            Command::SaveAll => self.save_all(),
            Command::Quit => self.request_quit(),
            Command::Undo => self.undo_active(),
            Command::Redo => self.redo_active(),
            Command::Cut => self.cut_selection(),
            Command::Copy => self.copy_selection(),
            // While the find bar has focus, paste goes into its field.
            Command::Paste if find_focused => self.paste_into_find(),
            Command::Paste => self.paste_clipboard(),
            Command::SelectAll => self.select_all(),
            Command::ExpandSelection => self.expand_selection(),
            Command::ShrinkSelection => self.shrink_selection(),
            Command::Find => self.open_find(false),
            Command::Replace => self.open_find(true),
            Command::FindNext => self.find_step(FindJump::Next),
            Command::FindPrev => self.find_step(FindJump::Prev),
            Command::ReplaceAll if find_focused => self.replace_all(),
            Command::ReplaceAll => {}
            Command::ToggleSidebar => self.toggle_sidebar(),
            Command::ToggleWordWrap => self.toggle_word_wrap(),
            Command::ToggleTerminal => self.toggle_terminal(),
            Command::ShowPalette => self.toggle_palette(),
            Command::FindFile => self.toggle_file_finder(),
            Command::FindInFiles => self.toggle_project_search(),
            Command::Complete => self.request_completion(None),
            Command::ShowHover => self.hover_at_cursor(),
            Command::GotoDefinition => self.goto_definition(),
            Command::GoBack => self.go_back(),
            Command::GotoBracket => self.goto_bracket(),
            Command::GotoSymbol => self.toggle_symbols(false),
            Command::GotoProjectSymbol => self.toggle_symbols(true),
            Command::FindReferences => self.find_references(),
            Command::RenameSymbol => self.rename_symbol(),
            Command::FormatDocument => self.format_active(true),
            Command::FormatSelection => self.format_selection(),
            Command::CodeActions => self.code_actions(),
            Command::SignatureHelp => self.request_signature(true),
            Command::OpenKeymap => self.open_keymap_file(),
            Command::OpenSettings => self.open_settings_file(),
            Command::OpenProjectSettings => self.open_project_settings_file(),
            Command::OpenSnippets => self.open_snippets_file(),
            Command::GetLanguagePack => self.offer_language_packs(),
            Command::RunTask => self.show_tasks(),
            Command::ZoomIn => self.zoom(Some(1.0)),
            Command::ZoomOut => self.zoom(Some(-1.0)),
            Command::ZoomReset => self.zoom(None),
            Command::DeleteWordLeft => self.delete_left_to(Motion::LeftWord),
            Command::DeleteToLineStart => self.delete_left_to(Motion::Home),
            Command::LineStart => self.layout_motion(Motion::Home),
            Command::LineEnd => self.layout_motion(Motion::End),
            // Word / document motions need the text layout: they run
            // through the shaped buffer.
            Command::WordLeft => self.layout_motion(Motion::LeftWord),
            Command::WordRight => self.layout_motion(Motion::RightWord),
            Command::DocumentStart => self.layout_motion(Motion::BufferStart),
            Command::DocumentEnd => self.layout_motion(Motion::BufferEnd),
            Command::ToggleComment => self.toggle_comment(),
            Command::MoveLineUp => self.move_line(-1),
            Command::MoveLineDown => self.move_line(1),
            Command::AddCursorAbove => self.add_cursor_vertically(Motion::Up),
            Command::AddCursorBelow => self.add_cursor_vertically(Motion::Down),
            Command::SelectNextOccurrence => self.select_next_occurrence(),
            Command::ShowDiff => self.show_diff_of_active(),
            Command::ShowChanges => self.show_changes(),
            Command::StageFile => self.stage_active(),
            Command::StageAll => self.stage_all(),
            Command::Commit => self.commit_prompt(),
            Command::SwitchBranch => self.branch_prompt(),
            Command::ShowProblems => self.toggle_problems(),
            Command::NextProblem => self.step_problem(true),
            Command::PrevProblem => self.step_problem(false),
            Command::Fold => self.fold(true, false),
            Command::Unfold => self.fold(false, false),
            Command::FoldAll => self.fold(true, true),
            Command::UnfoldAll => self.fold(false, true),
            Command::NextChange => self.step_change(true),
            Command::PrevChange => self.step_change(false),
            Command::RevertChange => self.revert_change(),
            Command::BlameLine => self.blame_line(),
            Command::AcceptChange => self.decide_active_proposal(true),
            Command::RejectChange => self.decide_active_proposal(false),
            Command::RejectChangeWithReason => self.reject_with_reason_prompt(),
            Command::AnswerAgent => self.open_question(),
            Command::SendToAgent => self.send_to_agent_prompt(),
            Command::NewTerminal => self.new_terminal(),
            Command::NextTerminal => self.cycle_terminal(1),
            Command::PrevTerminal => self.cycle_terminal(-1),
            Command::SelectTerminal(number) => self.select_terminal_tab(number),
        }
    }
}

/// Select the word under `pos` (double-click behavior). A "word" is a run of
/// alphanumeric characters or underscores; if `pos` isn't on a word, the
/// selection collapses to `pos`.
pub(crate) fn select_word(editor: &mut Editor, pos: Cursor) {
    let line = &editor.lines()[pos.line];
    let bytes = line.as_bytes();
    let is_word_char = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    if pos.index >= bytes.len() || !is_word_char(bytes[pos.index]) {
        // Not on a word: fall back to a collapsed cursor.
        editor.cursor = pos;
        editor.anchor = pos;
        return;
    }

    let mut start = pos.index;
    while start > 0 && is_word_char(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = pos.index + 1;
    while end < bytes.len() && is_word_char(bytes[end]) {
        end += 1;
    }

    editor.anchor = Cursor::new(pos.line, start);
    editor.cursor = Cursor::new(pos.line, end);
}

/// Whether `text`, typed with Ctrl+Alt held, is a character AltGr typed:
/// something printable. (Ctrl alone gives control characters, and Ctrl+Alt
/// with a key the layout puts nothing on AltGr gives no text at all.)
fn is_altgr_text(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

/// What a key press types into a document: its text, unless that is a
/// control character. (winit gives Escape the text "\x1b" and Enter
/// "\r", Backspace "\x08": keys that act, and type nothing.)
/// Does typing `text` into the document take the keyboard from the file
/// tree, which has it if `in_tree`?
fn typing_leaves_the_tree(in_tree: bool, text: Option<&str>) -> bool {
    in_tree && text.is_some_and(|text| !text.is_empty())
}

fn typed_text(text: Option<&str>) -> Option<String> {
    text.filter(|text| !text.chars().any(char::is_control))
        .map(str::to_string)
}

/// Whether a key does something rather than type: Backspace, Enter, an
/// arrow and the like, but not Space or a modifier.
fn acts(key_event: &KeyPress) -> bool {
    use winit::keyboard::{Key, NamedKey};
    match &key_event.logical_key {
        Key::Named(NamedKey::Space) => false,
        Key::Named(key) => !matches!(
            key,
            NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::CapsLock
                | NamedKey::Fn
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_that_act_type_nothing() {
        // Escape with nothing to close, and the numpad's Enter, were typed
        // into the document as the control characters winit names them by.
        assert_eq!(typed_text(Some("\u{1b}")), None);
        assert_eq!(typed_text(Some("\r")), None);
        assert_eq!(typed_text(Some("\u{8}")), None);
        assert_eq!(typed_text(None), None);
        // What is typed takes the keyboard from the file tree; a key
        // that types nothing (an arrow, in the tree) leaves it there.
        assert!(typing_leaves_the_tree(true, Some("a")));
        assert!(!typing_leaves_the_tree(true, None));
        assert!(!typing_leaves_the_tree(
            true,
            typed_text(Some("\u{8}")).as_deref()
        ));
        assert!(!typing_leaves_the_tree(false, Some("a")));
        for typed in ["a", " ", "é", "{", "漢"] {
            assert_eq!(typed_text(Some(typed)).as_deref(), Some(typed));
        }
    }

    #[test]
    fn altgr_types_printable_characters_only() {
        for typed in ["@", "#", "|", "{", "€", "\\"] {
            assert!(is_altgr_text(typed), "{typed}");
        }
        // Ctrl+A, Ctrl+[ (Escape), and no text at all.
        assert!(!is_altgr_text("\u{1}"));
        assert!(!is_altgr_text("\u{1b}"));
        assert!(!is_altgr_text(""));
    }
}
