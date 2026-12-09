//! Inlay hints: asking the language servers for them and handing the
//! answers to the views (which show them: see `view::hints`).
//!
//! The documents on screen are asked about, one question at a time each,
//! whenever a view's hints are not those of its document's current text.
//! Until the answer is there the old hints stay, moving with the text.

use crate::app::Application;
use crate::lsp;
use crate::view::hints::{Hint, hint_text};
use crate::view::style::lsp_char_to_byte;

/// A question about a document's hints that is waiting for its answer.
pub(crate) struct PendingHints {
    server: String,
    id: i64,
    /// The revision of the text it was asked about.
    revision: u64,
}

impl Application {
    /// Ask for the hints of every document on screen whose views do not
    /// have the hints of its current text — unless the question is out
    /// already, or the server has not heard of that text yet.
    pub(crate) fn want_hints(&mut self) {
        if !self.settings.inlay_hints {
            return;
        }
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        for pane in &state.panes.list {
            let Some(view) = state.views.get(pane.current) else {
                continue;
            };
            let Some(editor) = self.editors.get(view.doc) else {
                continue;
            };
            if view.hints.revision == Some(editor.revision())
                || self.hints_pending.contains_key(&editor.id)
            {
                continue;
            }
            let Some(open) = self.lsp_open.get(&editor.id) else {
                continue;
            };
            if !open.knows(editor.revision()) {
                continue;
            }
            let (server, uri) = open.address();
            let Some(client) = self.lsp_clients.get_mut(server) else {
                continue;
            };
            if !client.has_inlay_hints() {
                continue;
            }
            // The whole document: up to the end of its last line.
            let last = editor.lines().len() - 1;
            let end = (last, editor.lines()[last].encode_utf16().count());
            if let Some(id) = client.inlay_hints(uri, end) {
                self.hints_pending.insert(
                    editor.id,
                    PendingHints {
                        server: server.to_string(),
                        id,
                        revision: editor.revision(),
                    },
                );
            }
        }
    }

    /// If `msg` answers a question about hints, show them — unless the
    /// text has changed since (they are asked for again then).
    pub(crate) fn hints_response(&mut self, server: &str, msg: &serde_json::Value) -> bool {
        let id = msg.get("id").and_then(|id| id.as_i64());
        let Some(editor_id) = self
            .hints_pending
            .iter()
            .find(|(_, pending)| pending.server == server && Some(pending.id) == id)
            .map(|(editor_id, _)| *editor_id)
        else {
            return false;
        };
        let Some(pending) = self.hints_pending.remove(&editor_id) else {
            return true;
        };
        let (Some(state), Some(doc)) = (
            self.window_state.as_mut(),
            self.editors.iter().position(|e| e.id == editor_id),
        ) else {
            return true;
        };
        let editor = &self.editors[doc];
        if editor.revision() != pending.revision || !self.settings.inlay_hints {
            return true;
        }
        // "Content modified": the server's own state changed under the
        // question. It is asked again (the views' hints stay out of date).
        if msg["error"]["code"] == -32801 {
            return true;
        }
        let hints: Vec<Hint> = lsp::parse_inlay_hints(&msg["result"])
            .into_iter()
            .filter_map(|hint| {
                let text = editor.lines().get(hint.line)?;
                Some(Hint {
                    line: hint.line,
                    index: lsp_char_to_byte(text, hint.character),
                    text: hint_text(&hint.text),
                })
            })
            .collect();
        for view in state.views_of(doc) {
            // (A view that has yet to catch up with the text gets them
            // when it is asked about again.)
            if state.views[view].revision == editor.revision() {
                state.set_hints(view, hints.clone(), editor);
            }
        }
        true
    }

    /// The hints of the documents open in `server` — or of every document,
    /// with `None` — are out of date: they are asked for again.
    pub(crate) fn stale_hints(&mut self, server: Option<&str>) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        for view in &mut state.views {
            let Some(editor) = self.editors.get(view.doc) else {
                continue;
            };
            let open = self.lsp_open.get(&editor.id);
            if server.is_none() || open.map(|open| open.address().0) == server {
                view.hints.revision = None;
            }
        }
    }

    /// Take every hint away (they were turned off in the settings).
    pub(crate) fn clear_hints(&mut self) {
        self.hints_pending.clear();
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        for view in 0..state.views.len() {
            let editor = &self.editors[state.views[view].doc];
            if state.views[view].revision == editor.revision() {
                state.set_hints(view, Vec::new(), editor);
            }
            state.views[view].hints.revision = None;
        }
    }
}
