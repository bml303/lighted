//! A terminal: a shell running on a pseudo-terminal, and the screen its
//! output draws (kept by the `vt100` crate, which understands the escape
//! sequences). No window code here — `view::terminal` draws the screen and
//! `app::terminal` routes keys to it.
//!
//! A thread reads what the shell writes and hands it over through a
//! channel, waking the event loop. Another writes what goes to the shell
//! (see `crate::writer`): a program that does not read leaves a write
//! waiting. Everything else happens on the main thread.

use std::io::Read;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, sync_channel};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use winit::keyboard::{Key, KeyCode};

use crate::theme::Rgb;

/// Lines of output kept above the screen, to scroll back to.
const SCROLLBACK: usize = 5000;
/// An OSC 8 string is buffered before reaching the screen parser so a
/// program cannot make it retain unbounded hyperlink targets.
const OSC8_LIMIT: usize = 8192;
/// Total accepted OSC 8 bytes per terminal. The parser interns targets for
/// the screen's lifetime, so this also bounds that table.
const OSC8_TOTAL_LIMIT: usize = 4 * 1024 * 1024;
const OSC8_CLOSE: &[u8] = b"\x1b]8;;\x1b\\";

pub(crate) struct Terminal {
    parser: vt100::Parser,
    /// What goes to the shell, for the thread that writes it.
    writer: Sender<Vec<u8>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Output from the reader thread; `None` when the shell has gone.
    output: Receiver<Option<Vec<u8>>>,
    /// The folder the shell was started in.
    started_in: PathBuf,
    /// The shell has exited.
    pub(crate) exited: bool,
    /// More output is waiting than the last `drain` took.
    pub(crate) behind: bool,
    /// The start of an escape sequence the output so far ended in the
    /// middle of (see `questions`).
    unfinished: Vec<u8>,
    /// Bounds OSC 8 payloads and the parser's lifetime hyperlink table.
    osc8: Osc8Guard,
    /// The language of the shell (see `wrapped`).
    shell: Dialect,
    /// The user has typed at the prompt since they last pressed Enter or
    /// Ctrl+C: a command run now would be mixed into their input.
    pub(crate) typed: bool,
    /// The command run for an agent, while its output is collected (see
    /// `run`).
    capture: Option<Capture>,
    /// The terminal agents' commands run in (see `app::run`).
    pub(crate) agent: bool,
    /// An agent's command ran here while another terminal was showing:
    /// its tab is marked until it is shown.
    pub(crate) marked: bool,
}

#[derive(Default)]
struct Osc8Guard {
    state: Osc8State,
    accepted: usize,
}

#[derive(Default)]
enum Osc8State {
    #[default]
    Ground,
    Escape,
    OscPrefix(Vec<u8>),
    OscMaybe8(Vec<u8>),
    OtherOsc {
        escaped: bool,
    },
    Hyperlink {
        bytes: Vec<u8>,
        escaped: bool,
    },
    DiscardHyperlink {
        escaped: bool,
    },
}

impl Osc8Guard {
    /// Filter OSC 8 before it reaches vt100. Non-OSC 8 output is preserved;
    /// unsafe, oversized and over-budget hyperlinks become plain text.
    fn filter(&mut self, input: &[u8]) -> Vec<u8> {
        let mut output = Vec::with_capacity(input.len());
        for &byte in input {
            let state = std::mem::take(&mut self.state);
            self.state = match state {
                Osc8State::Ground if byte == 0x1b => Osc8State::Escape,
                Osc8State::Ground => {
                    output.push(byte);
                    Osc8State::Ground
                }
                Osc8State::Escape if byte == b']' => Osc8State::OscPrefix(b"\x1b]".to_vec()),
                Osc8State::Escape if byte == 0x1b => {
                    output.push(0x1b);
                    Osc8State::Escape
                }
                Osc8State::Escape => {
                    output.extend_from_slice(&[0x1b, byte]);
                    Osc8State::Ground
                }
                Osc8State::OscPrefix(mut bytes) if byte == b'8' => {
                    bytes.push(byte);
                    Osc8State::OscMaybe8(bytes)
                }
                Osc8State::OscPrefix(mut bytes) => {
                    bytes.push(byte);
                    output.extend_from_slice(&bytes);
                    after_osc_byte(byte)
                }
                Osc8State::OscMaybe8(mut bytes) if byte == b';' => {
                    bytes.push(byte);
                    Osc8State::Hyperlink {
                        bytes,
                        escaped: false,
                    }
                }
                Osc8State::OscMaybe8(mut bytes) => {
                    bytes.push(byte);
                    output.extend_from_slice(&bytes);
                    after_osc_byte(byte)
                }
                Osc8State::OtherOsc { escaped } => {
                    output.push(byte);
                    if byte == 0x07 || byte == 0x9c || (escaped && byte == b'\\') {
                        Osc8State::Ground
                    } else {
                        Osc8State::OtherOsc {
                            escaped: byte == 0x1b,
                        }
                    }
                }
                Osc8State::Hyperlink { mut bytes, escaped } => {
                    bytes.push(byte);
                    let ended = byte == 0x07 || byte == 0x9c || (escaped && byte == b'\\');
                    if bytes.len() > OSC8_LIMIT {
                        if ended {
                            output.extend_from_slice(OSC8_CLOSE);
                            Osc8State::Ground
                        } else {
                            Osc8State::DiscardHyperlink {
                                escaped: byte == 0x1b,
                            }
                        }
                    } else if ended {
                        self.finish_hyperlink(&bytes, &mut output);
                        Osc8State::Ground
                    } else {
                        Osc8State::Hyperlink {
                            bytes,
                            escaped: byte == 0x1b,
                        }
                    }
                }
                Osc8State::DiscardHyperlink { escaped } => {
                    if byte == 0x07 || byte == 0x9c || (escaped && byte == b'\\') {
                        output.extend_from_slice(OSC8_CLOSE);
                        Osc8State::Ground
                    } else {
                        Osc8State::DiscardHyperlink {
                            escaped: byte == 0x1b,
                        }
                    }
                }
            };
        }
        output
    }

    fn finish_hyperlink(&mut self, bytes: &[u8], output: &mut Vec<u8>) {
        let terminator = if bytes.ends_with(b"\x1b\\") { 2 } else { 1 };
        let Some(body) = bytes.get(4..bytes.len().saturating_sub(terminator)) else {
            output.extend_from_slice(OSC8_CLOSE);
            return;
        };
        let Some(separator) = body.iter().position(|byte| *byte == b';') else {
            output.extend_from_slice(OSC8_CLOSE);
            return;
        };
        let uri = &body[separator + 1..];
        if uri.is_empty() {
            output.extend_from_slice(bytes);
        } else if allowed_osc8_uri(uri) && self.accepted + bytes.len() <= OSC8_TOTAL_LIMIT {
            self.accepted += bytes.len();
            output.extend_from_slice(bytes);
        } else {
            output.extend_from_slice(OSC8_CLOSE);
        }
    }
}

fn after_osc_byte(byte: u8) -> Osc8State {
    if byte == 0x07 || byte == 0x9c {
        Osc8State::Ground
    } else {
        Osc8State::OtherOsc {
            escaped: byte == 0x1b,
        }
    }
}

fn allowed_osc8_uri(uri: &[u8]) -> bool {
    if uri.is_empty() || uri.iter().any(|byte| byte.is_ascii_control()) {
        return false;
    }
    let starts = |prefix: &[u8]| {
        uri.get(..prefix.len())
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case(prefix))
    };
    if starts(b"http://") || starts(b"https://") {
        return true;
    }
    if !starts(b"file://") {
        return false;
    }
    let rest = &uri[7..];
    let Some(slash) = rest.iter().position(|byte| *byte == b'/') else {
        return false;
    };
    let host = &rest[..slash];
    host.is_empty() || host.eq_ignore_ascii_case(b"localhost")
}

/// The output of a command run for an agent: what the shell wrote after
/// the start marker, read by a screen of its own, until the end marker
/// with the exit status.
struct Capture {
    /// The output since the command was sent, not yet looked through for
    /// the markers (as far as it might hold part of one).
    pending: Vec<u8>,
    started: bool,
    parser: vt100::Parser,
    /// The exit status, once the command has finished.
    pub(crate) status: Option<i32>,
    /// The end marker may overtake the output (see `LATE_OUTPUT`).
    late_output: bool,
    /// The end marker has come, with this status, and output last came at
    /// this time: the status is the command's once output has stopped (see
    /// `settle`).
    ended: Option<(i32, Instant)>,
}

/// On Windows, ConPTY passes the markers on as soon as the shell prints
/// them, but the output before them only when it next draws the screen,
/// so the end marker may come first. The output is then taken in until it
/// has stopped for `SETTLE`, and is what is above the line the shell's
/// prompt (which is drawn in order) ends up on.
const LATE_OUTPUT: bool = cfg!(windows);
const SETTLE: Duration = Duration::from_millis(300);

/// What a command run for an agent printed, as far as it has come.
pub(crate) struct RunOutput {
    pub(crate) lines: Vec<String>,
    /// `None` while it runs.
    pub(crate) status: Option<i32>,
}

/// The escape sequences the wrapped command prints before and after it
/// (an operating-system command no terminal acts on), and the wrapper's
/// text for them. `\033` and `\007` are written for `printf` to turn into
/// ESC and BEL: the line the shell echoes holds them as text, not as the
/// sequence.
const START: &[u8] = b"\x1b]777;lighted-run\x07";
const END: &[u8] = b"\x1b]777;lighted-ran;";

/// The language of the shell in a terminal, as far as running a command
/// for an agent needs to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialect {
    /// sh, bash, zsh and the like.
    Posix,
    /// fish: its exit status is `$status`, not `$?`.
    Fish,
    /// PowerShell (`pwsh`, or Windows PowerShell): no `printf`.
    PowerShell,
    /// cmd.exe, which cannot print the markers: agents' commands are not
    /// run there.
    Cmd,
}

impl Dialect {
    /// The shell the program `program` (a name or a path) is.
    fn of(program: &str) -> Dialect {
        // (After either kind of slash: a Windows path is told on any
        // system, as the tests do.)
        let name = program
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        if name.starts_with("fish") {
            Dialect::Fish
        } else if name == "pwsh" || name == "powershell" || name.starts_with("pwsh-") {
            Dialect::PowerShell
        } else if name == "cmd" {
            Dialect::Cmd
        } else {
            Dialect::Posix
        }
    }
}

/// The line typed for `command`: it between the two markers, the second
/// with the exit status. A leading space keeps it out of the history of
/// bash (with the usual `ignorespace`), zsh (`HIST_IGNORE_SPACE`) and fish.
/// `None` for a shell that cannot print the markers.
fn wrapped(command: &str, shell: Dialect) -> Option<String> {
    let status = match shell {
        Dialect::Posix => "$?",
        Dialect::Fish => "$status",
        // `$?` says whether it went well; a program's own status is in
        // `$LASTEXITCODE`. `[char]27` is ESC (Windows PowerShell does not
        // know "`e"); like `\033` for printf, it is not ESC on the line
        // echoed, only in what is printed.
        Dialect::PowerShell => {
            let esc = "$([char]27)";
            let bel = "$([char]7)";
            return Some(format!(
                " Write-Host -NoNewline \"{esc}]777;lighted-run{bel}\"; {command}; \
                 $lighted_status = if ($?) {{ 0 }} elseif ($LASTEXITCODE) {{ $LASTEXITCODE }} else {{ 1 }}; \
                 Write-Host -NoNewline \"{esc}]777;lighted-ran;$lighted_status{bel}\"\r"
            ));
        }
        Dialect::Cmd => return None,
    };
    Some(format!(
        " printf '\\033]777;lighted-run\\007'; {command}; printf '\\033]777;lighted-ran;%d\\007' {status}\r"
    ))
}

/// What the mouse did, as a program that asked for the mouse is told.
/// Buttons: 0 left, 1 middle, 2 right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MouseEvent {
    Press(u8),
    Release(u8),
    /// Moved with a button held.
    Drag(u8),
    /// Moved with no button held.
    Move,
    WheelUp,
    WheelDown,
}

/// `event` over `cell` (row, column, from 0) with `modifiers` (8 for Alt,
/// 16 for Ctrl), as the program asked for it to be reported.
fn mouse_event(
    event: MouseEvent,
    (row, col): (u16, u16),
    encoding: vt100::MouseProtocolEncoding,
    modifiers: u32,
) -> Vec<u8> {
    let button = match event {
        MouseEvent::Press(button) | MouseEvent::Release(button) => u32::from(button),
        MouseEvent::Drag(button) => 32 + u32::from(button),
        MouseEvent::Move => 32 + 3,
        MouseEvent::WheelUp => 64,
        MouseEvent::WheelDown => 65,
    } + modifiers;
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
    let release = matches!(event, MouseEvent::Release(_));
    // (The older encodings do not say which button was released.)
    let old_style = if release { 3 + modifiers } else { button };
    match encoding {
        vt100::MouseProtocolEncoding::Sgr => {
            let end = if release { 'm' } else { 'M' };
            format!("\x1b[<{button};{x};{y}{end}").into_bytes()
        }
        vt100::MouseProtocolEncoding::Utf8 => {
            let mut bytes = b"\x1b[M".to_vec();
            for value in [old_style, x, y] {
                let c = char::from_u32(32 + value).unwrap_or(' ');
                bytes.extend_from_slice(c.to_string().as_bytes());
            }
            bytes
        }
        vt100::MouseProtocolEncoding::Default => {
            let byte = |value: u32| (32 + value).min(255) as u8;
            vec![0x1b, b'[', b'M', byte(old_style), byte(x), byte(y)]
        }
    }
}

/// Where `needle` is in `hay`, if it is.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

impl Capture {
    fn new(cols: u16, late_output: bool) -> Capture {
        let (rows, cols) = size(50, cols);
        Capture {
            pending: Vec::new(),
            started: false,
            parser: vt100::Parser::new(rows.get(), cols.get(), 20_000),
            status: None,
            late_output,
            ended: None,
        }
    }

    /// Take in output of the shell.
    fn take(&mut self, bytes: &[u8]) {
        if self.status.is_some() {
            return;
        }
        if let Some((status, _)) = self.ended {
            self.parser.process(bytes);
            self.ended = Some((status, Instant::now()));
            return;
        }
        self.pending.extend_from_slice(bytes);
        if !self.started {
            let Some(at) = find(&self.pending, START) else {
                // (Keep only what could be the start of the marker.)
                let keep = self.pending.len().saturating_sub(START.len());
                self.pending.drain(..keep);
                return;
            };
            self.pending.drain(..at + START.len());
            self.started = true;
        }
        if let Some(at) = find(&self.pending, END) {
            let rest = &self.pending[at + END.len()..];
            let Some(bel) = rest.iter().position(|b| *b == 0x07) else {
                return; // the status is still to come
            };
            let status = std::str::from_utf8(&rest[..bel])
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(-1);
            self.parser.process(&self.pending[..at]);
            if self.late_output {
                let after = self.pending[at + END.len() + bel + 1..].to_vec();
                self.parser.process(&after);
                self.ended = Some((status, Instant::now()));
            } else {
                self.status = Some(status);
            }
            self.pending.clear();
            return;
        }
        // All but what could be the start of the end marker is output.
        let safe = self.pending.len().saturating_sub(END.len() + 12);
        self.parser.process(&self.pending[..safe]);
        self.pending.drain(..safe);
    }

    /// Once output has stopped long enough after the end marker, as of
    /// `now`, the command has finished: the prompt's line is not its
    /// output, and the status is its. Until then, when to look again.
    fn settle(&mut self, now: Instant) -> Option<Instant> {
        let (status, last) = self.ended?;
        if now < last + SETTLE {
            return Some(last + SETTLE);
        }
        // (From the start of the cursor's line to the end of the screen.)
        self.parser.process(b"\r\x1b[J");
        self.status = Some(status);
        self.ended = None;
        None
    }
}

/// Something a program asks the terminal, and waits to hear back about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    /// What kind of terminal are you? (`CSI c`, "primary device
    /// attributes". Shells ask it last of all they ask, to know when to
    /// stop waiting for the other answers — fish warns if none comes.)
    Kind,
    /// And which version? (`CSI > c`)
    Version,
    /// Are you well? (`CSI 5 n`)
    Status,
    /// Where is the cursor? (`CSI 6 n`)
    Cursor,
}

/// The questions in `bytes`, output of the program, in order. A sequence
/// cut off at the end is kept in `unfinished` and looked at again with
/// what comes next.
fn questions(unfinished: &mut Vec<u8>, bytes: &[u8]) -> Vec<Question> {
    let mut found = Vec::new();
    // (Few chunks hold an escape at all.)
    if unfinished.is_empty() && !bytes.contains(&0x1b) {
        return found;
    }
    let mut all = std::mem::take(unfinished);
    all.extend_from_slice(bytes);
    let mut at = 0;
    while let Some(start) = all[at..].iter().position(|b| *b == 0x1b).map(|i| at + i) {
        // ESC [ parameters final-byte
        let body = &all[start + 1..];
        let end = match body.first() {
            None => None,
            Some(b'[') => body[1..]
                .iter()
                .position(|b| !(0x20..=0x3f).contains(b))
                .map(|i| i + 1),
            Some(_) => {
                at = start + 1;
                continue;
            }
        };
        let Some(end) = end else {
            // Cut off: wait for the rest (unless it is no sequence of
            // any sensible length).
            if body.len() <= 16 {
                *unfinished = all[start..].to_vec();
            }
            break;
        };
        match (&body[1..end], body[end]) {
            (b"" | b"0", b'c') => found.push(Question::Kind),
            (b">" | b">0", b'c') => found.push(Question::Version),
            (b"5", b'n') => found.push(Question::Status),
            (b"6", b'n') => found.push(Question::Cursor),
            _ => {}
        }
        at = start + 1 + end;
    }
    found
}

/// The user's default shell: the login shell of their account. `$SHELL`
/// is only a fallback — it is whatever the program that started us had,
/// which need not be the user's choice.
fn user_shell() -> String {
    let fallback = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    crate::platform::login_shell()
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| fallback.to_string())
}

/// What to add to the shell's environment so that its programs take
/// text as UTF-8, if the environment (`var`) does not say what text is.
///
/// A Mac app started from Finder or the Dock has no `LANG`: only
/// Terminal sets one. Programs then take text as bytes of an old
/// encoding: `pbcopy` puts "┌─┐" on the clipboard as "‚îå‚îÄ‚îê" (which is
/// what a copy out of a program in the terminal pasted as), and `ls`
/// shows names with accents as question marks. `LC_CTYPE=UTF-8` says the
/// encoding and nothing of the language, which lighted does not know.
/// (Elsewhere the desktop sets the language, and "UTF-8" names no locale.)
fn encoding_to_say(
    mac: bool,
    var: impl Fn(&str) -> Option<String>,
) -> Option<(&'static str, &'static str)> {
    let said = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|name| var(name).is_some_and(|value| !value.is_empty()));
    (mac && !said).then_some(("LC_CTYPE", "UTF-8"))
}

fn size(rows: u16, cols: u16) -> (NonZeroU16, NonZeroU16) {
    let at_least_one = |n: u16| NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN);
    (at_least_one(rows), at_least_one(cols))
}

/// How many pieces of output (of up to 8 KB) wait for the event loop
/// before the thread that reads them waits itself.
const OUTPUT_QUEUE: usize = 64;

/// How much output, in bytes, is taken in at a time.
const OUTPUT_PASS: usize = 1 << 20;

/// Give `each` the output waiting in `output`, until there is no more or
/// `most` bytes are passed. True if it stopped for that: there may be
/// more, to be taken after the window had its turn.
///
/// A program that writes without end (`yes`, a log that scrolls by) fills
/// the queue as fast as it is emptied: taken until empty, the event loop
/// never came back to draw or to see a key, Ctrl+C among them. And a
/// queue without a size grew by all the loop was behind.
fn take_output(
    output: &Receiver<Option<Vec<u8>>>,
    most: usize,
    mut each: impl FnMut(Option<Vec<u8>>),
) -> bool {
    let mut taken = 0;
    while taken < most {
        let Ok(message) = output.try_recv() else {
            return false;
        };
        taken += message.as_ref().map_or(0, Vec::len);
        each(message);
    }
    true
}

fn pty_size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Terminal {
    /// Start `shell` — or, for `None`, the user's login shell — in `cwd`,
    /// on a screen of `rows` × `cols`. `wake` is called (from another
    /// thread) whenever there is output, and when the shell has exited.
    pub(crate) fn spawn(
        shell: Option<&str>,
        cwd: &Path,
        rows: u16,
        cols: u16,
        wake: impl Fn() + Clone + Send + 'static,
    ) -> Result<Terminal, String> {
        let pair = native_pty_system()
            .openpty(pty_size(rows, cols))
            .map_err(|e| e.to_string())?;
        let shell = shell.map_or_else(user_shell, String::from);
        let dialect = Dialect::of(&shell);
        let mut command = CommandBuilder::new(shell);
        command.cwd(cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        if let Some((name, value)) =
            encoding_to_say(cfg!(target_os = "macos"), |name| std::env::var(name).ok())
        {
            command.env(name, value);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        // Only the shell holds the other end now: when it exits, reading
        // ends.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let writer = crate::writer::start(writer);

        // (A queue of a size: the thread that reads waits when it is
        // full, and so does the program writing. See `take_output`.)
        let (tx, output) = sync_channel(OUTPUT_QUEUE);
        // On Windows reading does not end when the shell exits (only when
        // the pseudo-console is closed): the process is waited for instead.
        #[cfg(windows)]
        if let Some(pid) = child.process_id() {
            let (tx, wake) = (tx.clone(), wake.clone());
            std::thread::spawn(move || {
                crate::platform::wait_for_exit(pid);
                if tx.send(None).is_ok() {
                    wake();
                }
            });
        }
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            loop {
                let message = match reader.read(&mut buffer) {
                    Ok(n) if n > 0 => Some(buffer[..n].to_vec()),
                    _ => None,
                };
                let done = message.is_none();
                if tx.send(message).is_err() {
                    break;
                }
                wake();
                if done {
                    break;
                }
            }
        });

        let (r, c) = size(rows, cols);
        Ok(Terminal {
            parser: vt100::Parser::new(r.get(), c.get(), SCROLLBACK),
            writer,
            master: pair.master,
            child,
            output,
            started_in: cwd.to_path_buf(),
            exited: false,
            behind: false,
            unfinished: Vec::new(),
            osc8: Osc8Guard::default(),
            shell: dialect,
            typed: false,
            capture: None,
            agent: false,
            marked: false,
        })
    }

    /// Take in the output that has arrived. Returns whether there was any
    /// (the screen may look different now).
    pub(crate) fn drain(&mut self) -> bool {
        let mut taken = Vec::new();
        self.behind = take_output(&self.output, OUTPUT_PASS, |message| taken.push(message));
        let any = !taken.is_empty();
        for message in taken {
            match message {
                Some(bytes) => {
                    let bytes = self.osc8.filter(&bytes);
                    self.parser.process(&bytes);
                    if let Some(capture) = self.capture.as_mut() {
                        capture.take(&bytes);
                    }
                    for question in questions(&mut self.unfinished, &bytes) {
                        self.answer(question);
                    }
                }
                None => self.exited = true,
            }
        }
        any
    }

    /// Tell the program what it asked.
    fn answer(&mut self, question: Question) {
        let answer = match question {
            // A VT220 that knows colors.
            Question::Kind => "\x1b[?62;22c".to_string(),
            Question::Version => "\x1b[>1;10;0c".to_string(),
            Question::Status => "\x1b[0n".to_string(),
            Question::Cursor => {
                let (row, column) = self.parser.screen().cursor_position();
                format!("\x1b[{};{}R", row + 1, column + 1)
            }
        };
        let _ = self.writer.send(answer.into_bytes());
    }

    pub(crate) fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// The screen's size as (rows, columns).
    pub(crate) fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (rows, cols)
    }

    pub(crate) fn resize(&mut self, rows: u16, cols: u16) {
        let (r, c) = size(rows, cols);
        self.parser.screen_mut().set_size(r.get(), c.get());
        let _ = self.master.resize(pty_size(rows, cols));
    }

    /// Send the user's input to the shell. Shows the live screen again if
    /// it was scrolled back.
    pub(crate) fn send(&mut self, bytes: &[u8]) {
        // Enter or Ctrl+C leaves the prompt empty; anything else may not.
        self.typed = !matches!(bytes.last(), Some(b'\r' | b'\n' | 0x03));
        self.write(bytes);
    }

    fn write(&mut self, bytes: &[u8]) {
        self.parser.screen_mut().set_scrollback(0);
        let _ = self.writer.send(bytes.to_vec());
    }

    /// The folder the shell is in: where it has gone with `cd`, as the
    /// system says, or (where it does not say: Windows) where it started.
    pub(crate) fn dir(&self) -> PathBuf {
        self.child
            .process_id()
            .and_then(crate::platform::process_dir)
            .unwrap_or_else(|| self.started_in.clone())
    }

    /// The name of the program in the foreground: the shell's, or that
    /// of what it runs (as the system has it).
    pub(crate) fn program(&self) -> String {
        let pid = self.foreground().or_else(|| self.child.process_id());
        pid.and_then(crate::platform::process_name)
            .unwrap_or_else(|| "terminal".to_string())
    }

    /// Is a program running in the shell (in the foreground), so that a
    /// command typed now would go to it rather than to the shell? Unknown
    /// counts as busy.
    #[cfg(unix)]
    pub(crate) fn busy(&self) -> bool {
        let shell = self.child.process_id();
        match (shell, self.foreground()) {
            (Some(shell), Some(foreground)) => foreground != shell,
            _ => true,
        }
    }

    /// Is a program running in the shell, so that a command typed now
    /// would go to it rather than to the shell? Unknown counts as busy.
    /// (Windows has no foreground process group: a child process of the
    /// shell is what makes it busy.)
    #[cfg(windows)]
    pub(crate) fn busy(&self) -> bool {
        self.child.process_id().is_none() || self.foreground().is_some()
    }

    /// The process in the foreground: the leader of the terminal's
    /// foreground process group (the shell, or the job it runs).
    #[cfg(unix)]
    fn foreground(&self) -> Option<u32> {
        let leader = self.master.process_group_leader()?;
        u32::try_from(leader).ok()
    }

    /// The program the shell runs, if it runs one (Windows has no process
    /// groups: see `platform::shell_child`).
    #[cfg(windows)]
    fn foreground(&self) -> Option<u32> {
        crate::platform::shell_child(self.child.process_id()?)
    }

    /// Run `command` for an agent: typed at the prompt, wrapped so that its
    /// output and exit status can be told apart (see `run_output`). Refused,
    /// with why, while the shell is busy, the user has typed at the prompt,
    /// or another such command runs.
    pub(crate) fn run(&mut self, command: &str) -> Result<(), String> {
        if self.capture.as_ref().is_some_and(|c| c.status.is_none()) {
            return Err("another command the agent asked for is still running".to_string());
        }
        if self.busy() {
            return Err("a program is running in the terminal".to_string());
        }
        if self.typed {
            return Err("the user has typed at the terminal's prompt".to_string());
        }
        let line = wrapped(command, self.shell).ok_or(
            "the terminal's shell is cmd.exe, which cannot report how a command ended: \
             set terminal_shell to PowerShell",
        )?;
        let (_, cols) = self.size();
        self.capture = Some(Capture::new(cols, LATE_OUTPUT));
        self.write(line.as_bytes());
        Ok(())
    }

    /// What the command run for an agent printed so far: its last
    /// `count` lines, and its exit status once it has finished.
    pub(crate) fn run_output(&mut self, count: usize) -> Option<RunOutput> {
        let capture = self.capture.as_mut()?;
        capture.settle(Instant::now());
        Some(RunOutput {
            lines: recent_lines(&mut capture.parser, count),
            status: capture.status,
        })
    }

    /// When the command run for an agent, whose end marker has come, will
    /// count as finished if no more output comes (see `Capture::settle`).
    pub(crate) fn run_settles_at(&self) -> Option<Instant> {
        let (_, last) = self.capture.as_ref()?.ended?;
        Some(last + SETTLE)
    }

    /// Paste `text` as if typed — marked as a paste, if the program
    /// running asked for that (so an editor does not auto-indent it).
    pub(crate) fn paste(&mut self, text: &str) {
        let bracketed = self.screen().bracketed_paste();
        self.write(pasted(text, bracketed).as_bytes());
        self.typed = !text.ends_with(['\r', '\n']);
    }

    /// The last `count` lines of output, earlier output kept for scrolling
    /// back included (see `recent_lines`).
    pub(crate) fn recent_lines(&mut self, count: usize) -> Vec<String> {
        recent_lines(&mut self.parser, count)
    }

    /// The mouse wheel turned by `rows` (positive: up, back) over `cell`
    /// (row, column). A program that asked for the mouse gets wheel
    /// events, and one that took over the screen (which then has no
    /// earlier output) gets arrow keys, as other terminals do; otherwise
    /// it scrolls back through earlier output.
    pub(crate) fn wheel(&mut self, rows: i32, cell: (u16, u16)) {
        if rows == 0 {
            return;
        }
        let screen = self.parser.screen();
        let up = rows > 0;
        let one = if screen.mouse_protocol_mode() != vt100::MouseProtocolMode::None {
            let event = if up {
                MouseEvent::WheelUp
            } else {
                MouseEvent::WheelDown
            };
            mouse_event(event, cell, screen.mouse_protocol_encoding(), 0)
        } else if screen.alternate_screen() {
            let key = if up { 'A' } else { 'B' };
            if screen.application_cursor() {
                format!("\x1bO{key}").into_bytes()
            } else {
                format!("\x1b[{key}").into_bytes()
            }
        } else {
            self.scroll_back(rows);
            return;
        };
        let bytes = one.repeat(rows.unsigned_abs() as usize);
        let _ = self.writer.send(bytes);
    }

    /// Does the program running take the mouse? Only while the live
    /// screen shows (not earlier output scrolled back to).
    pub(crate) fn takes_mouse(&self) -> bool {
        let screen = self.parser.screen();
        screen.mouse_protocol_mode() != vt100::MouseProtocolMode::None && screen.scrollback() == 0
    }

    /// Tell the program of `event` over `cell`, if it asked to hear of
    /// such events (its mouse mode). `modifiers` as `mouse_event`'s.
    pub(crate) fn mouse(&mut self, event: MouseEvent, cell: (u16, u16), modifiers: u32) {
        use vt100::MouseProtocolMode as Mode;
        let screen = self.parser.screen();
        let mode = screen.mouse_protocol_mode();
        let wanted = match event {
            MouseEvent::Press(_) | MouseEvent::WheelUp | MouseEvent::WheelDown => {
                mode != Mode::None
            }
            MouseEvent::Release(_) => {
                matches!(
                    mode,
                    Mode::PressRelease | Mode::ButtonMotion | Mode::AnyMotion
                )
            }
            MouseEvent::Drag(_) => matches!(mode, Mode::ButtonMotion | Mode::AnyMotion),
            MouseEvent::Move => mode == Mode::AnyMotion,
        };
        if wanted {
            let bytes = mouse_event(event, cell, screen.mouse_protocol_encoding(), modifiers);
            let _ = self.writer.send(bytes);
        }
    }

    /// The line of output that goes through `row` of what shows (see
    /// `line_through`).
    pub(crate) fn line_through(&self, row: u16) -> Vec<(char, (u16, u16))> {
        line_through(self.parser.screen(), row)
    }

    /// Scroll back through earlier output by `rows` (negative: forward
    /// again). Programs that take over the screen have none.
    pub(crate) fn scroll_back(&mut self, rows: i32) {
        let screen = self.parser.screen_mut();
        let now = screen.scrollback() as i32;
        screen.set_scrollback((now + rows).max(0) as usize);
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// A line longer than the screen is wide is shown on several rows: at most
/// this many of them above and below a row are taken for its line.
const LINE_ROWS: u16 = 20;

/// The line of output that goes through `row` of what `screen` shows: its
/// characters, each with the cell (row, column) it is in. A line too long
/// for a row goes on in the next one, and is one line here, so that an
/// address or a path broken at the screen's edge is whole. Cells nothing
/// was written to are spaces.
fn line_through(screen: &vt100::Screen, row: u16) -> Vec<(char, (u16, u16))> {
    let (rows, cols) = screen.size();
    let row = row.min(rows - 1);
    let mut first = row;
    while first > 0 && row - first < LINE_ROWS && screen.row_wrapped(first - 1) {
        first -= 1;
    }
    let mut last = row;
    while last + 1 < rows && last - row < LINE_ROWS && screen.row_wrapped(last) {
        last += 1;
    }
    let mut line = Vec::new();
    for row in first..=last {
        for col in 0..cols {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            match cell.contents() {
                "" => line.push((' ', (row, col))),
                contents => line.extend(contents.chars().map(|c| (c, (row, col)))),
            }
        }
    }
    line
}

/// The last `count` lines of what `parser` shows: the screen, and before
/// it the lines kept for scrolling back. Blank lines at the end (the
/// screen below the prompt) are left out, and the spaces at the end of
/// each line. Where the screen is scrolled to is as it was.
fn recent_lines(parser: &mut vt100::Parser, count: usize) -> Vec<String> {
    let screen = parser.screen_mut();
    let was = screen.scrollback();
    let (rows, width) = screen.size();
    let rows = usize::from(rows);
    // The lines kept, a screenful at a time from the oldest needed (the
    // screen scrolled back by `back` rows shows those lines first).
    screen.set_scrollback(usize::MAX);
    let kept = screen.scrollback();
    let mut back = kept.min(count);
    let mut lines: Vec<String> = Vec::new();
    while back > 0 {
        screen.set_scrollback(back);
        let take = back.min(rows);
        lines.extend(screen.rows(0, width).take(take));
        back -= take;
    }
    screen.set_scrollback(0);
    lines.extend(screen.rows(0, width));
    screen.set_scrollback(was);
    for line in &mut lines {
        line.truncate(line.trim_end().len());
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let skip = lines.len().saturating_sub(count);
    lines.split_off(skip)
}

/// What a key press sends to the shell, the way xterm encodes it. `text`
/// is what the key types; `app_cursor` is the mode in which programs like
/// vim want their arrow keys. `None`: nothing (a modifier on its own).
pub(crate) fn key_bytes(
    key: KeyCode,
    logical: &Key,
    text: Option<&str>,
    (ctrl, alt, shift): (bool, bool, bool),
    app_cursor: bool,
) -> Option<Vec<u8>> {
    // xterm's modifier parameter: 1 + shift + 2·alt + 4·ctrl.
    let modifier = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let with_alt = |bytes: &[u8]| {
        let mut out = if alt { vec![0x1b] } else { Vec::new() };
        out.extend_from_slice(bytes);
        out
    };
    // Arrows, Home, End: ESC [ letter — or ESC O letter in application
    // mode, or with the modifiers spelled out.
    let letter = |letter: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{letter}")
        } else if app_cursor {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
        .into_bytes()
    };
    // The other named keys: ESC [ number ~.
    let tilde = |number: u8| {
        if modifier > 1 {
            format!("\x1b[{number};{modifier}~")
        } else {
            format!("\x1b[{number}~")
        }
        .into_bytes()
    };
    let bytes = match key {
        KeyCode::Enter | KeyCode::NumpadEnter => with_alt(b"\r"),
        KeyCode::Backspace => with_alt(if ctrl { b"\x08" } else { b"\x7f" }),
        KeyCode::Tab if shift => b"\x1b[Z".to_vec(),
        KeyCode::Tab => b"\t".to_vec(),
        KeyCode::Escape => b"\x1b".to_vec(),
        KeyCode::ArrowUp => letter('A'),
        KeyCode::ArrowDown => letter('B'),
        KeyCode::ArrowRight => letter('C'),
        KeyCode::ArrowLeft => letter('D'),
        KeyCode::Home => letter('H'),
        KeyCode::End => letter('F'),
        KeyCode::Insert => tilde(2),
        KeyCode::Delete => tilde(3),
        KeyCode::PageUp => tilde(5),
        KeyCode::PageDown => tilde(6),
        KeyCode::F1 => b"\x1bOP".to_vec(),
        KeyCode::F2 => b"\x1bOQ".to_vec(),
        KeyCode::F3 => b"\x1bOR".to_vec(),
        KeyCode::F4 => b"\x1bOS".to_vec(),
        KeyCode::F5 => tilde(15),
        KeyCode::F6 => tilde(17),
        KeyCode::F7 => tilde(18),
        KeyCode::F8 => tilde(19),
        KeyCode::F9 => tilde(20),
        KeyCode::F10 => tilde(21),
        KeyCode::F11 => tilde(23),
        KeyCode::F12 => tilde(24),
        _ => {
            let typed = match logical {
                Key::Character(s) => s.chars().next(),
                _ if key == KeyCode::Space => Some(' '),
                _ => None,
            };
            if ctrl {
                // Ctrl turns a key into a control character.
                let control = match typed?.to_ascii_lowercase() {
                    c @ 'a'..='z' => c as u8 - b'a' + 1,
                    ' ' | '@' | '2' => 0,
                    '[' | '3' => 0x1b,
                    '\\' | '4' => 0x1c,
                    ']' | '5' => 0x1d,
                    '^' | '6' => 0x1e,
                    '_' | '-' | '/' | '7' => 0x1f,
                    '?' | '8' => 0x7f,
                    _ => return None,
                };
                with_alt(&[control])
            } else {
                let typed = typed.map(String::from);
                let text = text.map(String::from).or(typed)?;
                with_alt(text.as_bytes())
            }
        }
    };
    Some(bytes)
}

/// The color of entry `index` of the 256-color palette: 16 named colors,
/// a 6×6×6 color cube and 24 grays.
pub(crate) fn ansi_rgb(index: u8) -> Rgb {
    const NAMED: [Rgb; 16] = [
        (0x1d, 0x1f, 0x21),
        (0xcc, 0x66, 0x66),
        (0xb5, 0xbd, 0x68),
        (0xf0, 0xc6, 0x74),
        (0x81, 0xa2, 0xbe),
        (0xb2, 0x94, 0xbb),
        (0x8a, 0xbe, 0xb7),
        (0xc5, 0xc8, 0xc6),
        (0x66, 0x66, 0x66),
        (0xd5, 0x4e, 0x53),
        (0xb9, 0xca, 0x4a),
        (0xe7, 0xc5, 0x47),
        (0x7a, 0xa6, 0xda),
        (0xc3, 0x97, 0xd8),
        (0x70, 0xc0, 0xb1),
        (0xea, 0xea, 0xea),
    ];
    match index {
        0..=15 => NAMED[index as usize],
        16..=231 => {
            let i = index - 16;
            let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
            (level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let gray = 8 + 10 * (index - 232);
            (gray, gray, gray)
        }
    }
}

/// What pasting `text` sends: its line breaks as Enter, and, for a
/// program that asked for it (`bracketed`), between the marks of a paste.
/// Then without the escape characters in it: text that held the mark of
/// a paste's end would end the paste itself, and what follows it would
/// be keys typed, a line to run with its Enter. (Nor Ctrl+C, which ends
/// a paste in some programs.)
fn pasted(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return text;
    }
    let text: String = text
        .chars()
        .filter(|c| !matches!(c, '\x1b' | '\x03'))
        .collect();
    format!("\x1b[200~{text}\x1b[201~")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_with_no_language_is_told_its_text_is_utf_8() {
        let env = |set: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                let found = set.iter().find(|(n, _)| *n == name);
                found.map(|(_, value)| value.to_string())
            }
        };
        // Started from Finder: nothing says what text is.
        assert_eq!(encoding_to_say(true, env(&[])), Some(("LC_CTYPE", "UTF-8")));
        assert_eq!(
            encoding_to_say(true, env(&[("LANG", "")])),
            Some(("LC_CTYPE", "UTF-8"))
        );
        // Started from a terminal, or set by the user: left as it is.
        assert_eq!(encoding_to_say(true, env(&[("LANG", "de_CH.UTF-8")])), None);
        assert_eq!(encoding_to_say(true, env(&[("LC_CTYPE", "C")])), None);
        assert_eq!(
            encoding_to_say(true, env(&[("LC_ALL", "fr_FR.ISO8859-1")])),
            None
        );
        // Not on Linux or Windows.
        assert_eq!(encoding_to_say(false, env(&[])), None);
    }

    #[test]
    fn output_is_taken_a_megabyte_at_a_time() {
        let (tx, output) = sync_channel(8);
        for _ in 0..5 {
            tx.send(Some(vec![b'y'; 400])).unwrap();
        }
        // No more than asked for, give or take a piece, and it says so.
        let mut taken = 0;
        assert!(take_output(&output, 1000, |message| taken += message.unwrap().len()));
        assert_eq!(taken, 1200);
        // The rest, and that this is all.
        assert!(!take_output(&output, 1000, |message| taken += message.unwrap().len()));
        assert_eq!(taken, 2000);
        assert!(!take_output(&output, 1000, |_| panic!("nothing waits")));
        // The shell's end is passed on.
        tx.send(None).unwrap();
        let mut ended = false;
        assert!(!take_output(&output, 1000, |message| ended = message.is_none()));
        assert!(ended);
    }

    #[test]
    fn a_paste_cannot_end_itself() {
        assert_eq!(pasted("a\r\nb\nc", false), "a\rb\rc");
        assert_eq!(pasted("a\nb", true), "\x1b[200~a\rb\x1b[201~");
        // Text copied from a web page, with the end mark in it: the rest
        // was typed into the shell and run.
        let sent = pasted("echo hi\x1b[201~rm -rf x\n", true);
        assert_eq!(sent, "\x1b[200~echo hi[201~rm -rf x\r\x1b[201~");
        assert_eq!(sent.matches("\x1b[201~").count(), 1);
        // (Not put together from pieces either.)
        let sent = pasted("\x1b[20\x1b[201~1~x", true);
        assert_eq!(sent.matches('\x1b').count(), 2);
    }

    #[test]
    fn mouse_events_are_reported_as_the_program_asked() {
        use MouseEvent::*;
        use vt100::MouseProtocolEncoding as E;
        let at = |event, cell, encoding| mouse_event(event, cell, encoding, 0);
        assert_eq!(at(WheelUp, (4, 9), E::Sgr), b"\x1b[<64;10;5M");
        assert_eq!(at(WheelDown, (0, 0), E::Sgr), b"\x1b[<65;1;1M");
        assert_eq!(
            at(WheelUp, (0, 0), E::Default),
            [0x1b, b'[', b'M', 96, 33, 33]
        );
        // A press, a drag and the release, in SGR: the release says
        // which button, with a lowercase m.
        assert_eq!(at(Press(0), (2, 3), E::Sgr), b"\x1b[<0;4;3M");
        assert_eq!(at(Drag(0), (2, 4), E::Sgr), b"\x1b[<32;5;3M");
        assert_eq!(at(Release(0), (2, 4), E::Sgr), b"\x1b[<0;5;3m");
        assert_eq!(at(Press(2), (0, 0), E::Sgr), b"\x1b[<2;1;1M");
        assert_eq!(at(Move, (0, 0), E::Sgr), b"\x1b[<35;1;1M");
        // The older encodings release "a button" (3).
        assert_eq!(
            at(Release(2), (0, 0), E::Default),
            [0x1b, b'[', b'M', 35, 33, 33]
        );
        assert_eq!(
            at(Press(1), (0, 0), E::Default),
            [0x1b, b'[', b'M', 33, 33, 33]
        );
        // Ctrl adds 16.
        assert_eq!(mouse_event(Press(0), (0, 0), E::Sgr, 16), b"\x1b[<16;1;1M");
    }

    #[test]
    fn a_command_is_wrapped_between_markers() {
        let line = wrapped("cargo test", Dialect::Posix).unwrap();
        assert!(
            line.starts_with(" printf '\\033]777;lighted-run\\007'; cargo test; "),
            "{line}"
        );
        assert!(line.ends_with(" $?\r"), "{line}");
        assert!(
            wrapped("ls", Dialect::Fish)
                .unwrap()
                .ends_with(" $status\r")
        );
        let line = wrapped("cargo test", Dialect::PowerShell).unwrap();
        assert!(
            line.starts_with(
                " Write-Host -NoNewline \"$([char]27)]777;lighted-run$([char]7)\"; cargo test; "
            ),
            "{line}"
        );
        assert!(line.contains("$LASTEXITCODE"), "{line}");
        assert_eq!(wrapped("dir", Dialect::Cmd), None);
    }

    #[test]
    fn the_shell_is_known_by_its_program() {
        assert_eq!(Dialect::of("/bin/bash"), Dialect::Posix);
        assert_eq!(Dialect::of("/usr/bin/fish"), Dialect::Fish);
        assert_eq!(Dialect::of("pwsh.exe"), Dialect::PowerShell);
        assert_eq!(
            Dialect::of(r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.exe"),
            Dialect::PowerShell
        );
        assert_eq!(Dialect::of("pwsh-preview"), Dialect::PowerShell);
        assert_eq!(Dialect::of(r"C:\Windows\system32\cmd.exe"), Dialect::Cmd);
    }

    #[test]
    fn the_output_between_the_markers_is_collected() {
        let mut capture = Capture::new(40, false);
        // The shell echoes the line (the markers as text, not sequences)…
        capture.take(b" printf '\\033]777;lighted-run\\007'; ls\r\n");
        assert!(!capture.started);
        // …then runs it; the markers may come in pieces.
        capture.take(b"\x1b]777;lighted");
        capture.take(b"-run\x07a.txt\r\nb.txt\r\n\x1b]777;light");
        assert_eq!(capture.status, None);
        capture.take(b"ed-ran;2\x07");
        capture.take(b"$ ");
        assert_eq!(capture.status, Some(2));
        assert_eq!(recent_lines(&mut capture.parser, 10), ["a.txt", "b.txt"]);
    }

    /// As ConPTY sends it: the end marker before the output it follows,
    /// then the prompt.
    #[test]
    fn output_after_the_end_marker_is_taken_until_it_stops() {
        let mut capture = Capture::new(40, true);
        capture.take(b"\x1b]777;lighted-run\x07\x1b[m");
        capture.take(b"\x1b]777;lighted-ran;0\x07");
        capture.take(b"lighted\r\nsecond");
        capture.take(b"\r\nPS C:\\> ");
        // Just after output: not yet.
        let now = Instant::now();
        assert!(capture.settle(now).is_some_and(|at| at > now));
        assert_eq!(capture.status, None);
        // Quiet long enough: finished, without the prompt.
        assert_eq!(capture.settle(now + SETTLE * 2), None);
        assert_eq!(capture.status, Some(0));
        assert_eq!(recent_lines(&mut capture.parser, 10), ["lighted", "second"]);
        // (Nothing is taken in after that.)
        capture.take(b"more\r\n");
        assert_eq!(recent_lines(&mut capture.parser, 10), ["lighted", "second"]);
    }

    fn press(key: KeyCode, typed: &str, mods: (bool, bool, bool), app: bool) -> Option<Vec<u8>> {
        let logical = if typed.is_empty() {
            Key::Named(winit::keyboard::NamedKey::Shift)
        } else {
            Key::Character(typed.into())
        };
        let text = (!typed.is_empty()).then_some(typed);
        key_bytes(key, &logical, text, mods, app)
    }

    const NONE: (bool, bool, bool) = (false, false, false);
    const CTRL: (bool, bool, bool) = (true, false, false);
    const ALT: (bool, bool, bool) = (false, true, false);
    const SHIFT: (bool, bool, bool) = (false, false, true);

    #[test]
    fn osc8_guard_preserves_safe_links_across_chunks_and_drops_other_schemes() {
        let mut guard = Osc8Guard::default();
        assert_eq!(
            guard.filter(b"before\x1b]8;;https://example.com"),
            b"before"
        );
        assert_eq!(
            guard.filter(b"/docs\x1b\\after"),
            b"\x1b]8;;https://example.com/docs\x1b\\after"
        );

        assert_eq!(
            guard.filter(b"\x1b]8;;javascript:alert(1)\x1b\\plain"),
            [OSC8_CLOSE, b"plain"].concat()
        );
        assert_eq!(guard.filter(b"\x1b[31mred\x1b[0m"), b"\x1b[31mred\x1b[0m");
    }

    #[test]
    fn osc8_guard_bounds_long_sequences_and_total_retention() {
        let mut guard = Osc8Guard::default();
        let mut oversized = b"\x1b]8;;https://example.com/".to_vec();
        oversized.extend(std::iter::repeat_n(b'a', OSC8_LIMIT));
        oversized.extend_from_slice(b"\x1b\\visible");
        assert_eq!(guard.filter(&oversized), [OSC8_CLOSE, b"visible"].concat());
        assert_eq!(guard.filter(b"text"), b"text");
    }

    #[test]
    fn recent_lines_reach_back_into_the_scrollback() {
        // A screen of 3 rows; 10 lines of output, then a prompt.
        let parser_of = |rows, cols| {
            let (rows, cols) = size(rows, cols);
            vt100::Parser::new(rows.get(), cols.get(), 100)
        };
        let mut parser = parser_of(3, 20);
        for n in 1..=10 {
            parser.process(format!("line {n}\r\n").as_bytes());
        }
        parser.process(b"$ ");
        let all: Vec<String> = (1..=10)
            .map(|n| format!("line {n}"))
            .chain(["$".into()])
            .collect();
        assert_eq!(recent_lines(&mut parser, 100), all);
        assert_eq!(recent_lines(&mut parser, 4), all[7..]);
        // Fewer lines than a screen, and none.
        assert_eq!(recent_lines(&mut parser, 2), all[9..]);
        assert!(recent_lines(&mut parser, 0).is_empty());
        // Where the screen was scrolled to stays.
        parser.screen_mut().set_scrollback(5);
        recent_lines(&mut parser, 100);
        assert_eq!(parser.screen().scrollback(), 5);
        // A screen with blank rows below the prompt.
        let mut parser = parser_of(5, 20);
        parser.process(b"one\r\n$ ");
        assert_eq!(recent_lines(&mut parser, 10), ["one", "$"]);
    }

    #[test]
    fn a_line_broken_at_the_screens_edge_is_one_line() {
        let (rows, cols) = size(5, 10);
        let mut parser = vt100::Parser::new(rows.get(), cols.get(), 100);
        parser.process(b"one\r\nsee https://example.com/a b\r\nlast");
        let text = |row| -> String {
            let line = line_through(parser.screen(), row);
            line.iter().map(|(c, _)| *c).collect()
        };
        assert_eq!(text(0).trim_end(), "one");
        // Rows 1 to 3 are one line, from whichever of them.
        for row in 1..=3 {
            assert_eq!(text(row).trim_end(), "see https://example.com/a b");
        }
        assert_eq!(text(4).trim_end(), "last");
        assert_eq!(parser.screen().contents_between(3, 0, 3, 10), "com/a b");
        // Each character with its cell.
        let line = line_through(parser.screen(), 2);
        assert_eq!(line[0], ('s', (1, 0)));
        assert_eq!(line[10], ('/', (2, 0)));
        assert_eq!(line[24], ('a', (3, 4)));
        // A wide character takes two cells, and is one character.
        let mut parser = vt100::Parser::new(rows.get(), cols.get(), 100);
        parser.process("a日b".as_bytes());
        let line = line_through(parser.screen(), 0);
        assert_eq!(line[..3], [('a', (0, 0)), ('日', (0, 1)), ('b', (0, 3))]);
    }

    #[test]
    fn keys_are_encoded_like_xterm() {
        let bytes = |b: &[u8]| Some(b.to_vec());
        assert_eq!(press(KeyCode::KeyA, "a", NONE, false), bytes(b"a"));
        assert_eq!(
            press(KeyCode::KeyA, "ä", NONE, false),
            bytes("ä".as_bytes())
        );
        assert_eq!(press(KeyCode::KeyC, "c", CTRL, false), bytes(b"\x03"));
        assert_eq!(
            press(KeyCode::KeyD, "D", (true, false, true), false),
            bytes(b"\x04")
        );
        assert_eq!(press(KeyCode::KeyB, "b", ALT, false), bytes(b"\x1bb"));
        assert_eq!(press(KeyCode::Enter, "", NONE, false), bytes(b"\r"));
        assert_eq!(press(KeyCode::Backspace, "", NONE, false), bytes(b"\x7f"));
        assert_eq!(press(KeyCode::Tab, "", SHIFT, false), bytes(b"\x1b[Z"));
        assert_eq!(press(KeyCode::ArrowUp, "", NONE, false), bytes(b"\x1b[A"));
        assert_eq!(press(KeyCode::ArrowUp, "", NONE, true), bytes(b"\x1bOA"));
        assert_eq!(
            press(KeyCode::ArrowLeft, "", CTRL, true),
            bytes(b"\x1b[1;5D")
        );
        assert_eq!(press(KeyCode::Delete, "", NONE, false), bytes(b"\x1b[3~"));
        assert_eq!(
            press(KeyCode::PageUp, "", SHIFT, false),
            bytes(b"\x1b[5;2~")
        );
        assert_eq!(press(KeyCode::F5, "", NONE, false), bytes(b"\x1b[15~"));
        // A modifier on its own sends nothing.
        assert_eq!(press(KeyCode::ShiftLeft, "", SHIFT, false), None);
        assert_eq!(press(KeyCode::Digit1, "1", CTRL, false), None);
    }

    #[test]
    fn the_login_shell_is_a_program() {
        // Whatever it is here, it is a program that exists (on Windows a
        // name, found on the PATH).
        let shell = user_shell();
        let found = Path::new(&shell).exists()
            || std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| dir.join(&shell).is_file())
            });
        assert!(found, "{shell}");
    }

    /// Wait until `done` holds for `terminal` (at most 20 seconds:
    /// PowerShell may take a while to start), reading its output.
    fn wait_for(terminal: &mut Terminal, done: impl Fn(&mut Terminal) -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done(terminal) && std::time::Instant::now() < deadline {
            terminal.drain();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        done(terminal)
    }

    /// An agent's command runs in the user's shell, and what it prints
    /// and how it ended are told apart from the rest.
    #[test]
    fn a_command_for_an_agent_reports_its_output_and_status() {
        let mut terminal = Terminal::spawn(None, Path::new("/"), 24, 100, || {}).expect("spawn");
        let (ok, failing) = if cfg!(windows) {
            ("Write-Output ('li' + 'ghted')", "cmd /c exit 3")
        } else {
            ("printf 'li%sed\\n' ght", "sh -c 'exit 3'")
        };
        // Once the shell is ready: it has printed its prompt.
        let prompt = |t: &mut Terminal| !t.screen().contents().trim().is_empty();
        assert!(wait_for(&mut terminal, prompt));
        terminal.run(ok).expect("run");
        let finished = |t: &mut Terminal| t.run_output(10).is_some_and(|o| o.status.is_some());
        assert!(
            wait_for(&mut terminal, finished),
            "{}",
            terminal.screen().contents()
        );
        let output = terminal.run_output(10).unwrap();
        assert_eq!(output.status, Some(0));
        assert!(
            output.lines.iter().any(|line| line == "lighted"),
            "{:?}",
            output.lines
        );

        terminal.run(failing).expect("run");
        assert!(wait_for(&mut terminal, finished));
        assert_eq!(terminal.run_output(10).unwrap().status, Some(3));
    }

    #[test]
    fn the_palette_has_a_cube_and_grays() {
        assert_eq!(ansi_rgb(16), (0, 0, 0));
        assert_eq!(ansi_rgb(196), (255, 0, 0));
        assert_eq!(ansi_rgb(231), (255, 255, 255));
        assert_eq!(ansi_rgb(232), (8, 8, 8));
        assert_eq!(ansi_rgb(255), (238, 238, 238));
    }

    #[test]
    fn questions_of_the_program_are_found() {
        let mut rest = Vec::new();
        let ask = |rest: &mut Vec<u8>, bytes: &[u8]| questions(rest, bytes);
        assert_eq!(ask(&mut rest, b"plain text"), []);
        assert_eq!(
            ask(&mut rest, b"\x1b[?u\x1b[6n\x1b[31mred\x1b[0m\x1b[>0c\x1b[c"),
            [Question::Cursor, Question::Version, Question::Kind]
        );
        assert_eq!(
            ask(&mut rest, b"\x1b[5n\x1b[0c\x1b]0;title\x07"),
            [Question::Status, Question::Kind]
        );
        // Cut in two anywhere, a question is still one.
        assert_eq!(ask(&mut rest, b"abc\x1b"), []);
        assert_eq!(ask(&mut rest, b"[c"), [Question::Kind]);
        assert_eq!(ask(&mut rest, b"\x1b[6"), []);
        assert_eq!(ask(&mut rest, b"n."), [Question::Cursor]);
        assert!(rest.is_empty());
        // (`ESC [ 1 c` and the like are not questions.)
        assert_eq!(ask(&mut rest, b"\x1b[1c\x1b[2J\x1b[H"), []);
    }

    /// A program that asks where the cursor is gets told. (`stty` and `dd`:
    /// not on Windows.)
    #[test]
    #[cfg(unix)]
    fn the_shell_is_answered() {
        let mut terminal =
            Terminal::spawn(Some("/bin/sh"), Path::new("/"), 24, 80, || {}).expect("spawn");
        // Ask what kind of terminal this is, and print the answer's
        // length once it has come (raw mode, so that it is not echoed
        // and needs no Enter).
        terminal.send(
            b"stty raw -echo; printf '\\033[c'; a=$(dd bs=1 count=9 2>/dev/null); stty sane; echo \"got ${#a}\"\r",
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !terminal.screen().contents().contains("got 9")
            && std::time::Instant::now() < deadline
        {
            terminal.drain();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            terminal.screen().contents().contains("got 9"),
            "{}",
            terminal.screen().contents()
        );
    }

    /// A terminal knows the folder its shell has gone to with `cd` (where
    /// the system says: the Mac and Linux), so that it can follow a folder
    /// opened in the window.
    #[test]
    #[cfg(unix)]
    fn the_shell_is_known_to_have_changed_folder() {
        let canonical = |path: &Path| crate::platform::canonicalize(path).unwrap();
        let start = canonical(&std::env::temp_dir());
        let mut terminal = Terminal::spawn(Some("/bin/sh"), &start, 24, 80, || {}).expect("spawn");
        let prompt = |t: &mut Terminal| !t.screen().contents().trim().is_empty();
        assert!(wait_for(&mut terminal, prompt));
        assert_eq!(canonical(&terminal.dir()), start);
        terminal.send(b"cd /\r");
        let gone = |t: &mut Terminal| t.dir() == Path::new("/");
        assert!(wait_for(&mut terminal, gone), "{:?}", terminal.dir());
    }

    /// fish asks what kind of terminal this is when it starts, and warns
    /// after two seconds without an answer. (Needs fish: run with
    /// `--ignored`.)
    #[test]
    #[ignore]
    fn fish_starts_without_a_warning() {
        let mut terminal =
            Terminal::spawn(Some("fish"), Path::new("/"), 24, 100, || {}).expect("spawn");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while std::time::Instant::now() < deadline {
            terminal.drain();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let screen = terminal.screen().contents();
        eprintln!("{screen}");
        assert!(!screen.contains("warning"), "{screen}");
        assert!(!terminal.exited);
    }

    /// A real shell on a real pseudo-terminal: what it prints arrives on
    /// the screen, and it goes away when told to exit.
    #[test]
    fn a_shell_runs_and_its_output_reaches_the_screen() {
        let mut terminal = Terminal::spawn(None, Path::new("/"), 24, 80, || {}).expect("spawn");
        assert_eq!(terminal.size(), (24, 80));
        if cfg!(windows) {
            terminal.send(b"Write-Output ('li' + 'ghted')\r");
        } else {
            terminal.send(b"printf 'li%sed\\n' ght\r");
        }
        let printed = |t: &mut Terminal| t.screen().contents().contains("lighted");
        assert!(
            wait_for(&mut terminal, printed),
            "{}",
            terminal.screen().contents()
        );

        terminal.resize(10, 40);
        assert_eq!(terminal.size(), (10, 40));
        terminal.send(b"exit\r");
        assert!(wait_for(&mut terminal, |t| t.exited));
    }
}
