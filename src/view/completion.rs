//! The completion popup's view state: the entries a language server
//! offered, the ones matching what has been typed since, the selection, and
//! the popup's place under the cursor. (When to ask, and what picking an
//! entry does, is in `app::completion`.)

use glyphon::{Attrs, Buffer, Cursor, Family, Metrics, Shaping};

use crate::command::fuzzy_score;
use crate::lsp::CompletionItem;
use crate::view::WindowState;
use crate::view::layout::{
    MENU_FONT, MENU_PADDING_X, MENU_ROW_HEIGHT, MenuRect, STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT,
};

/// How many entries are listed at once; the rest scroll.
const ROWS: usize = 10;
/// The widest a row gets, in characters; longer ones are cut.
const MAX_COLUMNS: usize = 72;
/// The widest the label column gets, in characters.
const MAX_LABEL_COLUMNS: usize = 40;
/// Space between the box's edge and its rows.
const PAD: f32 = 4.0;

/// The popup while it is open.
pub(crate) struct Completion {
    /// Everything the server offered.
    items: Vec<CompletionItem>,
    /// The entries matching what is typed, best first: indices into `items`.
    shown: Vec<usize>,
    /// Index into `shown` of the highlighted entry, and of the first row
    /// listed (the list scrolls to keep the selection visible).
    pub(crate) selected: usize,
    pub(crate) top: usize,
    /// Where the word being completed starts; the popup hangs below it.
    anchor: Cursor,
    /// Characters in the widest row, as last shaped.
    columns: usize,
}

/// The `items` matching `prefix` — the part of the word typed so far — as
/// indices, best first. An entry matches if the prefix's characters appear
/// in its filter text in order, ignoring case. Entries that start with the
/// prefix come first (exact case before any case); within each group the
/// server's order (`sort_text`) stands.
pub(crate) fn matching(items: &[CompletionItem], prefix: &str) -> Vec<usize> {
    let lower = prefix.to_lowercase();
    let mut shown: Vec<usize> = (0..items.len())
        .filter(|&i| fuzzy_score(prefix, &items[i].filter_text).is_some())
        .collect();
    shown.sort_by_key(|&i| {
        let text = &items[i].filter_text;
        let rank = if text.starts_with(prefix) {
            0
        } else if text.to_lowercase().starts_with(&lower) {
            1
        } else {
            2
        };
        (rank, &items[i].sort_text, &items[i].label)
    });
    shown
}

/// `text` cut to `columns` characters, the last one an ellipsis if
/// anything was cut.
fn fit(text: &str, columns: usize) -> String {
    if text.chars().count() <= columns {
        return text.to_string();
    }
    let kept: String = text.chars().take(columns.saturating_sub(1)).collect();
    format!("{kept}…")
}

impl WindowState {
    /// Show `items` for the word starting at `anchor`, of which `prefix`
    /// has been typed. Closes the popup instead if nothing matches.
    pub(crate) fn show_completion(
        &mut self,
        items: Vec<CompletionItem>,
        anchor: Cursor,
        prefix: &str,
    ) {
        self.completion = Some(Completion {
            items,
            shown: Vec::new(),
            selected: 0,
            top: 0,
            anchor,
            columns: 0,
        });
        self.filter_completion(anchor, prefix);
    }

    /// More (or less) of the word has been typed: narrow the open popup to
    /// what still matches, or close it if nothing does. `anchor` is where
    /// the word starts now.
    pub(crate) fn filter_completion(&mut self, anchor: Cursor, prefix: &str) {
        let Some(completion) = self.completion.as_mut() else {
            return;
        };
        completion.shown = matching(&completion.items, prefix);
        completion.anchor = anchor;
        completion.selected = 0;
        completion.top = 0;
        if completion.shown.is_empty() {
            self.close_completion();
        } else {
            self.rebuild_completion();
        }
    }

    pub(crate) fn close_completion(&mut self) {
        if self.completion.take().is_some() {
            self.window.request_redraw();
        }
    }

    /// Move the selection by `delta` rows, wrapping around.
    pub(crate) fn move_completion(&mut self, delta: i32) {
        let Some(completion) = self.completion.as_mut() else {
            return;
        };
        let n = completion.shown.len() as i32;
        completion.selected = (completion.selected as i32 + delta).rem_euclid(n.max(1)) as usize;
        self.rebuild_completion();
    }

    /// Select the listed row `row` (0 = first visible).
    pub(crate) fn select_completion_row(&mut self, row: usize) {
        if let Some(completion) = self.completion.as_mut()
            && completion.top + row < completion.shown.len()
        {
            completion.selected = completion.top + row;
            self.rebuild_completion();
        }
    }

    /// The highlighted entry.
    pub(crate) fn selected_completion(&self) -> Option<&CompletionItem> {
        let completion = self.completion.as_ref()?;
        completion
            .items
            .get(*completion.shown.get(completion.selected)?)
    }

    /// Re-shape the popup's text: one row per listed entry — its label
    /// and, in a second column, its detail. Also scrolls the list so the
    /// selection is visible.
    fn rebuild_completion(&mut self) {
        let Some(completion) = self.completion.as_mut() else {
            return;
        };
        if completion.selected < completion.top {
            completion.top = completion.selected;
        } else if completion.selected >= completion.top + ROWS {
            completion.top = completion.selected + 1 - ROWS;
        }
        let listed: Vec<&CompletionItem> = completion
            .shown
            .iter()
            .skip(completion.top)
            .take(ROWS)
            .map(|&i| &completion.items[i])
            .collect();
        let label_width = listed
            .iter()
            .map(|item| item.label.chars().count())
            .max()
            .unwrap_or(0)
            .min(MAX_LABEL_COLUMNS);
        let rows: Vec<String> = listed
            .iter()
            .map(|item| {
                let label = fit(&item.label, MAX_LABEL_COLUMNS);
                // A detail is one line here, whatever the server sent.
                let detail = item.detail.as_deref().and_then(|d| d.lines().next());
                match detail {
                    Some(detail) => fit(&format!("{label:<label_width$}  {detail}"), MAX_COLUMNS),
                    None => label,
                }
            })
            .collect();
        completion.columns = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);

        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
        );
        buffer.set_size(None, None);
        buffer.set_text(
            &rows.join("\n"),
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut self.font_system, false);
        self.completion_buffer = buffer;
        self.window.request_redraw();
    }

    /// Screen-space geometry of the open popup: the whole box, and one rect
    /// per listed row. The box hangs below the start of the word being
    /// completed — or sits above it when there is no room below. `None`
    /// when the popup is closed or that position is scrolled out of view.
    pub(crate) fn completion_geometry(&self) -> Option<(MenuRect, Vec<MenuRect>)> {
        let completion = self.completion.as_ref()?;
        let (ox, oy) = self.text_origin();
        let (cx, cy) = self.views[self.active]
            .text_buffer
            .cursor_position(&completion.anchor)?;
        let listed = (completion.shown.len() - completion.top).min(ROWS);
        let char_width = self.char_width * MENU_FONT / self.font_size;
        let w = completion.columns as f32 * char_width + 2.0 * MENU_PADDING_X;
        let h = listed as f32 * MENU_ROW_HEIGHT + 2.0 * PAD;

        // Line the entries' text up with the word, but stay in the window.
        let x = (ox + cx - MENU_PADDING_X)
            .min(self.width() - w - 4.0)
            .max(0.0);
        let below = oy + cy + self.line_height;
        let above = oy + cy - h;
        let fits_below = below + h <= self.height() - STATUS_BAR_HEIGHT;
        let y = if fits_below || above < TOP_BAR_HEIGHT {
            below
        } else {
            above
        };
        let rows = (0..listed)
            .map(|i| (x, y + PAD + i as f32 * MENU_ROW_HEIGHT, w, MENU_ROW_HEIGHT))
            .collect();
        Some(((x, y, w, h), rows))
    }

    /// Which listed row (0 = first visible) is at `(x, y)`, if any.
    pub(crate) fn completion_row_at(&self, x: f32, y: f32) -> Option<usize> {
        let (_, rows) = self.completion_geometry()?;
        rows.iter()
            .position(|(rx, ry, rw, rh)| x >= *rx && x < rx + rw && y >= *ry && y < ry + rh)
    }

    /// Where the popup's text goes: the top-left corner of its first row.
    pub(crate) fn completion_text_origin(&self) -> Option<(f32, f32)> {
        let ((x, y, _, _), _) = self.completion_geometry()?;
        Some((x + MENU_PADDING_X, y + PAD))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, sort: &str) -> CompletionItem {
        CompletionItem {
            label: label.to_string(),
            detail: None,
            sort_text: sort.to_string(),
            filter_text: label.to_string(),
            new_text: label.to_string(),
            snippet: false,
            edit_start: None,
        }
    }

    #[test]
    fn entries_are_filtered_and_ordered_by_what_was_typed() {
        let items = [
            item("is_empty", "3"),
            item("push", "1"),
            item("Push", "0"),
            item("pop", "2"),
            item("append", "4"),
        ];
        let labels = |prefix: &str| -> Vec<&str> {
            matching(&items, prefix)
                .into_iter()
                .map(|i| items[i].label.as_str())
                .collect()
        };
        // Nothing typed: everything, in the server's order.
        assert_eq!(labels(""), ["Push", "push", "pop", "is_empty", "append"]);
        // Prefix matches first (exact case, then any case), then the rest
        // that contain the letters in order.
        assert_eq!(labels("p"), ["push", "pop", "Push", "is_empty", "append"]);
        assert_eq!(labels("pu"), ["push", "Push"]);
        assert_eq!(labels("Pu"), ["Push", "push"]);
        assert_eq!(labels("ie"), ["is_empty"]);
        assert!(labels("xyz").is_empty());
    }

    #[test]
    fn long_rows_are_cut_with_an_ellipsis() {
        assert_eq!(fit("short", 10), "short");
        assert_eq!(fit("exactly_10", 10), "exactly_10");
        assert_eq!(fit("more_than_ten", 10), "more_than…");
    }
}
