//! The folders opened before, most recent first, to open one again from
//! the palette (Open Recent Folder…, Ctrl+Alt+O).
//!
//! They are kept in `lighted/recent_folders.json` in the user's config
//! directory, a list of paths, written each time a folder is opened: the
//! list is read again before, so that two lighted windows add to it
//! rather than overwrite each other's folders.

use std::path::{Path, PathBuf};

use crate::app::Application;
use crate::app::keymap::config_dir;
use crate::view::palette::PaletteMode;

/// How many folders are remembered.
const KEEP: usize = 20;

fn recent_path() -> Option<PathBuf> {
    Some(config_dir()?.join("recent_folders.json"))
}

/// The folders on file, most recent first.
fn stored() -> Vec<PathBuf> {
    let Some(json) = recent_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    parse(&json)
}

fn parse(json: &str) -> Vec<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let paths = value.as_array().into_iter().flatten();
    paths
        .filter_map(|p| p.as_str())
        .map(PathBuf::from)
        .collect()
}

/// `folders` with `folder` first, once, and at most `KEEP` of them.
fn with_first(mut folders: Vec<PathBuf>, folder: &Path) -> Vec<PathBuf> {
    folders.retain(|f| f != folder);
    folders.insert(0, folder.to_path_buf());
    folders.truncate(KEEP);
    folders
}

/// The list as it goes on file. A folder whose name is not Unicode text
/// (Linux allows any bytes) cannot be written there and is left out: it
/// made the whole list unwritable, and the file was written empty.
fn list_json(folders: &[PathBuf]) -> String {
    let names: Vec<&str> = folders
        .iter()
        .filter_map(|folder| folder.to_str())
        .collect();
    serde_json::to_string_pretty(&names).unwrap_or_default()
}

/// Put `folder` first in the list on file.
fn remember(folder: &Path) {
    let Some(path) = recent_path() else {
        return;
    };
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let folders = with_first(stored(), &folder);
    let mut json = list_json(&folders);
    json.push('\n');
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(err) = crate::backup::write_atomically(&path, json.as_bytes()) {
        eprintln!("lighted: could not write {}: {err}", path.display());
    }
}

/// `path` as the list shows it: the home folder as `~`.
fn shown(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if cfg!(unix) => Path::new("~").join(rest).display().to_string(),
        _ => path.display().to_string(),
    }
}

impl Application {
    /// A folder was opened in the file tree: it is now the most recent.
    pub(crate) fn folder_opened(&mut self, folder: &Path) {
        remember(folder);
    }

    /// Open Recent Folder…: list the folders opened before that are still
    /// there, but the one open now. Returns whether there were any.
    pub(crate) fn open_recent_folder(&mut self) -> bool {
        let Some(state) = self.window_state.as_mut() else {
            return false;
        };
        let current = self.session_folder.as_ref();
        let folders: Vec<PathBuf> = stored()
            .into_iter()
            .filter(|f| Some(f) != current && f.is_dir())
            .collect();
        let any = !folders.is_empty();
        let home = crate::platform::var_os("HOME").map(PathBuf::from);
        let shown = folders.iter().map(|f| shown(f, home.as_deref())).collect();
        state.open_palette(PaletteMode::RecentFolders { folders, shown }, String::new());
        any
    }

    /// Starting without a folder or file: the folders opened before, to
    /// pick one (with its tabs) or none (Escape).
    pub(crate) fn offer_recent_folders(&mut self) {
        if self.open_recent_folder() {
            self.notify(
                "Open a recent folder with its tabs (Enter), or start without one (Esc)".into(),
            );
        } else if let Some(state) = self.window_state.as_mut() {
            state.close_palette();
        }
    }

    /// The folder picked from the recent ones.
    pub(crate) fn recent_folder_chosen(&mut self, folder: PathBuf) {
        if folder.is_dir() {
            self.open_folder_chosen(folder);
        } else {
            self.notify(format!("{} no longer exists", folder.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_folder_whose_name_is_not_text_does_not_empty_the_list() {
        use std::os::unix::ffi::OsStrExt;
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/p/caf\xe9"));
        let json = list_json(&[PathBuf::from("/a"), odd, PathBuf::from("/b")]);
        let read: Vec<String> = serde_json::from_str(&json).unwrap();
        assert_eq!(read, ["/a", "/b"]);
    }

    #[test]
    fn the_folder_opened_goes_first_once() {
        let list = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        let folders = with_first(list(&["/a", "/b", "/c"]), Path::new("/c"));
        assert_eq!(folders, list(&["/c", "/a", "/b"]));
        let folders = with_first(folders, Path::new("/d"));
        assert_eq!(folders, list(&["/d", "/c", "/a", "/b"]));
        let many: Vec<PathBuf> = (0..KEEP).map(|i| PathBuf::from(format!("/{i}"))).collect();
        assert_eq!(with_first(many, Path::new("/new")).len(), KEEP);
    }

    #[test]
    fn the_list_on_file_is_read_back_and_junk_is_left_out() {
        let json = serde_json::to_string(&["/a", "/b"]).unwrap();
        assert_eq!(parse(&json), [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(parse(r#"["/a", 3, null]"#), [PathBuf::from("/a")]);
        assert!(parse("not json").is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn the_home_folder_is_shown_as_a_tilde() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(shown(Path::new("/home/me/code/x"), home), "~/code/x");
        assert_eq!(shown(Path::new("/srv/x"), home), "/srv/x");
    }
}
