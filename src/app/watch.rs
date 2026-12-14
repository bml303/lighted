//! Noticing changes made to files by other programs.
//!
//! The directories of the open files and the directories the file tree
//! shows (its folder and every expanded directory) are watched. When
//! something in them changes:
//!
//! - an open document whose file now has different content is reloaded —
//!   unless it has unsaved changes, in which case it is left alone and the
//!   status bar says so;
//! - the file tree is listed again if the change was in a directory it
//!   shows.
//!
//! Whether a file "changed" is decided by its content, not by the event:
//! our own saves, and events that touch a file without altering it, cause
//! nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use notify::event::{AccessKind, AccessMode, EventKind};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::app::Application;

/// At most this many of the file tree's directories are watched.
const MAX_TREE_WATCHES: usize = 256;

/// The watcher and what it is watching.
pub(crate) struct FileWatcher {
    watcher: RecommendedWatcher,
    /// Paths that something happened to, from the watcher's thread.
    changed: Receiver<PathBuf>,
    /// The directories being watched (canonical).
    watched: BTreeSet<PathBuf>,
    /// What `watched` was last computed from: the open files, and the
    /// directories the file tree shows. Lets `sync_watches` return early
    /// when neither changed.
    wanted_for: (Vec<Option<String>>, Vec<PathBuf>),
}

impl FileWatcher {
    /// Start watching (nothing yet). `wake` is called, on the watcher's
    /// thread, whenever there are changes to collect. `None` if the
    /// platform's file notification is unavailable.
    pub(crate) fn new(wake: impl Fn() + Send + 'static) -> Option<FileWatcher> {
        let (tx, changed) = channel();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else {
                return;
            };
            // Reading a file is not a change (and we read files in response
            // to events); a file closed after writing is.
            if matches!(event.kind, EventKind::Access(kind)
                if kind != AccessKind::Close(AccessMode::Write))
            {
                return;
            }
            for path in event.paths {
                let _ = tx.send(path);
            }
            wake();
        })
        .ok()?;
        Some(FileWatcher {
            watcher,
            changed,
            watched: BTreeSet::new(),
            wanted_for: (Vec::new(), Vec::new()),
        })
    }

    /// Watch exactly the directories in `wanted`.
    fn set_watched(&mut self, wanted: BTreeSet<PathBuf>) {
        for dir in self.watched.difference(&wanted) {
            let _ = self.watcher.unwatch(dir);
        }
        for dir in wanted.difference(&self.watched) {
            // A directory that cannot be watched is simply not watched.
            let _ = self.watcher.watch(dir, RecursiveMode::NonRecursive);
        }
        self.watched = wanted;
    }
}

/// The directory to watch for `file`: its parent, canonical.
fn watch_dir(file: &Path) -> Option<PathBuf> {
    crate::platform::canonicalize(std::path::absolute(file).ok()?.parent()?).ok()
}

impl Application {
    /// Watch exactly the directories of the open files and the file tree's
    /// folder. Cheap when neither changed since the last call, so it runs
    /// after every batch of events.
    pub(crate) fn sync_watches(&mut self) {
        let Some(files) = self.watcher.as_mut() else {
            return;
        };
        // (A diff tab follows the file it is about.)
        let sources: Vec<Option<String>> = self
            .editors
            .iter()
            .map(|e| match &e.diff {
                Some(diff) => diff.path.to_str().map(String::from),
                None => e.source.clone(),
            })
            .collect();
        // (And the repository's `.git`, for what is done to it elsewhere.)
        let tree_dirs: Vec<PathBuf> = self
            .window_state
            .as_ref()
            .map(|s| s.git_dir.iter().cloned().chain(s.sidebar_dirs()).collect())
            .unwrap_or_default();
        if files.wanted_for.0 == sources && files.wanted_for.1 == tree_dirs {
            return;
        }

        let mut wanted: BTreeSet<PathBuf> = sources
            .iter()
            .flatten()
            .filter_map(|source| watch_dir(Path::new(source)))
            .collect();
        wanted.extend(
            tree_dirs
                .iter()
                .take(MAX_TREE_WATCHES)
                .filter_map(|dir| crate::platform::canonicalize(dir).ok()),
        );
        files.set_watched(wanted);
        files.wanted_for = (sources, tree_dirs);
    }

    /// Collect what the watcher reported (woken by `user_event`) and act
    /// on it: reload changed documents, re-list the file tree.
    pub(crate) fn drain_watcher(&mut self) {
        let Some(files) = self.watcher.as_mut() else {
            return;
        };
        let changed: BTreeSet<PathBuf> = files.changed.try_iter().collect();
        if changed.is_empty() {
            return;
        }

        for idx in 0..self.editors.len() {
            let on_disk = self.editors[idx]
                .source
                .as_deref()
                .and_then(|source| std::path::absolute(source).ok())
                .filter(|path| {
                    // Events name the file inside its (canonical) directory.
                    let canonical = crate::platform::canonicalize(path).ok();
                    changed.contains(path) || canonical.is_some_and(|p| changed.contains(&p))
                });
            if let Some(path) = on_disk {
                self.check_disk(idx, &path);
            }
        }

        // Something happened in `.git` (a commit, staging, another
        // branch): everything that shows the repository's state is redone.
        // Otherwise the diff tabs of changed files are, and the list of
        // changes if it is showing.
        let git_dir = self.window_state.as_ref().and_then(|s| s.git_dir.clone());
        let in_git = |path: &PathBuf| {
            // (Lock files come and go with every git command, ours too.)
            path.extension().is_none_or(|ext| ext != "lock")
                && path
                    .parent()
                    .is_some_and(|dir| Some(dir) == git_dir.as_deref())
        };
        if changed.iter().any(in_git) {
            self.refresh_git();
            return;
        }
        if self.editors.iter().any(|editor| {
            let path = editor.diff.as_ref().map(|diff| &diff.path);
            path.is_some_and(|path| changed.contains(path))
        }) {
            self.refresh_diffs();
        }
        if let Some(state) = self.window_state.as_mut()
            && state.sidebar_open
            && state.sidebar_changes
        {
            state.rebuild_sidebar();
            return;
        }
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let shown: BTreeSet<PathBuf> = state
            .sidebar_dirs()
            .iter()
            .filter_map(|dir| crate::platform::canonicalize(dir).ok())
            .collect();
        if state.sidebar_open
            && changed
                .iter()
                .any(|path| path.parent().is_some_and(|dir| shown.contains(dir)))
        {
            state.rebuild_sidebar();
        }
    }

    /// The file of document `idx`, not text, may have changed: if it
    /// did, show it anew (it cannot have unsaved changes). If it has
    /// become text, it is shown as text — still read-only, as it was.
    fn check_binary(&mut self, idx: usize, path: &Path) {
        let Ok(bytes) = crate::platform::read_file(path) else {
            return; // (as for text, above)
        };
        let editor = &mut self.editors[idx];
        if editor
            .binary
            .as_ref()
            .is_some_and(|b| b.hash == crate::media::hash_of(&bytes))
        {
            return;
        }
        let (text, binary) = match crate::media::open(&bytes) {
            crate::media::Opened::Binary(text, binary) => (text, Some(binary)),
            crate::media::Opened::Text(encoding, text) => {
                let (format, held) = crate::editor::TextFormat::read(&text);
                editor.format = crate::editor::TextFormat { encoding, ..format };
                (held.into_owned(), None)
            }
        };
        editor.binary = binary;
        let resized = editor.follow_size(bytes.len());
        editor.read_only = false;
        editor.reload(&text);
        editor.read_only = true;
        editor.dirty = false;
        if resized {
            self.size_class_changed(idx);
        }
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_tabs(&self.editors);
            state.window.request_redraw();
        }
    }

    /// Document `idx` was reloaded and crossed `LARGE_FILE`: color it
    /// anew from scratch (or not at all), before its views would have
    /// followed the reload by parsing it, and give it to its language
    /// server or take it away.
    fn size_class_changed(&mut self, idx: usize) {
        self.editors[idx].diagnostics.clear();
        if let Some(state) = self.window_state.as_mut() {
            state.rehighlight_doc(idx, &self.editors[idx]);
        }
        self.ensure_lsp();
    }

    /// The file of document `idx` may have changed: compare, then reload
    /// the document or — if it has unsaved changes — say what happened.
    /// Before document `idx` is saved to its own file: has another
    /// program changed the file since it was read or written here? Then
    /// it is not saved this time. It is dealt with as when the watcher
    /// tells of it (`check_disk`): unsaved changes stay, with a word that
    /// saving again overwrites the other program's; without any, the
    /// file is read anew. True if so.
    ///
    /// The watcher does not always tell: a watch that could not be set
    /// (too many of them, a network drive), a file reached through a
    /// link, a change made while the computer slept. The save then
    /// replaced the other program's change without a word.
    pub(crate) fn changed_under(&mut self, idx: usize) -> bool {
        let editor = &self.editors[idx];
        let Some(path) = editor.source.as_deref().map(PathBuf::from) else {
            return false;
        };
        if editor.binary.is_some() {
            return false;
        }
        // (A file that is gone is made again by the save.)
        let Ok(bytes) = crate::platform::read_file(&path) else {
            return false;
        };
        if !editor.disk_differs(&bytes) {
            return false;
        }
        let (name, dirty) = (editor.title(), editor.dirty);
        self.check_disk(idx, &path);
        self.notify(if dirty {
            format!(
                "{name} was changed on disk and is not saved: save again to overwrite that change"
            )
        } else {
            format!("{name} was changed on disk: read anew")
        });
        true
    }

    fn check_disk(&mut self, idx: usize, path: &Path) {
        // A picture, a PDF, bytes as hex: shown anew from the file.
        if self.editors[idx].binary.is_some() {
            self.check_binary(idx, path);
            return;
        }
        // Unreadable (deleted, or mid-way through being replaced): keep
        // what we have. A replacement shows up as another event.
        let Ok(bytes) = crate::platform::read_file(path) else {
            return;
        };
        let editor = &mut self.editors[idx];
        if !editor.disk_changed(&bytes) {
            return;
        }
        let name = editor.title();
        if editor.dirty {
            self.notify(format!(
                "{name} changed on disk; saving will overwrite that change"
            ));
            return;
        }
        // (Its line breaks or encoding may have changed too: saving writes
        // them as they now are. Bytes that are not text any more are left
        // for when the tab is opened anew.)
        let Some((format, held)) = crate::editor::TextFormat::decode(&bytes) else {
            return;
        };
        editor.format = format;
        let resized = editor.follow_size(bytes.len());
        // (Shown broken up, or no longer, as its lines now need.)
        let reloaded = editor.reload_file(&held);
        if resized {
            self.size_class_changed(idx);
        }
        if !reloaded {
            return;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.ask_gutter(idx, &self.editors[idx]);
            if idx == state.active_doc() {
                self.sync_active_after_edit();
            } else {
                // (Its views catch up in `sync_background_views`.)
                state.rebuild_tabs(&self.editors);
                self.notify_doc_change();
            }
        }
        self.notify(format!("{name} changed on disk; reloaded"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Everything reported within `wait`, or until `want` shows up.
    fn reported(files: &FileWatcher, want: &Path, wait: Duration) -> BTreeSet<PathBuf> {
        let deadline = Instant::now() + wait;
        let mut seen = BTreeSet::new();
        while Instant::now() < deadline && !seen.contains(want) {
            seen.extend(files.changed.try_iter());
            std::thread::sleep(Duration::from_millis(20));
        }
        seen
    }

    #[test]
    fn writes_in_a_watched_directory_are_reported_until_unwatched() {
        let dir = std::env::temp_dir().join(format!("lighted-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = crate::platform::canonicalize(dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "one").unwrap();

        let woken = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = woken.clone();
        let mut files = FileWatcher::new(move || {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        })
        .expect("file notification");
        assert_eq!(watch_dir(&file), Some(dir.clone()));
        files.set_watched(BTreeSet::from([dir.clone()]));

        // An in-place write, and a replace-by-rename (how many editors save).
        std::fs::write(&file, "two").unwrap();
        assert!(reported(&files, &file, Duration::from_secs(5)).contains(&file));
        assert!(woken.load(std::sync::atomic::Ordering::Relaxed));
        let temp = dir.join("a.txt.tmp");
        std::fs::write(&temp, "three").unwrap();
        std::fs::rename(&temp, &file).unwrap();
        assert!(reported(&files, &file, Duration::from_secs(5)).contains(&file));

        // Reading is not reported (or reloading would never settle).
        std::thread::sleep(Duration::from_millis(100));
        let _ = files.changed.try_iter().count();
        std::fs::read_to_string(&file).unwrap();
        assert!(reported(&files, &file, Duration::from_millis(300)).is_empty());

        files.set_watched(BTreeSet::new());
        std::fs::write(&file, "four").unwrap();
        assert!(reported(&files, &file, Duration::from_millis(300)).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
