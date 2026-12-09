//! Inlay hints: what the language server adds to the text for the reader
//! — the type of a variable, the name of a parameter — drawn between the
//! characters of a line.
//!
//! The document's text is not touched, and neither are positions in it:
//! the character in front of a hint is given extra letter spacing, as
//! wide as the hint, and the hint is drawn into that gap by a second text
//! buffer laid over the document's (one row per visible row, the hints at
//! their columns). A hint at the end of a line needs no gap.

use std::ops::Range;

use glyphon::cosmic_text::{AttrsList, AttrsOwned, Wrap};
use glyphon::{Buffer, Color, Shaping};

use crate::editor::{Change, Editor, Pos, map_pos};
use crate::view::WindowState;
use crate::view::doc::mark_changed;
use crate::view::style::{base_attrs, line_attrs};

/// Hints longer than this many characters are cut short.
const LONGEST: usize = 48;

/// A hint: the text to show in front of byte `index` of line `line`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hint {
    pub(crate) line: usize,
    pub(crate) index: usize,
    pub(crate) text: String,
}

/// The hints of a view's document, in document order.
#[derive(Default)]
pub(crate) struct Hints {
    pub(crate) list: Vec<Hint>,
    /// The revision of the text the server gave them for (`None`: they
    /// are to be asked for).
    pub(crate) revision: Option<u64>,
    /// The width of one character of the document font, in em.
    pub(crate) em: f32,
}

impl Hints {
    /// The hints on `line`.
    pub(crate) fn on_line(&self, line: usize) -> &[Hint] {
        let start = self.list.partition_point(|hint| hint.line < line);
        let end = self.list.partition_point(|hint| hint.line <= line);
        &self.list[start..end]
    }

    /// The gaps line `line`, whose text is `text`, needs: the character
    /// in front of each hint, and the extra space after it in em. (None
    /// for a hint at the start or the end of the line: the first has no
    /// character in front of it and is not shown, the second needs none.)
    pub(crate) fn gaps(&self, line: usize, text: &str) -> Vec<(Range<usize>, f32)> {
        let mut gaps: Vec<(Range<usize>, f32)> = Vec::new();
        for hint in self.on_line(line) {
            if hint.index == 0 || hint.index >= text.len() || !text.is_char_boundary(hint.index) {
                continue;
            }
            let width = hint.text.chars().count() as f32 * self.em;
            match gaps.last_mut() {
                Some((range, em)) if range.end == hint.index => *em += width,
                _ => {
                    let before = text[..hint.index]
                        .chars()
                        .next_back()
                        .map_or(1, char::len_utf8);
                    gaps.push((hint.index - before..hint.index, width));
                }
            }
        }
        gaps
    }

    /// Add this line's gaps to its attributes.
    pub(crate) fn spread(&self, attrs: &mut AttrsList, line: usize, text: &str) {
        for (range, em) in self.gaps(line, text) {
            let spaced = AttrsOwned::new(&attrs.get_span(range.start).letter_spacing(em));
            attrs.add_span(range, &spaced.as_attrs());
        }
    }

    /// The text changed: the hints move with it, until the server gives
    /// new ones.
    pub(crate) fn follow(&mut self, changes: &[Change]) {
        if self.list.is_empty() {
            return;
        }
        for hint in &mut self.list {
            let at = changes
                .iter()
                .fold(Pos::new(hint.line, hint.index), map_pos);
            (hint.line, hint.index) = (at.line, at.index);
        }
        self.list.sort_by_key(|hint| (hint.line, hint.index));
    }
}

/// `text` as a hint shows it: one line, not too long.
pub(crate) fn hint_text(text: &str) -> String {
    if text.chars().count() <= LONGEST {
        return text.to_string();
    }
    let mut short: String = text.chars().take(LONGEST - 1).collect();
    short.push('…');
    // (The space the server wanted after it stays.)
    if text.ends_with(' ') {
        short.push(' ');
    }
    short
}

/// The text that shows `hints` over `buffer`, whose lines are `lines` and
/// whose characters are `width` wide: one row per visible row, each hint
/// at its column. Also where the first row is, from the buffer's top.
fn overlay_text(buffer: &Buffer, hints: &Hints, lines: &[String], width: f32) -> (String, f32) {
    let mut text = String::new();
    let mut top = 0.0;
    if hints.list.is_empty() {
        return (text, top);
    }
    // (Lines folded away take no room: they have no row.)
    let runs = buffer.layout_runs().filter(|run| run.line_height > 0.0);
    for (row, run) in runs.enumerate() {
        if row == 0 {
            top = run.line_top;
        }
        let len = lines.get(run.line_i).map_or(0, String::len);
        // The last row of a wrapped line is the one its end is on.
        let last_row = run.glyphs.iter().map(|g| g.end).max().unwrap_or(0) >= len;
        let mut columns = 0;
        for hint in hints.on_line(run.line_i) {
            let chars = hint.text.chars().count();
            let x = if hint.index >= len {
                // After the line's end, a space apart.
                last_row.then_some(run.line_w + if len > 0 { width } else { 0.0 })
            } else {
                // In the gap after the character in front of it.
                run.glyphs
                    .iter()
                    .find(|glyph| glyph.end == hint.index)
                    .map(|glyph| glyph.x + glyph.w - chars as f32 * width)
            };
            let Some(x) = x else {
                continue;
            };
            let column = ((x / width).round().max(0.0) as usize).max(columns);
            text.extend(std::iter::repeat_n(' ', column - columns));
            text.push_str(&hint.text);
            columns = column + chars;
        }
        text.push('\n');
    }
    (text, top)
}

impl WindowState {
    /// Give view `idx` the hints `list`, which the server made for the
    /// text `editor` holds now — the text the view must be showing. Only
    /// the lines whose gaps change are laid out again.
    pub(crate) fn set_hints(&mut self, idx: usize, list: Vec<Hint>, editor: &Editor) {
        let em = self.char_width / self.font_size;
        let view = &mut self.views[idx];
        debug_assert_eq!(view.revision, editor.revision());
        let new = Hints {
            list,
            revision: Some(editor.revision()),
            em,
        };
        let old = std::mem::replace(&mut view.hints, new);
        let mut lines: Vec<usize> = old
            .list
            .iter()
            .chain(&view.hints.list)
            .map(|h| h.line)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        let mut changed = false;
        for line in lines {
            let Some(text) = editor.lines().get(line) else {
                continue;
            };
            if old.gaps(line, text) == view.hints.gaps(line, text) || view.folds.hidden(line) {
                continue;
            }
            let mut attrs = line_attrs(view.highlighter.line(line), &self.theme);
            view.hints.spread(&mut attrs, line, text);
            if let Some(buffer_line) = view.text_buffer.lines.get_mut(line) {
                buffer_line.set_attrs_list(attrs);
                changed = true;
            }
        }
        if changed {
            mark_changed(&mut view.text_buffer);
            view.text_buffer
                .shape_until_scroll(&mut self.font_system, false);
            self.update_scroll_range(idx);
        }
        self.window.request_redraw();
    }

    /// Rebuild the text laid over view `idx` to show its hints on the
    /// rows now visible. Called every frame; does nothing unless what it
    /// would show changed.
    pub(crate) fn update_hint_overlay(&mut self, idx: usize, editor: &Editor) {
        let width = self.char_width.max(1.0);
        let view = &self.views[idx];
        // (Until the view has caught up with the text, what it shows stays.)
        if view.revision != editor.revision() {
            return;
        }
        let (text, top) = overlay_text(&view.text_buffer, &view.hints, editor.lines(), width);
        let view = &mut self.views[idx];
        view.hint_top = top;
        if text == view.hint_key {
            return;
        }
        // Dimmed toward the background, like the line numbers.
        let (fg, bg) = (self.theme.foreground, self.theme.background);
        let mix = |a: u8, b: u8| ((a as f32) * 0.5 + (b as f32) * 0.5) as u8;
        let attrs = base_attrs(&self.theme).color(Color::rgb(
            mix(fg.0, bg.0),
            mix(fg.1, bg.1),
            mix(fg.2, bg.2),
        ));
        view.hint_buffer.set_wrap(Wrap::None);
        view.hint_buffer.set_size(None, None);
        view.hint_buffer
            .set_text(&text, &attrs, Shaping::Advanced, None);
        view.hint_buffer
            .shape_until_scroll(&mut self.font_system, false);
        view.hint_key = text;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphon::cosmic_text::{BufferLine, LineEnding};
    use glyphon::{Attrs, Cursor, Family, FontSystem, Metrics};

    fn hint(line: usize, index: usize, text: &str) -> Hint {
        Hint {
            line,
            index,
            text: text.to_string(),
        }
    }

    #[test]
    fn a_gap_is_the_width_of_its_hints() {
        let hints = Hints {
            list: vec![
                hint(0, 0, "start"),
                hint(1, 5, ": u8"),
                hint(1, 14, "count: "),
                hint(1, 14, "x"),
                hint(1, 17, "end"),
                hint(2, 3, "é"),
            ],
            revision: None,
            em: 0.5,
        };
        assert!(hints.gaps(0, "anything").is_empty());
        assert_eq!(
            hints.gaps(1, "let x = twice(4);"),
            [(4..5, 2.0), (13..14, 4.0)]
        );
        // The character in front may be longer than a byte.
        assert_eq!(hints.gaps(2, "aé!"), [(1..3, 0.5)]);
        assert!(hints.gaps(3, "nothing here").is_empty());
    }

    #[test]
    fn hints_follow_the_text() {
        let mut editor = Editor::new_empty();
        editor.paste("let x = 1;\nlet y = 2;");
        let mut hints = Hints {
            list: vec![hint(0, 5, ": i32"), hint(1, 5, ": i32")],
            revision: None,
            em: 0.5,
        };
        let seen = editor.revision();
        editor.set_cursor(0, 0, false);
        editor.type_text("pub ");
        editor.set_cursor(0, 14, false);
        editor.insert_newline();
        hints.follow(editor.changes_since(seen).unwrap());
        assert_eq!(hints.list, [hint(0, 9, ": i32"), hint(2, 5, ": i32")]);
    }

    /// What the whole scheme rests on: letter spacing after a character
    /// moves what follows it by that much, and nothing else.
    #[test]
    fn letter_spacing_opens_a_gap_after_a_character() {
        let mut font_system = FontSystem::new();
        let shape = |font_system: &mut FontSystem, hints: &Hints| {
            let mut buffer = Buffer::new(font_system, Metrics::new(16.0, 20.0));
            buffer.set_size(Some(2000.0), Some(100.0));
            let text = "let x = twice(4);";
            let base = Attrs::new().family(Family::Monospace);
            let mut attrs = AttrsList::new(&base);
            hints.spread(&mut attrs, 0, text);
            buffer.lines = vec![BufferLine::new(
                text,
                LineEnding::default(),
                attrs,
                Shaping::Advanced,
            )];
            mark_changed(&mut buffer);
            buffer.shape_until_scroll(font_system, false);
            let at = |index| buffer.cursor_position(&Cursor::new(0, index)).unwrap().0;
            (at(1), at(4), at(5), at(17))
        };
        let plain = shape(&mut font_system, &Hints::default());
        let width = plain.0; // one character
        let hints = Hints {
            list: vec![hint(0, 5, ": u8")],
            revision: None,
            em: width / 16.0,
        };
        let spaced = shape(&mut font_system, &hints);
        assert_eq!((spaced.0, spaced.1), (plain.0, plain.1));
        let gap = 4.0 * width;
        assert!(
            (spaced.2 - plain.2 - gap).abs() < 0.01,
            "{spaced:?} {plain:?}"
        );
        assert!(
            (spaced.3 - plain.3 - gap).abs() < 0.01,
            "{spaced:?} {plain:?}"
        );
    }

    #[test]
    fn hints_are_laid_out_at_their_columns() {
        let mut font_system = FontSystem::new();
        let lines = vec![
            "let x = twice(4);".to_string(),
            "}".to_string(),
            String::new(),
        ];
        let base = Attrs::new().family(Family::Monospace);
        let width = {
            let mut probe = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
            probe.set_text("0", &base, Shaping::Advanced, None);
            probe.shape_until_scroll(&mut font_system, false);
            probe.layout_runs().next().unwrap().line_w
        };
        let hints = Hints {
            list: vec![
                hint(0, 5, ": u8"),
                hint(0, 14, "count: "),
                hint(1, 1, "fn main"),
                hint(2, 0, "empty"),
            ],
            revision: None,
            em: width / 16.0,
        };
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(2000.0), Some(100.0));
        buffer.lines = lines
            .iter()
            .enumerate()
            .map(|(row, text)| {
                let mut attrs = AttrsList::new(&base);
                hints.spread(&mut attrs, row, text);
                BufferLine::new(text, LineEnding::default(), attrs, Shaping::Advanced)
            })
            .collect();
        mark_changed(&mut buffer);
        buffer.shape_until_scroll(&mut font_system, false);
        let (text, top) = overlay_text(&buffer, &hints, &lines, width);
        // "let x", the hint, room for " = twice(", the next hint.
        assert_eq!(text, "     : u8         count: \n  fn main\nempty\n");
        assert_eq!(top, 0.0);
        assert_eq!(
            overlay_text(&buffer, &Hints::default(), &lines, width).0,
            ""
        );
    }

    #[test]
    fn long_hints_are_cut_short() {
        assert_eq!(hint_text(": u8"), ": u8");
        let long = format!(": {} ", "x".repeat(80));
        let short = hint_text(&long);
        assert_eq!(short.chars().count(), LONGEST + 1);
        assert!(short.ends_with("… "));
    }
}
