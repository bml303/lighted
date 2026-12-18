//! Unsaved changes kept safe (see `crate::backup`): every document with
//! unsaved changes is backed up a few seconds after it changed, and what
//! a lighted that stopped without quitting backed up comes back as
//! unsaved changes, with a word in the status bar.
//!
//! Quitting, or leaving a folder, keeps what is unsaved in files the same
//! way (hot exit, the setting `hot_exit`): their backups are kept for the
//! folder, and come back when it is opened again.
//!
//! Documents without a file are backed up like the others. Where there
//! is a session (see `app::session`) they are the window's: quitting
//! keeps them whatever `hot_exit` says, each as a backup of its own that
//! says so, and the next lighted started without arguments takes them.
//! (Until 0.12.10 they were in the one file all windows wrote the
//! session to, where the window that quit last put back its old copy of
//! the others' documents.)

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::Application;
use crate::backup::{self, Header};
use crate::editor::Editor;

/// How often documents are looked at for changes to back up.
const BACKUP_EVERY: Duration = Duration::from_secs(2);

/// How often a large document (see `Editor::large`) is backed up at most:
/// taking its text takes a moment of the window's time.
const LARGE_BACKUP_EVERY: Duration = Duration::from_secs(30);

/// The backups of this run.
pub(crate) struct Backups {
    writer: backup::Writer,
    /// Where they go; `None` without a config folder: no backups.
    dir: Option<PathBuf>,
    /// For each document backed up: the revision written, and when.
    written: HashMap<u64, (u64, Instant)>,
    checked_at: Instant,
    /// What was brought back and is not reported yet, and whether it was
    /// left by a crash (not kept on purpose); held back while the window
    /// starts, to be reported at once.
    restored: Vec<(String, bool)>,
    holding: bool,
}

impl Backups {
    pub(crate) fn new() -> Backups {
        // (Tests never touch the user's backups: they have some only in a
        // sandbox, or give a folder of their own.)
        #[cfg(test)]
        let dir = crate::platform::sandbox::dir().and_then(|_| backup::backup_dir());
        #[cfg(not(test))]
        let dir = backup::backup_dir();
        // Nothing is written yet: what is there under this process's
        // number is a crashed lighted's (see `disown_previous`).
        if let Some(dir) = &dir {
            backup::disown_previous(dir, std::process::id());
        }
        Backups {
            writer: backup::Writer::start(),
            dir,
            written: HashMap::new(),
            checked_at: Instant::now(),
            restored: Vec::new(),
            holding: true,
        }
    }

    fn file(&self, id: u64) -> Option<PathBuf> {
        Some(
            self.dir
                .as_ref()?
                .join(backup::file_name(std::process::id(), id)),
        )
    }
}

/// Is `editor` a document of the user's whose text only the editor has?
fn holds_own_text(editor: &Editor) -> bool {
    !editor.read_only
        && editor.preview.is_none()
        && editor.diff.is_none()
        && editor.binary.is_none()
}

/// The document's text as a backup keeps it: as saving writes it (a line
/// break after the last line), so that reading it back as a file is read
/// gives the same lines.
fn backup_text(editor: &Editor) -> String {
    let mut text = editor.text();
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// What the backup of `editor` says about itself.
fn header_of(editor: &Editor) -> Header {
    Header {
        path: editor
            .source
            .as_deref()
            .map(|source| std::path::absolute(source).unwrap_or_else(|_| source.into())),
        disk_hash: editor.disk_hash(),
        kept: false,
        folder: None,
        session: false,
    }
}

/// Are `a` and `b` the same file?
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (crate::platform::canonicalize(a), crate::platform::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

impl Application {
    /// Back up what changed since it was last backed up, and take away
    /// the backups of what is saved or closed. Every `BACKUP_EVERY`;
    /// returns when to call this again at the latest.
    pub(crate) fn back_up_now_and_then(&mut self) -> Instant {
        if self.backups.checked_at.elapsed() < BACKUP_EVERY {
            return self.backups.checked_at + BACKUP_EVERY;
        }
        let now = Instant::now();
        self.backups.checked_at = now;
        let Some(dir) = self.backups.dir.clone() else {
            return now + BACKUP_EVERY;
        };
        let pid = std::process::id();
        let mut wanted = std::collections::HashSet::new();
        for editor in &self.editors {
            let unsaved = match editor.source {
                Some(_) => editor.dirty,
                None => editor.lines() != [""],
            };
            if !holds_own_text(editor) || !unsaved {
                continue;
            }
            wanted.insert(editor.id);
            match self.backups.written.get(&editor.id) {
                Some(&(revision, _)) if revision == editor.revision() => continue,
                Some(&(_, at)) if editor.large && at.elapsed() < LARGE_BACKUP_EVERY => continue,
                _ => {}
            }
            self.backups.writer.write(
                dir.join(backup::file_name(pid, editor.id)),
                &header_of(editor),
                backup_text(editor),
            );
            self.backups
                .written
                .insert(editor.id, (editor.revision(), now));
        }
        let gone: Vec<u64> = self
            .backups
            .written
            .keys()
            .filter(|id| !wanted.contains(id))
            .copied()
            .collect();
        for id in gone {
            self.backups.written.remove(&id);
            self.backups
                .writer
                .remove(dir.join(backup::file_name(pid, id)));
        }
        now + BACKUP_EVERY
    }

    /// Will `editor`'s unsaved changes be kept when the window quits or
    /// leaves its folder (hot exit), so that nobody need be asked? Those
    /// of files; documents without a file are the session's when there
    /// is one (see `lives_in_session`).
    pub(crate) fn keeps_unsaved(&self, editor: &Editor) -> bool {
        self.settings.hot_exit
            && self.backups.dir.is_some()
            && holds_own_text(editor)
            && editor.dirty
            && (editor.source.is_some() || !self.session_kept())
    }

    /// Is `editor` a document that lives in the session: one without a
    /// file, which quitting keeps (see `keep_unsaved`) and a start
    /// without arguments brings back, unsaved as it is?
    pub(crate) fn lives_in_session(&self, editor: &Editor) -> bool {
        editor.source.is_none()
            && holds_own_text(editor)
            && self.session_kept()
            && self.backups.dir.is_some()
    }

    /// Will `editor` go along to the next folder when the window opens
    /// another one? Documents without a file do, with hot exit: they are
    /// the window's, not the folder's.
    pub(crate) fn goes_along(&self, editor: &Editor) -> bool {
        self.settings.hot_exit && editor.source.is_none() && holds_own_text(editor)
    }

    /// Hot exit: keep the unsaved changes of what `keeps_unsaved` (only
    /// files', with `files_only`) for the folder open now, as backups
    /// that come back with it; and, unless `files_only`, the documents
    /// that live in the session, to come back at a start without
    /// arguments. They are no longer this run's. Written before this
    /// returns: false, and the status bar says why, if one could not be
    /// (then nothing is to be closed).
    pub(crate) fn keep_unsaved(&mut self, files_only: bool) -> bool {
        let Some(dir) = self.backups.dir.clone() else {
            return true;
        };
        let kept: Vec<(u64, Header, String)> = self
            .editors
            .iter()
            .filter(|e| match e.source {
                Some(_) => self.keeps_unsaved(e),
                None if files_only => false,
                None => self.keeps_unsaved(e) || self.session_keeps(e),
            })
            .map(|editor| {
                let session = self.session_keeps(editor);
                let header = Header {
                    kept: true,
                    folder: self.session_folder.clone().filter(|_| !session),
                    session,
                    ..header_of(editor)
                };
                (editor.id, header, backup_text(editor))
            })
            .collect();
        let pid = std::process::id();
        let mut written = Vec::new();
        for (id, header, text) in &kept {
            let file = dir.join(backup::kept_file_name(*id));
            if let Err(err) = backup::write_now(&file, header, text) {
                // (All or nothing: those written are not kept after all.)
                for file in written {
                    let _ = std::fs::remove_file(file);
                }
                self.notify(format!(
                    "Could not keep what is unsaved ({err}): save it, or close its tabs"
                ));
                return false;
            }
            written.push(file);
        }
        for (id, _, _) in kept {
            if self.backups.written.remove(&id).is_some() {
                self.backups
                    .writer
                    .remove(dir.join(backup::file_name(pid, id)));
            }
        }
        true
    }

    /// Does `editor` hold something for the session to keep at quit: a
    /// document that lives in it, with text?
    fn session_keeps(&self, editor: &Editor) -> bool {
        self.lives_in_session(editor) && editor.lines() != [""]
    }

    /// Document `doc` was just opened: if a lighted that stopped without
    /// quitting, or quit keeping them, left unsaved changes to its file,
    /// they become this document's unsaved changes (one step to undo).
    /// Its backup is this run's from now on.
    pub(crate) fn restore_backup(&mut self, doc: usize) {
        let editor = &self.editors[doc];
        let (Some(dir), Some(source)) = (self.backups.dir.clone(), editor.source.clone()) else {
            return;
        };
        if !holds_own_text(editor) || self.backups.written.contains_key(&editor.id) {
            return;
        }
        let found: Vec<backup::Found> = backup::orphans(&dir)
            .into_iter()
            .filter(|f| {
                f.header
                    .path
                    .as_deref()
                    .is_some_and(|path| same_file(path, Path::new(&source)))
            })
            .collect();
        let Some(newest) = found.first() else {
            return;
        };
        let Ok(text) = newest.text() else {
            return;
        };
        // Taken over by renaming, so that another lighted does not take
        // it too; the older ones are of no more use.
        let Some(ours) = self.backups.file(editor.id) else {
            return;
        };
        if crate::platform::rename_soon(&newest.file, &ours).is_err() {
            return;
        }
        for older in &found[1..] {
            let _ = std::fs::remove_file(&older.file);
        }
        let changed_since = newest.header.disk_hash != editor.disk_hash();
        let crashed = !newest.header.kept;
        let editor = &mut self.editors[doc];
        if !editor.replace_text(&text) {
            // (Saved, after all, just before it stopped: the tick takes
            // the backup away.)
            self.backups
                .written
                .insert(editor.id, (u64::MAX, Instant::now()));
            return;
        }
        // (Written again by the next tick, as this run's: a backup kept
        // for a folder that stayed so would come back only with it.)
        self.backups
            .written
            .insert(editor.id, (u64::MAX, Instant::now()));
        let mut what = editor.title();
        if changed_since {
            what.push_str(", whose file has changed since");
        }
        self.backups.restored.push((what, crashed));
        self.report_restored();
    }

    /// Open what was kept unsaved for the folder open now (none: for a
    /// window without one) when lighted quit or left it, and with
    /// `crashed` also everything that lighteds that stopped without
    /// quitting left unsaved: their files, with the changes (see
    /// `restore_backup`), and documents without a file (or whose file is
    /// gone). At start, once the session is open, and when a folder's tabs
    /// were opened. (Not the session's documents: they are the window's,
    /// see `restore_session_documents`.)
    pub(crate) fn restore_left(&mut self, crashed: bool) {
        let Some(dir) = self.backups.dir.clone() else {
            return;
        };
        for found in backup::orphans(&dir) {
            let wanted = match found.header.kept {
                true if found.header.session => false,
                true => found.header.folder == self.session_folder,
                false => crashed,
            };
            if !wanted || !found.file.exists() {
                continue; // (or taken over along with a newer one)
            }
            match &found.header.path {
                Some(path) if path.is_file() => self.open_file(path.clone()),
                path => {
                    if self.adopt(&found).is_none() {
                        continue;
                    }
                    let what = match path.as_deref().and_then(Path::file_name) {
                        Some(name) => format!("{}, whose file is gone,", name.to_string_lossy()),
                        None => "a document without a file".into(),
                    };
                    self.backups.restored.push((what, !found.header.kept));
                }
            }
        }
    }

    /// Open the text backup `found` holds as a new document without a
    /// file, unsaved; the backup is this run's from now on. Taken over
    /// by renaming, so that another lighted does not take it too: `None`
    /// if one did, or the text cannot be read. Returns the document's id.
    fn adopt(&mut self, found: &backup::Found) -> Option<u64> {
        let text = found.text().ok()?;
        let mut editor = Editor::new_empty();
        let id = editor.id;
        let ours = self.backups.file(id)?;
        crate::platform::rename_soon(&found.file, &ours).ok()?;
        editor.replace_text(&text);
        // (Written again as this run's: see `restore_backup`.)
        self.backups.written.insert(id, (u64::MAX, Instant::now()));
        self.editors.push(editor);
        self.show_new_document();
        Some(id)
    }

    /// Open the documents quitting kept for the session (see
    /// `keep_unsaved`), in the order they were in. Returns their ids.
    pub(crate) fn restore_session_documents(&mut self) -> Vec<u64> {
        let Some(dir) = self.backups.dir.clone() else {
            return Vec::new();
        };
        let kept: Vec<backup::Found> = backup::orphans(&dir)
            .into_iter()
            .filter(|found| found.header.kept && found.header.session)
            .collect();
        let kept = backup::oldest_first(kept);
        kept.iter().filter_map(|found| self.adopt(found)).collect()
    }

    /// Say in the status bar what was brought back, unless the window is
    /// still starting (then once it has: see `stop_holding_restored`).
    fn report_restored(&mut self) {
        if self.backups.holding || self.backups.restored.is_empty() {
            return;
        }
        let restored = std::mem::take(&mut self.backups.restored);
        let crashed = restored.iter().any(|(_, crashed)| *crashed);
        let what = match restored.as_slice() {
            [(one, _)] => one.clone(),
            many => format!("{} documents", many.len()),
        };
        let since = match crashed {
            true => " from before lighted stopped",
            false => "",
        };
        self.notify(format!(
            "Unsaved changes to {what}{since} are back (Ctrl+Z undoes them)"
        ));
    }

    /// The window has started: report what was brought back.
    pub(crate) fn stop_holding_restored(&mut self) {
        self.backups.holding = false;
        self.report_restored();
    }

    /// Quitting as planned: this run's backups go (what was not saved was
    /// meant to be dropped, or was kept: see `keep_unsaved`).
    pub(crate) fn finish_backups(&mut self) {
        let ids: Vec<u64> = self.backups.written.drain().map(|(id, _)| id).collect();
        for id in ids {
            if let Some(file) = self.backups.file(id) {
                self.backups.writer.remove(file);
            }
        }
        self.backups.writer.finish();
    }
}
