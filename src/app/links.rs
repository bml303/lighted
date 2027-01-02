//! Links in the terminal: a web address, or a file with the place in it
//! that a build's error names (`src/main.rs:12:5`). With Ctrl held (Cmd on
//! a Mac) the one under the mouse is underlined, and a click opens it: the
//! address in the browser, the file in a tab, at the place. What a link is
//! is found in the line's text (`crate::links`); a file is one only if it
//! is there.

use std::path::{Path, PathBuf};

use winit::window::CursorIcon;

use crate::app::Application;
use crate::links::{Link, link_at};

/// The cells a link takes: (row, column, cells) for each row it is on.
type Spans = Vec<(u16, u16, u16)>;

impl Application {
    /// Is the key held that makes a click follow a link: Ctrl, or Cmd on a
    /// Mac, as for going to a definition in a document? (Not with Shift,
    /// which selects.)
    fn follows_links(&self) -> bool {
        let Some(state) = self.window_state.as_ref() else {
            return false;
        };
        let key = if cfg!(target_os = "macos") {
            state.modifiers.super_key()
        } else {
            state.modifiers.control_key()
        };
        key && !state.modifiers.shift_key()
    }

    /// The link at `cell` of the terminal showing, and the cells it takes.
    fn terminal_link_at(&self, cell: (u16, u16)) -> Option<(Link, Spans)> {
        let terminal = self.terminals.get(self.active_terminal)?;
        let line = terminal.line_through(cell.0);
        // (The last character at or before the cell: a wide one takes two.)
        let at = line
            .iter()
            .rposition(|(_, at)| at.0 == cell.0 && at.1 <= cell.1)?;
        let text: String = line.iter().map(|(c, _)| *c).collect();
        // A path is looked for from the folder the shell is in, and the
        // folders above it as far as the project's: a build started in a
        // part of the project names its files from the project's folder.
        let project = self.window_state.as_ref()?.sidebar_root.as_deref();
        let folders = search_folders(&terminal.dir(), project);
        let home = std::env::home_dir();
        let file = |name: &str| file_named(name, &folders, home.as_deref());
        let (link, chars) = link_at(&text, at, file)?;
        let mut spans: Spans = Vec::new();
        for (_, (row, col)) in &line[chars] {
            match spans.last_mut() {
                Some((last, from, cells)) if last == row => *cells = col - *from + 1,
                _ => spans.push((*row, *col, 1)),
            }
        }
        Some((link, spans))
    }

    /// Underline the link under the mouse, if the key that follows links
    /// is held, and show the hand over it. Called when the mouse moves,
    /// the key is pressed or let go, and the terminal's screen changes.
    pub(crate) fn update_terminal_link(&mut self) {
        let Some(state) = self.window_state.as_ref() else {
            return;
        };
        let was = state.terminal.link.is_some();
        let over = state
            .last_mouse
            .filter(|(x, y)| !state.terminal.mouse_away && state.in_terminal_screen(*x, *y))
            .filter(|_| state.open_menu.is_none() && self.follows_links())
            .map(|(x, y)| state.terminal_cell_at(x, y));
        // (Nothing to look for, and nothing to take back: most of the time.)
        if over.is_none() && !was {
            return;
        }
        let link = over
            .and_then(|cell| self.terminal_link_at(cell))
            .map(|(_, spans)| spans);
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if link.is_some() {
            state.window.set_cursor(CursorIcon::Pointer);
        } else if was {
            state.window.set_cursor(CursorIcon::Default);
        }
        if state.terminal.link != link {
            state.terminal.link = link;
            state.window.request_redraw();
        }
    }

    /// A click on `cell` of the terminal: with the key that follows links
    /// held, the link there is opened. True if there was one.
    pub(crate) fn follow_terminal_link(&mut self, cell: (u16, u16)) -> bool {
        if !self.follows_links() {
            return false;
        }
        let Some((link, _)) = self.terminal_link_at(cell) else {
            return false;
        };
        self.clear_terminal_selection();
        match link {
            Link::Url(url) => self.open_url(&url),
            Link::File { path, line, column } => {
                // (So that Alt+- goes back to where the user was.)
                self.remember_place();
                self.open_file(path);
                if let Some(line) = line {
                    self.go_to_place(line, column.unwrap_or(1));
                }
            }
        }
        self.update_terminal_link();
        true
    }

    /// Hand the web address `url` to the browser.
    fn open_url(&mut self, url: &str) {
        #[cfg(any(test, feature = "self-test"))]
        if let Some(opened) = self.opened_urls.as_mut() {
            opened.push(url.to_string());
            return;
        }
        match crate::platform::open_url(url) {
            Ok(()) => self.notify(format!("Opening {url}")),
            Err(err) => self.notify(format!("Could not open {url}: {err}")),
        }
    }
}

/// The folders a path written in a terminal is looked for in, in order:
/// the one the shell is in (`dir`), then, if that is in the project's
/// folder, the folders above it up to the project's; else the project's.
fn search_folders(dir: &Path, project: Option<&Path>) -> Vec<PathBuf> {
    let canonical =
        |path: &Path| crate::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = canonical(dir);
    let Some(project) = project.map(canonical) else {
        return vec![dir];
    };
    if !dir.starts_with(&project) {
        return vec![dir, project];
    }
    let above = dir
        .ancestors()
        .take_while(|folder| folder.starts_with(&project));
    above.map(Path::to_path_buf).collect()
}

/// The file `name` is: as it is if it says where it is (`/…`, `~/…`), else
/// in the first of `folders` that has it. Only a file is one, not a folder.
fn file_named(name: &str, folders: &[PathBuf], home: Option<&Path>) -> Option<PathBuf> {
    let path = Path::new(name);
    let found = if let Some(rest) = name.strip_prefix("~/") {
        home?.join(rest)
    } else if path.is_absolute() {
        path.to_path_buf()
    } else {
        folders
            .iter()
            .map(|folder| folder.join(path))
            .find(|file| file.is_file())?
    };
    found.is_file().then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_looked_for_where_the_shell_is_and_up_to_the_project() {
        let scratch = std::env::temp_dir().join(format!("lighted-links-{}", std::process::id()));
        let project = scratch.join("project");
        let part = project.join("crates").join("part");
        std::fs::create_dir_all(part.join("src")).unwrap();
        std::fs::create_dir_all(scratch.join("home")).unwrap();
        std::fs::write(part.join("src").join("lib.rs"), "").unwrap();
        std::fs::write(project.join("Cargo.toml"), "").unwrap();
        std::fs::write(scratch.join("home").join("notes.txt"), "").unwrap();
        let canonical = |path: &Path| crate::platform::canonicalize(path).unwrap();
        let (project, part) = (canonical(&project), canonical(&part));
        let home = canonical(&scratch.join("home"));

        // From a part of the project: the part, then up to the project.
        let folders = search_folders(&part, Some(&project));
        assert_eq!(
            folders,
            [part.clone(), project.join("crates"), project.clone()]
        );
        let file = |name: &str| file_named(name, &folders, Some(&home));
        assert_eq!(file("src/lib.rs"), Some(part.join("src").join("lib.rs")));
        assert_eq!(
            file("crates/part/src/lib.rs"),
            Some(
                project
                    .join("crates")
                    .join("part")
                    .join("src")
                    .join("lib.rs")
            )
        );
        assert_eq!(file("Cargo.toml"), Some(project.join("Cargo.toml")));
        assert_eq!(file("~/notes.txt"), Some(home.join("notes.txt")));
        let absolute = project.join("Cargo.toml");
        assert_eq!(file(&absolute.to_string_lossy()), Some(absolute));
        // A folder is no file, nor is what is not there.
        assert_eq!(file("src"), None);
        assert_eq!(file("src/main.rs"), None);
        assert_eq!(file("~/other.txt"), None);
        // From elsewhere: there, then the project; with no project, there.
        assert_eq!(
            search_folders(&home, Some(&project)),
            [home.clone(), project.clone()]
        );
        assert_eq!(search_folders(&home, None), std::slice::from_ref(&home));
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
