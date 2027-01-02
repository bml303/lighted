//! `lighted --mcp`: an MCP server on standard input and output, which an
//! agent starts. It runs no editor of its own: each tool call goes to a
//! running lighted, the one that has the agent's project open (see
//! `choose`), through that instance's socket.
//!
//! Messages are JSON-RPC 2.0, one per line. Both the 2026 stateless
//! protocol and the earlier initialize handshake are spoken. For legacy
//! Claude Code channels, `notifications/claude/channel` passes on what the
//! user sends from the editor (see `listen`). Claude Code acts on those
//! only when started with the server named in `--channels` (for now,
//! `--dangerously-load-development-channels server:lighted`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::socket::{self, CallError};
use super::tools;

/// How long a window may take to say what it has open.
const DESCRIBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// The protocol versions spoken by this bridge, newest first.
const MODERN_VERSION: &str = "2026-07-28";
/// The protocol version returned when a legacy client asks for none we know.
const PROTOCOL_VERSION: &str = "2025-11-25";

/// The protocol versions known to work: tools and text content are the
/// same in all of them.
const PROTOCOL_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// Serve until standard input ends. Returns the exit status.
pub(crate) fn run() -> i32 {
    run_stdio(
        std::io::stdin().lock(),
        Arc::new(Mutex::new(std::io::stdout())),
        Arc::new(call_editor_cancellable),
    )
}

type EditorCall =
    dyn Fn(&str, &Value, &Path, Option<&AtomicBool>) -> Result<Value, CallError> + Send + Sync;

fn run_stdio<R: BufRead, W: Write + Send + 'static>(
    mut input: R,
    output: Arc<Mutex<W>>,
    editor_call: Arc<EditorCall>,
) -> i32 {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let mut listening = false;
    let mut legacy_version: Option<&'static str> = None;
    let active: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>> =
        Arc::new(Mutex::new(std::collections::HashMap::new()));
    let mut workers = Vec::new();
    loop {
        let line = match read_bounded_line(&mut input, MAX_BRIDGE_LINE) {
            Ok(Some(Ok(line))) => line,
            Ok(Some(Err(()))) => {
                if !write_to(
                    &output,
                    &error(&Value::Null, -32600, "request line exceeds the 1 MiB limit"),
                ) {
                    break;
                }
                continue;
            }
            Ok(None) | Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            // Keep batches for old clients; the current protocol removed
            // them, so reject a batch that declares the modern version.
            Ok(Value::Array(batch)) => {
                if batch.iter().any(uses_modern_protocol) {
                    Some(error(
                        &Value::Null,
                        -32600,
                        "batch requests are not supported by this protocol version",
                    ))
                } else {
                    let answers: Vec<Value> = batch
                        .iter()
                        .filter_map(|message| handle(message, &cwd))
                        .collect();
                    (!answers.is_empty()).then_some(Value::Array(answers))
                }
            }
            Ok(message) => {
                if is_cancellation(&message) {
                    cancel_request(&message, &active);
                    continue;
                }
                // Once the client has said it is ready, listen for what the
                // user sends it.
                if !listening
                    && message["jsonrpc"] == "2.0"
                    && message["method"] == "notifications/initialized"
                    && message.get("id").is_none()
                {
                    listening = true;
                    let cwd = cwd.clone();
                    std::thread::spawn(move || listen(&cwd));
                }
                if message["method"] == "initialize"
                    && let Some(asked) = message["params"]["protocolVersion"].as_str()
                {
                    legacy_version = PROTOCOL_VERSIONS
                        .iter()
                        .copied()
                        .find(|version| *version == asked)
                        .or(Some(PROTOCOL_VERSION));
                }
                if let Some(id) = message
                    .get("id")
                    .filter(|_| message["method"] == "tools/call")
                {
                    if !message.is_object() || message["jsonrpc"] != "2.0" || !valid_id(id) {
                        Some(error(&Value::Null, -32600, "invalid JSON-RPC request"))
                    } else {
                        let key = id_key(id);
                        let token = Arc::new(AtomicBool::new(false));
                        let mut calls = active
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if calls.contains_key(&key) {
                            Some(error(id, -32600, "request id is already in use"))
                        } else {
                            calls.insert(key.clone(), token.clone());
                            drop(calls);
                            let message = message.clone();
                            let cwd = cwd.clone();
                            let active = active.clone();
                            let output = output.clone();
                            let editor_call = editor_call.clone();
                            let legacy_version = legacy_version;
                            workers.push(std::thread::spawn(move || {
                                let answer = handle_in_session(
                                    &message,
                                    &cwd,
                                    legacy_version,
                                    Some(&token),
                                    editor_call.as_ref(),
                                );
                                let cancelled = token.load(Ordering::Relaxed);
                                active
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                                    .remove(&key);
                                if !cancelled && let Some(answer) = answer {
                                    let _ = write_to(&output, &answer);
                                }
                            }));
                            None
                        }
                    }
                } else {
                    handle_in_session(&message, &cwd, legacy_version, None, editor_call.as_ref())
                }
            }
            Err(err) => Some(error(&Value::Null, -32700, &format!("parse error: {err}"))),
        };
        if let Some(answer) = answer
            && !write_to(&output, &answer)
        {
            break;
        }
    }
    for token in active
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values()
    {
        token.store(true, Ordering::Relaxed);
    }
    for worker in workers {
        let _ = worker.join();
    }
    0
}

fn write_to<W: Write>(output: &Mutex<W>, message: &Value) -> bool {
    let mut output = output
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    writeln!(output, "{message}").is_ok() && output.flush().is_ok()
}

/// Read and discard a complete line even when it exceeds the limit, so the
/// next call starts at the next JSON-RPC message without allocating it all.
fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    limit: usize,
) -> std::io::Result<Option<Result<String, ()>>> {
    let mut bytes = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok((!bytes.is_empty() || oversized).then_some(if oversized {
                Err(())
            } else {
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.map_or(available.len(), |index| index + 1);
        if !oversized && bytes.len().saturating_add(count) <= limit {
            bytes.extend_from_slice(&available[..count]);
        } else {
            oversized = true;
        }
        reader.consume(count);
        if newline.is_some() {
            if oversized {
                return Ok(Some(Err(())));
            }
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            return Ok(Some(Ok(String::from_utf8_lossy(&bytes).into_owned())));
        }
    }
}

const MAX_BRIDGE_LINE: usize = 1 << 20;

fn id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_default()
}

fn is_cancellation(message: &Value) -> bool {
    message["jsonrpc"] == "2.0"
        && message["method"] == "notifications/cancelled"
        && message.get("id").is_none()
}

fn cancel_request(
    message: &Value,
    active: &Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>,
) {
    let Some(id) = message["params"]["requestId"]
        .as_str()
        .map(|s| json!(s))
        .or_else(|| {
            message["params"]
                .get("requestId")
                .filter(|id| valid_id(id))
                .cloned()
        })
    else {
        return;
    };
    if let Some(token) = active
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&id_key(&id))
    {
        token.store(true, Ordering::Relaxed);
    }
}

/// Write `message` to standard output, a line of its own. (The answers
/// and the listener's notifications share it.) False if it is closed.
fn write_line(message: &Value) -> bool {
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{message}").is_ok() && stdout.flush().is_ok()
}

/// Pass on what the user sends to the agent from the window that has
/// the project open (see `app::channel`), as channel notifications, for
/// as long as the bridge runs. The window holds each `channel_listen`
/// until there is something, or a while; one that cannot be reached is
/// tried again later, and so is finding one.
fn listen(cwd: &Path) {
    let cwd = crate::platform::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let pause = std::time::Duration::from_secs(10);
    // The window listened to, and the last message seen from it.
    let mut current: Option<(PathBuf, u64)> = None;
    loop {
        let running = instances(&cwd);
        let Some(instance) = choose(&running, &cwd) else {
            current = None;
            std::thread::sleep(pause);
            continue;
        };
        let after = match &current {
            Some((socket, last)) if *socket == instance.socket => Some(*last),
            _ => None,
        };
        let arguments = json!({ "after": after });
        match socket::call(
            &instance.socket,
            "channel_listen",
            &arguments,
            &cwd,
            socket::CALL_TIMEOUT,
        ) {
            Ok(answer) => {
                for message in answer["messages"].as_array().into_iter().flatten() {
                    let notification = json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/claude/channel",
                        "params": { "content": message["content"], "meta": message["meta"] },
                    });
                    if !write_line(&notification) {
                        return;
                    }
                }
                let last = answer["last"].as_u64().unwrap_or(0);
                current = Some((instance.socket.clone(), last));
            }
            // (An older lighted does not know `channel_listen`.)
            Err(_) => {
                current = None;
                std::thread::sleep(pause);
            }
        }
    }
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn uses_modern_protocol(message: &Value) -> bool {
    message["_meta"]["io.modelcontextprotocol/protocolVersion"] == MODERN_VERSION
}

/// The answer to one message: `None` for a notification.
fn handle(message: &Value, cwd: &Path) -> Option<Value> {
    handle_in_session(message, cwd, None, None, &call_editor_cancellable)
}

fn handle_in_session(
    message: &Value,
    cwd: &Path,
    legacy_version: Option<&str>,
    cancelled: Option<&AtomicBool>,
    editor_call: &EditorCall,
) -> Option<Value> {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    if !message.is_object() || message["jsonrpc"] != "2.0" {
        return Some(error(&id, -32600, "invalid JSON-RPC request"));
    }
    let Some(method) = message["method"].as_str() else {
        // A valid response to a server-initiated request is not expected;
        // malformed request objects still get an Invalid Request response.
        if message.get("result").is_some() || message.get("error").is_some() {
            return None;
        }
        return Some(error(&id, -32600, "request has no method"));
    };
    let has_id = message.get("id").is_some();
    if has_id && !valid_id(&id) {
        return Some(error(&Value::Null, -32600, "invalid request id"));
    }
    if !has_id {
        // Notifications receive no response. `initialized` is handled by
        // run() to start the legacy Claude channel listener.
        return None;
    }
    if message.get("params").is_some_and(|p| !p.is_object()) {
        return Some(error(&id, -32600, "request params must be an object"));
    }
    let params = &message["params"];
    let requested_version = message["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
    let modern = requested_version == Some(MODERN_VERSION);
    if requested_version.is_some()
        && !modern
        && !PROTOCOL_VERSIONS.contains(&requested_version.unwrap())
    {
        return Some(error(&id, -32022, "unsupported protocol version"));
    }
    if message.get("_meta").is_some() && requested_version.is_none() && method != "server/discover"
    {
        return Some(error(
            &id,
            -32600,
            "request _meta must include a protocol version",
        ));
    }
    let structured = modern
        || requested_version.is_some_and(|version| version >= "2025-06-18")
        || legacy_version.is_some_and(|version| version >= "2025-06-18");
    let result = match method {
        "server/discover" => {
            if !params.is_object() {
                return Some(error(
                    &id,
                    -32602,
                    "server/discover requires an empty params object",
                ));
            }
            modern_discovery()
        }
        "initialize" if modern => {
            return Some(error(
                &id,
                -32601,
                "initialize is not part of this protocol version",
            ));
        }
        "initialize" => {
            let Some(asked) = params["protocolVersion"].as_str() else {
                return Some(error(&id, -32602, "initialize requires protocolVersion"));
            };
            let version = if PROTOCOL_VERSIONS.contains(&asked) {
                asked
            } else {
                PROTOCOL_VERSION
            };
            json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "experimental": { "claude/channel": {} },
                },
                "serverInfo": {
                    "name": "lighted",
                    "title": "lighted editor",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": tools::INSTRUCTIONS,
            })
        }
        "ping" if modern => return Some(error(&id, -32601, "no such method: ping")),
        "ping" => json!({}),
        "tools/list" if modern => modern_result(json!({ "tools": tools::list() })),
        "tools/list" => json!({ "tools": tools::list() }),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            if !tools::exists(name) {
                return Some(error(&id, -32602, &format!("unknown tool: {name}")));
            }
            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(arguments) => arguments.clone(),
            };
            match editor_call(name, &arguments, cwd, cancelled) {
                Ok(result) => tool_result(&result, false, modern, structured),
                Err(CallError::Cancelled) => return None,
                Err(CallError::Gone) => tool_result(
                    &Value::String("that lighted window has just closed".into()),
                    true,
                    modern,
                    structured,
                ),
                Err(CallError::Failed(why)) => {
                    tool_result(&Value::String(why), true, modern, structured)
                }
            }
        }
        _ => return Some(error(&id, -32601, &format!("no such method: {method}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn valid_id(id: &Value) -> bool {
    id.as_str().is_some() || id.as_i64().is_some() || id.as_u64().is_some()
}

/// A complete result in the current stateless protocol.
fn modern_result(mut result: Value) -> Value {
    if let Some(object) = result.as_object_mut() {
        object.insert("resultType".into(), json!("complete"));
        object.insert(
            "_meta".into(),
            json!({
                "io.modelcontextprotocol/serverInfo": {
                    "name": "lighted",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        );
    }
    result
}

fn modern_discovery() -> Value {
    json!({
        "resultType": "complete",
        "supportedVersions": [
            MODERN_VERSION,
            "2025-11-25",
            "2025-06-18",
            "2025-03-26",
            "2024-11-05",
        ],
        "capabilities": { "tools": { "listChanged": false } },
        "instructions": tools::INSTRUCTIONS,
        "ttlMs": 300_000,
        "cacheScope": "public",
        "_meta": {
            "io.modelcontextprotocol/serverInfo": {
                "name": "lighted",
                "version": env!("CARGO_PKG_VERSION"),
            }
        },
    })
}

/// A tool's answer as MCP gives it: text, which a string is as it is and
/// anything else is as JSON.
fn tool_result(result: &Value, is_error: bool, modern: bool, structured: bool) -> Value {
    let text = match result {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let mut response =
        json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
    if structured {
        response["structuredContent"] = result.clone();
    }
    if modern {
        modern_result(response)
    } else {
        response
    }
}

/// What a running instance says about itself (its answer to `describe`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Instance {
    pub(crate) socket: PathBuf,
    pub(crate) pid: u64,
    /// The folder in its file tree, if any.
    pub(crate) root: Option<PathBuf>,
    /// The files it has open.
    pub(crate) documents: Vec<PathBuf>,
}

impl Instance {
    fn from_description(socket: PathBuf, description: &Value) -> Instance {
        Instance {
            socket,
            pid: description["pid"].as_u64().unwrap_or(0),
            root: description["root"].as_str().map(PathBuf::from),
            documents: description["documents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|path| path.as_str().map(PathBuf::from))
                .collect(),
        }
    }

    fn describe(&self) -> String {
        match &self.root {
            Some(root) => format!("pid {} with {}", self.pid, root.display()),
            None => format!("pid {} with no folder", self.pid),
        }
    }
}

/// The running instances. Sockets nobody listens on any more are
/// removed: their instance has ended without doing so. One too busy to
/// say what it has open within `DESCRIBE_TIMEOUT` is passed over.
///
/// This process's own socket is left out: an editor asking from its event
/// loop would otherwise wait on itself, the event loop being the one to
/// answer, until the timeout.
fn instances(cwd: &Path) -> Vec<Instance> {
    instances_with_cancel(cwd, None)
}

fn instances_with_cancel(cwd: &Path, cancelled: Option<&AtomicBool>) -> Vec<Instance> {
    let me = std::process::id();
    let mut found = Vec::new();
    for path in socket::sockets() {
        if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            break;
        }
        if is_socket_of(&path, me) {
            continue;
        }
        match socket::call_with_cancel(
            &path,
            "describe",
            &json!({}),
            cwd,
            DESCRIBE_TIMEOUT,
            cancelled,
        ) {
            Ok(description) => found.push(Instance::from_description(path, &description)),
            Err(CallError::Gone) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(CallError::Failed(_) | CallError::Cancelled) => {}
        }
    }
    found
}

/// Whether `socket` is the one process `pid` listens on (`<pid>.sock`).
fn is_socket_of(socket: &Path, pid: u32) -> bool {
    socket
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem == pid.to_string())
}

/// Another running lighted that has `folder` in its file tree, if one
/// has: a folder is open in one window only (its session and its kept
/// unsaved changes are the folder's, and an agent working in it is to find
/// one window). Paths are compared with links resolved, as `describe`
/// gives them.
pub(crate) fn instance_with_folder(folder: &Path) -> Option<Instance> {
    let folder = crate::platform::canonicalize(folder).ok()?;
    let found = instances(&folder);
    with_folder(&found, &folder, u64::from(std::process::id())).cloned()
}

/// Of `instances`, the one other than process `me` whose folder is
/// `folder` (both with links resolved). Not one with a folder inside it or
/// around it: those are other folders.
fn with_folder<'a>(instances: &'a [Instance], folder: &Path, me: u64) -> Option<&'a Instance> {
    instances
        .iter()
        .find(|instance| instance.pid != me && instance.root.as_deref() == Some(folder))
}

/// Ask `instance` to bring its window to the front (and out of the
/// taskbar, if minimized). True if it said it did.
pub(crate) fn bring_forward(instance: &Instance) -> bool {
    // (Windows lets a program take the foreground only if the one in
    // front allows it: this one, which the user just started.)
    crate::platform::allow_foreground(instance.pid);
    let cwd = instance.root.clone().unwrap_or_else(|| PathBuf::from("."));
    socket::call(
        &instance.socket,
        "come_forward",
        &json!({}),
        &cwd,
        DESCRIBE_TIMEOUT,
    )
    .is_ok()
}

/// Ask `instance` to show `file`, at its line and column if it names
/// them. True if it said it did. (A file that is not there yet is not
/// made by this.)
pub(crate) fn show_file(instance: &Instance, file: &crate::cli::FileArg) -> bool {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let arguments = show_arguments(file, &cwd);
    socket::call(
        &instance.socket,
        "show_in_editor",
        &arguments,
        &cwd,
        DESCRIBE_TIMEOUT,
    )
    .is_ok()
}

/// What `show_in_editor` is told to show `file`, named from `cwd`.
fn show_arguments(file: &crate::cli::FileArg, cwd: &Path) -> Value {
    let mut arguments = json!({
        "path": cwd.join(&file.path).to_string_lossy(),
        "line": file.line.unwrap_or(1),
    });
    if let Some(column) = file.column {
        arguments["column"] = json!(column);
    }
    arguments
}

/// Which of `instances` is the one for an agent working in `cwd`: the
/// one whose folder holds `cwd` (the deepest such folder, should there be
/// several); failing that, one whose folder is inside `cwd`; failing
/// that, one with a file open inside `cwd`. Of equals, the newest.
pub(crate) fn choose<'a>(instances: &'a [Instance], cwd: &Path) -> Option<&'a Instance> {
    let rank = |instance: &Instance| -> Option<(u8, usize)> {
        let depth = |path: &Path| path.components().count();
        match &instance.root {
            Some(root) if cwd.starts_with(root) => Some((3, depth(root))),
            Some(root) if root.starts_with(cwd) => Some((2, usize::MAX - depth(root))),
            _ => instance
                .documents
                .iter()
                .any(|doc| doc.starts_with(cwd))
                .then_some((1, 0)),
        }
    };
    instances
        .iter()
        .filter_map(|instance| Some((rank(instance)?, instance.pid, instance)))
        .max_by_key(|(rank, pid, _)| (*rank, *pid))
        .map(|(_, _, instance)| instance)
}

/// Run a tool in the instance for `cwd`, waiting at most `timeout`.
pub(crate) fn call_editor_within(
    name: &str,
    arguments: &Value,
    cwd: &Path,
    timeout: std::time::Duration,
) -> Result<Value, String> {
    if socket::socket_dir().is_none() {
        return Err(format!(
            "{}, so lighted cannot be reached",
            socket::NO_RUNTIME_DIR
        ));
    }
    let cwd = crate::platform::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let running = instances(&cwd);
    if running.is_empty() {
        return Err(format!(
            "lighted is not running. Ask the user to open the project in it \
             (`lighted {}`).",
            cwd.display()
        ));
    }
    let Some(instance) = choose(&running, &cwd) else {
        let open: Vec<String> = running.iter().map(Instance::describe).collect();
        return Err(format!(
            "No lighted window has {} open (running: {}). Ask the user to open \
             the project in lighted.",
            cwd.display(),
            open.join("; ")
        ));
    };
    socket::call(&instance.socket, name, arguments, &cwd, timeout).map_err(|err| match err {
        CallError::Gone => "that lighted window has just closed".to_string(),
        CallError::Failed(why) => why,
        CallError::Cancelled => "the request was cancelled".to_string(),
    })
}

fn call_editor_cancellable(
    name: &str,
    arguments: &Value,
    cwd: &Path,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, CallError> {
    if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(CallError::Cancelled);
    }
    if socket::socket_dir().is_none() {
        return Err(CallError::Failed(format!(
            "{}, so lighted cannot be reached",
            socket::NO_RUNTIME_DIR
        )));
    }
    let cwd = crate::platform::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let running = instances_with_cancel(&cwd, cancelled);
    if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(CallError::Cancelled);
    }
    if running.is_empty() {
        return Err(CallError::Failed(format!(
            "lighted is not running. Ask the user to open the project in it \
             (`lighted {}`).",
            cwd.display()
        )));
    }
    let Some(instance) = choose(&running, &cwd) else {
        let open: Vec<String> = running.iter().map(Instance::describe).collect();
        return Err(CallError::Failed(format!(
            "No lighted window has {} open (running: {}). Ask the user to open \
             the project in lighted.",
            cwd.display(),
            open.join("; ")
        )));
    };
    socket::call_with_cancel(
        &instance.socket,
        name,
        arguments,
        &cwd,
        socket::CALL_TIMEOUT,
        cancelled,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdio(input: String, editor_call: Arc<EditorCall>) -> Vec<Value> {
        let output = Arc::new(Mutex::new(Vec::new()));
        assert_eq!(
            run_stdio(
                std::io::Cursor::new(input.into_bytes()),
                output.clone(),
                editor_call,
            ),
            0
        );
        let bytes = Arc::try_unwrap(output).unwrap().into_inner().unwrap();
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn a_file_named_with_an_open_folder_is_shown_in_its_window() {
        let file = |path: &str, line, column| crate::cli::FileArg {
            path: PathBuf::from(path),
            line,
            column,
        };
        let cwd = Path::new("/p");
        let shown = show_arguments(&file("src/a.rs", Some(12), Some(4)), cwd);
        assert_eq!(
            Path::new(shown["path"].as_str().unwrap()),
            cwd.join("src/a.rs")
        );
        assert_eq!((&shown["line"], &shown["column"]), (&json!(12), &json!(4)));
        // Without a place: at its start, and no column said.
        let shown = show_arguments(&file("b.rs", None, None), cwd);
        assert_eq!(shown["line"], json!(1));
        assert!(shown.get("column").is_none());
    }

    fn instance(pid: u64, root: Option<&str>, documents: &[&str]) -> Instance {
        Instance {
            socket: PathBuf::from(format!("/run/{pid}.sock")),
            pid,
            root: root.map(PathBuf::from),
            documents: documents.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn an_instance_does_not_ask_its_own_socket() {
        assert!(is_socket_of(Path::new("/run/lighted/4242.sock"), 4242));
        assert!(!is_socket_of(Path::new("/run/lighted/42421.sock"), 4242));
        assert!(!is_socket_of(Path::new("/run/lighted/424.sock"), 4242));
    }

    /// A folder is open in one window: the window with that very folder is
    /// found, not one with a folder inside it or around it, nor this one.
    #[test]
    fn the_window_with_the_folder_is_found() {
        let list = [
            instance(10, Some("/home/me"), &[]),
            instance(11, Some("/home/me/project/src"), &[]),
            instance(12, None, &["/home/me/project/a.rs"]),
            instance(13, Some("/home/me/project"), &[]),
        ];
        let folder = Path::new("/home/me/project");
        let pid = |me| with_folder(&list, folder, me).map(|i| i.pid);
        assert_eq!(pid(99), Some(13));
        // (This lighted itself, with the folder: no other window.)
        assert_eq!(pid(13), None);
        assert_eq!(with_folder(&list, Path::new("/elsewhere"), 99), None);
    }

    #[test]
    fn the_instance_with_the_project_is_chosen() {
        let cwd = Path::new("/home/me/project");
        let pid = |list: &[Instance]| choose(list, cwd).map(|i| i.pid);
        // The folder holding cwd, the deepest of them.
        let list = [
            instance(1, Some("/home/me"), &[]),
            instance(2, Some("/home/me/project"), &[]),
            instance(3, Some("/home/me/other"), &["/home/me/project/a.rs"]),
        ];
        assert_eq!(pid(&list), Some(2));
        // A folder inside cwd beats a file open there.
        let list = [
            instance(1, None, &["/home/me/project/a.rs"]),
            instance(2, Some("/home/me/project/crates/x"), &[]),
        ];
        assert_eq!(pid(&list), Some(2));
        // A file open there beats nothing.
        let list = [
            instance(1, Some("/tmp"), &[]),
            instance(2, None, &["/home/me/project/src/a.rs"]),
        ];
        assert_eq!(pid(&list), Some(2));
        // Of equals, the newest.
        let list = [
            instance(7, Some("/home/me/project"), &[]),
            instance(9, Some("/home/me/project"), &[]),
        ];
        assert_eq!(pid(&list), Some(9));
        // Nothing to do with the project: none.
        let list = [instance(1, Some("/tmp"), &["/etc/hosts"])];
        assert_eq!(pid(&list), None);
        // ("/home/me/projectile" is not inside "/home/me/project".)
        let list = [instance(1, Some("/home/me/projectile"), &[])];
        assert_eq!(pid(&list), None);
    }

    #[test]
    fn the_protocol_is_spoken() {
        let cwd = Path::new("/");
        let answer = handle(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                     "params": { "protocolVersion": "2025-03-26" } }),
            cwd,
        )
        .unwrap();
        assert_eq!(answer["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(answer["result"]["serverInfo"]["name"], "lighted");
        let answer = handle(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                     "params": { "protocolVersion": "1999-01-01" } }),
            cwd,
        )
        .unwrap();
        assert_eq!(answer["result"]["protocolVersion"], PROTOCOL_VERSION);
        // Notifications get no answer.
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(handle(&note, cwd), None);
        let answer = handle(
            &json!({ "jsonrpc": "2.0", "id": "a", "method": "tools/list" }),
            cwd,
        )
        .unwrap();
        assert!(!answer["result"]["tools"].as_array().unwrap().is_empty());
        let answer = handle(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                     "params": { "name": "no_such_tool" } }),
            cwd,
        )
        .unwrap();
        assert_eq!(answer["error"]["code"], -32602);
        let answer = handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "x" }), cwd).unwrap();
        assert_eq!(answer["error"]["code"], -32601);
    }

    #[test]
    fn modern_discovery_advertises_the_stateless_protocol() {
        let answer = handle(
            &json!({ "jsonrpc": "2.0", "id": "discover", "method": "server/discover", "params": {} }),
            Path::new("/"),
        )
        .unwrap();

        let result = &answer["result"];
        assert_eq!(result["resultType"], "complete");
        assert_eq!(result["supportedVersions"][0], MODERN_VERSION);
        assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
        assert_eq!(result["cacheScope"], "public");
        assert_eq!(
            result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "lighted"
        );
    }

    #[test]
    fn modern_tool_listing_has_the_required_result_envelope() {
        let answer = handle(
            &json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/list",
                "_meta": { "io.modelcontextprotocol/protocolVersion": MODERN_VERSION },
            }),
            Path::new("/"),
        )
        .unwrap();

        assert_eq!(answer["result"]["resultType"], "complete");
        assert_eq!(
            answer["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "lighted"
        );
        assert!(!answer["result"]["tools"].as_array().unwrap().is_empty());
    }

    #[test]
    fn malformed_and_unsupported_requests_are_rejected() {
        let cwd = Path::new("/");
        let malformed = handle(&json!({ "id": 1, "method": "tools/list" }), cwd).unwrap();
        assert_eq!(malformed["error"]["code"], -32600);

        let missing_version = handle(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {} }),
            cwd,
        )
        .unwrap();
        assert_eq!(missing_version["error"]["code"], -32602);

        let unsupported = handle(
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/list",
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-01-01" },
            }),
            cwd,
        )
        .unwrap();
        assert_eq!(unsupported["error"]["code"], -32022);
    }

    #[test]
    fn structured_tool_results_keep_the_legacy_text_too() {
        let value = json!({ "open": 2, "unsaved": true });
        let result = tool_result(&value, false, false, true);
        assert_eq!(result["structuredContent"], value);
        assert_eq!(
            serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
            value
        );
    }

    #[test]
    fn bounded_input_discards_an_oversized_line_and_keeps_framing() {
        let mut input = std::io::Cursor::new(b"ok\n12345\nok2\n".to_vec());
        assert_eq!(
            read_bounded_line(&mut input, 4).unwrap(),
            Some(Ok("ok".into()))
        );
        assert_eq!(read_bounded_line(&mut input, 4).unwrap(), Some(Err(())));
        assert_eq!(
            read_bounded_line(&mut input, 4).unwrap(),
            Some(Ok("ok2".into()))
        );
        assert_eq!(read_bounded_line(&mut input, 4).unwrap(), None);
    }

    #[test]
    fn cancellation_notification_marks_its_matching_request() {
        let token = Arc::new(AtomicBool::new(false));
        let active = Mutex::new(std::collections::HashMap::from([(
            id_key(&json!("call-1")),
            token.clone(),
        )]));
        cancel_request(
            &json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": "call-1" },
            }),
            &active,
        );
        assert!(token.load(Ordering::Relaxed));
    }

    #[test]
    fn stdio_serves_modern_and_legacy_clients() {
        let modern = format!(
            "{}\n{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": "d",
                "method": "server/discover",
                "params": {},
            }),
            json!({
                "jsonrpc": "2.0",
                "id": "l",
                "method": "tools/list",
                "_meta": { "io.modelcontextprotocol/protocolVersion": MODERN_VERSION },
            }),
        );
        let answers = stdio(modern, Arc::new(call_editor_cancellable));
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0]["result"]["resultType"], "complete");
        assert_eq!(answers[1]["result"]["resultType"], "complete");

        let legacy = format!(
            "{}\n{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-11-25" },
            }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        );
        let answers = stdio(legacy, Arc::new(call_editor_cancellable));
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0]["result"]["protocolVersion"], "2025-11-25");
        assert!(answers[1]["result"]["resultType"].is_null());
    }

    #[test]
    fn stdio_cancellation_stops_a_running_tool_call_without_a_reply() {
        let called = Arc::new(AtomicBool::new(false));
        let observed_cancel = Arc::new(AtomicBool::new(false));
        let called_in_tool = called.clone();
        let observed_in_tool = observed_cancel.clone();
        let editor_call: Arc<EditorCall> = Arc::new(move |_, _, _, cancelled| {
            called_in_tool.store(true, Ordering::Relaxed);
            while !cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                std::thread::yield_now();
            }
            observed_in_tool.store(true, Ordering::Relaxed);
            Err(CallError::Cancelled)
        });
        let input = format!(
            "{}\n{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": "slow",
                "method": "tools/call",
                "params": { "name": "editor_state" },
                "_meta": { "io.modelcontextprotocol/protocolVersion": MODERN_VERSION },
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": "slow" },
            }),
        );
        let answers = stdio(input, editor_call);
        assert!(answers.is_empty());
        assert!(called.load(Ordering::Relaxed));
        assert!(observed_cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn stdio_rejects_oversized_lines_and_keeps_reading() {
        let mut input = "x".repeat(MAX_BRIDGE_LINE + 1);
        input.push('\n');
        input.push_str(&format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/list",
                "_meta": { "io.modelcontextprotocol/protocolVersion": MODERN_VERSION },
            })
        ));
        let answers = stdio(input, Arc::new(call_editor_cancellable));
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0]["error"]["code"], -32600);
        assert_eq!(answers[1]["result"]["resultType"], "complete");
    }
}
