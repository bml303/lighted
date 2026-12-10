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
    FindFile,
    Save,
    SaveAs,
    SaveAll,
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
    FindInFiles,
    Complete,
    ShowHover,
    GotoDefinition,
    GoBack,
    GotoSymbol,
    GotoProjectSymbol,
    FindReferences,
    RenameSymbol,
    FormatDocument,
    CodeActions,
    SignatureHelp,
    ToggleSidebar,
    ToggleTerminal,
    NewTerminal,
    NextTerminal,
    PrevTerminal,
    ToggleWordWrap,
    TogglePreview,
    SplitRight,
    FocusNextPane,
    FocusPrevPane,
    MoveTabRight,
    MoveTabLeft,
    ShowPalette,
    OpenKeymap,
    OpenSettings,
    OpenSnippets,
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
    ToggleComment,
    AddCursorAbove,
    AddCursorBelow,
    SelectNextOccurrence,
    ShowDiff,
    ShowChanges,
    StageFile,
    StageAll,
    Commit,
    SwitchBranch,
    ShowProblems,
    NextProblem,
    PrevProblem,
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
    NextChange,
    PrevChange,
    RevertChange,
    BlameLine,
    AcceptChange,
    RejectChange,
    RejectChangeWithReason,
    AnswerAgent,
    SendToAgent,
}

impl Command {
    /// Every command, in the order the command palette lists them.
    pub(crate) const ALL: &[Command] = &[
        Command::NewTab,
        Command::OpenFile,
        Command::OpenFolder,
        Command::FindFile,
        Command::Save,
        Command::SaveAs,
        Command::SaveAll,
        Command::CloseTab,
        Command::NextTab,
        Command::PrevTab,
        Command::Quit,
        Command::Undo,
        Command::Redo,
        Command::Cut,
        Command::Copy,
        Command::Paste,
        Command::SelectAll,
        Command::Find,
        Command::Replace,
        Command::FindNext,
        Command::FindPrev,
        Command::ReplaceAll,
        Command::FindInFiles,
        Command::Complete,
        Command::ShowHover,
        Command::GotoDefinition,
        Command::GoBack,
        Command::GotoSymbol,
        Command::GotoProjectSymbol,
        Command::FindReferences,
        Command::RenameSymbol,
        Command::FormatDocument,
        Command::CodeActions,
        Command::SignatureHelp,
        Command::ToggleSidebar,
        Command::ToggleTerminal,
        Command::NewTerminal,
        Command::NextTerminal,
        Command::PrevTerminal,
        Command::ToggleWordWrap,
        Command::TogglePreview,
        Command::SplitRight,
        Command::FocusNextPane,
        Command::FocusPrevPane,
        Command::MoveTabRight,
        Command::MoveTabLeft,
        Command::ShowPalette,
        Command::OpenKeymap,
        Command::OpenSettings,
        Command::OpenSnippets,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::ZoomReset,
        Command::DeleteWordLeft,
        Command::WordLeft,
        Command::WordRight,
        Command::DocumentStart,
        Command::DocumentEnd,
        Command::MoveLineUp,
        Command::MoveLineDown,
        Command::ToggleComment,
        Command::AddCursorAbove,
        Command::AddCursorBelow,
        Command::SelectNextOccurrence,
        Command::ShowDiff,
        Command::ShowChanges,
        Command::StageFile,
        Command::StageAll,
        Command::Commit,
        Command::SwitchBranch,
        Command::ShowProblems,
        Command::NextProblem,
        Command::PrevProblem,
        Command::Fold,
        Command::Unfold,
        Command::FoldAll,
        Command::UnfoldAll,
        Command::NextChange,
        Command::PrevChange,
        Command::RevertChange,
        Command::BlameLine,
        Command::AcceptChange,
        Command::RejectChange,
        Command::RejectChangeWithReason,
        Command::AnswerAgent,
        Command::SendToAgent,
    ];

    /// The command's identifier in a keymap file: its variant name in
    /// kebab-case, e.g. `toggle-sidebar`, `save-as`.
    pub(crate) fn name(self) -> String {
        let mut out = String::new();
        for c in format!("{self:?}").chars() {
            if c.is_uppercase() && !out.is_empty() {
                out.push('-');
            }
            out.extend(c.to_lowercase());
        }
        out
    }

    /// The command with the given `name`, if there is one.
    pub(crate) fn from_name(name: &str) -> Option<Command> {
        let name = name.trim().to_lowercase();
        Command::ALL.iter().copied().find(|c| c.name() == name)
    }

    /// Human-readable name, as shown in menus.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Command::NewTab => "New Tab",
            Command::CloseTab => "Close Tab",
            Command::NextTab => "Next Tab",
            Command::PrevTab => "Previous Tab",
            Command::OpenFile => "Open File…",
            Command::OpenFolder => "Open Folder…",
            Command::FindFile => "Go to File…",
            Command::Save => "Save",
            Command::SaveAs => "Save As…",
            Command::SaveAll => "Save All",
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
            Command::FindInFiles => "Find in Files…",
            Command::Complete => "Trigger Completion",
            Command::ShowHover => "Show Hover",
            Command::GotoDefinition => "Go to Definition",
            Command::GoBack => "Go Back",
            Command::GotoSymbol => "Go to Symbol in File…",
            Command::GotoProjectSymbol => "Go to Symbol in Project…",
            Command::FindReferences => "Find References",
            Command::RenameSymbol => "Rename Symbol…",
            Command::FormatDocument => "Format Document",
            Command::CodeActions => "Quick Fix…",
            Command::SignatureHelp => "Show Signature",
            Command::ToggleSidebar => "Toggle Sidebar",
            Command::ToggleTerminal => "Toggle Terminal",
            Command::NewTerminal => "New Terminal",
            Command::NextTerminal => "Next Terminal",
            Command::PrevTerminal => "Previous Terminal",
            Command::ToggleWordWrap => "Toggle Word Wrap",
            Command::TogglePreview => "Toggle Markdown Preview",
            Command::SplitRight => "Split Right",
            Command::FocusNextPane => "Focus Next Pane",
            Command::FocusPrevPane => "Focus Previous Pane",
            Command::MoveTabRight => "Move Tab to Right Pane",
            Command::MoveTabLeft => "Move Tab to Left Pane",
            Command::ShowPalette => "Command Palette",
            Command::OpenKeymap => "Open Keymap File",
            Command::OpenSettings => "Open Settings File",
            Command::OpenSnippets => "Open Snippets File",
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
            Command::ToggleComment => "Toggle Line Comment",
            Command::AddCursorAbove => "Add Cursor Above",
            Command::AddCursorBelow => "Add Cursor Below",
            Command::SelectNextOccurrence => "Select Next Occurrence",
            Command::ShowDiff => "Show Changes in File",
            Command::ShowChanges => "Source Control",
            Command::StageFile => "Stage or Unstage File",
            Command::StageAll => "Stage All Changes",
            Command::Commit => "Commit…",
            Command::SwitchBranch => "Switch Branch…",
            Command::ShowProblems => "Problems…",
            Command::NextProblem => "Go to Next Problem",
            Command::PrevProblem => "Go to Previous Problem",
            Command::Fold => "Fold",
            Command::Unfold => "Unfold",
            Command::FoldAll => "Fold All",
            Command::UnfoldAll => "Unfold All",
            Command::NextChange => "Go to Next Change",
            Command::PrevChange => "Go to Previous Change",
            Command::RevertChange => "Revert Change at Cursor",
            Command::BlameLine => "Blame Line",
            Command::AcceptChange => "Accept Proposed Change",
            Command::RejectChange => "Reject Proposed Change",
            Command::RejectChangeWithReason => "Reject Proposed Change with a Reason…",
            Command::AnswerAgent => "Answer the Agent's Question",
            Command::SendToAgent => "Send Selection to Agent…",
        }
    }
}

/// How well `query` matches `title`, for the command palette: `None` if
/// the query's characters don't all appear in the title in order
/// (ignoring case), otherwise a score where higher is better. Matches at
/// the start of a word and runs of consecutive characters score extra, so
/// "sa" ranks "Save" and "Save As…" above "Select All".
pub(crate) fn fuzzy_score(query: &str, title: &str) -> Option<i32> {
    let title: Vec<char> = title.to_lowercase().chars().collect();
    let mut score = 0;
    let mut pos = 0; // next title index to search from
    let mut prev: Option<usize> = None; // title index of the previous match
    for q in query.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let found = (pos..title.len()).find(|&i| title[i] == q)?;
        score += 1;
        if found == 0 || !title[found - 1].is_alphanumeric() {
            score += 8; // start of a word
        }
        if prev.is_some_and(|p| p + 1 == found) {
            score += 10; // continues a run (worth more than a new word start)
        }
        score -= (found - pos).min(3) as i32; // skipped characters cost a little
        prev = Some(found);
        pos = found + 1;
    }
    Some(score)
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
    ("ctrl-p", Command::FindFile),
    ("ctrl-s", Command::Save),
    ("ctrl-shift-s", Command::SaveAs),
    ("ctrl-alt-s", Command::SaveAll),
    ("ctrl-/", Command::ToggleComment),
    ("ctrl-q", Command::Quit),
    ("ctrl-,", Command::OpenSettings),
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
    ("ctrl-shift-f", Command::FindInFiles),
    ("ctrl-space", Command::Complete),
    ("ctrl-i", Command::ShowHover),
    ("f12", Command::GotoDefinition),
    ("alt--", Command::GoBack),
    ("ctrl-r", Command::GotoSymbol),
    ("ctrl-t", Command::GotoProjectSymbol),
    ("shift-f12", Command::FindReferences),
    ("f2", Command::RenameSymbol),
    ("ctrl-shift-i", Command::FormatDocument),
    ("ctrl-.", Command::CodeActions),
    ("ctrl-shift-space", Command::SignatureHelp),
    ("ctrl-b", Command::ToggleSidebar),
    ("alt-z", Command::ToggleWordWrap),
    ("ctrl-`", Command::ToggleTerminal),
    ("ctrl-shift-`", Command::NewTerminal),
    ("alt-pagedown", Command::NextTerminal),
    ("alt-pageup", Command::PrevTerminal),
    ("ctrl-shift-v", Command::TogglePreview),
    ("ctrl-\\", Command::SplitRight),
    ("alt-right", Command::FocusNextPane),
    ("alt-left", Command::FocusPrevPane),
    ("alt-shift-right", Command::MoveTabRight),
    ("alt-shift-left", Command::MoveTabLeft),
    ("ctrl-shift-p", Command::ShowPalette),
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
    ("alt-shift-up", Command::AddCursorAbove),
    ("alt-shift-down", Command::AddCursorBelow),
    ("ctrl-d", Command::SelectNextOccurrence),
    ("ctrl-shift-d", Command::ShowDiff),
    ("ctrl-shift-g", Command::ShowChanges),
    ("ctrl-shift-m", Command::ShowProblems),
    ("f8", Command::NextProblem),
    ("shift-f8", Command::PrevProblem),
    ("f9", Command::Fold),
    ("shift-f9", Command::Unfold),
    ("ctrl-f9", Command::FoldAll),
    ("ctrl-shift-f9", Command::UnfoldAll),
    ("alt-f3", Command::NextChange),
    ("alt-shift-f3", Command::PrevChange),
    ("alt-b", Command::BlameLine),
    ("alt-enter", Command::AcceptChange),
    ("alt-a", Command::AnswerAgent),
    ("alt-r", Command::RejectChangeWithReason),
    ("alt-s", Command::SendToAgent),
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

    /// Apply a user keymap on top of this one. `json` is an object mapping
    /// binding strings to command names, or to `null` to remove a binding:
    ///
    /// ```json
    /// { "ctrl-shift-d": "toggle-sidebar", "ctrl-b": null }
    /// ```
    ///
    /// Entries that can't be understood are skipped; each one is described
    /// in the returned list so the user can be told. User bindings take
    /// precedence over the defaults, both for key presses and for the
    /// shortcut shown next to a command in menus.
    pub(crate) fn apply_user_bindings(&mut self, json: &str) -> Vec<String> {
        let mut problems = Vec::new();
        let entries = match serde_json::from_str::<serde_json::Value>(json) {
            Ok(serde_json::Value::Object(entries)) => entries,
            Ok(_) => return vec!["the keymap must be a JSON object".to_string()],
            Err(err) => return vec![format!("not valid JSON ({err})")],
        };
        for (key, value) in entries {
            let Some(chord) = Chord::parse(&key) else {
                problems.push(format!("unknown key '{key}'"));
                continue;
            };
            let command = match &value {
                serde_json::Value::Null => None,
                serde_json::Value::String(name) => match Command::from_name(name) {
                    Some(command) => Some(command),
                    None => {
                        problems.push(format!("unknown command '{name}'"));
                        continue;
                    }
                },
                _ => {
                    problems.push(format!("'{key}' must map to a command name or null"));
                    continue;
                }
            };
            self.bindings.retain(|(c, _)| *c != chord);
            if let Some(command) = command {
                // In front, so `chord_for` shows the user's choice.
                self.bindings.insert(0, (chord, command));
            }
        }
        problems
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
    fn all_lists_every_bound_command_once() {
        for (text, command) in DEFAULT_BINDINGS {
            assert!(Command::ALL.contains(command), "{text} missing from ALL");
        }
        for (i, command) in Command::ALL.iter().enumerate() {
            assert!(!Command::ALL[..i].contains(command), "{command:?} twice");
            assert!(!command.title().is_empty());
        }
    }

    #[test]
    fn fuzzy_matching_filters_and_ranks() {
        // Subsequence, case-insensitive; an empty query matches everything.
        assert!(fuzzy_score("", "Save").is_some());
        assert!(fuzzy_score("SV", "Save").is_some());
        assert!(fuzzy_score("zz", "Save").is_none());
        assert!(fuzzy_score("as", "Save").is_none()); // order matters
        // Word starts and runs beat scattered letters.
        let score = |t| fuzzy_score("sa", t).unwrap();
        assert!(score("Save") > score("Select All"));
        assert!(score("Save As…") > score("Toggle Sidebar"));
        // Initials work: "tsb" finds Toggle Sidebar, "zi" Zoom In.
        assert!(fuzzy_score("tsb", "Toggle Sidebar").is_some());
        assert!(
            fuzzy_score("zi", "Zoom In").unwrap() > fuzzy_score("zi", "Zoom Reset").unwrap_or(-99)
        );
        // Spaces in the query are ignored.
        assert_eq!(
            fuzzy_score("zoom in", "Zoom In"),
            fuzzy_score("zoomin", "Zoom In")
        );
    }

    #[test]
    fn command_names_roundtrip() {
        assert_eq!(Command::ToggleSidebar.name(), "toggle-sidebar");
        assert_eq!(Command::SaveAs.name(), "save-as");
        assert_eq!(Command::Quit.name(), "quit");
        for command in Command::ALL {
            assert_eq!(Command::from_name(&command.name()), Some(*command));
        }
        assert_eq!(Command::from_name(" Save-As "), Some(Command::SaveAs));
        assert_eq!(Command::from_name("frobnicate"), None);
    }

    #[test]
    fn user_bindings_add_override_and_remove() {
        let mut keymap = Keymap::default_keymap();
        let problems = keymap.apply_user_bindings(
            r#"{
                "ctrl-shift-d": "toggle-sidebar",
                "ctrl-s": "save-as",
                "ctrl-q": null
            }"#,
        );
        assert!(problems.is_empty(), "{problems:?}");
        let press = |text| keymap.lookup(&Chord::parse(text).unwrap());
        assert_eq!(press("ctrl-shift-d"), Some(Command::ToggleSidebar));
        assert_eq!(press("ctrl-s"), Some(Command::SaveAs)); // overridden
        assert_eq!(press("ctrl-q"), None); // removed
        assert_eq!(press("ctrl-b"), Some(Command::ToggleSidebar)); // default kept
        assert_eq!(press("ctrl-z"), Some(Command::Undo));
        // Menus show the user's binding in preference to the default.
        let shown = keymap.chord_for(Command::ToggleSidebar).unwrap();
        assert_eq!(shown.label(), "Ctrl+Shift+D");
        assert_eq!(keymap.chord_for(Command::Quit), None);
    }

    #[test]
    fn bad_user_bindings_are_reported_and_skipped() {
        let mut keymap = Keymap::default_keymap();
        let before = keymap.bindings.len();
        let problems = keymap.apply_user_bindings(
            r#"{ "hyper-x": "save", "ctrl-j": "frobnicate", "ctrl-k": 7, "ctrl-l": "save" }"#,
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(keymap.bindings.len(), before + 1); // only ctrl-l was added
        assert_eq!(
            keymap.lookup(&Chord::parse("ctrl-l").unwrap()),
            Some(Command::Save)
        );

        assert_eq!(keymap.apply_user_bindings("[1, 2]").len(), 1);
        assert_eq!(keymap.apply_user_bindings("{ nope").len(), 1);
        assert_eq!(keymap.bindings.len(), before + 1); // untouched by both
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
