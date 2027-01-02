//! The socket a running lighted answers on, and how the bridge
//! (`lighted --mcp`) talks to it.
//!
//! Each instance listens on `$XDG_RUNTIME_DIR/lighted/<pid>.sock` (on a
//! Mac without it, in the user's temporary folder; on Windows below
//! `%LOCALAPPDATA%`: see `platform::runtime_dir`). The directory is the
//! user's own (mode 0700) and the socket is too (0600), so only the
//! user's own programs can connect. (On Windows, whose AF_UNIX sockets
//! these are too, the folder's access list keeps others out: what is in
//! `%LOCALAPPDATA%` is the user's alone.)
//!
//! The exchange is one line of JSON each way per connection:
//!
//! ```text
//! -> {"tool": "editor_state", "arguments": {}, "cwd": "/home/me/project", "request_id": "pid-counter"}
//! <- {"result": …}   or   {"error": "…"}
//! ```
//!
//! The bridge uses `cancel_request` with `request_id` when its MCP caller
//! cancels a call. The event loop drops the matching language-server request
//! or waiter; commands already running in the terminal continue.
//!
//! A thread accepts connections and gives each one a thread of its own,
//! which hands the request to the event loop (through a channel, waking
//! it) and waits for the answer. The editor's state is only ever touched
//! on the event loop's thread.

use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::{Value, json};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

/// The longest request accepted, in bytes.
const MAX_REQUEST: u64 = 1 << 20;

/// How long a request may take to arrive once connected.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the editor may take to answer: a language server asked where
/// a symbol is used may need a while.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
static NEXT_CALL_ID: AtomicU64 = AtomicU64::new(1);

/// How long a caller waits for a tool's answer: a little longer than the
/// editor waits itself, so that its own "did not answer in time" is what
/// is seen.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(35);

/// Why there is no socket, when there is no folder for it.
#[cfg(unix)]
pub(crate) const NO_RUNTIME_DIR: &str = "XDG_RUNTIME_DIR is not set";
/// Why there is no socket, when there is no folder for it.
#[cfg(windows)]
pub(crate) const NO_RUNTIME_DIR: &str = "LOCALAPPDATA is not set";

/// The directory the sockets are in. `None` without a runtime folder
/// (on Linux, `XDG_RUNTIME_DIR`): there is then no place that is private
/// to the user for certain.
pub(crate) fn socket_dir() -> Option<PathBuf> {
    Some(crate::platform::runtime_dir()?.join("lighted"))
}

/// The answer to a request, once the editor has it.
pub(crate) struct Reply {
    call_id: String,
    tool: String,
    answer: Sender<Result<Value, String>>,
}

impl Reply {
    pub(crate) fn call_id(&self) -> &str {
        &self.call_id
    }

    pub(crate) fn tool(&self) -> &str {
        &self.tool
    }

    pub(crate) fn send(self, answer: Result<Value, String>) {
        // (The bridge may have stopped waiting.)
        let _ = self.answer.send(answer);
    }
}

/// A request for the editor: a tool to run, with its arguments.
pub(crate) struct Request {
    pub(crate) call_id: String,
    pub(crate) tool: String,
    pub(crate) arguments: Value,
    /// The asking program's current directory: relative paths are taken
    /// from there.
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) reply: Reply,
}

/// This instance's socket. Removed again when dropped.
pub(crate) struct Listener {
    path: PathBuf,
    requests: Receiver<Request>,
}

impl Listener {
    /// Listen on this instance's socket. `wake` is called when a request
    /// is waiting, from another thread.
    pub(crate) fn start(wake: impl Fn() + Send + Sync + 'static) -> Result<Listener, String> {
        let dir = socket_dir().ok_or(NO_RUNTIME_DIR)?;
        make_private_dir(&dir)?;
        let path = dir.join(format!("{}.sock", std::process::id()));
        // A socket of an earlier process that had this pid.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)
            .map_err(|err| format!("cannot listen on {}: {err}", path.display()))?;
        make_private_file(&path)?;

        let (tx, requests) = channel();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (tx, wake) = (tx.clone(), wake.clone());
                std::thread::spawn(move || serve(stream, &tx, &*wake));
            }
        });
        Ok(Listener { path, requests })
    }

    /// The next request waiting, if any.
    pub(crate) fn next(&self) -> Option<Request> {
        self.requests.try_recv().ok()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Make `dir` (and its parents), readable only by the user.
#[cfg(unix)]
fn make_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|err| format!("cannot make {}: {err}", dir.display()))?;
    // (It may have been there with other permissions.)
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|err| format!("cannot protect {}: {err}", dir.display()))
}

/// Make `dir` (and its parents). It takes the access list of the folder
/// it is in, `%LOCALAPPDATA%`, which only the user (and the system) can
/// open.
#[cfg(windows)]
fn make_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|err| format!("cannot make {}: {err}", dir.display()))
}

/// Make the file at `path` readable and writable only by the user.
#[cfg(unix)]
fn make_private_file(path: &Path) -> Result<(), String> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|err| format!("cannot protect {}: {err}", path.display()))
}

/// (On Windows the socket has its folder's access list already.)
#[cfg(windows)]
fn make_private_file(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Read one request from `stream`, have the event loop answer it and
/// write the answer back.
fn serve(stream: UnixStream, requests: &Sender<Request>, wake: &dyn Fn()) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let mut line = String::new();
    let read = BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line);
    let answer = match read {
        Ok(_) => match serde_json::from_str::<Value>(&line) {
            Ok(request) => ask(request, requests, wake),
            Err(err) => Err(format!("not a request: {err}")),
        },
        Err(err) => Err(format!("cannot read the request: {err}")),
    };
    let message = match answer {
        Ok(result) => json!({ "result": result }),
        Err(error) => json!({ "error": error }),
    };
    let mut stream = stream;
    let _ = writeln!(stream, "{message}");
}

/// Hand `request` to the event loop and wait for its answer.
fn ask(request: Value, requests: &Sender<Request>, wake: &dyn Fn()) -> Result<Value, String> {
    let tool = request["tool"]
        .as_str()
        .ok_or("the request names no tool")?
        .to_string();
    let arguments = match request.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(arguments) => arguments.clone(),
    };
    let cwd = request["cwd"].as_str().map(PathBuf::from);
    let call_id = request["request_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (reply, answer) = channel();
    requests
        .send(Request {
            call_id: call_id.clone(),
            tool,
            arguments,
            cwd,
            reply: Reply {
                call_id,
                tool: request["tool"].as_str().unwrap_or_default().to_string(),
                answer: reply,
            },
        })
        .map_err(|_| "the editor is shutting down")?;
    wake();
    answer
        .recv_timeout(ANSWER_TIMEOUT)
        .map_err(|err| match err {
            std::sync::mpsc::RecvTimeoutError::Timeout => {
                "the editor did not answer in time".to_string()
            }
            std::sync::mpsc::RecvTimeoutError::Disconnected => {
                "the editor gave up waiting for the language server".to_string()
            }
        })?
}

/// The sockets of the running instances (and of any that ended without
/// removing theirs).
pub(crate) fn sockets() -> Vec<PathBuf> {
    let Some(dir) = socket_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sock"))
        .collect();
    found.sort();
    found
}

/// Why a call went wrong.
#[derive(Debug)]
pub(crate) enum CallError {
    /// Nothing listens on the socket: its instance has ended.
    Gone,
    /// The MCP client cancelled the request.
    Cancelled,
    /// The instance answered with an error, or the exchange failed.
    Failed(String),
}

/// Ask the instance listening on `socket` to run `tool`, for a program
/// whose current directory is `cwd`, and wait up to `wait` for the answer.
pub(crate) fn call(
    socket: &Path,
    tool: &str,
    arguments: &Value,
    cwd: &Path,
    wait: Duration,
) -> Result<Value, CallError> {
    call_with_cancel(socket, tool, arguments, cwd, wait, None)
}

/// `call`, with an optional cancellation flag checked while waiting.
pub(crate) fn call_with_cancel(
    socket: &Path,
    tool: &str,
    arguments: &Value,
    cwd: &Path,
    wait: Duration,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, CallError> {
    if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(CallError::Cancelled);
    }
    let mut stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) =>
        {
            return Err(CallError::Gone);
        }
        Err(err) => return Err(CallError::Failed(format!("cannot connect: {err}"))),
    };
    let failed = |err: std::io::Error| CallError::Failed(format!("lost the editor: {err}"));
    let read_slice = Duration::from_millis(100);
    stream
        .set_read_timeout(Some(if cancelled.is_some() {
            wait.min(read_slice)
        } else {
            wait
        }))
        .map_err(failed)?;
    let call_id = format!(
        "{}-{}",
        std::process::id(),
        NEXT_CALL_ID.fetch_add(1, Ordering::Relaxed)
    );
    let request =
        json!({ "tool": tool, "arguments": arguments, "cwd": cwd, "request_id": &call_id });
    writeln!(stream, "{request}").map_err(failed)?;
    let mut line = String::new();
    let deadline = std::time::Instant::now() + wait;
    let mut reader = BufReader::new(&stream);
    loop {
        if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            cancel_call(socket, cwd, &call_id);
            return Err(CallError::Cancelled);
        }
        match reader.read_line(&mut line) {
            Ok(0) => return Err(CallError::Failed("the editor closed the connection".into())),
            Ok(_) => break,
            Err(err) => {
                if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
                    cancel_call(socket, cwd, &call_id);
                    return Err(CallError::Cancelled);
                }
                if cancelled.is_some()
                    && matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    )
                    && std::time::Instant::now() < deadline
                {
                    continue;
                }
                return Err(failed(err));
            }
        }
    }
    if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        cancel_call(socket, cwd, &call_id);
        return Err(CallError::Cancelled);
    }
    let answer: Value = serde_json::from_str(&line)
        .map_err(|err| CallError::Failed(format!("the editor's answer is not JSON: {err}")))?;
    match answer.get("error") {
        Some(error) => Err(CallError::Failed(
            error.as_str().unwrap_or("unknown error").to_string(),
        )),
        None => Ok(answer["result"].clone()),
    }
}

fn cancel_call(socket: &Path, cwd: &Path, call_id: &str) {
    let _ = call(
        socket,
        "cancel_request",
        &json!({ "request_id": call_id }),
        cwd,
        Duration::from_secs(2),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_answered_through_the_event_loop() {
        // (Not while a test's app has a sandbox for its folders.)
        let _environment = crate::platform::sandbox::exclusive();
        let dir = std::env::temp_dir().join(format!("lighted-socket-test-{}", std::process::id()));
        // SAFETY: (the test sets the variable before anything reads it,
        // and no other test of this binary uses it.)
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        let listener = Listener::start(|| {}).expect("listen");
        let socket = sockets().pop().expect("the socket is listed");
        #[cfg(unix)]
        {
            let mode = std::fs::metadata(&socket).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // The "event loop": answers one request.
        let editor = std::thread::spawn(move || {
            loop {
                if let Some(request) = listener.next() {
                    assert_eq!(request.tool, "echo");
                    assert_eq!(request.cwd.as_deref(), Some(Path::new("/")));
                    let arguments = request.arguments.clone();
                    request.reply.send(Ok(arguments));
                    return listener;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let answer = call(
            &socket,
            "echo",
            &json!({ "x": 1 }),
            Path::new("/"),
            CALL_TIMEOUT,
        )
        .expect("answered");
        assert_eq!(answer, json!({ "x": 1 }));

        // Once the listener is gone, so is its socket.
        drop(editor.join().unwrap());
        assert!(!socket.exists());
        assert!(matches!(
            call(&socket, "echo", &json!({}), Path::new("/"), CALL_TIMEOUT),
            Err(CallError::Gone)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_call_does_not_connect_to_an_editor() {
        let cancelled = AtomicBool::new(true);
        let result = call_with_cancel(
            Path::new("/no-such-lighted-socket"),
            "editor_state",
            &json!({}),
            Path::new("/"),
            Duration::from_secs(1),
            Some(&cancelled),
        );
        assert!(matches!(result, Err(CallError::Cancelled)));
    }
}
