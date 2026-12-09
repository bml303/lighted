//! Language-server glue: starting the server for a document and keeping it
//! in sync. (The protocol client itself is `crate::lsp`.)

use crate::app::Application;
use crate::language;
use crate::lsp;

/// The workspace a language server should analyze for `file`: the nearest
/// ancestor directory containing one of `markers` (`Cargo.toml`,
/// `package.json`, …), or failing that the file's own directory. `file`
/// may be relative (to the current directory); the result is absolute.
fn workspace_root(file: &std::path::Path, markers: &[&str]) -> std::path::PathBuf {
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let dir = file.parent().unwrap_or(&file);
    dir.ancestors()
        .find(|dir| markers.iter().any(|marker| dir.join(marker).exists()))
        .unwrap_or(dir)
        .to_path_buf()
}

impl Application {
    /// Make sure the active document is open in the language server for
    /// its language, starting that server if this is the first document
    /// that needs it. One document is open at a time: the previous one is
    /// closed, in whichever server had it. Called after every tab switch.
    pub(crate) fn ensure_lsp(&mut self) {
        let Some(editor) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active_doc()))
        else {
            return;
        };
        // Untitled documents and languages without a server have nothing
        // to analyze; the previously opened document stays open.
        let Some(source) = editor.source.as_deref() else {
            return;
        };
        let Some(server) = language::for_path(source).and_then(|l| l.server.as_ref()) else {
            return;
        };
        let uri = lsp::path_to_uri(std::path::Path::new(source));
        if self.lsp_uri.as_deref() == Some(uri.as_str()) {
            return; // already open
        }

        // Start the server on first need. The wake closure lets the reader
        // thread nudge the event loop when async results arrive. A server
        // that cannot be started (not installed) is not tried again.
        // A server analyzes one workspace, so there is one per kind of
        // server and workspace: a file of another project gets its own.
        let root = workspace_root(std::path::Path::new(source), server.root_markers);
        let key = format!("{} {}", server.program, root.display());
        if !self.lsp_clients.contains_key(&key) {
            if self.lsp_unavailable.contains(server.program) {
                return;
            }
            let Some(proxy) = self.lsp_wakeup.clone() else {
                return; // window not up yet; try again on the next sync
            };
            let client = lsp::LspClient::spawn(
                server.program,
                server.args,
                &lsp::path_to_uri(&root),
                move || {
                    // Ignore send errors: the loop may be shutting down.
                    let _ = proxy.send_event(());
                },
            );
            match client {
                Some(client) => {
                    self.lsp_clients.insert(key.clone(), client);
                }
                None => {
                    eprintln!(
                        "lighted: could not start {}; no diagnostics for {} files",
                        server.program, server.language_id
                    );
                    self.lsp_unavailable.insert(server.program);
                    return;
                }
            }
        }

        // Close the previous document so servers don't accumulate stale
        // ones, then open this one.
        if let Some(old_uri) = self.lsp_uri.take()
            && let Some(client) = self
                .lsp_server
                .as_ref()
                .and_then(|old| self.lsp_clients.get_mut(old))
        {
            client.did_close(&old_uri);
        }
        if let Some(client) = self.lsp_clients.get_mut(&key) {
            client.did_open(&uri, server.language_id, &editor.text());
        }
        self.lsp_server = Some(key);
        self.lsp_revision = editor.revision();
        self.lsp_uri = Some(uri);
        self.doc_version = 1;
    }

    /// Tell the server what changed in the active document since it last
    /// heard: just the edits if the server takes them (and they are still
    /// on record), otherwise the whole text. Does nothing when the text has
    /// not changed, so it is safe to call after any key press.
    pub(crate) fn notify_doc_change(&mut self) {
        let Some(client) = self
            .lsp_server
            .as_ref()
            .and_then(|server| self.lsp_clients.get_mut(server))
        else {
            return;
        };
        let Some(uri) = self.lsp_uri.as_deref() else {
            return;
        };
        // Only forward edits while the active tab is the document the
        // server has open (guard against switching to an untitled tab).
        let Some(editor) = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active_doc()))
            .filter(|e| {
                e.source
                    .as_deref()
                    .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri)
            })
        else {
            return;
        };
        if editor.revision() == self.lsp_revision {
            return;
        }
        self.doc_version += 1;
        match editor.changes_since(self.lsp_revision) {
            Some(changes) if client.incremental_sync() => {
                client.did_change_ranges(uri, self.doc_version, changes);
            }
            _ => client.did_change(uri, self.doc_version, &editor.text()),
        }
        self.lsp_revision = editor.revision();
    }

    /// Drain everything the server sent (woken by `user_event`). Applies
    /// `publishDiagnostics` to the matching editor and requests a redraw.
    pub(crate) fn drain_lsp(&mut self) {
        let messages: Vec<_> = self
            .lsp_clients
            .iter_mut()
            .flat_map(|(server, client)| {
                let messages = client.drain();
                messages.into_iter().map(move |msg| (server.clone(), msg))
            })
            .collect();
        let mut redraw = false;
        for (server, msg) in messages {
            match (msg.get("id"), msg.get("method")) {
                // A request from the server: we implement none, but it may
                // be waiting for an answer.
                (Some(id), Some(_)) => {
                    if let Some(client) = self.lsp_clients.get_mut(&server) {
                        client.respond_empty(id);
                    }
                    continue;
                }
                // The answer to a request of ours.
                (Some(_), None) => {
                    let _ = self.completion_response(&server, &msg)
                        || self.hover_response(&server, &msg)
                        || self.definition_response(&server, &msg)
                        || self.references_response(&server, &msg)
                        || self.rename_response(&server, &msg)
                        || self.signature_response(&server, &msg);
                    continue;
                }
                _ => {}
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_root_is_found_from_a_relative_path() {
        // Tests run in the package directory, like `lighted src/main.rs`.
        let here = std::env::current_dir().unwrap();
        let cargo = &["Cargo.toml"];
        let root = |file: &std::path::Path| workspace_root(file, cargo);
        assert_eq!(root(std::path::Path::new("src/main.rs")), here);
        // Any of several markers will do; none means the file's directory.
        assert_eq!(
            workspace_root(std::path::Path::new("src/main.rs"), &["nope", "README.md"]),
            here
        );
        assert_eq!(
            workspace_root(std::path::Path::new("src/main.rs"), &["nope"]),
            here.join("src")
        );
        assert_eq!(root(std::path::Path::new("src/view/mod.rs")), here);
        assert_eq!(root(&here.join("src/app/mod.rs")), here);
        // No Cargo.toml above: the file's own directory.
        assert_eq!(
            root(std::path::Path::new("/nonexistent-dir/x.rs")),
            std::path::Path::new("/nonexistent-dir")
        );
    }
}
