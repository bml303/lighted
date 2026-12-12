//! Find and replace: opening the find bar, its key handling, and the
//! replace commands.

use winit::keyboard::KeyCode;

use crate::app::Application;
use crate::view::search::{FindJump, FindState};

impl Application {
    /// Ctrl+F / Ctrl+H: open (or re-focus) the find bar, with a replace
    /// field for Ctrl+H. A single-line selection becomes the query, like
    /// VSCode.
    pub(crate) fn open_find(&mut self, with_replace: bool) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &mut self.editors[doc];
        let seed = editor.selected_text().filter(|t| !t.contains('\n'));
        let find = state.find.get_or_insert(FindState {
            query: String::new(),
            matches: Vec::new(),
            focused: true,
            replace: None,
            in_replace: false,
        });
        find.focused = true;
        find.in_replace = false;
        if with_replace && find.replace.is_none() {
            find.replace = Some(String::new());
        }
        if let Some(seed) = seed {
            find.query = seed;
        }
        state.sidebar_focused = false;
        state.find_refresh(editor);
        state.find_jump(editor, FindJump::Here);
        state.window.request_redraw();
    }

    /// Find Next / Find Previous (F3 / Shift+F3): step through the matches
    /// whenever the find bar is open, focused or not.
    pub(crate) fn find_step(&mut self, jump: FindJump) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if state.find.is_none() {
            return;
        }
        let doc = state.active_doc();
        state.find_jump(&mut self.editors[doc], jump);
        state.window.request_redraw();
    }

    /// Keys for the find bar. Returns true when the key was consumed.
    /// While the bar is focused it takes all typing; Escape closes it
    /// whenever it is open.
    pub(crate) fn find_key(&mut self, key_code: KeyCode, text: Option<&str>, shift: bool) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        let doc = state.active_doc();
        let Some(find) = state.find.as_mut() else {
            return false;
        };
        let editor = &mut self.editors[doc];
        let step = if shift {
            FindJump::Prev
        } else {
            FindJump::Next
        };
        match key_code {
            KeyCode::Escape => state.find = None,
            _ if !find.focused => return false,
            KeyCode::Enter | KeyCode::NumpadEnter if find.in_replace => {
                self.replace_current();
                return true;
            }
            KeyCode::Enter | KeyCode::NumpadEnter => state.find_jump(editor, step),
            // Tab moves between the query and the replace field.
            KeyCode::Tab if find.replace.is_some() => find.in_replace = !find.in_replace,
            KeyCode::Backspace if find.in_replace => {
                if let Some(r) = find.replace.as_mut() {
                    r.pop();
                }
            }
            KeyCode::Backspace => {
                find.query.pop();
                state.find_refresh(editor);
                state.find_jump(editor, FindJump::Here);
            }
            // Other named keys (arrows, Delete, Tab, …) do nothing here; on
            // X11 some of them carry junk `text`, so they must not be typed.
            KeyCode::Delete
            | KeyCode::Tab
            | KeyCode::ArrowLeft
            | KeyCode::ArrowRight
            | KeyCode::ArrowUp
            | KeyCode::ArrowDown
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown => {}
            _ => {
                if let Some(t) = text {
                    return self.find_type(t);
                }
            }
        }
        state.window.request_redraw();
        true
    }

    /// Text typed into the find bar, if it has the keyboard: into the
    /// replace field or the query, which then finds anew.
    pub(crate) fn find_type(&mut self, text: &str) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        let doc = state.active_doc();
        let Some(find) = state.find.as_mut().filter(|f| f.focused) else {
            return false;
        };
        if !text.chars().any(char::is_control) {
            let editor = &mut self.editors[doc];
            match find.replace.as_mut().filter(|_| find.in_replace) {
                Some(r) => r.push_str(text),
                None => {
                    find.query.push_str(text);
                    state.find_refresh(editor);
                    state.find_jump(editor, FindJump::Here);
                }
            }
        }
        state.window.request_redraw();
        true
    }

    /// Enter in the replace field: if the selection is a match, replace it;
    /// either way move on to the next match (so the first Enter on a fresh
    /// search just selects, like VSCode).
    pub(crate) fn replace_current(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &mut self.editors[doc];
        let Some(find) = state.find.as_ref() else {
            return;
        };
        let Some(replacement) = find.replace.clone() else {
            return;
        };
        let (from, to) = (
            editor.anchor.min(editor.cursor),
            editor.anchor.max(editor.cursor),
        );
        let current = find.matches.iter().copied().find(|m| {
            (m.line, m.start, m.line, m.end) == (from.line, from.index, to.line, to.index)
        });
        match current {
            Some(m) => {
                editor.replace_range(m.line, m.start, m.end, &replacement);
                // Re-syncs the text (which also recomputes the matches) and
                // tells the language server.
                self.sync_active_after_edit();
                // The cursor now sits after the replacement, so searching
                // from it can't re-match inside the new text.
                if let Some(state) = self.window_state.as_mut() {
                    state.find_jump(&mut self.editors[doc], FindJump::Here);
                    state.window.request_redraw();
                }
            }
            None => {
                state.find_jump(editor, FindJump::Next);
                state.window.request_redraw();
            }
        }
    }

    /// Ctrl+Enter in the find bar: replace every match, as one undo step.
    pub(crate) fn replace_all(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let Some(find) = state.find.as_ref() else {
            return;
        };
        let Some(replacement) = find.replace.clone() else {
            return;
        };
        let ranges: Vec<_> = find
            .matches
            .iter()
            .map(|m| (m.line, m.start, m.end))
            .collect();
        let n = self.editors[doc].replace_all(&ranges, &replacement);
        if n == 0 {
            return;
        }
        self.sync_active_after_edit();
        self.notify(format!(
            "Replaced {n} occurrence{}",
            if n == 1 { "" } else { "s" }
        ));
    }

    /// Ctrl+V while the find bar is focused: paste (the first line of) the
    /// clipboard into the active field.
    pub(crate) fn paste_into_find(&mut self) {
        let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) else {
            return;
        };
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let doc = state.active_doc();
        let editor = &mut self.editors[doc];
        if let Some(find) = state.find.as_mut() {
            let line = text.lines().next().unwrap_or("");
            match find.replace.as_mut().filter(|_| find.in_replace) {
                Some(r) => r.push_str(line),
                None => find.query.push_str(line),
            }
        }
        state.find_refresh(editor);
        state.find_jump(editor, FindJump::Here);
        state.window.request_redraw();
    }
}
