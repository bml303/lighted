//! Per-document view state. Every open tab has a `DocView` holding what is
//! specific to showing *that* document: its shaped text (and with it the
//! scroll position), its highlighter, its git change markers and the width
//! of its line-number column. Switching tabs just changes which view is
//! drawn — nothing is re-parsed or re-shaped, and each tab keeps its scroll
//! position.
//!
//! `WindowState::views` is parallel to `Application::editors`: view `i`
//! shows editor `i`. The functions here are the only ones that add or remove
//! views, and `app::tabs` calls them wherever it adds or removes an editor.

use glyphon::cosmic_text::{AttrsList, BufferLine, LineEnding};
use glyphon::{Buffer, Metrics, Shaping};

use crate::editor::Editor;
use crate::git;
use crate::highlight::Highlighter;
use crate::theme::Theme;
use crate::view::WindowState;
use crate::view::layout::{LINE_NUMBER_GAP, LINE_NUMBER_MIN_DIGITS};
use crate::view::style::{base_attrs, rich_text};

pub(crate) struct DocView {
    /// The document's shaped text. Also owns the scroll position.
    pub(crate) text_buffer: Buffer,
    /// Syntax highlighter (tree-sitter) for the document's language.
    /// Re-parses the document on each text sync.
    pub(crate) highlighter: Highlighter,
    /// 0-based line indices that differ from HEAD, for the change gutter.
    /// Recomputed on tab switch and after save.
    pub(crate) gutter_lines: Vec<usize>,
    /// Fractional remainder of vertical scroll, in lines — accumulates small
    /// trackpad deltas until a whole line scrolls.
    pub(crate) wheel_accum: f32,
    /// The largest scroll line: the first line of the last page, given how
    /// the document's last lines wrap. Kept current by
    /// `WindowState::update_scroll_range`.
    pub(crate) max_scroll: usize,
    /// Digits the line-number column reserves for this document, and the
    /// resulting width in pixels (digits × monospace advance +
    /// `LINE_NUMBER_GAP`).
    pub(crate) line_number_digits: usize,
    pub(crate) line_number_width: f32,
}

/// Digits the line-number column needs for a document of `n_lines` lines.
pub(crate) fn line_number_digits(n_lines: usize) -> usize {
    n_lines.max(1).to_string().len().max(LINE_NUMBER_MIN_DIGITS)
}

/// Which lines of `editor`'s file differ from git HEAD (empty for untitled
/// documents and files outside a repository).
pub(crate) fn changed_lines(editor: &Editor) -> Vec<usize> {
    let Some(source) = editor.source.as_deref() else {
        return Vec::new(); // untitled document: no git history
    };
    let path = std::path::Path::new(source);
    let Some(root) = git::repo_root(path) else {
        return Vec::new(); // not in a repository
    };
    let Ok(rel) = path.strip_prefix(&root) else {
        return Vec::new();
    };
    git::changed_lines(&root, &rel.to_string_lossy())
}

/// Replace `buffer`'s contents with `editor`'s text, highlighted. Afterwards
/// the buffer has exactly one line per editor line, so every editor cursor
/// is a valid buffer cursor.
///
/// That needs one correction: cosmic-text drops a trailing empty line (text
/// ending in a line break yields no final empty paragraph), so a document
/// whose last line is empty would come out one line short — and a cursor on
/// that line would panic in `shape_until_cursor`. The missing line is added
/// back here.
pub(crate) fn set_document_text(
    buffer: &mut Buffer,
    highlighter: &mut Highlighter,
    editor: &Editor,
    theme: &Theme,
) {
    let text = editor.text();
    let spans = highlighter.highlight(&text);
    let base = base_attrs(theme);
    buffer.set_rich_text(
        rich_text(&text, spans, theme),
        &base,
        Shaping::Advanced,
        None,
    );
    while buffer.lines.len() < editor.lines().len() {
        buffer.lines.push(BufferLine::new(
            "",
            LineEnding::default(),
            AttrsList::new(&base),
            Shaping::Advanced,
        ));
    }
    debug_assert_eq!(buffer.lines.len(), editor.lines().len());
}

impl WindowState {
    /// Build the view for `editor`: shaped, highlighted and sized for the
    /// current window, scrolled to the top.
    fn build_view(&mut self, editor: &Editor) -> DocView {
        let mut text_buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(self.font_size, self.line_height),
        );
        let digits = line_number_digits(editor.lines().len());
        let line_number_width = digits as f32 * self.char_width + LINE_NUMBER_GAP;
        text_buffer.set_size(
            Some(self.text_width_for(line_number_width)),
            Some(self.text_viewport_height()),
        );

        let mut highlighter = Highlighter::new(editor.source.as_deref(), &self.theme);
        set_document_text(&mut text_buffer, &mut highlighter, editor, &self.theme);
        text_buffer.shape_until_scroll(&mut self.font_system, false);

        DocView {
            text_buffer,
            highlighter,
            gutter_lines: changed_lines(editor),
            wheel_accum: 0.0,
            max_scroll: 0,
            line_number_digits: digits,
            line_number_width,
        }
    }

    /// Append the view for a newly added editor (which must be the last one
    /// in `Application::editors`).
    pub(crate) fn add_view(&mut self, editor: &Editor) {
        let view = self.build_view(editor);
        self.views.push(view);
        self.update_scroll_range(self.views.len() - 1);
    }

    /// Drop the view of a removed editor.
    pub(crate) fn remove_view(&mut self, idx: usize) {
        self.views.remove(idx);
    }

    /// Replace view `idx` with a fresh one, for when its editor was replaced
    /// by a different document.
    pub(crate) fn reset_view(&mut self, idx: usize, editor: &Editor) {
        self.views[idx] = self.build_view(editor);
        self.update_scroll_range(idx);
    }

    /// The document behind view `idx` changed its file name (Save As): pick
    /// the highlighter for the new name and re-color the text. Scroll
    /// position is kept.
    pub(crate) fn rehighlight_view(&mut self, idx: usize, editor: &Editor) {
        self.views[idx].highlighter = Highlighter::new(editor.source.as_deref(), &self.theme);
        self.sync_view_text(idx, editor);
        self.views[idx].gutter_lines = changed_lines(editor);
    }

    /// Push `editor`'s current text into view `idx` (re-highlighting it),
    /// keeping the scroll position: `set_rich_text` resets the buffer's
    /// scroll to the top, so it is saved and restored around the call —
    /// otherwise every keystroke would snap the view back to line 1.
    pub(crate) fn sync_view_text(&mut self, idx: usize, editor: &Editor) {
        let view = &mut self.views[idx];
        let scroll = view.text_buffer.scroll();
        set_document_text(
            &mut view.text_buffer,
            &mut view.highlighter,
            editor,
            &self.theme,
        );
        view.text_buffer.set_scroll(scroll);
        view.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.update_scroll_range(idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphon::{Cursor, FontSystem};

    /// Shape `text` (opened as a file named `name`) and return the buffer's
    /// line count, after checking a cursor on the last line is usable.
    fn buffer_lines(name: Option<&str>, text: &str) -> usize {
        let theme = Theme::default();
        let mut editor = Editor::new_empty();
        editor.paste(text);
        editor.source = name.map(String::from);
        let mut font_system = FontSystem::new();
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(400.0), Some(200.0));
        let mut highlighter = Highlighter::new(editor.source.as_deref(), &theme);
        set_document_text(&mut buffer, &mut highlighter, &editor, &theme);
        // This is the call that used to panic ("invalid cursor") when the
        // document ended with an empty line.
        let last = Cursor::new(editor.lines().len() - 1, 0);
        buffer.shape_until_cursor(&mut font_system, last, false);
        assert_eq!(buffer.lines.len(), editor.lines().len());
        buffer.lines.len()
    }

    #[test]
    fn trailing_empty_line_is_kept() {
        // Plain text (one span) and Rust (several spans) take different
        // paths through cosmic-text; both must keep the last empty line.
        assert_eq!(buffer_lines(None, "fn\n"), 2);
        assert_eq!(buffer_lines(Some("x.rs"), "fn\n"), 2);
        assert_eq!(buffer_lines(Some("x.rs"), "fn main() {\n"), 2);
        assert_eq!(buffer_lines(None, "\n"), 2);
        assert_eq!(buffer_lines(None, "\n\n"), 3);
    }

    #[test]
    fn ordinary_documents_keep_their_line_count() {
        assert_eq!(buffer_lines(None, ""), 1);
        assert_eq!(buffer_lines(Some("x.rs"), "fn a() {}\n    let x = 1;"), 2);
        assert_eq!(buffer_lines(None, "a\n\nb"), 3);
    }
}
