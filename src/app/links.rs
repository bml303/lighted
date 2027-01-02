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
        let screen = terminal.screen();
        if let Some(cell_data) = screen.cell(cell.0, cell.1)
            && cell_data.hyperlink_id() != 0
            && let Some(uri) = screen.hyperlink_uri(cell_data.hyperlink_id())
            && let Some(link) = osc8_link(uri)
        {
            let line = terminal.line_through(cell.0);
            let at = line
                .iter()
                .rposition(|(_, position)| position.0 == cell.0 && position.1 <= cell.1)?;
            let id = cell_data.hyperlink_id();
            let mut from = at;
            let mut to = at + 1;
            while from > 0
                && screen
                    .cell(line[from - 1].1.0, line[from - 1].1.1)
                    .is_some_and(|before| before.hyperlink_id() == id)
            {
                from -= 1;
            }
            while to < line.len()
                && screen
                    .cell(line[to].1.0, line[to].1.1)
                    .is_some_and(|after| after.hyperlink_id() == id)
            {
                to += 1;
            }
            let mut spans: Spans = Vec::new();
            for (_, (row, col)) in &line[from..to] {
                match spans.last_mut() {
                    Some((last, start, cells)) if last == row => {
                        *cells = (*col + 1).saturating_sub(*start);
                    }
                    _ => spans.push((*row, *col, 1)),
                }
            }
            return Some((link, spans));
        }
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

/// OSC 8 may name any URI scheme. Only web links and local file links are
/// actionable in lighted; other schemes must not reach an OS URL handler.
fn osc8_link(uri: &str) -> Option<Link> {
    const URI_LIMIT: usize = 8192;
    if uri.len() > URI_LIMIT || uri.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = uri.split_once(':')?;
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        return Some(Link::Url(uri.to_string()));
    }
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = rest.strip_prefix("//")?;
    let (host, path) = rest.split_once('/')?;
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    if path.contains('?') || path.contains('#') {
        return None;
    }
    let encoded = format!("/{path}");
    let decoded = urlencoding::decode(&encoded).ok()?.into_owned();
    if decoded.chars().any(char::is_control) {
        return None;
    }
    #[cfg(windows)]
    let decoded = if decoded.starts_with('/') && decoded.as_bytes().get(2) == Some(&b':') {
        decoded[1..].to_string()
    } else {
        decoded
    };
    let path = PathBuf::from(decoded);
    path.is_file().then_some(Link::File {
        path,
        line: None,
        column: None,
    })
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
    fn osc8_only_accepts_web_and_local_file_targets() {
        assert_eq!(
            osc8_link("https://example.com/docs"),
            Some(Link::Url("https://example.com/docs".to_string()))
        );
        assert!(osc8_link("javascript:alert(1)").is_none());
        assert!(osc8_link("file://remote.example/etc/passwd").is_none());
        assert!(osc8_link("https://example.com/\nmalicious").is_none());

        let scratch = std::env::temp_dir().join(format!("lighted-osc8-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let file = scratch.join("a file.txt");
        std::fs::write(&file, "text").unwrap();
        let encoded = file
            .to_string_lossy()
            .replace('\\', "/")
            .replace(' ', "%20");
        #[cfg(windows)]
        let uri = format!("file:///{}", encoded.trim_start_matches('/'));
        #[cfg(not(windows))]
        let uri = format!("file://{encoded}");
        let link = osc8_link(&uri);
        assert_eq!(
            link,
            Some(Link::File {
                path: file,
                line: None,
                column: None,
            })
        );
        let _ = std::fs::remove_dir_all(scratch);
    }

    #[test]
    fn terminal_cells_keep_an_osc8_target() {
        let mut parser = vt100::Parser::new(2, 40, 20);
        parser.process(b"\x1b]8;id=test;https://example.com/a\x1b\\click here\x1b]8;;\x1b\\plain");
        let screen = parser.screen();
        let id = screen.cell(0, 2).unwrap().hyperlink_id();
        assert_ne!(id, 0);
        assert_eq!(screen.hyperlink_uri(id), Some("https://example.com/a"));
        assert_eq!(screen.cell(0, 12).unwrap().hyperlink_id(), 0);
    }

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
