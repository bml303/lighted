//! Code folding: hiding the lines under a line they belong to — a
//! function's body, a block, a list — by indentation.
//!
//! A fold is a header line and the last line it hides: everything after
//! the header that is indented further, so a closing `}` stays in sight.
//! Each view has its own folds. A hidden line is still a line of the
//! view's buffer (lines map 1:1 to the document's, always), but an empty
//! one of no height.
//!
//! Folds follow edits. They open by themselves when a cursor ends up
//! inside one — a jump to a definition, a search match — or its hidden
//! lines are edited from elsewhere.

use glyphon::Cursor;
use glyphon::cosmic_text::{Attrs, AttrsList, BufferLine, LineEnding, Metrics, Shaping};

use crate::editor::PADDING;
use crate::editor::{Change, Editor, LineChange};
use crate::view::WindowState;
use crate::view::doc::{document_line, mark_changed};
use crate::view::layout::{LINE_NUMBER_GAP, TOP_BAR_HEIGHT};

/// The folds of a view.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Folds {
    /// (header line, last hidden line), by header. Folds may be inside
    /// one another; no two have the same header.
    list: Vec<(usize, usize)>,
    /// The hidden lines, as ranges (first, last) that neither overlap
    /// nor touch, in order.
    spans: Vec<(usize, usize)>,
}

impl Folds {
    fn rebuild(&mut self) {
        self.list.sort_unstable();
        self.list.dedup_by_key(|fold| fold.0);
        self.spans.clear();
        for &(header, last) in &self.list {
            match self.spans.last_mut() {
                Some(span) if header < span.1 => span.1 = span.1.max(last),
                _ => self.spans.push((header + 1, last)),
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The range of hidden lines `line` is in, if it is hidden.
    pub(crate) fn span(&self, line: usize) -> Option<(usize, usize)> {
        let at = self.spans.partition_point(|span| span.1 < line);
        self.spans.get(at).copied().filter(|span| span.0 <= line)
    }

    pub(crate) fn hidden(&self, line: usize) -> bool {
        self.span(line).is_some()
    }

    /// The folds, as (header line, last hidden line), by header.
    pub(crate) fn list(&self) -> &[(usize, usize)] {
        &self.list
    }

    /// Is `line` the header of a fold?
    pub(crate) fn header(&self, line: usize) -> bool {
        self.list.binary_search_by_key(&line, |fold| fold.0).is_ok()
    }

    pub(crate) fn add(&mut self, folds: impl IntoIterator<Item = (usize, usize)>) {
        self.list.extend(folds);
        self.rebuild();
    }

    /// Take out the folds for which `gone` says so; they are returned.
    fn remove(&mut self, gone: impl Fn((usize, usize)) -> bool) -> Vec<(usize, usize)> {
        let (removed, kept) = self.list.iter().partition(|fold| gone(**fold));
        self.list = kept;
        self.rebuild();
        removed
    }

    /// The text went through `changes`: folds after an edit move along,
    /// and those with an edited line among the ones they hide open.
    /// Returns the latter, as (header, last line) in the text as it is
    /// now.
    pub(crate) fn follow_all(&mut self, changes: &[Change]) -> Vec<(usize, usize)> {
        let mut opened: Vec<(usize, usize)> = Vec::new();
        if self.list.is_empty() {
            return opened;
        }
        for change in changes {
            let edited = LineChange {
                first: change.start.line,
                old_end: change.old_end.line + 1,
                new_end: change.new_end.line + 1,
            };
            // (What opened earlier is where this change leaves it.)
            let moved = |line: usize| line + edited.new_end - edited.old_end;
            for (header, last) in &mut opened {
                if *last < edited.first {
                    continue;
                }
                if *header >= edited.old_end {
                    *header = moved(*header);
                    *last = moved(*last);
                } else {
                    *header = (*header).min(edited.first);
                    *last = if *last >= edited.old_end {
                        moved(*last)
                    } else {
                        edited.new_end - 1
                    };
                }
            }
            opened.extend(self.follow(&edited));
        }
        opened
    }

    /// `follow_all` for one change, of the lines `edited`.
    fn follow(&mut self, edited: &LineChange) -> Vec<(usize, usize)> {
        let moved = |line: usize| line + edited.new_end - edited.old_end;
        let mut opened = Vec::new();
        self.list.retain_mut(|(header, last)| {
            if *last < edited.first {
                return true; // all of it is before the edit
            }
            if *header + 1 >= edited.old_end {
                // What it hides is after the edit; the header may be the
                // last of the edited lines.
                *header = if *header >= edited.old_end {
                    moved(*header)
                } else {
                    edited.new_end.saturating_sub(1)
                };
                *last = moved(*last);
                return true;
            }
            let end = if *last >= edited.old_end {
                moved(*last)
            } else {
                edited.new_end.saturating_sub(1)
            };
            opened.push(((*header).min(edited.first), end));
            false
        });
        self.rebuild();
        opened
    }
}

/// How far `line` is indented, or `None` for a blank line.
pub(crate) fn indent(line: &str) -> Option<usize> {
    let text = line.trim_start();
    (!text.is_empty()).then(|| line.len() - text.len())
}

/// The last line that folding `lines[header]` hides: the last of the
/// lines after it that are indented further (blank lines between them
/// included). `None` if there is nothing to fold.
pub(crate) fn region(lines: &[String], header: usize) -> Option<usize> {
    let own = indent(lines.get(header)?)?;
    let mut last = None;
    for (at, line) in lines.iter().enumerate().skip(header + 1) {
        match indent(line) {
            Some(depth) if depth > own => last = Some(at),
            Some(_) => break,
            None => {}
        }
    }
    last
}

/// The fold for a cursor on `line`: of the line itself if something can
/// be folded under it, otherwise of the nearest line above that it is
/// under. Headers for which `folded` says so are passed over, so that
/// folding again folds the next block out.
pub(crate) fn fold_around(
    lines: &[String],
    line: usize,
    folded: impl Fn(usize) -> bool,
) -> Option<(usize, usize)> {
    let mut header = line.min(lines.len().checked_sub(1)?);
    // (A blank line counts as indented like the text that follows it.)
    let mut depth = lines[header..].iter().find_map(|line| indent(line))?;
    loop {
        if !folded(header)
            && let Some(last) = region(lines, header)
            && last >= line
        {
            return Some((header, last));
        }
        // On to the line this one is under.
        header = (0..header)
            .rev()
            .find(|at| indent(&lines[*at]).is_some_and(|d| d < depth))?;
        depth = indent(&lines[header])?;
    }
}

/// Every fold there is in `lines`.
pub(crate) fn all_folds(lines: &[String]) -> Vec<(usize, usize)> {
    (0..lines.len())
        .filter_map(|header| Some((header, region(lines, header)?)))
        .collect()
}

/// A hidden line: no text, no height.
pub(crate) fn hidden_line() -> BufferLine {
    let attrs = Attrs::new().metrics(Metrics::new(1.0, 0.0));
    BufferLine::new(
        "",
        LineEnding::default(),
        AttrsList::new(&attrs),
        Shaping::Advanced,
    )
}

impl WindowState {
    /// The folds of view `idx` changed: lay out the lines `first..=last`
    /// again, each as what it is now — hidden or not.
    fn refold(&mut self, idx: usize, editor: &Editor, ranges: &[(usize, usize)]) {
        let view = &mut self.views[idx];
        let lines = editor.lines();
        for &(first, last) in ranges {
            for (row, text) in lines.iter().enumerate().take(last + 1).skip(first) {
                let Some(line) = view.text_buffer.lines.get_mut(row) else {
                    break;
                };
                *line = document_line(
                    text,
                    &view.highlighter,
                    row,
                    &self.theme,
                    &view.hints,
                    &view.folds,
                );
            }
        }
        mark_changed(&mut view.text_buffer);
        view.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.update_scroll_range(idx);
        self.window.request_redraw();
    }

    /// Can the active view fold at all, right now? (Not a preview; and
    /// it must be showing the text the editor holds.)
    fn can_fold(&self, editor: &Editor) -> bool {
        let view = &self.views[self.active];
        view.preview_code.is_none() && view.revision == editor.revision()
    }

    /// Fold what the cursor is in: the block under its line, or else the
    /// block the line is part of. The cursor goes to the fold's header if
    /// it would be hidden. False if there is nothing to fold.
    pub(crate) fn fold_at_cursor(&mut self, editor: &mut Editor) -> bool {
        if !self.can_fold(editor) {
            return false;
        }
        let folds = &self.views[self.active].folds;
        let found = fold_around(editor.lines(), editor.cursor.line, |line| {
            folds.header(line)
        });
        let Some((header, last)) = found else {
            return false;
        };
        self.views[self.active].folds.add([(header, last)]);
        self.leave_folds(editor);
        self.refold(self.active, editor, &[(header + 1, last)]);
        self.sync_cursor(editor);
        true
    }

    /// Open the fold of the cursor's line. False if it has none.
    pub(crate) fn unfold_at_cursor(&mut self, editor: &Editor) -> bool {
        let line = editor.cursor.line;
        let opened = self.views[self.active].folds.remove(|fold| fold.0 == line);
        self.refold(self.active, editor, &opened_lines(&opened));
        !opened.is_empty()
    }

    /// Fold everything that can be folded. False if nothing can.
    pub(crate) fn fold_all(&mut self, editor: &mut Editor) -> bool {
        if !self.can_fold(editor) {
            return false;
        }
        let all = all_folds(editor.lines());
        if all.is_empty() {
            return false;
        }
        let last = editor.lines().len() - 1;
        self.views[self.active].folds.add(all);
        self.leave_folds(editor);
        self.refold(self.active, editor, &[(0, last)]);
        self.sync_cursor(editor);
        true
    }

    /// Open every fold. False if there was none.
    pub(crate) fn unfold_all(&mut self, editor: &Editor) -> bool {
        let opened = self.views[self.active].folds.remove(|_| true);
        self.refold(self.active, editor, &opened_lines(&opened));
        !opened.is_empty()
    }

    /// Move the cursor out of what the active view's folds hide: to the
    /// end of the line the hidden lines are under.
    fn leave_folds(&self, editor: &mut Editor) {
        let folds = &self.views[self.active].folds;
        let hidden = |cursor: &Cursor| folds.span(cursor.line);
        let Some((first, _)) = hidden(&editor.cursor).or(hidden(&editor.anchor)) else {
            if editor
                .extras
                .iter()
                .any(|(c, a)| hidden(c).or(hidden(a)).is_some())
            {
                editor.clear_extras();
            }
            return;
        };
        editor.clear_extras();
        let header = first - 1;
        editor.cursor = Cursor::new(header, editor.lines()[header].len());
        editor.anchor = editor.cursor;
    }

    /// Open the folds of the active view that hide a cursor of `editor`.
    pub(crate) fn reveal_cursors(&mut self, editor: &Editor) {
        let view = &mut self.views[self.active];
        if view.folds.is_empty() {
            return;
        }
        let mut lines = vec![editor.cursor.line, editor.anchor.line];
        lines.extend(editor.extras.iter().flat_map(|(c, a)| [c.line, a.line]));
        lines.retain(|line| view.folds.hidden(*line));
        if lines.is_empty() {
            return;
        }
        let opened = view
            .folds
            .remove(|(header, last)| lines.iter().any(|line| header < *line && *line <= last));
        self.refold(self.active, editor, &opened_lines(&opened));
    }

    /// Where view `idx` shows that lines are folded away: for each fold
    /// header in sight its line, and the top left corner of the mark
    /// after its end.
    fn fold_mark_places(&self, idx: usize) -> Vec<(usize, f32, f32)> {
        let view = &self.views[idx];
        let mut places = Vec::new();
        if view.folds.is_empty() {
            return places;
        }
        let (ox, oy) = self.text_origin_of(idx);
        let mut runs = view.text_buffer.layout_runs().peekable();
        while let Some(run) = runs.next() {
            // (After the last row of the line, if it is wrapped.)
            let more = runs.peek().is_some_and(|next| next.line_i == run.line_i);
            if more || run.line_height <= 0.0 || !view.folds.header(run.line_i) {
                continue;
            }
            // (And after the hints at the line's end, if it has any.)
            let end = run.glyphs.iter().map(|glyph| glyph.end).max().unwrap_or(0);
            let hints: usize = view
                .hints
                .on_line(run.line_i)
                .iter()
                .filter(|hint| hint.index >= end)
                .map(|hint| hint.text.chars().count() + 1)
                .sum();
            let x = ox + run.line_w + (hints + 1) as f32 * self.char_width;
            places.push((run.line_i, x, oy + run.line_top));
        }
        places
    }

    /// The marks that show where view `idx` has lines folded away: after
    /// the end of each header in sight, three dots — as rectangles
    /// `(x, y, w, h)` — in a box, which comes first.
    pub(crate) fn fold_marks(&self, idx: usize) -> Vec<Vec<(f32, f32, f32, f32)>> {
        let (width, height) = (self.char_width, self.line_height);
        let dot = (height / 9.0).round().max(2.0);
        let mut marks = Vec::new();
        for (_, x, y) in self.fold_mark_places(idx) {
            let mut mark = vec![(x, y + height * 0.2, width * 3.0, height * 0.6)];
            for i in 0..3 {
                let center = x + width * (0.75 + 0.75 * i as f32);
                mark.push((center - dot / 2.0, y + height * 0.5 - dot / 2.0, dot, dot));
            }
            // (Whole, or not at all: it may be scrolled out sideways.)
            let clipped: Vec<_> = mark
                .iter()
                .filter_map(|rect| self.clip_to_text(idx, *rect))
                .collect();
            if clipped == mark {
                marks.push(clipped);
            }
        }
        marks
    }

    /// The header whose fold mark is at `(x, y)` in view `idx`, if any.
    pub(crate) fn fold_mark_at(&self, idx: usize, x: f32, y: f32) -> Option<usize> {
        let (width, height) = (self.char_width * 3.0, self.line_height);
        self.fold_mark_places(idx)
            .into_iter()
            .find(|(_, left, top)| {
                (*left..left + width).contains(&x) && (*top..top + height).contains(&y)
            })
            .map(|(line, _, _)| line)
    }

    /// Where view `idx`'s line numbers show a fold: a band behind the
    /// number of each fold's header in sight and of the line after what
    /// it hides (a closing `}` as a rule), as `(header, (x, y, w, h))`.
    fn fold_number_places(&self, idx: usize) -> Vec<(usize, (f32, f32, f32, f32))> {
        let view = &self.views[idx];
        let mut places = Vec::new();
        if view.folds.is_empty() || view.preview_code.is_some() || view.picture.is_some() {
            return places;
        }
        let text_left = self.text_left_of(idx);
        // (From a little before the widest number to a little after it,
        // short of the change marks.)
        let left = text_left - view.line_number_width - self.char_width * 0.4;
        let right = text_left - LINE_NUMBER_GAP + self.char_width * 0.4;
        let (top, bottom) = (TOP_BAR_HEIGHT + PADDING, self.doc_bottom());
        let lines = view.text_buffer.lines.len();
        for &(header, last) in view.folds.list() {
            if view.folds.hidden(header) {
                continue; // inside a fold of its own
            }
            for line in [header, last + 1] {
                if line >= lines || view.folds.hidden(line) {
                    continue;
                }
                let Some((_, line_top)) = view.text_buffer.cursor_position(&Cursor::new(line, 0))
                else {
                    continue; // not shaped: scrolled out of view
                };
                let y0 = (top + line_top).max(top);
                let y1 = (top + line_top + self.line_height).min(bottom);
                if y1 > y0 {
                    places.push((header, (left, y0, right - left, y1 - y0)));
                }
            }
        }
        places
    }

    /// The bands behind the line numbers that show folds in view `idx`
    /// (see `fold_number_places`).
    pub(crate) fn fold_number_rects(&self, idx: usize) -> Vec<(f32, f32, f32, f32)> {
        self.fold_number_places(idx)
            .into_iter()
            .map(|(_, rect)| rect)
            .collect()
    }

    /// The header of the fold whose line number (its header's, or the
    /// line's after it) is at `(x, y)` in view `idx`, if any.
    pub(crate) fn fold_number_at(&self, idx: usize, x: f32, y: f32) -> Option<usize> {
        self.fold_number_places(idx)
            .into_iter()
            .find(|(_, (left, top, w, h))| {
                (*left..left + w).contains(&x) && (*top..top + h).contains(&y)
            })
            .map(|(header, _)| header)
    }

    /// Open the fold under `header` in view `idx`.
    pub(crate) fn unfold_header(&mut self, idx: usize, header: usize, editor: &Editor) {
        let opened = self.views[idx].folds.remove(|fold| fold.0 == header);
        self.refold(idx, editor, &opened_lines(&opened));
    }
}

/// The lines the folds `opened` were hiding.
fn opened_lines(opened: &[(usize, usize)]) -> Vec<(usize, usize)> {
    opened
        .iter()
        .map(|(header, last)| (header + 1, *last))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(String::from).collect()
    }

    const CODE: &str = "\
fn main() {
    if x {
        one();

        two();
    }

    three();
}

fn other() {}";

    #[test]
    fn a_block_is_what_is_indented_further() {
        let lines = lines(CODE);
        assert_eq!(region(&lines, 0), Some(7)); // up to `three();`, not the `}`
        assert_eq!(region(&lines, 1), Some(4)); // the blank line between is in
        assert_eq!(region(&lines, 2), None);
        assert_eq!(region(&lines, 3), None); // a blank line
        assert_eq!(region(&lines, 8), None);
        assert_eq!(region(&lines, 10), None);
        assert_eq!(all_folds(&lines), [(0, 7), (1, 4)]);
    }

    #[test]
    fn the_cursor_folds_its_block_then_the_next_out() {
        let lines = lines(CODE);
        let none = |_| false;
        assert_eq!(fold_around(&lines, 1, none), Some((1, 4)));
        assert_eq!(fold_around(&lines, 2, none), Some((1, 4)));
        assert_eq!(fold_around(&lines, 3, none), Some((1, 4)));
        assert_eq!(fold_around(&lines, 7, none), Some((0, 7)));
        assert_eq!(fold_around(&lines, 6, none), Some((0, 7)));
        // The closing brace of the inner block is part of the outer one.
        assert_eq!(fold_around(&lines, 5, none), Some((0, 7)));
        assert_eq!(fold_around(&lines, 8, none), None);
        assert_eq!(fold_around(&lines, 10, none), None);
        // Already folded: the block around it.
        assert_eq!(fold_around(&lines, 1, |line| line == 1), Some((0, 7)));
        assert_eq!(fold_around(&lines, 0, |line| line == 0), None);
    }

    #[test]
    fn hidden_lines_are_found() {
        let mut folds = Folds::default();
        folds.add([(10, 20), (1, 4), (12, 14), (30, 31)]);
        assert_eq!(folds.spans, [(2, 4), (11, 20), (31, 31)]);
        assert!(!folds.hidden(1) && folds.hidden(2) && folds.hidden(4) && !folds.hidden(5));
        assert!(!folds.hidden(10) && folds.hidden(13) && folds.hidden(20) && !folds.hidden(21));
        assert_eq!(folds.span(13), Some((11, 20)));
        assert!(folds.header(12) && !folds.header(13));
        // Opening the outer fold leaves the inner one.
        assert_eq!(folds.remove(|fold| fold.0 == 10), [(10, 20)]);
        assert_eq!(folds.spans, [(2, 4), (13, 14), (31, 31)]);
    }

    #[test]
    fn folds_follow_edits() {
        let change = |first, old_end, new_end| LineChange {
            first,
            old_end,
            new_end,
        };
        let mut folds = Folds::default();
        folds.add([(1, 4), (10, 20), (12, 14)]);
        // Two lines put in above the second fold.
        assert!(folds.follow(&change(6, 7, 9)).is_empty());
        assert_eq!(folds.list, [(1, 4), (12, 22), (14, 16)]);
        // Typing on a header leaves its fold alone.
        assert!(folds.follow(&change(12, 13, 13)).is_empty());
        assert_eq!(folds.list, [(1, 4), (12, 22), (14, 16)]);
        // A line taken out of the inner fold opens both it is in.
        assert_eq!(folds.follow(&change(15, 17, 16)), [(12, 21), (14, 15)]);
        assert_eq!(folds.list, [(1, 4)]);
        // Lines joined into the header's: the header is the last of them.
        folds.add([(8, 9)]);
        assert!(folds.follow(&change(6, 9, 7)).is_empty());
        assert_eq!(folds.list, [(1, 4), (6, 7)]);
    }
}
