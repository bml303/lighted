//! Diff tabs: a file's changes against the last commit, as a read-only
//! document — every line of the file, with the lines removed since the
//! commit in between. Added lines are tinted green, removed ones red (see
//! `WindowState::diff_rects`); the text is colored as the file's is.
//!
//! The diff is git's, of the file as it is on disk: unsaved changes show
//! once they are saved.

use std::path::{Path, PathBuf};

use crate::app::Application;
use crate::editor::{DiffOf, Editor};
use crate::git::{self, DiffKind, DiffLine};

/// The diff of `path` against the last commit. A file git does not know
/// yet is new as a whole. `Err` says why there is nothing to show.
fn diff_of(path: &Path) -> Result<Vec<DiffLine>, String> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let Some((root, rel)) = git::locate(path) else {
        return Err(format!("{name} is not in a git repository"));
    };
    if !git::is_tracked(&root, &rel) {
        let text = crate::platform::read_text(path).map_err(|err| format!("{name}: {err}"))?;
        return Ok(text
            .lines()
            .enumerate()
            .map(|(line, text)| DiffLine {
                kind: DiffKind::Added,
                text: text.to_string(),
                line: Some(line),
            })
            .collect());
    }
    match git::diff_against_head(&root, &rel) {
        Some(lines) if !lines.is_empty() => Ok(lines),
        Some(_) => Err(format!("{name} has no changes since the last commit")),
        None => Err(format!("git could not compare {name}")),
    }
}

/// Put `lines` into the diff document `editor`.
fn fill(editor: &mut Editor, path: &Path, lines: &[DiffLine]) {
    let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    editor.read_only = false;
    editor.reload(&text.join("\n"));
    editor.read_only = true;
    editor.dirty = false;
    let mut rows: Vec<_> = lines.iter().map(|line| (line.kind, line.line)).collect();
    // (An empty document still has one line.)
    rows.resize(editor.lines().len(), (DiffKind::Context, None));
    editor.diff = Some(DiffOf {
        path: path.to_path_buf(),
        rows,
        proposal: None,
    });
}

impl Application {
    /// Show the changes of the active document's file — or, from a diff
    /// tab, go to the file.
    pub(crate) fn show_diff_of_active(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        if self.editors[doc].diff.is_some() {
            self.diff_goto_file();
            return;
        }
        let path = self.editors[doc]
            .source
            .as_deref()
            .and_then(|source| std::path::absolute(source).ok());
        match path {
            Some(path) => self.show_diff(path),
            None => self.notify("Changes are shown for files".to_string()),
        }
    }

    /// Show the changes of the file at `path` (absolute) in a tab: the one
    /// it already has, or a new one.
    pub(crate) fn show_diff(&mut self, path: PathBuf) {
        let open = self.editors.iter().position(|editor| {
            editor
                .diff
                .as_ref()
                .is_some_and(|diff| diff.path == path && diff.proposal.is_none())
        });
        if let Some(doc) = open {
            self.refresh_diffs();
            self.activate_doc(doc);
            return;
        }
        let lines = match diff_of(&path) {
            Ok(lines) => lines,
            Err(why) => {
                self.notify(why);
                return;
            }
        };
        let mut editor = Editor::new_empty();
        fill(&mut editor, &path, &lines);
        // Start at the first change.
        let first = lines
            .iter()
            .position(|line| line.kind != DiffKind::Context)
            .unwrap_or(0);
        self.editors.push(editor);
        self.show_new_document();
        self.select_in_active(first, 0, 0);
    }

    /// Bring every diff tab up to date with its file and the repository
    /// (after a save, a commit, a change on disk).
    pub(crate) fn refresh_diffs(&mut self) {
        for doc in 0..self.editors.len() {
            // (A proposed change is not about the last commit.)
            let Some(path) = self.editors[doc]
                .diff
                .as_ref()
                .filter(|d| d.proposal.is_none())
                .map(|d| d.path.clone())
            else {
                continue;
            };
            // Nothing left to show: an empty diff.
            let lines = diff_of(&path).unwrap_or_default();
            let editor = &mut self.editors[doc];
            let same = editor.diff.as_ref().is_some_and(|diff| {
                diff.rows.len() == lines.len().max(1)
                    && lines
                        .iter()
                        .zip(&diff.rows)
                        .all(|(l, row)| (l.kind, l.line) == *row)
                    && lines
                        .iter()
                        .zip(editor.lines())
                        .all(|(l, text)| l.text == *text)
            });
            if same {
                continue;
            }
            fill(editor, &path, &lines);
            let Some(state) = self.window_state.as_mut() else {
                continue;
            };
            state.set_diff_rows(doc, &self.editors[doc]);
            if doc == state.active_doc() {
                self.sync_active_after_edit();
            }
        }
    }

    /// From a diff tab: open the file at the line the cursor is on (for a
    /// removed line, at the line after it). False if the active tab is no
    /// diff.
    pub(crate) fn diff_goto_file(&mut self) -> bool {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return false;
        };
        let editor = &self.editors[doc];
        let Some(diff) = editor.diff.as_ref() else {
            return false;
        };
        let line = diff
            .rows
            .iter()
            .skip(editor.cursor.line)
            .find_map(|(_, line)| *line)
            .or_else(|| diff.rows.iter().rev().find_map(|(_, line)| *line))
            .unwrap_or(0);
        let path = diff.path.clone();
        if !path.is_file() {
            self.notify("The file no longer exists".to_string());
            return true;
        }
        self.remember_place();
        self.open_file(path);
        self.select_in_active(line, 0, 0);
        true
    }
}
