//! Editing commands on the active document: clipboard, undo/redo, select
//! all, word deletion and layout-based cursor motions.

use glyphon::Cursor;

use crate::app::Application;

impl Application {
    /// Ctrl+A: select the whole document.
    pub(crate) fn select_all(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &mut self.editors[active];
        editor.select_all();
        state.sync_text_buffer(editor);
        state.update_gutter(editor);
        state.window.request_redraw();
    }

    /// The system clipboard, opened lazily. `None` (with a one-line note on
    /// stderr) when the platform clipboard is unavailable.
    pub(crate) fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(c) => self.clipboard = Some(c),
                Err(err) => eprintln!("lighted: clipboard unavailable: {err}"),
            }
        }
        self.clipboard.as_mut()
    }

    /// Put `text` on the system clipboard. Returns false if that failed.
    pub(crate) fn set_clipboard(&mut self, text: String) -> bool {
        let Some(clipboard) = self.clipboard() else {
            return false;
        };
        match clipboard.set_text(text) {
            Ok(()) => true,
            Err(err) => {
                eprintln!("lighted: copy failed: {err}");
                false
            }
        }
    }

    /// Ctrl+C: copy the selection. (No selection: nothing happens.)
    pub(crate) fn copy_selection(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        if let Some(text) = self.editors[active].selected_text() {
            self.set_clipboard(text);
        }
    }

    /// Ctrl+X: cut the selection. The text is only removed once it is safely
    /// on the clipboard, so a clipboard failure never loses it.
    pub(crate) fn cut_selection(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        let Some(text) = self.editors[active].selected_text() else {
            return;
        };
        if !self.set_clipboard(text) {
            return;
        }
        self.editors[active].cut();
        self.sync_active_after_edit();
    }

    /// Ctrl+V: paste clipboard text at the cursor, replacing any selection.
    pub(crate) fn paste_clipboard(&mut self) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        // An empty or non-text clipboard is an error in arboard; either way
        // there is nothing to paste.
        let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.editors[active].paste(&text);
        self.sync_active_after_edit();
    }

    /// Ctrl+Z: undo the last change in the active document.
    pub(crate) fn undo_active(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        if !self.editors[active].undo() {
            return;
        }
        self.sync_active_after_undo_redo();
    }

    /// Ctrl+Shift+Z / Ctrl+Y: redo.
    pub(crate) fn redo_active(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        if !self.editors[active].redo() {
            return;
        }
        self.sync_active_after_undo_redo();
    }

    /// Bookkeeping after undo/redo: the document text changed wholesale, so
    /// re-sync the shaped buffer, tabs, gutter, title and the language server.
    pub(crate) fn sync_active_after_undo_redo(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &self.editors[active];
        state.sync_text_buffer(editor);
        state.rebuild_tabs(&self.editors);
        state.update_gutter(editor);
        state.update_title(editor);
        state.window.request_redraw();
        self.notify_doc_change();
    }

    /// Alt+Up / Alt+Down: move the cursor's line up or down.
    pub(crate) fn move_line(&mut self, delta: i32) {
        let Some(active) = self.window_state.as_ref().map(|s| s.active) else {
            return;
        };
        if self.editors[active].move_line(delta) {
            self.sync_active_after_edit();
        }
    }

    /// Ctrl+Backspace: delete the word left of the cursor (VSCode binding).
    pub(crate) fn delete_word_left(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let extend = state.modifiers.shift_key();
        let active = state.active;
        let cursor = self.editors[active].cursor;
        let (new_cursor, _) = match state.views[state.active].text_buffer.cursor_motion(
            &mut state.font_system,
            cursor,
            None,
            glyphon::cosmic_text::Motion::LeftWord,
        ) {
            Some(pair) => pair,
            None => return,
        };
        let editor = &mut self.editors[active];
        editor.delete_between(new_cursor, editor.cursor);
        editor.anchor = editor.cursor;
        self.sync_active_after_edit();
        let _ = extend; // extend unused: the deletion collapses anyway
    }

    /// Ctrl+Left / Ctrl+Right / Ctrl+Home / Ctrl+End: word and document
    /// motions. These need the shaped buffer, so they go through
    /// `cursor_motion` like the plain arrow keys — but with Shift held they
    /// extend the selection instead of collapsing it.
    pub(crate) fn layout_motion(&mut self, motion: glyphon::cosmic_text::Motion) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let extend = state.modifiers.shift_key();
        let active = state.active;
        let cursor = self.editors[active].cursor;
        let (new_cursor, _) = match state.views[state.active].text_buffer.cursor_motion(
            &mut state.font_system,
            cursor,
            None,
            motion,
        ) {
            Some(pair) => pair,
            None => return,
        };
        let editor = &mut self.editors[active];
        // Normalize affinity: cosmic-text's motions can return cursors with
        // Affinity::After at glyph boundaries; the editor state only cares
        // about (line, index), and mixing affinities would make the anchor
        // and cursor compare unequal at identical positions.
        editor.cursor = Cursor::new(new_cursor.line, new_cursor.index);
        if !extend {
            editor.anchor = editor.cursor;
        }
        self.sync_active_after_edit();
    }

    /// Post-edit bookkeeping shared by the keyboard editing actions: refresh
    /// the shaped buffer, gutter and the language server, and redraw.
    pub(crate) fn sync_active_after_edit(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let active = state.active;
        let editor = &self.editors[active];
        state.sync_text_buffer(editor);
        state.rebuild_tabs(&self.editors);
        state.update_gutter(editor);
        state.update_title(editor);
        state.window.request_redraw();
        self.notify_doc_change();
    }
}
