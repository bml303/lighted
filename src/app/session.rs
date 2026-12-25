//! Sessions: what was open, so that it comes back.
//!
//! Each folder has a session of its own: the files open in it, in their
//! panes, and whether the terminal was open. Opening the folder again
//! (from the list of recent folders that starting without arguments
//! shows, Open Recent Folder, Open Folder or `lighted DIR`) opens them
//! again. It is kept in `lighted/sessions/` in the user's config folder,
//! in a file named by the folder's path.
//!
//! The window's session holds the rest: the window's size and the
//! terminal's height. It is `lighted/session.json` (or the file
//! `$LIGHTED_SESSION` names; the folders' sessions are then in
//! `sessions/` beside it). Every window writes it; the last one's stays.
//!
//! Both are written on quit, when another folder is opened, and every
//! half minute in which something about them changed, should there be no
//! quit.
//!
//! The documents that were never saved to a file are the session's too:
//! quitting does not ask about them, and they are back at the next start
//! without arguments. They are not in these files, which several windows
//! write: each is kept as a backup of its own (see `app::backups`), which
//! one window takes. (Until 0.12.10 they were in `session.json`; see
//! `migrate_untitled`.)

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::app::Application;
use crate::app::keymap::config_dir;

/// How often the session is written while the app runs.
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// A file open in a tab, and where in it the tab was.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tab {
    /// (Empty for a document without a file.)
    path: PathBuf,
    /// The text of a document without a file: only in a session written
    /// until 0.12.10 (see `migrate_untitled`).
    text: Option<String>,
    /// The cursor: 0-based line and byte index.
    line: usize,
    index: usize,
    /// The first line shown.
    scroll: usize,
}

/// What is remembered between runs.
#[derive(Clone, Debug, Default, PartialEq)]
struct Session {
    /// The file tree's folder, and whether the tree was showing.
    folder: Option<PathBuf>,
    sidebar: bool,
    /// The tabs of each pane, left to right, and which one it showed.
    panes: Vec<(Vec<Tab>, usize)>,
    /// Each pane's relative width, parallel to `panes`. Empty in sessions
    /// written before dividers could be resized.
    weights: Vec<f32>,
    /// The pane that had the keyboard.
    focused: usize,
    /// The window's size (in logical pixels), unless it was maximized;
    /// and whether it was.
    window: Option<(u32, u32)>,
    maximized: bool,
    /// Whether the terminal panel was showing, and its height.
    terminal: bool,
    terminal_height: Option<f32>,
}

impl Session {
    fn to_json(&self) -> String {
        let panes: Vec<Value> = self
            .panes
            .iter()
            .map(|(tabs, current)| {
                let tabs: Vec<Value> = tabs
                    .iter()
                    .map(|tab| {
                        // (A name that is not Unicode text cannot be
                        // written here: it was a panic. Lossily, then;
                        // such a file is not opened anyway.)
                        let mut value = json!({
                            "path": tab.path.to_string_lossy(), "line": tab.line,
                            "index": tab.index, "scroll": tab.scroll,
                        });
                        if let Some(text) = &tab.text {
                            value["text"] = json!(text);
                        }
                        value
                    })
                    .collect();
                json!({ "tabs": tabs, "current": current })
            })
            .collect();
        // (Nor such a folder: it is not come back to.)
        let folder = self.folder.as_deref().and_then(Path::to_str);
        let mut session = json!({
            "folder": folder, "sidebar": self.sidebar,
            "panes": panes, "focused": self.focused,
            "window": self.window.map(|(width, height)| json!([width, height])),
            "maximized": self.maximized,
            "terminal": self.terminal, "terminal_height": self.terminal_height,
        });
        if !self.weights.is_empty() {
            session["weights"] = json!(self.weights);
        }
        let mut text = serde_json::to_string_pretty(&session).unwrap_or_default();
        text.push('\n');
        text
    }

    /// The session `json` describes; whatever of it cannot be read is
    /// left out.
    fn parse(json: &str) -> Session {
        let value: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        let number = |value: &Value| value.as_u64().unwrap_or(0) as usize;
        let tab = |value: &Value| {
            let text = value["text"].as_str().map(String::from);
            let path = value["path"].as_str().filter(|path| !path.is_empty());
            Some(Tab {
                path: match (path, &text) {
                    (Some(path), _) => PathBuf::from(path),
                    (None, Some(_)) => PathBuf::new(),
                    (None, None) => return None,
                },
                text,
                line: number(&value["line"]),
                index: number(&value["index"]),
                scroll: number(&value["scroll"]),
            })
        };
        let panes = value["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|pane| {
                let tabs = pane["tabs"].as_array().into_iter().flatten();
                (tabs.filter_map(tab).collect(), number(&pane["current"]))
            })
            .collect();
        let weights = value["weights"]
            .as_array()
            .map(|weights| {
                weights
                    .iter()
                    .map(|weight| match weight.as_f64() {
                        Some(weight) if weight.is_finite() && weight > 0.0 => weight as f32,
                        _ => 1.0,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Session {
            folder: value["folder"].as_str().map(PathBuf::from),
            sidebar: value["sidebar"].as_bool().unwrap_or(false),
            panes,
            weights,
            focused: number(&value["focused"]),
            window: match (value["window"][0].as_u64(), value["window"][1].as_u64()) {
                (Some(width), Some(height)) => Some((width as u32, height as u32)),
                _ => None,
            },
            maximized: value["maximized"].as_bool().unwrap_or(false),
            terminal: value["terminal"].as_bool().unwrap_or(false),
            terminal_height: value["terminal_height"].as_f64().map(|h| h as f32),
        }
    }

    /// The documents without a file.
    fn untitled(&self) -> Vec<Tab> {
        let tabs = self.panes.iter().flat_map(|(tabs, _)| tabs);
        tabs.filter(|tab| tab.text.is_some()).cloned().collect()
    }

    /// What the window keeps, whatever folder it shows: its size and the
    /// terminal's height.
    fn of_window(&self) -> Session {
        Session {
            window: self.window,
            maximized: self.maximized,
            terminal_height: self.terminal_height,
            ..Session::default()
        }
    }

    /// What `folder` keeps: the files open, in their panes, and whether
    /// the tree and the terminal were showing.
    fn of_folder(&self, folder: &Path) -> Session {
        let mut panes = Vec::new();
        let keep_weights = !self.weights.is_empty();
        let mut weights = Vec::new();
        let mut focused = 0;
        for (p, (tabs, current)) in self.panes.iter().enumerate() {
            let files: Vec<Tab> = tabs.iter().filter(|t| t.text.is_none()).cloned().collect();
            if files.is_empty() {
                continue;
            }
            let current = tabs
                .get(*current)
                .and_then(|shown| files.iter().position(|t| t == shown))
                .unwrap_or(0);
            if p == self.focused {
                focused = panes.len();
            }
            panes.push((files, current));
            if keep_weights {
                weights.push(self.weights.get(p).copied().unwrap_or(1.0));
            }
        }
        Session {
            folder: Some(folder.to_path_buf()),
            sidebar: self.sidebar,
            panes,
            weights,
            focused,
            terminal: self.terminal,
            terminal_height: self.terminal_height,
            ..Session::default()
        }
    }
}

/// A hash of `bytes` that stays the same from one build to the next
/// (FNV-1a), for naming a folder's session.
fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Where the session of `folder` (an absolute path) is kept.
fn folder_session_path(folder: &Path) -> Option<PathBuf> {
    let dir = session_path()?.parent()?.join("sessions");
    let hash = stable_hash(folder.as_os_str().as_encoded_bytes());
    Some(dir.join(format!("{hash:016x}.json")))
}

/// The session of `folder` on file, if there is one.
fn stored_folder(folder: &Path) -> Option<Session> {
    let json = std::fs::read_to_string(folder_session_path(folder)?).ok()?;
    let session = Session::parse(&json);
    (session.folder.as_deref() == Some(folder)).then_some(session)
}

/// Until 0.11.2 there was one session, of the window and its folder: its
/// folder's part becomes that folder's session (once; the window's
/// session written afterwards names no folder).
pub(crate) fn migrate_single_session() {
    let Some(session) = stored() else {
        return;
    };
    let Some(folder) = session.folder.clone() else {
        return;
    };
    let Some(path) = folder_session_path(&folder) else {
        return;
    };
    let part = session.of_folder(&folder);
    if path.exists() || part.panes.is_empty() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = crate::backup::write_atomically(&path, part.to_json().as_bytes());
}

/// Until 0.12.10 the documents without a file were in the window's
/// session, which every window wrote: the one that quit last put back its
/// old copy of the others' documents, and what was typed in them since
/// was lost. Those in the session file `session` become backups in `dir`
/// that say they are the session's (once: the session written afterwards
/// holds none), where a start without arguments finds them. Returns how
/// many; nothing is changed unless all of it could be written.
fn migrate_untitled_in(session: &Path, dir: &Path) -> usize {
    use crate::backup::{self, Header};
    let Ok(json) = std::fs::read_to_string(session) else {
        return 0;
    };
    let stored = Session::parse(&json);
    let untitled = stored.untitled();
    let header = Header {
        path: None,
        disk_hash: None,
        kept: true,
        folder: None,
        session: true,
    };
    let mut written = Vec::new();
    let all_written = untitled.iter().enumerate().all(|(n, tab)| {
        // (As a backup keeps a text: with a line break after its last line.)
        let mut text = tab.text.clone().unwrap_or_default();
        if text.is_empty() {
            return true;
        }
        text.push('\n');
        let file = dir.join(backup::kept_file_name(n as u64));
        let done = backup::write_now(&file, &header, &text).is_ok();
        written.push(file);
        done
    });
    let rest = stored.of_window().to_json();
    if untitled.is_empty()
        || !all_written
        || backup::write_atomically(session, rest.as_bytes()).is_err()
    {
        for file in written {
            let _ = std::fs::remove_file(file);
        }
        return 0;
    }
    written.len()
}

/// See `migrate_untitled_in`: for the session and the backups in use.
pub(crate) fn migrate_untitled() {
    if let (Some(session), Some(dir)) = (session_path(), crate::backup::backup_dir()) {
        migrate_untitled_in(&session, &dir);
    }
}

/// The session on file, if there is one.
fn stored() -> Option<Session> {
    let json = std::fs::read_to_string(session_path()?).ok()?;
    Some(Session::parse(&json))
}

/// The size the window had last time (in logical pixels), and whether it
/// was maximized.
pub(crate) fn stored_window() -> (Option<(u32, u32)>, bool) {
    let session = stored().unwrap_or_default();
    let sane = |(width, height): &(u32, u32)| {
        (480..=20_000).contains(width) && (320..=20_000).contains(height)
    };
    (session.window.filter(sane), session.maximized)
}

/// The file, or the one `$LIGHTED_SESSION` names instead.
fn session_path() -> Option<PathBuf> {
    if let Some(path) = crate::platform::var_os("LIGHTED_SESSION").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(config_dir()?.join("session.json"))
}

impl Application {
    /// What is open now.
    fn session(&self) -> Option<Session> {
        let state = self.window_state.as_ref()?;
        let absolute = |path: &std::path::Path| {
            std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let maximized = state.window.is_maximized();
        let size = state
            .window
            .inner_size()
            .to_logical::<f64>(state.window.scale_factor());
        let mut session = Session {
            folder: state.sidebar_root.as_deref().map(absolute),
            sidebar: state.sidebar_open,
            panes: Vec::new(),
            weights: Vec::new(),
            focused: 0,
            // (Maximized, the size to come back to is the one before.)
            window: if maximized {
                self.session_window
            } else {
                Some((size.width.round() as u32, size.height.round() as u32))
            },
            maximized,
            terminal: state.terminal.open,
            terminal_height: Some(state.terminal.height),
        };
        for (p, pane) in state.panes.list.iter().enumerate() {
            let mut tabs = Vec::new();
            let mut current = 0;
            for &v in &pane.tabs {
                let view = &state.views[v];
                let editor = &self.editors[view.doc];
                // Files are opened again; previews and the like are left
                // out, and so are documents without a file, which are
                // kept apart (see `Application::keep_unsaved`).
                let Some(source) = editor.source.as_deref().filter(|_| !editor.read_only) else {
                    continue;
                };
                // (The editor has the cursor of the view with the keyboard.)
                let cursor = if view.holds_cursor || v == state.active {
                    editor.cursor
                } else {
                    view.cursor
                };
                if v == pane.current {
                    current = tabs.len();
                }
                tabs.push(Tab {
                    path: absolute(std::path::Path::new(source)),
                    text: None,
                    line: cursor.line,
                    index: cursor.index,
                    scroll: view.text_buffer.scroll().line,
                });
            }
            if tabs.is_empty() {
                continue;
            }
            if p == state.focused_pane() {
                session.focused = session.panes.len();
            }
            session.panes.push((tabs, current));
            session.weights.push(pane.weight);
        }
        Some(session)
    }

    /// Remember what is open, for the next start. (Not when this run was
    /// started to look at one file and never opened a folder: that is no
    /// session to come back to.)
    pub(crate) fn save_session(&mut self) {
        let (Some(session), Some(path)) = (self.session(), session_path()) else {
            return;
        };
        if !self.session_kept() {
            return;
        }
        if !session.maximized {
            self.session_window = session.window;
        }
        // The window's part, and the part of the folder it is in (if a
        // folder was opened: not the project of a file opened alone).
        let mut files = vec![(path, session.of_window().to_json())];
        if let Some(folder) = &self.session_folder
            && let Some(path) = folder_session_path(folder)
        {
            files.push((path, session.of_folder(folder).to_json()));
        }
        let written: String = files.iter().map(|(_, json)| json.as_str()).collect();
        self.session_saved_at = std::time::Instant::now();
        if written == self.session_written {
            return;
        }
        for (path, json) in &files {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(err) = crate::backup::write_atomically(path, json.as_bytes()) {
                eprintln!("lighted: could not write {}: {err}", path.display());
                return;
            }
        }
        self.session_written = written;
    }

    /// Will this run's session be there at the next start? (See
    /// `save_session`.)
    pub(crate) fn session_kept(&self) -> bool {
        let folder = self
            .window_state
            .as_ref()
            .is_some_and(|state| state.sidebar_root.is_some());
        self.keep_session || folder
    }

    /// Write the session if it has been a while (see `SAVE_EVERY`), so
    /// that little is lost should the app not get to quit. Returns when
    /// to call this again at the latest.
    pub(crate) fn save_session_now_and_then(&mut self) -> std::time::Instant {
        if self.session_saved_at.elapsed() >= SAVE_EVERY {
            self.session_saved_at = std::time::Instant::now();
            if self.prompt.is_none() {
                self.save_session();
            }
        }
        self.session_saved_at + SAVE_EVERY
    }

    /// Open what the window kept when the app was last quit: the
    /// documents without a file, and the terminal's height. (The folder
    /// is chosen from the recent ones: see `offer_recent_folders`.)
    pub(crate) fn restore_session(&mut self) {
        if let Some(session) = stored()
            && let Some(state) = self.window_state.as_mut()
            && let Some(height) = session.terminal_height.filter(|h| h.is_finite())
        {
            state.terminal.height = height.clamp(60.0, 2000.0);
        }
        let placeholder = self.editors.first().map(|editor| editor.id);
        let restored = self.restore_session_documents();
        let Some(&first) = restored.first() else {
            return;
        };
        self.close_untouched(placeholder);
        if let Some(doc) = self.editors.iter().position(|editor| editor.id == first) {
            self.activate_doc(doc);
        }
        if let Some(state) = self.window_state.as_mut() {
            state.sidebar_focused = false;
            state.window.request_redraw();
        }
    }

    /// Close the tab of document `id`, the one the app started with, if
    /// nothing was done in it: it goes once there are others.
    fn close_untouched(&mut self, id: Option<u64>) {
        if let Some(state) = self.window_state.as_ref()
            && let Some(doc) = self.editors.iter().position(|e| Some(e.id) == id)
            && !self.editors[doc].dirty
            && self.editors[doc].source.is_none()
            && self.editors[doc].lines() == [""]
            && let Some(view) = state.views_of(doc).first().copied()
        {
            self.force_close_tab_at(view);
        }
    }

    /// Open what was open in `folder` (an absolute path) when it was last
    /// left: its files, in their panes and at their places, and the
    /// terminal if it was open.
    pub(crate) fn restore_folder_session(&mut self, folder: &Path) {
        if let Some(session) = stored_folder(folder) {
            self.open_tabs(&session);
        }
    }

    /// Open the tabs of `session`: the files that still exist, in their
    /// panes and at their places, and the documents without a file. A
    /// file that was in two panes comes back in the first.
    fn open_tabs(&mut self, session: &Session) {
        // The document the app started with goes once there are others.
        let placeholder = self.editors.first().map(|editor| editor.id);
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut restored = 0;
        // The document each pane showed (by id), the focused pane's last.
        let mut shown: Vec<u64> = Vec::new();
        let mut focused = None;
        let mut restored_panes = 0;
        let mut restored_weights = Vec::new();
        for (p, (tabs, current)) in session.panes.iter().enumerate() {
            let mut first = true;
            let mut current_doc = None;
            for (t, tab) in tabs.iter().enumerate() {
                if let Some(text) = &tab.text {
                    // A document without a file: as it was, unsaved.
                    let mut editor = crate::editor::Editor::new_empty();
                    editor.paste(text);
                    self.editors.push(editor);
                    self.show_new_document();
                } else {
                    if !tab.path.is_file() || seen.contains(&tab.path) {
                        continue;
                    }
                    seen.push(tab.path.clone());
                    self.open_file(tab.path.clone());
                }
                restored += 1;
                // The first file of a further pane opens that pane.
                if first
                    && restored_panes > 0
                    && let Some(state) = self.window_state.as_mut()
                    && state.panes.split(state.active)
                {
                    state.reflow_text();
                    self.sync_active_tab();
                }
                first = false;
                self.select_in_active(tab.line, tab.index, tab.index);
                if let Some(state) = self.window_state.as_mut() {
                    let top = tab.scroll.min(state.views[state.active].max_scroll);
                    state.set_scroll_line(state.active, top);
                }
                let id = self
                    .window_state
                    .as_ref()
                    .map(|state| self.editors[state.active_doc()].id);
                if t == *current || current_doc.is_none() {
                    current_doc = id;
                }
            }
            if first {
                continue; // nothing of this pane is left
            }
            restored_panes += 1;
            restored_weights.push(session.weights.get(p).copied().unwrap_or(1.0));
            if let Some(id) = current_doc {
                if p == session.focused {
                    focused = Some(id);
                } else {
                    shown.push(id);
                }
            }
        }
        if session.terminal && self.window_state.as_ref().is_some_and(|s| !s.terminal.open) {
            self.toggle_terminal();
            // (The keyboard stays with the documents.)
            if let Some(state) = self.window_state.as_mut() {
                state.terminal.focused = false;
            }
        }
        if restored == 0 {
            return;
        }
        if !session.weights.is_empty()
            && let Some(state) = self.window_state.as_mut()
        {
            state.panes.set_weights(&restored_weights);
        }
        self.close_untouched(placeholder);
        for id in shown.into_iter().chain(focused) {
            if let Some(doc) = self.editors.iter().position(|editor| editor.id == id) {
                self.activate_doc(doc);
            }
        }
        if let Some(state) = self.window_state.as_mut() {
            state.sidebar_focused = false;
            state.reflow_text();
            state.window.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_written_can_be_read_back() {
        let tab = |path: &str, line| Tab {
            path: PathBuf::from(path),
            text: None,
            line,
            index: 4,
            scroll: line / 2,
        };
        let session = Session {
            folder: Some(PathBuf::from("/p")),
            sidebar: true,
            panes: vec![
                (vec![tab("/p/a.rs", 10), tab("/p/b.rs", 0)], 1),
                (
                    vec![
                        tab("/p/c.md", 7),
                        Tab {
                            text: Some("notes\nto self".to_string()),
                            ..tab("", 1)
                        },
                    ],
                    0,
                ),
            ],
            weights: vec![1.0, 2.0],
            focused: 1,
            window: Some((1200, 800)),
            maximized: true,
            terminal: true,
            terminal_height: Some(240.0),
        };
        assert_eq!(session.untitled().len(), 1);
        assert_eq!(Session::parse(&session.to_json()), session);
        assert_eq!(
            Session::parse(&Session::default().to_json()),
            Session::default()
        );

        // A folder whose name is not Unicode text (Linux allows any
        // bytes) cannot be written: it is left out. (It was a panic.)
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = Session {
                folder: Some(PathBuf::from(std::ffi::OsStr::from_bytes(b"/p/caf\xe9"))),
                ..Session::parse(&session.to_json())
            };
            let read = Session::parse(&odd.to_json());
            assert_eq!(read.folder, None);
            assert_eq!(read.panes, session.panes);
        }
    }

    #[test]
    fn a_session_splits_into_the_windows_and_the_folders() {
        let file = |path: &str| Tab {
            path: PathBuf::from(path),
            text: None,
            line: 1,
            index: 0,
            scroll: 0,
        };
        let note = Tab {
            text: Some("notes".to_string()),
            ..file("")
        };
        let session = Session {
            folder: Some(PathBuf::from("/p")),
            sidebar: true,
            // The second pane shows a note; then its file is the current
            // one in the folder's part. The third holds notes alone.
            panes: vec![
                (vec![file("/p/a.rs"), file("/p/b.rs")], 1),
                (vec![file("/p/c.rs"), note.clone()], 1),
                (vec![note.clone()], 0),
            ],
            weights: vec![2.0, 1.0, 3.0],
            focused: 1,
            window: Some((900, 600)),
            maximized: false,
            terminal: true,
            terminal_height: Some(200.0),
        };
        // (Documents without a file are in neither: see `migrate_untitled`.)
        let window = session.of_window();
        assert_eq!(window.folder, None);
        assert!(window.panes.is_empty());
        assert_eq!(window.window, Some((900, 600)));
        assert_eq!(window.terminal_height, Some(200.0));
        let folder = session.of_folder(Path::new("/p"));
        assert_eq!(folder.folder.as_deref(), Some(Path::new("/p")));
        assert_eq!(
            folder.panes,
            vec![
                (vec![file("/p/a.rs"), file("/p/b.rs")], 1),
                (vec![file("/p/c.rs")], 0),
            ]
        );
        assert_eq!(folder.focused, 1);
        assert_eq!(folder.weights, vec![2.0, 1.0]);
        assert!(folder.terminal && folder.sidebar);
        // Folders' files are named the same in every build.
        assert_eq!(stable_hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(stable_hash(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn documents_without_a_file_move_out_of_the_session() {
        use crate::backup;
        let dir = std::env::temp_dir().join(format!("lighted-untitled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let backups = dir.join("backup");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("session.json");
        let note = |text: &str| Tab {
            path: PathBuf::new(),
            text: Some(text.to_string()),
            line: 0,
            index: 0,
            scroll: 0,
        };
        // As 0.12.10 wrote it: two notes, with the window's size.
        let before = Session {
            panes: vec![(vec![note("first\nnote"), note("second")], 0)],
            window: Some((900, 600)),
            terminal_height: Some(200.0),
            ..Session::default()
        };
        std::fs::write(&file, before.to_json()).unwrap();

        assert_eq!(migrate_untitled_in(&file, &backups), 2);
        // Each is a backup of its own now, the session's, for one window
        // to take: no window writes another's again.
        let kept = backup::oldest_first(backup::orphans(&backups));
        assert!(kept.iter().all(|k| k.header.kept && k.header.session));
        assert!(kept.iter().all(|k| k.header.path.is_none()));
        let texts: Vec<String> = kept.iter().map(|k| k.text().unwrap()).collect();
        assert_eq!(texts, ["first\nnote\n", "second\n"]);
        // The session keeps the rest, and holds them no longer.
        let after = Session::parse(&std::fs::read_to_string(&file).unwrap());
        assert!(after.untitled().is_empty());
        assert_eq!(after.window, Some((900, 600)));
        assert_eq!(after.terminal_height, Some(200.0));
        // Once: a second start finds none to move.
        assert_eq!(migrate_untitled_in(&file, &backups), 0);
        assert_eq!(backup::orphans(&backups).len(), 2);

        // Where they cannot be kept, they stay in the session.
        std::fs::write(&file, before.to_json()).unwrap();
        let nowhere = file.join("not-a-folder");
        assert_eq!(migrate_untitled_in(&file, &nowhere), 0);
        let still = Session::parse(&std::fs::read_to_string(&file).unwrap());
        assert_eq!(still.untitled().len(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pane_widths_are_restored_with_the_tabs() {
        use crate::app::drive::Drive;
        use crate::app::testkit::TestApp;

        let mut t = TestApp::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
        let folder = t.folder().to_path_buf();
        let tab = |name: &str| Tab {
            path: folder.join(name),
            text: None,
            line: 0,
            index: 0,
            scroll: 0,
        };
        let session = Session {
            folder: Some(folder.clone()),
            panes: vec![(vec![tab("a.txt")], 0), (vec![tab("b.txt")], 0)],
            weights: vec![1.0, 3.0],
            ..Session::default()
        };
        t.with(move |app| app.open_tabs(&session));
        t.settle();

        let (left, right, available) = t.state(|state| {
            let available = state.width() - state.doc_left();
            (state.pane_rect(0).1, state.pane_rect(1).1, available)
        });
        assert!((left - available * 0.25).abs() < 2.0, "left: {left}");
        assert!((right - available * 0.75).abs() < 2.0, "right: {right}");
        let saved = t.with(|app| app.session().expect("a session").weights);
        assert_eq!(saved, vec![1.0, 3.0]);
    }

    #[test]
    fn old_sessions_without_weights_restore_equal_panes() {
        use crate::app::drive::Drive;
        use crate::app::testkit::TestApp;

        let mut t = TestApp::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
        let folder = t.folder().to_path_buf();
        let tab = |name: &str| Tab {
            path: folder.join(name),
            text: None,
            line: 0,
            index: 0,
            scroll: 0,
        };
        let old = Session {
            folder: Some(folder.clone()),
            panes: vec![(vec![tab("a.txt")], 0), (vec![tab("b.txt")], 0)],
            ..Session::default()
        };
        let json = old.to_json();
        assert!(!json.contains("\"weights\""));
        let session = Session::parse(&json);
        t.with(move |app| app.open_tabs(&session));
        t.settle();

        let (left, right, available) = t.state(|state| {
            let available = state.width() - state.doc_left();
            (state.pane_rect(0).1, state.pane_rect(1).1, available)
        });
        assert!((left - right).abs() < 2.0, "panes: {left}, {right}");
        assert!((left + right - available).abs() < 2.0);
    }

    #[test]
    fn pane_weights_follow_restored_tabs_when_files_are_missing_or_duplicated() {
        use crate::app::drive::Drive;
        use crate::app::testkit::TestApp;

        let mut t = TestApp::open(&[
            ("a.txt", "a\n"),
            ("b.txt", "b\n"),
            ("c.txt", "c\n"),
            ("d.txt", "d\n"),
        ]);
        let folder = t.folder().to_path_buf();
        let tab = |name: &str| Tab {
            path: folder.join(name),
            text: None,
            line: 0,
            index: 0,
            scroll: 0,
        };
        let session = Session {
            folder: Some(folder.clone()),
            panes: vec![
                (vec![tab("missing-first.txt")], 0),
                (vec![tab("a.txt"), tab("missing-second.txt")], 0),
                (vec![tab("b.txt"), tab("a.txt")], 0),
                (vec![tab("a.txt")], 0),
                (vec![tab("missing-third.txt")], 0),
                (vec![tab("c.txt"), tab("d.txt")], 1),
            ],
            weights: vec![32.0, 1.0, 2.0, 4.0, 16.0, 8.0],
            ..Session::default()
        };
        t.with(move |app| app.open_tabs(&session));
        t.settle();

        let restored = t.with(|app| {
            let state = app.window_state.as_ref().unwrap();
            state
                .panes
                .list
                .iter()
                .map(|pane| {
                    pane.tabs
                        .iter()
                        .map(|&view| {
                            let source = app.editors[state.views[view].doc]
                                .source
                                .as_deref()
                                .unwrap();
                            std::path::Path::new(source)
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .into_owned()
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(
            restored,
            vec![vec!["a.txt"], vec!["b.txt"], vec!["c.txt", "d.txt"]]
        );
        let saved = t.with(|app| app.session().expect("a session").weights);
        assert_eq!(saved, vec![1.0, 2.0, 8.0]);
    }

    #[test]
    fn what_cannot_be_read_of_a_session_is_left_out() {
        assert_eq!(Session::parse(""), Session::default());
        assert_eq!(Session::parse("[1, 2]"), Session::default());
        let session = Session::parse(
            r#"{ "folder": 7, "panes": [ { "tabs": [ { "path": "/a" }, { "line": 3 }, 5 ] } ] }"#,
        );
        assert_eq!(session.folder, None);
        assert_eq!(session.panes.len(), 1);
        assert!(session.weights.is_empty(), "old sessions need no weights");
        assert_eq!(session.panes[0].0.len(), 1);
        assert_eq!(session.panes[0].0[0].path, PathBuf::from("/a"));
    }
}
