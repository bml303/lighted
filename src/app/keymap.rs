//! The user keymap file: where it lives, loading it over the default key
//! bindings, and re-loading it when it is saved from inside the editor.

use std::path::PathBuf;

use crate::app::Application;
use crate::command::Keymap;

/// What a new keymap file starts with: an empty JSON object. (JSON has no
/// comments, so the how-to goes in the status bar and the guide (docs/GUIDE.md) instead.)
const KEYMAP_TEMPLATE: &str = "{\n}\n";

/// The keymap file's location: `$LIGHTED_KEYMAP` if set, otherwise
/// `lighted/keymap.json` in the user's config directory
/// (see `config_dir`).
pub(crate) fn keymap_path() -> Option<PathBuf> {
    if let Some(path) = crate::platform::var_os("LIGHTED_KEYMAP").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(config_dir()?.join("keymap.json"))
}

/// The app's folder in the user's config directory (`$XDG_CONFIG_HOME`,
/// falling back to `~/.config`; `%APPDATA%` on Windows).
pub(crate) fn config_dir() -> Option<PathBuf> {
    Some(crate::platform::config_home()?.join("lighted"))
}

/// The default bindings with the user's keymap file applied on top, plus a
/// one-line description of anything wrong with that file (`None` when it
/// is fine or doesn't exist). No keymap for a file that cannot be read at
/// all: the one in force is to stay. (Saved with a bracket missing, in the
/// middle of editing it, the file took every key of the user's away.)
fn load_keymap() -> (Option<Keymap>, Option<String>) {
    let mut keymap = Keymap::default_keymap();
    let Some(path) = keymap_path() else {
        return (Some(keymap), None);
    };
    let unchanged = |why: String| {
        let problem = format!("Keymap {}: {why}; nothing changed", path.display());
        (None, Some(problem))
    };
    let json = match std::fs::read_to_string(&path) {
        Ok(json) => json,
        // No keymap file is the normal case.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return (Some(keymap), None),
        Err(err) => return unchanged(err.to_string()),
    };
    let problems = match keymap.apply_user_bindings(&json) {
        Ok(problems) => problems,
        Err(why) => return unchanged(why),
    };
    let problem = (!problems.is_empty())
        .then(|| format!("Keymap {}: {}", path.display(), problems.join("; ")));
    (Some(keymap), problem)
}

impl Application {
    /// Open the keymap file in a tab, creating it (and its folder) first
    /// if it doesn't exist yet.
    pub(crate) fn open_keymap_file(&mut self) {
        let Some(path) = keymap_path() else {
            self.notify("No config directory found for the keymap file".to_string());
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, KEYMAP_TEMPLATE));
            if let Err(err) = created {
                self.notify(format!("Could not create {}: {err}", path.display()));
                return;
            }
        }
        self.open_file(path);
        self.notify(
            "Bind keys like  \"ctrl-shift-d\": \"toggle-sidebar\"  (null unbinds). Saving applies them."
                .to_string(),
        );
    }

    /// (Re)load the keymap from disk and refresh everything that shows
    /// shortcuts. Reports problems in the status bar; with `confirm`, also
    /// says so when everything is fine.
    pub(crate) fn reload_keymap(&mut self, confirm: bool) {
        let (keymap, problem) = load_keymap();
        if let Some(keymap) = keymap {
            self.keymap = keymap;
        }
        if let Some(state) = self.window_state.as_mut() {
            state.set_menu_labels(&self.keymap);
            state.set_palette_labels(&self.keymap);
        }
        // (The old menu bar goes when the new one has taken its place.)
        #[cfg(target_os = "macos")]
        if self.mac_menu.is_some() {
            self.mac_menu = Some(crate::app::mac_menu::install(&self.keymap));
        }
        match problem {
            Some(problem) => {
                eprintln!("lighted: {problem}");
                self.notify(problem);
            }
            None if confirm => self.notify("Keymap applied".to_string()),
            None => {}
        }
    }

    /// Whether `source` (a document's path) is the keymap file.
    pub(crate) fn is_keymap_file(source: &str) -> bool {
        let Some(path) = keymap_path() else {
            return false;
        };
        let canonical = |p: &std::path::Path| crate::platform::canonicalize(p).ok();
        let source = std::path::Path::new(source);
        source == path || (canonical(source).is_some() && canonical(source) == canonical(&path))
    }
}
