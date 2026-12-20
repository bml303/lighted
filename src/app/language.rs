//! Language-server glue: starting the server for a document and keeping it
//! in sync. Every document that is a file of a language with a server is
//! open in that server, whichever tab is showing. (The protocol client itself is `crate::lsp`.)

use crate::app::Application;
use crate::language;
use crate::lsp;

/// How long after a language server failed to start it is not tried
/// again for the documents opened meanwhile (coming back to the window
/// tries again at once).
const LSP_RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

/// How a server is started: from its program and arguments, for the
/// workspace at a URI; what it is given last is called after each of the
/// server's messages (see `LspClient::spawn`).
pub(crate) type StartServer =
    fn(&str, &[&str], &str, Box<dyn Fn() + Send>) -> Result<lsp::LspClient, lsp::StartFailure>;

/// The workspace a language server should analyze for `file`: the nearest
/// ancestor directory containing one of `markers` (`Cargo.toml`,
/// `package.json`, …), or failing that the file's own directory. `file`
/// may be relative (to the current directory); the result is absolute.
fn workspace_root(file: &std::path::Path, markers: &[&str]) -> std::path::PathBuf {
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let dir = file.parent().unwrap_or(&file);
    dir.ancestors()
        .find(|dir| markers.iter().any(|marker| has_marker(dir, marker)))
        .unwrap_or(dir)
        .to_path_buf()
}

/// Is `marker` in `dir`: a file or folder of that name, or for `*.sln`
/// any with that extension?
fn has_marker(dir: &std::path::Path, marker: &str) -> bool {
    let Some(extension) = marker.strip_prefix("*.") else {
        return dir.join(marker).exists();
    };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .map(|file| std::path::PathBuf::from(file.file_name()))
        .any(|name| name.extension().is_some_and(|e| e == extension))
}

/// The key in `lsp_clients` of the server `server` runs for `file`: there
/// is one per command and workspace.
pub(crate) fn server_key(server: &language::Server, file: &std::path::Path) -> String {
    let root = workspace_root(file, server.root_markers);
    let command = [&[server.program], server.args].concat().join(" ");
    format!("{command} {}", root.display())
}

/// A server started on its thread, or not (`client` says why): for the
/// workspace `key`, first needed by document `doc`.
pub(crate) struct Started {
    key: String,
    program: &'static str,
    language_id: &'static str,
    doc: u64,
    client: Result<lsp::LspClient, lsp::StartFailure>,
}

/// Is an edit worked out for version `edit_for` of a document one for its
/// text as it is? The server was last told `told` (a version), of the
/// text at `told_revision`; the text is now at `revision` (`None`: the
/// document is gone).
fn is_current(told: i64, revision: Option<u64>, told_revision: u64, edit_for: i64) -> bool {
    edit_for == told && revision == Some(told_revision)
}

/// A document as a language server knows it.
pub(crate) struct OpenDocument {
    /// The server it is open in (a key of `lsp_clients`) and its URI.
    server: String,
    uri: String,
    /// The version last sent (it must increase with every change), and
    /// the revision of the text that was (see `Editor::revision`).
    version: i64,
    revision: u64,
    /// Whether the text had unsaved changes then.
    dirty: bool,
}

impl OpenDocument {
    /// The server the document is open in (a key of `lsp_clients`) and
    /// its URI there.
    pub(crate) fn address(&self) -> (&str, &str) {
        (&self.server, &self.uri)
    }

    /// Has the server been told of the text at `revision`?
    pub(crate) fn knows(&self, revision: u64) -> bool {
        self.revision == revision
    }
}

/// `editor`'s text as its file holds it once saved: with a line break
/// after the last line. (That is the text servers are given, so that
/// what they say about the end of the file is true of the file.)
fn server_text(editor: &crate::editor::Editor) -> String {
    let mut text = editor.text();
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// The URI a server knows `editor`'s file by, if it is a file.
fn uri_of(editor: &crate::editor::Editor) -> Option<String> {
    let source = editor.source.as_deref()?;
    Some(lsp::path_to_uri(std::path::Path::new(source)))
}

impl Application {
    /// The language server for the file at `path`: what the settings say
    /// for its language, else the usual one.
    pub(crate) fn server_for(&self, path: &str) -> Option<language::Server> {
        let language = language::for_path(path)?;
        match self.servers.get(language.name) {
            Some(set) => *set,
            None => language.server,
        }
    }

    /// Have the language servers the settings name (by language, the
    /// command) in place of the usual ones. Documents whose server is
    /// another one now are closed in the old one, and servers left
    /// without a document are stopped; `ensure_lsp` starts the new ones.
    pub(crate) fn set_servers(
        &mut self,
        commands: &std::collections::BTreeMap<&'static str, Vec<String>>,
    ) {
        self.servers = commands
            .iter()
            .filter_map(|(name, command)| {
                let language = language::for_tag(name)?;
                Some((*name, language.server_run_with(command)))
            })
            .collect();
        // Tried again, and said again if it is missing.
        self.lsp_unavailable.clear();
        self.lsp_failed_at.clear();
        self.lsp_hint_doc = None;

        let moved: Vec<u64> = self
            .lsp_open
            .iter()
            .filter(|(id, open)| {
                let source = self.editors.iter().find(|e| e.id == **id);
                let source = source.and_then(|e| e.source.as_deref());
                let key = source.and_then(|source| {
                    let server = self.server_for(source)?;
                    Some(server_key(&server, std::path::Path::new(source)))
                });
                key.as_ref() != Some(&open.server)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in moved {
            let Some(open) = self.lsp_open.remove(&id) else {
                continue;
            };
            if let Some(client) = self.lsp_clients.get_mut(&open.server) {
                client.did_close(&open.uri);
            }
            self.hints_pending.remove(&id);
            for editor in self.editors.iter_mut().filter(|e| e.id == id) {
                editor.diagnostics.clear();
            }
        }
        // (Dropping a client stops its server.)
        let before = self.lsp_clients.len();
        let open = &self.lsp_open;
        self.lsp_clients
            .retain(|key, _| open.values().any(|o| o.server == *key));
        if self.lsp_clients.len() == before {
            return;
        }
        self.mcp_servers_stopped();
        self.definition_pending = None;
        self.clear_hints();
        // What the stopped ones said, also of files that are not open.
        // (The settings file's problems are lighted's own.)
        let mut kept: Vec<String> = self.lsp_open.values().map(|o| o.uri.clone()).collect();
        kept.extend(self.settings_checked.values().map(|(_, uri)| uri.clone()));
        let roots: Vec<String> = self.lsp_clients.keys().cloned().collect();
        let problems = std::mem::take(&mut self.problems);
        self.problems = problems
            .into_iter()
            .filter(|(uri, _)| {
                let of_running = || {
                    let path = lsp::uri_to_path(uri)?;
                    let server = self.server_for(path.to_str()?)?;
                    Some(roots.contains(&server_key(&server, &path)))
                };
                kept.contains(uri) || of_running().unwrap_or(false)
            })
            .collect();
    }

    /// Make sure every document is open in the language server for its
    /// language, starting servers as documents need them, and that
    /// documents that are gone (or were saved under another name) are
    /// closed there. Called after every tab change.
    pub(crate) fn ensure_lsp(&mut self) {
        let gone: Vec<u64> = self
            .lsp_open
            .iter()
            .filter(|(id, open)| {
                !self.editors.iter().any(|e| {
                    e.id == **id && !e.large && uri_of(e).as_deref() == Some(open.uri.as_str())
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(open) = self.lsp_open.remove(&id)
                && let Some(client) = self.lsp_clients.get_mut(&open.server)
            {
                client.did_close(&open.uri);
            }
        }
        for doc in 0..self.editors.len() {
            self.open_in_server(doc);
        }
        // Questions are about the active document.
        let active = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors.get(s.active_doc()))
            .and_then(|editor| self.lsp_open.get(&editor.id));
        (self.lsp_server, self.lsp_uri) = match active {
            Some(open) => (Some(open.server.clone()), Some(open.uri.clone())),
            None => (None, None),
        };
        self.want_hints();
    }

    /// When the active document's language server could not be started,
    /// say so in the status bar, and how to install it (a click copies
    /// the command), or, if it is installed, why it did not start: each
    /// time another such document becomes the active one.
    pub(crate) fn hint_missing_server(&mut self) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let editor = &self.editors[state.active_doc()];
        let id = editor.id;
        if self.lsp_hint_doc == Some(id) {
            return;
        }
        let server = editor
            .source
            .as_deref()
            .and_then(|source| Some((language::for_path(source)?.name, self.server_for(source)?)));
        let missing = server.filter(|(_, server)| {
            self.lsp_unavailable
                .get(server.program)
                .is_some_and(|tried| tried.contains(&id))
        });
        let Some((language, server)) = missing else {
            // No server to start, or it is running: nothing to say. (Not
            // tried yet: decided once it has been.)
            if server.is_none() || self.lsp_open.contains_key(&id) {
                self.lsp_hint_doc = Some(id);
            }
            return;
        };
        self.lsp_hint_doc = Some(id);
        let (message, copy) = match self.lsp_start_errors.get(server.program) {
            Some(why) => (language::failed_server(language, server.program, why), None),
            None => language::missing_server(language, server.program),
        };
        self.notify(message.clone());
        if let Some(state) = self.window_state.as_mut() {
            state.notice_copy = copy.map(|command| (message, command.to_string()));
        }
    }

    /// The servers that have started, or could not be (see
    /// `open_in_server`; woken by `user_event`): their documents are
    /// opened in them.
    pub(crate) fn drain_lsp_started(&mut self) {
        let mut any = false;
        while let Ok(started) = self.lsp_started_rx.try_recv() {
            any = true;
            self.lsp_starting.remove(&started.key);
            match started.client {
                Ok(client) => {
                    self.lsp_clients.insert(started.key, client);
                    self.lsp_unavailable.remove(started.program);
                    self.lsp_failed_at.remove(started.program);
                    self.lsp_start_errors.remove(started.program);
                }
                Err(failure) => self.server_not_started(
                    started.program,
                    started.language_id,
                    started.doc,
                    failure,
                ),
            }
        }
        if any {
            self.ensure_lsp();
        }
    }

    /// The server `program` could not be started for document `doc`: it
    /// is not tried again for it, nor for others right away, and the
    /// status bar says how to install it, or why it failed if it is
    /// installed.
    fn server_not_started(
        &mut self,
        program: &'static str,
        language_id: &str,
        doc: u64,
        failure: lsp::StartFailure,
    ) {
        match failure {
            lsp::StartFailure::NotInstalled => {
                eprintln!(
                    "lighted: {program} is not installed; no diagnostics for {language_id} files"
                );
                self.lsp_start_errors.remove(program);
            }
            lsp::StartFailure::Failed(why) => {
                eprintln!("lighted: {program} {why}; no diagnostics for {language_id} files");
                self.lsp_start_errors.insert(program, why);
            }
        }
        let tried = self.lsp_unavailable.entry(program).or_default();
        tried.insert(doc);
        self.lsp_failed_at
            .insert(program, std::time::Instant::now());
        self.hint_missing_server();
    }

    /// Is `version` of the document `uri` the text as it is now: the
    /// version its server was last told of, with nothing changed since?
    /// (True also for a document no server has open: there is nothing to
    /// compare with.)
    pub(crate) fn is_current_version(&self, uri: &str, version: i64) -> bool {
        let Some((id, open)) = self.lsp_open.iter().find(|(_, open)| open.uri == uri) else {
            return true;
        };
        let told = self.editors.iter().find(|editor| editor.id == *id);
        is_current(
            open.version,
            told.map(|editor| editor.revision()),
            open.revision,
            version,
        )
    }

    /// Open document `doc` in the server for its language, if there is
    /// one and it is not open yet.
    fn open_in_server(&mut self, doc: usize) {
        let editor = &self.editors[doc];
        if self.lsp_open.contains_key(&editor.id) {
            return;
        }
        // Untitled documents and languages without a server have nothing
        // to analyze; a large file would keep its server busy for long.
        let Some(source) = editor.source.as_deref().filter(|_| !editor.large) else {
            return;
        };
        let Some(server) = self.server_for(source) else {
            return;
        };
        let uri = lsp::path_to_uri(std::path::Path::new(source));

        // Start the server on first need. The wake closure lets the reader
        // thread nudge the event loop when async results arrive. A server
        // that cannot be started (not installed) is not tried again for
        // this document; the first time, the status bar says how to
        // install it.
        // A server analyzes one workspace, so there is one per kind of
        // server and workspace: a file of another project gets its own.
        let root = workspace_root(std::path::Path::new(source), server.root_markers);
        let key = server_key(&server, std::path::Path::new(source));
        if self.lsp_starting.contains(&key) {
            return; // on its way: see `drain_lsp_started`
        }
        if !self.lsp_clients.contains_key(&key) {
            let id = editor.id;
            if self
                .lsp_unavailable
                .get(server.program)
                .is_some_and(|tried| tried.contains(&id))
            {
                return;
            }
            // Not tried again for each document opened right after it
            // failed: starting it, to see it fail, can take most of a
            // second (rustup's `rust-analyzer` without the component).
            if self
                .lsp_failed_at
                .get(server.program)
                .is_some_and(|at| at.elapsed() < LSP_RETRY_AFTER)
            {
                let tried = self.lsp_unavailable.entry(server.program).or_default();
                tried.insert(id);
                return;
            }
            let Some(proxy) = self.lsp_wakeup.clone() else {
                return; // window not up yet; try again on the next sync
            };
            let Some(start_server) = self.start_server else {
                return; // a scenario without one
            };
            // Started on a thread: the server is given up to ten
            // seconds to answer `initialize`, and a slow one (a JVM, a
            // cold disk, a server installed on first use) held the window
            // for as long, at a click on a tab. The document is opened in
            // it once it is there (`drain_lsp_started`).
            let (tx, started_wake) = (self.lsp_started_tx.clone(), proxy.clone());
            let (program, args, language_id) = (server.program, server.args, server.language_id);
            let root_uri = lsp::path_to_uri(&root);
            let starting = key.clone();
            let spawned = std::thread::Builder::new()
                .name("lsp-start".into())
                .spawn(move || {
                    let wake = Box::new(move || {
                        // Ignore send errors: the loop may be shutting down.
                        let _ = proxy.send_event(());
                    });
                    let client = start_server(program, args, &root_uri, wake);
                    let started = Started {
                        key: starting,
                        program,
                        language_id,
                        doc: id,
                        client,
                    };
                    let _ = tx.send(started);
                    let _ = started_wake.send_event(());
                });
            match spawned {
                Ok(_) => {
                    self.lsp_starting.insert(key);
                }
                Err(err) => {
                    let failure = lsp::StartFailure::Failed(format!("could not be started: {err}"));
                    self.server_not_started(program, language_id, id, failure)
                }
            }
            return;
        }
        if let Some(client) = self.lsp_clients.get_mut(&key) {
            client.did_open(&uri, server.language_id, &server_text(editor));
        }
        self.lsp_open.insert(
            editor.id,
            OpenDocument {
                server: key,
                uri,
                version: 1,
                revision: editor.revision(),
                dirty: editor.dirty,
            },
        );
    }

    /// Tell the servers what changed in their documents since they last
    /// heard: just the edits if the server takes them (and they are still
    /// on record), otherwise the whole text; and that a document was
    /// saved. Does nothing when nothing has changed, so it is safe to call
    /// after any key press.
    pub(crate) fn notify_doc_change(&mut self) {
        for editor in &self.editors {
            let Some(open) = self.lsp_open.get_mut(&editor.id) else {
                continue;
            };
            let Some(client) = self.lsp_clients.get_mut(&open.server) else {
                continue;
            };
            if editor.revision() != open.revision {
                open.version += 1;
                match editor.changes_since(open.revision) {
                    Some(changes) if client.incremental_sync() => {
                        client.did_change_ranges(&open.uri, open.version, changes);
                    }
                    _ => client.did_change(&open.uri, open.version, &server_text(editor)),
                }
                open.revision = editor.revision();
            }
            // (Servers check the whole project when a file is saved.)
            if open.dirty && !editor.dirty {
                client.did_save(&open.uri);
            }
            open.dirty = editor.dirty;
        }
        // (The hints on screen are those of the text before the change.)
        self.want_hints();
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
        let mut analyzed: Vec<u64> = Vec::new();
        for (server, msg) in messages {
            match (msg.get("id"), msg.get("method")) {
                // A request from the server: most we do nothing about,
                // but it may be waiting for an answer.
                (Some(id), Some(method)) => {
                    // (Changes it wants made: a command of its own at work.)
                    let result = if method == "workspace/applyEdit" {
                        redraw = true;
                        self.catch_edits(&server, &msg["params"])
                            .unwrap_or_else(|| self.apply_edit_request(&msg["params"]))
                    } else {
                        serde_json::Value::Null
                    };
                    if let Some(client) = self.lsp_clients.get_mut(&server) {
                        client.respond(id, result);
                    }
                    // (One we do act on: its analysis has moved on, and
                    // the hints it gave are to be asked for again.)
                    if method == "workspace/inlayHint/refresh" {
                        self.stale_hints(Some(&server));
                    }
                    continue;
                }
                // The answer to a request of ours.
                (Some(_), None) => {
                    let _ = self.mcp_response(&server, &msg)
                        || self.completion_response(&server, &msg)
                        || self.hover_response(&server, &msg)
                        || self.definition_response(&server, &msg)
                        || self.references_response(&server, &msg)
                        || self.rename_response(&server, &msg)
                        || self.actions_response(&server, &msg)
                        || self.symbols_response(&server, &msg)
                        || self.signature_response(&server, &msg)
                        || self.hints_response(&server, &msg);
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
            if diags.is_empty() {
                self.problems.remove(uri);
            } else {
                self.problems.insert(uri.to_string(), diags.clone());
            }
            // Find the editor this URI belongs to and update it.
            for editor in &mut self.editors {
                let matches = editor
                    .source
                    .as_deref()
                    .is_some_and(|s| lsp::path_to_uri(std::path::Path::new(s)) == uri);
                if matches {
                    editor.diagnostics = diags.clone();
                    redraw = true;
                    analyzed.push(editor.id);
                }
            }
        }
        // A server that has just analyzed a document may have hints for
        // it now that it had none of when first asked.
        if let Some(state) = self.window_state.as_mut() {
            for view in &mut state.views {
                let id = self.editors.get(view.doc).map(|editor| editor.id);
                if view.hints.list.is_empty() && id.is_some_and(|id| analyzed.contains(&id)) {
                    view.hints.revision = None;
                }
            }
        }
        if redraw && let Some(state) = self.window_state.as_mut() {
            state.window.request_redraw();
        }
        self.want_hints();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that is installed and does not start says why in the
    /// status bar, not how to install it: csharp-ls, started without
    /// `DOTNET_ROOT`, was taken for not installed. One that is not
    /// installed still says how to install it.
    #[test]
    fn a_server_that_fails_to_start_says_why_not_how_to_install_it() {
        use crate::app::drive::Drive;
        use crate::app::testkit::TestApp;

        const WHY: &str = "exited at start: You must install .NET to run this application.";
        fn fails(
            _: &str,
            _: &[&str],
            _: &str,
            _: Box<dyn Fn() + Send>,
        ) -> Result<lsp::LspClient, lsp::StartFailure> {
            Err(lsp::StartFailure::Failed(WHY.to_string()))
        }
        fn missing(
            _: &str,
            _: &[&str],
            _: &str,
            _: Box<dyn Fn() + Send>,
        ) -> Result<lsp::LspClient, lsp::StartFailure> {
            Err(lsp::StartFailure::NotInstalled)
        }

        let mut t = TestApp::open(&[("main.rs", "fn main() {}\n"), ("lib.rs", "")]);
        t.with(|app| app.start_server = Some(fails));
        t.open_file("main.rs");
        t.wait_until("the status bar to say why", |t| t.notice().is_some());
        assert_eq!(t.notice(), Some(format!("Rust: rust-analyzer {WHY}")));
        assert!(
            t.state(|state| state.notice_copy.is_none()),
            "nothing to copy"
        );

        // Tried again for another file, now not installed: how to install it.
        t.with(|app| {
            app.start_server = Some(missing);
            app.lsp_failed_at.clear();
        });
        t.open_file("lib.rs");
        let hint = language::missing_server("rust", "rust-analyzer").0;
        t.wait_until("the status bar to say how to install it", |t| {
            t.notice().as_ref() == Some(&hint)
        });
    }

    #[test]
    fn an_edit_is_for_the_text_as_it_is_or_not_made() {
        // The server was told version 4, of the text at revision 30.
        // An edit for version 4, with nothing typed since: made.
        assert!(is_current(4, Some(30), 30, 4));
        // For version 3 (a change was on its way to the server): not.
        assert!(!is_current(4, Some(30), 30, 3));
        // For version 4, but typed on since, the server not yet told.
        assert!(!is_current(4, Some(31), 30, 4));
        // The document is gone.
        assert!(!is_current(4, None, 30, 4));
    }

    #[test]
    fn a_marker_can_be_any_file_with_an_extension() {
        let here = std::env::current_dir().unwrap();
        assert!(has_marker(&here, "*.toml"));
        assert!(!has_marker(&here, "*.sln"));
        let find = std::path::Path::new("src/find.rs");
        assert_eq!(workspace_root(find, &["*.sln", "*.toml"]), here);
    }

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
        // (On Windows, on the current drive.)
        assert_eq!(
            root(std::path::Path::new("/nonexistent-dir/x.rs")),
            std::path::absolute("/nonexistent-dir").unwrap()
        );
    }
}
