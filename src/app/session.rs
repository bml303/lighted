//! The session: which folder, files and panes were open when the app was
//! last quit, so that starting it without arguments picks up there.
//!
//! It is kept in `lighted/session.json` in the user's config directory
//! (or the file `$LIGHTED_SESSION` names), written on quit.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::app::Application;
use crate::app::keymap::config_dir;

/// A file open in a tab, and where in it the tab was.
#[derive(Clone, Debug, PartialEq)]
struct Tab {
    path: PathBuf,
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
                        json!({
                            "path": tab.path, "line": tab.line,
                            "index": tab.index, "scroll": tab.scroll,
                        })
                    })
                    .collect();
                json!({ "tabs": tabs, "current": current })
            })
            .collect();
        let session = json!({
            "folder": self.folder, "sidebar": self.sidebar,
            "panes": panes, "focused": self.focused,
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
            Some(Tab {
                path: PathBuf::from(value.get("path")?.as_str()?),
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
        }
    }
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
        let mut session = Session {
            folder: state.sidebar_root.as_deref().map(absolute),
            sidebar: state.sidebar_open,
            panes: Vec::new(),
            focused: 0,
        };
        for (p, pane) in state.panes.list.iter().enumerate() {
            let mut tabs = Vec::new();
            let mut current = 0;
            for &v in &pane.tabs {
                let view = &state.views[v];
                let editor = &self.editors[view.doc];
                // Only files can be opened again: no untitled documents,
                // no previews.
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
    pub(crate) fn save_session(&self) {
        let (Some(session), Some(path)) = (self.session(), session_path()) else {
            return;
        };
        if !self.keep_session && session.folder.is_none() {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(err) = std::fs::write(&path, session.to_json()) {
            eprintln!("lighted: could not write {}: {err}", path.display());
        }
    }

    /// Open what was open when the app was last quit: the folder, and the
    /// files that still exist, in their panes and at their places. A file
    /// that was open in two panes comes back in the first.
    pub(crate) fn restore_session(&mut self) {
        let Some(json) = session_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
            return;
        };
        let session = Session::parse(&json);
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
        // The tab each pane showed, and the focused pane's last.
        let mut shown: Vec<PathBuf> = Vec::new();
        let mut focused = None;
        let mut restored_panes = 0;
        for (p, (tabs, current)) in session.panes.iter().enumerate() {
            let mut first = true;
            let mut current_path = None;
            for (t, tab) in tabs.iter().enumerate() {
                if !tab.path.is_file() || seen.contains(&tab.path) {
                    continue;
                }
                seen.push(tab.path.clone());
                self.open_file(tab.path.clone());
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
                if t == *current || current_path.is_none() {
                    current_path = Some(tab.path.clone());
                }
            }
            if first {
                continue; // nothing of this pane is left
            }
            restored_panes += 1;
            if let Some(path) = current_path {
                if p == session.focused {
                    focused = Some(path);
                } else {
                    shown.push(path);
                }
            }
        }
        if seen.is_empty() {
            return;
        }
        if let Some(state) = self.window_state.as_ref()
            && let Some(doc) = self.editors.iter().position(|e| Some(e.id) == placeholder)
            && !self.editors[doc].dirty
            && let Some(view) = state.views_of(doc).first().copied()
        {
            self.force_close_tab_at(view);
        }
        for path in shown.into_iter().chain(focused) {
            self.open_file(path); // open already: this shows its tab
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
            line,
            index: 4,
            scroll: line / 2,
        };
        let session = Session {
            folder: Some(PathBuf::from("/p")),
            sidebar: true,
            panes: vec![
                (vec![tab("/p/a.rs", 10), tab("/p/b.rs", 0)], 1),
                (vec![tab("/p/c.md", 7)], 0),
            ],
            focused: 1,
        };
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
