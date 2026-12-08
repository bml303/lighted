//! Editor state: a text buffer, a cursor, a selection anchor, and an undo stack.
//!
//! This is the source of truth for the document. The cosmic-text `Buffer`
//! in `WindowState` is a *rendering* mirror that gets synced from this model
//! whenever the document changes.

use std::fs;

use glyphon::Cursor;

/// Padding around the text area, in physical pixels.
pub const PADDING: f32 = 16.0;

/// Spaces per indentation level (when the document doesn't use tabs).
pub const INDENT_WIDTH: usize = 4;

/// One undoable step: the full document state before a change, plus a
/// label describing what the step did (used to coalesce consecutive
/// typing into a single undo entry).
#[derive(Clone, Debug)]
struct UndoEntry {
    lines: Vec<String>,
    cursor: Cursor,
    anchor: Cursor,
    /// `Some(label)` for text-insertion steps; consecutive inserts with the
    /// same label coalesce into one undo entry (VSCode behavior).
    label: Option<&'static str>,
}

/// A simple text editor: lines of text, a cursor, and an optional selection.
pub struct Editor {
    /// The document, stored as a vector of lines (without newline separators).
    lines: Vec<String>,

    /// The cursor: (line, byte_index) into the current line.
    pub cursor: Cursor,

    /// The selection anchor: where the selection started. If this differs from
    /// `cursor`, there is an active selection.
    pub anchor: Cursor,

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

    /// The font size in pixels, used for rendering.
    pub font_size: f32,

    /// The line height in pixels, used for rendering.
    pub line_height: f32,

    /// Undo history: snapshots of the state *before* each change, oldest
    /// first. Capped so long editing sessions don't grow without bound.
    undo_stack: Vec<UndoEntry>,

    /// Redo history: snapshots to restore on redo, newest first. Cleared
    /// whenever a new change is made.
    redo_stack: Vec<UndoEntry>,
}

/// Maximum number of undo entries kept per document.
const UNDO_LIMIT: usize = 500;

/// Allocate the next `Editor::id`.
fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Editor {
    /// Load a file or create an empty editor with a welcome message.
    pub fn load(path: Option<&std::path::Path>) -> Self {
        let (source, text) = match path {
            Some(p) => {
                let content = fs::read_to_string(p)
                    .unwrap_or_else(|_| format!("Error: could not read {}", p.display()));
                (Some(p.display().to_string()), content)
            }
            None => (
                None,
                "Welcome to lighted Phase 3!\n\n\
                 This is a native, GPU-rendered editor built with:\n\
                 • winit (window)\n\
                 • wgpu (GPU)\n\
                 • glyphon (text rendering via cosmic-text)\n\
                 • tree-sitter (syntax highlighting)\n\n\
                 Try typing, moving the cursor with arrow keys, and selecting\n\
                 text with Shift+arrow keys. Open a .rs file to see syntax\n\
                 highlighting in action.\n\n\
                 This is a learning spike, not a finished editor.\n"
                    .to_string(),
            ),
        };

        let lines: Vec<String> = if text.is_empty() {
            vec![String::new()]
        } else {
            text.lines().map(String::from).collect()
        };

        Self {
            lines,
            cursor: Cursor::new(0, 0),
            anchor: Cursor::new(0, 0),
            id: next_id(),
            source,
            dirty: false,
            diagnostics: Vec::new(),
            font_size: 16.0,
            line_height: 20.0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// A fresh, empty, unnamed document (Ctrl+N / new tab).
    pub fn new_empty() -> Self {
        Self {
            lines: vec![String::new()],
            cursor: Cursor::new(0, 0),
            anchor: Cursor::new(0, 0),
            id: next_id(),
            source: None,
            dirty: false,
            diagnostics: Vec::new(),
            font_size: 16.0,
            line_height: 20.0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// The document's lines (borrowed), for diagnostics mapping.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Short name for the window title / tab: file name, or "untitled".
    pub fn title(&self) -> String {
        match &self.source {
            Some(p) => std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone()),
            None => "untitled".to_string(),
        }
    }

    /// Tab label: name + dirty dot + close affordance.
    /// e.g. "main.rs ×" or "main.rs ● ×"
    pub fn label(&self) -> String {
        if self.dirty {
            format!("{} ● ×", self.title())
        } else {
            format!("{} ×", self.title())
        }
    }

    /// Get the full document text, with newline separators.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Write the document to `path` (lines joined with `\n`, ending with a
    /// final newline), then adopt `path` as the source and clear the dirty
    /// flag. On error nothing about the editor changes.
    pub fn save_to(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        let mut text = self.text();
        if !text.is_empty() {
            text.push('\n');
        }
        fs::write(path, text)?;
        self.source = Some(path.display().to_string());
        self.dirty = false;
        Ok(())
    }

    // --- undo / redo ----------------------------------------------------------

    /// Snapshot the current state onto the undo stack before a mutation.
    /// Consecutive snapshots with the same `label` coalesce into one undo
    /// entry (so typing "hello" is a single Ctrl+Z step, like VSCode).
    fn push_undo(&mut self, label: Option<&'static str>) {
        // Any new change invalidates the redo stack.
        self.redo_stack.clear();

        // Coalesce consecutive same-label steps: typing "hello world" is one
        // Ctrl+Z step. The check is "the last entry has this label" — the
        // snapshot it holds is the state before the *first* insert of the
        // group, which is exactly what we want to restore.
        let coalesce = match label {
            Some(l) => self.undo_stack.last().is_some_and(|e| e.label == Some(l)),
            None => false,
        };
        if coalesce {
            return; // keep the older snapshot; the group stays one step
        }

        self.undo_stack.push(UndoEntry {
            lines: self.lines.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
            label,
        });
        if self.undo_stack.len() > UNDO_LIMIT {
            self.undo_stack.remove(0);
        }
    }

    /// Undo the last change (Ctrl+Z). Returns false if there's nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        // Current state becomes redoable.
        self.redo_stack.push(UndoEntry {
            lines: self.lines.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
            label: entry.label,
        });
        self.lines = entry.lines;
        self.cursor = entry.cursor;
        self.anchor = entry.anchor;
        self.dirty = true;
        true
    }

    /// Redo the last undone change (Ctrl+Shift+Z / Ctrl+Y). Returns false if
    /// there's nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(UndoEntry {
            lines: self.lines.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
            label: entry.label,
        });
        self.lines = entry.lines;
        self.cursor = entry.cursor;
        self.anchor = entry.anchor;
        self.dirty = true;
        true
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

        let line = &mut self.lines[self.cursor.line];
        let idx = self.cursor.index;
        line.insert_str(idx, text);
        self.cursor.index += text.len();
        // Collapse the anchor to the cursor: typing always leaves a collapsed
        // caret afterwards (VSCode behavior).
        self.anchor = self.cursor;
        self.dirty = true;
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
        self.lines[end.line].insert(end.index, close);
        self.lines[start.line].insert(start.index, open);
        start.index += open.len_utf8();
        if end.line == start.line {
            end.index += open.len_utf8();
        }
        let (start, end) = (
            Cursor::new(start.line, start.index),
            Cursor::new(end.line, end.index),
        );
        (self.anchor, self.cursor) = if forward { (start, end) } else { (end, start) };
        self.dirty = true;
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
        let line = self.lines.remove(self.cursor.line);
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

        self.lines.insert(self.cursor.line, before);
        if between_pair {
            self.lines.insert(self.cursor.line + 1, indent.clone());
            self.lines.insert(
                self.cursor.line + 2,
                format!("{base}{}", after.trim_start()),
            );
        } else {
            self.lines
                .insert(self.cursor.line + 1, format!("{indent}{after}"));
        }
        self.cursor.line += 1;
        self.cursor.index = indent.len();
        // Collapse the anchor to the cursor.
        self.anchor = self.cursor;
        self.dirty = true;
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
            let idx = self.cursor.index;
            let line = &mut self.lines[self.cursor.line];
            line.replace_range(idx - before.len_utf8()..idx + after.len_utf8(), "");
            self.cursor.index = idx - before.len_utf8();
            self.anchor = self.cursor;
            self.dirty = true;
            return;
        }

        if self.cursor.index > 0 {
            // Delete the previous character.
            let idx = self.cursor.index;
            let line = &mut self.lines[self.cursor.line];
            // Find the previous character boundary.
            let prev_idx = line
                .char_indices()
                .rev()
                .find(|(i, _)| *i < idx)
                .map(|(i, c)| (i, c.len_utf8()))
                .unwrap_or((0, 0));
            line.replace_range(prev_idx.0..prev_idx.0 + prev_idx.1, "");
            self.cursor.index = prev_idx.0;
            // The anchor must follow the cursor: otherwise the deleted
            // character leaves a phantom (reversed) 1-char selection.
            self.anchor = self.cursor;
            self.dirty = true;
        } else if self.cursor.line > 0 {
            // Join with the previous line.
            let prev_line = self.lines.remove(self.cursor.line - 1);
            let cur_line = self.lines.remove(self.cursor.line - 1);
            let joined = format!("{}{}", prev_line, cur_line);
            self.cursor.line -= 1;
            self.cursor.index = prev_line.len();
            self.lines.insert(self.cursor.line, joined);
            // Anchor follows the cursor across the join.
            self.anchor = self.cursor;
            self.dirty = true;
        } else {
            // Nothing deleted: drop the no-op snapshot.
            self.undo_stack.pop();
        }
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

        let idx = self.cursor.index;
        let line = &mut self.lines[self.cursor.line];
        if idx < line.len() {
            // Delete the character at the cursor.
            let next_idx = line[idx..]
                .char_indices()
                .next()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(line.len());
            line.replace_range(idx..next_idx, "");
            self.dirty = true;
        } else if self.cursor.line < self.lines.len() - 1 {
            // Join with the next line.
            let next_line = self.lines.remove(self.cursor.line + 1);
            let cur_line = &mut self.lines[self.cursor.line];
            cur_line.push_str(&next_line);
            self.dirty = true;
        } else {
            // Nothing deleted: drop the no-op snapshot.
            self.undo_stack.pop();
        }
    }

    /// Delete an arbitrary region (used by e.g. Ctrl+Backspace: delete the
    /// word left of the cursor). Collapses the selection to `start`.
    pub fn delete_between(&mut self, from: Cursor, to: Cursor) {
        self.push_undo(None);
        self.delete_selection_between(from, to);
    }

    /// Select the whole document (Ctrl+A).
    pub fn select_all(&mut self) {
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
        let line = self.lines.remove(old);
        self.lines.insert(target as usize, line);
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
        self.dirty = true;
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
            self.lines[line].replace_range(start..end, text);
        }
        self.cursor = Cursor::new(last_line, shifted_start as usize + text.len());
        self.anchor = self.cursor;
        self.dirty = true;
        ranges.len()
    }

    // --- indentation ---------------------------------------------------------

    /// One indentation level for this document: a tab if the file already
    /// indents with tabs, otherwise `INDENT_WIDTH` spaces.
    pub fn indent_unit(&self) -> String {
        if self.lines.iter().take(500).any(|l| l.starts_with('\t')) {
            "\t".to_string()
        } else {
            " ".repeat(INDENT_WIDTH)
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
                let n = INDENT_WIDTH - col % INDENT_WIDTH;
                self.insert_text(&" ".repeat(n));
            }
            return;
        }
        self.push_undo(None);
        for i in self.selected_line_range() {
            if self.lines[i].is_empty() {
                continue; // don't create trailing whitespace on blank lines
            }
            self.lines[i].insert_str(0, &unit);
            if self.cursor.line == i {
                self.cursor.index += unit.len();
            }
            if self.anchor.line == i {
                self.anchor.index += unit.len();
            }
        }
        self.dirty = true;
    }

    /// Shift+Tab: remove one indentation level (a tab, or up to
    /// `INDENT_WIDTH` leading spaces) from every line the selection touches,
    /// or from the cursor's line. Returns false if nothing changed.
    pub fn outdent(&mut self) -> bool {
        let range = self.selected_line_range();
        let removal = |line: &str| -> usize {
            if line.starts_with('\t') {
                1
            } else {
                line.bytes()
                    .take(INDENT_WIDTH)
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
            self.lines[i].replace_range(..n, "");
            if self.cursor.line == i {
                self.cursor.index = self.cursor.index.saturating_sub(n);
            }
            if self.anchor.line == i {
                self.anchor.index = self.anchor.index.saturating_sub(n);
            }
        }
        self.dirty = true;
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
        let idx = self.cursor.index.min(self.lines[self.cursor.line].len());
        let tail = self.lines[self.cursor.line].split_off(idx);

        let mut parts = text.split('\n');
        // `split` always yields at least one piece.
        self.lines[self.cursor.line].push_str(parts.next().unwrap_or(""));
        let mut line = self.cursor.line;
        for part in parts {
            line += 1;
            self.lines.insert(line, part.to_string());
        }
        let index = self.lines[line].len();
        self.lines[line].push_str(&tail);

        self.cursor = Cursor::new(line, index);
        self.anchor = self.cursor;
        self.dirty = true;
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
        let (start, end) = if a < b { (a, b) } else { (b, a) };

        // Clamp indices to the actual line lengths: a stale cursor (from a
        // line move, undo, or a motion that landed past the end) must not
        // panic the delete.
        let start_line_len = self.lines[start.line].len();
        let start_idx = start.index.min(start_line_len);
        let end_line_len = self.lines[end.line].len();
        let end_idx = end.index.min(end_line_len);

        if start.line == end.line {
            // Selection within a single line.
            let line = &mut self.lines[start.line];
            line.replace_range(start_idx..end_idx, "");
        } else {
            // Multi-line selection: join the lines.
            let start_line = &self.lines[start.line];
            let end_line = &self.lines[end.line];
            let prefix = start_line[..start_idx].to_string();
            let suffix = end_line[end_idx..].to_string();
            let joined = format!("{}{}", prefix, suffix);

            // Remove lines from start.line to end.line, then insert the joined line.
            self.lines.drain(start.line..=end.line);
            self.lines.insert(start.line, joined);
        }

        self.cursor = Cursor::new(start.line, start_idx);
        self.anchor = self.cursor;
        self.dirty = true;
    }

    /// Move the cursor to a specific position. If `extend` is true, keep the
    /// anchor (extending the selection); otherwise, collapse the selection.
    #[allow(dead_code)]
    pub fn set_cursor(&mut self, line: usize, index: usize, extend: bool) {
        if !extend {
            self.anchor = self.cursor;
        }
        self.cursor = Cursor::new(line, index);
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
}
