//! Per-document view state. Every open tab has a `DocView` holding what is
//! specific to showing *that* document: its shaped text (and with it the
//! scroll position), its highlighter, its git change markers and the width
//! of its line-number column. Switching tabs just changes which view is
//! drawn — nothing is re-parsed or re-shaped, and each tab keeps its scroll
//! position.
//!
//! A view shows one document — `doc`, an index into `Application::editors`
//! — and a document can have several views (the same file in two panes).
//! Each has its own scroll position and its own cursor: the editor's
//! cursor is that of the view that last had the keyboard (`holds_cursor`),
//! the others keep theirs here and take it along through edits. The
//! functions here are the only ones that add or remove views.

use glyphon::cosmic_text::{Affinity, BufferLine, LineEnding};
use glyphon::{Buffer, Cursor, Metrics, Shaping};

use crate::editor::{Change, Editor, line_change, map_pos};
use crate::git;
use crate::highlight::Highlighter;
use crate::theme::Theme;
use crate::view::WindowState;
use crate::view::folds::{Folds, hidden_line};
use crate::view::hints::Hints;
use crate::view::layout::{LINE_NUMBER_GAP, LINE_NUMBER_MIN_DIGITS};
use crate::view::style::line_attrs;

pub(crate) struct DocView {
    /// The document shown: an index into `Application::editors`.
    pub(crate) doc: usize,
    /// This view's cursor and selection anchor. For the active view they
    /// mirror the editor's.
    pub(crate) cursor: Cursor,
    pub(crate) anchor: Cursor,
    /// The editor's cursor is this view's (see the module docs). True for
    /// at most one view of a document.
    pub(crate) holds_cursor: bool,
    /// A preliminary tab (title in italics): opened by a single click in
    /// the file tree, to look at a file. The next file opened that way
    /// takes its place. Editing the document, or a double click on the
    /// file or the tab, makes the tab a lasting one.
    pub(crate) transient: bool,
    /// The document's shaped text. Also owns the scroll position.
    pub(crate) text_buffer: Buffer,
    /// Syntax highlighter (tree-sitter) for the document's language. Holds
    /// the syntax tree, which is updated edit by edit.
    pub(crate) highlighter: Highlighter,
    /// The revision of the editor's text that `text_buffer` and
    /// `highlighter` show (see `Editor::revision`).
    pub(crate) revision: u64,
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
    /// The line numbers: one row per *visible* layout row (blank for the
    /// continuation rows of a wrapped line), rebuilt only when
    /// `line_number_key` — the visible rows + the cursor's line — changes.
    pub(crate) line_number_buffer: Buffer,
    pub(crate) line_number_key: (Vec<Option<usize>>, usize),
    /// Screen y offset (relative to the text origin) of the first row.
    pub(crate) line_number_top: f32,
    /// Set if this view shows a Markdown preview rather than a document's
    /// own text (see `view::preview`): for each line, whether it is part
    /// of a code block.
    pub(crate) preview_code: Option<Vec<bool>>,
    /// Set if this view shows a file's changes (see `app::diff`): for each
    /// line what it is, and its line number in the file.
    pub(crate) diff: Option<Vec<(git::DiffKind, Option<usize>)>>,
    /// The inlay hints (see `view::hints`), the text that shows them over
    /// the document's — one row per visible row — what that text is, and
    /// where its first row goes.
    pub(crate) hints: Hints,
    pub(crate) hint_buffer: Buffer,
    pub(crate) hint_key: String,
    pub(crate) hint_top: f32,
    /// The lines folded away (see `view::folds`).
    pub(crate) folds: Folds,
    /// The lines stuck at the top (see `view::sticky`), their text, and
    /// what they were worked out for: the rows at the top, and the text's
    /// revision.
    pub(crate) sticky_lines: Vec<usize>,
    pub(crate) sticky_buffer: Buffer,
    pub(crate) sticky_key: (Vec<usize>, u64),
    /// Set if the document is a picture or a PDF (see `view::picture`).
    pub(crate) picture: Option<crate::view::picture::PictureView>,
    /// The document is bytes shown as hex (see `media`): its rows are
    /// never wrapped, whatever the setting.
    pub(crate) hex: bool,
}

/// Digits the line-number column needs for a document of `n_lines` lines.
pub(crate) fn line_number_digits(n_lines: usize) -> usize {
    n_lines.max(1).to_string().len().max(LINE_NUMBER_MIN_DIGITS)
}

/// The attributes of document line `row`: its colors, and the gaps its
/// hints go into.
fn row_attrs(
    text: &str,
    highlighter: &Highlighter,
    row: usize,
    theme: &Theme,
    hints: &Hints,
) -> glyphon::cosmic_text::AttrsList {
    let mut attrs = line_attrs(highlighter.line(row), theme);
    hints.spread(&mut attrs, row, text);
    attrs
}

/// One document line as a cosmic-text line.
fn buffer_line(
    text: &str,
    highlighter: &Highlighter,
    row: usize,
    theme: &Theme,
    hints: &Hints,
) -> BufferLine {
    BufferLine::new(
        text,
        LineEnding::default(),
        row_attrs(text, highlighter, row, theme, hints),
        Shaping::Advanced,
    )
}

/// Document line `row` as the view shows it: a line of no height if it
/// is folded away.
pub(crate) fn document_line(
    text: &str,
    highlighter: &Highlighter,
    row: usize,
    theme: &Theme,
    hints: &Hints,
    folds: &Folds,
) -> BufferLine {
    if folds.hidden(row) {
        hidden_line()
    } else {
        buffer_line(text, highlighter, row, theme, hints)
    }
}

/// Make sure `buffer` notices that its lines were changed directly: it
/// only looks at them again once one of its own setters has run, so the
/// scroll position is set away and back.
pub(crate) fn mark_changed(buffer: &mut Buffer) {
    let scroll = buffer.scroll();
    let mut nudged = scroll;
    nudged.horizontal += 1.0;
    buffer.set_scroll(nudged);
    buffer.set_scroll(scroll);
}

/// Replace `buffer`'s contents with `editor`'s text, highlighted from
/// scratch. Afterwards the buffer has exactly one line per editor line, so
/// every editor cursor is a valid buffer cursor. The scroll position stays.
///
/// The lines are built here rather than by `Buffer::set_text`, which would
/// drop a trailing empty line (text ending in a line break yields no final
/// empty paragraph there) — and a cursor on that line would then panic in
/// `shape_until_cursor`.
pub(crate) fn set_document_text(
    buffer: &mut Buffer,
    highlighter: &mut Highlighter,
    editor: &Editor,
    theme: &Theme,
    hints: &Hints,
    folds: &Folds,
) {
    highlighter.reset(editor.lines());
    buffer.lines = editor
        .lines()
        .iter()
        .enumerate()
        .map(|(row, text)| document_line(text, highlighter, row, theme, hints, folds))
        .collect();
    mark_changed(buffer);
}

/// Bring `buffer` and `highlighter` up to date after `changes`, which must
/// be everything that happened to `editor`'s text since they were last in
/// step with it. Only the lines that were edited, or whose colors changed,
/// are touched: every other line keeps its shaping and layout.
pub(crate) fn update_document_text(
    buffer: &mut Buffer,
    highlighter: &mut Highlighter,
    editor: &Editor,
    theme: &Theme,
    changes: &[Change],
    hints: &mut Hints,
    folds: &mut Folds,
) {
    let Some(edited) = line_change(changes) else {
        return;
    };
    hints.follow(changes);
    // (Folds with an edited line among those they hide open.)
    let opened = folds.follow_all(changes);
    let lines = editor.lines();
    let rows = highlighter.update(changes, lines);

    // Make the buffer the right length first, adding or dropping lines at
    // the end of the edited range so the lines after it keep their caches…
    let (old_len, new_len) = (edited.old_end - edited.first, edited.new_end - edited.first);
    let keep = edited.first + old_len.min(new_len);
    buffer.lines.splice(
        keep..edited.old_end,
        (keep..edited.new_end)
            .map(|row| document_line(&lines[row], highlighter, row, theme, hints, folds)),
    );
    debug_assert_eq!(buffer.lines.len(), lines.len());

    // …then refresh every line that may look different. `set_text` leaves a
    // line alone when neither its text nor its colors changed.
    for row in rows.into_iter().flatten() {
        if folds.hidden(row) {
            continue;
        }
        buffer.lines[row].set_text(
            &lines[row],
            LineEnding::default(),
            row_attrs(&lines[row], highlighter, row, theme, hints),
        );
    }
    for (header, last) in opened {
        for row in header + 1..=last.min(lines.len() - 1) {
            buffer.lines[row] = document_line(&lines[row], highlighter, row, theme, hints, folds);
        }
    }
    mark_changed(buffer);
}

impl WindowState {
    /// Build the view for `editor`: shaped, highlighted and sized for pane
    /// `pane`, scrolled to the top.
    fn build_view(&mut self, editor: &Editor, doc: usize, pane: usize) -> DocView {
        let mut text_buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(self.font_size, self.line_height),
        );
        let digits = line_number_digits(editor.lines().len());
        let line_number_width = digits as f32 * self.char_width + LINE_NUMBER_GAP;
        text_buffer.set_size(
            Some(self.text_width_in(pane, line_number_width)),
            Some(self.text_viewport_height()),
        );
        let hex = editor
            .binary
            .as_ref()
            .is_some_and(|b| matches!(b.content, crate::media::Content::Hex { .. }));
        text_buffer.set_wrap(if hex {
            glyphon::Wrap::None
        } else {
            self.wrap()
        });

        // Same metrics as the document, so the rows line up 1:1.
        let mut line_number_buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(self.font_size, self.line_height),
        );
        line_number_buffer.set_size(None, None);

        let mut hint_buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(self.font_size, self.line_height),
        );
        hint_buffer.set_size(None, None);

        let mut highlighter = Highlighter::new(editor.colored_path(), &self.theme);
        let hints = Hints::default();
        let folds = Folds::default();
        set_document_text(
            &mut text_buffer,
            &mut highlighter,
            editor,
            &self.theme,
            &hints,
            &folds,
        );
        text_buffer.shape_until_scroll(&mut self.font_system, false);

        let gutter_lines = self.gutter_of_new_view(doc, editor);
        DocView {
            doc,
            cursor: editor.cursor,
            anchor: editor.anchor,
            holds_cursor: !self.views.iter().any(|view| view.doc == doc),
            transient: false,
            text_buffer,
            highlighter,
            revision: editor.revision(),
            gutter_lines,
            wheel_accum: 0.0,
            max_scroll: 0,
            line_number_digits: digits,
            line_number_width,
            line_number_buffer,
            line_number_key: (Vec::new(), usize::MAX),
            line_number_top: 0.0,
            preview_code: None,
            diff: editor.diff.as_ref().map(|diff| diff.rows.clone()),
            hints,
            hint_buffer,
            hint_key: String::new(),
            hint_top: 0.0,
            folds,
            sticky_lines: Vec::new(),
            sticky_buffer: crate::view::sticky::sticky_buffer(
                &mut self.font_system,
                Metrics::new(self.font_size, self.line_height),
            ),
            sticky_key: (Vec::new(), u64::MAX),
            picture: None,
            hex,
        }
    }

    /// Add a view of `editor`, which is document `doc`. It becomes a tab
    /// of the focused pane; its index is returned.
    pub(crate) fn add_view(&mut self, editor: &Editor, doc: usize) -> usize {
        let pane = self.focused_pane();
        let view = self.build_view(editor, doc, pane);
        self.views.push(view);
        let idx = self.views.len() - 1;
        self.panes.add(pane, idx);
        self.update_scroll_range(idx);
        idx
    }

    /// The views showing document `doc`.
    pub(crate) fn views_of(&self, doc: usize) -> Vec<usize> {
        (0..self.views.len())
            .filter(|v| self.views[*v].doc == doc)
            .collect()
    }

    /// The document the active view shows.
    pub(crate) fn active_doc(&self) -> usize {
        self.views[self.active].doc
    }

    /// Document `doc` was removed from `Application::editors`: the ones
    /// after it moved down one index.
    pub(crate) fn doc_removed(&mut self, doc: usize) {
        for view in &mut self.views {
            if view.doc > doc {
                view.doc -= 1;
            }
        }
    }

    /// Bring view `idx` up to date with its document, if it is not: the
    /// text was edited through another view (or reloaded from disk). A
    /// cursor of its own is carried through the changes.
    pub(crate) fn sync_stale_view(&mut self, idx: usize, editor: &Editor) {
        let view = &mut self.views[idx];
        if view.preview_code.is_some() {
            return;
        }
        if view.holds_cursor {
            if idx != self.active {
                (view.cursor, view.anchor) = (editor.cursor, editor.anchor);
            }
        } else if view.revision != editor.revision() {
            let changes = editor.changes_since(view.revision).unwrap_or(&[]);
            let moved = |cursor: Cursor| {
                let pos = changes.iter().fold(cursor.into(), map_pos);
                editor.clamp_cursor(Cursor::new(pos.line, pos.index))
            };
            (view.cursor, view.anchor) = (moved(view.cursor), moved(view.anchor));
        }
        if view.revision == editor.revision() {
            return;
        }
        self.update_line_number_width(idx, editor.lines().len());
        self.sync_view_text(idx, editor);
        self.views[idx]
            .text_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.update_scroll_range(idx);
        self.window.request_redraw();
    }

    /// `sync_stale_view` for every view but the active one, which the
    /// editing code keeps current itself.
    pub(crate) fn sync_background_views(&mut self, editors: &[Editor]) {
        for idx in 0..self.views.len() {
            if idx != self.active {
                self.sync_stale_view(idx, &editors[self.views[idx].doc]);
            }
        }
    }

    /// View `idx` is getting the keyboard: make the editor's cursor its
    /// cursor. The view that had it keeps a copy.
    pub(crate) fn take_cursor(&mut self, idx: usize, editor: &mut Editor) {
        self.sync_stale_view(idx, editor);
        if self.views[idx].holds_cursor {
            return;
        }
        let doc = self.views[idx].doc;
        for view in &mut self.views {
            if view.doc == doc && view.holds_cursor {
                (view.cursor, view.anchor) = (editor.cursor, editor.anchor);
                view.holds_cursor = false;
            }
        }
        // (The additional cursors were the other view's.)
        editor.clear_extras();
        let view = &mut self.views[idx];
        editor.cursor = editor.clamp_cursor(view.cursor);
        editor.anchor = editor.clamp_cursor(view.anchor);
        view.holds_cursor = true;
    }

    /// Drop the view of a removed editor. Returns the document now shown
    /// in its place (see `Panes::remove`).
    pub(crate) fn remove_view(&mut self, idx: usize) -> usize {
        self.views.remove(idx);
        // A drag of a view's minimap or scrollbar names the view by its
        // number, which is now another view's, or none's.
        self.minimap_drag = None;
        self.scrollbar_drag = None;
        let panes = self.panes.list.len();
        let next = self.panes.remove(idx);
        if self.panes.list.len() != panes {
            self.reflow_text(); // a pane went away: the others are wider
        }
        next
    }

    /// Replace view `idx` with a fresh one, for when its editor was replaced
    /// by a different document.
    pub(crate) fn reset_view(&mut self, idx: usize, editor: &Editor) {
        let doc = self.views[idx].doc;
        self.views[idx] = self.build_view(editor, doc, self.panes.of(idx));
        self.views[idx].holds_cursor = true;
        self.update_scroll_range(idx);
    }

    /// Document `doc` changed its file name (Save As): pick the
    /// highlighter for the new name and re-color the text in its views.
    /// Scroll positions are kept.
    /// The theme or the document font changed: color and shape every
    /// document again, and everything else that carries colors.
    pub(crate) fn restyle(&mut self, editors: &[Editor]) {
        for (doc, editor) in editors.iter().enumerate() {
            self.rehighlight_doc(doc, editor);
        }
        self.reshape_sidebar();
        self.rebuild_tabs(editors);
        self.window.request_redraw();
    }

    pub(crate) fn rehighlight_doc(&mut self, doc: usize, editor: &Editor) {
        for idx in self.views_of(doc) {
            if idx == 0 && self.first_view_pending {
                continue; // laid out once the settings are in force
            }
            self.views[idx].highlighter = Highlighter::new(editor.colored_path(), &self.theme);
            self.resync_view_text(idx, editor, true);
        }
        // (Its name may be another now: Save As.)
        self.ask_gutter(doc, editor);
    }

    /// Bring view `idx` up to date with `editor`'s text, by applying the
    /// changes made since the view last saw it. Costs nothing when there
    /// are none.
    pub(crate) fn sync_view_text(&mut self, idx: usize, editor: &Editor) {
        self.resync_view_text(idx, editor, false);
    }

    /// The rows of the diff document `doc` changed: its views tint and
    /// number their lines anew.
    pub(crate) fn set_diff_rows(&mut self, doc: usize, editor: &Editor) {
        for idx in self.views_of(doc) {
            self.views[idx].diff = editor.diff.as_ref().map(|diff| diff.rows.clone());
            self.views[idx].line_number_key.1 = usize::MAX; // number again
        }
        self.window.request_redraw();
    }

    /// The backgrounds of the added and removed lines visible in diff
    /// view `idx`: one rectangle per row across the pane, and whether the
    /// line was added.
    pub(crate) fn diff_rects(&self, idx: usize) -> Vec<((f32, f32, f32, f32), bool)> {
        let view = &self.views[idx];
        let Some(rows) = view.diff.as_ref() else {
            return Vec::new();
        };
        let (_, oy) = self.text_origin_of(idx);
        let (pane_x, pane_w) = self.pane_rect(self.panes.of(idx));
        view.text_buffer
            .layout_runs()
            .filter_map(|run| {
                let added = match rows.get(run.line_i)?.0 {
                    git::DiffKind::Added => true,
                    git::DiffKind::Removed => false,
                    git::DiffKind::Context => return None,
                };
                let rect = (pane_x, oy + run.line_top, pane_w, run.line_height);
                Some((rect, added))
            })
            .collect()
    }

    /// `sync_view_text`, or with `from_scratch` a full rebuild. A rebuild
    /// also happens when the editor no longer has the changes on record.
    fn resync_view_text(&mut self, idx: usize, editor: &Editor, from_scratch: bool) {
        let view = &mut self.views[idx];
        if view.preview_code.is_some() {
            return; // a preview's text is set by `set_preview` alone
        }
        let changes = editor
            .changes_since(view.revision)
            .filter(|_| !from_scratch);
        view.hints.em = self.char_width / self.font_size;
        match changes {
            Some([]) => return,
            Some(changes) => update_document_text(
                &mut view.text_buffer,
                &mut view.highlighter,
                editor,
                &self.theme,
                changes,
                &mut view.hints,
                &mut view.folds,
            ),
            None => {
                // (Hints for a text there is no way back to are void, and
                // so are folds.)
                if !from_scratch {
                    view.hints = Hints::default();
                    view.folds = Folds::default();
                }
                set_document_text(
                    &mut view.text_buffer,
                    &mut view.highlighter,
                    editor,
                    &self.theme,
                    &view.hints,
                    &view.folds,
                )
            }
        }
        view.revision = editor.revision();
        view.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.update_scroll_range(idx);
    }
}

/// `cursor` as cosmic-text's motions need it. The editor keeps only
/// (line, index), but cosmic-text finds a cursor's row by its affinity
/// too: `Before` is after the glyph that ends at the index, `After` is
/// before the one that starts there. Where a wrapped line drops the space
/// it breaks at, the next row's start is the end of no glyph, and a
/// `Before` cursor there is taken to be at the line's start — so that Down
/// led to the same place again, and Up skipped the first row.
pub(crate) fn motion_cursor(
    buffer: &mut Buffer,
    font_system: &mut glyphon::FontSystem,
    cursor: Cursor,
) -> Cursor {
    let Some(rows) = buffer.line_layout(font_system, cursor.line) else {
        return cursor;
    };
    let (mut ends, mut starts) = (false, false);
    for glyph in rows.iter().flat_map(|row| row.glyphs.iter()) {
        ends |= glyph.end == cursor.index;
        starts |= glyph.start == cursor.index;
    }
    let affinity = if starts && !ends {
        Affinity::After
    } else {
        Affinity::Before
    };
    Cursor::new_with_affinity(cursor.line, cursor.index, affinity)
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
        set_document_text(
            &mut buffer,
            &mut highlighter,
            &editor,
            &theme,
            &Hints::default(),
            &Folds::default(),
        );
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

    /// Whatever was edited, updating a buffer change by change must leave
    /// the same lines — text and colors — as building it from scratch.
    #[test]
    fn incremental_updates_match_a_rebuilt_buffer() {
        let theme = Theme::default();
        let mut font_system = FontSystem::new();
        let mut editor = Editor::new_empty();
        editor.paste("fn main() {\n    let s = \"hi\";\n    // done\n}\n");
        editor.source = Some("x.rs".into());
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(400.0), Some(60.0));
        let mut highlighter = Highlighter::new(editor.source.as_deref(), &theme);
        set_document_text(
            &mut buffer,
            &mut highlighter,
            &editor,
            &theme,
            &Hints::default(),
            &Folds::default(),
        );
        buffer.shape_until_scroll(&mut font_system, false);

        let edits: [&dyn Fn(&mut Editor); 9] = [
            &|e| e.type_text("/*"),
            &|e| e.insert_newline(),
            &|e| e.paste("fn two() {}\n\nfn three() {}\n"),
            &|e| {
                e.undo();
            },
            &|e| e.backspace(),
            &|e| {
                e.set_cursor(1, 0, false);
                e.set_cursor(3, 2, true);
                e.backspace();
            },
            &|e| {
                e.move_line(1);
            },
            &|e| {
                e.select_all();
                e.indent();
            },
            &|e| {
                // Delete a whole line that equals its neighbour.
                e.select_all();
                e.paste("same\nsame\nsame");
                e.set_cursor(1, 0, false);
                e.set_cursor(2, 0, true);
                e.backspace();
            },
        ];
        for (i, edit) in edits.iter().enumerate() {
            let seen = editor.revision();
            edit(&mut editor);
            let changes = editor.changes_since(seen).unwrap();
            let mut hints = Hints::default();
            update_document_text(
                &mut buffer,
                &mut highlighter,
                &editor,
                &theme,
                changes,
                &mut hints,
                &mut Folds::default(),
            );
            // Must not panic, wherever the cursor ended up.
            let cursor = Cursor::new(editor.cursor.line, editor.cursor.index);
            buffer.shape_until_cursor(&mut font_system, cursor, false);

            let mut fresh = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
            let mut fresh_highlighter = Highlighter::new(editor.source.as_deref(), &theme);
            set_document_text(
                &mut fresh,
                &mut fresh_highlighter,
                &editor,
                &theme,
                &Hints::default(),
                &Folds::default(),
            );
            assert_eq!(buffer.lines.len(), fresh.lines.len(), "edit {i}");
            for (row, (line, expected)) in buffer.lines.iter().zip(&fresh.lines).enumerate() {
                assert_eq!(line.text(), expected.text(), "edit {i} row {row}");
                assert!(
                    line.attrs_list() == expected.attrs_list(),
                    "edit {i} row {row}: colors differ"
                );
            }
        }
    }

    /// Not a correctness test: prints what a keystroke costs on a large
    /// document, rebuilt from scratch and updated in place. Run with
    /// `cargo test --release sync_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn sync_timing() {
        let theme = Theme::default();
        let source = include_str!("mod.rs");
        let mut editor = Editor::new_empty();
        // ~20k lines of Rust.
        let copies = 20_000 / source.lines().count() + 1;
        editor.paste(&source.repeat(copies));
        editor.source = Some("big.rs".into());
        editor.set_cursor(editor.lines().len() / 2, 0, false);
        let mut font_system = FontSystem::new();
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(900.0), Some(600.0));
        let mut highlighter = Highlighter::new(editor.source.as_deref(), &theme);
        set_document_text(
            &mut buffer,
            &mut highlighter,
            &editor,
            &theme,
            &Hints::default(),
            &Folds::default(),
        );
        buffer.shape_until_scroll(&mut font_system, false);
        let rounds = 20;

        let start = std::time::Instant::now();
        for _ in 0..rounds {
            editor.type_text("x");
            set_document_text(
                &mut buffer,
                &mut highlighter,
                &editor,
                &theme,
                &Hints::default(),
                &Folds::default(),
            );
            buffer.shape_until_scroll(&mut font_system, false);
        }
        let full = start.elapsed().as_secs_f64() * 1000.0 / rounds as f64;

        let start = std::time::Instant::now();
        for _ in 0..rounds {
            let seen = editor.revision();
            editor.type_text("x");
            let changes = editor.changes_since(seen).unwrap();
            let mut hints = Hints::default();
            update_document_text(
                &mut buffer,
                &mut highlighter,
                &editor,
                &theme,
                changes,
                &mut hints,
                &mut Folds::default(),
            );
            buffer.shape_until_scroll(&mut font_system, false);
        }
        let incremental = start.elapsed().as_secs_f64() * 1000.0 / rounds as f64;

        println!(
            "{} lines, per keystroke: {full:.2} ms from scratch, {incremental:.3} ms incremental",
            editor.lines().len(),
        );
    }

    /// Without word wrap a long line stays one row, and keeping the cursor
    /// in view scrolls the text sideways (which `text_origin_of` relies on).
    #[test]
    fn without_wrap_the_view_follows_the_cursor_sideways() {
        let mut font_system = FontSystem::new();
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(200.0), Some(100.0));
        let long = "word ".repeat(40);
        buffer.set_text(&long, &glyphon::Attrs::new(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut font_system, false);
        assert!(buffer.layout_runs().count() > 1); // wrapped

        buffer.set_wrap(glyphon::Wrap::None);
        buffer.shape_until_scroll(&mut font_system, false);
        assert_eq!(buffer.layout_runs().count(), 1);
        assert_eq!(buffer.scroll().horizontal, 0.0);
        buffer.shape_until_cursor(&mut font_system, Cursor::new(0, long.len()), false);
        let scrolled = buffer.scroll().horizontal;
        assert!(scrolled > 0.0);
        // Positions are not shifted by the scroll: we do that ourselves.
        let (x, _) = buffer.cursor_position(&Cursor::new(0, long.len())).unwrap();
        assert!((x - scrolled - 200.0).abs() < 1.0, "{x} {scrolled}");
        buffer.shape_until_cursor(&mut font_system, Cursor::new(0, 0), false);
        assert_eq!(buffer.scroll().horizontal, 0.0);
    }
    #[test]
    fn folded_lines_take_no_room_and_follow_edits() {
        use glyphon::cosmic_text::Motion;
        let theme = Theme::default();
        let mut editor = Editor::new_empty();
        editor.paste("fn a() {\n    one();\n    two();\n}\nfn b() {\n    three();\n}");
        let mut font_system = FontSystem::new();
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(400.0), Some(200.0));
        let mut highlighter = Highlighter::new(None, &theme);
        let mut hints = Hints::default();
        let mut folds = Folds::default();
        folds.add([(0, 2)]);
        set_document_text(
            &mut buffer,
            &mut highlighter,
            &editor,
            &theme,
            &hints,
            &folds,
        );
        buffer.shape_until_scroll(&mut font_system, false);
        let shown = |buffer: &Buffer| -> Vec<(usize, f32)> {
            buffer
                .layout_runs()
                .filter(|run| run.line_height > 0.0)
                .map(|run| (run.line_i, run.line_top))
                .collect()
        };
        assert_eq!(buffer.lines.len(), 7);
        assert_eq!(
            shown(&buffer),
            [(0, 0.0), (3, 20.0), (4, 40.0), (5, 60.0), (6, 80.0)]
        );
        // A click below the header lands on the line after the fold.
        assert_eq!(buffer.hit(5.0, 30.0).map(|hit| hit.line), Some(3));
        // From the edge of the fold, a step up or down leaves it.
        let step = |buffer: &mut Buffer, font_system: &mut FontSystem, line, motion| {
            buffer
                .cursor_motion(font_system, Cursor::new(line, 0), None, motion)
                .map(|(cursor, _)| cursor.line)
        };
        assert_eq!(step(&mut buffer, &mut font_system, 1, Motion::Up), Some(0));
        assert_eq!(
            step(&mut buffer, &mut font_system, 2, Motion::Down),
            Some(3)
        );

        // Typing below the fold leaves it; the lines stay hidden.
        let revision = editor.revision();
        editor.set_cursor(5, 4, false);
        editor.type_text("x");
        editor.set_cursor(0, 8, false);
        editor.type_text(" ");
        let changes = editor.changes_since(revision).unwrap().to_vec();
        update_document_text(
            &mut buffer,
            &mut highlighter,
            &editor,
            &theme,
            &changes,
            &mut hints,
            &mut folds,
        );
        buffer.shape_until_scroll(&mut font_system, false);
        assert!(folds.hidden(1) && folds.hidden(2));
        assert_eq!(shown(&buffer).len(), 5);
        assert_eq!(buffer.lines[1].text(), "");

        // An edit among the hidden lines opens the fold.
        let revision = editor.revision();
        editor.set_cursor(2, 0, false);
        editor.type_text("\n");
        let changes = editor.changes_since(revision).unwrap().to_vec();
        update_document_text(
            &mut buffer,
            &mut highlighter,
            &editor,
            &theme,
            &changes,
            &mut hints,
            &mut folds,
        );
        buffer.shape_until_scroll(&mut font_system, false);
        assert!(folds.is_empty());
        assert_eq!(shown(&buffer).len(), 8);
        for (row, line) in editor.lines().iter().enumerate() {
            assert_eq!(buffer.lines[row].text(), line);
        }
    }

    /// The patched cosmic-text (vendor/cosmic-text/LIGHTED.md) shapes each
    /// word looking only at the spans that overlap it: they must be
    /// exactly the ones a scan of every span would have found.
    #[test]
    fn spans_overlapping_finds_what_a_full_scan_finds() {
        use glyphon::cosmic_text::{Attrs, AttrsList, Color};
        let base = Attrs::new();
        let mut list = AttrsList::new(&base);
        for start in (0..100).step_by(10) {
            list.add_span(
                start..start + 5,
                &base.clone().color(Color::rgb(start as u8, 0, 0)),
            );
        }
        let starts = |lo: usize, hi: usize| -> Vec<usize> {
            list.spans_overlapping(lo..hi)
                .map(|(r, _)| r.start)
                .collect()
        };
        assert_eq!(starts(12, 33), [10, 20, 30]);
        assert!(starts(5, 10).is_empty()); // between two spans
        assert_eq!(starts(4, 5), [0]); // the last byte of one
        assert_eq!(starts(93, 200), [90]);
        assert!(starts(95, 200).is_empty()); // just past the last
        for (lo, hi) in [(0, 100), (3, 4), (17, 61), (99, 100)] {
            let scanned: Vec<usize> = list
                .spans_iter()
                .filter(|(r, _)| r.start < hi && lo < r.end)
                .map(|(r, _)| r.start)
                .collect();
            assert_eq!(starts(lo, hi), scanned);
        }
    }

    /// Down and Up go through every row of a wrapped line, also where the
    /// break drops a space (so that a row starts where no glyph ends).
    #[test]
    fn up_and_down_pass_through_the_rows_of_a_wrapped_line() {
        use glyphon::cosmic_text::Motion;
        let mut font_system = FontSystem::new();
        let text = format!("first\n{}\nlast", "word ".repeat(40));
        for width in [150.0, 200.0, 333.0, 500.0] {
            let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
            buffer.set_size(Some(width), Some(400.0));
            buffer.set_text(&text, &glyphon::Attrs::new(), Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut font_system, false);
            let rows: Vec<usize> = buffer
                .line_layout(&mut font_system, 1)
                .unwrap()
                .iter()
                .map(|row| row.glyphs[0].start)
                .collect();
            assert!(rows.len() > 2, "{width}");
            // As the editor does it: only (line, index) are kept.
            let mut step = |cursor: Cursor, motion| {
                let from = motion_cursor(&mut buffer, &mut font_system, cursor);
                let (to, _) = buffer
                    .cursor_motion(&mut font_system, from, None, motion)
                    .unwrap();
                Cursor::new(to.line, to.index)
            };
            let mut cursor = Cursor::new(0, 0);
            for &start in &rows {
                cursor = step(cursor, Motion::Down);
                assert_eq!(cursor, Cursor::new(1, start), "{width}");
            }
            assert_eq!(step(cursor, Motion::Down), Cursor::new(2, 0), "{width}");
            for &start in rows.iter().rev().skip(1) {
                cursor = step(cursor, Motion::Up);
                assert_eq!(cursor, Cursor::new(1, start), "{width}");
            }
            assert_eq!(step(cursor, Motion::Up), Cursor::new(0, 0), "{width}");
        }
    }
}
