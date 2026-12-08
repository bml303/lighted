//! Commands and key bindings.
//!
//! A `Command` is a named action the app can perform. The menu bar and the
//! keyboard both go through commands, so every action has one name, one
//! title and one implementation (`Application::run_command`).
//!
//! A `Chord` is a key press with modifiers ("ctrl-shift-s"); a `Keymap`
//! maps chords to commands. The defaults live in `DEFAULT_BINDINGS` as
//! plain strings — the same form a user keymap file would use.
//!
//! Only shortcuts are bound here. Plain typing, cursor movement, Enter,
//! Backspace and Tab depend on what has focus (document, find bar, file
//! tree) and are routed in `app::input`.

use winit::keyboard::{Key, KeyCode, PhysicalKey};

/// Everything the menu bar or a key binding can trigger.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Command {
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    OpenFile,
    OpenFolder,
    Save,
    SaveAs,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    Replace,
    FindNext,
    FindPrev,
    ReplaceAll,
    ToggleSidebar,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    DeleteWordLeft,
    WordLeft,
    WordRight,
    DocumentStart,
    DocumentEnd,
    MoveLineUp,
    MoveLineDown,
}

impl Command {
    /// Human-readable name, as shown in menus.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Command::NewTab => "New Tab",
            Command::CloseTab => "Close Tab",
            Command::NextTab => "Next Tab",
            Command::PrevTab => "Previous Tab",
            Command::OpenFile => "Open File…",
            Command::OpenFolder => "Open Folder…",
            Command::Save => "Save",
            Command::SaveAs => "Save As…",
            Command::Quit => "Quit",
            Command::Undo => "Undo",
            Command::Redo => "Redo",
            Command::Cut => "Cut",
            Command::Copy => "Copy",
            Command::Paste => "Paste",
            Command::SelectAll => "Select All",
            Command::Find => "Find",
            Command::Replace => "Replace",
            Command::FindNext => "Find Next",
            Command::FindPrev => "Find Previous",
            Command::ReplaceAll => "Replace All",
            Command::ToggleSidebar => "Toggle Sidebar",
            Command::ZoomIn => "Zoom In",
            Command::ZoomOut => "Zoom Out",
            Command::ZoomReset => "Reset Zoom",
            Command::DeleteWordLeft => "Delete Word Left",
            Command::WordLeft => "Word Left",
            Command::WordRight => "Word Right",
            Command::DocumentStart => "Go to Document Start",
            Command::DocumentEnd => "Go to Document End",
            Command::MoveLineUp => "Move Line Up",
            Command::MoveLineDown => "Move Line Down",
        }
    }
}

/// The key of a chord. Characters are matched by what the keyboard layout
/// produces (so "ctrl-z" is the key labeled Z on any layout); everything
/// else — arrows, Enter, function keys — by physical key.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum ChordKey {
    /// A printable character, lowercased.
    Char(char),
    Code(KeyCode),
}

/// A key press with its modifiers.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) struct Chord {
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) key: ChordKey,
}

/// Named (non-character) keys: the name used in binding strings, the name
/// shown to the user, and the physical key.
const NAMED_KEYS: &[(&str, &str, KeyCode)] = &[
    ("enter", "Enter", KeyCode::Enter),
    ("tab", "Tab", KeyCode::Tab),
    ("backspace", "Backspace", KeyCode::Backspace),
    ("delete", "Delete", KeyCode::Delete),
    ("escape", "Esc", KeyCode::Escape),
    ("space", "Space", KeyCode::Space),
    ("left", "Left", KeyCode::ArrowLeft),
    ("right", "Right", KeyCode::ArrowRight),
    ("up", "Up", KeyCode::ArrowUp),
    ("down", "Down", KeyCode::ArrowDown),
    ("home", "Home", KeyCode::Home),
    ("end", "End", KeyCode::End),
    ("pageup", "PageUp", KeyCode::PageUp),
    ("pagedown", "PageDown", KeyCode::PageDown),
    ("f1", "F1", KeyCode::F1),
    ("f2", "F2", KeyCode::F2),
    ("f3", "F3", KeyCode::F3),
    ("f4", "F4", KeyCode::F4),
    ("f5", "F5", KeyCode::F5),
    ("f6", "F6", KeyCode::F6),
    ("f7", "F7", KeyCode::F7),
    ("f8", "F8", KeyCode::F8),
    ("f9", "F9", KeyCode::F9),
    ("f10", "F10", KeyCode::F10),
    ("f11", "F11", KeyCode::F11),
    ("f12", "F12", KeyCode::F12),
];

impl Chord {
    /// Parse a binding string: modifiers and a key joined by `-`, e.g.
    /// `"ctrl-shift-s"`, `"alt-up"`, `"f3"`. Case-insensitive. Returns
    /// `None` for anything it doesn't understand.
    pub(crate) fn parse(text: &str) -> Option<Chord> {
        let lower = text.trim().to_lowercase();
        let mut parts: Vec<&str> = lower.split('-').collect();
        // "ctrl--" means Ctrl plus the minus key: the split leaves two
        // empty parts where the key was.
        let key_name = match parts.pop()? {
            "" if parts.last() == Some(&"") => {
                parts.pop();
                "-"
            }
            name => name,
        };
        let mut chord = Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key: ChordKey::Char(' '),
        };
        for modifier in parts {
            match modifier {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" => chord.alt = true,
                _ => return None,
            }
        }
        chord.key = if let Some((_, _, code)) = NAMED_KEYS.iter().find(|k| k.0 == key_name) {
            ChordKey::Code(*code)
        } else {
            let mut chars = key_name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => ChordKey::Char(c),
                _ => return None,
            }
        };
        Some(chord)
    }

    /// The chord for a key press, given the modifier state. Returns `None`
    /// for keys that can't be part of a binding (e.g. a bare modifier).
    pub(crate) fn from_key(
        logical: &Key,
        physical: PhysicalKey,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<Chord> {
        let PhysicalKey::Code(code) = physical else {
            return None;
        };
        // Named keys first, by physical key. Otherwise the character the
        // layout produces — except Space, which is a named key above.
        let key = if NAMED_KEYS.iter().any(|k| k.2 == code) {
            ChordKey::Code(code)
        } else if let Key::Character(c) = logical {
            ChordKey::Char(c.to_lowercase().chars().next()?)
        } else {
            return None;
        };
        Some(Chord {
            ctrl,
            shift,
            alt,
            key,
        })
    }

    /// How the chord is shown to the user: `Ctrl+Shift+S`.
    pub(crate) fn label(&self) -> String {
        let mut out = String::new();
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if held {
                out.push_str(name);
            }
        }
        match self.key {
            ChordKey::Char(c) => out.extend(c.to_uppercase()),
            ChordKey::Code(code) => {
                out.push_str(NAMED_KEYS.iter().find(|k| k.2 == code).map_or("?", |k| k.1))
            }
        }
        out
    }
}

/// The built-in key bindings (VSCode-compatible where there is an
/// equivalent). When a command has several bindings, the first one listed
/// is the one shown in menus.
pub(crate) const DEFAULT_BINDINGS: &[(&str, Command)] = &[
    ("ctrl-n", Command::NewTab),
    ("ctrl-w", Command::CloseTab),
    ("ctrl-tab", Command::NextTab),
    ("ctrl-shift-tab", Command::PrevTab),
    ("ctrl-o", Command::OpenFile),
    ("ctrl-shift-o", Command::OpenFolder),
    ("ctrl-s", Command::Save),
    ("ctrl-shift-s", Command::SaveAs),
    ("ctrl-q", Command::Quit),
    ("ctrl-z", Command::Undo),
    ("ctrl-shift-z", Command::Redo),
    ("ctrl-y", Command::Redo),
    ("ctrl-x", Command::Cut),
    ("ctrl-c", Command::Copy),
    ("ctrl-v", Command::Paste),
    ("ctrl-a", Command::SelectAll),
    ("ctrl-f", Command::Find),
    ("ctrl-h", Command::Replace),
    ("f3", Command::FindNext),
    ("shift-f3", Command::FindPrev),
    ("ctrl-enter", Command::ReplaceAll),
    ("ctrl-b", Command::ToggleSidebar),
    // Zoom: `=` and `+` share a key on US layouts, and need Shift on
    // others, so every spelling is bound.
    ("ctrl-=", Command::ZoomIn),
    ("ctrl-+", Command::ZoomIn),
    ("ctrl-shift-=", Command::ZoomIn),
    ("ctrl-shift-+", Command::ZoomIn),
    ("ctrl--", Command::ZoomOut),
    ("ctrl-0", Command::ZoomReset),
    ("ctrl-backspace", Command::DeleteWordLeft),
    ("ctrl-left", Command::WordLeft),
    ("ctrl-right", Command::WordRight),
    ("ctrl-home", Command::DocumentStart),
    ("ctrl-end", Command::DocumentEnd),
    ("alt-up", Command::MoveLineUp),
    ("alt-down", Command::MoveLineDown),
];

/// Maps chords to commands.
pub(crate) struct Keymap {
    bindings: Vec<(Chord, Command)>,
}

impl Keymap {
    /// The built-in keymap.
    pub(crate) fn default_keymap() -> Keymap {
        Keymap::from_bindings(DEFAULT_BINDINGS)
    }

    /// Build a keymap from `(binding string, command)` pairs. Strings that
    /// don't parse are skipped with a note on stderr; a later binding for
    /// the same chord replaces an earlier one.
    pub(crate) fn from_bindings(bindings: &[(&str, Command)]) -> Keymap {
        let mut map: Vec<(Chord, Command)> = Vec::new();
        for (text, command) in bindings {
            let Some(chord) = Chord::parse(text) else {
                eprintln!("lighted: ignoring unknown key binding '{text}'");
                continue;
            };
            match map.iter_mut().find(|(c, _)| *c == chord) {
                Some(existing) => existing.1 = *command,
                None => map.push((chord, *command)),
            }
        }
        Keymap { bindings: map }
    }

    /// The command bound to `chord`, if any.
    pub(crate) fn lookup(&self, chord: &Chord) -> Option<Command> {
        self.bindings
            .iter()
            .find(|(c, _)| c == chord)
            .map(|(_, command)| *command)
    }

    /// The (first) chord bound to `command`, for showing next to a menu item.
    pub(crate) fn chord_for(&self, command: Command) -> Option<Chord> {
        self.bindings
            .iter()
            .find(|(_, c)| *c == command)
            .map(|(chord, _)| *chord)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(ctrl: bool, shift: bool, alt: bool, key: ChordKey) -> Chord {
        Chord {
            ctrl,
            shift,
            alt,
            key,
        }
    }

    #[test]
    fn parses_modifiers_characters_and_named_keys() {
        assert_eq!(
            Chord::parse("ctrl-shift-s"),
            Some(chord(true, true, false, ChordKey::Char('s')))
        );
        assert_eq!(
            Chord::parse("Alt-Up"),
            Some(chord(false, false, true, ChordKey::Code(KeyCode::ArrowUp)))
        );
        assert_eq!(
            Chord::parse("f3"),
            Some(chord(false, false, false, ChordKey::Code(KeyCode::F3)))
        );
        assert_eq!(
            Chord::parse("ctrl--"),
            Some(chord(true, false, false, ChordKey::Char('-')))
        );
        assert_eq!(
            Chord::parse("ctrl-/"),
            Some(chord(true, false, false, ChordKey::Char('/')))
        );
    }

    #[test]
    fn rejects_nonsense() {
        assert_eq!(Chord::parse(""), None);
        assert_eq!(Chord::parse("ctrl-"), None);
        assert_eq!(Chord::parse("hyper-s"), None);
        assert_eq!(Chord::parse("ctrl-banana"), None);
    }

    #[test]
    fn every_default_binding_parses_and_is_unique() {
        let mut seen: Vec<Chord> = Vec::new();
        for (text, _) in DEFAULT_BINDINGS {
            let chord = Chord::parse(text).unwrap_or_else(|| panic!("bad binding {text}"));
            assert!(!seen.contains(&chord), "duplicate binding {text}");
            seen.push(chord);
        }
        assert_eq!(
            Keymap::default_keymap().bindings.len(),
            DEFAULT_BINDINGS.len()
        );
    }

    #[test]
    fn key_presses_become_chords() {
        // Ctrl+Shift+Z arrives as the logical character "Z".
        let z = Chord::from_key(
            &Key::Character("Z".into()),
            PhysicalKey::Code(KeyCode::KeyY), // e.g. a Swiss layout
            true,
            true,
            false,
        );
        assert_eq!(z, Chord::parse("ctrl-shift-z"));
        let keymap = Keymap::default_keymap();
        assert_eq!(keymap.lookup(&z.unwrap()), Some(Command::Redo));

        // Named keys match physically, whatever text they carry.
        let enter = Chord::from_key(
            &Key::Character("\r".into()),
            PhysicalKey::Code(KeyCode::Enter),
            true,
            false,
            false,
        );
        assert_eq!(keymap.lookup(&enter.unwrap()), Some(Command::ReplaceAll));

        // Plain typing is not bound.
        let a = Chord::from_key(
            &Key::Character("a".into()),
            PhysicalKey::Code(KeyCode::KeyA),
            false,
            false,
            false,
        );
        assert_eq!(keymap.lookup(&a.unwrap()), None);
    }

    #[test]
    fn later_bindings_override_and_labels_read_well() {
        let keymap = Keymap::from_bindings(&[
            ("ctrl-s", Command::Save),
            ("ctrl-s", Command::SaveAs),
            ("not a key", Command::Quit),
        ]);
        let ctrl_s = Chord::parse("ctrl-s").unwrap();
        assert_eq!(keymap.lookup(&ctrl_s), Some(Command::SaveAs));
        assert_eq!(keymap.chord_for(Command::Save), None);
        assert_eq!(keymap.chord_for(Command::Quit), None);

        assert_eq!(
            Chord::parse("ctrl-shift-s").unwrap().label(),
            "Ctrl+Shift+S"
        );
        assert_eq!(Chord::parse("alt-up").unwrap().label(), "Alt+Up");
        assert_eq!(Chord::parse("shift-f3").unwrap().label(), "Shift+F3");
        // Redo has two bindings; menus show the first.
        let redo = Keymap::default_keymap().chord_for(Command::Redo).unwrap();
        assert_eq!(redo.label(), "Ctrl+Shift+Z");
    }
}
