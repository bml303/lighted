//! Looking things up through the language server: the hover popup (what a
//! symbol is), go to definition (where it comes from), and the way back.
//!
//! Like completions, both are questions whose answers arrive later (see
//! `drain_lsp`); an answer about text that has changed since is dropped.
//! Questions are asked about the active document.

use std::time::{Duration, Instant};

use glyphon::Cursor;
use serde_json::Value;
use winit::event_loop::{ActiveEventLoop, ControlFlow};

use crate::app::Application;
use crate::app::completion::word_start;
use crate::app::preview::render_markdown;
use crate::lsp;
use crate::view::style::lsp_char_to_byte;

/// How many places "go back" remembers.
const HISTORY: usize = 50;

/// A question the server has not answered yet.
pub(crate) struct Pending {
    /// The server asked, and the id its answer will carry.
    server: String,
    id: i64,
    /// The document, the revision of its text and the position in it the
    /// question was about.
    editor_id: u64,
    pub(super) revision: u64,
    pub(super) at: Cursor,
}

/// What can be asked about a position.
pub(super) enum Question {
    Hover,
    Definition,
    References,
    /// What to change to give the symbol this name.
    Rename(String),
    Signature,
    /// What can be done about the text from the position to this other
    /// one, and about these problems reported there (as the server
    /// reported them).
    Actions(Cursor, Vec<Value>),
}

/// The word around `index` of `line`, as a byte range (empty if there is
/// none).
pub(super) fn word_around(line: &str, index: usize) -> (usize, usize) {
    let mut index = index.min(line.len());
    while !line.is_char_boundary(index) {
        index -= 1;
    }
    let rest: usize = line[index..]
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .map(char::len_utf8)
        .sum();
    (word_start(line, index), index + rest)
}

impl Application {
    /// Ask the server about `at` in the active document. `None` if that
    /// document is not open in a server.
    pub(super) fn ask_server(&mut self, question: Question, at: Cursor) -> Option<Pending> {
        let editor = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active_doc()))?;
        let (server, uri) = (self.lsp_server.as_ref()?, self.lsp_uri.as_deref()?);
        let source = editor.source.as_deref()?;
        if lsp::path_to_uri(std::path::Path::new(source)) != uri {
            return None;
        }
        let line = editor.lines().get(at.line)?;
        let character = line.get(..at.index)?.encode_utf16().count();
        let client = self.lsp_clients.get_mut(server)?;
        let id = match question {
            Question::Hover => client.hover(uri, at.line, character),
            Question::Definition => client.definition(uri, at.line, character),
            Question::References => client.references(uri, at.line, character),
            Question::Rename(name) => client.rename(uri, at.line, character, &name),
            Question::Signature => client.signature_help(uri, at.line, character),
            Question::Actions(other, problems) => {
                let line = editor.lines().get(other.line)?;
                let other = (other.line, line.get(..other.index)?.encode_utf16().count());
                let here = (at.line, character);
                client.code_actions(uri, here.min(other), here.max(other), &problems)
            }
        }?;
        Some(Pending {
            server: server.clone(),
            id,
            editor_id: editor.id,
            revision: editor.revision(),
            at,
        })
    }

    /// If `message` from `server` answers `pending`, take it: returns the
    /// question, unless the active document is no longer the one asked
    /// about. The outer `None` means the message is something else.
    pub(super) fn answered(
        &self,
        pending: &mut Option<Pending>,
        server: &str,
        message: &Value,
    ) -> Option<Option<Pending>> {
        let is_answer = pending
            .as_ref()
            .is_some_and(|p| p.server == server && message["id"].as_i64() == Some(p.id));
        if !is_answer {
            return None;
        }
        let pending = pending.take()?;
        let current = self
            .window_state
            .as_ref()
            .is_some_and(|s| self.editors[s.active_doc()].id == pending.editor_id);
        Some(current.then_some(pending))
    }

    // ---- Hover ----

    /// Close the popup and forget anything on its way to opening one.
    pub(crate) fn close_hover(&mut self) {
        self.hover_due = None;
        self.hover_pending = None;
        if let Some(state) = self.window_state.as_mut() {
            state.close_hover();
        }
    }

    /// The mouse moved to `(x, y)`. An open popup stays while the mouse is
    /// on it or on what it describes; otherwise it closes, and resting on
    /// some text asks for a new one after a moment (see `hover_timer`).
    pub(crate) fn hover_mouse_moved(&mut self, x: f32, y: f32) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let target = state.text_position_at(x, y);
        // A signature belongs to what is being typed, not to the mouse.
        if state.hover.as_ref().is_some_and(|hover| hover.signature) {
            self.hover_due = None;
            return;
        }
        if let Some(hover) = state.hover.as_ref() {
            let key = |c: Cursor| (c.line, c.index);
            let on_subject = target
                .is_some_and(|c| key(hover.range.0) <= key(c) && key(c) <= key(hover.range.1));
            if on_subject || state.in_hover(x, y) {
                self.hover_due = None;
                return;
            }
        }
        let resting = target.is_some() && !state.selecting && state.scrollbar_drag.is_none();
        self.close_hover();
        // (How long it has to rest is a setting.)
        let delay = Duration::from_millis(self.settings.hover_delay_ms);
        self.hover_due = resting.then(|| Instant::now() + delay);
    }

    /// Called whenever the event loop is about to sleep: if the mouse has
    /// rested long enough, ask about what is under it; if not yet, make
    /// the loop wake up when it has. It wakes up at `wake` at the latest
    /// (for whatever else is due).
    pub(crate) fn hover_timer(&mut self, event_loop: &ActiveEventLoop, wake: Instant) {
        match self.hover_due {
            Some(due) if due > Instant::now() => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(due.min(wake)));
                return;
            }
            Some(_) => {
                self.hover_due = None;
                let target = self
                    .window_state
                    .as_ref()
                    .and_then(|s| s.text_position_at(s.last_mouse?.0, s.last_mouse?.1));
                if let Some(at) = target {
                    self.request_hover(at, false);
                }
            }
            None => {}
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
    }

    /// Ask about the symbol at the cursor (the keyboard's way to the popup).
    pub(crate) fn hover_at_cursor(&mut self) {
        let Some(at) = self
            .window_state
            .as_ref()
            .map(|s| self.editors[s.active_doc()].cursor)
        else {
            return;
        };
        self.request_hover(at, true);
    }

    /// Ask the server what is at `at` in the active document. `say` tells
    /// the user when there is no server to ask (they asked by key; the
    /// mouse merely resting somewhere should not cause messages).
    fn request_hover(&mut self, at: Cursor, say: bool) {
        // Between words there is nothing to describe.
        let blank = self.window_state.as_ref().is_some_and(|s| {
            let line = &self.editors[s.active_doc()].lines()[at.line];
            let index = at.index.min(line.len());
            let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
            space(line[index..].chars().next()) && space(line[..index].chars().next_back())
        });
        self.hover_pending = if blank {
            None
        } else {
            self.ask_server(Question::Hover, at)
        };
        if say && self.hover_pending.is_none() {
            self.notify("Nothing to show here".to_string());
        }
    }

    /// A response arrived from `server`: if it answers the pending hover
    /// request, show it. Returns whether the message was that answer.
    pub(crate) fn hover_response(&mut self, server: &str, message: &Value) -> bool {
        let mut slot = self.hover_pending.take();
        let Some(pending) = self.answered(&mut slot, server, message) else {
            self.hover_pending = slot;
            return false;
        };
        let (Some(pending), Some(state)) = (pending, self.window_state.as_mut()) else {
            return true;
        };
        let editor = &self.editors[state.active_doc()];
        if editor.revision() != pending.revision {
            return true; // out of date
        }
        let Some(hover) = lsp::parse_hover(&message["result"]) else {
            state.close_hover();
            return true;
        };
        // What the text is about: what the server says, or else the word
        // that was asked about.
        let lines = editor.lines();
        let at = |(line, character): (usize, usize)| {
            let line = line.min(lines.len() - 1);
            Cursor::new(line, lsp_char_to_byte(&lines[line], character))
        };
        let range = match hover.range {
            Some((start, end)) => (at(start), at(end)),
            None => {
                let (start, end) = word_around(&lines[pending.at.line], pending.at.index);
                (
                    Cursor::new(pending.at.line, start),
                    Cursor::new(pending.at.line, end),
                )
            }
        };
        let rendered = render_markdown(
            &mut self.preview_highlighters,
            &state.theme,
            &hover.markdown,
        );
        state.show_hover(&rendered, range);
        true
    }

    // ---- Go to definition ----

    /// Ask where the symbol at the cursor is defined; the answer moves
    /// there (see `definition_response`).
    pub(crate) fn goto_definition(&mut self) {
        let Some(at) = self
            .window_state
            .as_ref()
            .map(|s| self.editors[s.active_doc()].cursor)
        else {
            return;
        };
        self.definition_pending = self.ask_server(Question::Definition, at);
        if self.definition_pending.is_none() {
            self.notify("No language server for this file".to_string());
        }
    }

    /// A response arrived from `server`: if it answers the pending
    /// definition request, go there. Returns whether it was that answer.
    pub(crate) fn definition_response(&mut self, server: &str, message: &Value) -> bool {
        let mut slot = self.definition_pending.take();
        let Some(pending) = self.answered(&mut slot, server, message) else {
            self.definition_pending = slot;
            return false;
        };
        if pending.is_none() {
            return true;
        }
        // Several definitions are possible (a trait method, say); the
        // first is as good a guess as any.
        let target = lsp::parse_locations(&message["result"])
            .into_iter()
            .find_map(|place| Some((lsp::uri_to_path(&place.uri)?, place.line, place.character)));
        let Some((path, line, character)) = target else {
            self.notify("No definition found".to_string());
            return true;
        };
        if !path.is_file() {
            self.notify(format!("{} does not exist", path.display()));
            return true;
        }
        self.remember_place();
        self.open_file(path);
        let index = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors[s.active_doc()].lines().get(line))
            .map_or(0, |text| lsp_char_to_byte(text, character));
        self.select_in_active(line, index, index);
        true
    }

    /// Note where the cursor is, for `go_back`.
    pub(crate) fn remember_place(&mut self) {
        let Some(editor) = self
            .window_state
            .as_ref()
            .map(|s| &self.editors[s.active_doc()])
        else {
            return;
        };
        let Some(source) = editor.source.as_deref() else {
            return; // an untitled document cannot be found again
        };
        let path = std::path::absolute(source).unwrap_or_else(|_| source.into());
        self.places.push((path, editor.cursor));
        if self.places.len() > HISTORY {
            self.places.remove(0);
        }
    }

    /// Return to where the last jump to a definition started.
    pub(crate) fn go_back(&mut self) {
        let Some((path, cursor)) = self.places.pop() else {
            self.notify("Nowhere to go back to".to_string());
            return;
        };
        if !path.is_file() {
            self.notify(format!("{} no longer exists", path.display()));
            return;
        }
        self.open_file(path);
        self.select_in_active(cursor.line, cursor.index, cursor.index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_under_a_position_is_found() {
        assert_eq!(word_around("let foo_bar = 1;", 6), (4, 11));
        assert_eq!(word_around("let foo_bar = 1;", 4), (4, 11));
        assert_eq!(word_around("let foo_bar = 1;", 11), (4, 11));
        assert_eq!(word_around("gr\u{f6}\u{df}e + 1", 4), (0, 7));
        assert_eq!(word_around("gr\u{f6}\u{df}e + 1", 3), (0, 7)); // inside a character
        // Between words, or past the end: nothing.
        assert_eq!(word_around("a + b", 2), (2, 2));
        assert_eq!(word_around("ab", 9), (0, 2));
        assert_eq!(word_around("", 0), (0, 0));
    }
}
