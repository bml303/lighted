//! Commands and key bindings.
//!
//! A `Command` is a named action the app can perform. The menu bar and the
//! keyboard both go through commands, so every action has one name, one
//! title and one implementation (`Application::run_command`).
//!
//! A `Chord` is a key press with modifiers ("ctrl-shift-s"); a `Keymap`
//! maps chords to commands. The defaults live in `DEFAULT_BINDINGS` as
//! plain strings — the same form a user keymap file would use. On a Mac,
//! `MAC_BINDINGS` changes them to the Mac's ways: Cmd where Linux has
//! Ctrl, and the Mac's motions.
//!
//! Only shortcuts are bound here. Plain typing, cursor movement, Enter,
//! Backspace and Tab depend on what has focus (document, find bar, file
//! tree) and are routed in `app::input`.

use winit::keyboard::{Key, KeyCode, PhysicalKey};

/// Everything the menu bar or a key binding can trigger.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Command {
    NewTab,
    NewWindow,
    CloseTab,
    NextTab,
    PrevTab,
    /// The editor tab at a one-based position in visible pane/tab order.
    SelectTab(usize),
    OpenFile,
    OpenFolder,
    OpenRecentFolder,
    NewFile,
    NewFolder,
    RenameFile,
    DeleteFile,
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
    ExpandSelection,
    ShrinkSelection,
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
    GotoBracket,
    GotoSymbol,
    GotoProjectSymbol,
    FindReferences,
    RenameSymbol,
    FormatDocument,
    FormatSelection,
    CodeActions,
    SignatureHelp,
    ToggleSidebar,
    ToggleTerminal,
    NewTerminal,
    NextTerminal,
    PrevTerminal,
    /// The terminal tab at a one-based position in its visible order.
    SelectTerminal(usize),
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
    OpenProjectSettings,
    OpenSnippets,
    GetLanguagePack,
    RunTask,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    DeleteWordLeft,
    DeleteToLineStart,
    LineStart,
    LineEnd,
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

const EDITOR_TAB_TITLES: [&str; 9] = [
    "Select Tab 1",
    "Select Tab 2",
    "Select Tab 3",
    "Select Tab 4",
    "Select Tab 5",
    "Select Tab 6",
    "Select Tab 7",
    "Select Tab 8",
    "Select Tab 9",
];

const TERMINAL_TAB_TITLES: [&str; 9] = [
    "Select Terminal 1",
    "Select Terminal 2",
    "Select Terminal 3",
    "Select Terminal 4",
    "Select Terminal 5",
    "Select Terminal 6",
    "Select Terminal 7",
    "Select Terminal 8",
    "Select Terminal 9",
];

impl Command {
    /// Every command, in the order the command palette lists them.
    pub(crate) const ALL: &[Command] = &[
        Command::NewTab,
        Command::NewWindow,
        Command::OpenFile,
        Command::OpenFolder,
        Command::OpenRecentFolder,
        Command::NewFile,
        Command::NewFolder,
        Command::RenameFile,
        Command::DeleteFile,
        Command::FindFile,
        Command::Save,
        Command::SaveAs,
        Command::SaveAll,
        Command::CloseTab,
        Command::NextTab,
        Command::PrevTab,
        Command::SelectTab(1),
        Command::SelectTab(2),
        Command::SelectTab(3),
        Command::SelectTab(4),
        Command::SelectTab(5),
        Command::SelectTab(6),
        Command::SelectTab(7),
        Command::SelectTab(8),
        Command::SelectTab(9),
        Command::Quit,
        Command::Undo,
        Command::Redo,
        Command::Cut,
        Command::Copy,
        Command::Paste,
        Command::SelectAll,
        Command::ExpandSelection,
        Command::ShrinkSelection,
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
        Command::GotoBracket,
        Command::GotoSymbol,
        Command::GotoProjectSymbol,
        Command::FindReferences,
        Command::RenameSymbol,
        Command::FormatDocument,
        Command::FormatSelection,
        Command::CodeActions,
        Command::SignatureHelp,
        Command::ToggleSidebar,
        Command::ToggleTerminal,
        Command::NewTerminal,
        Command::NextTerminal,
        Command::PrevTerminal,
        Command::SelectTerminal(1),
        Command::SelectTerminal(2),
        Command::SelectTerminal(3),
        Command::SelectTerminal(4),
        Command::SelectTerminal(5),
        Command::SelectTerminal(6),
        Command::SelectTerminal(7),
        Command::SelectTerminal(8),
        Command::SelectTerminal(9),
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
        Command::OpenProjectSettings,
        Command::OpenSnippets,
        Command::GetLanguagePack,
        Command::RunTask,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::ZoomReset,
        Command::DeleteWordLeft,
        Command::DeleteToLineStart,
        Command::LineStart,
        Command::LineEnd,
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
        match self {
            Command::SelectTab(number) => return format!("select-tab-{number}"),
            Command::SelectTerminal(number) => return format!("select-terminal-{number}"),
            _ => {}
        }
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
            Command::NewWindow => "New Window",
            Command::CloseTab => "Close Tab",
            Command::NextTab => "Next Tab",
            Command::PrevTab => "Previous Tab",
            Command::SelectTab(number) => EDITOR_TAB_TITLES
                .get(number.saturating_sub(1))
                .copied()
                .unwrap_or("Select Tab"),
            Command::OpenFile => "Open File…",
            Command::OpenFolder => "Open Folder…",
            Command::OpenRecentFolder => "Open Recent Folder…",
            Command::NewFile => "New File…",
            Command::NewFolder => "New Folder…",
            Command::RenameFile => "Rename…",
            Command::DeleteFile => "Delete…",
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
            Command::ExpandSelection => "Expand Selection",
            Command::ShrinkSelection => "Shrink Selection",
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
            Command::GotoBracket => "Go to Matching Bracket",
            Command::GotoSymbol => "Go to Symbol in File…",
            Command::GotoProjectSymbol => "Go to Symbol in Project…",
            Command::FindReferences => "Find References",
            Command::RenameSymbol => "Rename Symbol…",
            Command::FormatDocument => "Format Document",
            Command::FormatSelection => "Format Selection",
            Command::CodeActions => "Quick Fix…",
            Command::SignatureHelp => "Show Signature",
            Command::ToggleSidebar => "Toggle Sidebar",
            Command::ToggleTerminal => "Toggle Terminal",
            Command::NewTerminal => "New Terminal",
            Command::NextTerminal => "Next Terminal",
            Command::PrevTerminal => "Previous Terminal",
            Command::SelectTerminal(number) => TERMINAL_TAB_TITLES
                .get(number.saturating_sub(1))
                .copied()
                .unwrap_or("Select Terminal"),
            Command::ToggleWordWrap => "Toggle Word Wrap",
            Command::TogglePreview => "Toggle Preview (Markdown, SVG)",
            Command::SplitRight => "Split Right",
            Command::FocusNextPane => "Focus Next Pane",
            Command::FocusPrevPane => "Focus Previous Pane",
            Command::MoveTabRight => "Move Tab to Right Pane",
            Command::MoveTabLeft => "Move Tab to Left Pane",
            Command::ShowPalette => "Command Palette",
            Command::OpenKeymap => "Open Keymap File",
            Command::OpenSettings => "Open Settings File",
            Command::OpenProjectSettings => "Open Project Settings",
            Command::OpenSnippets => "Open Snippets File",
            Command::GetLanguagePack => "Get Language Pack…",
            Command::RunTask => "Run Task…",
            Command::ZoomIn => "Zoom In",
            Command::ZoomOut => "Zoom Out",
            Command::ZoomReset => "Reset Zoom",
            Command::DeleteWordLeft => "Delete Word Left",
            Command::DeleteToLineStart => "Delete to Line Start",
            Command::LineStart => "Go to Line Start",
            Command::LineEnd => "Go to Line End",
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

    /// A cursor motion: held with Shift (unless that is bound to something
    /// else), it extends the selection instead.
    pub(crate) fn is_motion(self) -> bool {
        matches!(
            self,
            Command::WordLeft
                | Command::WordRight
                | Command::LineStart
                | Command::LineEnd
                | Command::DocumentStart
                | Command::DocumentEnd
                | Command::GotoBracket
        )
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

/// A key press with its modifiers. `alt` is Option on a Mac; `cmd` is
/// Command there, and the Super (Windows) key elsewhere.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) struct Chord {
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) cmd: bool,
    pub(crate) key: ChordKey,
}

/// The modifiers held with a key.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Mods {
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) cmd: bool,
}

impl Mods {
    pub(crate) fn from_state(state: winit::keyboard::ModifiersState) -> Mods {
        Mods {
            ctrl: state.control_key(),
            shift: state.shift_key(),
            alt: state.alt_key(),
            cmd: state.super_key(),
        }
    }
}

/// The key `code` stands for: the numpad's Enter is Enter, in a binding
/// and in a document alike.
pub(crate) fn main_key(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::NumpadEnter => KeyCode::Enter,
        code => code,
    }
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
    /// `"ctrl-shift-s"`, `"alt-up"`, `"cmd-s"`, `"f3"`. Case-insensitive.
    /// (`option` is `alt`; `super` is `cmd`.) Returns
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
            cmd: false,
            key: ChordKey::Char(' '),
        };
        for modifier in parts {
            match modifier {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" | "option" | "opt" => chord.alt = true,
                "cmd" | "command" | "super" => chord.cmd = true,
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

    /// The chord for a key event, given the modifiers held. On a Mac,
    /// Option changes the character a key types (Option+S is ß), so with
    /// Option held the key is the one without it: Option+S is `alt-s`.
    pub(crate) fn from_event(event: &crate::key::KeyPress, mods: Mods) -> Option<Chord> {
        #[cfg(target_os = "macos")]
        if mods.alt {
            return Chord::from_key(&event.plain_key, event.physical_key, mods);
        }
        // On Windows, Ctrl+Alt is AltGr: the key is looked up on the
        // layout's AltGr level, and where that has nothing (O on most
        // layouts) it comes as no key at all. Then the key's own character
        // names it. (Where AltGr types something, that is typing.)
        #[cfg(windows)]
        if mods.ctrl && mods.alt && !matches!(event.logical_key, Key::Character(_)) {
            return Chord::from_key(&event.plain_key, event.physical_key, mods);
        }
        Chord::from_key(&event.logical_key, event.physical_key, mods)
    }

    /// The chord for a key press, given the modifier state. Returns `None`
    /// for keys that can't be part of a binding (e.g. a bare modifier).
    pub(crate) fn from_key(logical: &Key, physical: PhysicalKey, mods: Mods) -> Option<Chord> {
        let PhysicalKey::Code(code) = physical else {
            return None;
        };
        let code = main_key(code);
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
            ctrl: mods.ctrl,
            shift: mods.shift,
            alt: mods.alt,
            cmd: mods.cmd,
            key,
        })
    }

    /// The same chord without Shift.
    pub(crate) fn without_shift(self) -> Chord {
        Chord {
            shift: false,
            ..self
        }
    }

    /// How the chord is shown to the user: `Ctrl+Shift+S`, on a Mac `⇧⌘S`.
    pub(crate) fn label(&self) -> String {
        self.label_for(cfg!(target_os = "macos"))
    }

    /// The label as a Mac (`mac`) or another system shows it.
    fn label_for(&self, mac: bool) -> String {
        let mut out = String::new();
        // (Each system's own order.)
        let modifiers = if mac {
            [
                (self.ctrl, "⌃"),
                (self.alt, "⌥"),
                (self.shift, "⇧"),
                (self.cmd, "⌘"),
            ]
        } else {
            [
                (self.cmd, "Super+"),
                (self.ctrl, "Ctrl+"),
                (self.alt, "Alt+"),
                (self.shift, "Shift+"),
            ]
        };
        for (held, name) in modifiers {
            if held {
                out.push_str(name);
            }
        }
        match self.key {
            ChordKey::Char(c) => out.extend(c.to_uppercase()),
            ChordKey::Code(code) => {
                let named = NAMED_KEYS.iter().find(|k| k.2 == code);
                let mac_name = MAC_KEY_NAMES.iter().find(|k| k.0 == code);
                match (mac, mac_name, named) {
                    (true, Some(name), _) => out.push_str(name.1),
                    (_, _, Some(name)) => out.push_str(name.1),
                    _ => out.push('?'),
                }
            }
        }
        out
    }
}

/// The names a Mac's menus give keys, where they differ.
const MAC_KEY_NAMES: &[(KeyCode, &str)] = &[
    (KeyCode::Enter, "↩"),
    (KeyCode::Backspace, "⌫"),
    (KeyCode::Delete, "⌦"),
    (KeyCode::Escape, "⎋"),
    (KeyCode::Tab, "⇥"),
    (KeyCode::ArrowLeft, "←"),
    (KeyCode::ArrowRight, "→"),
    (KeyCode::ArrowUp, "↑"),
    (KeyCode::ArrowDown, "↓"),
    (KeyCode::PageUp, "⇞"),
    (KeyCode::PageDown, "⇟"),
    (KeyCode::Home, "↖"),
    (KeyCode::End, "↘"),
];

/// The built-in key bindings (VSCode-compatible where there is an
/// equivalent). When a command has several bindings, the first one listed
/// is the one shown in menus.
pub(crate) const DEFAULT_BINDINGS: &[(&str, Command)] = &[
    ("ctrl-n", Command::NewTab),
    ("ctrl-shift-n", Command::NewWindow),
    ("ctrl-w", Command::CloseTab),
    ("ctrl-tab", Command::NextTab),
    ("ctrl-shift-tab", Command::PrevTab),
    ("alt-1", Command::SelectTab(1)),
    ("alt-2", Command::SelectTab(2)),
    ("alt-3", Command::SelectTab(3)),
    ("alt-4", Command::SelectTab(4)),
    ("alt-5", Command::SelectTab(5)),
    ("alt-6", Command::SelectTab(6)),
    ("alt-7", Command::SelectTab(7)),
    ("alt-8", Command::SelectTab(8)),
    ("alt-9", Command::SelectTab(9)),
    ("ctrl-o", Command::OpenFile),
    ("ctrl-shift-o", Command::OpenFolder),
    ("ctrl-alt-o", Command::OpenRecentFolder),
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
    ("ctrl-shift-up", Command::ExpandSelection),
    ("ctrl-shift-down", Command::ShrinkSelection),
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
    ("ctrl-m", Command::GotoBracket),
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
    ("ctrl-1", Command::SelectTerminal(1)),
    ("ctrl-2", Command::SelectTerminal(2)),
    ("ctrl-3", Command::SelectTerminal(3)),
    ("ctrl-4", Command::SelectTerminal(4)),
    ("ctrl-5", Command::SelectTerminal(5)),
    ("ctrl-6", Command::SelectTerminal(6)),
    ("ctrl-7", Command::SelectTerminal(7)),
    ("ctrl-8", Command::SelectTerminal(8)),
    ("ctrl-9", Command::SelectTerminal(9)),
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
    // (Not Ctrl+Alt+↓ / ↑: GNOME switches workspaces with them.)
    ("ctrl-down", Command::NextChange),
    ("ctrl-up", Command::PrevChange),
    ("alt-f3", Command::NextChange),
    ("alt-shift-f3", Command::PrevChange),
    ("alt-b", Command::BlameLine),
    ("alt-enter", Command::AcceptChange),
    ("alt-a", Command::AnswerAgent),
    ("alt-r", Command::RejectChangeWithReason),
    ("alt-s", Command::SendToAgent),
];

/// How a Mac's bindings differ. Every `ctrl-` binding above becomes
/// `cmd-` there (Ctrl stays free for the terminal and for the Mac's own
/// uses of it), except for the commands listed here, which get these
/// bindings instead: where a Mac (or VS Code on a Mac) has another key,
/// or where Cmd+key is the system's (Cmd+H hides, Cmd+Space is Spotlight,
/// Ctrl+arrows switch desktops). The first binding is the one menus show.
pub(crate) const MAC_BINDINGS: &[(Command, &[&str])] = &[
    (Command::NextTab, &["cmd-alt-right", "ctrl-tab"]),
    (Command::PrevTab, &["cmd-alt-left", "ctrl-shift-tab"]),
    (Command::Replace, &["cmd-alt-f"]),
    (Command::FindNext, &["cmd-g", "f3"]),
    (Command::FindPrev, &["cmd-shift-g", "shift-f3"]),
    (Command::Complete, &["ctrl-space"]),
    (Command::SignatureHelp, &["cmd-shift-space"]),
    (Command::GoBack, &["ctrl--"]),
    (Command::GotoBracket, &["ctrl-m"]),
    // (Cmd+↓ / ↑ go to the document's ends, Ctrl+↓ / ↑ are the system's,
    // Cmd+Option+↓ / ↑ add cursors.)
    (Command::NextChange, &["ctrl-alt-down", "alt-f3"]),
    // (Shift+F9 shows and hides the Mac's Metal Performance HUD.)
    (Command::Unfold, &["alt-f9"]),
    (Command::PrevChange, &["ctrl-alt-up", "alt-shift-f3"]),
    (Command::ExpandSelection, &["ctrl-shift-right"]),
    (Command::ShrinkSelection, &["ctrl-shift-left"]),
    (Command::ToggleTerminal, &["ctrl-`"]),
    (Command::NewTerminal, &["ctrl-shift-`"]),
    // Ctrl-number belongs to the terminal tabs on a Mac too: Cmd-number is
    // not the terminal's modifier there.
    (Command::SelectTerminal(1), &["ctrl-1"]),
    (Command::SelectTerminal(2), &["ctrl-2"]),
    (Command::SelectTerminal(3), &["ctrl-3"]),
    (Command::SelectTerminal(4), &["ctrl-4"]),
    (Command::SelectTerminal(5), &["ctrl-5"]),
    (Command::SelectTerminal(6), &["ctrl-6"]),
    (Command::SelectTerminal(7), &["ctrl-7"]),
    (Command::SelectTerminal(8), &["ctrl-8"]),
    (Command::SelectTerminal(9), &["ctrl-9"]),
    (Command::ShowChanges, &["ctrl-shift-g"]),
    (Command::FocusNextPane, &["ctrl-cmd-right"]),
    (Command::FocusPrevPane, &["ctrl-cmd-left"]),
    (Command::MoveTabRight, &["ctrl-cmd-shift-right"]),
    (Command::MoveTabLeft, &["ctrl-cmd-shift-left"]),
    (Command::AddCursorAbove, &["cmd-alt-up"]),
    (Command::AddCursorBelow, &["cmd-alt-down"]),
    (Command::WordLeft, &["alt-left"]),
    (Command::WordRight, &["alt-right"]),
    (Command::LineStart, &["cmd-left"]),
    (Command::LineEnd, &["cmd-right"]),
    (Command::DocumentStart, &["cmd-up", "cmd-home"]),
    (Command::DocumentEnd, &["cmd-down", "cmd-end"]),
    (Command::DeleteWordLeft, &["alt-backspace"]),
    (Command::DeleteToLineStart, &["cmd-backspace"]),
];

/// The default bindings for a Mac (`mac`) or another system.
fn default_bindings(mac: bool) -> Vec<(String, Command)> {
    if !mac {
        return DEFAULT_BINDINGS
            .iter()
            .map(|(text, command)| (text.to_string(), *command))
            .collect();
    }
    let mut bindings = Vec::new();
    for (text, command) in DEFAULT_BINDINGS {
        if MAC_BINDINGS.iter().any(|(c, _)| c == command) {
            continue;
        }
        let text = match text.strip_prefix("ctrl-") {
            Some(rest) => format!("cmd-{rest}"),
            None => text.to_string(),
        };
        bindings.push((text, *command));
    }
    for (command, texts) in MAC_BINDINGS {
        for text in *texts {
            bindings.push((text.to_string(), *command));
        }
    }
    bindings
}

/// Maps chords to commands.
pub(crate) struct Keymap {
    bindings: Vec<(Chord, Command)>,
}

impl Keymap {
    /// The built-in keymap, as this system has it.
    pub(crate) fn default_keymap() -> Keymap {
        Keymap::defaults_for(cfg!(target_os = "macos"))
    }

    /// The built-in keymap of a Mac (`mac`) or another system.
    fn defaults_for(mac: bool) -> Keymap {
        let bindings = default_bindings(mac);
        let bindings: Vec<(&str, Command)> =
            bindings.iter().map(|(t, c)| (t.as_str(), *c)).collect();
        Keymap::from_bindings(&bindings)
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
    ///
    /// Text that is no JSON object is an error, and binds nothing. (An
    /// empty file is one without bindings.)
    pub(crate) fn apply_user_bindings(&mut self, json: &str) -> Result<Vec<String>, String> {
        let mut problems = Vec::new();
        if json.trim().is_empty() {
            return Ok(problems);
        }
        let entries = match serde_json::from_str::<serde_json::Value>(json) {
            Ok(serde_json::Value::Object(entries)) => entries,
            Ok(_) => return Err("the keymap must be a JSON object".to_string()),
            Err(err) => return Err(format!("not valid JSON ({err})")),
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
        Ok(problems)
    }

    /// The command bound to `chord`, if any. A chord with Shift that is
    /// not bound itself runs the motion bound without it (which then
    /// extends the selection): Shift+Option+Left selects a word.
    pub(crate) fn lookup(&self, chord: &Chord) -> Option<Command> {
        let find = |chord: &Chord| {
            self.bindings
                .iter()
                .find(|(c, _)| c == chord)
                .map(|(_, command)| *command)
        };
        find(chord).or_else(|| {
            chord
                .shift
                .then(|| find(&chord.without_shift()))
                .flatten()
                .filter(|command| command.is_motion())
        })
    }

    /// What to press for `command`, for a status line: its key, or (with
    /// none bound) its title, to find in the command palette.
    pub(crate) fn key_name(&self, command: Command) -> String {
        match self.chord_for(command) {
            Some(chord) => chord.label(),
            None => format!("“{}”", command.title()),
        }
    }

    /// The (first) chord bound to `command`, for showing next to a menu item.
    pub(crate) fn chord_for(&self, command: Command) -> Option<Chord> {
        self.chords_for(command).next()
    }

    /// Every chord bound to `command`, in the keymap's order.
    pub(crate) fn chords_for(&self, command: Command) -> impl Iterator<Item = Chord> + '_ {
        self.bindings
            .iter()
            .filter(move |(_, c)| *c == command)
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
            cmd: false,
            key,
        }
    }

    fn mods(ctrl: bool, shift: bool, alt: bool) -> Mods {
        Mods {
            ctrl,
            shift,
            alt,
            cmd: false,
        }
    }

    /// The keymap of Linux, whatever this is.
    fn linux() -> Keymap {
        Keymap::defaults_for(false)
    }

    /// The keymap of a Mac, whatever this is.
    fn mac() -> Keymap {
        Keymap::defaults_for(true)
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
        let mut keymap = linux();
        let problems = keymap.apply_user_bindings(
            r#"{
                "ctrl-shift-d": "toggle-sidebar",
                "ctrl-s": "save-as",
                "ctrl-q": null
            }"#,
        );
        let problems = problems.expect("a JSON object");
        assert!(problems.is_empty(), "{problems:?}");
        let press = |text| keymap.lookup(&Chord::parse(text).unwrap());
        assert_eq!(press("ctrl-shift-d"), Some(Command::ToggleSidebar));
        assert_eq!(press("ctrl-s"), Some(Command::SaveAs)); // overridden
        assert_eq!(press("ctrl-q"), None); // removed
        assert_eq!(press("ctrl-b"), Some(Command::ToggleSidebar)); // default kept
        assert_eq!(press("ctrl-z"), Some(Command::Undo));
        // Menus show the user's binding in preference to the default.
        let shown = keymap.chord_for(Command::ToggleSidebar).unwrap();
        assert_eq!(shown.label_for(false), "Ctrl+Shift+D");
        assert_eq!(keymap.chord_for(Command::Quit), None);
    }

    #[test]
    fn bad_user_bindings_are_reported_and_skipped() {
        let mut keymap = linux();
        let before = keymap.bindings.len();
        let problems = keymap.apply_user_bindings(
            r#"{ "hyper-x": "save", "ctrl-j": "frobnicate", "ctrl-k": 7, "ctrl-l": "save" }"#,
        );
        let problems = problems.expect("a JSON object");
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(keymap.bindings.len(), before + 1); // only ctrl-l was added
        assert_eq!(
            keymap.lookup(&Chord::parse("ctrl-l").unwrap()),
            Some(Command::Save)
        );

        assert!(keymap.apply_user_bindings("[1, 2]").is_err());
        assert!(keymap.apply_user_bindings("{ nope").is_err());
        assert_eq!(keymap.apply_user_bindings("\n"), Ok(Vec::new()));
        assert_eq!(keymap.bindings.len(), before + 1); // untouched by all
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
        assert_eq!(linux().bindings.len(), DEFAULT_BINDINGS.len());
        // A Mac's too, and every Mac binding names a command once.
        let mut seen: Vec<Chord> = Vec::new();
        for (text, _) in default_bindings(true) {
            let chord = Chord::parse(&text).unwrap_or_else(|| panic!("bad binding {text}"));
            assert!(!seen.contains(&chord), "duplicate Mac binding {text}");
            seen.push(chord);
        }
        for (i, (command, _)) in MAC_BINDINGS.iter().enumerate() {
            assert!(!MAC_BINDINGS[..i].iter().any(|(c, _)| c == command));
        }
    }

    #[test]
    fn a_mac_has_cmd_where_linux_has_ctrl() {
        let keymap = mac();
        let press = |text| keymap.lookup(&Chord::parse(text).unwrap());
        assert_eq!(press("cmd-s"), Some(Command::Save));
        assert_eq!(press("cmd-shift-p"), Some(Command::ShowPalette));
        assert_eq!(press("cmd-alt-s"), Some(Command::SaveAll));
        assert_eq!(press("cmd-q"), Some(Command::Quit));
        assert_eq!(press("ctrl-s"), None);
        // Ctrl is the terminal's, and where a Mac has it.
        assert_eq!(press("ctrl-c"), None);
        assert_eq!(press("ctrl-space"), Some(Command::Complete));
        assert_eq!(press("ctrl-`"), Some(Command::ToggleTerminal));
        assert_eq!(press("ctrl-tab"), Some(Command::NextTab));
        assert_eq!(press("ctrl-1"), Some(Command::SelectTerminal(1)));
        assert_eq!(press("cmd-1"), None);
        assert_eq!(press("alt-2"), Some(Command::SelectTab(2)));
        // The Mac's motions; Shift extends them.
        assert_eq!(press("alt-left"), Some(Command::WordLeft));
        assert_eq!(press("alt-shift-right"), Some(Command::WordRight));
        assert_eq!(press("cmd-left"), Some(Command::LineStart));
        assert_eq!(press("cmd-shift-right"), Some(Command::LineEnd));
        assert_eq!(press("cmd-up"), Some(Command::DocumentStart));
        assert_eq!(press("cmd-backspace"), Some(Command::DeleteToLineStart));
        // Ctrl+M goes to the matching bracket (Cmd+M minimizes); Shift selects.
        assert_eq!(press("ctrl-m"), Some(Command::GotoBracket));
        assert_eq!(press("ctrl-shift-m"), Some(Command::GotoBracket));
        // Expand and shrink the selection; Cmd+Shift+↑ still selects to the start.
        assert_eq!(press("ctrl-shift-right"), Some(Command::ExpandSelection));
        assert_eq!(press("ctrl-shift-left"), Some(Command::ShrinkSelection));
        assert_eq!(press("cmd-shift-up"), Some(Command::DocumentStart));
        // Changes: Ctrl+Option+↓ / ↑ (and Option+F3); Cmd+Option+↓ adds a cursor.
        assert_eq!(press("ctrl-alt-down"), Some(Command::NextChange));
        assert_eq!(press("ctrl-alt-up"), Some(Command::PrevChange));
        assert_eq!(press("alt-f3"), Some(Command::NextChange));
        // Unfold is Option+F9: Shift+F9 is the system's (the Metal HUD).
        assert_eq!(press("alt-f9"), Some(Command::Unfold));
        assert_eq!(press("shift-f9"), None);
        assert_eq!(press("f9"), Some(Command::Fold));
        assert_eq!(press("cmd-shift-f9"), Some(Command::UnfoldAll));
        assert_eq!(press("cmd-alt-down"), Some(Command::AddCursorBelow));
        assert_eq!(press("alt-backspace"), Some(Command::DeleteWordLeft));
        assert_eq!(press("cmd-g"), Some(Command::FindNext));
        assert_eq!(press("cmd-shift-g"), Some(Command::FindPrev));
        // The menu bar's own: Hide, Hide Others, Minimize, Full Screen.
        for system in ["cmd-h", "cmd-alt-h", "cmd-m", "ctrl-cmd-f"] {
            assert_eq!(press(system), None, "{system}");
        }
        // Option keys stay Option keys.
        assert_eq!(press("alt-s"), Some(Command::SendToAgent));
        assert_eq!(press("alt-up"), Some(Command::MoveLineUp));
    }

    #[test]
    fn shift_extends_only_motions() {
        let keymap = linux();
        let press = |text| keymap.lookup(&Chord::parse(text).unwrap());
        assert_eq!(press("ctrl-shift-left"), Some(Command::WordLeft));
        assert_eq!(press("ctrl-shift-end"), Some(Command::DocumentEnd));
        assert_eq!(press("ctrl-down"), Some(Command::NextChange));
        assert_eq!(press("ctrl-up"), Some(Command::PrevChange));
        assert_eq!(press("ctrl-alt-down"), None, "GNOME's");
        // Not a motion: Ctrl+Shift+B is not Ctrl+B.
        assert_eq!(press("ctrl-shift-b"), None);
        // Bound with Shift: that binding.
        assert_eq!(press("ctrl-shift-s"), Some(Command::SaveAs));
    }

    #[test]
    fn cmd_bindings_parse_and_read_as_on_each_system() {
        let chord = Chord::parse("cmd-shift-s").unwrap();
        assert!(chord.cmd && chord.shift && !chord.ctrl);
        assert_eq!(Chord::parse("super-s"), Chord::parse("Cmd-S"));
        assert_eq!(Chord::parse("option-up"), Chord::parse("alt-up"));
        assert_eq!(chord.label_for(true), "⇧⌘S");
        assert_eq!(chord.label_for(false), "Super+Shift+S");
        let chord = Chord::parse("ctrl-alt-shift-left").unwrap();
        assert_eq!(chord.label_for(true), "⌃⌥⇧←");
        assert_eq!(chord.label_for(false), "Ctrl+Alt+Shift+Left");
        assert_eq!(Chord::parse("f12").unwrap().label_for(true), "F12");
    }

    #[test]
    fn key_presses_become_chords() {
        // Ctrl+Shift+Z arrives as the logical character "Z".
        let z = Chord::from_key(
            &Key::Character("Z".into()),
            PhysicalKey::Code(KeyCode::KeyY), // e.g. a Swiss layout
            mods(true, true, false),
        );
        assert_eq!(z, Chord::parse("ctrl-shift-z"));
        let keymap = linux();
        assert_eq!(keymap.lookup(&z.unwrap()), Some(Command::Redo));

        // Named keys match physically, whatever text they carry.
        let enter = Chord::from_key(
            &Key::Character("\r".into()),
            PhysicalKey::Code(KeyCode::Enter),
            mods(true, false, false),
        );
        assert_eq!(keymap.lookup(&enter.unwrap()), Some(Command::ReplaceAll));

        // The numpad's Enter is Enter.
        assert_eq!(main_key(KeyCode::NumpadEnter), KeyCode::Enter);
        assert_eq!(main_key(KeyCode::KeyA), KeyCode::KeyA);
        let numpad = Chord::from_key(
            &Key::Named(winit::keyboard::NamedKey::Enter),
            PhysicalKey::Code(KeyCode::NumpadEnter),
            mods(true, false, false),
        );
        assert_eq!(keymap.lookup(&numpad.unwrap()), Some(Command::ReplaceAll));

        // Plain typing is not bound.
        let a = Chord::from_key(
            &Key::Character("a".into()),
            PhysicalKey::Code(KeyCode::KeyA),
            mods(false, false, false),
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
            Chord::parse("ctrl-shift-s").unwrap().label_for(false),
            "Ctrl+Shift+S"
        );
        assert_eq!(Chord::parse("alt-up").unwrap().label_for(false), "Alt+Up");
        assert_eq!(
            Chord::parse("shift-f3").unwrap().label_for(false),
            "Shift+F3"
        );
        // Redo has two bindings; menus show the first.
        let redo = linux().chord_for(Command::Redo).unwrap();
        assert_eq!(redo.label_for(false), "Ctrl+Shift+Z");
    }
}
