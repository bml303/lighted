//! Editor state: a text buffer, a cursor, a selection anchor, and an undo stack.
//!
//! This is the source of truth for the document. The cosmic-text `Buffer`
//! in `WindowState` is a *rendering* mirror that gets synced from this model
//! whenever the document changes.

use glyphon::Cursor;

/// Padding around the text area, in physical pixels.
pub const PADDING: f32 = 16.0;

/// Spaces per indentation level (when the document doesn't use tabs): a
/// setting, the same for every document.
static INDENT_WIDTH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(4);

pub fn set_indent_width(width: usize) {
    INDENT_WIDTH.store(width.clamp(1, 16), std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn indent_width() -> usize {
    INDENT_WIDTH.load(std::sync::atomic::Ordering::Relaxed)
}

/// A position in the document: a line and a byte index into that line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    pub index: usize,
}

impl Pos {
    pub fn new(line: usize, index: usize) -> Pos {
        Pos { line, index }
    }
}

/// Where `pos` ends up after `change`: positions before the changed range
/// stay, positions after it move with the text, and positions inside it
/// land at the end of what replaced it.
pub fn map_pos(pos: Pos, change: &Change) -> Pos {
    if pos <= change.start {
        pos
    } else if pos < change.old_end {
        change.new_end
    } else if pos.line == change.old_end.line {
        Pos::new(
            change.new_end.line,
            change.new_end.index + (pos.index - change.old_end.index),
        )
    } else {
        Pos::new(
            pos.line + change.new_end.line - change.old_end.line,
            pos.index,
        )
    }
}

impl From<Cursor> for Pos {
    fn from(cursor: Cursor) -> Pos {
        Pos::new(cursor.line, cursor.index)
    }
}

/// One change to the text. The range `start..old_end` held `removed`; it
/// was replaced by `inserted`, which now spans `start..new_end`.
///
/// Every mutation of the document is one or more `Edit`s (see
/// `Editor::splice`). That makes changes *describable*: undo replays them
/// backwards, and consumers that mirror the text can update just the
/// affected part instead of starting over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: Pos,
    pub old_end: Pos,
    pub new_end: Pos,
    pub removed: String,
    pub inserted: String,
}

/// What a consumer that mirrors the text (the shaped buffer, the syntax
/// tree, a language server) needs to know about one edit: where it was, in
/// every coordinate system those consumers use, and the new text. Unlike an
/// `Edit` it does not keep the removed text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub start: Pos,
    pub old_end: Pos,
    pub new_end: Pos,
    /// Byte offset of `start` in the whole document (lines joined by `\n`).
    pub start_byte: usize,
    /// Length in bytes of the text that was removed.
    pub removed_bytes: usize,
    /// `start.index` and `old_end.index` as UTF-16 columns of the text
    /// *before* the edit — the unit the language server protocol counts in.
    pub start_utf16: usize,
    pub old_end_utf16: usize,
    pub inserted: String,
}

/// The lines touched by a run of changes: lines `first..old_end` of the
/// document before them became lines `first..new_end` of the document after
/// them. Every line outside is unchanged (only shifted).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub old_end: usize,
    pub new_end: usize,
}

/// Fold consecutive `changes` into the one line range they cover. `None`
/// for no changes.
pub fn line_change(changes: &[Change]) -> Option<LineChange> {
    let mut merged: Option<LineChange> = None;
    for change in changes {
        // This change, in the line numbers of the document just before it.
        let (first, old_end, new_end) = (
            change.start.line,
            change.old_end.line + 1,
            change.new_end.line + 1,
        );
        merged = Some(match merged {
            None => LineChange {
                first,
                old_end,
                new_end,
            },
            Some(m) => {
                // `m.new_end` is where the range so far ends in those same
                // line numbers. Whatever this change touches beyond it is
                // still original text, so the old range grows by as much.
                let beyond = old_end.saturating_sub(m.new_end);
                LineChange {
                    first: m.first.min(first),
                    old_end: m.old_end + beyond,
                    new_end: (m.new_end + beyond + new_end) - old_end,
                }
            }
        });
    }
    merged
}

/// One undoable step: the edits it made (in the order they were applied)
/// and where the cursor and selection anchor were before it.
#[derive(Clone, Debug)]
struct UndoStep {
    edits: Vec<Edit>,
    /// Cursor and anchor before the step — restored by undo.
    before: (Cursor, Cursor),
    /// Cursor and anchor after the step — restored by redo. Recorded when
    /// the step is undone.
    after: (Cursor, Cursor),
    /// The additional cursors (see `Editor::extras`) before and after.
    extras_before: Vec<(Cursor, Cursor)>,
    extras_after: Vec<(Cursor, Cursor)>,
    /// `Some(label)` for steps that coalesce: consecutive changes with the
    /// same label (typing, backspacing) extend one step, so a typed word
    /// is a single Ctrl+Z (VSCode behavior).
    label: Option<&'static str>,
}

/// A simple text editor: lines of text, a cursor, and an optional selection.
/// What a Markdown preview shows.
pub struct PreviewOf {
    /// The `id` of the document being previewed.
    pub source: u64,
    /// That document's title, for the preview's tab.
    pub title: String,
    /// The revision of its text the preview shows (`None`: nothing yet).
    pub seen: Option<u64>,
}

/// A snippet that was inserted and still has places to fill in (see
/// `Editor::insert_snippet`).
struct SnippetSession {
    /// The stops in the order they are visited, as ranges of the text at
    /// `revision`.
    stops: Vec<(Pos, Pos)>,
    /// The stop Tab goes to next.
    next: usize,
    revision: u64,
}

/// What a diff tab shows: a file's changes against the last commit, or a
/// change an agent proposes (see `app::review`).
pub struct DiffOf {
    /// The file (absolute).
    pub path: std::path::PathBuf,
    /// For every line of the document: what it is, and its line in the
    /// file (`None` for a removed line).
    pub rows: Vec<(crate::git::DiffKind, Option<usize>)>,
    /// For a proposed change: the proposal's id. (The old side is then
    /// the document as the editor holds it, not the last commit.)
    pub proposal: Option<u64>,
}

pub struct Editor {
    /// The document, stored as a vector of lines (without newline separators).
    lines: Vec<String>,

    /// The cursor: (line, byte_index) into the current line.
    pub cursor: Cursor,

    /// The selection anchor: where the selection started. If this differs from
    /// `cursor`, there is an active selection.
    pub anchor: Cursor,

    /// Additional cursors, each with its selection anchor: (cursor,
    /// anchor). Usually none. They follow every change to the text (see
    /// `apply`), so they are always positions in it; the editing methods
    /// act on the main cursor alone, and `for_each_cursor` runs one for
    /// every cursor in turn.
    pub extras: Vec<(Cursor, Cursor)>,

    /// Unique for the lifetime of the process. Lets asynchronous results (a
    /// Save As dialog) find their document again even if tabs were opened,
    /// closed or switched in the meantime.
    pub id: u64,
    /// The source file this editor loaded, if any.
    pub source: Option<String>,

    /// True if the document has unsaved changes. Shown in the tab label.
    pub dirty: bool,

    /// Diagnostics published by the language server for this document
    /// (Phase 3d). Replaced wholesale on every `publishDiagnostics`.
    pub diagnostics: Vec<crate::lsp::Diagnostic>,

    /// Undo history, oldest first. Capped so long editing sessions don't
    /// grow without bound.
    undo_stack: Vec<UndoStep>,

    /// Redo history: steps that were undone, most recently undone last.
    /// Cleared whenever a new change is made.
    redo_stack: Vec<UndoStep>,

    /// How many changes the text has been through. Consumers that mirror
    /// the text remember the revision they last saw.
    revision: u64,

    /// The most recent changes, oldest first — the ones leading up to
    /// `revision`. See `changes_since`.
    changes: Vec<Change>,

    /// A hash of the file's content as last read or written by us (`None`
    /// before either). Tells an outside change to the file from our own
    /// save — see `disk_changed`.
    disk_hash: Option<u64>,

    /// The text cannot be edited: every change is ignored.
    pub read_only: bool,
    /// Set if this is not a file's text but the preview of another
    /// document (see `app::preview`).
    pub preview: Option<PreviewOf>,
    /// Set if this is a file's changes against the last commit (see
    /// `app::diff`).
    pub diff: Option<DiffOf>,
    /// Set if the file is not text (a picture, a PDF, other bytes shown
    /// as hex: see `media`). Such a document is read-only, and is never
    /// written to its file.
    pub binary: Option<crate::media::Binary>,
    /// How the file writes its line breaks, and whether it has a byte-order
    /// mark: kept for saving (see `TextFormat`).
    pub format: TextFormat,
    /// The file was larger than `LARGE_FILE` when it was opened or last
    /// reloaded from disk (typing does not change it): it is shown
    /// without syntax colors and not given to a language server,
    /// which would take seconds and gigabytes (see `colored_path`).
    pub large: bool,
    /// The file's text, when a line of it is longer than `LONG_LINE`: the
    /// lines shown are then that text with such lines broken into pieces
    /// (see `broken_up`), and the document is read-only and never saved.
    /// Formatting it (`make_whole`) makes it an ordinary document again.
    pub broken: Option<String>,
    /// The snippet being filled in, if any.
    snippet: Option<SnippetSession>,
}

/// File content as document lines: one entry per line, without line
/// breaks; never empty.
/// How a text file is written, beyond its lines: the line break (`\r\n`,
/// as Windows has it, or `\n`) and whether it starts with a byte-order
/// mark. The editor holds lines; saving writes them back the way the file
/// had them, so a file is not rewritten whole by being saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextFormat {
    pub crlf: bool,
    pub bom: bool,
    pub encoding: Encoding,
}

/// How a text file's characters are written as bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    /// UTF-16, little- or big-endian: told by its byte-order mark.
    Utf16Le,
    Utf16Be,
    /// Windows' code page for Western European languages (Latin-1, with
    /// more characters where Latin-1 has control codes): what a file that
    /// is not UTF-8 is taken to be.
    Windows1252,
}

/// Windows-1252's characters for the bytes 0x80 to 0x9F (the others are
/// Latin-1's, the byte's own value). The five bytes it leaves undefined
/// stand for the control codes of their value, so every byte reads, and
/// is written back as it was.
const WINDOWS_1252_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

impl Encoding {
    /// Its name, as people know it.
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Windows1252 => "Windows-1252",
        }
    }

    /// Read a file's `bytes` as text: UTF-8 if they are; UTF-16 if they
    /// start with its byte-order mark (which the text keeps, as it does
    /// UTF-8's: see `TextFormat::read`); else Windows-1252, unless there
    /// are zero bytes among the first 8000, which text has not (git tells
    /// binary files the same way). `None`: not text.
    pub fn decode(bytes: &[u8]) -> Option<(Encoding, String)> {
        let utf16 = |be: bool| {
            let (pairs, odd) = bytes.as_chunks::<2>();
            // (An odd last byte, or a lone surrogate: not UTF-16 after all.)
            if !odd.is_empty() {
                return None;
            }
            let units = pairs.iter().map(|&pair| {
                if be {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                }
            });
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()
        };
        match bytes {
            [0xFF, 0xFE, ..] => {
                if let Some(text) = utf16(false) {
                    return Some((Encoding::Utf16Le, text));
                }
            }
            [0xFE, 0xFF, ..] => {
                if let Some(text) = utf16(true) {
                    return Some((Encoding::Utf16Be, text));
                }
            }
            _ => {}
        }
        if bytes[..bytes.len().min(8000)].contains(&0) {
            return None;
        }
        if let Ok(text) = std::str::from_utf8(bytes) {
            return Some((Encoding::Utf8, text.to_string()));
        }
        let text = bytes
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => WINDOWS_1252_HIGH[usize::from(b - 0x80)],
                _ => char::from(b),
            })
            .collect();
        Some((Encoding::Windows1252, text))
    }

    /// `text` as bytes in this encoding. `Err`: a character it cannot
    /// write.
    pub fn encode(self, text: &str) -> Result<Vec<u8>, char> {
        Ok(match self {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Encoding::Windows1252 => {
                let mut out = Vec::with_capacity(text.len());
                for c in text.chars() {
                    let byte = match u32::from(c) {
                        n @ (0..=0x7F | 0xA0..=0xFF) => n as u8,
                        _ => match WINDOWS_1252_HIGH.iter().position(|&h| h == c) {
                            Some(at) => 0x80 + at as u8,
                            None => return Err(c),
                        },
                    };
                    out.push(byte);
                }
                out
            }
        })
    }
}

impl TextFormat {
    /// The format of `text` (a file's, as read), and its text as the
    /// editor holds it: `\n` between lines, no byte-order mark. The first
    /// line break says which kind the file uses; a file that mixes them
    /// gets that one throughout when it is saved.
    pub fn read(text: &str) -> (TextFormat, std::borrow::Cow<'_, str>) {
        let (bom, text) = match text.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let crlf = text.find('\n').is_some_and(|at| text[..at].ends_with('\r'));
        let text = if crlf {
            std::borrow::Cow::Owned(text.replace("\r\n", "\n"))
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        (
            TextFormat {
                crlf,
                bom,
                encoding: Encoding::Utf8,
            },
            text,
        )
    }

    /// `text` (with `\n` line breaks) as the file is written.
    pub fn write(self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + text.len() / 32 + 3);
        if self.bom {
            out.push('\u{feff}');
        }
        if self.crlf {
            out.push_str(&text.replace('\n', "\r\n"));
        } else {
            out.push_str(text);
        }
        out
    }

    /// What sets the file apart from UTF-8 with `\n` line breaks, for the
    /// status bar ("Windows-1252 · CRLF"); `None` if nothing does.
    pub fn describe(self) -> Option<String> {
        let mut parts = Vec::new();
        if self.encoding != Encoding::Utf8 {
            parts.push(self.encoding.name());
        } else if self.bom {
            parts.push("UTF-8 with BOM");
        }
        if self.crlf {
            parts.push("CRLF");
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// `text` (with `\n` line breaks) as the file's bytes. `Err`: a
    /// character its encoding cannot write.
    pub fn bytes(self, text: &str) -> Result<Vec<u8>, char> {
        self.encoding.encode(&self.write(text))
    }

    /// A file's `bytes` read as text: its format, and the text as the
    /// editor holds it (see `read`). `None`: not text (see
    /// `Encoding::decode`).
    pub fn decode(bytes: &[u8]) -> Option<(TextFormat, String)> {
        let (encoding, text) = Encoding::decode(bytes)?;
        let (format, held) = TextFormat::read(&text);
        Some((TextFormat { encoding, ..format }, held.into_owned()))
    }
}

fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        vec![String::new()]
    } else {
        text.lines().map(String::from).collect()
    }
}

fn content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// How many recent changes are kept for `Editor::changes_since`. A consumer
/// further behind than this starts over from the full text, which is also
/// the cheaper thing to do after that many edits.
const CHANGE_LOG_LIMIT: usize = 256;

/// Inserted text larger than this is not kept in the change log; consumers
/// start over from the full text instead.
const CHANGE_LOG_MAX_INSERT: usize = 1 << 20;

/// A file larger than this, in bytes, opens without syntax colors or a
/// language server. Parsing for colors costs about 0.2 s and 100 MB of
/// memory for each megabyte of code, so this keeps opening under a second.
pub const LARGE_FILE: usize = 4 << 20;

/// A line longer than this, in bytes, is shown broken into pieces (see
/// `Editor::broken`): the text layout lays out a line whole, which took
/// 5 s and 5 GB for 20 MB of JSON on one line.
pub const LONG_LINE: usize = 4 << 20;

/// The length of the pieces a line longer than `LONG_LINE` is shown in,
/// in bytes (a little less, to end on a character).
const PIECE: usize = 10_000;

/// `text` with its lines longer than `LONG_LINE` broken into pieces of
/// `PIECE` bytes; `None` if it has none.
pub fn broken_up(text: &str) -> Option<String> {
    if !text.split('\n').any(|line| line.len() > LONG_LINE) {
        return None;
    }
    let mut out = String::with_capacity(text.len() + text.len() / PIECE + 1);
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        if line.len() <= LONG_LINE {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while rest.len() > PIECE {
            let mut end = PIECE;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            out.push_str(&rest[..end]);
            out.push('\n');
            rest = &rest[end..];
        }
        out.push_str(rest);
    }
    Some(out)
}

/// Maximum number of undo entries kept per document.
const UNDO_LIMIT: usize = 500;

/// Allocate the next `Editor::id`.
fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A number not handed out before, for `media::Binary::generation`.
pub(crate) fn next_generation() -> u64 {
    next_id()
}

impl Editor {
    /// Load a file or create an empty editor with a welcome message.
    pub fn load(path: Option<&std::path::Path>) -> Self {
        // A file that is not there yet is a new one: empty, and saving
        // makes it. One that is there but cannot be read (no permission)
        // is not opened: what shows instead says so, belongs to no file
        // and cannot be edited.
        // A file that is not text is shown for what it is (see `media`):
        // read-only, never written back.
        let mut unreadable = false;
        let mut binary = None;
        let mut format = TextFormat::default();
        // Only a real file has content on disk to compare against later
        // (its bytes, as they are there).
        let mut disk_hash = None;
        let mut large = false;
        let (source, mut text) = match path {
            // A name that is not Unicode text (Linux allows any bytes):
            // lighted keeps names as text, and this one would be kept as
            // another. Saved, the file went under that other name, a new
            // file, and the save said all was well. It is not opened.
            Some(p) if p.to_str().is_none() => {
                unreadable = true;
                let said = format!(
                    "Could not open {}: its name is not Unicode text, which lighted keeps names as. \
                     Rename the file to open it.\n",
                    p.display()
                );
                (None, said)
            }
            Some(p) => match crate::platform::read_file(p) {
                Ok(bytes) => {
                    disk_hash = Some(content_hash(&bytes));
                    large = bytes.len() > LARGE_FILE;
                    let text = match crate::media::open(&bytes) {
                        crate::media::Opened::Binary(text, media) => {
                            binary = Some(media);
                            text
                        }
                        // Lines are held with `\n` between them; the file's
                        // own line breaks, byte-order mark and encoding are
                        // put back when it is saved.
                        crate::media::Opened::Text(encoding, text) => {
                            let (read, held) = TextFormat::read(&text);
                            format = TextFormat { encoding, ..read };
                            held.into_owned()
                        }
                    };
                    (Some(p.display().to_string()), text)
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    disk_hash = Some(content_hash(b""));
                    (Some(p.display().to_string()), String::new())
                }
                Err(err) => {
                    unreadable = true;
                    (None, format!("Could not read {}: {err}\n", p.display()))
                }
            },
            None => (None, String::new()),
        };
        // A line too long to lay out quickly is shown in pieces.
        let broken = broken_up(&text).map(|shown| std::mem::replace(&mut text, shown));
        let lines = split_lines(&text);

        Self {
            lines,
            cursor: Cursor::new(0, 0),
            anchor: Cursor::new(0, 0),
            extras: Vec::new(),
            id: next_id(),
            source,
            dirty: false,
            diagnostics: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            revision: 0,
            changes: Vec::new(),
            disk_hash,
            read_only: unreadable || binary.is_some() || broken.is_some(),
            preview: None,
            diff: None,
            snippet: None,
            binary,
            format,
            large,
            broken,
        }
    }

    /// A fresh, empty, unnamed document (Ctrl+N / new tab).
    pub fn new_empty() -> Self {
        Self {
            lines: vec![String::new()],
            cursor: Cursor::new(0, 0),
            anchor: Cursor::new(0, 0),
            extras: Vec::new(),
            id: next_id(),
            source: None,
            dirty: false,
            diagnostics: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            revision: 0,
            changes: Vec::new(),
            disk_hash: None,
            read_only: false,
            preview: None,
            diff: None,
            snippet: None,
            binary: None,
            large: false,
            broken: None,
            format: TextFormat::default(),
        }
    }

    /// The document's lines (borrowed), for diagnostics mapping.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Short name for the window title / tab: file name, or "untitled".
    pub fn title(&self) -> String {
        if let Some(preview) = &self.preview {
            return format!("Preview: {}", preview.title);
        }
        if let Some(diff) = &self.diff {
            let name = diff.path.file_name().unwrap_or(diff.path.as_os_str());
            let kind = if diff.proposal.is_some() {
                "Proposed"
            } else {
                "Changes"
            };
            return format!("{kind}: {}", name.to_string_lossy());
        }
        match &self.source {
            Some(p) => std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone()),
            None => "untitled".to_string(),
        }
    }

    /// The file name that decides how the text is highlighted: the
    /// document's own, or for a diff that of the file it is about.
    pub fn syntax_path(&self) -> Option<&str> {
        match &self.diff {
            Some(diff) => diff.path.to_str(),
            None => self.source.as_deref(),
        }
    }

    /// The file was read anew, `bytes` long: whether it is `large` now.
    /// Returns whether that changed.
    pub fn follow_size(&mut self, bytes: usize) -> bool {
        let large = bytes > LARGE_FILE;
        std::mem::replace(&mut self.large, large) != large
    }

    /// The name that picks the syntax colors (see `syntax_path`), or
    /// `None` for none: a large file is shown as plain text.
    pub fn colored_path(&self) -> Option<&str> {
        if self.large { None } else { self.syntax_path() }
    }

    /// Tab label: name + dirty dot + close affordance.
    /// e.g. "main.rs ×" or "main.rs ● ×"
    pub fn label(&self) -> String {
        if self.dirty && !self.read_only {
            format!("{} ● ×", self.title())
        } else {
            format!("{} ×", self.title())
        }
    }

    /// The text's current revision: it goes up by one with every change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The changes that took the text from `revision` to what it is now,
    /// oldest first. `None` if they are no longer on record (too many, or
    /// too large): the caller must then start over from the full text.
    pub fn changes_since(&self, revision: u64) -> Option<&[Change]> {
        let behind = usize::try_from(self.revision.checked_sub(revision)?).ok()?;
        let from = self.changes.len().checked_sub(behind)?;
        Some(&self.changes[from..])
    }

    /// Get the full document text, with newline separators.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Write the document to `path` (its lines, with the line breaks and
    /// byte-order mark of its file: see `TextFormat`, and a final newline),
    /// then adopt `path` as the source and clear the dirty
    /// flag. On error nothing about the editor changes.
    pub fn save_to(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        // What shows a picture, or bytes as hex, is not the file's content.
        if self.binary.is_some() {
            return Err(std::io::Error::other("it is not a text file"));
        }
        // (Nor are lines broken up for showing: see `broken`.)
        if self.broken.is_some() {
            return Err(std::io::Error::other(
                "it has a line over 4 MB, shown broken up; Format Document makes it editable",
            ));
        }
        let mut text = self.text();
        if !text.is_empty() {
            text.push('\n');
        }
        // With the file's own line breaks, byte-order mark and encoding.
        let bytes = self.format.bytes(&text).map_err(|c| {
            std::io::Error::other(format!(
                "“{c}” cannot be written in {}, the file's encoding",
                self.format.encoding.name()
            ))
        })?;
        // (Whole or not at all, where that can be: see `backup`.)
        crate::backup::write_file(path, &bytes)?;
        self.disk_hash = Some(content_hash(&bytes));
        self.source = Some(path.display().to_string());
        self.dirty = false;
        Ok(())
    }

    /// The hash of the file's content as last read or written here (see
    /// `disk_changed`), for telling whether something else changed it.
    pub fn disk_hash(&self) -> Option<u64> {
        self.disk_hash
    }

    /// `text` was just read from the document's file: is it different from
    /// what we last read or wrote there? Remembers `text` as the file's
    /// content either way, so each outside change is reported once.
    pub fn disk_changed(&mut self, bytes: impl AsRef<[u8]>) -> bool {
        let hash = Some(content_hash(bytes.as_ref()));
        let changed = self.disk_hash != hash;
        self.disk_hash = hash;
        changed
    }

    /// Is the file's content, just read as `bytes`, other than what was
    /// last read or written here? (`disk_changed` without remembering
    /// it: for looking before a save.)
    pub fn disk_differs(&self, bytes: impl AsRef<[u8]>) -> bool {
        self.disk_hash != Some(content_hash(bytes.as_ref()))
    }

    /// Make the document's text that of `text` (its file's new content),
    /// as one undoable step, and mark it saved. Only the lines that differ
    /// are replaced. The cursor stays where it was, as far as the new text
    /// allows. Returns false if the text was already the same.
    pub fn reload(&mut self, text: &str) -> bool {
        let changed = self.replace_text(text);
        self.dirty = false;
        changed
    }

    /// The file was read anew as `text`: reload it, shown broken up or
    /// not, as its lines now need (see `broken`). Undo does not go back
    /// across a change between the two. Returns whether the text shown
    /// changed.
    pub fn reload_file(&mut self, text: &str) -> bool {
        let shown = broken_up(text);
        if shown.is_some() != self.broken.is_some() {
            self.undo_stack.clear();
            self.redo_stack.clear();
        }
        match shown {
            Some(shown) => {
                self.read_only = false;
                let changed = self.reload(&shown);
                self.read_only = true;
                self.broken = Some(text.to_string());
                changed
            }
            None => {
                if self.broken.take().is_some() {
                    self.read_only = false;
                }
                self.reload(text)
            }
        }
    }

    /// The document's text as its file has it: its lines, or with a line
    /// shown broken up (see `broken`) the text it was broken up from.
    pub fn whole_text(&self) -> String {
        match &self.broken {
            Some(text) => text.clone(),
            None => self.text(),
        }
    }

    /// A document shown broken up (see `broken`) becomes an ordinary one,
    /// as `text`, a formatted version of its text with no line too long:
    /// editable, with that as unsaved changes. Undo does not go back to
    /// the pieces. Returns false (and changes nothing) if `text` still has
    /// a line too long.
    pub fn make_whole(&mut self, text: &str) -> bool {
        if broken_up(text).is_some() {
            return false;
        }
        self.broken = None;
        self.read_only = false;
        self.replace_text(text);
        self.dirty = true;
        self.undo_stack.clear();
        self.redo_stack.clear();
        true
    }

    /// Make the document's text `text`, as one undoable step (a formatted
    /// version of it, say). Only the lines that differ at its start and end
    /// are replaced. The cursor stays where it was, as far as the new text
    /// allows. Returns false if the text was already the same.
    pub fn replace_text(&mut self, text: &str) -> bool {
        let new = split_lines(text);
        let old = &self.lines;
        let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        if same_start == old.len() && same_start == new.len() {
            return false;
        }
        let same_end = old[same_start..]
            .iter()
            .rev()
            .zip(new[same_start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (old_end, new_end) = (old.len() - same_end, new.len() - same_end);
        let inserted = new[same_start..new_end].join("\n");
        let end_of = |line: usize| Pos::new(line, old[line].len());

        // Lines `same_start..old_end` become `inserted`. A range of whole
        // lines has to take one line break with it, or leave one behind.
        let (from, to, replacement) = if same_start < old_end && same_start < new_end {
            (Pos::new(same_start, 0), end_of(old_end - 1), inserted)
        } else if same_start < old_end {
            // Lines removed: along with the break after them, or — at the
            // end of the document — the one before.
            if old_end < old.len() {
                (Pos::new(same_start, 0), Pos::new(old_end, 0), inserted)
            } else {
                (end_of(same_start - 1), end_of(old_end - 1), inserted)
            }
        } else if same_start < old.len() {
            // Lines added before an existing line.
            let at = Pos::new(same_start, 0);
            (at, at, inserted + "\n")
        } else {
            // Lines added at the end of the document.
            let at = end_of(old.len() - 1);
            (at, at, format!("\n{inserted}"))
        };

        self.push_undo(None);
        self.splice(from, to, &replacement);
        debug_assert_eq!(self.lines, new);
        let at = self.clamp(Pos::from(self.cursor));
        let mut index = at.index;
        while !self.lines[at.line].is_char_boundary(index) {
            index -= 1;
        }
        self.cursor = Cursor::new(at.line, index);
        self.anchor = self.cursor;
        true
    }

    // --- undo / redo ----------------------------------------------------------

    /// Start an undo step for the mutation that follows. Consecutive steps
    /// with the same `label` coalesce into one (so typing "hello" is a
    /// single Ctrl+Z step, like VSCode): the edits that follow are then
    /// added to the existing step. A step that ends up with no edits (the
    /// mutation turned out to be a no-op) is discarded.
    fn push_undo(&mut self, label: Option<&'static str>) {
        // Any new change invalidates the redo stack.
        self.redo_stack.clear();

        let coalesce = match label {
            Some(l) => self.undo_stack.last().is_some_and(|s| s.label == Some(l)),
            None => false,
        };
        if coalesce {
            return; // the edits that follow extend the current step
        }
        // Drop a previous step that never recorded an edit.
        if self.undo_stack.last().is_some_and(|s| s.edits.is_empty()) {
            self.undo_stack.pop();
        }
        self.undo_stack.push(UndoStep {
            edits: Vec::new(),
            before: (self.cursor, self.anchor),
            after: (self.cursor, self.anchor),
            extras_before: self.extras.clone(),
            extras_after: Vec::new(),
            label,
        });
        if self.undo_stack.len() > UNDO_LIMIT {
            self.undo_stack.remove(0);
        }
    }

    /// Undo the last change (Ctrl+Z). Returns false if there's nothing to undo.
    pub fn undo(&mut self) -> bool {
        // Steps without edits changed nothing; skip them.
        while self.undo_stack.last().is_some_and(|s| s.edits.is_empty()) {
            self.undo_stack.pop();
        }
        let Some(mut step) = self.undo_stack.pop() else {
            return false;
        };
        step.after = (self.cursor, self.anchor);
        step.extras_after = std::mem::take(&mut self.extras);
        // Revert the edits, last one first: each `inserted` goes back to
        // being its `removed`.
        for edit in step.edits.iter().rev() {
            self.apply(edit.start, edit.new_end, &edit.removed);
        }
        (self.cursor, self.anchor) = step.before;
        self.extras = step.extras_before.clone();
        self.redo_stack.push(step);
        self.dirty = true;
        true
    }

    /// Redo the last undone change (Ctrl+Shift+Z / Ctrl+Y). Returns false if
    /// there's nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo_stack.pop() else {
            return false;
        };
        self.extras.clear();
        for edit in &step.edits {
            self.apply(edit.start, edit.old_end, &edit.inserted);
        }
        (self.cursor, self.anchor) = step.after;
        self.extras = step.extras_after.clone();
        self.undo_stack.push(step);
        self.dirty = true;
        true
    }

    // --- several cursors ------------------------------------------------------

    /// Run `op` — something that acts on the main cursor: an edit, a
    /// motion — once for every cursor, each taking its turn as the main
    /// one. Whatever that changes is a single undo step. Cursors that end
    /// up in the same place or in each other's selections become one.
    pub fn for_each_cursor(&mut self, mut op: impl FnMut(&mut Editor)) {
        if self.extras.is_empty() {
            op(self);
            return;
        }
        let steps = self.undo_stack.len();
        for _ in 0..=self.extras.len() {
            op(self);
            // Next: the main cursor goes to the back of the line, the
            // first of the others steps up. (Meanwhile the others follow
            // the edits, like extras always do.) Once around, everything
            // is back in its place.
            self.extras.push((self.cursor, self.anchor));
            (self.cursor, self.anchor) = self.extras.remove(0);
        }
        // What each turn recorded as a step of its own is one step.
        if self.undo_stack.len() > steps + 1 {
            let rest: Vec<UndoStep> = self.undo_stack.drain(steps + 1..).collect();
            let first = &mut self.undo_stack[steps];
            first.label = None;
            first
                .edits
                .extend(rest.into_iter().flat_map(|step| step.edits));
        }
        self.merge_cursors();
    }

    /// Add a cursor (with its selection anchor); it becomes the main one.
    pub fn add_cursor(&mut self, cursor: Cursor, anchor: Cursor) {
        self.extras.push((self.cursor, self.anchor));
        (self.cursor, self.anchor) = (self.clamp_cursor(cursor), self.clamp_cursor(anchor));
        self.merge_cursors();
    }

    /// Back to one cursor: the main one.
    pub fn clear_extras(&mut self) -> bool {
        let had = !self.extras.is_empty();
        self.extras.clear();
        had
    }

    /// Every cursor with its anchor, the main one first.
    pub fn cursors(&self) -> impl Iterator<Item = (Cursor, Cursor)> + '_ {
        std::iter::once((self.cursor, self.anchor)).chain(self.extras.iter().copied())
    }

    /// Make cursors that coincide, or whose selections overlap, one. The
    /// main cursor stays the main one; the others end up in document order.
    fn merge_cursors(&mut self) {
        if self.extras.is_empty() {
            return;
        }
        // (start, end, cursor is at the end, is the main one)
        let mut all: Vec<(Pos, Pos, bool, bool)> = self
            .cursors()
            .enumerate()
            .map(|(i, (cursor, anchor))| {
                let (c, a) = (Pos::from(cursor), Pos::from(anchor));
                (c.min(a), c.max(a), c >= a, i == 0)
            })
            .collect();
        all.sort_by_key(|sel| (sel.0, sel.1));
        let mut merged: Vec<(Pos, Pos, bool, bool)> = Vec::new();
        for sel in all {
            match merged.last_mut() {
                // Overlapping, or a bare cursor on the other's edge.
                Some(last)
                    if sel.0 < last.1 || sel.0 == last.0 || (sel.0 == last.1 && sel.0 == sel.1) =>
                {
                    last.1 = last.1.max(sel.1);
                    last.3 |= sel.3;
                }
                _ => merged.push(sel),
            }
        }
        let cursor = |pos: Pos| Cursor::new(pos.line, pos.index);
        self.extras.clear();
        for (start, end, forward, main) in merged {
            let pair = if forward {
                (cursor(end), cursor(start))
            } else {
                (cursor(start), cursor(end))
            };
            if main {
                (self.cursor, self.anchor) = pair;
            } else {
                self.extras.push(pair);
            }
        }
    }

    /// The selected text of every cursor that has a selection, in document
    /// order, one per line — what Copy puts on the clipboard when there
    /// are several cursors.
    pub fn selected_texts(&mut self) -> Option<String> {
        let mut texts: Vec<(Pos, String)> = Vec::new();
        for _ in 0..=self.extras.len() {
            if let Some(text) = self.selected_text() {
                texts.push((Pos::from(self.cursor.min(self.anchor)), text));
            }
            self.extras.push((self.cursor, self.anchor));
            (self.cursor, self.anchor) = self.extras.remove(0);
        }
        texts.sort_by_key(|(pos, _)| *pos);
        let texts: Vec<String> = texts.into_iter().map(|(_, text)| text).collect();
        (!texts.is_empty()).then(|| texts.join("\n"))
    }

    /// Ctrl+D. With a bare cursor: select the word it is on. With a
    /// selection (within one line): also select the next place the same
    /// text occurs, searching on from the main selection and around the
    /// end of the document; that one becomes the main selection. Returns
    /// false if there was nothing (more) to select.
    pub fn select_next_occurrence(&mut self) -> bool {
        let (start, end) = (self.cursor.min(self.anchor), self.cursor.max(self.anchor));
        if !self.has_selection() {
            let line = &self.lines[start.line];
            let index = start.index.min(line.len());
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            let before: usize = line[..index]
                .chars()
                .rev()
                .take_while(|c| is_word(*c))
                .map(char::len_utf8)
                .sum();
            let after: usize = line[index..]
                .chars()
                .take_while(|c| is_word(*c))
                .map(char::len_utf8)
                .sum();
            self.anchor = Cursor::new(start.line, index - before);
            self.cursor = Cursor::new(start.line, index + after);
            return before + after > 0;
        }
        if start.line != end.line {
            return false;
        }
        let Some(needle) = self.selected_text() else {
            return false;
        };
        let taken: Vec<Pos> = self
            .cursors()
            .map(|(cursor, anchor)| Pos::from(cursor.min(anchor)))
            .collect();
        // Line by line from the selection's end, around, and back to the
        // part of its own line before it.
        let n = self.lines.len();
        for step in 0..=n {
            let row = (end.line + step) % n;
            let line = &self.lines[row];
            let (from, until) = match step {
                0 => (end.index.min(line.len()), line.len()),
                step if step == n => (0, start.index.min(line.len())),
                _ => (0, line.len()),
            };
            let mut at = from;
            while let Some(found) = line.get(at..until).and_then(|rest| rest.find(&needle)) {
                let index = at + found;
                if !taken.contains(&Pos::new(row, index)) {
                    self.add_cursor(
                        Cursor::new(row, index + needle.len()),
                        Cursor::new(row, index),
                    );
                    return true;
                }
                at = index + needle.len();
            }
        }
        false
    }

    /// Paste with several cursors: text with as many lines as there are
    /// cursors gives each cursor its line (in document order — what
    /// copying from the same cursors produced); any other text is pasted
    /// whole at every cursor.
    pub fn paste_each(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
        if self.extras.is_empty() || lines.len() != self.extras.len() + 1 {
            self.for_each_cursor(|editor| editor.paste(&text));
            return;
        }
        // Which line each cursor gets: its rank in document order.
        let mut order: Vec<(Pos, usize)> = self
            .cursors()
            .enumerate()
            .map(|(turn, (cursor, anchor))| (Pos::from(cursor.min(anchor)), turn))
            .collect();
        order.sort();
        let mut line_of = vec![0; order.len()];
        for (rank, (_, turn)) in order.into_iter().enumerate() {
            line_of[turn] = rank;
        }
        let mut turn = 0;
        self.for_each_cursor(|editor| {
            editor.paste(lines[line_of[turn]]);
            turn += 1;
        });
    }

    // --- the edit primitive ---------------------------------------------------

    /// `cursor`, moved onto the nearest position that exists in the text.
    pub fn clamp_cursor(&self, cursor: Cursor) -> Cursor {
        let pos = self.clamp(cursor.into());
        let mut index = pos.index;
        while !self.lines[pos.line].is_char_boundary(index) {
            index -= 1;
        }
        Cursor::new(pos.line, index)
    }

    /// `pos` with its index clamped to its line's length. Positions come
    /// from cursors, which can be stale (after a line move, an undo, or a
    /// motion that landed past the end); a stale one must not panic.
    fn clamp(&self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len() - 1);
        Pos::new(line, pos.index.min(self.lines[line].len()))
    }

    /// The text between two positions (lines joined with `\n`).
    fn text_between(&self, start: Pos, end: Pos) -> String {
        if start.line == end.line {
            return self.lines[start.line][start.index..end.index].to_string();
        }
        let mut out = String::from(&self.lines[start.line][start.index..]);
        for line in &self.lines[start.line + 1..end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[end.line][..end.index]);
        out
    }

    /// Replace the text between `a` and `b` (in either order) with `text`,
    /// which may contain line breaks. This is the only place the document's
    /// lines are modified. Returns the `Edit` describing the change, or
    /// `None` if it changes nothing. Does not touch the cursor or the undo
    /// history — see `splice`.
    fn apply(&mut self, a: Pos, b: Pos, text: &str) -> Option<Edit> {
        if self.read_only {
            return None;
        }
        let (a, b) = (self.clamp(a), self.clamp(b));
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let removed = self.text_between(start, end);
        if removed == text {
            return None;
        }

        // Describe the change for whoever mirrors the text, while the old
        // lines are still there to measure.
        let utf16 = |pos: Pos| self.lines[pos.line][..pos.index].encode_utf16().count();
        let change = Change {
            start,
            old_end: end,
            new_end: start, // filled in below
            start_byte: self.lines[..start.line]
                .iter()
                .map(|line| line.len() + 1)
                .sum::<usize>()
                + start.index,
            removed_bytes: removed.len(),
            start_utf16: utf16(start),
            old_end_utf16: utf16(end),
            inserted: String::new(),
        };

        let new_end = if start.line == end.line && !text.contains('\n') {
            // Within one line: edit it in place.
            self.lines[start.line].replace_range(start.index..end.index, text);
            Pos::new(start.line, start.index + text.len())
        } else {
            // Rebuild the affected lines: what precedes the range on its
            // first line, the new text, and what follows on its last line.
            let suffix = self.lines[end.line][end.index..].to_string();
            let mut new_lines: Vec<String> = text.split('\n').map(String::from).collect();
            new_lines[0].insert_str(0, &self.lines[start.line][..start.index]);
            let last = new_lines.len() - 1;
            let new_end = Pos::new(start.line + last, new_lines[last].len());
            new_lines[last].push_str(&suffix);
            self.lines.splice(start.line..=end.line, new_lines);
            new_end
        };
        self.dirty = true;
        self.revision += 1;
        // The other cursors stay with their text.
        let follow = |cursor: Cursor| {
            let pos = Pos::from(cursor);
            let pos = if pos <= start {
                pos
            } else if pos < end {
                new_end
            } else if pos.line == end.line {
                Pos::new(new_end.line, new_end.index + (pos.index - end.index))
            } else {
                Pos::new(pos.line + new_end.line - end.line, pos.index)
            };
            Cursor::new(pos.line, pos.index)
        };
        for (cursor, anchor) in &mut self.extras {
            (*cursor, *anchor) = (follow(*cursor), follow(*anchor));
        }
        if text.len() > CHANGE_LOG_MAX_INSERT {
            self.changes.clear();
        } else {
            if self.changes.len() >= CHANGE_LOG_LIMIT {
                self.changes.clear();
            }
            self.changes.push(Change {
                new_end,
                inserted: text.to_string(),
                ..change
            });
        }
        Some(Edit {
            start,
            old_end: end,
            new_end,
            removed,
            inserted: text.to_string(),
        })
    }

    /// Replace the text between `a` and `b` with `text` as part of the
    /// current undo step (callers start one with `push_undo` first).
    /// Returns the position just after the inserted text. The cursor is
    /// left for the caller to place.
    fn splice(&mut self, a: Pos, b: Pos, text: &str) -> Pos {
        let Some(edit) = self.apply(a, b, text) else {
            // Nothing changed: the "end of the inserted text" is the end
            // of the (identical) range.
            let (a, b) = (self.clamp(a), self.clamp(b));
            return a.max(b);
        };
        let new_end = edit.new_end;
        if let Some(step) = self.undo_stack.last_mut() {
            step.edits.push(edit);
        }
        new_end
    }

    /// Insert a string at the cursor, replacing an active selection first
    /// (VSCode behavior: typing over a selection replaces it).
    pub fn insert_text(&mut self, text: &str) {
        // Snapshot before mutating. Consecutive printable inserts coalesce
        // into one undo step — but replacing a selection is always its own
        // step, so undo brings the replaced text back.
        if self.has_selection() {
            self.push_undo(None);
            self.delete_selection();
        } else {
            self.push_undo(Some("insert"));
        }

        let at = Pos::from(self.cursor);
        let end = self.splice(at, at, text);
        self.cursor = Cursor::new(end.line, end.index);
        // Collapse the anchor to the cursor: typing always leaves a collapsed
        // caret afterwards (VSCode behavior).
        self.anchor = self.cursor;
    }

    // --- snippets ------------------------------------------------------------

    /// Insert the snippet `body` (see `snippet`) in place of the text
    /// from byte `from` of the cursor's line up to the cursor, as one undo
    /// step, and go to its first stop. Tab then moves on from stop to stop
    /// (`snippet_step`) until the last, where the cursor is left.
    pub fn insert_snippet(&mut self, from: usize, body: &str) {
        if self.read_only {
            return;
        }
        self.clear_extras();
        let line = self.cursor.line;
        let text = &self.lines[line];
        let indent: String = text
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let snippet = crate::snippet::parse(body, &indent, &self.indent_unit());
        let start = Pos::new(line, from.min(self.cursor.index));
        self.push_undo(None);
        self.splice(start, Pos::from(self.cursor), &snippet.text);
        // Where an offset into the snippet's text is in the document.
        let at = |offset: usize| {
            let before = &snippet.text[..offset];
            match before.rfind('\n') {
                Some(line_start) => Pos::new(
                    start.line + before.matches('\n').count(),
                    offset - line_start - 1,
                ),
                None => Pos::new(start.line, start.index + offset),
            }
        };
        self.snippet = Some(SnippetSession {
            stops: snippet
                .stops
                .iter()
                .map(|stop| (at(stop.start), at(stop.end)))
                .collect(),
            next: 0,
            revision: self.revision,
        });
        self.snippet_step(true);
    }

    /// Is a snippet being filled in?
    pub fn in_snippet(&self) -> bool {
        self.snippet.is_some()
    }

    /// Stop filling in the snippet: Tab is Tab again. True if there was one.
    pub fn end_snippet(&mut self) -> bool {
        self.snippet.take().is_some()
    }

    /// Go to the snippet's next stop — or, with `forward` false, back to
    /// the one before — and select what is there. Reaching the last stop
    /// ends the snippet. False (and the snippet is over) if there is none,
    /// or the cursor has left it.
    pub fn snippet_step(&mut self, forward: bool) -> bool {
        let Some(mut session) = self.snippet.take() else {
            return false;
        };
        // The stops as they are in the text now.
        let Some(changes) = self.changes_since(session.revision) else {
            return false;
        };
        // (A stop grows with what is typed at its end: its end moves
        // with text inserted there, where a position otherwise stays.)
        let grow = |end: Pos, change: &Change| {
            if end == change.start {
                change.new_end
            } else {
                map_pos(end, change)
            }
        };
        for (start, end) in &mut session.stops {
            *start = changes.iter().fold(*start, map_pos);
            *end = changes.iter().fold(*end, grow).max(*start);
        }
        session.revision = self.revision;
        // (The first step is taken from where the snippet was inserted.)
        let first = session.stops.iter().map(|stop| stop.0).min();
        let last = session.stops.iter().map(|stop| stop.1).max();
        let cursor = Pos::from(self.cursor);
        let inside =
            first.is_some_and(|first| cursor >= first) && last.is_some_and(|last| cursor <= last);
        if !inside && session.next > 0 {
            return false;
        }
        let target = if forward {
            session.next
        } else {
            // `next - 1` is the stop the cursor is at.
            match session.next.checked_sub(2) {
                Some(target) => target,
                None => {
                    self.snippet = Some(session);
                    return true; // at the first stop already
                }
            }
        };
        let Some(&(start, end)) = session.stops.get(target) else {
            return false;
        };
        self.clear_extras();
        self.anchor = self.clamp_cursor(Cursor::new(start.line, start.index));
        self.cursor = self.clamp_cursor(Cursor::new(end.line, end.index));
        session.next = target + 1;
        if session.next < session.stops.len() {
            self.snippet = Some(session);
        }
        true
    }

    // --- auto-closing pairs --------------------------------------------------

    /// The closing character typed text auto-inserts for `open`, if any.
    /// Single quotes are left alone in Rust files, where `'` mostly starts
    /// a lifetime (`&'a str`) rather than a character literal.
    fn closer_for(&self, open: char) -> Option<char> {
        match open {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '"' => Some('"'),
            '`' => Some('`'),
            '\'' if !self.source.as_deref().is_some_and(|s| s.ends_with(".rs")) => Some('\''),
            _ => None,
        }
    }

    /// The characters just before and just after the cursor on its line.
    fn chars_around_cursor(&self) -> (Option<char>, Option<char>) {
        let line = &self.lines[self.cursor.line];
        let idx = self.cursor.index.min(line.len());
        (line[..idx].chars().next_back(), line[idx..].chars().next())
    }

    /// Text typed on the keyboard (as opposed to pasted). Like
    /// `insert_text`, plus the bracket and quote helpers:
    ///
    /// - typing an opener (`(`, `[`, `{`, `"`, `` ` ``, `'`) with a selection
    ///   wraps the selection in the pair;
    /// - typing an opener otherwise also inserts its closer, cursor between
    ///   — when what follows is whitespace, a closer or the end of the line
    ///   (and, for quotes, what precedes isn't a word character, so
    ///   apostrophes in prose stay single);
    /// - typing a closer that is already right after the cursor steps over
    ///   it instead of doubling it.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            self.insert_text(text);
            return;
        };
        let closer = self.closer_for(typed);

        if self.has_selection() {
            match closer {
                Some(close) => self.surround_selection(typed, close),
                None => self.insert_text(text),
            }
            return;
        }

        let (before, after) = self.chars_around_cursor();
        let is_closer = matches!(typed, ')' | ']' | '}' | '"' | '`' | '\'');
        if is_closer && after == Some(typed) {
            // Step over the existing closer.
            self.cursor.index += typed.len_utf8();
            self.anchor = self.cursor;
            return;
        }

        let Some(close) = closer else {
            self.insert_text(text);
            return;
        };
        let room_after = after.is_none_or(|c| c.is_whitespace() || ")]}>,;:.".contains(c));
        let is_quote = typed == close;
        let word_before = before.is_some_and(|c| c.is_alphanumeric() || c == '_');
        if !room_after || (is_quote && (word_before || before == Some(typed))) {
            self.insert_text(text);
            return;
        }
        // Insert the pair and put the cursor between the two.
        let mut pair = String::from(typed);
        pair.push(close);
        self.insert_text(&pair);
        self.cursor.index -= close.len_utf8();
        self.anchor = self.cursor;
    }

    /// Wrap the selection in `open` … `close`, keeping the same text
    /// selected. One undo step.
    fn surround_selection(&mut self, open: char, close: char) {
        self.push_undo(None);
        let forward = self.anchor < self.cursor;
        let (mut start, mut end) = if forward {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        };
        start.index = start.index.min(self.lines[start.line].len());
        end.index = end.index.min(self.lines[end.line].len());
        // Closer first, so inserting the opener can't shift its position
        // before it is used.
        self.splice(end.into(), end.into(), close.encode_utf8(&mut [0; 4]));
        self.splice(start.into(), start.into(), open.encode_utf8(&mut [0; 4]));
        start.index += open.len_utf8();
        if end.line == start.line {
            end.index += open.len_utf8();
        }
        let (start, end) = (
            Cursor::new(start.line, start.index),
            Cursor::new(end.line, end.index),
        );
        (self.anchor, self.cursor) = if forward { (start, end) } else { (end, start) };
    }

    /// Insert a newline at the cursor, splitting the current line.
    pub fn insert_newline(&mut self) {
        // Replacing a selection is its own undo step (see `insert_text`).
        if self.has_selection() {
            self.push_undo(None);
            self.delete_selection();
        } else {
            self.push_undo(Some("newline"));
        }

        let unit = self.indent_unit();
        let idx = self.cursor.index.min(self.lines[self.cursor.line].len());
        let line = &self.lines[self.cursor.line];
        let before = line[..idx].to_string();
        let after = line[idx..].to_string();

        // Auto-indent: the new line inherits the current line's leading
        // whitespace (only the part left of the cursor), plus one level
        // after an opening bracket.
        let ws_len = before.len() - before.trim_start_matches([' ', '\t']).len();
        let base = before[..ws_len].to_string();
        let opener = before.trim_end().chars().last();
        let closer = match opener {
            Some('{') => Some('}'),
            Some('(') => Some(')'),
            Some('[') => Some(']'),
            _ => None,
        };
        let mut indent = base.clone();
        if closer.is_some() {
            indent.push_str(&unit);
        }
        // Enter between a bracket pair (`{|}`) opens an indented line and
        // pushes the closer onto its own line at the original indent.
        let between_pair = closer.is_some() && after.trim_start().chars().next() == closer;

        let at = Pos::new(self.cursor.line, idx);
        if between_pair {
            // Replace the whitespace before the closer too, so it ends up
            // exactly at the original indent.
            let skipped = after.len() - after.trim_start().len();
            let closer_at = Pos::new(at.line, idx + skipped);
            self.splice(at, closer_at, &format!("\n{indent}\n{base}"));
        } else {
            self.splice(at, at, &format!("\n{indent}"));
        }
        self.cursor = Cursor::new(at.line + 1, indent.len());
        // Collapse the anchor to the cursor.
        self.anchor = self.cursor;
    }

    /// Delete the character before the cursor (backspace). If there's a
    /// selection, delete the selection instead — the anchor must NOT be
    /// collapsed first, or the selection would vanish un-deleted.
    pub fn backspace(&mut self) {
        if self.has_selection() {
            self.push_undo(None);
            self.delete_selection();
            return;
        }
        // No selection: collapse the anchor to the cursor.
        self.anchor = self.cursor;

        self.push_undo(Some("backspace"));

        // Between an empty pair — `(|)`, `"|"` — remove both halves.
        if let (Some(before), Some(after)) = self.chars_around_cursor()
            && self.closer_for(before) == Some(after)
        {
            let (line, idx) = (self.cursor.line, self.cursor.index);
            let start = Pos::new(line, idx - before.len_utf8());
            self.splice(start, Pos::new(line, idx + after.len_utf8()), "");
            self.cursor = Cursor::new(start.line, start.index);
            self.anchor = self.cursor;
            return;
        }

        if self.cursor.index > 0 {
            // Delete the previous character.
            let (line, idx) = (self.cursor.line, self.cursor.index);
            let idx = idx.min(self.lines[line].len());
            // Find the previous character boundary.
            let prev = self.lines[line][..idx]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i);
            self.splice(Pos::new(line, prev), Pos::new(line, idx), "");
            self.cursor = Cursor::new(line, prev);
            // The anchor must follow the cursor: otherwise the deleted
            // character leaves a phantom (reversed) 1-char selection.
            self.anchor = self.cursor;
        } else if self.cursor.line > 0 {
            // Join with the previous line: remove the line break.
            let line = self.cursor.line;
            let join_at = Pos::new(line - 1, self.lines[line - 1].len());
            self.splice(join_at, Pos::new(line, 0), "");
            self.cursor = Cursor::new(join_at.line, join_at.index);
            // Anchor follows the cursor across the join.
            self.anchor = self.cursor;
        }
        // (At the very start of the document nothing is deleted; the empty
        // undo step is discarded.)
    }

    /// Delete the character after the cursor (forward delete). If there's a
    /// selection, delete the selection instead.
    pub fn delete_forward(&mut self) {
        if self.has_selection() {
            self.push_undo(None);
            self.delete_selection();
            return;
        }

        self.push_undo(Some("delete"));

        let line = self.cursor.line;
        let len = self.lines[line].len();
        let idx = self.cursor.index.min(len);
        if idx < len {
            // Delete the character at the cursor.
            let next = idx
                + self.lines[line][idx..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
            self.splice(Pos::new(line, idx), Pos::new(line, next), "");
        } else if line < self.lines.len() - 1 {
            // Join with the next line: remove the line break.
            self.splice(Pos::new(line, idx), Pos::new(line + 1, 0), "");
        }
        // (At the very end of the document nothing is deleted; the empty
        // undo step is discarded.)
    }

    /// Delete an arbitrary region (used by e.g. Ctrl+Backspace: delete the
    /// word left of the cursor). Collapses the selection to `start`.
    pub fn delete_between(&mut self, from: Cursor, to: Cursor) {
        self.push_undo(None);
        self.delete_selection_between(from, to);
    }

    /// Select the whole document (Ctrl+A).
    pub fn select_all(&mut self) {
        self.extras.clear();
        let last = self.lines.len() - 1;
        self.anchor = Cursor::new(0, 0);
        self.cursor = Cursor::new(last, self.lines[last].len());
    }

    /// Move the current line up (-1) or down (+1), like VSCode's Alt+Up/Down.
    /// Returns false when the line cannot move. The cursor follows the line
    /// (column preserved, clamped to the new line length); an anchor on the
    /// moved line follows too, and an anchor elsewhere shifts when the move
    /// crosses over it (so a selection keeps pointing at the same text).
    pub fn move_line(&mut self, delta: i32) -> bool {
        let old = self.cursor.line;
        let target = old as i64 + i64::from(delta);
        if target < 0 || target >= self.lines.len() as i64 {
            return false;
        }
        self.push_undo(Some("move_line"));
        // Rewrite the block of lines between the old and the new place with
        // the moved line rotated to its other end.
        let (lo, hi) = (old.min(target as usize), old.max(target as usize));
        let mut block: Vec<String> = self.lines[lo..=hi].to_vec();
        if (target as usize) < old {
            block.rotate_right(1);
        } else {
            block.rotate_left(1);
        }
        let block_end = Pos::new(hi, self.lines[hi].len());
        self.splice(Pos::new(lo, 0), block_end, &block.join("\n"));
        self.cursor.line = target as usize;
        self.cursor.index = self.cursor.index.min(self.lines[target as usize].len());

        // Keep the anchor pointing at the same text:
        // - on the moved line: follow it (and clamp the column),
        // - between old and target: shift by one in the direction of the move.
        let a = self.anchor.line;
        if a == old {
            self.anchor.line = target as usize;
            self.anchor.index = self.anchor.index.min(self.lines[target as usize].len());
        } else if delta > 0 && old < a && a <= target as usize {
            self.anchor.line = a - 1;
        } else if delta < 0 && target as usize <= a && a < old {
            self.anchor.line = a + 1;
        }
        true
    }

    /// Check if there's an active selection. Compares only line/index, ignoring
    /// affinity: cosmic-text's `cursor_motion` can return cursors with
    /// `Affinity::After` at glyph boundaries, and a cursor at (L, I, After) is
    /// visually identical to (L, I, Before) — they shouldn't count as a selection.
    pub fn has_selection(&self) -> bool {
        self.cursor.line != self.anchor.line || self.cursor.index != self.anchor.index
    }

    // --- replace -------------------------------------------------------------

    /// Replace the byte range `start..end` of `line` with `text` (which must
    /// not contain a newline). One undo step; the cursor ends up collapsed
    /// right after the replacement.
    pub fn replace_range(&mut self, line: usize, start: usize, end: usize, text: &str) {
        self.replace_all(&[(line, start, end)], text);
    }

    /// Replace every `(line, start, end)` range with `text` as a single undo
    /// step. Ranges must be in document order and non-overlapping (what
    /// `find::find_matches` produces). The cursor ends up collapsed after the
    /// last replacement. Returns the number of replacements made.
    pub fn replace_all(&mut self, ranges: &[(usize, usize, usize)], text: &str) -> usize {
        let Some(&(last_line, last_start, _)) = ranges.last() else {
            return 0;
        };
        self.push_undo(None);
        // Where the last range starts once the earlier replacements on its
        // line have shifted it.
        let mut shifted_start = last_start as isize;
        for &(line, start, end) in &ranges[..ranges.len() - 1] {
            if line == last_line {
                shifted_start += text.len() as isize - (end - start) as isize;
            }
        }
        // Back to front, so earlier ranges keep their offsets.
        for &(line, start, end) in ranges.iter().rev() {
            self.splice(Pos::new(line, start), Pos::new(line, end), text);
        }
        self.cursor = Cursor::new(last_line, shifted_start as usize + text.len());
        self.anchor = self.cursor;
        ranges.len()
    }

    /// Replace each `(start, end)` range with its text, as a single undo
    /// step. The ranges are positions in the text as it is now, in any
    /// order, and must not overlap. Where several start at the same place
    /// (two insertions, say), their texts come in the order of the list,
    /// as a language server means them. A text's line breaks may be of
    /// any kind. The cursor stays with the text it is in. Returns the
    /// number of ranges.
    pub fn apply_edits(&mut self, edits: &[(Pos, Pos, String)]) -> usize {
        if edits.is_empty() {
            return 0;
        }
        let mut sorted: Vec<&(Pos, Pos, String)> = edits.iter().collect();
        // (The sort keeps the order of those with the same start.)
        sorted.sort_by_key(|(start, _, _)| *start);
        // Those with the same start become one: made one after the other,
        // each would be put before the text of the one made before it.
        let mut order: Vec<(Pos, Pos, String)> = Vec::new();
        for (start, end, text) in sorted {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            match order.last_mut() {
                Some(last) if last.0 == *start => {
                    last.1 = last.1.max(*end);
                    last.2.push_str(&text);
                }
                _ => order.push((*start, *end, text)),
            }
        }
        self.push_undo(None);
        // The cursor follows the edits the way extra cursors do.
        self.extras = vec![(self.cursor, self.anchor)];
        // Back to front, so earlier ranges keep their positions.
        for (start, end, text) in order.iter().rev() {
            self.splice(*start, *end, text);
        }
        if let Some(cursor) = self.extras.pop() {
            (self.cursor, self.anchor) = cursor;
        }
        edits.len()
    }

    // --- indentation ---------------------------------------------------------

    /// One indentation level for this document: a tab if the file already
    /// indents with tabs, otherwise as many spaces as the indent width.
    pub fn indent_unit(&self) -> String {
        if self.lines.iter().take(500).any(|l| l.starts_with('\t')) {
            "\t".to_string()
        } else {
            " ".repeat(indent_width())
        }
    }

    /// The lines an indent/outdent applies to: every line the selection
    /// touches — except a last line where the selection ends at column 0
    /// (nothing on it is actually selected, VSCode-style).
    fn selected_line_range(&self) -> std::ops::RangeInclusive<usize> {
        let (start, end) = if self.anchor < self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        };
        let last = if end.line > start.line && end.index == 0 {
            end.line - 1
        } else {
            end.line
        };
        start.line..=last
    }

    /// Comment out the lines the selection touches (or the cursor's
    /// line) — or, if all of them are comments already, make them code
    /// again. `open` starts a comment; `close` ends one, in languages
    /// where a comment has to end (empty otherwise). Blank lines among
    /// others are left alone. One undo step.
    pub fn toggle_comment(&mut self, open: &str, close: &str) {
        let range = self.selected_line_range();
        let mut rows: Vec<usize> = range
            .clone()
            .filter(|i| !self.lines[*i].trim().is_empty())
            .collect();
        if rows.is_empty() {
            rows.push(*range.start());
        }
        // (Spaces and tabs only: the least indentation, counted in bytes,
        // is then a place between two characters in every line. Counting
        // a wider space of another line, it was not.)
        let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
        let is_comment = |line: &str| {
            let text = line.trim_end().trim_start_matches([' ', '\t']);
            text.len() >= open.len() + close.len()
                && text.starts_with(open)
                && text.ends_with(close)
        };
        let uncomment = rows.iter().all(|i| is_comment(&self.lines[*i]));
        // Comment marks line up at the least indented line.
        let column = rows
            .iter()
            .map(|i| indent(&self.lines[*i]))
            .min()
            .unwrap_or(0);

        self.push_undo(None);
        // The cursor follows the edits the way extra cursors do.
        self.extras = vec![(self.cursor, self.anchor)];
        for &i in &rows {
            let line = self.lines[i].clone();
            let end = line.trim_end().len();
            if uncomment {
                // The marks go, with the space that set them off.
                if !close.is_empty() {
                    let mut from = end - close.len();
                    if line[..from].ends_with(' ') {
                        from -= 1;
                    }
                    self.splice(Pos::new(i, from), Pos::new(i, end), "");
                }
                let from = indent(&line);
                let mut to = from + open.len();
                if line[to..].starts_with(' ') {
                    to += 1;
                }
                self.splice(Pos::new(i, from), Pos::new(i, to), "");
            } else {
                let at = Pos::new(i, column.min(indent(&line)));
                if !close.is_empty() {
                    // (After the opening mark, also in a line of spaces.)
                    let end = end.max(at.index);
                    self.splice(Pos::new(i, end), Pos::new(i, end), &format!(" {close}"));
                }
                self.splice(at, at, &format!("{open} "));
            }
        }
        if let Some(cursor) = self.extras.pop() {
            (self.cursor, self.anchor) = cursor;
        }
    }

    /// Tab. With a multi-line selection, indent every selected line one
    /// level. Otherwise insert whitespace up to the next indent stop
    /// (replacing a single-line selection, like typing would).
    pub fn indent(&mut self) {
        let unit = self.indent_unit();
        if self.cursor.line == self.anchor.line {
            if unit == "\t" {
                self.insert_text("\t");
            } else {
                // Column of the insertion point, in characters.
                let at = self.cursor.index.min(self.anchor.index);
                let line = &self.lines[self.cursor.line];
                let col = line[..at.min(line.len())].chars().count();
                let n = indent_width() - col % indent_width();
                self.insert_text(&" ".repeat(n));
            }
            return;
        }
        self.push_undo(None);
        for i in self.selected_line_range() {
            if self.lines[i].is_empty() {
                continue; // don't create trailing whitespace on blank lines
            }
            self.splice(Pos::new(i, 0), Pos::new(i, 0), &unit);
            if self.cursor.line == i {
                self.cursor.index += unit.len();
            }
            if self.anchor.line == i {
                self.anchor.index += unit.len();
            }
        }
    }

    /// Shift+Tab: remove one indentation level (a tab, or up to
    /// that many leading spaces) from every line the selection touches,
    /// or from the cursor's line. Returns false if nothing changed.
    pub fn outdent(&mut self) -> bool {
        let range = self.selected_line_range();
        let removal = |line: &str| -> usize {
            if line.starts_with('\t') {
                1
            } else {
                line.bytes()
                    .take(indent_width())
                    .take_while(|b| *b == b' ')
                    .count()
            }
        };
        if range.clone().all(|i| removal(&self.lines[i]) == 0) {
            return false;
        }
        self.push_undo(None);
        for i in range {
            let n = removal(&self.lines[i]);
            self.splice(Pos::new(i, 0), Pos::new(i, n), "");
            if self.cursor.line == i {
                self.cursor.index = self.cursor.index.saturating_sub(n);
            }
            if self.anchor.line == i {
                self.anchor.index = self.anchor.index.saturating_sub(n);
            }
        }
        true
    }

    /// Replace the selection with `text`, as one undoable step, and select
    /// what replaced it (other cursors are dropped). Does nothing, and
    /// returns false, when nothing is selected or the text is the same.
    pub fn replace_selection(&mut self, text: &str) -> bool {
        if !self.has_selection() || self.selected_text().as_deref() == Some(text) {
            return false;
        }
        let (a, b) = (
            self.clamp(Pos::from(self.anchor)),
            self.clamp(Pos::from(self.cursor)),
        );
        let (start, end) = (a.min(b), a.max(b));
        self.extras.clear();
        self.push_undo(None);
        let new_end = self.splice(start, end, text);
        self.anchor = Cursor::new(start.line, start.index);
        self.cursor = Cursor::new(new_end.line, new_end.index);
        true
    }

    /// The selected text (lines joined with `\n`), or `None` when the
    /// selection is empty. This is what Copy puts on the clipboard.
    pub fn selected_text(&self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        let (start, end) = if self.anchor < self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        };
        // Clamp like `delete_selection_between`: a stale cursor must not panic.
        let si = start.index.min(self.lines[start.line].len());
        let ei = end.index.min(self.lines[end.line].len());
        if start.line == end.line {
            return Some(self.lines[start.line][si..ei].to_string());
        }
        let mut out = String::from(&self.lines[start.line][si..]);
        for line in &self.lines[start.line + 1..end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[end.line][..ei]);
        Some(out)
    }

    /// Cut: remove the selection and return its text (one undo step).
    /// Returns `None` — and changes nothing — when there is no selection.
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        self.push_undo(None);
        self.delete_selection();
        Some(text)
    }

    /// Paste: insert possibly multi-line text at the cursor, replacing any
    /// selection, as a single undo step. Line endings are normalized
    /// (`\r\n` and lone `\r` become line breaks).
    pub fn paste(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.push_undo(None);
        self.delete_selection();

        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let at = Pos::from(self.cursor);
        let end = self.splice(at, at, &text);
        self.cursor = Cursor::new(end.line, end.index);
        self.anchor = self.cursor;
    }

    /// Delete the selected region (if any). The selection is defined between
    /// `anchor` and `cursor`, in either order. Callers that already snapshotted
    /// (every public mutator does) rely on this NOT pushing its own undo entry.
    fn delete_selection(&mut self) {
        if !self.has_selection() {
            return;
        }
        let (start, end) = if self.anchor < self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        };
        self.delete_selection_between(start, end);
    }

    /// Delete an explicit region, collapsing the selection to its start.
    fn delete_selection_between(&mut self, a: Cursor, b: Cursor) {
        // `splice` clamps stale positions and orders the two ends.
        let (a, b) = (self.clamp(a.into()), self.clamp(b.into()));
        let start = a.min(b);
        self.splice(a, b, "");
        self.cursor = Cursor::new(start.line, start.index);
        self.anchor = self.cursor;
    }

    /// Move the cursor to a specific position. If `extend` is true, keep the
    /// anchor (extending the selection); otherwise, collapse the selection.
    pub fn set_cursor(&mut self, line: usize, index: usize, extend: bool) {
        self.cursor = Cursor::new(line, index);
        if !extend {
            self.anchor = self.cursor;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_tracking_and_labels() {
        let mut ed = Editor::new_empty();
        assert!(!ed.dirty);
        assert_eq!(ed.title(), "untitled");
        assert_eq!(ed.label(), "untitled ×");

        ed.insert_text("hello");
        assert!(ed.dirty);
        assert_eq!(ed.label(), "untitled ● ×");
    }

    #[test]
    fn title_comes_from_source_path() {
        let mut ed = Editor::new_empty();
        ed.source = Some("/home/beat/project/src/main.rs".to_string());
        assert_eq!(ed.title(), "main.rs");
    }

    #[test]
    fn insert_and_backspace_roundtrip() {
        let mut ed = Editor::new_empty();
        ed.insert_text("hello");
        assert_eq!(ed.text(), "hello");
        ed.backspace();
        assert_eq!(ed.text(), "hell");
    }

    #[test]
    fn no_op_backspace_does_not_dirty() {
        let mut ed = Editor::new_empty();
        ed.backspace(); // nothing to delete
        assert!(!ed.dirty);
    }

    #[test]
    fn backspace_joins_lines() {
        let mut ed = Editor::new_empty();
        ed.insert_text("ab");
        ed.insert_newline();
        // Cursor is now at start of line 1. Backspace should join with line 0.
        ed.backspace();
        assert_eq!(ed.text(), "ab");
        assert_eq!(ed.cursor, Cursor::new(0, 2));
    }

    #[test]
    fn typing_replaces_selection() {
        let mut ed = Editor::new_empty();
        ed.insert_text("hello world");
        // Select "world" (bytes 6..11).
        ed.anchor = Cursor::new(0, 6);
        ed.cursor = Cursor::new(0, 11);
        ed.insert_text("there");
        assert_eq!(ed.text(), "hello there");
        // The selection collapsed after the replacement.
        assert!(!ed.has_selection());
    }

    #[test]
    fn backspace_deletes_selection_not_one_char() {
        let mut ed = Editor::new_empty();
        ed.insert_text("hello world");
        ed.anchor = Cursor::new(0, 0);
        ed.cursor = Cursor::new(0, 5);
        ed.backspace();
        assert_eq!(ed.text(), " world");
        assert_eq!(ed.cursor, Cursor::new(0, 0));
    }

    #[test]
    fn delete_between_removes_word_range() {
        let mut ed = Editor::new_empty();
        ed.insert_text("hello world");
        ed.cursor = Cursor::new(0, 11);
        ed.delete_between(Cursor::new(0, 6), Cursor::new(0, 11));
        assert_eq!(ed.text(), "hello ");
    }

    #[test]
    fn select_all_covers_document() {
        let mut ed = Editor::new_empty();
        ed.insert_text("one");
        ed.insert_newline();
        ed.insert_text("two");
        ed.select_all();
        assert!(ed.has_selection());
        assert_eq!(ed.anchor, Cursor::new(0, 0));
        assert_eq!(ed.cursor, Cursor::new(1, 3));
    }

    #[test]
    fn move_line_swaps_and_clamps() {
        let mut ed = Editor::new_empty();
        ed.insert_text("a");
        ed.insert_newline();
        ed.insert_text("b");
        // Cursor on "b" (line 1); moving up swaps the lines.
        ed.move_line(-1);
        assert_eq!(ed.text(), "b\na");
        assert_eq!(ed.cursor.line, 0);
        // Moving the first line up again is a no-op.
        assert!(!ed.move_line(-1));
    }

    #[test]
    fn move_line_shifts_anchor_across() {
        // Crossing case: move line 2 up to line 0, crossing over lines 0 and 1.
        let mut ed = Editor::new_empty();
        ed.insert_text("aaa");
        ed.insert_newline();
        ed.insert_text("bbb");
        ed.insert_newline();
        ed.insert_text("ccc");
        ed.anchor = Cursor::new(0, 0); // anchor on "aaa" (line 0)
        ed.cursor = Cursor::new(2, 0); // cursor on "ccc" (line 2)
        // Move line 2 up twice: first to line 1, then to line 0.
        assert!(ed.move_line(-1)); // "ccc" now on line 1; lines ["aaa", "ccc", "bbb"]
        assert!(ed.move_line(-1)); // "ccc" now on line 0; lines ["ccc", "aaa", "bbb"]
        // The anchor (on "aaa") shifted from line 0 to line 1 because the
        // moved line crossed over it.
        assert_eq!(ed.anchor.line, 1);
        assert_eq!(ed.anchor.index, 0);
        assert_eq!(ed.text(), "ccc\naaa\nbbb");
    }

    #[test]
    fn backspace_collapses_selection() {
        // After backspace the anchor must equal the cursor: a left-behind
        // anchor would leave a phantom (reversed) selection that paints
        // bands over unrelated lines.
        let mut ed = Editor::new_empty();
        ed.insert_text("hello");
        ed.backspace();
        assert_eq!(ed.text(), "hell");
        assert_eq!(ed.cursor, ed.anchor);
        assert!(!ed.has_selection());
        // Line-join path too: cursor at the start of a line, backspace
        // joins it with the line above.
        ed.insert_newline(); // "hell\n", cursor (1, 0)
        ed.backspace(); // joins -> "hell", cursor (0, 4)
        assert_eq!(ed.text(), "hell");
        assert!(!ed.has_selection());
    }

    #[test]
    fn delete_clamps_stale_cursor() {
        let mut ed = Editor::new_empty();
        ed.insert_text("abcde");
        // Simulate a stale selection whose end index is past the line end
        // (as can happen after a line move leaves the anchor behind).
        ed.anchor = Cursor::new(0, 0);
        ed.cursor = Cursor::new(0, 6); // one past the 5-char line
        ed.backspace(); // must not panic
        assert_eq!(ed.text(), "");
    }

    #[test]
    fn undo_restores_text_and_cursor() {
        let mut ed = Editor::new_empty();
        ed.insert_text("hello");
        ed.insert_text(" world");
        assert_eq!(ed.text(), "hello world");
        assert!(ed.undo());
        // Consecutive inserts coalesce into one step: undo removes them all.
        assert_eq!(ed.text(), "");
        assert_eq!(ed.cursor, Cursor::new(0, 0));
    }

    #[test]
    fn undo_then_redo_roundtrip() {
        let mut ed = Editor::new_empty();
        ed.insert_text("abc");
        ed.backspace();
        assert_eq!(ed.text(), "ab");
        assert!(ed.undo());
        assert_eq!(ed.text(), "abc");
        assert!(ed.redo());
        assert_eq!(ed.text(), "ab");
    }

    #[test]
    fn distinct_ops_are_separate_undo_steps() {
        let mut ed = Editor::new_empty();
        ed.insert_text("ab");
        ed.insert_newline(); // different label: its own step
        ed.insert_text("cd");
        assert_eq!(ed.text(), "ab\ncd");
        // Undo 1 removes just the "cd" insert (the empty line stays).
        assert!(ed.undo());
        assert_eq!(ed.text(), "ab\n");
        // Undo 2 removes the newline.
        assert!(ed.undo());
        assert_eq!(ed.text(), "ab");
        // Undo 3 removes "ab".
        assert!(ed.undo());
        assert_eq!(ed.text(), "");
        assert!(!ed.undo()); // nothing left
    }

    #[test]
    fn new_change_clears_redo_stack() {
        let mut ed = Editor::new_empty();
        ed.insert_text("ab");
        ed.undo();
        assert!(ed.redo()); // redo stack had one entry
        ed.insert_text("z"); // new change invalidates redo
        assert!(!ed.redo());
    }

    #[test]
    fn undo_of_noop_backspace_is_noop() {
        let mut ed = Editor::new_empty();
        ed.backspace(); // nothing to delete: no undo entry should be pushed
        assert!(!ed.undo());
    }

    #[test]
    fn selected_text_single_and_multi_line() {
        let mut e = Editor::new_empty();
        e.paste("hello world\nsecond line\nthird");
        assert_eq!(e.selected_text(), None);
        e.anchor = Cursor::new(0, 6);
        e.cursor = Cursor::new(0, 11);
        assert_eq!(e.selected_text().as_deref(), Some("world"));
        // Backwards selection across lines.
        e.anchor = Cursor::new(2, 3);
        e.cursor = Cursor::new(0, 6);
        assert_eq!(
            e.selected_text().as_deref(),
            Some("world\nsecond line\nthi")
        );
    }

    #[test]
    fn paste_multiline_splits_and_keeps_tail() {
        let mut e = Editor::new_empty();
        e.paste("abXY");
        e.cursor = Cursor::new(0, 2);
        e.anchor = e.cursor;
        e.paste("1\r\n2\n3");
        assert_eq!(e.lines(), &["ab1", "2", "3XY"]);
        assert_eq!((e.cursor.line, e.cursor.index), (2, 1));
        assert!(!e.has_selection());
        // One undo step restores the pre-paste text.
        assert!(e.undo());
        assert_eq!(e.lines(), &["abXY"]);
    }

    #[test]
    fn paste_replaces_selection() {
        let mut e = Editor::new_empty();
        e.paste("hello world");
        e.anchor = Cursor::new(0, 0);
        e.cursor = Cursor::new(0, 5);
        e.paste("bye");
        assert_eq!(e.lines(), &["bye world"]);
        assert!(e.undo());
        assert_eq!(e.lines(), &["hello world"]);
    }

    #[test]
    fn cut_removes_selection_and_undoes() {
        let mut e = Editor::new_empty();
        e.paste("one\ntwo\nthree");
        assert_eq!(e.cut(), None);
        e.anchor = Cursor::new(0, 1);
        e.cursor = Cursor::new(2, 2);
        assert_eq!(e.cut().as_deref(), Some("ne\ntwo\nth"));
        assert_eq!(e.lines(), &["oree"]);
        assert!(e.undo());
        assert_eq!(e.lines(), &["one", "two", "three"]);
    }

    #[test]
    fn newline_keeps_indentation() {
        let mut e = Editor::new_empty();
        e.paste("    let x = 1;");
        e.insert_newline();
        assert_eq!(e.lines(), &["    let x = 1;", "    "]);
        assert_eq!((e.cursor.line, e.cursor.index), (1, 4));
    }

    #[test]
    fn newline_after_opener_indents_one_level() {
        let mut e = Editor::new_empty();
        e.paste("fn main() {");
        e.insert_newline();
        assert_eq!(e.lines(), &["fn main() {", "    "]);
    }

    #[test]
    fn newline_between_brackets_splits_into_three_lines() {
        let mut e = Editor::new_empty();
        e.paste("    if x {}");
        e.cursor = Cursor::new(0, 10);
        e.anchor = e.cursor;
        e.insert_newline();
        assert_eq!(e.lines(), &["    if x {", "        ", "    }"]);
        assert_eq!((e.cursor.line, e.cursor.index), (1, 8));
    }

    #[test]
    fn newline_inside_leading_whitespace_does_not_double_indent() {
        let mut e = Editor::new_empty();
        e.paste("        foo");
        e.cursor = Cursor::new(0, 4);
        e.anchor = e.cursor;
        e.insert_newline();
        assert_eq!(e.lines(), &["    ", "        foo"]);
    }

    #[test]
    fn tab_inserts_to_next_indent_stop() {
        let mut e = Editor::new_empty();
        e.paste("ab");
        e.indent();
        assert_eq!(e.lines(), &["ab  "]);
        e.indent();
        assert_eq!(e.lines(), &["ab      "]);
    }

    #[test]
    fn tab_uses_tabs_in_tab_indented_files() {
        let mut e = Editor::new_empty();
        e.paste("a\n\tb");
        e.indent();
        assert_eq!(e.lines(), &["a", "\tb\t"]);
    }

    #[test]
    fn indent_and_outdent_selected_lines() {
        let mut e = Editor::new_empty();
        e.paste("one\n\ntwo\nthree");
        // Selection ends at column 0 of "three": that line is left alone.
        e.anchor = Cursor::new(0, 1);
        e.cursor = Cursor::new(3, 0);
        e.indent();
        assert_eq!(e.lines(), &["    one", "", "    two", "three"]);
        assert_eq!((e.anchor.index, e.cursor.index), (5, 0));
        assert!(e.outdent());
        assert_eq!(e.lines(), &["one", "", "two", "three"]);
        assert_eq!(e.anchor.index, 1);
        assert!(!e.outdent());
        // Two undo steps: the outdent, then the indent.
        assert!(e.undo());
        assert_eq!(e.lines(), &["    one", "", "    two", "three"]);
    }

    #[test]
    fn outdent_removes_partial_indent_on_cursor_line() {
        let mut e = Editor::new_empty();
        e.paste("  x");
        assert!(e.outdent());
        assert_eq!(e.lines(), &["x"]);
        assert_eq!(e.cursor.index, 1);
    }

    #[test]
    fn a_files_line_breaks_and_byte_order_mark_are_told() {
        let (format, text) = TextFormat::read("a\r\nb\r\n");
        assert_eq!(
            (format, text.as_ref()),
            (
                TextFormat {
                    crlf: true,
                    bom: false,
                    ..TextFormat::default()
                },
                "a\nb\n"
            )
        );
        let (format, text) = TextFormat::read("\u{feff}a\nb");
        assert_eq!(
            (format, text.as_ref()),
            (
                TextFormat {
                    crlf: false,
                    bom: true,
                    ..TextFormat::default()
                },
                "a\nb"
            )
        );
        // The first line break decides; one line has none.
        assert!(!TextFormat::read("a\nb\r\n").0.crlf);
        assert_eq!(TextFormat::read("one line").0, TextFormat::default());
        // Written back as read.
        for text in [
            "a\r\nb\r\n",
            "\u{feff}a\nb\n",
            "\u{feff}x\r\ny\r\n",
            "a\nb\n",
        ] {
            let (format, held) = TextFormat::read(text);
            assert_eq!(format.write(&held), text);
        }
    }

    #[test]
    fn text_in_other_encodings_is_read_and_written_back_as_it_was() {
        // Windows-1252: "café – 5 €", with its quote marks.
        let cp1252 = b"caf\xe9 \x96 5 \x80 \x93q\x94\r\n";
        let (format, text) = TextFormat::decode(cp1252).unwrap();
        assert_eq!(text, "café – 5 € “q”\n");
        assert_eq!(format.encoding, Encoding::Windows1252);
        assert!(format.crlf);
        assert_eq!(format.bytes(&text).unwrap(), cp1252);
        assert_eq!(format.describe().as_deref(), Some("Windows-1252 · CRLF"));
        assert_eq!(TextFormat::default().describe(), None);
        // Every byte reads, and is written back as it was (the five
        // Windows-1252 leaves undefined too).
        let all: Vec<u8> = (1..=255).collect();
        let (format, text) = TextFormat::decode(&all).unwrap();
        assert_eq!(format.encoding, Encoding::Windows1252);
        assert_eq!(format.encoding.encode(&text).unwrap(), all);
        // UTF-16, both ways round, told by the byte-order mark.
        for (bom, encoding) in [
            ([0xFF, 0xFE], Encoding::Utf16Le),
            ([0xFE, 0xFF], Encoding::Utf16Be),
        ] {
            let mut bytes = bom.to_vec();
            bytes.extend(encoding.encode("Grüezi 👋\r\nx\r\n").unwrap());
            let (format, text) = TextFormat::decode(&bytes).unwrap();
            assert_eq!(text, "Grüezi 👋\nx\n");
            assert_eq!(
                (format.encoding, format.bom, format.crlf),
                (encoding, true, true)
            );
            assert_eq!(format.bytes(&text).unwrap(), bytes);
        }
        // UTF-8, and binary (zero bytes) is not text.
        assert_eq!(
            TextFormat::decode("ä\n".as_bytes()).unwrap().0,
            TextFormat::default()
        );
        assert!(TextFormat::decode(b"a\0b").is_none());
        // What Windows-1252 cannot hold is not written.
        let format = TextFormat::decode(b"\xe9").unwrap().0;
        assert_eq!(format.bytes("日本"), Err('日'));
    }

    /// A file in Windows-1252 opens as text, and saving keeps its bytes
    /// apart from the edit; a character it cannot hold is refused, and
    /// the file is left as it was.
    #[test]
    fn a_windows_1252_file_is_edited_and_saved_in_it() {
        let dir = std::env::temp_dir().join(format!("lighted-1252-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.txt");
        std::fs::write(&path, b"Z\xfcrich\n").unwrap();
        let mut e = Editor::load(Some(&path));
        assert!(!e.read_only && e.binary.is_none());
        assert_eq!(e.lines(), &["Zürich"]);
        e.cursor = Cursor::new(0, "Zürich".len());
        e.anchor = e.cursor;
        e.insert_text(" ä");
        e.save_to(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"Z\xfcrich \xe4\n");
        e.insert_text(" 日");
        let err = e.save_to(&path).unwrap_err().to_string();
        assert!(err.contains("Windows-1252"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), b"Z\xfcrich \xe4\n");
        assert!(e.dirty);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A file with Windows' line breaks, or a byte-order mark, is saved
    /// with them: saving does not rewrite it whole.
    #[test]
    fn saving_keeps_the_files_line_breaks_and_byte_order_mark() {
        let dir = std::env::temp_dir().join(format!("lighted-crlf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for original in [
            "one\r\ntwo\r\n",
            "\u{feff}one\ntwo\n",
            "\u{feff}one\r\ntwo\r\n",
        ] {
            let path = dir.join("file.txt");
            std::fs::write(&path, original).unwrap();
            let mut e = Editor::load(Some(&path));
            // The editor holds the lines alone.
            assert_eq!(e.lines(), &["one", "two"]);
            e.cursor = Cursor::new(1, 3);
            e.anchor = e.cursor;
            e.insert_text("!");
            e.save_to(&path).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert_eq!(saved, original.replace("two", "two!"));
            // What it wrote is what it knows the file to be.
            assert!(!e.disk_changed(&saved));
        }
        // A new file is written with `\n`.
        let path = dir.join("new.txt");
        let mut e = Editor::load(Some(&path));
        e.insert_text("x");
        e.save_to(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_to_writes_final_newline_and_adopts_path() {
        let dir = std::env::temp_dir().join(format!("lighted-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("save_to.txt");
        let mut e = Editor::new_empty();
        e.paste("one\ntwo");
        assert!(e.dirty);
        e.save_to(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        assert!(!e.dirty);
        assert_eq!(e.source.as_deref(), Some(path.to_string_lossy().as_ref()));
        // Round trip: loading it back yields the same lines.
        assert_eq!(Editor::load(Some(&path)).lines(), e.lines());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn editors_get_distinct_ids() {
        assert_ne!(Editor::new_empty().id, Editor::new_empty().id);
    }

    #[test]
    fn replace_range_puts_cursor_after_replacement() {
        let mut e = Editor::new_empty();
        e.paste("foo bar foo");
        e.replace_range(0, 4, 7, "quux");
        assert_eq!(e.lines(), &["foo quux foo"]);
        assert_eq!((e.cursor.line, e.cursor.index), (0, 8));
        assert!(!e.has_selection());
    }

    #[test]
    fn replace_all_is_one_undo_step() {
        let mut e = Editor::new_empty();
        e.paste("foo bar foo\nxfoo");
        let n = e.replace_all(&[(0, 0, 3), (0, 8, 11), (1, 1, 4)], "ab");
        assert_eq!(n, 3);
        assert_eq!(e.lines(), &["ab bar ab", "xab"]);
        assert_eq!((e.cursor.line, e.cursor.index), (1, 3));
        assert!(e.undo());
        assert_eq!(e.lines(), &["foo bar foo", "xfoo"]);
    }

    #[test]
    fn edits_in_any_order_are_one_undo_step_and_the_cursor_follows() {
        let mut e = Editor::new_empty();
        e.paste("let foo = 1;\nfoo + foo\nend");
        e.cursor = Cursor::new(1, 9); // after the last `foo`
        e.anchor = e.cursor;
        let edit = |line, start, end, text: &str| {
            (Pos::new(line, start), Pos::new(line, end), text.to_string())
        };
        let n = e.apply_edits(&[
            edit(1, 6, 9, "number"),
            edit(0, 4, 7, "number"),
            edit(1, 0, 3, "number"),
        ]);
        assert_eq!(n, 3);
        assert_eq!(e.lines(), &["let number = 1;", "number + number", "end"]);
        assert_eq!((e.cursor.line, e.cursor.index), (1, 15));
        assert!(!e.has_selection());
        assert!(e.undo());
        assert_eq!(e.lines(), &["let foo = 1;", "foo + foo", "end"]);
        assert_eq!((e.cursor.line, e.cursor.index), (1, 9));
        // A range over a line break, replaced by several lines.
        e.apply_edits(&[(Pos::new(0, 12), Pos::new(1, 0), "\n\n// sum\n".to_string())]);
        assert_eq!(
            e.lines(),
            &["let foo = 1;", "", "// sum", "foo + foo", "end"]
        );
        assert_eq!(e.apply_edits(&[]), 0);
    }

    #[test]
    fn lines_are_commented_out_and_back() {
        let mut e = Editor::new_empty();
        e.paste("fn f() {\n    a();\n\n        b();\n}");
        // The cursor's line.
        e.cursor = Cursor::new(1, 6);
        e.anchor = e.cursor;
        e.toggle_comment("//", "");
        assert_eq!(e.lines()[1], "    // a();");
        assert_eq!(e.cursor.index, 9); // still between `a` and `(`
        e.toggle_comment("//", "");
        assert_eq!(e.lines()[1], "    a();");
        assert_eq!(e.cursor.index, 6);
        // Several lines: marks line up, blank lines are left alone.
        e.anchor = Cursor::new(1, 0);
        e.cursor = Cursor::new(3, 3);
        e.toggle_comment("//", "");
        assert_eq!(
            e.lines(),
            &["fn f() {", "    // a();", "", "    //     b();", "}"]
        );
        // A mix of comments and code is commented out once more…
        e.anchor = Cursor::new(0, 0);
        e.toggle_comment("//", "");
        assert_eq!(e.lines()[0], "// fn f() {");
        assert_eq!(e.lines()[1], "//     // a();");
        // …and one undo step takes that back.
        assert!(e.undo());
        assert_eq!(
            e.lines(),
            &["fn f() {", "    // a();", "", "    //     b();", "}"]
        );
        e.anchor = Cursor::new(1, 0);
        e.cursor = Cursor::new(3, 3);
        e.toggle_comment("//", "");
        assert_eq!(
            e.lines(),
            &["fn f() {", "    a();", "", "        b();", "}"]
        );
        // A mark without a space after it is a comment, too.
        let mut e = Editor::new_empty();
        e.paste("#x");
        e.toggle_comment("#", "");
        assert_eq!(e.lines(), &["x"]);
    }

    #[test]
    fn comments_go_where_lines_are_indented_by_spaces_of_other_widths() {
        // A space in one line, a wide one (three bytes) in the next: the
        // least indentation, one byte, was a place inside the wide space,
        // and commenting the two lines panicked.
        let mut e = Editor::new_empty();
        e.paste(" one\n\u{3000}two\n\u{a0}three");
        e.anchor = Cursor::new(0, 0);
        e.cursor = Cursor::new(2, 3);
        e.toggle_comment("#", "");
        // (The marks line up at the least indentation: none.)
        assert_eq!(e.lines(), &["#  one", "# \u{3000}two", "# \u{a0}three"]);
        e.toggle_comment("#", "");
        assert_eq!(e.lines(), &[" one", "\u{3000}two", "\u{a0}three"]);
        // With a mark to end the comment too.
        e.toggle_comment("/*", "*/");
        assert_eq!(e.lines()[1], "/* \u{3000}two */");
        e.toggle_comment("/*", "*/");
        assert_eq!(e.lines()[1], "\u{3000}two");

        // A line of spaces alone: the closing mark went to its start,
        // before the opening one.
        let mut e = Editor::new_empty();
        e.paste("    ");
        e.toggle_comment("/*", "*/");
        assert_eq!(e.lines(), &["    /*  */"]);
    }

    #[test]
    fn edits_at_the_same_place_keep_the_order_of_the_list() {
        let at = |line, from, to, text: &str| {
            (Pos::new(line, from), Pos::new(line, to), text.to_string())
        };
        // Two insertions at one place (two imports a server adds): made
        // back to front, the second came before the first.
        let mut e = Editor::new_empty();
        e.paste("use x;");
        e.apply_edits(&[at(0, 4, 4, "A"), at(0, 4, 4, "B"), at(0, 0, 0, "// ")]);
        assert_eq!(e.lines(), &["// use ABx;"]);
        assert!(e.undo());
        assert_eq!(e.lines(), &["use x;"]);
        // An insertion, then a replacement from the same place: the
        // replacement took the inserted text for part of its range.
        let mut e = Editor::new_empty();
        e.paste("foo");
        e.apply_edits(&[at(0, 0, 0, "x"), at(0, 0, 3, "bar")]);
        assert_eq!(e.lines(), &["xbar"]);
        // A server's line breaks become the document's.
        let mut e = Editor::new_empty();
        e.paste("a");
        e.apply_edits(&[at(0, 1, 1, "\r\nb\rc")]);
        assert_eq!(e.lines(), &["a", "b", "c"]);
    }

    #[test]
    fn comments_that_have_to_end_get_both_marks() {
        let mut e = Editor::new_empty();
        e.paste("  <p>hi</p>\n");
        e.cursor = Cursor::new(0, 0);
        e.anchor = e.cursor;
        e.toggle_comment("<!--", "-->");
        assert_eq!(e.lines()[0], "  <!-- <p>hi</p> -->");
        e.toggle_comment("<!--", "-->");
        assert_eq!(e.lines()[0], "  <p>hi</p>");
        // An empty line.
        e.cursor = Cursor::new(1, 0);
        e.anchor = e.cursor;
        e.toggle_comment("/*", "*/");
        assert_eq!(e.lines()[1], "/*  */");
        e.toggle_comment("/*", "*/");
        assert_eq!(e.lines()[1], "");
    }

    #[test]
    fn replace_all_cursor_accounts_for_shifts_on_the_last_line() {
        let mut e = Editor::new_empty();
        e.paste("a a a");
        e.replace_all(&[(0, 0, 1), (0, 2, 3), (0, 4, 5)], "long");
        assert_eq!(e.lines(), &["long long long"]);
        assert_eq!(e.cursor.index, 14);
        assert_eq!(e.replace_all(&[], "x"), 0);
    }

    fn typed(text: &str, keys: &str) -> Editor {
        let mut e = Editor::new_empty();
        e.paste(text);
        for c in keys.chars() {
            e.type_text(&c.to_string());
        }
        e
    }

    #[test]
    fn typing_an_opener_inserts_the_pair() {
        let e = typed("", "(");
        assert_eq!(e.lines(), &["()"]);
        assert_eq!(e.cursor.index, 1);
        assert!(!e.has_selection());
        assert_eq!(typed("", "foo(a[1").lines(), &["foo(a[1])"]);
        assert_eq!(typed("", "{").lines(), &["{}"]);
        assert_eq!(typed("x = ", "\"").lines(), &["x = \"\""]);
    }

    #[test]
    fn typing_the_closer_steps_over_it() {
        let e = typed("", "(a)");
        assert_eq!(e.lines(), &["(a)"]);
        assert_eq!(e.cursor.index, 3);
        let e = typed("", "\"hi\"");
        assert_eq!(e.lines(), &["\"hi\""]);
        assert_eq!(e.cursor.index, 4);
        // A closer with nothing to step over is just typed.
        assert_eq!(typed("", ")").lines(), &[")"]);
    }

    #[test]
    fn no_pair_before_text_or_after_a_word() {
        // Opener directly before existing text: just the opener.
        let mut e = Editor::new_empty();
        e.paste("foo");
        e.cursor = Cursor::new(0, 0);
        e.anchor = e.cursor;
        e.type_text("(");
        assert_eq!(e.lines(), &["(foo"]);
        // Apostrophe inside a word, and a quote closing a string.
        assert_eq!(typed("", "don't").lines(), &["don't"]);
        assert_eq!(typed("say \"hi", "\"").lines(), &["say \"hi\""]);
    }

    #[test]
    fn single_quote_pairs_except_in_rust() {
        assert_eq!(typed("", "'").lines(), &["''"]);
        let mut e = Editor::new_empty();
        e.source = Some("lib.rs".into());
        e.type_text("&");
        e.type_text("'");
        e.type_text("a");
        assert_eq!(e.lines(), &["&'a"]);
    }

    #[test]
    fn opener_wraps_a_selection() {
        let mut e = Editor::new_empty();
        e.paste("a b c");
        e.anchor = Cursor::new(0, 2);
        e.cursor = Cursor::new(0, 3);
        e.type_text("(");
        assert_eq!(e.lines(), &["a (b) c"]);
        assert_eq!(e.selected_text().as_deref(), Some("b"));
        assert!(e.undo());
        assert_eq!(e.lines(), &["a b c"]);

        // Backwards, multi-line selection.
        let mut e = Editor::new_empty();
        e.paste("one\ntwo");
        e.anchor = Cursor::new(1, 3);
        e.cursor = Cursor::new(0, 0);
        e.type_text("[");
        assert_eq!(e.lines(), &["[one", "two]"]);
        assert_eq!(e.selected_text().as_deref(), Some("one\ntwo"));
        assert_eq!((e.cursor.line, e.cursor.index), (0, 1));
    }

    #[test]
    fn backspace_inside_an_empty_pair_removes_both() {
        let mut e = typed("", "f(");
        e.backspace();
        assert_eq!(e.lines(), &["f"]);
        assert_eq!(e.cursor.index, 1);
        // Not between a pair: ordinary backspace.
        let mut e = typed("", "(a");
        e.backspace();
        assert_eq!(e.lines(), &["()"]);
    }

    #[test]
    fn typed_pair_then_enter_opens_an_indented_block() {
        let mut e = typed("", "fn f() {");
        e.insert_newline();
        assert_eq!(e.lines(), &["fn f() {", "    ", "}"]);
        assert_eq!((e.cursor.line, e.cursor.index), (1, 4));
    }

    #[test]
    fn deleting_or_replacing_a_selection_can_be_undone() {
        for op in 0..4 {
            let mut e = Editor::new_empty();
            e.insert_text("hello world");
            e.anchor = Cursor::new(0, 0);
            e.cursor = Cursor::new(0, 5);
            match op {
                0 => e.backspace(),
                1 => e.delete_forward(),
                2 => e.insert_text("x"),
                _ => e.insert_newline(),
            }
            assert_ne!(e.lines(), &["hello world"], "op {op}");
            assert!(e.undo(), "op {op}");
            assert_eq!(e.lines(), &["hello world"], "op {op}");
        }
    }

    #[test]
    fn a_line_too_long_is_broken_up_on_characters() {
        assert_eq!(broken_up("short\nlines"), None);
        // "é" is two bytes: pieces end before one rather than inside it.
        let long = "é".repeat(LONG_LINE / 2 + 1);
        let shown = broken_up(&format!("a\n{long}\nb")).unwrap();
        let lines: Vec<&str> = shown.split('\n').collect();
        assert_eq!(lines.first(), Some(&"a"));
        assert_eq!(lines.last(), Some(&"b"));
        let pieces = &lines[1..lines.len() - 1];
        assert!(
            pieces
                .iter()
                .all(|piece| piece.len() <= PIECE && !piece.is_empty())
        );
        assert_eq!(pieces.concat(), long);
    }

    #[test]
    fn a_file_with_a_line_too_long_is_read_only_until_formatted() {
        let dir = std::env::temp_dir().join(format!("lighted-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("one.json");
        let items = vec!["1"; LONG_LINE / 2 + 1].join(",");
        let json = format!("[{items}]");
        std::fs::write(&file, &json).unwrap();

        let mut e = Editor::load(Some(&file));
        assert!(e.read_only && e.large);
        assert!(e.lines().len() > 400 && e.lines().iter().all(|l| l.len() <= PIECE));
        assert_eq!(e.whole_text(), json);
        assert!(e.save_to(&file).is_err(), "the pieces are never saved");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), json);

        // Still one line too long: nothing changes.
        assert!(!e.make_whole(&json));
        assert!(e.read_only && e.broken.is_some());
        // Formatted, it is an ordinary document with unsaved changes.
        let formatted = crate::json_format::format(&json, "  ", "");
        assert!(e.make_whole(&formatted));
        assert!(!e.read_only && e.broken.is_none() && e.dirty);
        assert_eq!(e.text(), formatted);
        assert!(!e.undo(), "undo does not go back to the pieces");
        e.save_to(&file).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("{formatted}\n")
        );

        // Reloaded as a long line again, it is shown broken up again; and
        // back, an ordinary document.
        assert!(e.reload_file(&json));
        assert!(e.read_only && e.broken.as_deref() == Some(json.as_str()));
        assert!(e.reload_file("[1]"));
        assert!(!e.read_only && e.broken.is_none() && !e.dirty);
        assert_eq!(e.lines(), ["[1]"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_large_file_is_shown_without_colors() {
        let dir = std::env::temp_dir().join(format!("lighted-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (small, large) = (dir.join("small.rs"), dir.join("large.rs"));
        // (In lines of 64 bytes: one line that long is another matter.)
        let line = format!("{}\n", "x".repeat(63));
        std::fs::write(&small, line.repeat(LARGE_FILE / 64)).unwrap();
        std::fs::write(&large, line.repeat(LARGE_FILE / 64) + "x").unwrap();
        let (small, large) = (Editor::load(Some(&small)), Editor::load(Some(&large)));
        std::fs::remove_dir_all(&dir).ok();
        assert!(!small.large);
        assert!(
            small
                .colored_path()
                .is_some_and(|p| p.ends_with("small.rs"))
        );
        assert!(large.large);
        assert_eq!(large.colored_path(), None);
        // Still a Rust file, for what is not colors (comments, formatting).
        assert!(large.syntax_path().is_some_and(|p| p.ends_with("large.rs")));
        assert!(!large.read_only);

        // Read anew from disk at another size: it follows.
        let mut e = small;
        assert!(!e.follow_size(LARGE_FILE), "no change");
        assert!(e.follow_size(LARGE_FILE + 1));
        assert_eq!(e.colored_path(), None);
        assert!(e.follow_size(10));
        assert!(e.colored_path().is_some());
    }

    #[test]
    fn a_missing_file_is_new_and_an_unreadable_one_is_not_opened() {
        let dir = std::env::temp_dir().join(format!("lighted-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Not there yet: empty, named, to be made by saving.
        let new = Editor::load(Some(&dir.join("new.txt")));
        assert_eq!(new.text(), "");
        assert!(
            new.source
                .as_deref()
                .is_some_and(|s| s.ends_with("new.txt"))
        );
        assert!(!new.read_only && !new.dirty);
        // Not readable (a folder): what shows says so, and cannot end up
        // in a file.
        let unreadable = Editor::load(Some(&dir));
        assert!(unreadable.text().starts_with("Could not read "));
        assert!(unreadable.source.is_none() && unreadable.read_only);
        // Not text: shown as hex, read-only, and never saved over the file.
        let binary = dir.join("binary");
        std::fs::write(&binary, [0x00, 0x80, 0xff, 0xfe]).unwrap();
        let mut hex = Editor::load(Some(&binary));
        assert!(hex.text().starts_with("00000000  00 80 ff fe"));
        assert!(hex.read_only && hex.binary.is_some() && hex.source.is_some());
        assert!(hex.save_to(&binary).is_err());
        assert_eq!(std::fs::read(&binary).unwrap(), [0x00, 0x80, 0xff, 0xfe]);
        // No file at all: an empty document.
        assert_eq!(Editor::load(None).text(), "");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_snippet_is_filled_in_stop_by_stop() {
        let mut e = Editor::new_empty();
        e.paste("    fo");
        e.insert_snippet(4, "for ${1:item} in ${2:list} {\n\t$0\n}");
        assert_eq!(e.text(), "    for item in list {\n        \n    }");
        // The first stop is selected: typing replaces it.
        assert_eq!(e.selected_text().as_deref(), Some("item"));
        assert!(e.in_snippet());
        e.type_text("x");
        assert!(e.snippet_step(true));
        assert_eq!(e.selected_text().as_deref(), Some("list"));
        // Back to the first, which holds what was typed; and on again.
        assert!(e.snippet_step(false));
        assert_eq!(e.selected_text().as_deref(), Some("x"));
        assert!(e.snippet_step(false));
        assert_eq!(e.selected_text().as_deref(), Some("x"));
        assert!(e.snippet_step(true));
        e.type_text("0..n");
        assert_eq!(e.text(), "    for x in 0..n {\n        \n    }");
        // The last stop is where the cursor stays, and the snippet ends.
        assert!(e.snippet_step(true));
        assert_eq!((e.cursor.line, e.cursor.index), (1, 8));
        assert!(!e.has_selection());
        assert!(!e.in_snippet());
        assert!(!e.snippet_step(true));
        // All of it is one undo step, plus the typing.
        e.undo();
        e.undo();
        e.undo();
        assert_eq!(e.text(), "    fo");
    }

    #[test]
    fn a_snippet_ends_when_the_cursor_leaves_it() {
        let mut e = Editor::new_empty();
        e.paste("first\n");
        e.insert_snippet(0, "call(${1:a}, ${2:b})");
        assert_eq!(e.selected_text().as_deref(), Some("a"));
        e.set_cursor(0, 0, false);
        assert!(!e.snippet_step(true));
        assert!(!e.in_snippet());
        // A snippet without places to fill in is just text.
        e.set_cursor(0, 5, false);
        e.insert_snippet(5, "!");
        assert_eq!(e.lines()[0], "first!");
        assert!(!e.in_snippet());
    }

    #[test]
    fn reload_replaces_only_what_differs_and_can_be_undone() {
        let cases = [
            ("a\nb\nc", "a\nB\nc"),
            ("a\nb\nc", "a\nc"),
            ("a\nb\nc", "a\nb"),
            ("a\nb\nc", "b\nc"),
            ("a\nb\nc", "a\nb\nc\nd\ne"),
            ("a\nb\nc", "x\ny\na\nb\nc"),
            ("a\nb\nc", "a\nx\ny\nb\nc"),
            ("a\nb\nc", "x"),
            ("a\nb\nc", ""),
            ("", "a\nb"),
            ("a\na\na", "a\na"),
            ("a\na", "a\na\na"),
            ("a\nb\nc", "c\nb\na"),
        ];
        for (before, after) in cases {
            let mut e = Editor::new_empty();
            e.paste(before);
            let old = e.lines().to_vec();
            let seen = e.revision();
            assert!(e.reload(after), "{before:?} -> {after:?}");
            assert_eq!(e.lines(), split_lines(after), "{before:?} -> {after:?}");
            assert!(!e.dirty);
            assert!(e.cursor.line < e.lines().len());
            assert!(e.cursor.index <= e.lines()[e.cursor.line].len());
            // One change, so the views can follow it incrementally.
            assert_eq!(e.changes_since(seen).unwrap().len(), 1);
            assert!(e.undo());
            assert_eq!(e.lines(), old, "undo of {before:?} -> {after:?}");
        }
        // The same text (with or without a final newline) is not a change.
        let mut e = Editor::new_empty();
        e.paste("a\nb");
        assert!(!e.reload("a\nb\n"));
        assert!(!e.dirty);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_whose_name_is_not_text_is_not_opened_under_another() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("lighted-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // "café" as Latin-1 has it: no Unicode text.
        let path = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
        // (Not every file system takes such a name: macOS's does not.)
        if std::fs::write(&path, "one\n").is_ok() {
            let e = Editor::load(Some(&path));
            // It belongs to no file, so that no save can go elsewhere,
            // and says why; the file is as it was.
            assert_eq!(e.source, None);
            assert!(e.read_only);
            assert!(e.text().contains("its name is not Unicode text"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\n");
        }
        // The same without the file: the name alone decides.
        let e = Editor::load(Some(std::path::Path::new(std::ffi::OsStr::from_bytes(
            b"/nowhere/caf\xe9.txt",
        ))));
        assert_eq!(e.source, None);
        assert!(e.read_only);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_outside_changes_to_the_file_count_as_changed() {
        let path = std::env::temp_dir().join(format!("lighted-disk-{}.txt", std::process::id()));
        std::fs::write(&path, "one\n").unwrap();
        let mut e = Editor::load(Some(&path));
        // What we loaded, and what we saved ourselves, is not news.
        assert!(!e.disk_changed("one\n"));
        e.paste("zero ");
        e.save_to(&path).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert!(!e.disk_changed(&saved));
        // Someone else's content is — once.
        // Looking does not remember: it differs until it is taken note of.
        assert!(e.disk_differs("two\n"));
        assert!(e.disk_differs("two\n"));
        assert!(e.disk_changed("two\n"));
        assert!(!e.disk_differs("two\n"));
        assert!(!e.disk_changed("two\n"));
    }

    /// An editor holding `text`, with a cursor at every `|` in it (the
    /// first is the main one).
    fn with_cursors(text: &str) -> Editor {
        let mut e = Editor::new_empty();
        e.paste(&text.replace('|', ""));
        let mut cursors = Vec::new();
        for (row, line) in text.split('\n').enumerate() {
            for (seen, (index, _)) in line.match_indices('|').enumerate() {
                cursors.push(Cursor::new(row, index - seen));
            }
        }
        e.set_cursor(cursors[0].line, cursors[0].index, false);
        e.extras = cursors[1..].iter().map(|c| (*c, *c)).collect();
        e
    }

    /// The text with a `|` at every cursor.
    fn shown(e: &Editor) -> String {
        let mut lines: Vec<String> = e.lines().to_vec();
        let mut cursors: Vec<Cursor> = e.cursors().map(|(cursor, _)| cursor).collect();
        cursors.sort();
        for cursor in cursors.iter().rev() {
            lines[cursor.line].insert(cursor.index, '|');
        }
        lines.join("\n")
    }

    #[test]
    fn every_cursor_types_and_deletes() {
        let mut e = with_cursors("a| = 1;\nb| = 2;\nc| = 3;");
        e.for_each_cursor(|e| e.type_text("x"));
        e.for_each_cursor(|e| e.type_text("y"));
        assert_eq!(shown(&e), "axy| = 1;\nbxy| = 2;\ncxy| = 3;");
        e.for_each_cursor(Editor::backspace);
        assert_eq!(shown(&e), "ax| = 1;\nbx| = 2;\ncx| = 3;");
        e.for_each_cursor(Editor::insert_newline);
        assert_eq!(shown(&e), "ax\n| = 1;\nbx\n| = 2;\ncx\n| = 3;");
        // All of the typing is one step back, like with one cursor.
        e.undo(); // the line breaks
        e.undo(); // the backspace
        assert_eq!(shown(&e), "axy| = 1;\nbxy| = 2;\ncxy| = 3;");
        e.undo();
        assert_eq!(shown(&e), "a| = 1;\nb| = 2;\nc| = 3;");
        e.redo();
        assert_eq!(shown(&e), "axy| = 1;\nbxy| = 2;\ncxy| = 3;");
    }

    #[test]
    fn cursors_on_one_line_keep_their_places() {
        let mut e = with_cursors("(|, |, |)");
        e.for_each_cursor(|e| e.type_text("ab"));
        assert_eq!(shown(&e), "(ab|, ab|, ab|)");
        // Auto-pairs work at each.
        e.for_each_cursor(|e| e.type_text("["));
        assert_eq!(shown(&e), "(ab[|], ab[|], ab[|])");
    }

    #[test]
    fn cursors_that_meet_become_one() {
        let mut e = with_cursors("a|b|c");
        e.for_each_cursor(Editor::backspace);
        assert_eq!(shown(&e), "||c".replace("||", "|"));
        assert!(e.extras.is_empty());
        e.for_each_cursor(|e| e.type_text("x"));
        assert_eq!(shown(&e), "x|c");
    }

    #[test]
    fn several_selections_are_copied_cut_and_pasted_line_by_line() {
        let mut e = Editor::new_empty();
        e.paste("one two\nthree four");
        e.set_cursor(1, 0, false);
        e.set_cursor(1, 5, true); // "three", the main selection
        e.extras = vec![(Cursor::new(0, 3), Cursor::new(0, 0))]; // "one"
        assert_eq!(e.selected_texts().as_deref(), Some("one\nthree"));
        assert_eq!(e.extras.len(), 1); // and nothing moved
        assert_eq!(e.cursor, Cursor::new(1, 5));

        e.for_each_cursor(|e| {
            e.cut();
        });
        assert_eq!(shown(&e), "| two\n| four");
        // As many lines as cursors: one each, in document order.
        e.paste_each("1\n3\n");
        assert_eq!(shown(&e), "1| two\n3| four");
        // Otherwise the whole text at each.
        e.paste_each("-x");
        assert_eq!(shown(&e), "1-x| two\n3-x| four");
        e.undo();
        e.undo();
        e.undo();
        assert_eq!(e.text(), "one two\nthree four\n".trim_end_matches('\n'));
    }

    #[test]
    fn next_occurrences_are_selected_one_by_one() {
        let mut e = Editor::new_empty();
        e.paste("foo bar\nfoobar foo\nbar");
        e.set_cursor(1, 8, false);
        // First the word at the cursor …
        assert!(e.select_next_occurrence());
        assert_eq!(
            (e.anchor, e.cursor),
            (Cursor::new(1, 7), Cursor::new(1, 10))
        );
        assert!(e.extras.is_empty());
        // … then on around the end of the document, the newest being the
        // main selection.
        assert!(e.select_next_occurrence());
        assert_eq!((e.anchor, e.cursor), (Cursor::new(0, 0), Cursor::new(0, 3)));
        assert!(e.select_next_occurrence());
        assert_eq!((e.anchor, e.cursor), (Cursor::new(1, 0), Cursor::new(1, 3)));
        assert_eq!(e.extras.len(), 2);
        assert!(!e.select_next_occurrence()); // all three are taken
        e.for_each_cursor(|e| e.type_text("x"));
        assert_eq!(e.text().trim_end(), "x bar\nxbar x\nbar");
        // Nothing to select between words.
        let mut e = Editor::new_empty();
        e.paste("a  b");
        e.set_cursor(0, 2, false);
        assert!(!e.select_next_occurrence());
    }

    #[test]
    fn other_cursors_follow_an_edit_at_the_main_one() {
        let mut e = with_cursors("ab|cd\nef|gh|");
        e.insert_newline(); // the main cursor only
        assert_eq!(shown(&e), "ab\n|cd\nef|gh|");
        e.backspace();
        e.type_text("XY");
        assert_eq!(shown(&e), "abXY|cd\nef|gh|");
        // Undo brings the cursors back with the text.
        e.undo();
        e.undo();
        e.undo();
        assert_eq!(shown(&e), "ab|cd\nef|gh|");
    }

    #[test]
    fn positions_follow_the_text_through_changes() {
        let mut e = Editor::new_empty();
        e.paste("one\ntwo\nthree");
        let rev = e.revision();
        // Replace "ne\ntw" (0:1..1:2) with three lines "A\nB\nC".
        e.push_undo(None);
        e.splice(Pos::new(0, 1), Pos::new(1, 2), "A\nB\nC");
        assert_eq!(e.lines(), &["oA", "B", "Co", "three"]);
        let changes = e.changes_since(rev).unwrap();
        let moved = |line, index| {
            let pos = changes.iter().fold(Pos::new(line, index), map_pos);
            (pos.line, pos.index)
        };
        assert_eq!(moved(0, 0), (0, 0)); // before the change: stays
        assert_eq!(moved(0, 1), (0, 1)); // at its start: stays
        assert_eq!(moved(1, 0), (2, 1)); // inside what was replaced: after it
        assert_eq!(moved(1, 2), (2, 1)); // at its end
        assert_eq!(moved(1, 3), (2, 2)); // later on its last line: shifted
        assert_eq!(moved(2, 4), (3, 4)); // on a later line: moved down
        // Stale cursors are pulled back into the text.
        let clamped = e.clamp_cursor(Cursor::new(9, 9));
        assert_eq!((clamped.line, clamped.index), (3, 5));
    }

    #[test]
    fn splice_records_what_changed() {
        let mut e = Editor::new_empty();
        e.paste("one\ntwo\nthree");
        e.push_undo(None);
        // Replace "ne\ntw" with a three-line text.
        let end = e.splice(Pos::new(0, 1), Pos::new(1, 2), "A\nB\nC");
        assert_eq!(e.lines(), &["oA", "B", "Co", "three"]);
        assert_eq!(end, Pos::new(2, 1));
        let edit = e.undo_stack.last().unwrap().edits.last().unwrap().clone();
        assert_eq!(edit.start, Pos::new(0, 1));
        assert_eq!(edit.old_end, Pos::new(1, 2));
        assert_eq!(edit.new_end, Pos::new(2, 1));
        assert_eq!(edit.removed, "ne\ntw");
        assert_eq!(edit.inserted, "A\nB\nC");
        // Reversed ends and stale (too large) indices are tolerated.
        e.splice(Pos::new(3, 99), Pos::new(3, 2), "");
        assert_eq!(e.lines(), &["oA", "B", "Co", "th"]);
        // A splice that changes nothing records nothing.
        let n = e.undo_stack.last().unwrap().edits.len();
        e.splice(Pos::new(0, 0), Pos::new(0, 1), "o");
        assert_eq!(e.undo_stack.last().unwrap().edits.len(), n);
    }

    #[test]
    fn noop_steps_never_swallow_real_ones() {
        // Backspace down to the start of the document, then once more: the
        // extra no-op press must not cost the real deletions their undo.
        let mut e = Editor::new_empty();
        e.paste("ab");
        for _ in 0..3 {
            e.backspace();
        }
        assert_eq!(e.lines(), &[""]);
        assert!(e.undo());
        assert_eq!(e.lines(), &["ab"]);
        // Same at the end of the document with Delete.
        let mut e = Editor::new_empty();
        e.paste("ab");
        e.cursor = Cursor::new(0, 0);
        e.anchor = e.cursor;
        for _ in 0..3 {
            e.delete_forward();
        }
        assert!(e.undo());
        assert_eq!(e.lines(), &["ab"]);
    }

    /// A tiny deterministic random number generator for the test below.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n.max(1)
        }
    }

    /// A random valid position: a line, and a char boundary within it.
    fn random_cursor(e: &Editor, rng: &mut Rng) -> Cursor {
        let line = rng.next(e.lines().len());
        let boundaries: Vec<usize> = e.lines()[line]
            .char_indices()
            .map(|(i, _)| i)
            .chain([e.lines()[line].len()])
            .collect();
        Cursor::new(line, boundaries[rng.next(boundaries.len())])
    }

    #[test]
    fn random_edits_undo_back_to_the_start_and_redo_forward() {
        for seed in 0..40u64 {
            let mut rng = Rng(seed * 7919 + 1);
            let mut e = Editor::new_empty();
            e.paste("fn main() {\n    let x = \"héllo\";\n}\n\nlast — line");
            e.undo_stack.clear();
            let original = e.text();

            for _ in 0..120 {
                if rng.next(3) == 0 {
                    e.cursor = random_cursor(&e, &mut rng);
                    e.anchor = if rng.next(3) == 0 {
                        random_cursor(&e, &mut rng)
                    } else {
                        e.cursor
                    };
                }
                match rng.next(16) {
                    0..=3 => e.type_text(["a", "é", "(", "\"", " ", "}", "[", "x"][rng.next(8)]),
                    4 => e.insert_newline(),
                    5 | 6 => e.backspace(),
                    7 => e.delete_forward(),
                    8 => e.paste(["p", "one\ntwo", "\n", "a\r\nb\n"][rng.next(4)]),
                    9 => e.indent(),
                    10 => {
                        e.outdent();
                    }
                    11 => {
                        e.move_line(if rng.next(2) == 0 { -1 } else { 1 });
                    }
                    12 => {
                        e.cut();
                    }
                    13 => {
                        let (a, b) = (random_cursor(&e, &mut rng), random_cursor(&e, &mut rng));
                        e.delete_between(a, b);
                    }
                    14 => {
                        e.undo();
                    }
                    _ => {
                        e.redo();
                    }
                }
                // The document always has at least one line, and the cursor
                // and anchor always point into it.
                assert!(!e.lines().is_empty(), "seed {seed}");
                for c in [e.cursor, e.anchor] {
                    assert!(c.line < e.lines().len(), "seed {seed}");
                    assert!(e.lines()[c.line].is_char_boundary(c.index), "seed {seed}");
                }
            }

            // Undo everything: back to the original text. Redo everything:
            // forward to where we were.
            let edited = e.text();
            let mut steps = 0;
            while e.undo() {
                steps += 1;
            }
            assert_eq!(e.text(), original, "seed {seed}: undo did not restore");
            for _ in 0..steps {
                assert!(e.redo(), "seed {seed}");
            }
            assert_eq!(e.text(), edited, "seed {seed}: redo did not restore");
        }
    }

    #[test]
    fn replace_text_changes_only_the_lines_that_differ_as_one_step() {
        let mut ed = Editor::new_empty();
        ed.paste("{\"a\":1}");
        ed.dirty = false;
        assert!(ed.replace_text("{\n  \"a\": 1\n}"));
        assert_eq!(ed.lines(), ["{", "  \"a\": 1", "}"]);
        assert!(ed.dirty, "formatting is a change to save");
        assert!(!ed.replace_text("{\n  \"a\": 1\n}"));
        assert!(ed.undo());
        assert_eq!(ed.lines(), ["{\"a\":1}"]);
    }

    #[test]
    fn replace_selection_selects_what_replaced_it() {
        let mut ed = Editor::new_empty();
        ed.paste("x = [1,2];");
        ed.anchor = Cursor::new(0, 4);
        ed.cursor = Cursor::new(0, 9);
        assert!(ed.replace_selection("[\n  1,\n  2\n]"));
        assert_eq!(ed.lines(), ["x = [", "  1,", "  2", "];"]);
        assert_eq!((ed.anchor.line, ed.anchor.index), (0, 4));
        assert_eq!((ed.cursor.line, ed.cursor.index), (3, 1));
        assert!(
            !ed.replace_selection("[\n  1,\n  2\n]"),
            "the same text is no change"
        );
        assert!(ed.undo());
        assert_eq!(ed.lines(), ["x = [1,2];"]);
    }
}
