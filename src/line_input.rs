//! A one-line text input with a cursor and a selection: what is typed
//! into the palette. Positions are byte indices into the text, always on
//! a character boundary. The anchor is where the selection started; it
//! equals the cursor when nothing is selected.

/// An edit or a move; the moves extend the selection when asked to.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
    SelectAll,
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    DeleteToStart,
    DeleteToEnd,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineInput {
    text: String,
    cursor: usize,
    anchor: usize,
}

impl LineInput {
    /// `text`, with the cursor at its end.
    pub(crate) fn new(text: String) -> LineInput {
        let end = text.len();
        LineInput {
            text,
            cursor: end,
            anchor: end,
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selected bytes, start before end (empty when none are).
    pub(crate) fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub(crate) fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Select `range` (clamped to the text), the cursor at its end.
    pub(crate) fn select(&mut self, range: std::ops::Range<usize>) {
        self.anchor = self.boundary(range.start);
        self.cursor = self.boundary(range.end);
    }

    /// Type `text` at the cursor, over the selection.
    pub(crate) fn insert(&mut self, text: &str) {
        let range = self.selection();
        self.text.replace_range(range.clone(), text);
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
    }

    /// Do `action`. A move with `extend` takes the selection along.
    /// Returns whether the text changed.
    pub(crate) fn apply(&mut self, action: Action, extend: bool) -> bool {
        let selected = self.cursor != self.anchor;
        let range = self.selection();
        let to = match action {
            // A selection collapses to the side moved to.
            Action::Left if selected && !extend => range.start,
            Action::Right if selected && !extend => range.end,
            Action::Left => self.prev_char(self.cursor),
            Action::Right => self.next_char(self.cursor),
            Action::WordLeft => self.word_start(self.cursor),
            Action::WordRight => self.word_end(self.cursor),
            Action::Start => 0,
            Action::End => self.text.len(),
            Action::SelectAll => {
                self.anchor = 0;
                self.cursor = self.text.len();
                return false;
            }
            Action::Backspace
            | Action::Delete
            | Action::DeleteWordLeft
            | Action::DeleteWordRight
            | Action::DeleteToStart
            | Action::DeleteToEnd
                if selected =>
            {
                self.insert("");
                return true;
            }
            Action::Backspace => return self.delete_to(self.prev_char(self.cursor)),
            Action::Delete => return self.delete_to(self.next_char(self.cursor)),
            Action::DeleteWordLeft => return self.delete_to(self.word_start(self.cursor)),
            Action::DeleteWordRight => return self.delete_to(self.word_end(self.cursor)),
            Action::DeleteToStart => return self.delete_to(0),
            Action::DeleteToEnd => return self.delete_to(self.text.len()),
        };
        self.cursor = to;
        if !extend {
            self.anchor = to;
        }
        false
    }

    /// Delete from the cursor to `to`. Returns whether anything went.
    fn delete_to(&mut self, to: usize) -> bool {
        let range = self.cursor.min(to)..self.cursor.max(to);
        if range.is_empty() {
            return false;
        }
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = range.start;
        true
    }

    /// `at`, moved back to a character boundary within the text.
    fn boundary(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn prev_char(&self, at: usize) -> usize {
        self.text[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_char(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8())
    }

    /// Where the word before `at` starts: back over what separates words,
    /// then over the word. In a file name `.`, `_`, `-` and `/` separate
    /// words too.
    fn word_start(&self, at: usize) -> usize {
        let before = &self.text[..at];
        let mut chars = before.char_indices().rev().peekable();
        while chars.next_if(|(_, c)| !c.is_alphanumeric()).is_some() {}
        let mut start = chars.peek().map_or(0, |(i, c)| i + c.len_utf8());
        while let Some((i, _)) = chars.next_if(|(_, c)| c.is_alphanumeric()) {
            start = i;
        }
        start
    }

    /// Where the word after `at` ends: over what separates words, then
    /// over the word.
    fn word_end(&self, at: usize) -> usize {
        let mut chars = self.text[at..].char_indices().peekable();
        while chars.next_if(|(_, c)| !c.is_alphanumeric()).is_some() {}
        while chars.next_if(|(_, c)| c.is_alphanumeric()).is_some() {}
        chars.peek().map_or(self.text.len(), |(i, _)| at + i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(text: &str, cursor: usize) -> LineInput {
        let mut input = LineInput::new(text.to_string());
        input.select(cursor..cursor);
        input
    }

    #[test]
    fn typing_goes_at_the_cursor_and_over_the_selection() {
        let mut line = input("main.rs", 4);
        line.insert("_old");
        assert_eq!((line.text(), line.cursor()), ("main_old.rs", 8));
        line.select(0..8);
        line.insert("lib");
        assert_eq!((line.text(), line.cursor()), ("lib.rs", 3));
    }

    #[test]
    fn moves_go_by_character_word_and_line() {
        let mut line = input("my_file-name.rs", 0);
        line.apply(Action::End, false);
        assert_eq!(line.cursor(), 15);
        line.apply(Action::WordLeft, false);
        assert_eq!(line.cursor(), 13); // before "rs"
        line.apply(Action::WordLeft, false);
        assert_eq!(line.cursor(), 8); // before "name"
        line.apply(Action::WordRight, false);
        assert_eq!(line.cursor(), 12); // after "name"
        line.apply(Action::Start, false);
        line.apply(Action::Right, false);
        assert_eq!(line.cursor(), 1);
        line.apply(Action::Left, false);
        line.apply(Action::Left, false);
        assert_eq!(line.cursor(), 0);
    }

    #[test]
    fn shift_selects_and_a_move_without_it_collapses_the_selection() {
        let mut line = input("abc.rs", 0);
        line.apply(Action::WordRight, true);
        assert_eq!(line.selected_text(), "abc");
        line.apply(Action::Left, false);
        assert_eq!((line.cursor(), line.selected_text()), (0, ""));
        line.apply(Action::SelectAll, false);
        assert_eq!(line.selected_text(), "abc.rs");
        line.apply(Action::Right, false);
        assert_eq!((line.cursor(), line.selected_text()), (6, ""));
        line.apply(Action::Start, true);
        assert_eq!(line.selected_text(), "abc.rs");
    }

    #[test]
    fn deleting_takes_the_selection_or_up_to_where_a_move_would_go() {
        let mut line = input("one two.rs", 7);
        assert!(line.apply(Action::DeleteWordLeft, false));
        assert_eq!(line.text(), "one .rs");
        assert!(line.apply(Action::Backspace, false));
        assert_eq!(line.text(), "one.rs");
        assert!(line.apply(Action::DeleteToEnd, false));
        assert_eq!(line.text(), "one");
        assert!(!line.apply(Action::Delete, false));
        line.select(1..3);
        assert!(line.apply(Action::DeleteToStart, false));
        assert_eq!((line.text(), line.cursor()), ("o", 1));
        assert!(line.apply(Action::DeleteToStart, false));
        assert_eq!(line.text(), "");
    }

    #[test]
    fn positions_stay_on_character_boundaries() {
        let mut line = input("añb", 3); // after ñ (two bytes)
        line.apply(Action::Left, false);
        assert_eq!(line.cursor(), 1);
        line.apply(Action::Right, true);
        assert_eq!(line.selected_text(), "ñ");
        line.select(2..2); // inside ñ: back to its start
        assert_eq!(line.cursor(), 1);
        line.apply(Action::Delete, false);
        assert_eq!(line.text(), "ab");
    }
}
