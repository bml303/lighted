//! Indent guides: a thin vertical line at each level of indentation, in
//! the whitespace before a line's text, and through the blank lines of a
//! block, so that what belongs together lines up. The guides of the block
//! the cursor is in are brighter.
//!
//! A level is `indent_width` columns of spaces, or one tab (8 columns, as
//! the text is drawn).

use crate::view::WindowState;

/// The columns a tab advances to the next multiple of, as cosmic-text
/// draws it.
const TAB_COLUMNS: usize = 8;

/// The indentation of a line: how many columns its leading whitespace
/// takes, and how many columns one level is (a tab's, if it starts with
/// one, else `indent_width`). `None` for a blank line.
pub(crate) fn indent(line: &str, indent_width: usize) -> Option<(usize, usize)> {
    let mut columns = 0;
    for c in line.chars() {
        match c {
            ' ' => columns += 1,
            '\t' => columns = (columns / TAB_COLUMNS + 1) * TAB_COLUMNS,
            _ => {
                let level = if line.starts_with('\t') {
                    TAB_COLUMNS
                } else {
                    indent_width.max(1)
                };
                return Some((columns, level));
            }
        }
    }
    None
}

/// The indentation guides go by for line `row`: its own, or for a blank
/// line the lesser of the lines with text above and below it, so that a
/// block's guides run on through its blank lines and stop where it ends.
pub(crate) fn guide_indent(lines: &[String], row: usize, indent_width: usize) -> (usize, usize) {
    if let Some(own) = lines.get(row).and_then(|l| indent(l, indent_width)) {
        return own;
    }
    let of = |r: usize| indent(&lines[r], indent_width);
    let above = (0..row.min(lines.len())).rev().find_map(of);
    let below = (row + 1..lines.len()).find_map(of);
    match (above, below) {
        (Some(a), Some(b)) => a.min(b),
        // At the start or the end of the file: no guides.
        _ => (0, indent_width.max(1)),
    }
}

/// The columns of the guides of a line indented `columns` deep, with
/// levels of `level` columns: one at the start of each level.
pub(crate) fn guide_columns((columns, level): (usize, usize)) -> impl Iterator<Item = usize> {
    (0..columns).step_by(level.max(1))
}

/// The guide of the block line `row` is in, to show brighter: its column,
/// and the first and last line it runs through — the lines around `row`
/// indented deeper than that column. Looked for only as far as `shown`
/// (the first and last line on screen) or `row`, whichever is further:
/// past that, where the guide ends does not show.
pub(crate) fn active_guide(
    lines: &[String],
    row: usize,
    indent_width: usize,
    shown: (usize, usize),
) -> Option<(usize, usize, usize)> {
    let (columns, level) = guide_indent(lines, row, indent_width);
    let column = guide_columns((columns, level)).last()?;
    let inside = |r: usize| guide_indent(lines, r, indent_width).0 > column;
    let first = (shown.0.min(row)..row)
        .rev()
        .take_while(|&r| inside(r))
        .last()
        .unwrap_or(row);
    let last = (row + 1..lines.len().min(shown.1.max(row).saturating_add(1)))
        .take_while(|&r| inside(r))
        .last()
        .unwrap_or(row);
    Some((column, first, last))
}

impl WindowState {
    /// The indent guides of view `idx` that are on screen, as rectangles
    /// with whether each is the active one (of the block the cursor of
    /// the active view is in).
    pub(crate) fn indent_guide_rects(
        &self,
        idx: usize,
        lines: &[String],
        cursor_line: Option<usize>,
        indent_width: usize,
    ) -> Vec<((f32, f32, f32, f32), bool)> {
        let view = &self.views[idx];
        if view.preview_code.is_some() {
            return Vec::new();
        }
        let shown = {
            let mut runs = view.text_buffer.layout_runs().map(|run| run.line_i);
            let first = runs.next().unwrap_or(0);
            (first, runs.last().unwrap_or(first))
        };
        let active = cursor_line.and_then(|row| active_guide(lines, row, indent_width, shown));
        let (ox, oy) = self.text_origin_of(idx);
        let mut rects = Vec::new();
        let mut last_line = None;
        for run in view.text_buffer.layout_runs() {
            // Only a line's first run: a wrapped line goes on at the left
            // edge, where a guide would cross its text.
            if last_line == Some(run.line_i) || run.line_i >= lines.len() {
                continue;
            }
            last_line = Some(run.line_i);
            let row = run.line_i;
            for column in guide_columns(guide_indent(lines, row, indent_width)) {
                let x = ox + column as f32 * self.char_width;
                let rect = (x, oy + run.line_top, 1.0, run.line_height);
                let lit = active
                    .is_some_and(|(c, first, last)| c == column && (first..=last).contains(&row));
                rects.extend(self.clip_to_text(idx, rect).map(|r| (r, lit)));
            }
        }
        rects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: (usize, usize) = (0, usize::MAX);

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn indentation_by_spaces_and_tabs() {
        assert_eq!(indent("    x", 4), Some((4, 4)));
        assert_eq!(indent("x", 4), Some((0, 4)));
        assert_eq!(indent("\t\tx", 4), Some((16, 8)));
        assert_eq!(indent("  \tx", 4), Some((8, 4)));
        assert_eq!(indent("   ", 4), None);
        assert_eq!(indent("", 4), None);
        let columns: Vec<_> = guide_columns((12, 4)).collect();
        assert_eq!(columns, [0, 4, 8]);
        assert_eq!(guide_columns((0, 4)).count(), 0);
    }

    #[test]
    fn blank_lines_take_the_lesser_neighbour() {
        let text = lines("fn f() {\n    if x {\n        a;\n\n    }\n\n    b;\n}");
        assert_eq!(guide_indent(&text, 3, 4), (4, 4)); // before the `}`
        assert_eq!(guide_indent(&text, 5, 4), (4, 4)); // between statements
        assert_eq!(guide_indent(&text, 0, 4), (0, 4));
    }

    #[test]
    fn the_active_guide_is_the_cursors_block() {
        let text = lines("fn f() {\n    if x {\n        a;\n\n        b;\n    }\n    c;\n}");
        // In the `if`: the guide at column 4, through its lines.
        assert_eq!(active_guide(&text, 2, 4, ALL), Some((4, 2, 4)));
        assert_eq!(active_guide(&text, 3, 4, ALL), Some((4, 2, 4)));
        // In the function: column 0, through everything inside it.
        assert_eq!(active_guide(&text, 6, 4, ALL), Some((0, 1, 6)));
        // Only as far as what is shown.
        assert_eq!(active_guide(&text, 6, 4, (4, 5)), Some((0, 4, 6)));
        // Not indented: none.
        assert_eq!(active_guide(&text, 0, 4, ALL), None);
    }
}
