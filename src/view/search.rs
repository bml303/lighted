//! The find bar's view state: matches, jumping between them, their
//! highlight rectangles and the status-bar text. (The matching itself is in
//! `crate::find`; the key handling in `app::search`.)

use glyphon::Cursor;

use crate::editor::Editor;
use crate::find;
use crate::view::WindowState;
use crate::view::layout::MenuRect;

/// Find-in-file state (Phase 5c). Exists while the find bar is open.
pub(crate) struct FindState {
    /// What the user typed into the find bar.
    pub(crate) query: String,
    /// Every match in the active document, in document order. Recomputed
    /// when the query or the document changes.
    pub(crate) matches: Vec<find::Match>,
    /// Whether typing goes to the find bar (true) or to the document
    /// (false — the bar stays open and matches stay highlighted).
    pub(crate) focused: bool,
    /// The replacement text, when the bar was opened for replace (Ctrl+H).
    pub(crate) replace: Option<String>,
    /// True while typing goes to the replace field rather than the query
    /// (Tab switches). Only meaningful when `replace` is `Some`.
    pub(crate) in_replace: bool,
}

/// Which match a find jump selects, relative to the current selection.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum FindJump {
    /// The match at or after the selection start (used while typing the
    /// query, so the search is incremental and doesn't hop ahead).
    Here,
    Next,
    Prev,
}

impl WindowState {
    /// Recompute the matches for the current query against `editor`.
    pub(crate) fn find_refresh(&mut self, editor: &Editor) {
        if let Some(find) = self.find.as_mut() {
            find.matches = find::find_matches(editor.lines(), &find.query);
        }
    }

    /// Select a match (anchor at its start, cursor at its end) and scroll it
    /// into view. With no matches the selection is left alone.
    pub(crate) fn find_jump(&mut self, editor: &mut Editor, jump: FindJump) {
        let Some(find) = self.find.as_ref() else {
            return;
        };
        let from = editor.anchor.min(editor.cursor);
        let idx = match jump {
            FindJump::Here => find::next_match(&find.matches, from.line, from.index, true),
            // With a selection (normally the current match) step past its
            // start; with a bare cursor a match right at it still counts.
            FindJump::Next => find::next_match(
                &find.matches,
                from.line,
                from.index,
                !editor.has_selection(),
            ),
            FindJump::Prev => find::prev_match(&find.matches, from.line, from.index),
        };
        let Some(m) = idx.map(|i| find.matches[i]) else {
            return;
        };
        editor.clear_extras();
        editor.anchor = Cursor::new(m.line, m.start);
        editor.cursor = Cursor::new(m.line, m.end);
        self.sync_cursor(editor);
        self.views[self.active].text_buffer.shape_until_cursor(
            &mut self.font_system,
            editor.cursor,
            false,
        );
    }

    /// Highlight rectangles for the matches on visible lines.
    pub(crate) fn find_rects(&self) -> Vec<MenuRect> {
        let Some(find) = self.find.as_ref() else {
            return Vec::new();
        };
        // Only lines that are currently laid out can be positioned.
        let mut visible = self.views[self.active]
            .text_buffer
            .layout_runs()
            .map(|run| run.line_i);
        let Some(first) = visible.next() else {
            return Vec::new();
        };
        let last = visible.last().unwrap_or(first);
        let (ox, oy) = self.text_origin();
        let from = find.matches.partition_point(|m| m.line < first);
        let mut out = Vec::new();
        for m in find.matches[from..].iter().take_while(|m| m.line <= last) {
            let start = self.views[self.active]
                .text_buffer
                .cursor_position(&Cursor::new(m.line, m.start));
            let end = self.views[self.active]
                .text_buffer
                .cursor_position(&Cursor::new(m.line, m.end));
            let (Some((x0, y0)), Some((x1, y1))) = (start, end) else {
                continue;
            };
            // A match broken across two rows of a wrapped line is skipped
            // (the current match is still shown by the selection).
            if y0 == y1 && x1 > x0 {
                let rect = (ox + x0, oy + y0, x1 - x0, self.line_height);
                out.extend(self.clip_to_text(self.active, rect));
            }
        }
        out
    }

    /// The find bar's text, shown in the status bar while the bar is open.
    pub(crate) fn find_status(&self, editor: &Editor) -> Option<String> {
        let find = self.find.as_ref()?;
        let caret = |active: bool| if find.focused && active { "▏" } else { "" };
        let count = if find.query.is_empty() && find.replace.is_some() {
            format!(
                "Tab: switch field · Enter: replace · {}: replace all · Esc: close",
                self.replace_all_key
            )
        } else if find.query.is_empty() {
            "Enter: next · Shift+Enter: previous · Esc: close".to_string()
        } else if find.matches.is_empty() {
            "no results".to_string()
        } else {
            let sel_start = editor.anchor.min(editor.cursor);
            let sel_end = editor.anchor.max(editor.cursor);
            let current = find.matches.iter().position(|m| {
                (m.line, m.start) == (sel_start.line, sel_start.index)
                    && (m.line, m.end) == (sel_end.line, sel_end.index)
            });
            match current {
                Some(i) => format!("{} of {}", i + 1, find.matches.len()),
                None => format!("{} results", find.matches.len()),
            }
        };
        let query_caret = caret(!find.in_replace);
        // An accent being typed shows in the field it goes to.
        let pending = |active: bool| {
            if find.focused && active {
                self.preedit.as_str()
            } else {
                ""
            }
        };
        let query = format!("{}{}", find.query, pending(!find.in_replace));
        Some(match &find.replace {
            Some(r) => format!(
                "Find: {query}{query_caret}    Replace: {r}{}{}    {count}",
                pending(find.in_replace),
                caret(find.in_replace)
            ),
            None => format!("Find: {query}{query_caret}    {count}"),
        })
    }
}
