//! A minimal LSP (Language Server Protocol) client — Phase 3d.
//!
//! The wire protocol is deceptively simple: newline-delimited JSON-RPC 2.0
//! messages, each prefixed with a `Content-Length: N\r\n\r\n` header. This
//! module implements just enough of it to run `rust-analyzer`:
//!
//!   1. `initialize` / `initialized` handshake (done synchronously at spawn,
//!      since the UI hasn't started yet),
//!   2. `textDocument/didOpen` + `textDocument/didChange` notifications when
//!      the user opens/edits a file (edits go as changed ranges if the
//!      server takes them, otherwise as the whole text),
//!   3. `textDocument/publishDiagnostics` notifications flowing back, drained
//!      by the UI on a wake-up event and rendered as underlines.
//!
//! Design notes (educational):
//! - No async runtime. A single reader *thread* owns the server's stdout and
//!   forwards parsed messages through an `mpsc` channel; the UI drains it.
//! - Writes go straight to the child's stdin from the UI thread (blocking,
//!   but our messages are tiny, so this never matters in practice).
//! - `Drop` kills the server, so closing lighted never leaves a zombie.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use serde_json::{Value, json};

use crate::editor::Change;

/// One diagnostic as published by the server, in editor coordinates.
///
/// LSP positions are 0-based line + UTF-16 code-unit offsets; lighted's
/// editor uses UTF-8 byte offsets, so the conversion happens in `view/style.rs`.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub start_line: usize,
    pub start_char: usize,
    pub end_line: usize,
    pub end_char: usize,
    /// 1 = error, 2 = warning, 3 = info, 4 = hint.
    pub severity: u8,
    pub message: String,
    /// The diagnostic as the server sent it: it wants it back when asked
    /// what can be done about it.
    pub raw: Value,
}

/// Why a language server is not running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartFailure {
    /// The program, or something it needs, is not installed: the status
    /// bar says how to install it.
    NotInstalled,
    /// It was there, and did not start: what went wrong, to follow its
    /// name ("exited at start: You must install .NET …"), with the last
    /// it wrote to its stderr, which says more often than not.
    Failed(String),
}

/// The most of a server's stderr kept: the end of it, for when it fails
/// to start.
const STDERR_KEPT: usize = 4096;

/// Read what `stderr` writes for as long as it does (a server that logs
/// there must not fill the pipe and stop), keeping only its end: in the
/// buffer returned, which the thread, also returned, writes to.
fn keep_end_of(
    mut stderr: impl Read + Send + 'static,
) -> (
    std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    Option<std::thread::JoinHandle<()>>,
) {
    let kept = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let into = kept.clone();
    let reader = std::thread::Builder::new()
        .name("lsp-stderr".into())
        .spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut chunk) {
                let Ok(mut kept) = into.lock() else { return };
                kept.extend_from_slice(&chunk[..n]);
                let over = kept.len().saturating_sub(STDERR_KEPT);
                kept.drain(..over);
            }
        })
        .ok();
    (kept, reader)
}

/// The last line a server wrote to its stderr that says something, if any:
/// a line of text, not too long for the status bar.
fn last_said(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(|line| without_colors(line).trim().to_string())
        .rfind(|line| !line.is_empty())?;
    let mut said: String = line.chars().take(200).collect();
    if line.chars().count() > 200 {
        said.push('…');
    }
    Some(said)
}

/// `line` without its terminal colors (`ESC [ … m`, and the other
/// sequences of that form) and other control characters.
fn without_colors(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.clone().next() == Some('[') {
                // Parameters, then one final character from @ to ~.
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// A running language server, speaking JSON-RPC over its stdio pipes.
pub struct LspClient {
    /// Its process. (`None`: the server of a scenario, a thread. See
    /// `connect`.)
    child: Option<Child>,
    /// What goes to the server, for the thread that writes it (see
    /// `crate::writer`): a server that does not read must not hold up
    /// the window.
    writer: Sender<Vec<u8>>,
    /// Incoming messages from the reader thread. `Err`/disconnected means
    /// the server exited (EOF on stdout closes the sender).
    rx: Receiver<Value>,
    /// Sender kept alive so the reader thread's channel stays open.
    _tx: Sender<Value>,
    next_id: i64,
    /// The server accepts edits as ranges (`TextDocumentSyncKind.Incremental`)
    /// rather than needing the whole text after every change.
    incremental_sync: bool,
    /// Characters after which the server wants to be asked for completions
    /// (`.`, `:` …), besides letters.
    completion_triggers: Vec<String>,
    /// Characters after which the server wants to be asked which
    /// parameter of a call is being typed (`(`, `,`).
    signature_triggers: Vec<String>,
    /// Whether the server gives inlay hints.
    inlay_hints: bool,
    /// Whether the server formats part of a document.
    range_formatting: bool,
    /// Messages that arrived while `wait_for` was waiting for another;
    /// the next `drain` returns them first.
    backlog: Vec<Value>,
}

/// One entry of a completion list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    /// What the list shows.
    pub label: String,
    /// More about the entry (a type, a signature), if the server says.
    pub detail: Option<String>,
    /// What the server wants entries ordered by, and matched against what
    /// was typed; both default to the label.
    pub sort_text: String,
    pub filter_text: String,
    /// The text to insert when the entry is picked — a snippet, with
    /// places to fill in, if `snippet` says so.
    pub new_text: String,
    pub snippet: bool,
    /// Where the text being completed starts, if the server says: a line
    /// and a column in UTF-16 units. `new_text` replaces from there to the
    /// cursor.
    pub edit_start: Option<(usize, usize)>,
}

impl LspClient {
    /// Spawn `program` and perform the initialize handshake. `options`
    /// are the server's own (`initializationOptions`; null: none).
    /// `wake` is called after every inbound message — the UI uses it to wake
    /// the event loop (winit proxy) so async diagnostics trigger a redraw.
    /// A program that is not installed is `NotInstalled`; one that starts
    /// and fails says why, with the end of its stderr.
    pub(crate) fn spawn<F>(
        program: &str,
        args: &[&str],
        options: Value,
        root_uri: &str,
        wake: F,
    ) -> Result<LspClient, StartFailure>
    where
        F: Fn() + Send + 'static,
    {
        let mut child = crate::platform::command(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => StartFailure::NotInstalled,
                _ => StartFailure::Failed(format!("could not be started: {err}")),
            })?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(StartFailure::Failed(
                "could not be started: no pipes".into(),
            ));
        };
        let (stderr, reader) = keep_end_of(stderr);
        Self::connect(stdout, stdin, Some(child), options, root_uri, wake).map_err(|failure| {
            // What it wrote last, once it is all there: the server is gone
            // (the failed client has ended it), and with it its stderr.
            if let Some(reader) = reader {
                let until = std::time::Instant::now() + std::time::Duration::from_millis(500);
                while !reader.is_finished() && std::time::Instant::now() < until {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            let said = stderr.lock().ok().and_then(|kept| last_said(&kept));
            match (failure, said) {
                (StartFailure::Failed(why), Some(said)) => {
                    StartFailure::Failed(format!("{why}: {said}"))
                }
                (failure, _) => failure,
            }
        })
    }

    /// Perform the initialize handshake with the server that writes to
    /// `output` and reads from `input`: those of the process `child`, or
    /// any others (see `app::toy_server`). `Failed` if it does not answer.
    pub(crate) fn connect<F>(
        output: impl Read + Send + 'static,
        input: impl Write + Send + 'static,
        child: Option<Child>,
        options: Value,
        root_uri: &str,
        wake: F,
    ) -> Result<LspClient, StartFailure>
    where
        F: Fn() + Send + 'static,
    {
        let writer = crate::writer::start(input);

        // Reader thread: framing loop -> channel -> wake the UI.
        let (tx, rx) = mpsc::channel();
        let tx_thread = tx.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output);
            loop {
                let msg = match read_message(&mut reader) {
                    Incoming::Message(msg) => msg,
                    // (One message that cannot be read is not the end of
                    // the server: the next one may be.)
                    Incoming::Unreadable => continue,
                    Incoming::End => break,
                };
                trace("<-", &msg);
                if tx_thread.send(msg).is_err() {
                    break; // UI went away
                }
                wake();
            }
        });

        let mut client = LspClient {
            child,
            writer,
            rx,
            _tx: tx,
            next_id: 1,
            incremental_sync: false,
            completion_triggers: Vec::new(),
            signature_triggers: Vec::new(),
            inlay_hints: false,
            range_formatting: false,
            backlog: Vec::new(),
        };
        client
            .initialize(root_uri, options)
            .map_err(StartFailure::Failed)?;
        Ok(client)
    }

    /// The `initialize` request + `initialized` notification. It waits
    /// for the server's answer, up to ten seconds: servers are started on
    /// a thread of their own (`open_in_server`).
    fn initialize(&mut self, root_uri: &str, options: Value) -> Result<(), String> {
        let mut params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {
                "workspace": {
                    "symbol": {},
                    // Commands of the server's may change the text: they
                    // ask us to (`workspace/applyEdit`).
                    "applyEdit": true,
                    "workspaceEdit": { "documentChanges": true },
                    "executeCommand": {},
                    // "Ask for the hints again": analysis has caught up.
                    "inlayHint": { "refreshSupport": true },
                },
                "textDocument": {
                    "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                    "synchronization": { "didSave": true },
                    "publishDiagnostics": { "relatedInformation": true },
                    "completion": {
                        "completionItem": { "snippetSupport": true },
                        "contextSupport": true,
                    },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "definition": { "linkSupport": true },
                    "references": {},
                    "inlayHint": {},
                    "formatting": {},
                    "rangeFormatting": {},
                    // Actions with their changes spelled out (not left
                    // for a second request to fill in).
                    "codeAction": {
                        "codeActionLiteralSupport": {
                            "codeActionKind": { "valueSet": [
                                "", "quickfix", "refactor", "refactor.extract",
                                "refactor.inline", "refactor.rewrite", "source",
                                "source.organizeImports",
                            ] },
                        },
                        "isPreferredSupport": true,
                        "disabledSupport": true,
                    },
                    "rename": { "prepareSupport": false },
                    "signatureHelp": {
                        "signatureInformation": {
                            "documentationFormat": ["markdown", "plaintext"],
                            "parameterInformation": { "labelOffsetSupport": true },
                            "activeParameterSupport": true,
                        },
                        "contextSupport": false,
                    },
                }
            },
        });
        if !options.is_null() {
            params["initializationOptions"] = options;
        }
        let result = self.request("initialize", params)?;
        self.incremental_sync = wants_incremental_sync(&result);
        self.completion_triggers =
            result["capabilities"]["completionProvider"]["triggerCharacters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(String::from))
                .collect();
        // (`true`, or an object of options.)
        let hints = &result["capabilities"]["inlayHintProvider"];
        self.inlay_hints = hints.is_object() || *hints == true;
        let ranges = &result["capabilities"]["documentRangeFormattingProvider"];
        self.range_formatting = ranges.is_object() || *ranges == true;
        let signatures = &result["capabilities"]["signatureHelpProvider"];
        self.signature_triggers = ["triggerCharacters", "retriggerCharacters"]
            .iter()
            .filter_map(|key| signatures[key].as_array())
            .flatten()
            .filter_map(|c| c.as_str().map(String::from))
            .collect();
        self.notify("initialized", json!({})).ok();
        Ok(())
    }

    /// Send a document to the server (full sync).
    pub fn did_open(&mut self, uri: &str, language_id: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": 1,
                    "text": text,
                }
            }),
        )
        .ok();
    }

    /// Full-text change notification. `version` must increase monotonically.
    pub fn did_change(&mut self, uri: &str, version: i64, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }],
            }),
        )
        .ok();
    }

    /// Whether the server takes `did_change_ranges` (otherwise it needs the
    /// full text, via `did_change`).
    pub fn incremental_sync(&self) -> bool {
        self.incremental_sync
    }

    /// Incremental change notification: just the edits, oldest first. Only
    /// for servers with `incremental_sync`. `version` must increase
    /// monotonically.
    pub fn did_change_ranges(&mut self, uri: &str, version: i64, changes: &[Change]) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": content_changes(changes),
            }),
        )
        .ok();
    }

    /// Does typing `c` call for completions, by the server's own list?
    pub fn is_completion_trigger(&self, c: char) -> bool {
        let mut buf = [0u8; 4];
        let c: &str = c.encode_utf8(&mut buf);
        self.completion_triggers.iter().any(|t| t == c)
    }

    /// Ask for completions at a position (`character` in UTF-16 units).
    /// `trigger` is the trigger character that was just typed, if that is
    /// why we ask. The answer arrives later among `drain`'s messages, as a
    /// response carrying the returned id; `parse_completions` reads it.
    pub fn completion(
        &mut self,
        uri: &str,
        line: usize,
        character: usize,
        trigger: Option<char>,
    ) -> Option<i64> {
        let context = match trigger {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c.to_string() }),
            None => json!({ "triggerKind": 1 }),
        };
        self.send_request(
            "textDocument/completion",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "context": context,
            }),
        )
    }

    /// Ask what the server knows about the symbol at a position
    /// (`character` in UTF-16 units). The answer arrives like a
    /// completion's; `parse_hover` reads it.
    pub fn hover(&mut self, uri: &str, line: usize, character: usize) -> Option<i64> {
        self.position_request("textDocument/hover", uri, line, character)
    }

    /// Ask where the symbol at a position is defined. `parse_locations`
    /// reads the answer.
    pub fn definition(&mut self, uri: &str, line: usize, character: usize) -> Option<i64> {
        self.position_request("textDocument/definition", uri, line, character)
    }

    /// Ask where the symbol at a position is used, its definition
    /// included. `parse_locations` reads the answer.
    pub fn references(&mut self, uri: &str, line: usize, character: usize) -> Option<i64> {
        self.send_request(
            "textDocument/references",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "context": { "includeDeclaration": true },
            }),
        )
    }

    /// Ask what has to change for the symbol at a position to be called
    /// `new_name`. `parse_workspace_edit` reads the answer.
    pub fn rename(
        &mut self,
        uri: &str,
        line: usize,
        character: usize,
        new_name: &str,
    ) -> Option<i64> {
        self.send_request(
            "textDocument/rename",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
                "newName": new_name,
            }),
        )
    }

    /// Ask which call a position is in the arguments of, and which
    /// parameter is being typed. `parse_signature_help` reads the answer.
    pub fn signature_help(&mut self, uri: &str, line: usize, character: usize) -> Option<i64> {
        self.position_request("textDocument/signatureHelp", uri, line, character)
    }

    /// Ask how the document should be laid out, given how it indents.
    /// `parse_text_edits` reads the answer.
    pub fn formatting(&mut self, uri: &str, tab_size: usize, spaces: bool) -> Option<i64> {
        self.send_request(
            "textDocument/formatting",
            json!({
                "textDocument": { "uri": uri },
                "options": { "tabSize": tab_size, "insertSpaces": spaces },
            }),
        )
    }

    /// Does the server format part of a document?
    pub fn has_range_formatting(&self) -> bool {
        self.range_formatting
    }

    /// Ask how the text from `start` to `end` (each a line and a UTF-16
    /// character) should be laid out. `parse_text_edits` reads the answer.
    pub fn range_formatting(
        &mut self,
        uri: &str,
        start: (usize, usize),
        end: (usize, usize),
        tab_size: usize,
        spaces: bool,
    ) -> Option<i64> {
        self.send_request(
            "textDocument/rangeFormatting",
            json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": start.0, "character": start.1 },
                    "end": { "line": end.0, "character": end.1 },
                },
                "options": { "tabSize": tab_size, "insertSpaces": spaces },
            }),
        )
    }

    /// Ask what can be done about the text from `start` to `end` (each a
    /// line and a UTF-16 character) and the `diagnostics` reported there.
    /// `parse_code_actions` reads the answer.
    pub fn code_actions(
        &mut self,
        uri: &str,
        start: (usize, usize),
        end: (usize, usize),
        diagnostics: &[Value],
    ) -> Option<i64> {
        self.send_request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": start.0, "character": start.1 },
                    "end": { "line": end.0, "character": end.1 },
                },
                "context": { "diagnostics": diagnostics },
            }),
        )
    }

    /// Ask for everything a document defines: functions, types, fields.
    /// `parse_symbols` reads the answer.
    pub fn document_symbols(&mut self, uri: &str) -> Option<i64> {
        self.send_request(
            "textDocument/documentSymbol",
            json!({ "textDocument": { "uri": uri } }),
        )
    }

    /// Does the server give inlay hints?
    pub fn has_inlay_hints(&self) -> bool {
        self.inlay_hints
    }

    /// Ask for the inlay hints of the document up to `end`, a (line,
    /// character) position that must be in the document (servers refuse
    /// a range that reaches past its end). `parse_inlay_hints` reads the
    /// answer.
    pub fn inlay_hints(&mut self, uri: &str, end: (usize, usize)) -> Option<i64> {
        self.send_request(
            "textDocument/inlayHint",
            json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": end.0, "character": end.1 },
                },
            }),
        )
    }

    /// Ask for what the project defines whose name matches `query`.
    /// `parse_symbols` reads the answer.
    pub fn workspace_symbols(&mut self, query: &str) -> Option<i64> {
        self.send_request("workspace/symbol", json!({ "query": query }))
    }

    /// Wait for the answer to request `id`, for as long as `timeout`.
    /// For the few questions whose answer the user is waiting for with
    /// nothing else to do (formatting before a save). Other messages that
    /// arrive meanwhile are kept for `drain`.
    pub fn wait_for(&mut self, id: i64, timeout: std::time::Duration) -> Option<Value> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(std::time::Instant::now())?;
            let msg = self.rx.recv_timeout(left).ok()?;
            if msg.get("method").is_none() && msg["id"].as_i64() == Some(id) {
                return Some(msg);
            }
            self.backlog.push(msg);
        }
    }

    /// Does typing `c` call for signature help, by the server's own list?
    pub fn is_signature_trigger(&self, c: char) -> bool {
        let mut buf = [0u8; 4];
        let c: &str = c.encode_utf8(&mut buf);
        self.signature_triggers.iter().any(|t| t == c)
    }

    fn position_request(
        &mut self,
        method: &str,
        uri: &str,
        line: usize,
        character: usize,
    ) -> Option<i64> {
        self.send_request(
            method,
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character },
            }),
        )
    }

    /// Send a request without waiting: returns its id, which the response
    /// (a message with that `id` and no `method`) will carry.
    fn send_request(&mut self, method: &str, params: Value) -> Option<i64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .ok()?;
        Some(id)
    }

    /// Answer a request the *server* made (a message with both `id` and
    /// `method`) with `result` — `null` for those we do nothing about: a
    /// server may wait for the answer.
    pub fn respond(&mut self, id: &Value, result: Value) {
        let _ = self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    /// Have the server run a command of its own (one a code action named).
    /// Nothing is made of the answer: what the command changes, the server
    /// asks us to change.
    pub fn execute_command(&mut self, command: &str, arguments: &Value) -> Option<i64> {
        self.send_request(
            "workspace/executeCommand",
            json!({ "command": command, "arguments": arguments }),
        )
    }

    /// Tell the language server that a request's result is no longer needed.
    pub fn cancel_request(&mut self, id: i64) {
        self.notify("$/cancelRequest", json!({ "id": id })).ok();
    }

    /// The document was written to its file.
    pub fn did_save(&mut self, uri: &str) {
        self.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": uri } }),
        )
        .ok();
    }

    /// Forget a document (called when its tab closes).
    pub fn did_close(&mut self, uri: &str) {
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        )
        .ok();
    }

    /// Non-blocking drain of everything the server has sent so far.
    pub fn drain(&mut self) -> Vec<Value> {
        let mut out = std::mem::take(&mut self.backlog);
        while let Ok(msg) = self.rx.try_recv() {
            out.push(msg);
        }
        out
    }

    /// Send a JSON-RPC request and block until the matching response.
    /// Only used for `initialize`; the UI loop never blocks on requests.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        // (Its errors follow the server's name: "csharp-ls exited at start".)
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .map_err(|_| "stopped reading at start".to_string())?;

        // Skip notifications until the response with our id arrives.
        // (recv with a timeout guard so a confused server can't hang us,
        // and in short steps, so that a server that has exited — rustup's
        // `rust-analyzer` without the component, say — is given up on at
        // once rather than after the whole wait.)
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut exited_at: Option<Instant> = None;
        loop {
            let msg = match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("closed its output at start".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    // (What it wrote before exiting may still be on its way.)
                    match exited_at {
                        Some(at) if now >= at + Duration::from_millis(200) => {
                            return Err("exited at start".into());
                        }
                        None if self
                            .child
                            .as_mut()
                            .is_some_and(|child| matches!(child.try_wait(), Ok(Some(_)))) =>
                        {
                            exited_at = Some(now);
                        }
                        _ => {}
                    }
                    if now >= deadline {
                        return Err("did not answer in 10 seconds".into());
                    }
                    continue;
                }
            };
            if msg.get("id").and_then(Value::as_i64) == Some(id) {
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    /// Send a fire-and-forget notification.
    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    /// Frame + write one message.
    fn send(&mut self, msg: &Value) -> Result<(), String> {
        trace("->", msg);
        // (Written by a thread: see `crate::writer`.)
        self.writer
            .send(frame(msg))
            .map_err(|_| "the server no longer reads".to_string())
    }
}

/// A message as it goes over the wire: its length, then the JSON.
pub(crate) fn frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// With `LIGHTED_LSP_LOG` set, print the start of every message exchanged
/// with the server to stderr — the first thing to look at when diagnostics
/// don't show up.
fn trace(direction: &str, msg: &Value) {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("LIGHTED_LSP_LOG").is_some());
    if *ENABLED {
        let text: String = msg.to_string().chars().take(240).collect();
        eprintln!("lsp {direction} {text}");
    }
}

/// What a server says about a symbol: Markdown text, and which stretch of
/// the document it is about, if the server said (start and end as line
/// and UTF-16 character).
#[derive(Debug, Clone, PartialEq)]
pub struct Hover {
    pub markdown: String,
    pub range: Option<((usize, usize), (usize, usize))>,
}

/// A place in a file (`character` in UTF-16 units), and where the
/// stretch of text that starts there ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    pub uri: String,
    pub line: usize,
    pub character: usize,
    pub end: (usize, usize),
}

/// One change to a file: the text from `start` to `end` (each a line and
/// a UTF-16 character) becomes `new_text`.
#[derive(Debug, Clone, PartialEq)]
pub struct TextEdit {
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub new_text: String,
}

/// Something a server offers to do: a fix for a problem, a rewrite.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeAction {
    pub title: String,
    /// The changes it makes, file by file (as URIs).
    pub edits: Vec<(String, Vec<TextEdit>)>,
    /// What the server is to do then, if anything: a command of its own,
    /// by name, and that command's arguments. (What it changes in the
    /// text comes back as a `workspace/applyEdit` request.)
    pub command: Option<(String, Value)>,
}

/// Something a file defines: a function, a type, a field.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    /// What it is, in a word (`function`, `struct`).
    pub kind: &'static str,
    /// What it is part of (a type, a module), if anything.
    pub container: Option<String>,
    /// Where its name is.
    pub location: Location,
}

/// The call the cursor is in the arguments of.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    /// The whole signature, as the server writes it.
    pub label: String,
    /// The byte range of `label` naming the parameter being typed.
    pub parameter: Option<std::ops::Range<usize>>,
    /// What the server says about the function (Markdown).
    pub documentation: Option<String>,
}

/// Something the server adds to the text for the reader: the type of a
/// variable, the name of a parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub line: usize,
    /// In UTF-16 units.
    pub character: usize,
    /// The text, with the space the server wants around it.
    pub text: String,
}

/// The hints in the `result` of a `textDocument/inlayHint` response, in
/// document order.
pub fn parse_inlay_hints(result: &Value) -> Vec<InlayHint> {
    let mut hints: Vec<InlayHint> = result
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|hint| {
            let (line, character) = position(&hint["position"])?;
            // The label is a string, or a list of parts with a value each.
            let label = match &hint["label"] {
                Value::String(label) => label.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|part| part["value"].as_str())
                    .collect(),
                _ => return None,
            };
            let label = label.replace(['\n', '\t'], " ");
            if label.trim().is_empty() {
                return None;
            }
            let pad = |key: &str| if hint[key] == true { " " } else { "" };
            Some(InlayHint {
                line,
                character,
                text: format!("{}{label}{}", pad("paddingLeft"), pad("paddingRight")),
            })
        })
        .collect();
    hints.sort_by_key(|hint| (hint.line, hint.character));
    hints
}

/// A `Position` object as (line, character).
fn position(value: &Value) -> Option<(usize, usize)> {
    Some((
        value.get("line")?.as_u64()? as usize,
        value.get("character")?.as_u64()? as usize,
    ))
}

/// The hover text from the `result` of a `textDocument/hover` response,
/// in any of the forms the protocol allows: a `MarkupContent`, a string, a
/// `{ language, value }` code snippet, or a list of the latter two. `None`
/// when the server has nothing to say.
pub fn parse_hover(result: &Value) -> Option<Hover> {
    fn part(value: &Value) -> Option<String> {
        if let Some(text) = value.as_str() {
            return Some(text.to_string());
        }
        let text = value.get("value")?.as_str()?;
        Some(match value.get("language").and_then(Value::as_str) {
            Some(language) => format!("```{language}\n{text}\n```"),
            None => text.to_string(),
        })
    }
    let contents = result.get("contents")?;
    let markdown = match contents.as_array() {
        Some(parts) => parts
            .iter()
            .filter_map(part)
            .filter(|p| !p.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        None => part(contents)?,
    };
    let markdown = markdown.trim().to_string();
    if markdown.is_empty() {
        return None;
    }
    let range = result
        .get("range")
        .and_then(|range| Some((position(range.get("start")?)?, position(range.get("end")?)?)));
    Some(Hover { markdown, range })
}

/// The places in the `result` of a `textDocument/definition` response: one
/// `Location`, a list of them, or a list of `LocationLink`s.
pub fn parse_locations(result: &Value) -> Vec<Location> {
    fn one(value: &Value) -> Option<Location> {
        let (uri, range) = match value.get("targetUri") {
            Some(uri) => (
                uri,
                value
                    .get("targetSelectionRange")
                    .or_else(|| value.get("targetRange"))?,
            ),
            None => (value.get("uri")?, value.get("range")?),
        };
        let (line, character) = position(range.get("start")?)?;
        Some(Location {
            uri: uri.as_str()?.to_string(),
            line,
            character,
            end: range
                .get("end")
                .and_then(position)
                .unwrap_or((line, character)),
        })
    }
    match result.as_array() {
        Some(list) => list.iter().filter_map(one).collect(),
        None => one(result).into_iter().collect(),
    }
}

/// A list of `TextEdit`s, such as the `result` of a
/// `textDocument/formatting` response.
pub fn parse_text_edits(list: &Value) -> Vec<TextEdit> {
    let one = |edit: &Value| {
        let range = edit.get("range")?;
        Some(TextEdit {
            start: position(range.get("start")?)?,
            end: position(range.get("end")?)?,
            new_text: edit.get("newText")?.as_str()?.to_string(),
        })
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(one)
        .collect()
}

/// The changes in the `result` of a `textDocument/rename` response, file
/// by file (as URIs): a `WorkspaceEdit`, with its changes either as a map
/// `changes` or as a list `documentChanges`. (Creating, renaming and
/// deleting files, which the latter may also ask for, is left out.)
pub fn parse_workspace_edit(result: &Value) -> Vec<(String, Vec<TextEdit>)> {
    let edits = parse_text_edits;
    let mut files: Vec<(String, Vec<TextEdit>)> = Vec::new();
    let mut add = |uri: &str, more: Vec<TextEdit>| {
        if more.is_empty() {
            return;
        }
        match files.iter_mut().find(|(known, _)| known == uri) {
            Some((_, list)) => list.extend(more),
            None => files.push((uri.to_string(), more)),
        }
    };
    if let Some(changes) = result.get("changes").and_then(Value::as_object) {
        for (uri, list) in changes {
            add(uri, edits(list));
        }
    }
    for change in result
        .get("documentChanges")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(uri) = change["textDocument"]["uri"].as_str() {
            add(uri, edits(&change["edits"]));
        }
    }
    files
}

/// The versions of the documents a `WorkspaceEdit` was worked out for,
/// where it says (in `documentChanges`; `null` is "whatever it is now"):
/// by URI, the version the server was last told of the text it read.
pub fn workspace_edit_versions(edit: &Value) -> Vec<(String, i64)> {
    let changes = edit.get("documentChanges").and_then(Value::as_array);
    changes
        .into_iter()
        .flatten()
        .filter_map(|change| {
            let document = &change["textDocument"];
            Some((
                document["uri"].as_str()?.to_string(),
                document["version"].as_i64()?,
            ))
        })
        .collect()
}

/// The actions in the `result` of a `textDocument/codeAction` response,
/// the ones the server prefers first. An entry is either an action —
/// changes, a command for the server to run after them, or both — or
/// just such a command. Left out: actions that are disabled, and those
/// that are neither.
pub fn parse_code_actions(result: &Value) -> Vec<CodeAction> {
    let command_of = |command: &Value| {
        let name = command["command"].as_str()?.to_string();
        Some((name, command.get("arguments").cloned().unwrap_or(json!([]))))
    };
    let mut actions: Vec<(bool, CodeAction)> = result
        .as_array()
        .into_iter()
        .flatten()
        .filter(|action| action.get("disabled").is_none())
        .filter_map(|action| {
            let title = action.get("title")?.as_str()?.to_string();
            // (A bare command has its name where an action has its command.)
            let (edits, command) = if action["command"].is_string() {
                (Vec::new(), command_of(action))
            } else {
                let edits = action.get("edit").map(parse_workspace_edit);
                (edits.unwrap_or_default(), command_of(&action["command"]))
            };
            let preferred = action["isPreferred"].as_bool().unwrap_or(false);
            let action = CodeAction {
                title,
                edits,
                command,
            };
            Some((preferred, action))
                .filter(|(_, action)| !action.edits.is_empty() || action.command.is_some())
        })
        .collect();
    actions.sort_by_key(|(preferred, _)| !*preferred); // stable
    actions.into_iter().map(|(_, action)| action).collect()
}

/// A `SymbolKind` in a word.
fn symbol_kind(kind: u64) -> &'static str {
    match kind {
        1 => "file",
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 => "variable",
        14 => "constant",
        19 => "object",
        20 => "key",
        22 => "variant",
        23 => "struct",
        24 => "event",
        25 => "operator",
        26 => "type",
        _ => "symbol",
    }
}

/// The symbols in the `result` of a `textDocument/documentSymbol` or
/// `workspace/symbol` response, in the server's order. `uri` is the
/// document that was asked about: the tree of `DocumentSymbol`s a server
/// may answer with (flattened here, each child after its parent) does not
/// name it. The other form is a flat list with a location each.
pub fn parse_symbols(result: &Value, uri: &str) -> Vec<Symbol> {
    fn add(value: &Value, uri: &str, container: Option<&str>, out: &mut Vec<Symbol>) {
        let Some(name) = value.get("name").and_then(Value::as_str) else {
            return;
        };
        let kind = symbol_kind(value["kind"].as_u64().unwrap_or(0));
        let range = value
            .get("selectionRange")
            .or_else(|| value.get("range"))
            .or_else(|| value["location"].get("range"));
        let start = range
            .and_then(|range| position(range.get("start")?))
            .unwrap_or((0, 0));
        let end = range
            .and_then(|range| position(range.get("end")?))
            .unwrap_or(start);
        out.push(Symbol {
            name: name.to_string(),
            kind,
            container: container
                .or_else(|| value["containerName"].as_str())
                .filter(|c| !c.is_empty())
                .map(String::from),
            location: Location {
                uri: value["location"]["uri"].as_str().unwrap_or(uri).to_string(),
                line: start.0,
                character: start.1,
                end,
            },
        });
        for child in value["children"].as_array().into_iter().flatten() {
            add(child, uri, Some(name), out);
        }
    }
    let mut out = Vec::new();
    for value in result.as_array().into_iter().flatten() {
        add(value, uri, None, &mut out);
    }
    out
}

/// The signature in the `result` of a `textDocument/signatureHelp`
/// response: the active one of those the server lists, with the parameter
/// being typed. `None` when the position is in no call.
pub fn parse_signature_help(result: &Value) -> Option<Signature> {
    let signatures = result.get("signatures")?.as_array()?;
    let index = result["activeSignature"].as_u64().unwrap_or(0) as usize;
    let signature = signatures.get(index).or_else(|| signatures.first())?;
    let label = signature.get("label")?.as_str()?.to_string();
    // The parameter is named by the signature itself or, failing that,
    // for all signatures at once.
    let active = signature
        .get("activeParameter")
        .and_then(Value::as_u64)
        .or_else(|| result["activeParameter"].as_u64())
        .unwrap_or(0) as usize;
    // Its label is a part of the signature's: given as that text, or as
    // where it starts and ends in UTF-16 units.
    let utf16_to_byte = |offset: usize| {
        let mut units = 0;
        for (byte, c) in label.char_indices() {
            if units >= offset {
                return byte;
            }
            units += c.len_utf16();
        }
        label.len()
    };
    let parameter = signature["parameters"]
        .as_array()
        .and_then(|parameters| parameters.get(active))
        .and_then(|parameter| {
            let name = parameter.get("label")?;
            if let Some(text) = name.as_str() {
                let start = label.find(text)?;
                return Some(start..start + text.len());
            }
            let start = utf16_to_byte(name.get(0)?.as_u64()? as usize);
            let end = utf16_to_byte(name.get(1)?.as_u64()? as usize);
            (start < end).then_some(start..end)
        });
    let documentation = match &signature["documentation"] {
        Value::String(text) => Some(text.clone()),
        other => other["value"].as_str().map(String::from),
    }
    .filter(|text| !text.trim().is_empty());
    Some(Signature {
        label,
        parameter,
        documentation,
    })
}

/// The file a `file://` URI names (the reverse of `path_to_uri`). `None`
/// for other kinds of URI.
pub fn uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    let encoded = uri.strip_prefix("file://")?.as_bytes();
    let hex = |byte: u8| (byte as char).to_digit(16).map(|d| d as u8);
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut i = 0;
    while i < encoded.len() {
        let escaped = (encoded[i] == b'%')
            .then(|| Some(hex(*encoded.get(i + 1)?)? << 4 | hex(*encoded.get(i + 2)?)?))
            .flatten();
        match escaped {
            Some(byte) => {
                bytes.push(byte);
                i += 3;
            }
            None => {
                bytes.push(encoded[i]);
                i += 1;
            }
        }
    }
    Some(path_of(String::from_utf8(bytes).ok()?, cfg!(windows)))
}

/// The entries in the result of a `textDocument/completion` request: either
/// a plain array of items or a list object with an `items` array.
pub fn parse_completions(result: &Value) -> Vec<CompletionItem> {
    let items = result.as_array().or_else(|| result["items"].as_array());
    items
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let label = item["label"].as_str()?.to_string();
            let text = |key: &str| item[key].as_str().map(String::from);
            // A text edit says both what to insert and where the replaced
            // text starts; it comes as `range`, or as `insert`/`replace`
            // ranges with the same start.
            let edit = &item["textEdit"];
            let start = edit["range"]["start"]
                .as_object()
                .or_else(|| edit["insert"]["start"].as_object());
            let edit_start = start.and_then(|start| {
                Some((
                    start.get("line")?.as_u64()? as usize,
                    start.get("character")?.as_u64()? as usize,
                ))
            });
            let new_text = edit["newText"]
                .as_str()
                .map(String::from)
                .or_else(|| text("insertText"))
                .unwrap_or_else(|| label.clone());
            Some(CompletionItem {
                // Format 2 is a snippet (see `snippet`).
                snippet: item["insertTextFormat"].as_u64() == Some(2),
                detail: text("detail"),
                sort_text: text("sortText").unwrap_or_else(|| label.clone()),
                filter_text: text("filterText").unwrap_or_else(|| label.clone()),
                new_text,
                edit_start,
                label,
            })
        })
        .collect()
}

/// Did the server's `initialize` result ask for incremental document sync?
/// `textDocumentSync` is either the sync kind itself or an options object
/// with a `change` field; kind 2 is "incremental".
pub(crate) fn wants_incremental_sync(initialize_result: &Value) -> bool {
    let sync = &initialize_result["capabilities"]["textDocumentSync"];
    sync.as_i64().or_else(|| sync["change"].as_i64()) == Some(2)
}

/// Edits as the `contentChanges` of an incremental `didChange`: for each,
/// the range it replaced — in the document as it was just before that edit,
/// columns in UTF-16 code units — and the new text.
fn content_changes(changes: &[Change]) -> Value {
    changes
        .iter()
        .map(|change| {
            json!({
                "range": {
                    "start": { "line": change.start.line, "character": change.start_utf16 },
                    "end": { "line": change.old_end.line, "character": change.old_end_utf16 },
                },
                "text": change.inserted,
            })
        })
        .collect()
}

impl Drop for LspClient {
    fn drop(&mut self) {
        // Best-effort polite shutdown, then make sure the process is gone.
        let _ = self.notify("exit", json!({}));
        // (A server without a process ends with its input.)
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// What reading the server's output gave.
#[derive(Debug, PartialEq)]
pub(crate) enum Incoming {
    Message(Value),
    /// Something that is no message: passed over.
    Unreadable,
    /// The output has ended (the server exited), or lost its footing.
    End,
}

/// The longest message taken from a server. (One that says it sends more
/// has lost count: the bytes would be set aside before they are read.)
const MAX_MESSAGE: usize = 256 << 20;

/// Read one framed JSON-RPC message from the server's stdout.
///
/// A body that is not JSON is passed over, and the reading goes on with
/// the next message. It used to end there, without a word: one message a
/// server cut in the middle of a character pair (which JavaScript's
/// strings allow, and JSON's reader refuses) was the last one read, and
/// the server, its output no longer taken, stopped reading in turn.
pub(crate) fn read_message(reader: &mut BufReader<impl Read>) -> Incoming {
    // Headers: read lines until the empty separator line.
    let mut length = None;
    loop {
        let mut line = Vec::new();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return Incoming::End,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(value) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        // (An empty line with no header before it: the next line may be one.)
        return Incoming::Unreadable;
    };
    if length > MAX_MESSAGE {
        return Incoming::End;
    }
    let mut buf = vec![0u8; length];
    if reader.read_exact(&mut buf).is_err() {
        return Incoming::End;
    }
    match serde_json::from_slice(&buf) {
        Ok(message) => Incoming::Message(message),
        Err(_) => Incoming::Unreadable,
    }
}

/// Parse a `publishDiagnostics` notification's params into `Diagnostic`s.
pub fn parse_diagnostics(params: &Value) -> Vec<Diagnostic> {
    params["diagnostics"]
        .as_array()
        .map(|diags| {
            diags
                .iter()
                .filter_map(|d| {
                    Some(Diagnostic {
                        start_line: d["range"]["start"]["line"].as_u64()? as usize,
                        start_char: d["range"]["start"]["character"].as_u64()? as usize,
                        end_line: d["range"]["end"]["line"].as_u64()? as usize,
                        end_char: d["range"]["end"]["character"].as_u64()? as usize,
                        severity: d["severity"].as_u64().unwrap_or(1) as u8,
                        message: d["message"].as_str()?.to_string(),
                        raw: d.clone(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Convert a filesystem path to a `file://` URI (LSP's document identifier).
/// A relative path is taken from the current directory; symlinks are
/// resolved when the file exists, so the same file always gets the same
/// URI; bytes that may not appear in a URI path are percent-encoded.
pub fn path_to_uri(path: &std::path::Path) -> String {
    let absolute = crate::platform::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    uri_of(&absolute.to_string_lossy(), cfg!(windows))
}

/// The `file://` URI of the absolute path `path`. `windows`: it is a
/// Windows path, `C:\a` (`file:///C:/a`) or `\\server\share`
/// (`file://server/share`).
fn uri_of(path: &str, windows: bool) -> String {
    let path = if windows {
        let slashed = path.replace('\\', "/");
        match slashed.strip_prefix("//") {
            // A share: the server is the URI's host.
            Some(share) => share.to_string(),
            None => format!("/{slashed}"),
        }
    } else {
        path.to_string()
    };
    let mut uri = String::from("file://");
    for &byte in path.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(byte as char);
            }
            b':' if windows => uri.push(':'),
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

/// The path a `file://` URI's decoded rest (what follows `file://`) names.
/// `windows`: as a Windows path, with the drive letter in capitals (as
/// lighted's own paths have it: servers often send `c:`).
fn path_of(rest: String, windows: bool) -> std::path::PathBuf {
    if !windows {
        return std::path::PathBuf::from(rest);
    }
    // (`file://localhost/C:/a` is `file:///C:/a`.)
    let rest = match rest.strip_prefix("localhost/") {
        Some(local) => format!("/{local}"),
        None => rest,
    };
    let bytes = rest.as_bytes();
    let path = if bytes.len() >= 3 && bytes[0] == b'/' && bytes[2] == b':' {
        let drive = (bytes[1] as char).to_ascii_uppercase();
        format!("{drive}{}", &rest[2..])
    } else if rest.starts_with('/') {
        rest
    } else {
        format!("//{rest}")
    };
    std::path::PathBuf::from(path.replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn completions_are_read_from_a_list_or_an_array() {
        let list = json!({
            "isIncomplete": true,
            "items": [
                { "label": "push", "detail": "fn(&mut self, T)", "sortText": "0a",
                  "textEdit": { "newText": "push",
                      "range": { "start": { "line": 3, "character": 6 },
                                 "end": { "line": 3, "character": 8 } } } },
                { "label": "len()", "filterText": "len", "insertText": "len()$0",
                  "insertTextFormat": 2 },
                { "label": "x",
                  "textEdit": { "newText": "xy",
                      "insert": { "start": { "line": 1, "character": 2 },
                                  "end": { "line": 1, "character": 3 } },
                      "replace": { "start": { "line": 1, "character": 2 },
                                   "end": { "line": 1, "character": 5 } } } },
                { "detail": "no label: skipped" },
            ],
        });
        let items = parse_completions(&list);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].label, "push");
        assert_eq!(items[0].detail.as_deref(), Some("fn(&mut self, T)"));
        assert_eq!(
            (items[0].sort_text.as_str(), items[0].filter_text.as_str()),
            ("0a", "push")
        );
        assert_eq!(items[0].edit_start, Some((3, 6)));
        assert_eq!(
            (items[1].new_text.as_str(), items[1].filter_text.as_str()),
            ("len()$0", "len")
        );
        // (That one is a snippet; the others are plain text.)
        assert_eq!(
            [items[0].snippet, items[1].snippet, items[2].snippet],
            [false, true, false]
        );
        assert_eq!(items[1].edit_start, None);
        assert_eq!(
            (items[2].new_text.as_str(), items[2].edit_start),
            ("xy", Some((1, 2)))
        );

        // The bare-array form, and things that are not completions at all.
        assert_eq!(parse_completions(&list["items"]).len(), 3);
        assert!(parse_completions(&Value::Null).is_empty());
        assert!(parse_completions(&json!({ "items": 3 })).is_empty());
    }

    #[test]
    fn sync_kind_is_read_from_either_form() {
        let kind = |sync: Value| {
            wants_incremental_sync(&json!({ "capabilities": { "textDocumentSync": sync } }))
        };
        assert!(kind(json!(2)));
        assert!(kind(json!({ "openClose": true, "change": 2 })));
        assert!(!kind(json!(1)));
        assert!(!kind(json!({ "change": 1 })));
        assert!(!kind(json!({ "openClose": true })));
        assert!(!wants_incremental_sync(&json!({ "capabilities": {} })));
    }

    /// Applies `contentChanges` to a text the way a language server does.
    fn apply_content_changes(text: &str, changes: &Value) -> String {
        let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
        // Byte index of a UTF-16 column.
        let byte = |line: &str, character: usize| {
            let mut units = 0;
            for (i, ch) in line.char_indices() {
                if units >= character {
                    return i;
                }
                units += ch.len_utf16();
            }
            line.len()
        };
        for change in changes.as_array().unwrap() {
            let at = |end: &str| {
                let pos = &change["range"][end];
                let line = pos["line"].as_u64().unwrap() as usize;
                let character = pos["character"].as_u64().unwrap() as usize;
                (line, byte(&lines[line], character))
            };
            let (start, end) = (at("start"), at("end"));
            let merged = format!(
                "{}{}{}",
                &lines[start.0][..start.1],
                change["text"].as_str().unwrap(),
                &lines[end.0][end.1..]
            );
            lines.splice(start.0..=end.0, merged.split('\n').map(String::from));
        }
        lines.join("\n")
    }

    /// A server that applies our incremental changes must end up with the
    /// editor's text — including past characters that take two UTF-16 units.
    #[test]
    fn content_changes_replay_to_the_same_text() {
        let mut editor = crate::editor::Editor::new_empty();
        editor.paste("fn main() {\n    let s = \"h\u{e9}llo \u{1f600} w\u{f6}rld\";\n}");
        let before = editor.text();
        let seen = editor.revision();

        editor.set_cursor(1, editor.lines()[1].len() - 2, false);
        editor.insert_text("!");
        editor.insert_newline();
        editor.set_cursor(0, 3, false);
        editor.set_cursor(1, 8, true);
        editor.paste("x\ny\u{1f600}z");
        editor.backspace();
        editor.undo();
        editor.move_line(1);

        let changes = content_changes(editor.changes_since(seen).unwrap());
        assert!(changes.as_array().unwrap().len() >= 5);
        assert_eq!(apply_content_changes(&before, &changes), editor.text());
    }

    /// Against the real thing: rust-analyzer must be on the PATH. Run with
    /// `cargo test rust_analyzer -- --ignored`.
    #[test]
    #[ignore]
    fn rust_analyzer_takes_incremental_changes() {
        let root = path_to_uri(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        let client = LspClient::spawn("rust-analyzer", &[], Value::Null, &root, || {})
            .expect("rust-analyzer");
        assert!(client.incremental_sync());
    }

    /// End to end against rust-analyzer: diagnostics must follow edits.
    #[test]
    #[ignore]
    fn rust_analyzer_diagnostics_follow_edits() {
        let dir = std::env::temp_dir().join(format!("lighted-lsp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let file = dir.join("src/main.rs");
        std::fs::write(&file, "fn main() {\n    let x = 1;\n}\n").unwrap();

        let mut editor = crate::editor::Editor::load(Some(&file));
        let uri = path_to_uri(&file);
        let mut client =
            LspClient::spawn("rust-analyzer", &[], Value::Null, &path_to_uri(&dir), || {})
                .expect("rust-analyzer");
        client.did_open(&uri, "rust", &editor.text());

        // Wait for a publishDiagnostics for our file matching `want`.
        let wait = |client: &mut LspClient, want: &dyn Fn(&[Diagnostic]) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while std::time::Instant::now() < deadline {
                for msg in client.drain() {
                    if msg["method"] == "textDocument/publishDiagnostics"
                        && msg["params"]["uri"] == uri.as_str()
                        && want(&parse_diagnostics(&msg["params"]))
                    {
                        return true;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        };

        let seen = editor.revision();
        editor.set_cursor(1, 13, false);
        editor.backspace(); // drop the `;` digit -> "let x = ;"
        client.did_change_ranges(&uri, 2, editor.changes_since(seen).unwrap());
        assert!(
            wait(&mut client, &|d| !d.is_empty()),
            "no diagnostics after breaking"
        );

        let seen = editor.revision();
        editor.undo();
        client.did_change_ranges(&uri, 3, editor.changes_since(seen).unwrap());
        assert!(
            wait(&mut client, &|d| d.iter().all(|d| d.severity != 1)),
            "error did not clear"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// End to end against rust-analyzer: ask for completions after `v.pu`
    /// and get `push` back, with where the completed word starts.
    #[test]
    #[ignore]
    fn rust_analyzer_completes_a_method() {
        let dir = std::env::temp_dir().join(format!("lighted-complete-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let file = dir.join("src/main.rs");
        let text = "fn main() {\n    let mut v = Vec::new();\n    v.pu\n    v.push(1);\n}\n";
        std::fs::write(&file, text).unwrap();
        let uri = path_to_uri(&file);
        let mut client =
            LspClient::spawn("rust-analyzer", &[], Value::Null, &path_to_uri(&dir), || {})
                .expect("rust-analyzer");
        assert!(client.is_completion_trigger('.'));
        assert!(!client.is_completion_trigger('x'));
        client.did_open(&uri, "rust", text);

        // The server answers "content modified" or nothing useful while it
        // is still loading the project, so ask until `push` shows up.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        let mut found = None;
        while found.is_none() && std::time::Instant::now() < deadline {
            let id = client.completion(&uri, 2, 8, None).unwrap();
            let asked = std::time::Instant::now();
            'answer: while asked.elapsed() < std::time::Duration::from_secs(5) {
                for msg in client.drain() {
                    if msg["id"].as_i64() == Some(id) && msg.get("method").is_none() {
                        found = parse_completions(&msg["result"])
                            .into_iter()
                            .find(|item| item.label.starts_with("push"));
                        break 'answer;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        std::fs::remove_dir_all(&dir).ok();
        let item = found.expect("no `push` among the completions");
        eprintln!("{item:?}");
        assert!(item.new_text.starts_with("push"));
        // `pu` starts at column 6 of line 2.
        assert_eq!(item.edit_start, Some((2, 6)));
    }

    /// End to end against rust-analyzer: hover over a call and jump to
    /// what it calls.
    #[test]
    #[ignore]
    fn rust_analyzer_describes_and_finds_a_function() {
        let dir = std::env::temp_dir().join(format!("lighted-navigate-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let file = dir.join("src/main.rs");
        let text = "/// Twice `x`.\nfn double(x: u32) -> u32 {\n    x * 2\n}\n\n\
                    fn main() {\n    let _ = double(4);\n}\n";
        std::fs::write(&file, text).unwrap();
        let uri = path_to_uri(&file);
        let mut client =
            LspClient::spawn("rust-analyzer", &[], Value::Null, &path_to_uri(&dir), || {})
                .expect("rust-analyzer");
        client.did_open(&uri, "rust", text);

        // Ask (on `double` in line 6) until the server has loaded the
        // project and gives a real answer.
        let mut answer = |ask: &mut dyn FnMut(&mut LspClient) -> Option<i64>,
                          done: &dyn Fn(&Value) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
            while std::time::Instant::now() < deadline {
                let id = ask(&mut client).unwrap();
                let asked = std::time::Instant::now();
                while asked.elapsed() < std::time::Duration::from_secs(5) {
                    for msg in client.drain() {
                        if msg["id"].as_i64() == Some(id) && done(&msg["result"]) {
                            return msg["result"].clone();
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            Value::Null
        };
        let hover = answer(&mut |c| c.hover(&uri, 6, 14), &|r| parse_hover(r).is_some());
        let places = answer(&mut |c| c.definition(&uri, 6, 14), &|r| {
            !parse_locations(r).is_empty()
        });
        let uses = answer(&mut |c| c.references(&uri, 6, 14), &|r| {
            !parse_locations(r).is_empty()
        });
        let rename = answer(&mut |c| c.rename(&uri, 6, 14, "twice"), &|r| {
            !parse_workspace_edit(r).is_empty()
        });
        let signature = answer(&mut |c| c.signature_help(&uri, 6, 19), &|r| {
            parse_signature_help(r).is_some()
        });
        let actions = answer(&mut |c| c.code_actions(&uri, (6, 8), (6, 9), &[]), &|r| {
            !parse_code_actions(r).is_empty()
        });
        let outline = answer(&mut |c| c.document_symbols(&uri), &|r| {
            !parse_symbols(r, &uri).is_empty()
        });
        let outline = parse_symbols(&outline, &uri);
        let names: Vec<&str> = outline.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["double", "main"]);
        assert_eq!((outline[0].kind, outline[0].location.line), ("function", 1));
        let found = answer(&mut |c| c.workspace_symbols("doub"), &|r| {
            !parse_symbols(r, "").is_empty()
        });
        let found = parse_symbols(&found, "");
        eprintln!("{found:?}");
        assert_eq!(found[0].name, "double");
        assert_eq!(found[0].location.uri, uri);
        let actions = parse_code_actions(&actions);
        eprintln!("{actions:?}");
        assert!(!actions.is_empty(), "no actions with changes");
        assert!(client.is_signature_trigger('('));
        std::fs::remove_dir_all(&dir).ok();

        let hover = parse_hover(&hover).expect("no hover");
        eprintln!("{hover:?}");
        assert!(hover.markdown.contains("fn double(x: u32) -> u32"));
        assert!(hover.markdown.contains("Twice"));
        assert_eq!(hover.range, Some(((6, 12), (6, 18))));
        let places = parse_locations(&places);
        eprintln!("{places:?}");
        assert_eq!(
            uri_to_path(&places[0].uri),
            crate::platform::canonicalize(&file).ok().or(Some(file))
        );
        assert_eq!((places[0].line, places[0].character), (1, 3));

        let mut uses: Vec<_> = parse_locations(&uses)
            .iter()
            .map(|place| (place.line, place.character, place.end))
            .collect();
        uses.sort();
        assert_eq!(uses, [(1, 3, (1, 9)), (6, 12, (6, 18))]);
        let rename = parse_workspace_edit(&rename);
        eprintln!("{rename:?}");
        assert_eq!(rename.len(), 1);
        assert_eq!(rename[0].0, places[0].uri);
        let mut edits = rename[0].1.clone();
        edits.sort_by_key(|edit| edit.start);
        let edit = |line, from, to| TextEdit {
            start: (line, from),
            end: (line, to),
            new_text: "twice".to_string(),
        };
        assert_eq!(edits, [edit(1, 3, 9), edit(6, 12, 18)]);
        let signature = parse_signature_help(&signature).expect("no signature");
        eprintln!("{signature:?}");
        assert_eq!(signature.label, "fn double(x: u32) -> u32");
        assert_eq!(signature.parameter, Some(10..16));
        assert!(signature.documentation.unwrap().contains("Twice"));
    }

    /// End to end against rust-analyzer (and rustfmt): a badly laid out
    /// file comes back as edits, waited for.
    #[test]
    #[ignore]
    fn rust_analyzer_formats_a_file() {
        let dir = std::env::temp_dir().join(format!("lighted-format-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let file = dir.join("src/main.rs");
        let text = "fn main() {\nlet x   = 1;\n        let _ = x;\n}\n";
        std::fs::write(&file, text).unwrap();
        let uri = path_to_uri(&file);
        let mut client =
            LspClient::spawn("rust-analyzer", &[], Value::Null, &path_to_uri(&dir), || {})
                .expect("rust-analyzer");
        client.did_open(&uri, "rust", text);
        let id = client.formatting(&uri, 4, true).unwrap();
        let answer = client.wait_for(id, std::time::Duration::from_secs(60));
        std::fs::remove_dir_all(&dir).ok();
        let answer = answer.expect("no answer");
        eprintln!("{answer}");
        let edits = parse_text_edits(&answer["result"]);
        assert!(!edits.is_empty());
        // Nothing reaches beyond the line after the last.
        assert!(edits.iter().all(|edit| edit.end <= (4, 0)));
    }

    #[test]
    fn inlay_hints_are_read_with_their_padding() {
        let result = json!([
            { "position": { "line": 2, "character": 9 }, "kind": 1,
              "label": [{ "value": ": " }, { "value": "Vec", "location": {} }, { "value": "<u8>" }] },
            { "position": { "line": 1, "character": 8 }, "kind": 2,
              "label": "count:", "paddingRight": true },
            { "position": { "line": 1, "character": 3 }, "label": "x", "paddingLeft": true },
            { "position": { "line": 5, "character": 0 }, "label": "  " },
            { "label": "nowhere" },
        ]);
        let hint = |line, character, text: &str| InlayHint {
            line,
            character,
            text: text.to_string(),
        };
        assert_eq!(
            parse_inlay_hints(&result),
            [
                hint(1, 3, " x"),
                hint(1, 8, "count: "),
                hint(2, 9, ": Vec<u8>")
            ]
        );
        assert!(parse_inlay_hints(&Value::Null).is_empty());
    }

    /// End to end against rust-analyzer: a variable's type and a
    /// parameter's name come back as hints.
    #[test]
    #[ignore]
    fn rust_analyzer_gives_inlay_hints() {
        let dir = std::env::temp_dir().join(format!("lighted-hints-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let file = dir.join("src/main.rs");
        let text = "fn twice(count: u8) -> u8 {\n    count * 2\n}\nfn main() {\n    let x = twice(4);\n    let _ = x;\n}\n";
        std::fs::write(&file, text).unwrap();
        let uri = path_to_uri(&file);
        let mut client =
            LspClient::spawn("rust-analyzer", &[], Value::Null, &path_to_uri(&dir), || {})
                .expect("rust-analyzer");
        client.did_open(&uri, "rust", text);
        // (The server answers before it has analyzed anything: ask until
        // the hints are there.)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        let mut hints = Vec::new();
        while hints.len() < 2 && std::time::Instant::now() < deadline {
            let id = client.inlay_hints(&uri, (6, 1)).unwrap();
            if let Some(answer) = client.wait_for(id, std::time::Duration::from_secs(30)) {
                eprintln!("{answer}");
                hints = parse_inlay_hints(&answer["result"]);
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        std::fs::remove_dir_all(&dir).ok();
        let hint = |line, character, text: &str| InlayHint {
            line,
            character,
            text: text.to_string(),
        };
        assert_eq!(hints, [hint(4, 9, ": u8"), hint(4, 18, "count: ")]);
    }

    #[test]
    fn hover_text_is_read_from_every_form() {
        let markup = json!({
            "contents": { "kind": "markdown", "value": "```rust\nfn f()\n```\n\nDocs." },
            "range": {
                "start": { "line": 2, "character": 4 },
                "end": { "line": 2, "character": 5 },
            },
        });
        let hover = parse_hover(&markup).unwrap();
        assert_eq!(hover.markdown, "```rust\nfn f()\n```\n\nDocs.");
        assert_eq!(hover.range, Some(((2, 4), (2, 5))));

        let string = parse_hover(&json!({ "contents": "plain" })).unwrap();
        assert_eq!((string.markdown.as_str(), string.range), ("plain", None));

        // A code snippet becomes a fenced block; list entries are joined.
        let list = json!({ "contents": [{ "language": "c", "value": "int x" }, "", "An int."] });
        assert_eq!(
            parse_hover(&list).unwrap().markdown,
            "```c\nint x\n```\n\nAn int."
        );

        // Nothing to say.
        assert_eq!(parse_hover(&Value::Null), None);
        assert_eq!(parse_hover(&json!({ "contents": "  " })), None);
        assert_eq!(parse_hover(&json!({ "contents": [] })), None);
    }

    #[test]
    fn code_actions_with_changes_are_listed_preferred_first() {
        let edit = json!({ "changes": { "file:///a.rs": [{
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 0 },
            },
            "newText": "use x;\n",
        }] } });
        let actions = parse_code_actions(&json!([
            { "title": "Extract", "kind": "refactor.extract", "edit": edit },
            { "title": "Run", "command": { "command": "x.run", "title": "Run" } },
            { "title": "Organize", "command": "x.organize", "arguments": ["file:///a.rs"] },
            { "title": "Nothing", "kind": "refactor" },
            { "title": "Both", "edit": edit, "command": { "command": "x.after", "title": "" } },
            { "title": "Import x", "kind": "quickfix", "edit": edit, "isPreferred": true },
            { "title": "Inline", "edit": edit, "disabled": { "reason": "no" } },
            { "title": "Empty", "edit": { "changes": {} } },
        ]));
        let titles: Vec<&str> = actions.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(titles, ["Import x", "Extract", "Run", "Organize", "Both"]);
        assert_eq!(actions[0].edits[0].1[0].new_text, "use x;\n");
        assert_eq!(actions[0].command, None);
        // A command for the server: of an action, or bare.
        assert_eq!(actions[2].command, Some(("x.run".to_string(), json!([]))));
        assert!(actions[2].edits.is_empty());
        assert_eq!(
            actions[3].command,
            Some(("x.organize".to_string(), json!(["file:///a.rs"])))
        );
        assert_eq!(actions[4].edits.len(), 1);
        assert_eq!(actions[4].command.as_ref().unwrap().0, "x.after");
        assert_eq!(parse_code_actions(&Value::Null), vec![]);
    }

    #[test]
    fn symbols_are_read_as_a_tree_and_as_a_list() {
        let range = |line: u64, from: u64, to: u64| {
            json!({
                "start": { "line": line, "character": from },
                "end": { "line": line, "character": to },
            })
        };
        let tree = json!([{
            "name": "Settings", "kind": 23,
            "range": range(0, 0, 40), "selectionRange": range(0, 11, 19),
            "children": [{
                "name": "zoom", "kind": 8,
                "range": range(1, 4, 13), "selectionRange": range(1, 4, 8),
            }],
        }]);
        let symbols = parse_symbols(&tree, "file:///a.rs");
        let shown: Vec<_> = symbols
            .iter()
            .map(|s| {
                (
                    s.kind,
                    s.name.as_str(),
                    s.container.as_deref(),
                    s.location.line,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("struct", "Settings", None, 0),
                ("field", "zoom", Some("Settings"), 1)
            ]
        );
        assert_eq!(symbols[0].location.uri, "file:///a.rs");
        assert_eq!(
            (symbols[0].location.character, symbols[0].location.end),
            (11, (0, 19))
        );

        let list = json!([
            { "name": "parse", "kind": 12, "containerName": "settings",
              "location": { "uri": "file:///b.rs", "range": range(7, 3, 8) } },
            { "name": "odd", "kind": 99, "location": { "uri": "file:///c.rs" } },
        ]);
        let symbols = parse_symbols(&list, "file:///a.rs");
        assert_eq!(symbols[0].kind, "function");
        assert_eq!(symbols[0].container.as_deref(), Some("settings"));
        assert_eq!(symbols[0].location.uri, "file:///b.rs");
        assert_eq!(
            (symbols[0].location.line, symbols[0].location.character),
            (7, 3)
        );
        assert_eq!((symbols[1].kind, symbols[1].location.line), ("symbol", 0));
        assert_eq!(parse_symbols(&Value::Null, ""), vec![]);
    }

    #[test]
    fn workspace_edits_are_read_from_both_forms() {
        let edit = json!({
            "range": {
                "start": { "line": 1, "character": 4 },
                "end": { "line": 1, "character": 7 },
            },
            "newText": "bar",
        });
        let expected = vec![(
            "file:///a.rs".to_string(),
            vec![TextEdit {
                start: (1, 4),
                end: (1, 7),
                new_text: "bar".to_string(),
            }],
        )];
        let map = json!({ "changes": { "file:///a.rs": [edit] } });
        assert_eq!(parse_workspace_edit(&map), expected);
        let list = json!({ "documentChanges": [
            { "textDocument": { "uri": "file:///a.rs", "version": 3 }, "edits": [edit] },
            { "kind": "rename", "oldUri": "file:///a.rs", "newUri": "file:///b.rs" },
        ] });
        assert_eq!(parse_workspace_edit(&list), expected);
        assert_eq!(parse_workspace_edit(&Value::Null), vec![]);

        // The list says which version of each document it is for; the
        // map does not, nor does a version of `null`.
        let versioned = json!({ "documentChanges": [
            { "textDocument": { "uri": "file:///a.rs", "version": 7 }, "edits": [] },
            { "textDocument": { "uri": "file:///b.rs", "version": null }, "edits": [] },
            { "kind": "create", "uri": "file:///c.rs" },
        ] });
        assert_eq!(
            workspace_edit_versions(&versioned),
            vec![("file:///a.rs".to_string(), 7)]
        );
        assert_eq!(workspace_edit_versions(&map), vec![]);
    }

    #[test]
    fn the_active_signature_and_parameter_are_found() {
        // Parameters as offsets (UTF-16) into the label.
        let help = json!({
            "signatures": [{
                "label": "fn größe(a: i32, b: &str) -> u32",
                "documentation": { "kind": "markdown", "value": "Measures." },
                "parameters": [{ "label": [9, 15] }, { "label": [17, 24] }],
                "activeParameter": 1,
            }],
            "activeSignature": 0,
            "activeParameter": 0,
        });
        let signature = parse_signature_help(&help).unwrap();
        let range = signature.parameter.clone().unwrap();
        assert_eq!(&signature.label[range], "b: &str");
        assert_eq!(signature.documentation.as_deref(), Some("Measures."));
        // Parameters as text, the active one named for all signatures.
        let help = json!({
            "signatures": [
                { "label": "f()" },
                { "label": "f(x, y)", "parameters": [{ "label": "x" }, { "label": "y" }] },
            ],
            "activeSignature": 1,
            "activeParameter": 1,
        });
        let signature = parse_signature_help(&help).unwrap();
        assert_eq!(signature.label, "f(x, y)");
        assert_eq!(signature.parameter, Some(5..6));
        assert_eq!(signature.documentation, None);
        // More arguments than parameters, or no call at all.
        let help = json!({ "signatures": [{ "label": "f()" }], "activeParameter": 2 });
        assert_eq!(parse_signature_help(&help).unwrap().parameter, None);
        assert_eq!(parse_signature_help(&Value::Null), None);
        assert_eq!(parse_signature_help(&json!({ "signatures": [] })), None);
    }

    #[test]
    fn definitions_are_read_from_every_form() {
        let range = json!({
            "start": { "line": 7, "character": 3 },
            "end": { "line": 7, "character": 9 },
        });
        let location = json!({ "uri": "file:///a.rs", "range": range });
        let expected = Location {
            uri: "file:///a.rs".to_string(),
            line: 7,
            character: 3,
            end: (7, 9),
        };
        assert_eq!(parse_locations(&location), std::slice::from_ref(&expected));
        assert_eq!(
            parse_locations(&json!([location])),
            std::slice::from_ref(&expected)
        );
        // A link names the whole definition and, more precisely, its name.
        let whole = json!({
            "start": { "line": 6, "character": 0 },
            "end": { "line": 9, "character": 1 },
        });
        let link = json!([{
            "targetUri": "file:///a.rs",
            "targetRange": whole,
            "targetSelectionRange": range,
        }]);
        assert_eq!(parse_locations(&link), [expected]);
        assert!(parse_locations(&Value::Null).is_empty());
        assert!(parse_locations(&json!([])).is_empty());
    }

    #[test]
    fn a_uri_names_the_path_it_was_made_from() {
        let path = std::path::Path::new("/tmp/with space/gr\u{f6}\u{df}e #1.rs");
        let uri = path_to_uri(path);
        // (On Windows the path is on the current drive.)
        let path = std::path::absolute(path).unwrap();
        assert_eq!(uri_to_path(&uri), Some(path));
        assert_eq!(
            uri_to_path("file:///a/b%2Bc.rs").as_deref(),
            Some(std::path::Path::new("/a/b+c.rs"))
        );
        // Lowercase escapes, and a percent sign that is not one.
        assert_eq!(
            uri_to_path("file:///a%2fb%zz").as_deref(),
            Some(std::path::Path::new("/a/b%zz"))
        );
        assert_eq!(uri_to_path("untitled:Untitled-1"), None);
    }

    #[test]
    fn uris_are_absolute_and_encoded() {
        // A relative path (how `lighted src/main.rs` opens a file) must
        // still give a full URI, or the server ignores the document.
        let cwd = crate::platform::canonicalize(std::env::current_dir().unwrap()).unwrap();
        assert_eq!(
            path_to_uri(std::path::Path::new("src/main.rs")),
            format!("{}/src/main.rs", path_to_uri(&cwd))
        );
        assert!(path_to_uri(&cwd).starts_with("file:///"));
        assert_eq!(
            uri_of("/no such dir/a b#c.rs", false),
            "file:///no%20such%20dir/a%20b%23c.rs"
        );
    }

    #[test]
    fn windows_paths_have_uris_of_their_own() {
        use std::path::PathBuf;
        assert_eq!(
            uri_of(r"C:\Users\me\a b.rs", true),
            "file:///C:/Users/me/a%20b.rs"
        );
        assert_eq!(
            uri_of(r"\\server\share\a.rs", true),
            "file://server/share/a.rs"
        );
        let path = |rest: &str| path_of(rest.to_string(), true);
        assert_eq!(
            path("/C:/Users/me/a b.rs"),
            PathBuf::from(r"C:\Users\me\a b.rs")
        );
        // Servers often write the drive in lowercase.
        assert_eq!(path("/c:/a.rs"), PathBuf::from(r"C:\a.rs"));
        assert_eq!(
            path("server/share/a.rs"),
            PathBuf::from(r"\\server\share\a.rs")
        );
        assert_eq!(path("localhost/C:/a.rs"), PathBuf::from(r"C:\a.rs"));
    }

    /// A server that starts and exits at once (rustup's `rust-analyzer`
    /// without the component) is given up on at once, not after the
    /// whole wait for its answer, which holds up the window.
    #[test]
    fn a_server_that_exits_is_not_waited_for() {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("cmd", &["/c", "exit 1"])
        } else {
            ("sh", &["-c", "exit 1"])
        };
        let started = std::time::Instant::now();
        let failure = LspClient::spawn(program, args, Value::Null, "file:///", || {}).err();
        assert_eq!(
            failure,
            Some(StartFailure::Failed("exited at start".into()))
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
    }

    /// A server that is there and exits at start says why, as it wrote
    /// to its stderr: csharp-ls, started without `DOTNET_ROOT`, says "You
    /// must install .NET to run this application", and was taken for not
    /// installed.
    #[test]
    fn a_server_that_exits_at_start_says_why() {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            (
                "cmd",
                &[
                    "/c",
                    "echo starting 1>&2 & echo You must install .NET. 1>&2 & exit 131",
                ],
            )
        } else {
            (
                "sh",
                &[
                    "-c",
                    "echo starting >&2; echo 'You must install .NET.' >&2; exit 131",
                ],
            )
        };
        let failure = LspClient::spawn(program, args, Value::Null, "file:///", || {}).err();
        assert_eq!(
            failure,
            Some(StartFailure::Failed(
                "exited at start: You must install .NET.".into()
            ))
        );
    }

    #[test]
    fn a_server_not_installed_is_told_from_one_that_fails() {
        let failure = LspClient::spawn(
            "no-such-language-server",
            &[],
            Value::Null,
            "file:///",
            || {},
        );
        assert_eq!(failure.err(), Some(StartFailure::NotInstalled));
    }

    #[test]
    fn the_last_line_of_stderr_that_says_something_is_kept() {
        assert_eq!(last_said(b""), None);
        assert_eq!(last_said(b"\r\n  \n"), None);
        assert_eq!(last_said(b"one\r\ntwo\r\n\r\n").as_deref(), Some("two"));
        assert_eq!(
            last_said(b"\x1b[1;31merror:\x1b[0m no SDK\x07").as_deref(),
            Some("error: no SDK")
        );
        let long = last_said("x".repeat(300).as_bytes()).unwrap();
        assert_eq!(long.chars().count(), 201);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn reads_a_framed_message() {
        let body = r#"{"jsonrpc":"2.0","id":1}"#;
        let raw = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        let mut reader = BufReader::new(Cursor::new(raw.as_bytes()));
        let Incoming::Message(msg) = read_message(&mut reader) else {
            panic!("no message");
        };
        assert_eq!(msg["id"], 1);
    }

    #[test]
    fn a_cancelled_request_is_sent_to_the_language_server() {
        let (writer, written) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let mut client = LspClient {
            child: None,
            writer,
            rx,
            _tx: tx,
            next_id: 1,
            incremental_sync: false,
            completion_triggers: Vec::new(),
            signature_triggers: Vec::new(),
            inlay_hints: false,
            range_formatting: false,
            backlog: Vec::new(),
        };
        client.cancel_request(42);

        let bytes = written.recv().unwrap();
        let mut input = Cursor::new(bytes);
        let mut reader = BufReader::new(&mut input);
        let Incoming::Message(message) = read_message(&mut reader) else {
            panic!("the cancel notification should be a valid framed message");
        };
        assert_eq!(message["method"], "$/cancelRequest");
        assert_eq!(message["params"]["id"], 42);
        assert!(message.get("id").is_none());
    }

    #[test]
    fn two_messages_back_to_back() {
        let m1 = r#"{"a":1}"#;
        let m2 = r#"{"b":22}"#;
        let raw = format!(
            "Content-Length: {}\r\n\r\n{}\
             Content-Length: {}\r\n\r\n{}",
            m1.len(),
            m1,
            m2.len(),
            m2
        );
        let mut reader = BufReader::new(Cursor::new(raw.into_bytes()));
        assert_eq!(
            read_message(&mut reader),
            Incoming::Message(json!({"a": 1}))
        );
        assert_eq!(
            read_message(&mut reader),
            Incoming::Message(json!({"b": 22}))
        );
        assert_eq!(read_message(&mut reader), Incoming::End); // EOF
    }

    #[test]
    fn a_message_that_cannot_be_read_is_passed_over() {
        let framed = |body: &str| format!("Content-Length: {}\r\n\r\n{body}", body.len());
        // Half of a character pair, as a server cutting a string in the
        // middle of an emoji sends it: no JSON. It ended the reading, and
        // with it everything the server said afterwards.
        let cut = r#"{"label":"\ud83d"}"#;
        let raw = format!(
            "{}{}\r\n{}",
            framed(cut),
            framed("not json"),
            framed(r#"{"a":1}"#)
        );
        let mut reader = BufReader::new(Cursor::new(raw.into_bytes()));
        assert_eq!(read_message(&mut reader), Incoming::Unreadable);
        assert_eq!(read_message(&mut reader), Incoming::Unreadable);
        // (And the stray empty line.)
        assert_eq!(read_message(&mut reader), Incoming::Unreadable);
        assert_eq!(
            read_message(&mut reader),
            Incoming::Message(json!({"a": 1}))
        );
        assert_eq!(read_message(&mut reader), Incoming::End);

        // A header that is not text does not end it either.
        let mut raw = b"X-Note: \xff\xfe\r\n".to_vec();
        raw.extend_from_slice(framed(r#"{"b":2}"#).as_bytes());
        let mut reader = BufReader::new(Cursor::new(raw));
        assert_eq!(
            read_message(&mut reader),
            Incoming::Message(json!({"b": 2}))
        );

        // A length no message has, or more than there is: the end, with
        // nothing set aside for it.
        let raw = format!("Content-Length: {}\r\n\r\n{{}}", usize::MAX);
        let mut reader = BufReader::new(Cursor::new(raw.into_bytes()));
        assert_eq!(read_message(&mut reader), Incoming::End);
        let mut reader = BufReader::new(Cursor::new(b"Content-Length: 9\r\n\r\n{}".to_vec()));
        assert_eq!(read_message(&mut reader), Incoming::End);
    }

    #[test]
    fn parses_publish_diagnostics_payload() {
        let params = json!({
            "uri": "file:///tmp/x.rs",
            "diagnostics": [{
                "range": {
                    "start": {"line": 3, "character": 4},
                    "end": {"line": 3, "character": 9}
                },
                "severity": 1,
                "message": "unused variable"
            }]
        });
        let diags = parse_diagnostics(&params);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].start_line, 3);
        assert_eq!(diags[0].start_char, 4);
        assert_eq!(diags[0].severity, 1);
        assert_eq!(diags[0].message, "unused variable");
    }

    #[test]
    fn uri_from_path_has_file_scheme() {
        let uri = path_to_uri(std::path::Path::new("/tmp/example.rs"));
        assert!(uri.starts_with("file://"), "got {uri}");
        assert!(uri.ends_with("example.rs"));
    }
}
