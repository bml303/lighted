//! Driving the app as a person would: keys pressed, the mouse clicked,
//! and what the window shows and the files hold afterwards.
//!
//! `Drive` is what a scenario (see `scenarios`) does this with. There are
//! two of them: in `cargo test` a `testkit::TestApp`, an app without a
//! window; in the self-test (`lighted --self-test`, see `selftest`) a
//! `selftest::LiveApp`, an app in a window, whose event loop runs in
//! another thread than the scenario. So a scenario reaches into the app
//! only through `with`, which hands what it is given to the app's thread
//! and brings back what comes of it.

use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

use crate::app::{Application, DialogKind, DialogResult};
use crate::command::{Chord, ChordKey, Command};
use crate::editor::{Editor, PADDING};
use crate::key::KeyPress;
use crate::platform::sandbox::{self, Sandbox};
use crate::view::WindowState;
use crate::view::layout::{SIDEBAR_LINE_HEIGHT, TOP_BAR_HEIGHT};

/// How long `wait_until` waits before the scenario fails.
const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) trait Drive: Sized {
    /// lighted started on a folder with these files in it (their paths
    /// relative to it, with `/`), as `lighted FOLDER` starts it.
    fn open(files: &[(&str, &str)]) -> Self;

    /// Do `f` with the app, in the app's thread.
    fn with<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut Application) -> R + Send + 'static,
    ) -> R;

    /// Let the app do what follows from what was done to it, and draw.
    fn settle(&mut self);

    /// The project folder.
    fn folder(&self) -> &Path;

    /// Let the app run until `done` says it is, as long as some seconds
    /// (else the scenario fails): for what threads do, git's answers, a
    /// file changed on the disk.
    #[track_caller]
    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        loop {
            self.settle();
            if done(self) {
                return;
            }
            assert!(start.elapsed() < PATIENCE, "waited in vain for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    // --- the keyboard -----------------------------------------------------

    /// Press a key with modifiers, written as in the keymap file:
    /// `"escape"`, `"shift-tab"`, `"ctrl-shift-n"`, `"alt-up"`. `primary`
    /// is Cmd on a Mac and Ctrl elsewhere, the modifier of the editor's own
    /// shortcuts (`"primary-s"` saves).
    fn press(&mut self, keys: &str) {
        let primary = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let keys = keys.replace("primary", primary);
        let chord = Chord::parse(&keys).unwrap_or_else(|| panic!("no such key: {keys}"));
        self.press_chord(chord);
    }

    /// Press the key of `command`, the first the keymap has for it: for
    /// commands whose key on a Mac is not the one elsewhere with Cmd for
    /// Ctrl.
    fn press_key_of(&mut self, command: Command) {
        let chord = self
            .with(move |app| app.keymap.chord_for(command))
            .unwrap_or_else(|| panic!("no key for {command:?}"));
        self.press_chord(chord);
    }

    /// Press the key of `chord` with its modifiers, and settle.
    fn press_chord(&mut self, chord: Chord) {
        let mut mods = ModifiersState::empty();
        mods.set(ModifiersState::CONTROL, chord.ctrl);
        mods.set(ModifiersState::SHIFT, chord.shift);
        mods.set(ModifiersState::ALT, chord.alt);
        mods.set(ModifiersState::SUPER, chord.cmd);
        let press = match chord.key {
            ChordKey::Code(code) => named_key(code),
            ChordKey::Char(c) => {
                let c = if chord.shift {
                    c.to_ascii_uppercase()
                } else {
                    c
                };
                let mut press = character(c);
                // (With Ctrl or Cmd held, a key types nothing.)
                if chord.ctrl || chord.cmd {
                    press.text = None;
                }
                press
            }
        };
        self.key(press, mods);
    }

    /// Type `text`, a key for each character, as the keyboard would.
    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let press = match c {
                '\n' => named_key(KeyCode::Enter),
                '\t' => named_key(KeyCode::Tab),
                c => character(c),
            };
            let shift = c.is_uppercase();
            let mods = if shift {
                ModifiersState::SHIFT
            } else {
                ModifiersState::empty()
            };
            self.key(press, mods);
        }
    }

    /// Press `press` and let it go, with `mods` held, and settle.
    fn key(&mut self, press: KeyPress, mods: ModifiersState) {
        self.with(move |app| {
            app.on_window_event(WindowEvent::ModifiersChanged(mods.into()));
            let release = KeyPress {
                state: ElementState::Released,
                ..press.clone()
            };
            app.on_key(press);
            app.on_key(release);
            app.on_window_event(WindowEvent::ModifiersChanged(
                ModifiersState::empty().into(),
            ));
        });
        self.settle();
    }

    // --- the mouse --------------------------------------------------------

    /// Click at `(x, y)`, in the window's logical pixels, and settle.
    fn click(&mut self, x: f32, y: f32) {
        self.with(move |app| {
            let scale = app.window_state.as_ref().map_or(1.0, |s| s.scale());
            let device_id = DeviceId::dummy();
            let position = PhysicalPosition::new((x * scale) as f64, (y * scale) as f64);
            app.on_window_event(WindowEvent::CursorMoved {
                device_id,
                position,
            });
            for state in [ElementState::Pressed, ElementState::Released] {
                app.on_window_event(WindowEvent::MouseInput {
                    device_id,
                    state,
                    button: MouseButton::Left,
                });
            }
        });
        self.settle();
    }

    /// Drag from `from` to `to` with the left mouse button, in the window's
    /// logical pixels, and settle.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.with(move |app| {
            let scale = app.window_state.as_ref().map_or(1.0, |s| s.scale());
            let device_id = DeviceId::dummy();
            let position = |(x, y)| PhysicalPosition::new((x * scale) as f64, (y * scale) as f64);
            app.on_window_event(WindowEvent::CursorMoved {
                device_id,
                position: position(from),
            });
            app.on_window_event(WindowEvent::MouseInput {
                device_id,
                state: ElementState::Pressed,
                button: MouseButton::Left,
            });
            app.on_window_event(WindowEvent::CursorMoved {
                device_id,
                position: position(to),
            });
            app.on_window_event(WindowEvent::MouseInput {
                device_id,
                state: ElementState::Released,
                button: MouseButton::Left,
            });
        });
        self.settle();
    }

    /// Move the mouse without pressing a button.
    fn mouse_move(&mut self, x: f32, y: f32) {
        self.with(move |app| {
            let scale = app.window_state.as_ref().map_or(1.0, |s| s.scale());
            let device_id = DeviceId::dummy();
            let position = PhysicalPosition::new((x * scale) as f64, (y * scale) as f64);
            app.on_window_event(WindowEvent::CursorMoved {
                device_id,
                position,
            });
        });
        self.settle();
    }

    /// Press the left mouse button at `(x, y)` and hold it.
    fn mouse_press(&mut self, x: f32, y: f32) {
        self.mouse_move(x, y);
        self.with(move |app| {
            app.on_window_event(WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Pressed,
                button: MouseButton::Left,
            });
        });
        self.settle();
    }

    /// Move to `(x, y)` and release the left mouse button.
    fn mouse_release(&mut self, x: f32, y: f32) {
        self.mouse_move(x, y);
        self.with(move |app| {
            app.on_window_event(WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Released,
                button: MouseButton::Left,
            });
        });
        self.settle();
    }

    /// Click the row of the file tree that is named `name` (the first, if
    /// several are): a file opens, a folder opens or closes.
    fn click_tree(&mut self, name: &str) {
        let wanted = name.to_string();
        let shown = self.state(move |state| {
            let row = state
                .sidebar_entries
                .iter()
                .position(|entry| entry.name == wanted)
                .unwrap_or_else(|| panic!("no {wanted} in the file tree"));
            row.checked_sub(state.sidebar_top)
                .filter(|row| *row < state.sidebar_visible_rows())
                .unwrap_or_else(|| panic!("{wanted} is not in view in the file tree"))
        });
        let y = TOP_BAR_HEIGHT + PADDING + (shown as f32 + 0.5) * SIDEBAR_LINE_HEIGHT;
        self.click(PADDING + 20.0, y);
        // (Not taken for a double click with the next click.)
        self.with(|app| {
            if let Some(state) = app.window_state.as_mut() {
                state.last_click = None;
            }
        });
    }

    /// Open a file of the project in a tab of its own, as File > Open
    /// does.
    fn open_file(&mut self, path: &str) {
        let path = self.folder().join(path);
        self.with(move |app| app.open_file(path));
        self.settle();
    }

    /// Give the keyboard to the document from the file tree, which has
    /// it after a folder or a file is opened from there, as Escape does.
    fn focus_document(&mut self) {
        if self.state(|state| state.sidebar_focused) {
            self.press("escape");
        }
        assert!(
            !self.state(|state| state.sidebar_focused),
            "the file tree keeps the keyboard"
        );
    }

    // --- dialogs --------------------------------------------------------------

    /// What the next file dialog answers: a path (relative to the
    /// project folder), or `None` for Cancel.
    fn answer_dialog(&mut self, answer: Option<&str>) {
        let answer = answer.map(|path| self.folder().join(path));
        self.with(move |app| {
            app.dialog_answers.get_or_insert_default().push_back(answer);
        });
    }

    // --- what there is to see ---------------------------------------------

    /// What `f` finds in the window state.
    fn state<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&WindowState) -> R + Send + 'static,
    ) -> R {
        self.with(|app| f(app.window_state.as_ref().expect("the window state")))
    }

    /// What `f` finds in the document that has the keyboard.
    fn active<R: Send + 'static>(&mut self, f: impl FnOnce(&Editor) -> R + Send + 'static) -> R {
        self.with(|app| {
            let state = app.window_state.as_ref().expect("the window state");
            f(&app.editors[state.active_doc()])
        })
    }

    /// Its text, the lines joined with `\n`.
    fn text(&mut self) -> String {
        self.active(|editor| editor.text())
    }

    /// Whether it has unsaved changes.
    fn dirty(&mut self) -> bool {
        self.active(|editor| editor.dirty)
    }

    /// The path of its file relative to the project folder, `None` for a
    /// document without one.
    fn active_file(&mut self) -> Option<String> {
        let source = PathBuf::from(self.active(|editor| editor.source.clone())?);
        let relative = source.strip_prefix(self.folder()).unwrap_or(&source);
        Some(relative.to_string_lossy().replace('\\', "/"))
    }

    /// The message in the status bar, if one is shown.
    fn notice(&mut self) -> Option<String> {
        self.state(|state| state.notice.clone())
    }

    /// Whether a question is waiting for an answer (whether to discard
    /// unsaved changes, to delete a file).
    fn asking(&mut self) -> bool {
        self.with(|app| app.prompt.is_some())
    }

    /// A file of the project, as it is on the disk.
    fn disk(&self, path: &str) -> String {
        std::fs::read_to_string(self.folder().join(path))
            .unwrap_or_else(|err| panic!("cannot read {path}: {err}"))
    }

    /// Write a file of the project, as another program would.
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.folder().join(path), text).expect("write the file");
    }
}

impl Application {
    /// What a file dialog answers in a scenario (see
    /// `Drive::answer_dialog`). `None`: this app is nobody's scenario, and
    /// opens a dialog.
    pub(crate) fn dialog_answer(
        &mut self,
        kind: DialogKind,
        editor_id: u64,
    ) -> Option<DialogResult> {
        let answer = self
            .dialog_answers
            .as_mut()?
            .pop_front()
            .unwrap_or_else(|| {
                panic!("a {kind:?} dialog was opened, and the scenario gave no answer for it")
            });
        Some(match (answer, kind) {
            (None, _) => DialogResult::Cancelled,
            (Some(path), DialogKind::OpenFile) => DialogResult::OpenFiles(vec![path]),
            (Some(path), DialogKind::OpenFolder) => DialogResult::OpenFolder(path),
            (Some(path), DialogKind::SaveAs) => DialogResult::SaveAs(editor_id, path),
        })
    }
}

/// The folder a scenario's app is started on, and the sandbox it keeps its
/// own files in (`platform::sandbox`), both gone when this is dropped:
/// after the app.
pub(crate) struct Project {
    pub(crate) folder: PathBuf,
    // (Dropped in this order: the files, then the sandbox, then the next
    // scenario may have the environment.)
    _scratch: Scratch,
    _sandbox: Sandbox,
    _exclusive: MutexGuard<'static, ()>,
}

impl Project {
    pub(crate) fn new(files: &[(&str, &str)]) -> Self {
        let exclusive = sandbox::exclusive();
        let scratch = Scratch::new();
        let folder = scratch.0.join("project");
        std::fs::create_dir_all(&folder).expect("make the project folder");
        for (path, text) in files {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().expect("in the folder")).expect("make folders");
            std::fs::write(&path, text).expect("write a file of the project");
        }
        // (As lighted knows it: on a Mac the temporary folder is a link.)
        let folder = crate::platform::canonicalize(&folder).expect("the project folder");
        let sandbox = Sandbox::enter(&scratch.0.join("user"));
        Self {
            folder,
            _scratch: scratch,
            _sandbox: sandbox,
            _exclusive: exclusive,
        }
    }
}

/// A key of the keymap's names (`NAMED_KEYS`), as winit reports it.
fn named_key(code: KeyCode) -> KeyPress {
    let (logical, text) = match code {
        KeyCode::Enter => (Key::Named(NamedKey::Enter), Some("\r")),
        KeyCode::Tab => (Key::Named(NamedKey::Tab), Some("\t")),
        KeyCode::Backspace => (Key::Named(NamedKey::Backspace), Some("\u{8}")),
        KeyCode::Delete => (Key::Named(NamedKey::Delete), Some("\u{7f}")),
        KeyCode::Escape => (Key::Named(NamedKey::Escape), Some("\u{1b}")),
        KeyCode::Space => (Key::Named(NamedKey::Space), Some(" ")),
        KeyCode::ArrowLeft => (Key::Named(NamedKey::ArrowLeft), None),
        KeyCode::ArrowRight => (Key::Named(NamedKey::ArrowRight), None),
        KeyCode::ArrowUp => (Key::Named(NamedKey::ArrowUp), None),
        KeyCode::ArrowDown => (Key::Named(NamedKey::ArrowDown), None),
        KeyCode::Home => (Key::Named(NamedKey::Home), None),
        KeyCode::End => (Key::Named(NamedKey::End), None),
        KeyCode::PageUp => (Key::Named(NamedKey::PageUp), None),
        KeyCode::PageDown => (Key::Named(NamedKey::PageDown), None),
        KeyCode::F1 => (Key::Named(NamedKey::F1), None),
        KeyCode::F2 => (Key::Named(NamedKey::F2), None),
        KeyCode::F3 => (Key::Named(NamedKey::F3), None),
        KeyCode::F4 => (Key::Named(NamedKey::F4), None),
        KeyCode::F5 => (Key::Named(NamedKey::F5), None),
        KeyCode::F6 => (Key::Named(NamedKey::F6), None),
        KeyCode::F7 => (Key::Named(NamedKey::F7), None),
        KeyCode::F8 => (Key::Named(NamedKey::F8), None),
        KeyCode::F9 => (Key::Named(NamedKey::F9), None),
        KeyCode::F10 => (Key::Named(NamedKey::F10), None),
        KeyCode::F11 => (Key::Named(NamedKey::F11), None),
        KeyCode::F12 => (Key::Named(NamedKey::F12), None),
        code => panic!("no named key for {code:?}"),
    };
    KeyPress {
        physical_key: PhysicalKey::Code(code),
        plain_key: logical.clone(),
        logical_key: logical,
        text: text.map(Into::into),
        location: KeyLocation::Standard,
        state: ElementState::Pressed,
        repeat: false,
    }
}

/// The key that types `c` on a US keyboard (Shift for capitals).
fn character(c: char) -> KeyPress {
    let code = match c.to_ascii_lowercase() {
        'a' => KeyCode::KeyA,
        'b' => KeyCode::KeyB,
        'c' => KeyCode::KeyC,
        'd' => KeyCode::KeyD,
        'e' => KeyCode::KeyE,
        'f' => KeyCode::KeyF,
        'g' => KeyCode::KeyG,
        'h' => KeyCode::KeyH,
        'i' => KeyCode::KeyI,
        'j' => KeyCode::KeyJ,
        'k' => KeyCode::KeyK,
        'l' => KeyCode::KeyL,
        'm' => KeyCode::KeyM,
        'n' => KeyCode::KeyN,
        'o' => KeyCode::KeyO,
        'p' => KeyCode::KeyP,
        'q' => KeyCode::KeyQ,
        'r' => KeyCode::KeyR,
        's' => KeyCode::KeyS,
        't' => KeyCode::KeyT,
        'u' => KeyCode::KeyU,
        'v' => KeyCode::KeyV,
        'w' => KeyCode::KeyW,
        'x' => KeyCode::KeyX,
        'y' => KeyCode::KeyY,
        'z' => KeyCode::KeyZ,
        '0' => KeyCode::Digit0,
        '1' => KeyCode::Digit1,
        '2' => KeyCode::Digit2,
        '3' => KeyCode::Digit3,
        '4' => KeyCode::Digit4,
        '5' => KeyCode::Digit5,
        '6' => KeyCode::Digit6,
        '7' => KeyCode::Digit7,
        '8' => KeyCode::Digit8,
        '9' => KeyCode::Digit9,
        ' ' => return named_key(KeyCode::Space),
        '-' => KeyCode::Minus,
        '=' => KeyCode::Equal,
        '[' => KeyCode::BracketLeft,
        ']' => KeyCode::BracketRight,
        ';' => KeyCode::Semicolon,
        '\'' => KeyCode::Quote,
        ',' => KeyCode::Comma,
        '.' => KeyCode::Period,
        '/' => KeyCode::Slash,
        '\\' => KeyCode::Backslash,
        '`' => KeyCode::Backquote,
        // (Others, `(` say, are typed with Shift on another key; tests do
        // not need to know which.)
        _ => KeyCode::Fn,
    };
    let logical = Key::Character(c.to_string().into());
    KeyPress {
        physical_key: PhysicalKey::Code(code),
        plain_key: logical.clone(),
        logical_key: logical,
        text: Some(c.to_string().into()),
        location: KeyLocation::Standard,
        state: ElementState::Pressed,
        repeat: false,
    }
}

/// A folder of the test's own, removed with everything in it at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        // (Short: the socket in it has a path of at most 103 bytes on a
        // Mac, whose temporary folder takes half of them.)
        let dir = std::env::temp_dir().join(format!("lighted-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("make the test's folder");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
