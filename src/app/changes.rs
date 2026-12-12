//! A file's changes since the last commit, from inside the file: going
//! from one to the next, taking one back, and asking who last touched a
//! line.

use crate::command::Command;
use std::path::{Path, PathBuf};

use crate::app::Application;
use crate::editor::{Editor, Pos};
use crate::git;

/// The edit that takes `hunk` back in `lines`: what to replace, and with
/// what.
fn revert_edit(lines: &[String], hunk: &git::Hunk) -> (Pos, Pos, String) {
    let end_of = |line: usize| Pos::new(line, lines[line].len());
    let old = hunk.old.join("\n");
    let (start, after) = (hunk.start, hunk.start + hunk.len);
    if hunk.len > 0 && !hunk.old.is_empty() {
        // Lines changed: the old ones in their place.
        (Pos::new(start, 0), end_of(after - 1), old)
    } else if hunk.len > 0 {
        // Lines added: out with them, and one of the line breaks around.
        if after < lines.len() {
            (Pos::new(start, 0), Pos::new(after, 0), String::new())
        } else if start > 0 {
            (end_of(start - 1), end_of(after - 1), String::new())
        } else {
            (Pos::new(0, 0), end_of(after - 1), String::new())
        }
    } else if start < lines.len() {
        // Lines taken out: back in, before the line now in their place…
        (Pos::new(start, 0), Pos::new(start, 0), old + "\n")
    } else {
        // …or after the last line.
        let end = end_of(lines.len() - 1);
        (end, end, format!("\n{old}"))
    }
}

/// The hunk of `hunks` the cursor line `line` is in. (Where lines were
/// only taken out, that is the line before or after the place.)
fn hunk_at(hunks: &[git::Hunk], line: usize) -> Option<&git::Hunk> {
    hunks
        .iter()
        .find(|hunk| (hunk.start..hunk.start + hunk.len).contains(&line))
        .or_else(|| {
            hunks
                .iter()
                .find(|hunk| hunk.len == 0 && (hunk.start == line || hunk.start == line + 1))
        })
}

impl Application {
    /// The active document's file, in its repository: (root, path in it).
    /// Says why not, if there is none.
    fn active_in_repository(&mut self) -> Option<(PathBuf, String)> {
        let doc = self.window_state.as_ref()?.active_doc();
        let editor: &Editor = &self.editors[doc];
        let located = (editor.diff.is_none() && editor.preview.is_none())
            .then_some(editor.source.as_deref())
            .flatten()
            .and_then(|source| git::locate(Path::new(source)));
        if located.is_none() {
            self.notify("This is not a file in a git repository".to_string());
        }
        located
    }

    /// Go to the next (`forward`) or the previous change in the active
    /// document — the lines marked in the gutter, or in a tab of changes
    /// its added and removed lines — from the cursor, around the ends.
    pub(crate) fn step_change(&mut self, forward: bool) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let starts: Vec<usize> = self
            .change_blocks()
            .iter()
            .map(|(start, _)| *start)
            .collect();
        let cursor = self.editors[state.active_doc()].cursor.line;
        let target = if forward {
            starts
                .iter()
                .find(|line| **line > cursor)
                .or(starts.first())
        } else {
            starts
                .iter()
                .rev()
                .find(|line| **line < cursor)
                .or(starts.last())
        };
        match target.copied() {
            Some(line) => self.select_in_active(line, 0, 0),
            None => {
                self.notify("No changes since the last commit (as of the last save)".to_string())
            }
        }
    }

    /// The changes in the active document, as the first and last line of
    /// each run of changed lines: in a tab of changes its added and removed
    /// lines, elsewhere those marked in the gutter.
    fn change_blocks(&self) -> Vec<(usize, usize)> {
        let Some(state) = self.window_state.as_ref() else {
            return Vec::new();
        };
        let lines: Vec<usize> = match self.editors[state.active_doc()].diff.as_ref() {
            Some(diff) => diff
                .rows
                .iter()
                .enumerate()
                .filter(|(_, (kind, _))| *kind != git::DiffKind::Context)
                .map(|(row, _)| row)
                .collect(),
            None => state.views[state.active].gutter_lines.clone(),
        };
        blocks(&lines)
    }

    /// What the status bar says in a tab of changes: which change the
    /// cursor is in, and the keys that go from one to the next.
    pub(crate) fn changes_status_line(&self) -> Option<String> {
        let state = self.window_state.as_ref()?;
        let editor = &self.editors[state.active_doc()];
        if editor.diff.as_ref()?.proposal.is_some() {
            return None; // a proposal says what to decide instead
        }
        let blocks = self.change_blocks();
        let cursor = editor.cursor.line;
        let at = blocks
            .iter()
            .position(|(start, end)| (*start..=*end).contains(&cursor));
        let where_ = match (at, blocks.len()) {
            (_, 0) => "No changes".to_string(),
            (Some(i), n) => format!("Change {} of {n}", i + 1),
            (None, 1) => "1 change".to_string(),
            (None, n) => format!("{n} changes"),
        };
        let next = self.keymap.key_name(Command::NextChange);
        let prev = self.keymap.key_name(Command::PrevChange);
        Some(format!(
            "{where_} · {next} / {prev} next / previous · Enter goes to the file"
        ))
    }

    /// Take back the change the cursor is in: its lines become what they
    /// are in the last commit. An edit like any other — Ctrl+Z undoes it,
    /// and the file is not saved.
    pub(crate) fn revert_change(&mut self) {
        let Some((root, rel)) = self.active_in_repository() else {
            return;
        };
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let editor = &mut self.editors[state.active_doc()];
        // (The changes are those of the file on disk.)
        if editor.dirty {
            self.notify("Save the file first: changes are told from what is on disk".to_string());
            return;
        }
        let hunks = git::hunks(&root, &rel);
        let Some(hunk) = hunk_at(&hunks, editor.cursor.line) else {
            self.notify("No change here since the last commit".to_string());
            return;
        };
        if hunk.start + hunk.len > editor.lines().len() {
            return; // not the text the diff is of
        }
        let edit = revert_edit(editor.lines(), hunk);
        editor.clear_extras();
        editor.apply_edits(&[edit]);
        self.sync_active_after_edit();
        let undo = self.keymap.key_name(Command::Undo);
        self.notify(format!(
            "Change taken back (not saved yet; {undo} brings it back)"
        ));
    }

    /// Say who last changed the cursor's line, when, and in which commit.
    pub(crate) fn blame_line(&mut self) {
        let Some((root, rel)) = self.active_in_repository() else {
            return;
        };
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let line = self.editors[doc].cursor.line;
        let said = match git::blame(&root, &rel, line) {
            Some(git::Blame {
                commit: Some(commit),
                author,
                date,
                summary,
            }) => {
                format!("{commit}  {author}, {date}: {summary}")
            }
            Some(_) => "This line is not committed yet".to_string(),
            None => "git has nothing to say about this line".to_string(),
        };
        self.notify(said);
    }
}

/// The runs of consecutive lines in `lines` (ascending), as their first
/// and last line.
fn blocks(lines: &[usize]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &line in lines {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == line => *end = line,
            _ => out.push((line, line)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `now` with `hunk` taken back.
    fn reverted(now: &str, hunk: git::Hunk) -> String {
        let mut editor = Editor::new_empty();
        editor.paste(now);
        let edit = revert_edit(editor.lines(), &hunk);
        editor.apply_edits(&[edit]);
        editor.text()
    }

    fn hunk(start: usize, len: usize, old: &[&str]) -> git::Hunk {
        git::Hunk {
            start,
            len,
            old: old.iter().map(|line| line.to_string()).collect(),
        }
    }

    #[test]
    fn a_change_is_taken_back() {
        // Changed lines.
        assert_eq!(reverted("a\nB\nC\nd", hunk(1, 2, &["b"])), "a\nb\nd");
        // Added lines: in the middle, at the end, all there is.
        assert_eq!(reverted("a\nx\ny\nb", hunk(1, 2, &[])), "a\nb");
        assert_eq!(reverted("a\nb\nx", hunk(2, 1, &[])), "a\nb");
        assert_eq!(reverted("x\ny", hunk(0, 2, &[])), "");
        // Lines taken out: at the start, in the middle, at the end.
        assert_eq!(reverted("b\nc", hunk(0, 0, &["a"])), "a\nb\nc");
        assert_eq!(reverted("a\nd", hunk(1, 0, &["b", "c"])), "a\nb\nc\nd");
        assert_eq!(reverted("a\nb", hunk(2, 0, &["c"])), "a\nb\nc");
    }

    #[test]
    fn the_change_at_the_cursor_is_found() {
        let hunks = [hunk(2, 2, &["x"]), hunk(7, 0, &["gone"]), hunk(9, 1, &[])];
        let start = |line| hunk_at(&hunks, line).map(|hunk| hunk.start);
        assert_eq!(start(1), None);
        assert_eq!(start(2), Some(2));
        assert_eq!(start(3), Some(2));
        assert_eq!(start(4), None);
        assert_eq!(start(6), Some(7));
        assert_eq!(start(7), Some(7));
        assert_eq!(start(8), None);
        assert_eq!(start(9), Some(9));
    }
}

#[cfg(test)]
mod block_tests {
    use super::blocks;

    #[test]
    fn changed_lines_make_blocks() {
        assert_eq!(blocks(&[2, 3, 4, 8, 10, 11]), [(2, 4), (8, 8), (10, 11)]);
        assert!(blocks(&[]).is_empty());
    }
}
