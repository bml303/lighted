//! A terminal: a shell running on a pseudo-terminal, and the screen its
//! output draws (kept by the `vt100` crate, which understands the escape
//! sequences). No window code here — `view::terminal` draws the screen and
//! `app::terminal` routes keys to it.
//!
//! A thread reads what the shell writes and hands it over through a
//! channel, waking the event loop; everything else happens on the main
//! thread.

use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use winit::keyboard::{Key, KeyCode};

use crate::theme::Rgb;

/// Lines of output kept above the screen, to scroll back to.
const SCROLLBACK: usize = 5000;

pub(crate) struct Terminal {
    parser: vt100::Parser,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Output from the reader thread; `None` when the shell has gone.
    output: Receiver<Option<Vec<u8>>>,
    /// The shell has exited.
    pub(crate) exited: bool,
}

/// The shell field of the `/etc/passwd` line (the text `passwd`) for the
/// user with id `uid`.
fn shell_in_passwd(passwd: &str, uid: u32) -> Option<String> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        let matches = fields.get(2)?.parse() == Ok(uid);
        let shell = fields.get(6)?.trim();
        (matches && !shell.is_empty()).then(|| shell.to_string())
    })
}

/// The user's default shell: the login shell of their account. `$SHELL`
/// is only a fallback — it is whatever the program that started us had,
/// which need not be the user's choice.
fn user_shell() -> String {
    use std::os::unix::fs::MetadataExt;
    // Our own process directory belongs to the user we run as.
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    uid.and_then(|uid| shell_in_passwd(&passwd, uid))
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "/bin/sh".to_string())
}

fn size(rows: u16, cols: u16) -> (NonZeroU16, NonZeroU16) {
    let at_least_one = |n: u16| NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN);
    (at_least_one(rows), at_least_one(cols))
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
    /// thread) whenever there is output.
    pub(crate) fn spawn(
        shell: Option<&str>,
        cwd: &Path,
        rows: u16,
        cols: u16,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Terminal, String> {
        let pair = native_pty_system()
            .openpty(pty_size(rows, cols))
            .map_err(|e| e.to_string())?;
        let shell = shell.map_or_else(user_shell, String::from);
        let mut command = CommandBuilder::new(shell);
        command.cwd(cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        // Only the shell holds the other end now: when it exits, reading
        // ends.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;

        let (tx, output) = channel();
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
            parser: vt100::Parser::new(r, c, SCROLLBACK),
            writer,
            master: pair.master,
            child,
            output,
            exited: false,
        })
    }

    /// Take in the output that has arrived. Returns whether there was any
    /// (the screen may look different now).
    pub(crate) fn drain(&mut self) -> bool {
        let mut any = false;
        while let Ok(message) = self.output.try_recv() {
            any = true;
            match message {
                Some(bytes) => self.parser.process(&bytes),
                None => self.exited = true,
            }
        }
        any
    }

    pub(crate) fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// The screen's size as (rows, columns).
    pub(crate) fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (rows.get(), cols.get())
    }

    pub(crate) fn resize(&mut self, rows: u16, cols: u16) {
        let (r, c) = size(rows, cols);
        self.parser.screen_mut().set_size(r, c);
        let _ = self.master.resize(pty_size(rows, cols));
    }

    /// Send input to the shell. Shows the live screen again if it was
    /// scrolled back.
    pub(crate) fn send(&mut self, bytes: &[u8]) {
        self.parser.screen_mut().set_scrollback(0);
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }

    /// Paste `text` as if typed — marked as a paste, if the program
    /// running asked for that (so an editor does not auto-indent it).
    pub(crate) fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.screen().bracketed_paste() {
            self.send(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.send(text.as_bytes());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_login_shell_is_read_from_the_account() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\n\
                      me:x:1000:1000:Me,,,:/home/me:/usr/bin/fish\n\
                      svc:x:1001:1001::/var/svc:\n";
        assert_eq!(
            shell_in_passwd(passwd, 1000).as_deref(),
            Some("/usr/bin/fish")
        );
        assert_eq!(shell_in_passwd(passwd, 0).as_deref(), Some("/bin/bash"));
        assert_eq!(shell_in_passwd(passwd, 1001), None); // no shell given
        assert_eq!(shell_in_passwd(passwd, 42), None);
        // Whatever it is here, it is a program that exists.
        assert!(Path::new(&user_shell()).exists());
    }

    #[test]
    fn the_palette_has_a_cube_and_grays() {
        assert_eq!(ansi_rgb(16), (0, 0, 0));
        assert_eq!(ansi_rgb(196), (255, 0, 0));
        assert_eq!(ansi_rgb(231), (255, 255, 255));
        assert_eq!(ansi_rgb(232), (8, 8, 8));
        assert_eq!(ansi_rgb(255), (238, 238, 238));
    }

    /// A real shell on a real pseudo-terminal: what it prints arrives on
    /// the screen, and it goes away when told to exit.
    #[test]
    fn a_shell_runs_and_its_output_reaches_the_screen() {
        let mut terminal = Terminal::spawn(None, Path::new("/"), 24, 80, || {}).expect("spawn");
        assert_eq!(terminal.size(), (24, 80));
        terminal.send(b"printf 'li%sed\\n' ght\r");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !terminal.screen().contents().contains("lighted")
            && std::time::Instant::now() < deadline
        {
            terminal.drain();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(terminal.screen().contents().contains("lighted"));

        terminal.resize(10, 40);
        assert_eq!(terminal.size(), (10, 40));
        terminal.send(b"exit\r");
        while !terminal.exited && std::time::Instant::now() < deadline {
            terminal.drain();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(terminal.exited);
    }
}
