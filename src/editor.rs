//! Editor state for the zedlite Phase 1 spike.
//!
//! This is intentionally minimal. Phase 1 only needs to hold the text to
//! display plus a trivial cursor position. Later phases grow this into a real
//! document model (rope-backed buffer, selections, undo/redo, etc.).

/// Margin (in physical pixels) between the window edge and the text.
pub const PADDING: f32 = 16.0;

pub struct Editor {
    /// The text currently shown in the editor.
    pub text: String,
    /// File this text came from, if any (used for the window title).
    pub source: Option<String>,
    /// Cursor position, 0-based (line, column). A placeholder for Phase 1;
    /// real cursor movement arrives in Phase 2.
    #[allow(dead_code)]
    pub cursor_line: usize,
    #[allow(dead_code)]
    pub cursor_col: usize,
    /// Font metrics used when shaping.
    pub font_size: f32,
    pub line_height: f32,
}

impl Editor {
    /// Build the editor from an optional file path. If the path is missing or
    /// unreadable, fall back to a welcome message so the spike always runs.
    pub fn load(path: Option<&str>) -> Self {
        let (text, source) = match path {
            Some(p) => match std::fs::read_to_string(p) {
                Ok(contents) => (contents, Some(p.to_string())),
                Err(err) => (
                    format!("zedlite could not read '{p}':\n\n{err}"),
                    Some(p.to_string()),
                ),
            },
            None => (Self::welcome_text(), None),
        };

        Self {
            text,
            source,
            cursor_line: 0,
            cursor_col: 0,
            font_size: 18.0,
            line_height: 26.0,
        }
    }

    fn welcome_text() -> String {
        let mut s = String::new();
        s.push_str("zedlite — Phase 1 spike\n");
        s.push_str("\n");
        s.push_str("This text is shaped by cosmic-text and drawn to a wgpu surface\n");
        s.push_str("through glyphon (swash rasterization + a GPU glyph atlas).\n");
        s.push_str("\n");
        s.push_str("Usage:\n");
        s.push_str("  zedlite            -> show this message\n");
        s.push_str("  zedlite <file>     -> open a file\n");
        s.push_str("\n");
        s.push_str("// A little Rust, because why not:\n");
        s.push_str("fn main() {\n");
        s.push_str("    println!(\"hello from a hand-rolled editor\");\n");
        s.push_str("}\n");
        s
    }
}
