//! Problems: everything the language servers have to say about the
//! project — errors, warnings, notes — in one list, and stepping through
//! the active document's.
//!
//! Servers publish diagnostics for files that are not open too (a build
//! error in another module); `Application::problems` keeps them all, by
//! URI, as they come in.

use std::path::PathBuf;

use crate::app::Application;
use crate::app::palette::project_root_of;
use crate::lsp;
use crate::view::palette::{PaletteMode, SymbolRow};
use crate::view::style::lsp_char_to_byte;

/// What a diagnostic of `severity` is called in the list.
fn severity_name(severity: u8) -> &'static str {
    match severity {
        1 => "error",
        2 => "warning",
        _ => "note",
    }
}

/// The rows of the problems list for `problems` (diagnostics by URI), with
/// paths shown relative to `root`: errors first, then warnings, then
/// notes, each group by file and line. Hints (unused code grayed out and
/// the like) are left out. Also how many errors and warnings there are.
pub(crate) fn problem_rows(
    problems: &std::collections::HashMap<String, Vec<lsp::Diagnostic>>,
    root: &std::path::Path,
) -> (Vec<SymbolRow>, usize, usize) {
    let mut found: Vec<(u8, String, PathBuf, &lsp::Diagnostic)> = Vec::new();
    for (uri, diagnostics) in problems {
        let Some(path) = lsp::uri_to_path(uri) else {
            continue;
        };
        let shown = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        for diagnostic in diagnostics.iter().filter(|d| d.severity <= 3) {
            found.push((diagnostic.severity, shown.clone(), path.clone(), diagnostic));
        }
    }
    found.sort_by(|a, b| {
        (a.0, &a.1, a.3.start_line, a.3.start_char).cmp(&(
            b.0,
            &b.1,
            b.3.start_line,
            b.3.start_char,
        ))
    });
    let count = |severity: u8| found.iter().filter(|row| row.0 == severity).count();
    let (errors, warnings) = (count(1), count(2));
    let rows = found
        .into_iter()
        .map(|(severity, shown, path, diagnostic)| {
            let message = diagnostic.message.lines().next().unwrap_or_default();
            // (A problem that spans lines is marked on its first.)
            let end = if diagnostic.end_line == diagnostic.start_line {
                diagnostic.end_char
            } else {
                diagnostic.start_char
            };
            SymbolRow {
                name: message.to_string(),
                label: format!(
                    "{:<7} {shown}:{}  {message}",
                    severity_name(severity),
                    diagnostic.start_line + 1
                ),
                path,
                line: diagnostic.start_line,
                start: diagnostic.start_char,
                end,
            }
        })
        .collect();
    (rows, errors, warnings)
}

impl Application {
    /// Ctrl+Shift+M: list the project's problems in the palette, or close
    /// the list if it is open.
    pub(crate) fn toggle_problems(&mut self) {
        let Some(state) = self.window_state.as_mut() else {
            return;
        };
        if matches!(&state.palette, Some(p) if matches!(p.mode, PaletteMode::Problems { .. })) {
            state.close_palette();
            return;
        }
        // (Paths are shown relative to it; with no folder, whole.)
        let root = project_root_of(state).unwrap_or_default();
        let root = crate::platform::canonicalize(&root).unwrap_or(root);
        let (rows, errors, warnings) = problem_rows(&self.problems, &root);
        if rows.is_empty() {
            let servers = !self.lsp_clients.is_empty();
            self.notify(if servers {
                "No problems".to_string()
            } else {
                "No problems (no language server is running)".to_string()
            });
            return;
        }
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let summary = format!(
            "{errors} error{}, {warnings} warning{}",
            plural(errors),
            plural(warnings)
        );
        state.open_palette(PaletteMode::Problems { rows, summary }, String::new());
    }

    /// F8 / Shift+F8: go to the next (`forward`) or the previous problem
    /// of the active document, from the cursor, wrapping around. Its
    /// message shows in the status bar, as for any problem the cursor is on.
    pub(crate) fn step_problem(&mut self, forward: bool) {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &self.editors[doc];
        let byte = |line: usize, character: usize| {
            let text = editor.lines().get(line).map_or("", String::as_str);
            lsp_char_to_byte(text, character)
        };
        // Where each problem starts and ends, as positions in the text.
        let mut places: Vec<((usize, usize), (usize, usize))> = editor
            .diagnostics
            .iter()
            .filter(|d| d.severity <= 3 && d.start_line < editor.lines().len())
            .map(|d| {
                let start = (d.start_line, byte(d.start_line, d.start_char));
                let end = if d.end_line == d.start_line {
                    (d.end_line, byte(d.end_line, d.end_char))
                } else {
                    start
                };
                (start, end)
            })
            .collect();
        places.sort_unstable();
        places.dedup();
        if places.is_empty() {
            self.notify("No problems in this file".to_string());
            return;
        }
        // (From where the selection starts: a problem just gone to is
        // selected, and must not be found again.)
        let cursor = (editor.cursor.line, editor.cursor.index);
        let anchor = (editor.anchor.line, editor.anchor.index);
        let from = cursor.min(anchor);
        let target = if forward {
            places
                .iter()
                .find(|(start, _)| *start > from)
                .or(places.first())
        } else {
            places
                .iter()
                .rev()
                .find(|(start, _)| *start < from)
                .or(places.last())
        };
        let Some(&((line, start), (_, end))) = target else {
            return;
        };
        self.select_in_active(line, start, end.max(start));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn diagnostic(line: usize, severity: u8, message: &str) -> lsp::Diagnostic {
        lsp::Diagnostic {
            start_line: line,
            start_char: 4,
            end_line: line,
            end_char: 9,
            severity,
            message: message.to_string(),
            raw: serde_json::Value::Null,
        }
    }

    #[test]
    fn problems_are_listed_errors_first() {
        let mut problems = HashMap::new();
        problems.insert(
            "file:///p/src/b.rs".to_string(),
            vec![
                diagnostic(9, 2, "unused variable\nhelp: remove it"),
                diagnostic(2, 1, "mismatched types"),
                diagnostic(5, 4, "inactive code"),
            ],
        );
        problems.insert(
            "file:///p/src/a.rs".to_string(),
            vec![diagnostic(0, 1, "cannot find value")],
        );
        let (rows, errors, warnings) = problem_rows(&problems, std::path::Path::new("/p"));
        // (Paths are shown the system's way: `src\a.rs` on Windows.)
        let labels: Vec<String> = rows
            .iter()
            .map(|row| row.label.replace(std::path::MAIN_SEPARATOR, "/"))
            .collect();
        assert_eq!(
            labels,
            [
                "error   src/a.rs:1  cannot find value",
                "error   src/b.rs:3  mismatched types",
                "warning src/b.rs:10  unused variable",
            ]
        );
        assert_eq!((errors, warnings), (2, 1));
        assert_eq!((rows[1].line, rows[1].start, rows[1].end), (2, 4, 9));
    }
}
