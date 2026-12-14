//! Source control: the list of changed files the sidebar shows in place of
//! the file tree, staging, committing and switching branches. Everything
//! is done by the `git` program (see `git`); this is the part that decides
//! what to ask it for and shows what came of it.

use std::path::{Path, PathBuf};

use crate::app::Application;
use crate::git;
use crate::view::palette::PaletteMode;
use crate::view::sidebar::ChangeRow;

impl Application {
    /// The repository the window's folder is in.
    fn repo(&self) -> Option<PathBuf> {
        let state = self.window_state.as_ref()?;
        git::repo_root(state.sidebar_root.as_deref()?)
    }

    /// The repository, or a notice that there is none.
    fn repo_or_say(&mut self) -> Option<PathBuf> {
        let repo = self.repo();
        if repo.is_none() {
            self.notify("This folder is not in a git repository".to_string());
        }
        repo
    }

    /// Ctrl+Shift+G: show the source-control list in the sidebar and give
    /// it the keyboard — or, if it has it, go back to the file tree.
    pub(crate) fn show_changes(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let showing = state.sidebar_open && state.sidebar_changes;
        let was_open = state.sidebar_open;
        state.sidebar_changes = !(showing && state.sidebar_focused);
        state.sidebar_open = true;
        state.sidebar_focused = true;
        state.terminal.focused = false;
        if state.sidebar_changes != showing || !was_open {
            state.sidebar_selected = 0;
            state.sidebar_top = 0;
        }
        state.rebuild_sidebar();
        if !was_open {
            state.reflow_text(); // the text area just got narrower
        }
        state.window.request_redraw();
    }

    /// Something changed in the repository, or may have: bring the branch
    /// name, the sidebar, the change markers and the diff tabs up to date.
    pub(crate) fn refresh_git(&mut self) {
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_sidebar();
            for (doc, editor) in self.editors.iter().enumerate() {
                state.ask_gutter(doc, editor);
            }
            state.window.request_redraw();
        }
        self.refresh_diffs();
    }

    /// Files were saved (their change markers are redone by the saving
    /// code): the diff tabs and the list of changes follow.
    pub(crate) fn refresh_after_save(&mut self) {
        self.refresh_diffs();
        if let Some(state) = self.window_state.as_mut()
            && state.sidebar_open
            && state.sidebar_changes
        {
            state.rebuild_sidebar();
        }
    }

    /// Say what went wrong with a git command, if anything did, and show
    /// the repository as it is now. True if all went well.
    fn git_done(&mut self, outcome: Result<(), String>) -> bool {
        self.refresh_git();
        match outcome {
            Ok(()) => true,
            Err(why) => {
                self.notify(format!("git: {why}"));
                false
            }
        }
    }

    /// A row of the source-control list was picked — with `stage`, by
    /// Space or a double click, which stage a file or take it back.
    pub(crate) fn change_row_picked(&mut self, row: ChangeRow, path: &Path, stage: bool) {
        match row {
            ChangeRow::Branch if !stage => self.branch_prompt(),
            ChangeRow::Commit if !stage => self.commit_prompt(),
            ChangeRow::Heading { staged } if stage => self.stage_everything(!staged),
            ChangeRow::File { staged, .. } if stage => self.stage_path(path, !staged),
            ChangeRow::File { code, .. } => {
                if code == 'D' || !path.is_file() {
                    self.notify("The file is deleted: nothing to show".to_string());
                } else {
                    self.show_diff(path.to_path_buf());
                    // The list keeps the keyboard, to go on to the next.
                    if let Some(state) = self.window_state.as_mut() {
                        state.sidebar_focused = true;
                    }
                }
            }
            _ => {}
        }
    }

    /// Stage the file at `path` (absolute), or with `stage` false take it
    /// out of the next commit again.
    fn stage_path(&mut self, path: &Path, stage: bool) {
        let Some((repo, rel)) = git::locate(path) else {
            self.notify("The file is not in a git repository".to_string());
            return;
        };
        let outcome = if stage {
            git::stage(&repo, &[&rel])
        } else {
            git::unstage(&repo, &[&rel])
        };
        self.git_done(outcome);
    }

    /// Stage every change, or with `stage` false take them all back.
    fn stage_everything(&mut self, stage: bool) {
        let Some(repo) = self.repo_or_say() else {
            return;
        };
        let outcome = if stage {
            git::stage_all(&repo)
        } else {
            git::unstage(&repo, &["."])
        };
        self.git_done(outcome);
    }

    /// Stage All Changes.
    pub(crate) fn stage_all(&mut self) {
        self.stage_everything(true);
    }

    /// Stage the active document's file as it is on disk — or, if nothing
    /// of it is left to stage, take it out of the next commit again.
    pub(crate) fn stage_active(&mut self) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &self.editors[doc];
        let path = match &editor.diff {
            Some(diff) => Some(diff.path.clone()),
            None => editor
                .source
                .as_deref()
                .and_then(|source| std::path::absolute(source).ok()),
        };
        let Some((path, (repo, rel))) = path.and_then(|p| Some((p.clone(), git::locate(&p)?)))
        else {
            self.notify("Only a file in a git repository can be staged".to_string());
            return;
        };
        let change = git::changes(&repo).into_iter().find(|c| c.path == rel);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match change {
            None => self.notify(format!("{name} has no changes")),
            Some(change) => {
                let stage = change.unstaged.is_some();
                self.stage_path(&path, stage);
                let what = if stage { "Staged" } else { "Unstaged" };
                self.notify(format!("{what} {name}"));
            }
        }
    }

    /// Ask for a commit message (see `commit`).
    pub(crate) fn commit_prompt(&mut self) {
        let Some(repo) = self.repo_or_say() else {
            return;
        };
        let changes = git::changes(&repo);
        let staged = changes.iter().filter(|c| c.staged.is_some()).count();
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let what = match (staged, changes.len()) {
            (_, 0) => {
                self.notify("Nothing to commit".to_string());
                return;
            }
            (0, all) => format!(
                "\n  Nothing is staged: Enter commits all {all} changed file{}",
                plural(all)
            ),
            (staged, _) => format!(
                "\n  Enter commits the {staged} staged file{}",
                plural(staged)
            ),
        };
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::Commit { what }, String::new());
        }
    }

    /// Commit what is staged with `message` — or every change, if nothing
    /// is staged. Files are committed as they are on disk.
    pub(crate) fn commit(&mut self, message: String) {
        let Some(repo) = self.repo_or_say() else {
            return;
        };
        let unsaved = self
            .editors
            .iter()
            .filter(|editor| editor.dirty && editor.source.is_some())
            .count();
        self.git_aside("Committing…", move || {
            let nothing_staged = git::changes(&repo).iter().all(|c| c.staged.is_none());
            if nothing_staged {
                git::stage_all(&repo)?;
            }
            git::commit(&repo, &message)?;
            Ok(committed(&message, unsaved))
        });
    }

    /// Run `work`, which has git do something that may take its time, on
    /// a thread; `drain_scm` shows how it went. A commit runs the
    /// repository's hooks (a formatter, the tests) and may ask for a
    /// key's passphrase; switching branches writes the files that
    /// differ. On the event loop, the window did not answer for as long.
    /// One at a time: a second one is not started while the first runs.
    fn git_aside(
        &mut self,
        doing: &str,
        work: impl FnOnce() -> Result<String, String> + Send + 'static,
    ) {
        if self.scm_busy {
            self.notify("git is still at work".to_string());
            return;
        }
        let (tx, wake) = (self.scm_tx.clone(), self.lsp_wakeup.clone());
        let started = std::thread::Builder::new()
            .name("git".into())
            .spawn(move || {
                let _ = tx.send(work());
                if let Some(wake) = wake {
                    let _ = wake.send_event(());
                }
            });
        match started {
            Ok(_) => {
                self.scm_busy = true;
                self.notify(doing.to_string());
            }
            Err(err) => self.notify(format!("git could not be run: {err}")),
        }
    }

    /// What git did on its thread (see `git_aside`; woken by
    /// `user_event`): the repository is shown as it is now, with what
    /// was done, or what went wrong.
    pub(crate) fn drain_scm(&mut self) {
        while let Ok(outcome) = self.scm_rx.try_recv() {
            self.scm_busy = false;
            match outcome {
                Ok(done) => {
                    self.git_done(Ok(()));
                    self.notify(done);
                }
                Err(why) => {
                    self.git_done(Err(why));
                }
            }
        }
    }

    /// List the branches, to switch to one or create one.
    pub(crate) fn branch_prompt(&mut self) {
        let Some(repo) = self.repo_or_say() else {
            return;
        };
        let names = git::branches(&repo);
        let current = git::branch(&repo).unwrap_or_default();
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::Branches { names, current }, String::new());
        }
    }

    /// Check out branch `name` (created first, with `create`). Open files
    /// that differ on that branch are reloaded as their files change —
    /// those with unsaved changes are not, and git refuses the switch if
    /// it would overwrite changes on disk.
    pub(crate) fn switch_branch(&mut self, name: String, create: bool) {
        let Some(repo) = self.repo_or_say() else {
            return;
        };
        if git::branch(&repo).as_deref() == Some(name.as_str()) {
            return;
        }
        self.git_aside("Switching…", move || {
            git::switch(&repo, &name, create)?;
            let what = if create {
                "Created and switched to"
            } else {
                "Switched to"
            };
            Ok(format!("{what} {name}"))
        });
    }
}

/// What to say of a commit with `message`, made while `unsaved` files
/// had changes not saved (and so not in it).
fn committed(message: &str, unsaved: usize) -> String {
    let summary = message.lines().next().unwrap_or_default();
    match unsaved {
        0 => format!("Committed: {summary}"),
        1 => format!("Committed: {summary} (1 unsaved file was committed as saved last)"),
        n => format!("Committed: {summary} ({n} unsaved files were committed as saved last)"),
    }
}
