//! Go to symbol: a list of what the active file defines, or a search
//! through what the whole project defines, both answered by the language
//! server.

use std::path::PathBuf;

use serde_json::Value;

use crate::app::Application;
use crate::app::palette::project_root_of;
use crate::lsp;
use crate::view::palette::{PaletteMode, SymbolRow};
use crate::view::style::lsp_char_to_byte;

/// A request for symbols the server has not answered yet.
pub(crate) struct PendingSymbols {
    /// The server asked, and the id its answer will carry.
    server: String,
    id: i64,
    /// The document asked about (its URI), or the project.
    uri: Option<String>,
    /// What was searched for, in the project.
    query: String,
}

/// The rows for `symbols`, with files named relative to `root`. Symbols
/// of the file that was asked about say what they belong to; those found
/// in the project say where they are.
fn rows(symbols: Vec<lsp::Symbol>, root: &std::path::Path, project: bool) -> Vec<SymbolRow> {
    symbols
        .into_iter()
        .filter_map(|symbol| {
            let path = lsp::uri_to_path(&symbol.location.uri)?;
            let mut label = format!("{:<9} {}", symbol.kind, symbol.name);
            let mut origin = symbol.container.clone().unwrap_or_default();
            if project {
                let shown = path.strip_prefix(root).unwrap_or(&path);
                if !origin.is_empty() {
                    origin.push_str(", ");
                }
                origin.push_str(&shown.display().to_string());
            }
            if !origin.is_empty() {
                label.push_str(&format!("  — {origin}"));
            }
            let start = symbol.location.character;
            let end = match symbol.location.end {
                (line, end) if line == symbol.location.line => end.max(start),
                _ => start,
            };
            Some(SymbolRow {
                name: symbol.name,
                label,
                path,
                line: symbol.location.line,
                start,
                end,
            })
        })
        .collect()
}

impl Application {
    /// Open the list of the active file's symbols, or — with `project` —
    /// the search for the project's; close it if it is open.
    pub(crate) fn toggle_symbols(&mut self, project: bool) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let open = matches!(
            &state.palette,
            Some(p) if matches!(&p.mode, PaletteMode::Symbols { project: p, .. } if *p == project)
        );
        if open {
            state.close_palette();
            return;
        }
        let (Some(server), Some(uri)) = (self.lsp_server.clone(), self.lsp_uri.clone()) else {
            self.notify("No language server for this file".to_string());
            return;
        };
        if project {
            // Nothing to list until something is typed.
            self.symbols_pending = None;
            state.open_palette(
                PaletteMode::Symbols {
                    symbols: Vec::new(),
                    project: true,
                },
                String::new(),
            );
            return;
        }
        // The answer opens the list (see `symbols_response`).
        self.notify_doc_change();
        let id = self
            .lsp_clients
            .get_mut(&server)
            .and_then(|client| client.document_symbols(&uri));
        self.symbols_pending = id.map(|id| PendingSymbols {
            server,
            id,
            uri: Some(uri),
            query: String::new(),
        });
    }

    /// The palette's query may have changed: if it is searching the
    /// project's symbols, ask the server for those matching it now.
    pub(crate) fn ask_project_symbols(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        let Some(palette) = state.palette.as_mut() else {
            return;
        };
        let PaletteMode::Symbols {
            symbols,
            project: true,
        } = &mut palette.mode
        else {
            return;
        };
        let query = palette.input.text().to_string();
        if self
            .symbols_pending
            .as_ref()
            .is_some_and(|pending| pending.uri.is_none() && pending.query == query)
        {
            return; // asked already
        }
        if query.is_empty() {
            self.symbols_pending = None;
            symbols.clear();
            state.palette_refresh();
            return;
        }
        let Some(server) = self.lsp_server.clone() else {
            return;
        };
        let id = self
            .lsp_clients
            .get_mut(&server)
            .and_then(|client| client.workspace_symbols(&query));
        self.symbols_pending = id.map(|id| PendingSymbols {
            server,
            id,
            uri: None,
            query,
        });
    }

    /// A response arrived from `server`: if it answers the pending
    /// request for symbols, list them. Returns whether it was that answer.
    pub(crate) fn symbols_response(&mut self, server: &str, message: &Value) -> bool {
        let is_answer = self.symbols_pending.as_ref().is_some_and(|pending| {
            pending.server == server && message["id"].as_i64() == Some(pending.id)
        });
        if !is_answer {
            return false;
        }
        let (Some(pending), Some(state)) =
            (self.symbols_pending.take(), self.window_state.as_mut())
        else {
            return true;
        };
        // (Paths are shown relative to it; with no folder, whole.)
        let root = project_root_of(state).unwrap_or_default();
        let root = crate::platform::canonicalize(&root).unwrap_or(root);
        match pending.uri {
            // A file's symbols: open the list — if that file is still
            // the one in front.
            Some(uri) => {
                if self.lsp_uri.as_deref() != Some(uri.as_str()) {
                    return true;
                }
                let symbols = rows(lsp::parse_symbols(&message["result"], &uri), &root, false);
                if symbols.is_empty() {
                    self.notify("No symbols in this file".to_string());
                    return true;
                }
                state.open_palette(
                    PaletteMode::Symbols {
                        symbols,
                        project: false,
                    },
                    String::new(),
                );
            }
            // The project's: fill the list that is waiting, unless the
            // query has moved on (then a newer answer is on its way).
            None => {
                let Some(palette) = state.palette.as_mut() else {
                    return true;
                };
                let PaletteMode::Symbols {
                    symbols,
                    project: true,
                } = &mut palette.mode
                else {
                    return true;
                };
                if palette.input.text() != pending.query {
                    return true;
                }
                *symbols = rows(lsp::parse_symbols(&message["result"], ""), &root, true);
                state.palette_refresh();
            }
        }
        true
    }

    /// Go to a symbol picked from the list: `start..end` (in UTF-16
    /// units) on `line` of the file `path`.
    pub(crate) fn goto_symbol(&mut self, path: PathBuf, line: usize, start: usize, end: usize) {
        self.remember_place();
        self.open_file(path);
        let range = self
            .window_state
            .as_ref()
            .and_then(|s| self.editors[s.active_doc()].lines().get(line))
            .map_or((0, 0), |text| {
                (lsp_char_to_byte(text, start), lsp_char_to_byte(text, end))
            });
        self.select_in_active(line, range.0, range.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_say_what_a_symbol_is_and_where_it_belongs() {
        let symbol = |name: &str, kind, container: Option<&str>, uri: &str| lsp::Symbol {
            name: name.to_string(),
            kind,
            container: container.map(String::from),
            location: lsp::Location {
                uri: uri.to_string(),
                line: 3,
                character: 4,
                end: (3, 9),
            },
        };
        let root = std::path::Path::new("/p");
        let symbols = vec![
            symbol("parse", "function", None, "file:///p/src/a.rs"),
            symbol("zoom", "field", Some("Settings"), "file:///p/src/a.rs"),
            symbol("odd", "symbol", None, "untitled:1"),
        ];
        let listed = rows(symbols.clone(), root, false);
        let labels: Vec<&str> = listed.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["function  parse", "field     zoom  — Settings"]);
        assert_eq!((listed[0].line, listed[0].start, listed[0].end), (3, 4, 9));
        let listed = rows(symbols, root, true);
        // (Paths are shown the system's way: `src\a.rs` on Windows.)
        let labels: Vec<String> = listed
            .iter()
            .map(|row| row.label.replace(std::path::MAIN_SEPARATOR, "/"))
            .collect();
        assert_eq!(
            labels,
            [
                "function  parse  — src/a.rs",
                "field     zoom  — Settings, src/a.rs"
            ]
        );
    }
}
