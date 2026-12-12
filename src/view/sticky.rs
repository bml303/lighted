//! Sticky scroll: the lines the top of a pane is inside of — the
//! function, the `impl`, the module — stay in sight at its top while
//! their bodies scroll by.
//!
//! What a line is inside of is told by indentation, as for folding: the
//! nearest line above that is indented less, the nearest above that one
//! indented less again, and so on.

use glyphon::Buffer;

use crate::editor::{Editor, PADDING};
use crate::view::WindowState;
use crate::view::doc::{document_line, mark_changed};
use crate::view::folds::{Folds, indent};
use crate::view::hints::Hints;
use crate::view::layout::TOP_BAR_HEIGHT;

/// The most lines that stick.
const MOST: usize = 5;

/// The lines `lines[line]` is inside of, outermost first.
pub(crate) fn parents(lines: &[String], line: usize) -> Vec<usize> {
    // (A blank line counts as indented like the text that follows it.)
    let Some(mut depth) = lines
        .get(line..)
        .and_then(|rest| rest.iter().find_map(|l| indent(l)))
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for at in (0..line).rev() {
        if depth == 0 {
            break;
        }
        if let Some(own) = indent(&lines[at])
            && own < depth
        {
            found.push(at);
            depth = own;
        }
    }
    found.reverse();
    found
}

/// The lines to stick at the top of a view whose rows show the lines
/// `rows` (from the top; a wrapped line more than once).
///
/// Sticking lines covers as many rows, so what sticks is what the first
/// line left in sight is inside of: the most lines for which that holds.
/// (Near the end of a block the row its header would cover is no longer
/// in it, and the header goes.)
pub(crate) fn sticky_lines(lines: &[String], rows: &[usize]) -> Vec<usize> {
    for count in (1..=MOST.min(rows.len().saturating_sub(1))).rev() {
        let mut inside = parents(lines, rows[count]);
        if inside.len() < count {
            continue;
        }
        inside.truncate(count);
        // (Lines that are where they would stick anyway — nothing has
        // scrolled out — do not.)
        if inside[..] == rows[..count] {
            break;
        }
        return inside;
    }
    Vec::new()
}

impl WindowState {
    /// Bring the lines stuck at the top of view `idx` up to date with
    /// what it shows. Called every frame; does nothing unless the rows at
    /// its top, or the text, changed.
    pub(crate) fn update_sticky(&mut self, idx: usize, editor: &Editor) {
        let view = &self.views[idx];
        let off = !self.sticky_scroll || view.preview_code.is_some() || view.diff.is_some();
        if off {
            let view = &mut self.views[idx];
            view.sticky_lines.clear();
            view.sticky_key = (Vec::new(), u64::MAX);
            return;
        }
        // (Until the view has caught up with the text, what it shows stays.)
        if view.revision != editor.revision() {
            return;
        }
        let rows: Vec<usize> = view
            .text_buffer
            .layout_runs()
            .filter(|run| run.line_height > 0.0)
            .map(|run| run.line_i)
            .take(MOST + 1)
            .collect();
        let key = (rows, editor.revision());
        if key == view.sticky_key {
            return;
        }
        let lines = editor.lines();
        let stuck = sticky_lines(lines, &key.0);
        let view = &mut self.views[idx];
        if stuck != view.sticky_lines || key.1 != view.sticky_key.1 {
            let (hints, folds) = (Hints::default(), Folds::default());
            view.sticky_buffer.lines = stuck
                .iter()
                .map(|row| {
                    document_line(
                        &lines[*row],
                        &view.highlighter,
                        *row,
                        &self.theme,
                        &hints,
                        &folds,
                    )
                })
                .collect();
            mark_changed(&mut view.sticky_buffer);
            view.sticky_buffer
                .shape_until_scroll(&mut self.font_system, false);
            view.sticky_lines = stuck;
        }
        view.sticky_key = key;
    }

    /// How much of view `idx`'s top the stuck lines take, in pixels.
    pub(crate) fn sticky_height(&self, idx: usize) -> f32 {
        self.views[idx].sticky_lines.len() as f32 * self.line_height
    }

    /// The area the stuck lines of view `idx` are drawn on, as `(x, y, w,
    /// h)`, if it has any.
    pub(crate) fn sticky_rect(&self, idx: usize) -> Option<(f32, f32, f32, f32)> {
        let height = self.sticky_height(idx);
        let (pane_x, pane_w) = self.pane_rect(self.panes.of(idx));
        (height > 0.0).then_some((
            pane_x,
            TOP_BAR_HEIGHT,
            pane_w - self.right_gutter(self.panes.of(idx)),
            PADDING + height,
        ))
    }

    /// The line stuck at `(x, y)` in view `idx`, if one is.
    pub(crate) fn sticky_line_at(&self, idx: usize, x: f32, y: f32) -> Option<usize> {
        let (left, top, width, height) = self.sticky_rect(idx)?;
        if !(left..left + width).contains(&x) || !(top..top + height).contains(&y) {
            return None;
        }
        let row = ((y - top - PADDING) / self.line_height).floor().max(0.0) as usize;
        let lines = &self.views[idx].sticky_lines;
        lines.get(row.min(lines.len() - 1)).copied()
    }

    /// The cursor of the active view must not sit under its stuck lines:
    /// scroll up until it is below them.
    pub(crate) fn clear_of_sticky(&mut self, cursor_line: usize) {
        let view = &self.views[self.active];
        let stuck = view.sticky_lines.len();
        if stuck == 0 {
            return;
        }
        let row = view
            .text_buffer
            .layout_runs()
            .filter(|run| run.line_height > 0.0)
            .take(stuck)
            .position(|run| run.line_i == cursor_line);
        if let Some(row) = row {
            self.scroll_by(-((stuck - row) as f32));
        }
    }
}

/// A buffer for the stuck lines of a view: no wrapping, any size.
pub(crate) fn sticky_buffer(
    font_system: &mut glyphon::FontSystem,
    metrics: glyphon::Metrics,
) -> Buffer {
    let mut buffer = Buffer::new(font_system, metrics);
    buffer.set_size(None, None);
    buffer.set_wrap(glyphon::Wrap::None);
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "\
mod a {
    impl X {
        fn one() {
            first();

            second();
        }

        fn two() {
            third();
        }
    }
}
fn top() {}";

    fn lines() -> Vec<String> {
        CODE.split('\n').map(String::from).collect()
    }

    #[test]
    fn a_line_is_inside_the_lines_indented_less() {
        let lines = lines();
        assert_eq!(parents(&lines, 0), Vec::<usize>::new());
        assert_eq!(parents(&lines, 2), [0, 1]);
        assert_eq!(parents(&lines, 3), [0, 1, 2]);
        assert_eq!(parents(&lines, 4), [0, 1, 2]); // blank: like `second();`
        assert_eq!(parents(&lines, 6), [0, 1]); // the closing brace
        assert_eq!(parents(&lines, 9), [0, 1, 8]);
        assert_eq!(parents(&lines, 13), Vec::<usize>::new());
        assert_eq!(parents(&lines, 99), Vec::<usize>::new());
    }

    #[test]
    fn what_sticks_is_what_the_first_line_in_sight_is_in() {
        let lines = lines();
        let rows = |from: usize| (from..lines.len()).collect::<Vec<_>>();
        // At the top nothing is out of sight.
        assert_eq!(sticky_lines(&lines, &rows(0)), Vec::<usize>::new());
        // One line down, `mod a` sticks — over `impl X`, which sticks
        // under it, over `fn one`, which sticks too.
        assert_eq!(sticky_lines(&lines, &rows(1)), [0, 1, 2]);
        assert_eq!(sticky_lines(&lines, &rows(2)), [0, 1, 2]);
        // Near the end of `fn one`, the row its line would cover is no
        // longer in it: it has gone.
        assert_eq!(sticky_lines(&lines, &rows(3)), [0, 1]);
        assert_eq!(sticky_lines(&lines, &rows(5)), [0, 1]);
        assert_eq!(sticky_lines(&lines, &rows(8)), [0, 1]); // `fn two` is as short
        assert_eq!(sticky_lines(&lines, &rows(9)), [0]);
        assert_eq!(sticky_lines(&lines, &rows(11)), Vec::<usize>::new());
        // Past everything: nothing sticks.
        assert_eq!(sticky_lines(&lines, &rows(13)), Vec::<usize>::new());
        assert_eq!(sticky_lines(&lines, &[]), Vec::<usize>::new());
    }
}
