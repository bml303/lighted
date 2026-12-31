//! Editing commands on the active document: clipboard, undo/redo, select
//! all, word deletion and layout-based cursor motions.

use glyphon::Cursor;

use crate::app::Application;
use crate::editor::Editor;
use crate::highlight::{Highlighter, bracket_near};
use crate::view::doc::motion_cursor;

impl Application {
    /// Ctrl+A: select the whole document.
    pub(crate) fn select_all(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &mut self.editors[doc];
        editor.select_all();
        state.sync_text_buffer(editor);
        state.window.request_redraw();
    }

    /// The system clipboard, opened lazily. `None` (with a one-line note on
    /// stderr) when the platform clipboard is unavailable.
    pub(crate) fn clipboard(&mut self) -> Option<&mut Clipboard> {
        if self.clipboard.is_none() {
            match Clipboard::new() {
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
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        if let Some(text) = self.editors[doc].selected_texts() {
            self.set_clipboard(text);
        }
    }

    /// Ctrl+X: cut the selection. The text is only removed once it is safely
    /// on the clipboard, so a clipboard failure never loses it.
    pub(crate) fn cut_selection(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let Some(text) = self.editors[doc].selected_texts() else {
            return;
        };
        if !self.set_clipboard(text) {
            return;
        }
        self.editors[doc].for_each_cursor(|editor| {
            editor.cut();
        });
        self.sync_active_after_edit();
    }

    /// Ctrl+V: paste clipboard text at the cursor, replacing any selection.
    pub(crate) fn paste_clipboard(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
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
        self.editors[doc].paste_each(&text);
        self.sync_active_after_edit();
    }

    /// Ctrl+Z: undo the last change in the active document.
    pub(crate) fn undo_active(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        if !self.editors[doc].undo() {
            return;
        }
        self.sync_active_after_undo_redo();
    }

    /// Ctrl+Shift+Z / Ctrl+Y: redo.
    pub(crate) fn redo_active(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        if !self.editors[doc].redo() {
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
        let doc = state.active_doc();
        let editor = &self.editors[doc];
        state.sync_text_buffer(editor);
        state.rebuild_tabs(&self.editors);
        state.update_title(editor);
        state.window.request_redraw();
        self.notify_doc_change();
    }

    /// Ctrl+/: comment the selected lines out, or back in, with the marks
    /// of the document's language.
    pub(crate) fn toggle_comment(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &mut self.editors[doc];
        let marks = editor
            .source
            .as_deref()
            .and_then(crate::language::for_path)
            .and_then(|language| language.comments);
        let Some((open, close)) = marks else {
            self.notify("No comments known for this kind of file".to_string());
            return;
        };
        editor.clear_extras(); // the main cursor's lines
        editor.toggle_comment(open, close);
        self.sync_active_after_edit();
    }

    /// Alt+Up / Alt+Down: move the cursor's line up or down.
    pub(crate) fn move_line(&mut self, delta: i32) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        self.editors[doc].clear_extras(); // one line moves: the main cursor's
        if self.editors[doc].move_line(delta) {
            self.sync_active_after_edit();
        }
    }

    /// Delete from each cursor back to where `motion` takes it: the word
    /// left of it (Ctrl+Backspace, Option+Backspace on a Mac), or the line's
    /// start (Cmd+Backspace).
    pub(crate) fn delete_left_to(&mut self, motion: glyphon::cosmic_text::Motion) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        // The text changes under the shaped buffer from one cursor's turn
        // to the next, so each turn re-syncs it first.
        self.editors[doc].for_each_cursor(|editor| {
            state.sync_text_buffer(editor);
            let buffer = &mut state.views[state.active].text_buffer;
            let from = motion_cursor(buffer, &mut state.font_system, editor.cursor);
            let found = buffer.cursor_motion(&mut state.font_system, from, None, motion);
            if let Some((new_cursor, _)) = found {
                editor.delete_between(new_cursor, editor.cursor);
                editor.anchor = editor.cursor;
            }
        });
        self.sync_active_after_edit();
    }

    /// Alt+Shift+Up / Alt+Shift+Down: one more cursor, on the line above
    /// or below the main one, which it then becomes — so repeating the
    /// key keeps going.
    pub(crate) fn add_cursor_vertically(&mut self, motion: glyphon::cosmic_text::Motion) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &mut self.editors[doc];
        let buffer = &mut state.views[state.active].text_buffer;
        let from = motion_cursor(buffer, &mut state.font_system, editor.cursor);
        let found = buffer.cursor_motion(&mut state.font_system, from, None, motion);
        let Some((new_cursor, _)) = found else {
            return;
        };
        let cursor = Cursor::new(new_cursor.line, new_cursor.index);
        if cursor.line != editor.cursor.line {
            editor.add_cursor(cursor, cursor);
        }
        self.sync_active_after_edit();
    }

    /// Ctrl+D: select the word at the cursor, then its next occurrence
    /// with every further press (see `Editor::select_next_occurrence`).
    pub(crate) fn select_next_occurrence(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        if !self.editors[doc].select_next_occurrence() {
            self.notify("No further occurrence".to_string());
        }
        self.sync_active_after_edit();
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
        let doc = state.active_doc();
        // (Affinity is normalized there: cosmic-text's motions can return
        // cursors with Affinity::After at glyph boundaries; the editor
        // state only cares about (line, index).)
        state.motion(&mut self.editors[doc], motion, extend);
        self.sync_active_after_edit();
    }

    /// Post-edit bookkeeping shared by the keyboard editing actions: refresh
    /// the shaped buffer and the language server, and redraw. (Not the
    /// gutter's change marks: they are the file's, which no edit changes.)
    pub(crate) fn sync_active_after_edit(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &self.editors[doc];
        state.sync_text_buffer(editor);
        state.rebuild_tabs(&self.editors);
        state.update_title(editor);
        state.window.request_redraw();
        self.notify_doc_change();
    }

    /// Go to the bracket that pairs with the one next to the cursor, or,
    /// away from brackets, to the opener of the pair around it. The cursor
    /// lands before an opener and after a closer, outside the pair, so
    /// that going again comes back. With Shift it selects (from before an
    /// opener, the whole pair). Every cursor goes.
    pub(crate) fn goto_bracket(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let extend = state.modifiers.shift_key();
        let doc = state.active_doc();
        let view = &state.views[state.active];
        let editor = &mut self.editors[doc];
        // (The syntax tree may be a keystroke behind the text.)
        if view.preview_code.is_some() || view.revision != editor.revision() {
            return;
        }
        let highlighter = &view.highlighter;
        editor.for_each_cursor(|editor| {
            if let Some((line, index)) = bracket_target(highlighter, editor) {
                editor.set_cursor(line, index, extend);
            }
        });
        state.reveal_cursors(&self.editors[doc]);
        self.sync_active_after_edit();
    }

    /// Select the next larger piece of syntax around the selection (or the
    /// cursor): a word, what is between brackets, the brackets with it, a
    /// call, a statement, a block, a function. Only the main cursor; the
    /// others go. `shrink_selection` goes back the same way.
    pub(crate) fn expand_selection(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let view = &state.views[state.active];
        let editor = &mut self.editors[doc];
        if view.preview_code.is_some() || view.revision != editor.revision() {
            return;
        }
        let (anchor, cursor) = (editor.anchor, editor.cursor);
        let (start, end) = if (anchor.line, anchor.index) <= (cursor.line, cursor.index) {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        let Some((from, to)) = view
            .highlighter
            .larger_syntax((start.line, start.index), (end.line, end.index))
        else {
            return;
        };
        // A selection of its own (not the last one grown) starts anew.
        let ours = Some((editor.id, anchor, cursor));
        if self.expanded_to != ours {
            self.expanded.clear();
        }
        self.expanded.push((anchor, cursor));
        let (from, to) = (Cursor::new(from.0, from.1), Cursor::new(to.0, to.1));
        editor.clear_extras();
        (editor.anchor, editor.cursor) = (from, to);
        self.expanded_to = Some((editor.id, from, to));
        state.reveal_cursors(&self.editors[doc]);
        self.sync_active_after_edit();
    }

    /// Back to the selection `expand_selection` grew the current one from.
    pub(crate) fn shrink_selection(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &mut self.editors[doc];
        if self.expanded_to != Some((editor.id, editor.anchor, editor.cursor)) {
            return;
        }
        let Some((anchor, cursor)) = self.expanded.pop() else {
            return;
        };
        (editor.anchor, editor.cursor) = (anchor, cursor);
        self.expanded_to = Some((editor.id, anchor, cursor));
        self.sync_active_after_edit();
    }
}

/// Where `goto_bracket` takes the main cursor of `editor`.
fn bracket_target(highlighter: &Highlighter, editor: &Editor) -> Option<(usize, usize)> {
    let (line, index) = (editor.cursor.line, editor.cursor.index);
    let text = editor.lines().get(line)?;
    let (to_line, to) = bracket_near(text, index)
        .and_then(|at| highlighter.matching_bracket(line, at))
        .or_else(|| Some(highlighter.enclosing_brackets(line, index)?.0))?;
    let closer = editor.lines()[to_line]
        .as_bytes()
        .get(to)
        .is_some_and(|b| b")]}".contains(b));
    Some((to_line, to + usize::from(closer)))
}

/// The system's clipboard; in tests one of the test's own (see
/// `testkit::Clipboard`), so that a test neither reads nor replaces
/// what the user copied.
#[cfg(not(test))]
pub(crate) type Clipboard = arboard::Clipboard;
#[cfg(test)]
pub(crate) type Clipboard = crate::app::testkit::Clipboard;
