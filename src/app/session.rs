//! The session: which folder, files and panes were open when the app was
//! last quit, so that starting it without arguments picks up there.
//!
//! It is kept in `lighted/session.json` in the user's config directory
//! (or the file `$LIGHTED_SESSION` names), written on quit — and every
//! half minute in which something about it changed, should there be no
//! quit.
//!
//! Documents that were never saved to a file are kept in it whole, so
//! quitting does not ask about them: they are back at the next start.

use std::path::PathBuf;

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
    /// The text of a document without a file.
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
                        let mut value = json!({
                            "path": tab.path, "line": tab.line,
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
        let session = json!({
            "folder": self.folder, "sidebar": self.sidebar,
            "panes": panes, "focused": self.focused,
            "window": self.window.map(|(width, height)| json!([width, height])),
            "maximized": self.maximized,
            "terminal": self.terminal, "terminal_height": self.terminal_height,
        });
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
        Session {
            folder: value["folder"].as_str().map(PathBuf::from),
            sidebar: value["sidebar"].as_bool().unwrap_or(false),
            panes,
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
    if let Some(path) = std::env::var_os("LIGHTED_SESSION").filter(|p| !p.is_empty()) {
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
                // Files are opened again, and documents without one come
                // with their text (unless there is none); previews and
                // the like are left out.
                if editor.read_only {
                    continue;
                }
                let text = match editor.source {
                    Some(_) => None,
                    None => Some(editor.text()).filter(|text| !text.is_empty()),
                };
                if editor.source.is_none() && text.is_none() {
                    continue;
                }
                // (The editor has the cursor of the view with the keyboard.)
                let cursor = if view.holds_cursor || v == state.active {
                    editor.cursor
                } else {
                    view.cursor
                };
                if v == pane.current {
                    current = tabs.len();
                }
                let source = editor.source.as_deref().map(std::path::Path::new);
                tabs.push(Tab {
                    path: source.map(absolute).unwrap_or_default(),
                    text,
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
        }
        Some(session)
    }

    /// Remember what is open, for the next start. (Not when this run was
    /// started to look at one file and never opened a folder: that is no
    /// session to come back to.)
    pub(crate) fn save_session(&mut self) {
        let (Some(mut session), Some(path)) = (self.session(), session_path()) else {
            return;
        };
        if !self.session_kept() {
            return;
        }
        // A run that did not open the last session must not lose the
        // documents that exist nowhere but in it: they are taken along.
        // (Read once, before the file is first written.)
        let restored = self.session_restored;
        let carried = self.session_carried.get_or_insert_with(|| {
            let stored = stored().filter(|_| !restored);
            stored.map(|stored| stored.untitled()).unwrap_or_default()
        });
        if !carried.is_empty() {
            match session.panes.first_mut() {
                Some((tabs, _)) => tabs.extend(carried.iter().cloned()),
                None => session.panes.push((carried.clone(), 0)),
            }
        }
        if !session.maximized {
            self.session_window = session.window;
        }
        let json = session.to_json();
        self.session_saved_at = std::time::Instant::now();
        if json == self.session_written {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::write(&path, &json) {
            Ok(()) => self.session_written = json,
            Err(err) => eprintln!("lighted: could not write {}: {err}", path.display()),
        }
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

    /// Is `editor` a document that lives in the session: one without a
    /// file, which is back at the next start, unsaved as it is?
    pub(crate) fn lives_in_session(&self, editor: &crate::editor::Editor) -> bool {
        editor.source.is_none() && !editor.read_only && self.session_kept()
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

    /// Open what was open when the app was last quit: the folder, and the
    /// files that still exist, in their panes and at their places. A file
    /// that was open in two panes comes back in the first.
    pub(crate) fn restore_session(&mut self) {
        self.session_restored = true;
        let Some(session) = stored() else {
            return;
        };
        if let Some(state) = self.window_state.as_mut()
            && let Some(height) = session.terminal_height.filter(|h| h.is_finite())
        {
            state.terminal.height = height.clamp(60.0, 2000.0);
        }
        if let Some(folder) = session.folder.filter(|folder| folder.is_dir()) {
            if session.sidebar {
                self.show_folder(folder);
            } else if let Some(state) = self.window_state.as_mut() {
                state.sidebar_root = Some(folder);
            }
        }
        // The document the app started with goes once there are others.
        let placeholder = self.editors.first().map(|editor| editor.id);
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut restored = 0;
        // The document each pane showed (by id), the focused pane's last.
        let mut shown: Vec<u64> = Vec::new();
        let mut focused = None;
        let mut restored_panes = 0;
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
        if let Some(state) = self.window_state.as_ref()
            && let Some(doc) = self.editors.iter().position(|e| Some(e.id) == placeholder)
            && !self.editors[doc].dirty
            && let Some(view) = state.views_of(doc).first().copied()
        {
            self.force_close_tab_at(view);
        }
        for id in shown.into_iter().chain(focused) {
            if let Some(doc) = self.editors.iter().position(|editor| editor.id == id) {
                self.activate_doc(doc);
            }
        }
        if let Some(state) = self.window_state.as_mut() {
            state.sidebar_focused = false;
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
        assert_eq!(session.panes[0].0.len(), 1);
        assert_eq!(session.panes[0].0[0].path, PathBuf::from("/a"));
    }
}
