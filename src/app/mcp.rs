//! Running the MCP tools (see `crate::mcp`): requests arrive from the
//! socket's threads, are answered here on the event loop, and the
//! language-server tools wait for their server's answer like the editor's
//! own questions do.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glyphon::Cursor;
use serde_json::{Value, json};

use crate::app::Application;
use crate::app::language::server_key;
use crate::app::review::ProposedFile;
use crate::lsp;
use crate::mcp::position::{byte_to_char, char_to_byte, utf16_to_char};
use crate::mcp::socket::{Reply, Request};

pub(super) mod refactor;

/// The most selected text given, in characters.
const MAX_SELECTION: usize = 20_000;
/// The most lines `read_buffer` gives at once.
const MAX_LINES: usize = 5_000;
/// The most lines of the terminal given at once.
const MAX_TERMINAL_LINES: usize = 2_000;
/// The most files read from disk for one answer, and the largest. (Of
/// the others no line is quoted, and columns are as the server counts.)
const MAX_FILE_READS: usize = 100;
const MAX_FILE_SIZE: u64 = 4 << 20;
/// The most places, symbols or problems given in one answer.
const MAX_ITEMS: usize = 500;
/// After this, a server's answer is no longer waited for (the bridge has
/// given up long before).
const PENDING_LIFETIME: Duration = Duration::from_secs(60);

/// What a request to a language server was for.
#[derive(Debug, Clone)]
enum Question {
    Hover,
    Definition,
    References,
    /// The symbols of the document with this URI.
    DocumentSymbols(String),
    WorkspaceSymbols,
    Signature,
    /// What renaming would change, of the text at `version`.
    Rename {
        new_name: String,
        version: refactor::Version,
    },
    /// How the document with this URI would be laid out.
    Format {
        uri: String,
        name: String,
        version: refactor::Version,
    },
    /// What the server offers to do.
    Actions {
        version: refactor::Version,
    },
    /// The server runs a code action's command: the changes it asks to
    /// make meanwhile are caught (see `refactor::Caught`) and proposed.
    Command {
        title: String,
    },
}

/// A language-server request made for a tool, waiting for its answer.
pub(crate) struct Pending {
    call_id: String,
    server: String,
    id: i64,
    question: Question,
    reply: Reply,
    asked: Instant,
}

/// A request made to a language server for a tool: the server, the
/// request's id and what it asked; or why none could be made.
type Asked = Result<(String, i64, Question), String>;

/// The lines of the files an answer names: the open documents' (by URI,
/// as indices into `Application::editors`), and those read from disk.
struct LineSource {
    open: HashMap<String, usize>,
    disk: HashMap<String, Option<Vec<String>>>,
}

/// What a `path` argument names.
enum Target {
    /// An open document, by index into `Application::editors`.
    Document(usize),
    /// A file not open in the editor.
    File(PathBuf),
}

/// A 0-based line and character as the tools give them: 1-based.
fn place(line: usize, column: usize) -> Value {
    json!({ "line": line + 1, "column": column + 1 })
}

/// The file `editor` holds, as an absolute path. (The command line may
/// have named it relative to the current directory, which the agent's
/// need not be.)
fn absolute_source(editor: &crate::editor::Editor) -> Option<PathBuf> {
    let source = Path::new(editor.source.as_deref()?);
    Some(std::path::absolute(source).unwrap_or_else(|_| source.to_path_buf()))
}

/// The lines of the file `path`, as on disk.
fn disk_lines(path: &Path) -> Option<Vec<String>> {
    let text = crate::platform::read_text(path).ok()?;
    Some(text.lines().map(String::from).collect())
}

fn severity(severity: u8) -> &'static str {
    match severity {
        1 => "error",
        2 => "warning",
        3 => "info",
        _ => "hint",
    }
}

/// A string argument.
fn string_argument<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, String> {
    arguments[name]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("`{name}` is required"))
}

/// A 1-based number argument, made 0-based.
fn line_argument(arguments: &Value, name: &str) -> Result<usize, String> {
    match arguments[name].as_u64() {
        Some(n) if n >= 1 => Ok(n as usize - 1),
        _ => Err(format!("`{name}` must be a number from 1 up")),
    }
}

impl Application {
    /// Answer the requests that have come in.
    pub(crate) fn drain_mcp(&mut self) {
        self.mcp_cancelled
            .retain(|_, at| at.elapsed() < PENDING_LIFETIME);
        self.mcp_pending
            .retain(|pending| pending.asked.elapsed() < PENDING_LIFETIME);
        // (A command that never answered catches nothing any more.)
        if !self
            .mcp_pending
            .iter()
            .any(|p| matches!(p.question, Question::Command { .. }))
        {
            self.mcp_caught = None;
        }
        while let Some(request) = self.mcp.as_ref().and_then(|listener| listener.next()) {
            let Request {
                call_id,
                tool,
                arguments,
                cwd,
                reply,
            } = request;
            if tool == "cancel_request" {
                let id = arguments["request_id"].as_str().unwrap_or_default();
                self.cancel_mcp_call(id);
                reply.send(Ok(json!({})));
                continue;
            }
            if self.mcp_cancelled.remove(&call_id).is_some() {
                continue;
            }
            let cwd = cwd.as_deref();
            // The language-server tools ask, and are answered once the
            // server is (see `mcp_response`); the others answer at once.
            // Waiting for the user's decision is answered when it comes.
            // So is the answer to a question.
            if tool == "ask_user" {
                let question = arguments["question"].as_str().unwrap_or("").trim();
                if question.is_empty() {
                    reply.send(Err("`question` is required".to_string()));
                    continue;
                }
                let choices: Vec<String> = arguments["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str())
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(String::from)
                    .collect();
                let wait = arguments["wait_seconds"].as_u64().unwrap_or(25);
                self.ask_user(
                    question.to_string(),
                    choices,
                    Duration::from_secs(wait),
                    reply,
                );
                continue;
            }
            // And so is a command's end.
            // A code action whose command the server runs is answered
            // when it has run; one with edits, at once.
            if tool == "apply_code_action" {
                match self.mcp_apply_action(&arguments) {
                    Ok(refactor::Applied::Now(answer)) => reply.send(Ok(answer)),
                    Ok(refactor::Applied::Running {
                        server,
                        id,
                        question,
                    }) => self.mcp_pending.push(Pending {
                        call_id,
                        server,
                        id,
                        question,
                        reply,
                        asked: Instant::now(),
                    }),
                    Err(why) => reply.send(Err(why)),
                }
                continue;
            }
            // A message for the agent is sent when the user sends one.
            if tool == "channel_listen" {
                self.channel_listen(arguments["after"].as_u64(), reply);
                continue;
            }
            if tool == "run_in_terminal" {
                let command = arguments["command"].as_str().unwrap_or("").to_string();
                let wait = arguments["wait_seconds"].as_u64().unwrap_or(25);
                self.run_in_terminal(command, Duration::from_secs(wait), reply);
                continue;
            }
            if tool == "command_status" {
                match arguments["id"].as_u64() {
                    Some(id) => {
                        let wait = arguments["wait_seconds"].as_u64().unwrap_or(0);
                        self.command_status(id, Duration::from_secs(wait), reply);
                    }
                    None => reply.send(Err("`id` must be a number".to_string())),
                }
                continue;
            }
            if tool == "user_answer" {
                match arguments["id"].as_u64() {
                    Some(id) => {
                        let wait = arguments["wait_seconds"].as_u64().unwrap_or(0);
                        self.user_answer(id, Duration::from_secs(wait), reply);
                    }
                    None => reply.send(Err("`id` must be a number".to_string())),
                }
                continue;
            }
            if tool == "proposal_status" {
                match arguments["id"].as_u64() {
                    Some(id) => {
                        let wait = arguments["wait_seconds"].as_u64().unwrap_or(0);
                        self.proposal_status(id, Duration::from_secs(wait), reply);
                    }
                    None => reply.send(Err("`id` must be a number".to_string())),
                }
                continue;
            }
            if tool == "format_document"
                && let Some(answer) = self.mcp_format_built_in(&arguments, cwd)
            {
                reply.send(answer);
                continue;
            }
            let asked = match tool.as_str() {
                "hover" => self.mcp_ask_at(Question::Hover, &arguments, cwd),
                "definition" => self.mcp_ask_at(Question::Definition, &arguments, cwd),
                "references" => self.mcp_ask_at(Question::References, &arguments, cwd),
                "document_symbols" => self.mcp_ask_symbols(&arguments, cwd),
                "workspace_symbols" => self.mcp_ask_workspace(&arguments, cwd),
                "signature_help" => self.mcp_ask_at(Question::Signature, &arguments, cwd),
                "rename_symbol" => self.mcp_ask_rename(&arguments, cwd),
                "format_document" => self.mcp_ask_format(&arguments, cwd),
                "code_actions" => self.mcp_ask_actions(&arguments, cwd),
                _ => {
                    reply.send(match tool.as_str() {
                        "describe" => Ok(self.mcp_describe()),
                        "come_forward" => Ok(self.come_forward()),
                        "editor_state" => Ok(self.mcp_editor_state()),
                        "read_buffer" => self.mcp_read_buffer(&arguments, cwd),
                        "diagnostics" => self.mcp_diagnostics(&arguments, cwd),
                        "terminal_output" => self.mcp_terminal_output(&arguments),
                        "show_in_editor" => self.mcp_show(&arguments, cwd),
                        "propose_change" => self.mcp_propose(&arguments, cwd),
                        other => Err(format!("unknown tool: {other}")),
                    });
                    continue;
                }
            };
            match asked {
                Ok((server, id, question)) => self.mcp_pending.push(Pending {
                    call_id,
                    server,
                    id,
                    question,
                    reply,
                    asked: Instant::now(),
                }),
                Err(why) => reply.send(Err(why)),
            }
        }
    }

    /// Stop the editor-side work belonging to one bridge call. Language
    /// server requests are cancelled on the wire; wait-only tools release
    /// their waiter. A command that has already started keeps running.
    fn cancel_mcp_call(&mut self, call_id: &str) {
        if call_id.is_empty() {
            return;
        }
        let mut kept = Vec::with_capacity(self.mcp_pending.len());
        for pending in self.mcp_pending.drain(..) {
            if pending.call_id == call_id {
                if let Some(client) = self.lsp_clients.get_mut(&pending.server) {
                    client.cancel_request(pending.id);
                }
                if matches!(pending.question, Question::Command { .. }) {
                    self.mcp_caught = None;
                }
            } else {
                kept.push(pending);
            }
        }
        self.mcp_pending = kept;

        if let Some((tool, id)) = self.cancel_waiter(call_id) {
            match tool.as_str() {
                "ask_user" => self.cancel_question(id),
                "run_in_terminal" => self.cancel_unstarted_run(id),
                _ => {}
            }
        }
        self.cancel_channel_listener(call_id);
        self.mcp_cancelled
            .insert(call_id.to_string(), Instant::now());
    }

    /// For the bridge to choose an instance by: the folder in the file
    /// tree and the files open.
    /// Another lighted was asked to open this window's folder: this window
    /// comes to the front instead (out of the taskbar, if minimized). Not
    /// a tool for agents: lighted asks it of itself (`bridge::bring_forward`).
    fn come_forward(&self) -> Value {
        if let Some(state) = self.window_state.as_ref() {
            state.window.set_minimized(false);
            state.window.focus_window();
            state.window.request_redraw();
        }
        json!({})
    }

    fn mcp_describe(&self) -> Value {
        // (With links resolved, as the bridge resolves the agent's
        // directory: a project reached through a link is still found.)
        let resolved = |path: &Path| {
            crate::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let documents: Vec<PathBuf> = self
            .editors
            .iter()
            .filter_map(absolute_source)
            .map(|path| resolved(&path))
            .collect();
        let root = self
            .window_state
            .as_ref()
            .and_then(|s| s.sidebar_root.as_deref())
            .map(resolved);
        json!({
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
            "root": root,
            "documents": documents,
        })
    }

    /// How a document is named in the tools' answers: its file, or (for a
    /// document without one) its title.
    fn mcp_name(&self, doc: usize) -> Value {
        let editor = &self.editors[doc];
        match (absolute_source(editor), &editor.preview, &editor.diff) {
            (Some(path), None, None) => json!({ "path": path }),
            _ => json!({ "title": editor.title() }),
        }
    }

    /// Is document `doc` the text of a file (or of none yet), rather than
    /// a preview or a diff?
    fn is_text_document(&self, doc: usize) -> bool {
        let editor = &self.editors[doc];
        editor.preview.is_none() && editor.diff.is_none()
    }

    pub(super) fn mcp_editor_state(&self) -> Value {
        let mut state_json = json!({
            "instance": { "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION") },
        });
        let documents: Vec<Value> = (0..self.editors.len())
            .map(|doc| {
                let editor = &self.editors[doc];
                let count = |level: u8| {
                    editor
                        .diagnostics
                        .iter()
                        .filter(|d| d.severity == level)
                        .count()
                };
                let mut entry = self.mcp_name(doc);
                entry["unsaved_changes"] = json!(editor.dirty && !editor.read_only);
                if editor.read_only {
                    entry["read_only"] = json!(true);
                }
                if editor.preview.is_some() {
                    entry["kind"] = json!("preview");
                } else if let Some(id) = editor.diff.as_ref().and_then(|d| d.proposal) {
                    entry["kind"] = json!("proposed change");
                    entry["proposal"] = json!(id);
                } else if editor.diff.is_some() {
                    entry["kind"] = json!("diff");
                }
                entry["errors"] = json!(count(1));
                entry["warnings"] = json!(count(2));
                entry
            })
            .collect();
        let Some(state) = self.window_state.as_ref() else {
            state_json["documents"] = json!(documents);
            return state_json;
        };
        state_json["project_root"] = json!(state.sidebar_root);
        if let Some((program, text)) = self.terminal_selection() {
            state_json["terminal_selection"] = json!({ "terminal": program, "text": text });
        }
        let proposals = self.pending_proposals();
        if proposals.as_array().is_some_and(|list| !list.is_empty()) {
            state_json["proposals_waiting"] = proposals;
        }
        let questions = self.waiting_questions();
        if questions.as_array().is_some_and(|list| !list.is_empty()) {
            state_json["questions_waiting"] = questions;
        }

        // The active document, with the cursor and what is in view.
        let doc = state.active_doc();
        let editor = &self.editors[doc];
        let lines = editor.lines();
        let at = |cursor: Cursor| {
            let line = cursor.line.min(lines.len() - 1);
            place(line, byte_to_char(&lines[line], cursor.index))
        };
        let mut active = self.mcp_name(doc);
        active["unsaved_changes"] = json!(editor.dirty && !editor.read_only);
        if let Some(language) = editor.syntax_path().and_then(crate::language::for_path) {
            active["language"] = json!(language.name);
        }
        active["line_count"] = json!(lines.len());
        active["cursor"] = at(editor.cursor);
        if editor.cursor != editor.anchor {
            let (start, end) = if editor.anchor < editor.cursor {
                (editor.anchor, editor.cursor)
            } else {
                (editor.cursor, editor.anchor)
            };
            let text = editor.selected_text().unwrap_or_default();
            let cut = text.chars().count() > MAX_SELECTION;
            let mut selection = json!({
                "start": at(start),
                "end": at(end),
                "text": text.chars().take(MAX_SELECTION).collect::<String>(),
            });
            if cut {
                selection["text_cut_off"] = json!(true);
            }
            active["selection"] = selection;
        }
        if !editor.extras.is_empty() {
            active["other_cursors"] = editor
                .extras
                .iter()
                .map(|&(cursor, _)| at(cursor))
                .collect();
        }
        let view = &state.views[state.active];
        let first = view.text_buffer.scroll().line.min(lines.len() - 1);
        let rows =
            crate::view::layout::visible_rows(state.text_viewport_height(), state.line_height);
        active["lines_in_view"] = json!({
            "first": first + 1,
            // (About: wrapped lines take more than one row, folded ones none.)
            "last": (first + rows.max(1)).min(lines.len()),
        });
        state_json["active"] = active;

        // The panes, left to right, with their tabs.
        let focused = state.panes.of(state.active);
        let panes: Vec<Value> = state
            .panes
            .list
            .iter()
            .enumerate()
            .map(|(index, pane)| {
                let doc_of = |view: usize| state.views.get(view).map(|v| v.doc);
                let tabs: Vec<Value> = pane
                    .tabs
                    .iter()
                    .filter_map(|&view| doc_of(view))
                    .map(|doc| self.mcp_name(doc))
                    .collect();
                json!({
                    "focused": index == focused,
                    "showing": doc_of(pane.current).map(|doc| self.mcp_name(doc)),
                    "tabs": tabs,
                })
            })
            .collect();
        state_json["panes"] = json!(panes);
        state_json["documents"] = json!(documents);
        state_json
    }

    /// What `given` names: an open document (a file, or an untitled one by
    /// its title) or a file that is not open. Relative paths are taken
    /// from `cwd`.
    fn mcp_target(&self, given: &str, cwd: Option<&Path>) -> Target {
        let path = Path::new(given);
        if !path.is_absolute()
            && let Some(doc) = (0..self.editors.len()).find(|&doc| {
                self.is_text_document(doc)
                    && self.editors[doc].source.is_none()
                    && self.editors[doc].title() == given
            })
        {
            return Target::Document(doc);
        }
        let path = match cwd {
            Some(cwd) if path.is_relative() => cwd.join(path),
            _ => path.to_path_buf(),
        };
        let uri = lsp::path_to_uri(&path);
        let open = (0..self.editors.len()).find(|&doc| {
            self.is_text_document(doc)
                && self.editors[doc]
                    .source
                    .as_deref()
                    .is_some_and(|source| lsp::path_to_uri(Path::new(source)) == uri)
        });
        match open {
            Some(doc) => Target::Document(doc),
            None => Target::File(path),
        }
    }

    fn mcp_read_buffer(&self, arguments: &Value, cwd: Option<&Path>) -> Result<Value, String> {
        let given = string_argument(arguments, "path")?;
        let Target::Document(doc) = self.mcp_target(given, cwd) else {
            return Err(format!(
                "{given} is not open in the editor; read it from disk instead"
            ));
        };
        let editor = &self.editors[doc];
        let lines = editor.lines();
        let first = match arguments.get("start_line") {
            Some(_) => line_argument(arguments, "start_line")?,
            None => 0,
        };
        if first >= lines.len() {
            return Err(format!(
                "start_line is past the end (the document has {} lines)",
                lines.len()
            ));
        }
        let last = match arguments.get("end_line") {
            Some(_) => line_argument(arguments, "end_line")?.min(lines.len() - 1),
            None => lines.len() - 1,
        };
        if last < first {
            return Err("end_line is before start_line".to_string());
        }
        let last = last.min(first + MAX_LINES - 1);
        let name =
            absolute_source(editor).map_or_else(|| editor.title(), |p| p.display().to_string());
        let mut text = format!(
            "{name}: lines {}–{} of {}",
            first + 1,
            last + 1,
            lines.len()
        );
        if editor.dirty && !editor.read_only {
            text.push_str(", with unsaved changes");
        }
        text.push('\n');
        for (n, line) in lines[first..=last].iter().enumerate() {
            text.push_str(&format!("{:>6}\t{line}\n", first + n + 1));
        }
        Ok(Value::String(text))
    }

    /// Open the document `arguments` name and put the cursor at the place
    /// they give, or select the range.
    fn mcp_show(&mut self, arguments: &Value, cwd: Option<&Path>) -> Result<Value, String> {
        if self.window_state.is_none() {
            return Err("the window is not open yet".to_string());
        }
        let given = string_argument(arguments, "path")?;
        let line = line_argument(arguments, "line")?;
        let column = match arguments.get("column") {
            Some(_) => line_argument(arguments, "column")?,
            None => 0,
        };
        let end = match arguments.get("end_line") {
            Some(_) => Some((
                line_argument(arguments, "end_line")?,
                match arguments.get("end_column") {
                    Some(_) => Some(line_argument(arguments, "end_column")?),
                    None => None,
                },
            )),
            None if arguments.get("end_column").is_some() => {
                return Err("end_column needs end_line".to_string());
            }
            None => None,
        };
        let target = self.mcp_target(given, cwd);
        if let Target::File(path) = &target
            && !path.is_file()
        {
            return Err(format!("{given} is not a file"));
        }
        // (So that Alt+- goes back to where the user was.)
        self.remember_place();
        match target {
            Target::Document(doc) => self.activate_doc(doc),
            Target::File(path) => self.open_file_transient(path),
        }
        let Some(state) = self.window_state.as_ref() else {
            return Err("the window has closed".to_string());
        };
        let editor = &self.editors[state.active_doc()];
        let lines = editor.lines();
        let at = |line: usize, column: Option<usize>| {
            let line = line.min(lines.len() - 1);
            let text = &lines[line];
            let index = column.map_or(text.len(), |column| char_to_byte(text, column));
            Cursor::new(line, index)
        };
        let start = at(line, Some(column));
        let finish = end.map_or(start, |(line, column)| at(line, column));
        let name =
            absolute_source(editor).map_or_else(|| editor.title(), |p| p.display().to_string());
        let shown = if finish == start {
            let column = byte_to_char(&lines[start.line], start.index);
            format!("{name}:{}:{}", start.line + 1, column + 1)
        } else if finish.line == start.line {
            let text = &lines[start.line];
            let (from, to) = (start.index.min(finish.index), start.index.max(finish.index));
            format!(
                "{name}, line {}, columns {}–{} selected",
                start.line + 1,
                byte_to_char(text, from) + 1,
                byte_to_char(text, to)
            )
        } else {
            format!(
                "{name}, lines {}–{} selected",
                start.line.min(finish.line) + 1,
                start.line.max(finish.line) + 1
            )
        };
        self.select_span_in_active(start, finish);
        Ok(Value::String(format!("Showing {shown}.")))
    }

    /// `propose_change`: show the edits for the user to review.
    fn mcp_propose(&mut self, arguments: &Value, cwd: Option<&Path>) -> Result<Value, String> {
        let summary = arguments["summary"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        let Some(list) = arguments["edits"].as_array().filter(|l| !l.is_empty()) else {
            return Err("`edits` must list at least one edit".to_string());
        };
        let mut files: Vec<ProposedFile> = Vec::new();
        for (n, edit) in list.iter().enumerate() {
            let text = |name: &str| {
                edit[name]
                    .as_str()
                    .map(String::from)
                    .ok_or_else(|| format!("edit {}: `{name}` is required", n + 1))
            };
            let given = text("path")?;
            let (old, new) = (text("old_text")?, text("new_text")?);
            let path = match self.mcp_target(&given, cwd) {
                Target::Document(doc) => absolute_source(&self.editors[doc])
                    .ok_or_else(|| format!("{given} is untitled: changes are proposed to files"))?,
                Target::File(path) if path.is_dir() => {
                    return Err(format!("{given} is a folder"));
                }
                Target::File(path) => std::path::absolute(&path).unwrap_or(path),
            };
            match files.iter_mut().find(|f| f.path == path) {
                Some(file) => file.edits.push((old, new)),
                None => files.push(ProposedFile {
                    path,
                    edits: vec![(old, new)],
                }),
            }
        }
        let count = files.len();
        let id = self.propose(summary, files)?;
        Ok(refactor::shown(id, count))
    }

    fn mcp_terminal_output(&mut self, arguments: &Value) -> Result<Value, String> {
        let count = match arguments.get("lines") {
            Some(_) => (line_argument(arguments, "lines")? + 1).min(MAX_TERMINAL_LINES),
            None => 100,
        };
        let shown = self.window_state.as_ref().is_some_and(|s| s.terminal.open);
        let Some(terminal) = self.terminal() else {
            return Err("The integrated terminal is not running in lighted.".to_string());
        };
        let lines = terminal.recent_lines(count);
        let (rows, cols) = terminal.size();
        let mut text = format!(
            "The terminal ({rows}×{cols}, {}): its last {} lines\n",
            if shown { "showing" } else { "hidden" },
            lines.len()
        );
        for line in lines {
            text.push_str(&line);
            text.push('\n');
        }
        Ok(Value::String(text))
    }

    /// Where to find the lines of the files an answer is about (see
    /// `lines_for_uri`).
    fn line_source(&self) -> LineSource {
        let open = (0..self.editors.len())
            .filter(|&doc| self.is_text_document(doc))
            .filter_map(|doc| {
                let source = self.editors[doc].source.as_deref()?;
                Some((lsp::path_to_uri(Path::new(source)), doc))
            })
            .collect();
        LineSource {
            open,
            disk: HashMap::new(),
        }
    }

    /// The lines of what `uri` names: the editor's, if it is open, or
    /// else the file's. Files are read on the event loop, so only so
    /// many, and none too large; for the others there are no lines.
    fn lines_for_uri<'a>(&'a self, uri: &str, source: &'a mut LineSource) -> Option<&'a [String]> {
        if let Some(&doc) = source.open.get(uri) {
            return Some(self.editors[doc].lines());
        }
        let reads = source.disk.len();
        source
            .disk
            .entry(uri.to_string())
            .or_insert_with(|| {
                let path = lsp::uri_to_path(uri)?;
                let small = std::fs::metadata(&path).ok()?.len() <= MAX_FILE_SIZE;
                (reads < MAX_FILE_READS && small)
                    .then(|| disk_lines(&path))
                    .flatten()
            })
            .as_deref()
    }

    /// A place a server named (a line and a UTF-16 character in `uri`),
    /// with the line's text.
    fn mcp_location(
        &self,
        uri: &str,
        line: usize,
        character: usize,
        source: &mut LineSource,
    ) -> Value {
        let path =
            lsp::uri_to_path(uri).map_or_else(|| uri.to_string(), |p| p.display().to_string());
        let text = self
            .lines_for_uri(uri, source)
            .and_then(|lines| lines.get(line));
        let column = text.map_or(character, |text| utf16_to_char(text, character));
        let mut entry = json!({ "path": path });
        entry["line"] = json!(line + 1);
        entry["column"] = json!(column + 1);
        if let Some(text) = text {
            entry["text"] = json!(text.trim().chars().take(200).collect::<String>());
        }
        entry
    }

    fn mcp_diagnostics(&self, arguments: &Value, cwd: Option<&Path>) -> Result<Value, String> {
        let only = match arguments["path"].as_str().filter(|p| !p.is_empty()) {
            Some(given) => Some(match self.mcp_target(given, cwd) {
                Target::Document(doc) => match &self.editors[doc].source {
                    Some(source) => lsp::path_to_uri(Path::new(source)),
                    None => {
                        return Ok(
                            json!({ "files": [], "note": "an untitled document is analyzed by no language server" }),
                        );
                    }
                },
                Target::File(path) => lsp::path_to_uri(&path),
            }),
            None => None,
        };
        let least = match arguments["min_severity"].as_str() {
            None | Some("hint") => 4,
            Some("info") => 3,
            Some("warning") => 2,
            Some("error") => 1,
            Some(other) => return Err(format!("unknown severity: {other}")),
        };
        let mut uris: Vec<&String> = self
            .problems
            .keys()
            .filter(|uri| only.as_ref().is_none_or(|only| only == *uri))
            .collect();
        uris.sort();
        let mut source = self.line_source();
        let mut files = Vec::new();
        let mut total = 0;
        let mut cut = false;
        for uri in uris {
            let mut problems = Vec::new();
            for diagnostic in &self.problems[uri] {
                if diagnostic.severity > least {
                    continue;
                }
                if total == MAX_ITEMS {
                    cut = true;
                    break;
                }
                total += 1;
                let (start, end) = {
                    let lines = self.lines_for_uri(uri, &mut source);
                    let column = |line: usize, character: usize| {
                        lines
                            .and_then(|lines| lines.get(line))
                            .map_or(character, |text| utf16_to_char(text, character))
                    };
                    (
                        place(
                            diagnostic.start_line,
                            column(diagnostic.start_line, diagnostic.start_char),
                        ),
                        place(
                            diagnostic.end_line,
                            column(diagnostic.end_line, diagnostic.end_char),
                        ),
                    )
                };
                let mut entry = json!({
                    "severity": severity(diagnostic.severity),
                    "start": start,
                    "end": end,
                    "message": diagnostic.message,
                });
                if let Some(source) = diagnostic.raw["source"].as_str() {
                    entry["source"] = json!(source);
                }
                match &diagnostic.raw["code"] {
                    Value::Null => {}
                    code => entry["code"] = code.clone(),
                }
                problems.push(entry);
            }
            if problems.is_empty() {
                continue;
            }
            let path =
                lsp::uri_to_path(uri).map_or_else(|| uri.clone(), |p| p.display().to_string());
            let mut file = json!({ "path": path, "problems": problems });
            let unsaved = self.editors.iter().any(|editor| {
                editor.dirty
                    && editor
                        .source
                        .as_deref()
                        .is_some_and(|source| lsp::path_to_uri(Path::new(source)) == *uri)
            });
            if unsaved {
                file["unsaved_changes"] = json!(true);
            }
            files.push(file);
            if cut {
                break;
            }
        }
        let mut servers: Vec<&String> = self.lsp_clients.keys().collect();
        servers.sort();
        let mut answer = json!({ "files": files, "language_servers": servers });
        if cut {
            answer["cut_off_at"] = json!(MAX_ITEMS);
        }
        if servers.is_empty() {
            answer["note"] = json!(
                "No language server is running: lighted starts one when a file of its language is open."
            );
        }
        Ok(answer)
    }

    /// The server to ask about `target`, its key in `lsp_clients` and the
    /// URI it knows the file by.
    fn mcp_server_for(&self, target: &Target, given: &str) -> Result<(String, String), String> {
        let path = match target {
            Target::Document(doc) => {
                let editor = &self.editors[*doc];
                if let Some(open) = self.lsp_open.get(&editor.id) {
                    let (server, uri) = open.address();
                    return Ok((server.to_string(), uri.to_string()));
                }
                match &editor.source {
                    Some(source) => PathBuf::from(source),
                    None => {
                        return Err(format!(
                            "{given} is untitled: no language server analyzes it"
                        ));
                    }
                }
            }
            Target::File(path) => path.clone(),
        };
        let server = path
            .to_str()
            .and_then(|path| self.server_for(path))
            .ok_or_else(|| format!("lighted has no language server for {given}"))?;
        let key = server_key(&server, &path);
        if !self.lsp_clients.contains_key(&key) {
            return Err(format!(
                "{} is not running for {given}. lighted starts it when a file of that \
                 project and language is open in the editor.",
                server.program
            ));
        }
        Ok((key, lsp::path_to_uri(&path)))
    }

    fn mcp_ask_symbols(&mut self, arguments: &Value, cwd: Option<&Path>) -> Asked {
        let given = string_argument(arguments, "path")?;
        let target = self.mcp_target(given, cwd);
        let (server, uri) = self.mcp_server_for(&target, given)?;
        let client = self
            .lsp_clients
            .get_mut(&server)
            .ok_or("the language server has stopped")?;
        let id = client
            .document_symbols(&uri)
            .ok_or("the language server cannot be reached")?;
        Ok((server, id, Question::DocumentSymbols(uri)))
    }

    fn mcp_ask_workspace(&mut self, arguments: &Value, cwd: Option<&Path>) -> Asked {
        // (An empty query is a fair one: some servers then list everything.)
        let query = arguments["query"]
            .as_str()
            .ok_or("`query` is required")?
            .to_string();
        let server = match arguments["path"].as_str().filter(|p| !p.is_empty()) {
            Some(given) => self.mcp_server_for(&self.mcp_target(given, cwd), given)?.0,
            // The active document's server, or else any.
            None => match self.lsp_server.clone() {
                Some(server) => server,
                None => {
                    let mut servers: Vec<&String> = self.lsp_clients.keys().collect();
                    servers.sort();
                    servers
                        .first()
                        .map(|server| server.to_string())
                        .ok_or("No language server is running: lighted starts one when a file of its language is open.")?
                }
            },
        };
        let client = self
            .lsp_clients
            .get_mut(&server)
            .ok_or("the language server has stopped")?;
        let id = client
            .workspace_symbols(&query)
            .ok_or("the language server cannot be reached")?;
        Ok((server, id, Question::WorkspaceSymbols))
    }

    /// The language servers are being stopped: what tools asked them will
    /// not be answered. (New servers count their requests from 1 again,
    /// so their answers could otherwise be taken for these.)
    pub(crate) fn mcp_servers_stopped(&mut self) {
        for pending in self.mcp_pending.drain(..) {
            pending.reply.send(Err(
                "the language server was stopped (the project was closed, or another server set)"
                    .to_string(),
            ));
        }
    }

    /// If `message` answers a tool's request to `server`, pass the
    /// answer on. Says whether it did.
    pub(crate) fn mcp_response(&mut self, server: &str, message: &Value) -> bool {
        let id = message["id"].as_i64();
        let Some(index) = self
            .mcp_pending
            .iter()
            .position(|pending| pending.server == server && Some(pending.id) == id)
        else {
            return false;
        };
        let pending = self.mcp_pending.remove(index);
        if matches!(pending.question, Question::Command { .. }) && message.get("error").is_some() {
            self.mcp_caught = None;
        }
        let answer = match message.get("error") {
            Some(error) => Err(format!(
                "the language server says: {}",
                error["message"].as_str().unwrap_or("(no reason given)")
            )),
            None => self
                .mcp_refactor_answer(&pending.question, server, &message["result"])
                .unwrap_or_else(|| Ok(self.mcp_answer(&pending.question, &message["result"]))),
        };
        pending.reply.send(answer);
        true
    }

    /// A server's `result` as the tool gives it.
    fn mcp_answer(&self, question: &Question, result: &Value) -> Value {
        let mut source = self.line_source();
        match question {
            Question::Hover => match lsp::parse_hover(result) {
                Some(hover) if !hover.markdown.trim().is_empty() => Value::String(hover.markdown),
                _ => {
                    Value::String("The language server has nothing to say about that place.".into())
                }
            },
            Question::Definition | Question::References => {
                let locations = lsp::parse_locations(result);
                if locations.is_empty() {
                    return Value::String("The language server found nothing.".into());
                }
                let places: Vec<Value> = locations
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|l| self.mcp_location(&l.uri, l.line, l.character, &mut source))
                    .collect();
                let mut answer = json!({ "count": locations.len(), "places": places });
                if locations.len() > MAX_ITEMS {
                    answer["cut_off_at"] = json!(MAX_ITEMS);
                }
                answer
            }
            Question::Signature => match lsp::parse_signature_help(result) {
                Some(signature) => {
                    let mut answer = json!({ "signature": signature.label });
                    if let Some(range) = signature.parameter.clone() {
                        answer["parameter"] = json!(signature.label.get(range));
                    }
                    if let Some(documentation) = signature.documentation {
                        answer["documentation"] = json!(documentation);
                    }
                    answer
                }
                None => Value::String("That place is in no call the server knows of.".into()),
            },
            // (Answered by `mcp_refactor_answer`.)
            Question::Rename { .. }
            | Question::Format { .. }
            | Question::Actions { .. }
            | Question::Command { .. } => Value::Null,
            Question::DocumentSymbols(_) | Question::WorkspaceSymbols => {
                let uri = match question {
                    Question::DocumentSymbols(uri) => uri.as_str(),
                    _ => "",
                };
                let symbols = lsp::parse_symbols(result, uri);
                let workspace = matches!(question, Question::WorkspaceSymbols);
                let list: Vec<Value> = symbols
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|symbol| {
                        let location = &symbol.location;
                        let mut entry = json!({ "name": symbol.name, "kind": symbol.kind });
                        if let Some(container) = &symbol.container {
                            entry["in"] = json!(container);
                        }
                        let at = self.mcp_location(
                            &location.uri,
                            location.line,
                            location.character,
                            &mut source,
                        );
                        if workspace {
                            entry["path"] = at["path"].clone();
                        }
                        entry["line"] = at["line"].clone();
                        entry["column"] = at["column"].clone();
                        entry
                    })
                    .collect();
                let mut answer = json!({ "count": symbols.len(), "symbols": list });
                if symbols.len() > MAX_ITEMS {
                    answer["cut_off_at"] = json!(MAX_ITEMS);
                }
                answer
            }
        }
    }
}
