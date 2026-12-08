//! Editor state: a text buffer, a cursor, and a selection anchor.
//!
//! This is the source of truth for the document. The cosmic-text `Buffer`
//! in `WindowState` is a *rendering* mirror that gets synced from this model
//! whenever the document changes.

use std::fs;

use glyphon::Cursor;

/// Padding around the text area, in physical pixels.
pub const PADDING: f32 = 16.0;

/// A simple text editor: lines of text, a cursor, and an optional selection.
pub struct Editor {
    /// The document, stored as a vector of lines (without newline separators).
    lines: Vec<String>,

    /// The cursor: (line, byte_index) into the current line.
    pub cursor: Cursor,

    /// The selection anchor: where the selection started. If this differs from
    /// `cursor`, there is an active selection.
    pub anchor: Cursor,

    /// The source file this editor loaded, if any.
    pub source: Option<String>,

    /// The font size in pixels, used for rendering.
    pub font_size: f32,

    /// The line height in pixels, used for rendering.
    pub line_height: f32,
}

impl Editor {
    /// Load a file or create an empty editor with a welcome message.
    pub fn load(path: Option<&std::path::Path>) -> Self {
        let (source, text) = match path {
            Some(p) => {
                let content = fs::read_to_string(p).unwrap_or_else(|_| {
                    format!("Error: could not read {}", p.display())
                });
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
            source,
            font_size: 16.0,
            line_height: 20.0,
        }
    }

    /// Get the full document text, with newline separators.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Insert a string at the cursor. If `extend` is true, keep the anchor
    /// (extending the selection); otherwise, collapse the selection.
    pub fn insert_text(&mut self, text: &str, extend: bool) {
        if !extend {
            self.anchor = self.cursor;
        }
        // If there's a selection, delete it first.
        self.delete_selection();

        let line = &mut self.lines[self.cursor.line];
        let idx = self.cursor.index;
        line.insert_str(idx, text);
        self.cursor.index += text.len();
    }

    /// Insert a newline at the cursor, splitting the current line.
    pub fn insert_newline(&mut self, extend: bool) {
        if !extend {
            self.anchor = self.cursor;
        }
        self.delete_selection();

        let idx = self.cursor.index;
        let line = self.lines.remove(self.cursor.line);
        let before = line[..idx].to_string();
        let after = line[idx..].to_string();
        self.lines.insert(self.cursor.line, before);
        self.lines.insert(self.cursor.line + 1, after);
        self.cursor.line += 1;
        self.cursor.index = 0;
    }

    /// Delete the character before the cursor (backspace). If there's a
    /// selection, delete the selection instead.
    pub fn backspace(&mut self, extend: bool) {
        if !extend {
            self.anchor = self.cursor;
        }
        if self.has_selection() {
            self.delete_selection();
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
        } else if self.cursor.line > 0 {
            // Join with the previous line.
            let prev_line = self.lines.remove(self.cursor.line - 1);
            let cur_line = self.lines.remove(self.cursor.line - 1);
            let joined = format!("{}{}", prev_line, cur_line);
            self.cursor.line -= 1;
            self.cursor.index = prev_line.len();
            self.lines.insert(self.cursor.line, joined);
        }
    }

    /// Delete the character after the cursor (forward delete). If there's a
    /// selection, delete the selection instead.
    pub fn delete_forward(&mut self, extend: bool) {
        if !extend {
            self.anchor = self.cursor;
        }
        if self.has_selection() {
            self.delete_selection();
            return;
        }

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
        } else if self.cursor.line < self.lines.len() - 1 {
            // Join with the next line.
            let next_line = self.lines.remove(self.cursor.line + 1);
            let cur_line = &mut self.lines[self.cursor.line];
            cur_line.push_str(&next_line);
        }
    }

    /// Check if there's an active selection.
    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    /// Delete the selected region (if any). The selection is defined between
    /// `anchor` and `cursor`, in either order.
    fn delete_selection(&mut self) {
        if !self.has_selection() {
            return;
        }

        let (start, end) = if self.anchor < self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        };

        if start.line == end.line {
            // Selection within a single line.
            let line = &mut self.lines[start.line];
            line.replace_range(start.index..end.index, "");
        } else {
            // Multi-line selection: join the lines.
            let start_line = &self.lines[start.line];
            let end_line = &self.lines[end.line];
            let prefix = start_line[..start.index].to_string();
            let suffix = end_line[end.index..].to_string();
            let joined = format!("{}{}", prefix, suffix);

            // Remove lines from start.line to end.line, then insert the joined line.
            self.lines.drain(start.line..=end.line);
            self.lines.insert(start.line, joined);
        }

        self.cursor = start;
        self.anchor = start;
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
