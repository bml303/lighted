//! Language-server glue: starting the server for a document and keeping it
//! in sync. (The protocol client itself is `crate::lsp`.)

use crate::app::Application;
use crate::lsp;

impl Application {
    /// Which language server handles a file extension? For the spike: just
    /// Rust via rust-analyzer. (This map is where more servers plug in.)
    pub(crate) fn server_for(path: &str) -> Option<(&'static str, &'static str)> {
        match std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
        {
            Some("rs") => Some(("rust-analyzer", "rust")),
            _ => None,
        }
    }

    /// Make sure the language server is running for the active document and
    /// that the document is open in it. Called after every tab switch.
    pub(crate) fn ensure_lsp(&mut self) {
        let Some(source) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .and_then(|e| e.source.clone())
        else {
            return; // untitled document: nothing to analyze
        };
        let Some((server, language_id)) = Self::server_for(&source) else {
            return; // unsupported file type
        };
        let uri = lsp::path_to_uri(std::path::Path::new(&source));

        // Spawn the server on first need. The wake closure lets the reader
        // thread nudge the event loop when async results arrive.
        if self.lsp.is_none() {
            let Some(proxy) = self.lsp_wakeup.clone() else {
                return; // window not up yet; try again on the next sync
            };
            // rust-analyzer wants the workspace root; walk up to the nearest
            // ancestor containing Cargo.toml (fallback: the file's folder).
            let mut root = std::path::PathBuf::from(&source);
            let mut root_uri = lsp::path_to_uri(std::path::Path::new(&source));
            while root.pop() {
                if root.join("Cargo.toml").exists() {
                    root_uri = lsp::path_to_uri(&root);
                    break;
                }
            }
            match lsp::LspClient::spawn(server, &root_uri, move || {
                // Ignore send errors: the loop may be shutting down.
                let _ = proxy.send_event(());
            }) {
                Some(client) => self.lsp = Some(client),
                // Server not installed / failed handshake: stay silent for now.
                None => {
                    eprintln!("lighted: could not start {server}; LSP disabled");
                    return;
                }
            }
        }

        // Open the document in the server if it isn't already. Close the
        // previous one first so the server doesn't accumulate stale docs.
        if self.lsp_uri.as_deref() != Some(uri.as_str()) {
            if let (Some(client), Some(old_uri)) = (self.lsp.as_mut(), self.lsp_uri.take()) {
                client.did_close(&old_uri);
            }
            let text = self
                .window_state
                .as_ref()
                .and_then(|s| self.editors.get(s.active))
                .map(|e| e.text())
                .unwrap_or_default();
            if let Some(client) = self.lsp.as_mut() {
                client.did_open(&uri, language_id, &text);
            }
            self.lsp_uri = Some(uri);
            self.doc_version = 1;
        }
    }

    /// Notify the server that the active document changed (full sync).
    pub(crate) fn notify_doc_change(&mut self) {
        let Some(client) = self.lsp.as_mut() else {
            return;
        };
        let Some(uri) = self.lsp_uri.clone() else {
            return;
        };
        // Only forward edits while the active tab is the document the
        // server has open (guard against switching to an untitled tab).
        let matches = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .and_then(|e| e.source.as_deref())
            .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri);
        if !matches {
            return;
        }
        let Some(text) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active))
            .map(|e| e.text())
        else {
            return;
        };
        client.did_change(&uri, self.doc_version, &text);
        self.doc_version += 1;
    }

    /// Drain everything the server sent (woken by `user_event`). Applies
    /// `publishDiagnostics` to the matching editor and requests a redraw.
    pub(crate) fn drain_lsp(&mut self) {
        let Some(client) = self.lsp.as_mut() else {
            return;
        };
        let mut redraw = false;
        for msg in client.drain() {
            if msg.get("method").and_then(|m| m.as_str()) != Some("textDocument/publishDiagnostics")
            {
                continue;
            }
            let params = &msg["params"];
            let Some(uri) = params.get("uri").and_then(|u| u.as_str()) else {
                continue;
            };
            let diags = lsp::parse_diagnostics(params);
            // Find the editor this URI belongs to and update it.
            for editor in &mut self.editors {
                let matches = editor
                    .source
                    .as_deref()
                    .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri);
                if matches {
                    editor.diagnostics = diags.clone();
                    redraw = true;
                }
            }
        }
        if redraw && let Some(state) = self.window_state.as_mut() {
            state.window.request_redraw();
        }
    }
}
