//! Formatting: having the language server lay the document out (for Rust,
//! with rustfmt), on request or before every save.

use std::time::Duration;

use crate::app::Application;
use crate::app::symbols::document_edits;
use crate::lsp;

/// How long a save waits for the server to format. (This is one of the
/// few answers that are waited for: the save must not happen before it,
/// and until it comes there is nothing else to do with the document.)
const PATIENCE: Duration = Duration::from_secs(2);

impl Application {
    /// Format the active document. `say` reports what happened (the user
    /// asked for it by name); a save that formats on the way only says
    /// what went wrong.
    pub(crate) fn format_active(&mut self, say: bool) {
        self.notify_doc_change(); // the server formats the text it has
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &self.editors[doc];
        let client = self
            .lsp_server
            .as_ref()
            .filter(|_| self.lsp_open.contains_key(&editor.id))
            .and_then(|server| self.lsp_clients.get_mut(server));
        let (Some(client), Some(uri)) = (client, self.lsp_uri.as_deref()) else {
            if say {
                self.notify("No language server for this file".to_string());
            }
            return;
        };
        let spaces = editor.indent_unit() != "\t";
        let answer = client
            .formatting(uri, self.settings.indent_width, spaces)
            .and_then(|id| client.wait_for(id, PATIENCE));
        let Some(answer) = answer else {
            self.notify("Not formatted: the language server did not answer".to_string());
            return;
        };
        if let Some(error) = answer["error"]["message"].as_str() {
            self.notify(format!("Not formatted: {error}"));
            return;
        }
        let edits = lsp::parse_text_edits(&answer["result"]);
        let editor = &mut self.editors[doc];
        let before = editor.revision();
        let edits = document_edits(editor.lines(), &edits);
        editor.apply_edits(&edits);
        if editor.revision() == before {
            if say {
                self.notify("Nothing to format".to_string());
            }
            return;
        }
        self.sync_active_after_edit();
    }
}
