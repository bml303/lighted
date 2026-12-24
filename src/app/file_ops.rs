//! Creating, renaming and deleting files and directories, from the file
//! tree or for the active document: New File…, New Folder…, Rename…,
//! Delete…. Names
//! are typed in the palette, relative to a directory, so a name with `/`
//! in it reaches into (new) subdirectories, and one ending in `/` is a
//! directory. Deleting asks first, then moves to the system's trash.
//!
//! Open documents follow their files: a rename gives them the new path
//! (and the language that goes with it); a delete closes the tabs of those
//! without unsaved changes.

use std::path::{Component, Path, PathBuf};

use crate::app::Application;
use crate::view::palette::{FileOp, PaletteMode};

/// The path `name` (typed, relative to `dir`) stands for, and whether it
/// is a directory (it ends in `/`). Only names that stay inside `dir`.
pub(crate) fn resolve(dir: &Path, name: &str) -> Result<(PathBuf, bool), String> {
    let is_dir = name.ends_with('/');
    let relative = Path::new(name.trim_end_matches('/'));
    if relative.as_os_str().is_empty() {
        return Err("A name is needed".to_string());
    }
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "“{name}” must be a name, not a path out of the folder"
        ));
    }
    Ok((dir.join(relative), is_dir))
}

/// Where `path` is after `from` moved to `to`: `to` itself, or what was
/// inside `from` inside `to`. `None` if `path` was not affected.
///
/// (`path` is taken by its whole name, from the folder lighted runs in,
/// if it is not one already: a document may be known by the other.)
pub(crate) fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    // (As it is first: made whole, a path may be spelled another way,
    // as `/p/a` is with a drive on Windows.)
    let whole = std::path::absolute(path).ok();
    let rest = path
        .strip_prefix(from)
        .ok()
        .or_else(|| whole.as_deref()?.strip_prefix(from).ok())?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

impl Application {
    /// What the file commands act on: the file tree's selected entry while
    /// the tree has the keyboard, else the active document's file. With
    /// whether it is a directory.
    fn file_target(&self) -> Option<(PathBuf, bool)> {
        let state = self.window_state.as_ref()?;
        if state.sidebar_open && state.sidebar_focused && !state.sidebar_changes {
            let entry = state.sidebar_entries.get(state.sidebar_selected)?;
            if !entry.path.as_os_str().is_empty() {
                return Some((entry.path.clone(), entry.is_dir));
            }
        }
        let source = self.editors[state.active_doc()].source.as_ref()?;
        Some((PathBuf::from(source), false))
    }

    /// The project folder, relative to which paths are shown.
    pub(crate) fn shown_path(&self, path: &Path) -> String {
        let root = self
            .window_state
            .as_ref()
            .and_then(|s| s.sidebar_root.clone());
        let relative = root
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .filter(|rel| !rel.as_os_str().is_empty());
        relative.unwrap_or(path).display().to_string()
    }

    /// New File… (or, with `folder`, New Folder…): ask for its name, in
    /// the selected directory (or the one the selected file or the active
    /// document is in, or the project's).
    pub(crate) fn new_file(&mut self, folder: bool) {
        let dir = match self.file_target() {
            Some((path, true)) => Some(path),
            Some((path, false)) => path.parent().map(Path::to_path_buf),
            None => None,
        }
        .or_else(|| self.window_state.as_ref()?.sidebar_root.clone())
        .or_else(std::env::home_dir);
        let Some(dir) = dir else {
            return;
        };
        let shown = self.shown_path(&dir);
        let (op, what) = if folder {
            (
                FileOp::NewFolder,
                format!("\n  Enter creates the folder in {shown}/"),
            )
        } else {
            let what =
                format!("\n  Enter creates the file in {shown}/ · a name ending in / is a folder");
            (FileOp::New, what)
        };
        if let Some(state) = self.window_state.as_mut() {
            let mode = PaletteMode::FileName { op, dir, what };
            state.open_palette(mode, String::new());
        }
    }

    /// Rename…: ask for the new name, starting from the old one, with
    /// its stem selected (for a folder all of it), as the Finder and VS
    /// Code have it: typing replaces the name and keeps the extension.
    pub(crate) fn rename_file(&mut self) {
        let Some((path, is_dir)) = self.file_target() else {
            self.notify("Nothing to rename: the document has no file yet".to_string());
            return;
        };
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let kind = if is_dir { "folder" } else { "file" };
        let what = format!(
            "\n  Enter renames the {kind} {} · with a / it moves",
            self.shown_path(&path)
        );
        let (dir, name) = (dir.to_path_buf(), name.to_string_lossy().into_owned());
        let stem = if is_dir { name.len() } else { stem_len(&name) };
        if let Some(state) = self.window_state.as_mut() {
            let mode = PaletteMode::FileName {
                op: FileOp::Rename(path),
                dir,
                what,
            };
            state.open_palette(mode, name);
            state.palette_select_input(0..stem);
        }
    }

    /// Delete…: ask whether to, saying what goes.
    pub(crate) fn delete_file(&mut self) {
        let Some((path, is_dir)) = self.file_target() else {
            self.notify("Nothing to delete: the document has no file yet".to_string());
            return;
        };
        let shown = self.shown_path(&path);
        let what = if is_dir {
            format!(
                "\n  Enter moves the folder {shown}, and everything in it, to the trash · Esc keeps it"
            )
        } else {
            format!("\n  Enter moves {shown} to the trash · Esc keeps it")
        };
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(PaletteMode::DeleteFile { path, what }, String::new());
        }
    }

    /// The name was typed: create the file or directory, or rename.
    pub(crate) fn file_name_chosen(&mut self, op: FileOp, dir: PathBuf, name: String) {
        let outcome = resolve(&dir, &name).and_then(|(path, is_dir)| match op {
            FileOp::New => create(&path, is_dir).map(|()| (path, is_dir)),
            FileOp::NewFolder => create(&path, true).map(|()| (path, true)),
            FileOp::Rename(from) => rename(&from, &path).map(|()| {
                self.follow_rename(&from, &path);
                // (Asked of the new name: nothing has the old one now.)
                let is_dir = path.is_dir();
                (path, is_dir)
            }),
        });
        match outcome {
            Ok((path, is_dir)) => {
                self.show_in_tree(&path);
                if !is_dir
                    && !self
                        .editors
                        .iter()
                        .any(|e| e.source.as_deref() == path.to_str())
                {
                    self.open_file(path);
                }
                self.sync_active_tab();
            }
            Err(err) => self.notify(err),
        }
    }

    /// Enter on the question: move `path` to the trash.
    pub(crate) fn delete_chosen(&mut self, path: PathBuf) {
        if let Err(err) = move_to_trash(&path) {
            self.notify(format!(
                "Could not delete {}: {err}",
                self.shown_path(&path)
            ));
            return;
        }
        self.notify(format!("Moved {} to the trash", self.shown_path(&path)));
        // Tabs of the files that went, unless they have unsaved changes:
        // those stay, and saving brings the file back.
        while let Some(view) = self.window_state.as_ref().and_then(|state| {
            state.views.iter().position(|view| {
                let editor = &self.editors[view.doc];
                !editor.dirty
                    && editor.source.as_deref().is_some_and(|s| {
                        let whole = std::path::absolute(s).ok();
                        Path::new(s).starts_with(&path)
                            || whole.is_some_and(|whole| whole.starts_with(&path))
                    })
            })
        }) {
            self.force_close_tab_at(view);
        }
        if let Some(state) = self.window_state.as_mut() {
            state.rebuild_sidebar();
            state.window.request_redraw();
        }
    }

    /// After `from` was renamed to `to`: the documents of the files that
    /// moved, and the file tree's open folders, go with them.
    fn follow_rename(&mut self, from: &Path, to: &Path) {
        for idx in 0..self.editors.len() {
            let Some(source) = self.editors[idx].source.as_deref() else {
                continue;
            };
            let Some(new) = moved(Path::new(source), from, to) else {
                continue;
            };
            self.editors[idx].source = Some(new.to_string_lossy().into_owned());
            if let Some(state) = self.window_state.as_mut() {
                // (The name may say another language now.)
                state.rehighlight_doc(idx, &self.editors[idx]);
            }
        }
        if let Some(state) = self.window_state.as_mut() {
            let expanded = std::mem::take(&mut state.sidebar_expanded);
            state.sidebar_expanded = expanded
                .into_iter()
                .map(|dir| moved(&dir, from, to).unwrap_or(dir))
                .collect();
        }
    }

    /// Open the file tree's folders down to `path`, and select it.
    pub(crate) fn show_in_tree(&mut self, path: &Path) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if let Some(root) = state.sidebar_root.clone() {
            let dirs = crate::view::sidebar::dirs_leading_to(&root, path);
            state.sidebar_expanded.extend(dirs);
        }
        state.rebuild_sidebar();
        if let Some(at) = state.sidebar_entries.iter().position(|e| e.path == path) {
            state.sidebar_selected = at;
            state.sidebar_reveal_selected();
            state.reshape_sidebar();
        }
        state.window.request_redraw();
    }
}

/// Move `path` to the system's trash; in a test's sandbox (see
/// `platform::sandbox`) to a folder of the sandbox's, `trash`.
fn move_to_trash(path: &Path) -> Result<(), String> {
    #[cfg(any(test, feature = "self-test"))]
    if let Some(dir) = crate::platform::sandbox::dir() {
        let trash = dir.join("trash");
        let name = path.file_name().unwrap_or_default();
        return std::fs::create_dir_all(&trash)
            .and_then(|()| std::fs::rename(path, trash.join(name)))
            .map_err(|err| err.to_string());
    }
    trash::delete(path).map_err(|err| err.to_string())
}

/// Create the file (empty) or directory `path`, with the directories on
/// the way; not over something that is there.
fn create(path: &Path, is_dir: bool) -> Result<(), String> {
    if path.exists() {
        return Err(format!("{} is there already", path.display()));
    }
    let made = if is_dir {
        std::fs::create_dir_all(path)
    } else {
        let parent = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).and_then(|()| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map(drop)
        })
    };
    made.map_err(|err| format!("Could not create {}: {err}", path.display()))
}

/// How much of the file name `name` comes before its extension: all of
/// it without one, and for a name that only starts with a dot
/// (`.gitignore`).
fn stem_len(name: &str) -> usize {
    match name.rfind('.') {
        Some(dot) if dot > 0 => dot,
        _ => name.len(),
    }
}

/// Are `a` and `b` two names of one file (in other capitals, where those
/// do not tell names apart)?
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (
        crate::platform::canonicalize(a),
        crate::platform::canonicalize(b),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Rename `from` to `to`, with the directories on the way; not over
/// something that is there.
fn rename(from: &Path, to: &Path) -> Result<(), String> {
    // (Where capitals make no other name, `Readme.md` "is there" when
    // `README.md` is: the same file, which may well be renamed so.)
    if to.exists() && !same_file(from, to) {
        return Err(format!("{} is there already", to.display()));
    }
    if to.starts_with(from) {
        return Err("A folder cannot move into itself".to_string());
    }
    let parent = to.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)
        .and_then(|()| crate::platform::rename(from, to))
        .map_err(|err| format!("Could not rename {}: {err}", from.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_named_from_here_moves_with_its_file() {
        let here = std::env::current_dir().unwrap();
        let (from, to) = (here.join("src/main.rs"), here.join("src/start.rs"));
        // Known by its whole name, and as it was named on the command line.
        assert_eq!(moved(&from, &from, &to), Some(to.clone()));
        assert_eq!(
            moved(Path::new("src/main.rs"), &from, &to),
            Some(to.clone())
        );
        assert_eq!(moved(Path::new("src/other.rs"), &from, &to), None);
        // A folder renamed takes what is in it along.
        let (from, to) = (here.join("src"), here.join("source"));
        assert_eq!(
            moved(Path::new("src/app/mod.rs"), &from, &to),
            Some(here.join("source/app/mod.rs"))
        );
    }

    #[test]
    fn a_file_is_renamed_but_not_over_another() {
        let dir = std::env::temp_dir().join(format!("lighted-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = crate::platform::canonicalize(&dir).unwrap();
        std::fs::write(dir.join("readme.md"), "one").unwrap();
        std::fs::write(dir.join("other.md"), "two").unwrap();
        assert!(rename(&dir.join("readme.md"), &dir.join("other.md")).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("other.md")).unwrap(),
            "two"
        );
        // To the same name in other capitals: refused where capitals do
        // not tell names apart, for "being there already".
        rename(&dir.join("readme.md"), &dir.join("README.md")).unwrap();
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"README.md".to_string()), "{names:?}");
        assert!(!names.contains(&"readme.md".to_string()), "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_stay_in_their_folder() {
        let dir = Path::new("/p/src");
        assert_eq!(
            resolve(dir, "a.rs"),
            Ok((PathBuf::from("/p/src/a.rs"), false))
        );
        assert_eq!(
            resolve(dir, "m/a.rs"),
            Ok((PathBuf::from("/p/src/m/a.rs"), false))
        );
        assert_eq!(resolve(dir, "m/"), Ok((PathBuf::from("/p/src/m"), true)));
        assert!(resolve(dir, "").is_err());
        assert!(resolve(dir, "/").is_err());
        assert!(resolve(dir, "../a.rs").is_err());
        assert!(resolve(dir, "/etc/passwd").is_err());
        assert!(resolve(dir, "./a.rs").is_err());
    }

    #[test]
    fn rename_selects_the_name_without_its_extension() {
        assert_eq!(stem_len("main.rs"), 4);
        assert_eq!(stem_len("archive.tar.gz"), 11);
        assert_eq!(stem_len("Makefile"), 8);
        assert_eq!(stem_len(".gitignore"), 10);
    }

    #[test]
    fn paths_follow_a_move() {
        let (from, to) = (Path::new("/p/a"), Path::new("/p/b"));
        assert_eq!(
            moved(Path::new("/p/a"), from, to),
            Some(PathBuf::from("/p/b"))
        );
        assert_eq!(
            moved(Path::new("/p/a/x.rs"), from, to),
            Some(PathBuf::from("/p/b/x.rs"))
        );
        assert_eq!(moved(Path::new("/p/ab.rs"), from, to), None);
        assert_eq!(moved(Path::new("/p/c"), from, to), None);
    }

    #[test]
    fn files_are_created_and_renamed_but_not_over_others() {
        let dir = std::env::temp_dir().join(format!("lighted-file-ops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("sub/new.rs");
        create(&file, false).unwrap();
        assert!(file.is_file());
        assert!(create(&file, false).is_err());
        create(&dir.join("folder"), true).unwrap();
        assert!(dir.join("folder").is_dir());
        // Renamed, also into a new subdirectory; not over a file there.
        let other = dir.join("deeper/renamed.rs");
        rename(&file, &other).unwrap();
        assert!(other.is_file() && !file.exists());
        create(&file, false).unwrap();
        assert!(rename(&file, &other).is_err());
        assert!(rename(&dir.join("folder"), &dir.join("folder/inner")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
