//! Tests of the whole app, as it is used: keys pressed, the mouse
//! clicked, and what the window shows and the files hold afterwards.
//!
//! A `TestApp` is lighted started on a folder of its own (`lighted
//! FOLDER`), with everything the window has but the window: its state is
//! made without one, and drawn into a picture (`WindowState::without_window`).
//! The event loop is the test: it presses keys (`press`, `type_text`),
//! clicks (`click`, `click_tree`), and lets the app do what follows
//! (`settle`, `wait_until`), as the loop would.
//!
//! The user's own files are not touched: the home, config and runtime
//! folders are a sandbox of the test's (`platform::sandbox`), the
//! clipboard is the test's own (`Clipboard`), and a file dialog answers
//! what the test said it would (`answer_dialog`). Apps of tests run one at
//! a time, since the sandbox is the process's.
//!
//! ```ignore
//! let mut t = TestApp::open(&[("src/main.rs", "fn main() {}\n")]);
//! t.click_tree("src");
//! t.click_tree("main.rs");
//! t.type_text("x");
//! t.press("primary-s");
//! assert_eq!(t.disk("src/main.rs"), "xfn main() {}\n");
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

use crate::app::{Application, DialogKind, DialogResult, Wakeup, settings};
use crate::command::{Chord, ChordKey};
use crate::editor::{Editor, PADDING};
use crate::key::KeyPress;
use crate::platform::sandbox::{self, Sandbox};
use crate::theme::Theme;
use crate::view::WindowState;
use crate::view::layout::{SIDEBAR_LINE_HEIGHT, TOP_BAR_HEIGHT};

/// The window's size, in pixels (at a scale of 1).
const WINDOW: PhysicalSize<u32> = PhysicalSize::new(1200, 800);

/// How long `wait_until` waits before the test fails.
const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) struct TestApp {
    pub(crate) app: Application,
    /// Set when a thread wakes the app (see `Wakeup`).
    woken: Arc<AtomicBool>,
    /// The folder lighted was started on.
    folder: PathBuf,
    // (Dropped in this order: the app, then its files, then the sandbox,
    // then the next test may have the environment.)
    _scratch: Scratch,
    _sandbox: Sandbox,
    _exclusive: MutexGuard<'static, ()>,
}

impl TestApp {
    /// lighted started on a folder with these files in it (their paths
    /// relative to it, with `/`), as `lighted FOLDER` starts it.
    pub(crate) fn open(files: &[(&str, &str)]) -> Self {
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

        let woken = Arc::new(AtomicBool::new(true));
        let wakeup = {
            let woken = woken.clone();
            Wakeup::new(move || woken.store(true, Ordering::SeqCst))
        };
        let mut app = Application::new(
            Editor::new_empty(),
            Theme::default(),
            wakeup,
            Some(folder.clone()),
            false,
            false,
        );
        // What `resumed` does, with a window state without a window.
        let migrated = settings::migrate_json_settings();
        let title = format!("lighted — {}", app.editors[0].title());
        let wake = app.lsp_wakeup.as_ref().map(|wakeup| wakeup.0.clone());
        let state = WindowState::without_window(
            WINDOW,
            &app.editors[0],
            &app.theme,
            app.initial_root.as_deref(),
            wake,
        )
        .unwrap_or_else(|why| {
            panic!(
                "{why}\n(The app's tests draw with a graphics adapter, a software one will \
                 do: on Linux Mesa's lavapipe, in the package mesa-vulkan-drivers.)"
            )
        });
        app.start(state, &title, false, migrated);
        let mut test = Self {
            app,
            woken,
            folder,
            _scratch: scratch,
            _sandbox: sandbox,
            _exclusive: exclusive,
        };
        test.settle();
        test
    }

    // --- the event loop ---------------------------------------------------

    /// Do what the event loop would until there is nothing more to do
    /// for now: what other threads woke the app for, what follows a batch
    /// of events, and drawing a frame when one was asked for.
    pub(crate) fn settle(&mut self) {
        for _ in 0..50 {
            let woken = self.woken.swap(false, Ordering::SeqCst);
            if woken {
                self.app.woken();
            }
            self.app.after_events();
            let redraw = self.state().window.take_redraw();
            if redraw {
                self.app.draw();
            }
            if !woken && !redraw {
                return;
            }
        }
    }

    /// Let the app run until `done` says it is, as long as some seconds
    /// (else the test fails): for what threads do, git's answers, a file
    /// changed on the disk.
    pub(crate) fn wait_until(&mut self, what: &str, mut done: impl FnMut(&TestApp) -> bool) {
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
    pub(crate) fn press(&mut self, keys: &str) {
        let primary = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let keys = keys.replace("primary", primary);
        let chord = Chord::parse(&keys).unwrap_or_else(|| panic!("no such key: {keys}"));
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
    pub(crate) fn type_text(&mut self, text: &str) {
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
    pub(crate) fn key(&mut self, press: KeyPress, mods: ModifiersState) {
        self.app
            .on_window_event(WindowEvent::ModifiersChanged(mods.into()));
        let release = KeyPress {
            state: ElementState::Released,
            ..press.clone()
        };
        self.app.on_key(press);
        self.app.on_key(release);
        self.app.on_window_event(WindowEvent::ModifiersChanged(
            ModifiersState::empty().into(),
        ));
        self.settle();
    }

    // --- the mouse --------------------------------------------------------

    /// Click at `(x, y)`, in the window's logical pixels, and settle.
    pub(crate) fn click(&mut self, x: f32, y: f32) {
        let scale = self.state().scale();
        let device_id = DeviceId::dummy();
        let position = PhysicalPosition::new((x * scale) as f64, (y * scale) as f64);
        self.app.on_window_event(WindowEvent::CursorMoved {
            device_id,
            position,
        });
        for state in [ElementState::Pressed, ElementState::Released] {
            self.app.on_window_event(WindowEvent::MouseInput {
                device_id,
                state,
                button: MouseButton::Left,
            });
        }
        self.settle();
    }

    /// Click the row of the file tree that is named `name` (the first, if
    /// several are): a file opens, a folder opens or closes.
    pub(crate) fn click_tree(&mut self, name: &str) {
        let state = self.state();
        let row = state
            .sidebar_entries
            .iter()
            .position(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("no {name} in the file tree"));
        let shown = row
            .checked_sub(state.sidebar_top)
            .filter(|row| *row < state.sidebar_visible_rows())
            .unwrap_or_else(|| panic!("{name} is not in view in the file tree"));
        let y = TOP_BAR_HEIGHT + PADDING + (shown as f32 + 0.5) * SIDEBAR_LINE_HEIGHT;
        self.click(PADDING + 20.0, y);
        // (Not taken for a double click with the next click.)
        self.state_mut().last_click = None;
    }

    /// Open a file of the project in a tab of its own, as File > Open
    /// does.
    pub(crate) fn open_file(&mut self, path: &str) {
        self.app.open_file(self.folder.join(path));
        self.settle();
    }

    /// Give the keyboard to the document from the file tree, which has
    /// it after a folder or a file is opened from there, as Escape does.
    pub(crate) fn focus_document(&mut self) {
        if self.state().sidebar_focused {
            self.press("escape");
        }
        assert!(
            !self.state().sidebar_focused,
            "the file tree keeps the keyboard"
        );
    }

    // --- dialogs --------------------------------------------------------------

    /// What the next file dialog answers: a path (relative to the
    /// project folder), or `None` for Cancel.
    pub(crate) fn answer_dialog(&mut self, answer: Option<&str>) {
        let answer = answer.map(|path| self.folder.join(path));
        self.app.dialog_answers.push_back(answer);
    }

    // --- what there is to see ---------------------------------------------

    pub(crate) fn state(&self) -> &WindowState {
        self.app.window_state.as_ref().expect("the window state")
    }

    pub(crate) fn state_mut(&mut self) -> &mut WindowState {
        self.app.window_state.as_mut().expect("the window state")
    }

    /// The document that has the keyboard.
    pub(crate) fn active(&self) -> &Editor {
        &self.app.editors[self.state().active_doc()]
    }

    /// Its text, the lines joined with `\n`.
    pub(crate) fn text(&self) -> String {
        self.active().text()
    }

    /// The path of its file relative to the project folder, `None` for a
    /// document without one.
    pub(crate) fn active_file(&self) -> Option<String> {
        let source = Path::new(self.active().source.as_deref()?);
        let relative = source.strip_prefix(&self.folder).unwrap_or(source);
        Some(relative.to_string_lossy().replace('\\', "/"))
    }

    /// The message in the status bar, if one is shown.
    pub(crate) fn notice(&self) -> Option<&str> {
        self.state().notice.as_deref()
    }

    /// Whether a question is waiting for an answer (whether to discard
    /// unsaved changes, to delete a file).
    pub(crate) fn asking(&self) -> bool {
        self.app.prompt.is_some()
    }

    /// The project folder.
    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// A file of the project, as it is on the disk.
    pub(crate) fn disk(&self, path: &str) -> String {
        std::fs::read_to_string(self.folder.join(path))
            .unwrap_or_else(|err| panic!("cannot read {path}: {err}"))
    }

    /// Write a file of the project, as another program would.
    pub(crate) fn write(&self, path: &str, text: &str) {
        std::fs::write(self.folder.join(path), text).expect("write the file");
    }
}

impl Application {
    /// What a file dialog answers in a test (see `TestApp::answer_dialog`).
    pub(crate) fn dialog_answer(&mut self, kind: DialogKind, editor_id: u64) -> DialogResult {
        let answer = self.dialog_answers.pop_front().unwrap_or_else(|| {
            panic!("a {kind:?} dialog was opened, and the test gave no answer for it")
        });
        match (answer, kind) {
            (None, _) => DialogResult::Cancelled,
            (Some(path), DialogKind::OpenFile) => DialogResult::OpenFiles(vec![path]),
            (Some(path), DialogKind::OpenFolder) => DialogResult::OpenFolder(path),
            (Some(path), DialogKind::SaveAs) => DialogResult::SaveAs(editor_id, path),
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

/// The clipboard of a test's app, in place of the system's (see
/// `edit::Clipboard`): the methods lighted calls of arboard's.
#[derive(Default)]
pub(crate) struct Clipboard {
    pub(crate) text: Option<String>,
}

impl Clipboard {
    pub(crate) fn new() -> Result<Self, arboard::Error> {
        Ok(Self::default())
    }

    pub(crate) fn get_text(&mut self) -> Result<String, arboard::Error> {
        self.text.clone().ok_or(arboard::Error::ContentNotAvailable)
    }

    pub(crate) fn set_text<'a>(
        &mut self,
        text: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Result<(), arboard::Error> {
        self.text = Some(text.into().into_owned());
        Ok(())
    }

    pub(crate) fn get_image(&mut self) -> Result<arboard::ImageData<'static>, arboard::Error> {
        Err(arboard::Error::ContentNotAvailable)
    }
}

/// A folder of the test's own, removed with everything in it at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("lighted-app-test-{}-{n}", std::process::id()));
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
