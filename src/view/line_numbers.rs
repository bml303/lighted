//! The line-number column left of the document text.

use glyphon::{Color, Shaping};

use crate::view::WindowState;
use crate::view::doc::line_number_digits;
use crate::view::layout::LINE_NUMBER_GAP;
use crate::view::style::base_attrs;

impl WindowState {
    /// Size view `idx`'s line-number column for a document of `n_lines`
    /// lines. When the digit count changes (9 → 10 → 100 … lines) the text
    /// origin moves, so the document is re-flowed.
    pub(crate) fn update_line_number_width(&mut self, idx: usize, n_lines: usize) {
        let digits = line_number_digits(n_lines);
        if digits == self.views[idx].line_number_digits || self.views[idx].preview_code.is_some() {
            return;
        }
        self.views[idx].line_number_digits = digits;
        self.views[idx].line_number_width = digits as f32 * self.char_width + LINE_NUMBER_GAP;
        self.views[idx].line_number_key.1 = usize::MAX; // force a rebuild (padding changed)
        self.reflow_text();
    }

    /// Rebuild view `idx`'s line numbers to match the rows currently
    /// visible in its text buffer; `cursor_line` is drawn brighter. Called
    /// every frame; does nothing unless the visible rows or that line
    /// changed.
    pub(crate) fn update_line_numbers(&mut self, idx: usize, cursor_line: usize) {
        // One entry per visible layout row: `Some(line)` on the first row of
        // a document line, `None` on the continuation rows of a wrapped line.
        let mut rows: Vec<Option<usize>> = Vec::new();
        let mut top = 0.0;
        // (Lines folded away take no room: they have no row.)
        let runs = self.views[idx].text_buffer.layout_runs();
        for run in runs.filter(|run| run.line_height > 0.0) {
            if rows.is_empty() {
                top = run.line_top;
            }
            let first_row = run.glyphs.iter().map(|g| g.start).min().unwrap_or(0) == 0;
            rows.push(first_row.then_some(run.line_i));
        }
        let view = &mut self.views[idx];
        if view.preview_code.is_some() {
            return; // a preview has no line numbers
        }
        view.line_number_top = top;
        if view.line_number_key.0 == rows && view.line_number_key.1 == cursor_line {
            return;
        }

        // Right-aligned numbers; the cursor's line is drawn in the full
        // foreground color, the rest dimmed toward the background.
        // (A diff numbers its lines as the file does; removed lines get a
        // minus sign.)
        let digits = view.line_number_digits;
        let diff = view.diff.as_ref();
        let labels: Vec<String> = rows
            .iter()
            .map(|row| match (row, diff) {
                (Some(line), Some(diff)) => match diff.get(*line) {
                    Some((_, Some(number))) => format!("{:>digits$}\n", number + 1),
                    _ => format!("{:>digits$}\n", "-"),
                },
                (Some(line), None) => format!("{:>digits$}\n", line + 1),
                (None, _) => "\n".to_string(),
            })
            .collect();
        let base = base_attrs(&self.theme);
        let (fg, bg) = (self.theme.foreground, self.theme.background);
        let mix = |a: u8, b: u8| ((a as f32) * 0.45 + (b as f32) * 0.55) as u8;
        let dim = base.clone().color(Color::rgb(
            mix(fg.0, bg.0),
            mix(fg.1, bg.1),
            mix(fg.2, bg.2),
        ));
        let spans = labels.iter().zip(&rows).map(|(label, row)| {
            let current = *row == Some(cursor_line);
            (
                label.as_str(),
                if current { base.clone() } else { dim.clone() },
            )
        });
        view.line_number_buffer
            .set_rich_text(spans, &base, Shaping::Advanced, None);
        view.line_number_buffer
            .shape_until_scroll(&mut self.font_system, false);
        view.line_number_key = (rows, cursor_line);
    }
}
