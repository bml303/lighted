//! Completion: asking the language server what could come next, and
//! inserting what the user picks.
//!
//! Typing a letter, a digit, `_` or one of the server's trigger characters
//! (`.`, `:` …) asks the server; so does Ctrl+Space. The answer arrives
//! later (see `drain_lsp`) and opens the popup, unless the text has changed
//! again in the meantime — then a newer question is already on its way.
//! While the popup is open, further typing narrows it at once from the
//! entries already there, and asks again for an up-to-date list.

use glyphon::Cursor;
use serde_json::Value;
use winit::keyboard::KeyCode;

use crate::app::Application;
use crate::lsp;
use crate::view::style::lsp_char_to_byte;

/// A completion request the server has not answered yet.
pub(crate) struct PendingCompletion {
    /// The server asked, and the id its answer will carry.
    server: String,
    id: i64,
    /// The document and the revision of its text the question was about.
    editor_id: u64,
    revision: u64,
}

/// Part of a word, as far as completion is concerned.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The byte index at which the word ending at `index` of `line` starts
/// (`index` itself if no word ends there).
pub(crate) fn word_start(line: &str, index: usize) -> usize {
    line[..index]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word_char(*c))
        .last()
        .map_or(index, |(i, _)| i)
}

impl Application {
    /// Close the popup and forget any unanswered request.
    pub(crate) fn close_completion(&mut self) {
        self.completion_pending = None;
        if let Some(state) = self.window_state.as_mut() {
            state.close_completion();
        }
    }

    /// Ask the server for completions at the cursor of the active document
    /// — if that document is the one open in a server. `trigger` is the
    /// trigger character that was just typed, if any.
    pub(crate) fn request_completion(&mut self, trigger: Option<char>) {
        self.completion_pending = None;
        let Some(editor) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active_doc()))
        else {
            return;
        };
        let (Some(server), Some(uri)) = (self.lsp_server.as_ref(), self.lsp_uri.as_deref()) else {
            return;
        };
        let is_open_in_server = editor
            .source
            .as_deref()
            .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri);
        if !is_open_in_server || editor.has_selection() {
            return;
        }
        let Some(client) = self.lsp_clients.get_mut(server) else {
            return;
        };
        let line = editor.cursor.line;
        let index = editor.cursor.index.min(editor.lines()[line].len());
        let Some(before) = editor.lines()[line].get(..index) else {
            return;
        };
        let character = before.encode_utf16().count();
        let trigger = trigger.filter(|c| client.is_completion_trigger(*c));
        if let Some(id) = client.completion(uri, line, character, trigger) {
            self.completion_pending = Some(PendingCompletion {
                server: server.clone(),
                id,
                editor_id: editor.id,
                revision: editor.revision(),
            });
        }
    }

    /// A response arrived from `server`: if it answers the pending
    /// completion request, and the text has not changed since, show it.
    /// Returns whether the message was that answer.
    pub(crate) fn completion_response(&mut self, server: &str, message: &Value) -> bool {
        let is_answer = self.completion_pending.as_ref().is_some_and(|pending| {
            pending.server == server && message["id"].as_i64() == Some(pending.id)
        });
        if !is_answer {
            return false;
        }
        let Some(pending) = self.completion_pending.take() else {
            return true;
        };
        let Some(state) = self.window_state.as_mut() else {
            return true;
        };
        let editor = &self.editors[state.active_doc()];
        if editor.id != pending.editor_id || editor.revision() != pending.revision {
            return true; // out of date
        }
        let items = lsp::parse_completions(&message["result"]);
        let line = &editor.lines()[editor.cursor.line];
        let index = editor.cursor.index.min(line.len());
        let start = word_start(line, index);
        state.show_completion(
            items,
            Cursor::new(editor.cursor.line, start),
            &line[start..index],
        );
        true
    }

    /// Keys while the popup is open: Up/Down choose, Enter or Tab insert,
    /// Escape closes. Returns true if the key was one of those; every
    /// other key goes on to the document (and `completion_after_key`).
    pub(crate) fn completion_key(&mut self, key_code: KeyCode) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        if state.completion.is_none() {
            return false;
        }
        match key_code {
            KeyCode::ArrowUp => state.move_completion(-1),
            KeyCode::ArrowDown => state.move_completion(1),
            KeyCode::PageUp => state.move_completion(-5),
            KeyCode::PageDown => state.move_completion(5),
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Tab => self.accept_completion(),
            KeyCode::Escape => self.close_completion(),
            _ => return false,
        }
        true
    }

    /// A key went to the document. Typing part of a word (or a trigger
    /// character) asks for completions; deleting within a word keeps an
    /// open popup going; anything else closes it.
    pub(crate) fn completion_after_key(&mut self, key_code: Option<KeyCode>, typed: Option<&str>) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let was_open = state.completion.is_some();
        let editor = &self.editors[state.active_doc()];
        let line = &editor.lines()[editor.cursor.line];
        let index = editor.cursor.index.min(line.len());
        let start = word_start(line, index);
        let in_word = start < index;

        // What was typed, if it was a single character that got inserted.
        let typed = match key_code {
            Some(KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter | KeyCode::Tab) => None,
            _ => typed
                .and_then(|t| {
                    let mut chars = t.chars();
                    chars.next().filter(|_| chars.next().is_none())
                })
                .filter(|c| line[..index].ends_with(*c)),
        };
        let is_trigger = typed.is_some_and(|c| {
            self.lsp_server
                .as_ref()
                .and_then(|server| self.lsp_clients.get(server))
                .is_some_and(|client| client.is_completion_trigger(c))
        });
        let keep_going = match (typed, key_code) {
            (Some(c), _) => is_word_char(c) || is_trigger,
            (None, Some(KeyCode::Backspace)) => was_open && in_word,
            _ => false,
        };
        if !keep_going {
            self.close_completion();
            return;
        }
        // Narrow what is showing right away; the fresh list replaces it
        // when it arrives.
        state.filter_completion(Cursor::new(editor.cursor.line, start), &line[start..index]);
        self.request_completion(typed.filter(|_| is_trigger));
    }

    /// Insert the highlighted entry: it replaces the word typed so far
    /// (from where the server said the completed text starts, if it said).
    pub(crate) fn accept_completion(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let Some(item) = state.selected_completion().cloned() else {
            return;
        };
        let editor = &mut self.editors[state.active_doc()];
        let line_no = editor.cursor.line;
        let line = &editor.lines()[line_no];
        let index = editor.cursor.index.min(line.len());
        let start = item
            .edit_start
            .filter(|(edit_line, _)| *edit_line == line_no)
            .map(|(_, character)| lsp_char_to_byte(line, character))
            .filter(|start| *start <= index)
            .unwrap_or_else(|| word_start(line, index));
        // Select what is being replaced and paste over it: one undo step.
        if item.snippet {
            // With places to fill in: Tab goes from one to the next.
            editor.insert_snippet(start, &item.new_text);
        } else {
            editor.anchor = Cursor::new(line_no, start);
            editor.cursor = Cursor::new(line_no, index);
            editor.paste(&item.new_text);
        }
        self.close_completion();
        self.sync_active_after_edit();
    }

    /// A click while the popup is open: on a row it inserts that entry
    /// (returns true); anywhere else it closes the popup and the click is
    /// handled normally.
    pub(crate) fn completion_click(&mut self, x: f32, y: f32) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        if state.completion.is_none() {
            return false;
        }
        match state.completion_row_at(x, y) {
            Some(row) => {
                state.select_completion_row(row);
                self.accept_completion();
                true
            }
            None => {
                self.close_completion();
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_before_the_cursor_is_found() {
        assert_eq!(word_start("let foo_bar", 11), 4);
        assert_eq!(word_start("let foo_bar", 7), 4);
        assert_eq!(word_start("vec.pu", 6), 4);
        assert_eq!(word_start("vec.", 4), 4);
        assert_eq!(word_start("größe", 7), 0);
        assert_eq!(word_start("a + b", 3), 3);
        assert_eq!(word_start("", 0), 0);
    }
}
