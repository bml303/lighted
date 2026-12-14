//! `lighted --mcp`: an MCP server on standard input and output, which an
//! agent starts. It runs no editor of its own: each tool call goes to a
//! running lighted, the one that has the agent's project open (see
//! `choose`), through that instance's socket.
//!
//! Messages are JSON-RPC 2.0, one per line. Only what tools need is
//! spoken: `initialize`, `ping`, `tools/list` and `tools/call`; and, for
//! Claude Code's channels, the `notifications/claude/channel` that pass on
//! what the user sends to the agent from the editor (see `listen`).
//! Claude Code acts on those only when started with the server named in
//! `--channels` (for now, `--dangerously-load-development-channels
//! server:lighted`); otherwise they are ignored.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::socket::{self, CallError};
use super::tools;

/// How long a window may take to say what it has open.
const DESCRIBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// The protocol version spoken when the client asks for none we know.
const PROTOCOL_VERSION: &str = "2025-06-18";

/// The protocol versions known to work: tools and text content are the
/// same in all of them.
const PROTOCOL_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// Serve until standard input ends. Returns the exit status.
pub(crate) fn run() -> i32 {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let stdin = std::io::stdin();
    let mut listening = false;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let answers: Vec<Value> = batch
                    .iter()
                    .filter_map(|message| handle(message, &cwd))
                    .collect();
                (!answers.is_empty()).then_some(Value::Array(answers))
            }
            Ok(message) => {
                // Once the client has said it is ready, listen for what the
                // user sends it.
                if !listening && message["method"] == "notifications/initialized" {
                    listening = true;
                    let cwd = cwd.clone();
                    std::thread::spawn(move || listen(&cwd));
                }
                handle(&message, &cwd)
            }
            Err(err) => Some(error(&Value::Null, -32700, &format!("parse error: {err}"))),
        };
        if let Some(answer) = answer
            && !write_line(&answer)
        {
            break;
        }
    }
    0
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

/// The answer to one message: `None` for a notification.
fn handle(message: &Value, cwd: &Path) -> Option<Value> {
    let id = message.get("id")?;
    let Some(method) = message["method"].as_str() else {
        // (An answer to a request of ours: we make none.)
        return None;
    };
    let params = &message["params"];
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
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
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::list() }),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            if !tools::exists(name) {
                return Some(error(id, -32602, &format!("unknown tool: {name}")));
            }
            let arguments = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(arguments) => arguments.clone(),
            };
            match call_editor(name, &arguments, cwd) {
                Ok(result) => tool_result(&result, false),
                Err(why) => tool_result(&Value::String(why), true),
            }
        }
        _ => return Some(error(id, -32601, &format!("no such method: {method}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// A tool's answer as MCP gives it: text, which a string is as it is and
/// anything else is as JSON.
fn tool_result(result: &Value, is_error: bool) -> Value {
    let text = match result {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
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
    let me = std::process::id();
    let mut found = Vec::new();
    for path in socket::sockets() {
        if is_socket_of(&path, me) {
            continue;
        }
        match socket::call(&path, "describe", &json!({}), cwd, DESCRIBE_TIMEOUT) {
            Ok(description) => found.push(Instance::from_description(path, &description)),
            Err(CallError::Gone) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(CallError::Failed(_)) => {}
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

/// Run tool `name` in the instance for `cwd`.
fn call_editor(name: &str, arguments: &Value, cwd: &Path) -> Result<Value, String> {
    call_editor_within(name, arguments, cwd, socket::CALL_TIMEOUT)
}

/// `call_editor`, waiting at most `timeout` for the answer.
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
