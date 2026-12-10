//! `lighted --context`: a few lines on what the user has open in lighted,
//! for a coding agent's prompt. Claude Code runs it as a `UserPromptSubmit`
//! hook, and what it prints goes along with every prompt the user sends:
//! then "fix this" needs no `editor_state` call to find out what "this" is.
//!
//! It asks the window that has the project open (chosen as `lighted --mcp`
//! chooses, see `bridge`) for its `editor_state`, briefly, and prints
//! nothing at all when there is none: a hook must not hold up the prompt,
//! nor fill it with errors.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::mcp::bridge;

/// How long the window may take to answer. (A prompt waits for it.)
const TIMEOUT: Duration = Duration::from_secs(2);

/// The most selected text quoted, in characters.
const MAX_SELECTION: usize = 2_000;

/// The most files named in one list.
const MAX_LISTED: usize = 10;

/// Print the editor's state for the project of the hook's working
/// directory (given on standard input, as Claude Code does) or else of the
/// current one. Always succeeds: with no window, nothing is printed.
pub(crate) fn run() -> i32 {
    let cwd = hook_cwd()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    if let Ok(state) = bridge::call_editor_within("editor_state", &json!({}), &cwd, TIMEOUT) {
        let text = describe(&state, &cwd);
        if !text.is_empty() {
            println!("{text}");
        }
    }
    0
}

/// The working directory a hook is given: the `cwd` of the JSON on
/// standard input. (Nothing is read from a terminal.)
fn hook_cwd() -> Option<PathBuf> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return None;
    }
    let mut input = String::new();
    stdin.take(1 << 20).read_to_string(&mut input).ok()?;
    let input: Value = serde_json::from_str(&input).ok()?;
    input["cwd"].as_str().map(PathBuf::from)
}

/// A document's name as `editor_state` gives it: its path, relative to
/// `cwd` if it is inside, or its title.
fn name(entry: &Value, cwd: &Path) -> String {
    match entry["path"].as_str() {
        Some(path) => {
            let path = Path::new(path);
            path.strip_prefix(cwd).unwrap_or(path).display().to_string()
        }
        None => entry["title"].as_str().unwrap_or("untitled").to_string(),
    }
}

/// `names`, at most `MAX_LISTED` of them, with how many more there are.
fn list(names: &[String]) -> String {
    let mut text = names
        .iter()
        .take(MAX_LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX_LISTED {
        text.push_str(&format!(" and {} more", names.len() - MAX_LISTED));
    }
    text
}

/// The editor's state, `editor_state`'s answer, as a few lines of text.
fn describe(state: &Value, cwd: &Path) -> String {
    let mut lines = vec!["What the user has open in lighted, their editor, right now:".to_string()];
    let active = &state["active"];
    // An empty new document (no file, nothing typed or selected) says
    // nothing about what the user means.
    let blank = active["path"].is_null()
        && active["unsaved_changes"] != true
        && active["selection"]["text"].is_null();
    if active.is_object() && !blank {
        let mut line = format!(
            "- Active: {}, line {}, column {}",
            name(active, cwd),
            active["cursor"]["line"],
            active["cursor"]["column"]
        );
        if active["unsaved_changes"] == true {
            line.push_str(" (unsaved changes)");
        }
        let view = &active["lines_in_view"];
        if view.is_object() {
            line.push_str(&format!(
                "; lines {}–{} in view",
                view["first"], view["last"]
            ));
        }
        lines.push(line);
        let selection = &active["selection"];
        if let Some(text) = selection["text"].as_str() {
            let (from, to) = (&selection["start"], &selection["end"]);
            let place = if from["line"] == to["line"] {
                format!(
                    "line {}, columns {}–{}",
                    from["line"], from["column"], to["column"]
                )
            } else {
                format!("lines {}–{}", from["line"], to["line"])
            };
            let count = text.chars().count();
            let shown: String = text.chars().take(MAX_SELECTION).collect();
            lines.push(format!("- Selected ({place}):"));
            lines.push("```".to_string());
            lines.push(shown.trim_end_matches('\n').to_string());
            lines.push("```".to_string());
            if count > MAX_SELECTION {
                lines.push(format!(
                    "  (the selection has {count} characters; editor_state gives it whole)"
                ));
            }
        }
    }
    let terminal = &state["terminal_selection"];
    if let Some(text) = terminal["text"].as_str() {
        let count = text.chars().count();
        let shown: String = text.chars().take(MAX_SELECTION).collect();
        lines.push(format!(
            "- Selected in the terminal (the {} tab):",
            terminal["terminal"].as_str().unwrap_or("terminal")
        ));
        lines.push("```".to_string());
        lines.push(shown.trim_end_matches('\n').to_string());
        lines.push("```".to_string());
        if count > MAX_SELECTION {
            lines.push(format!(
                "  (the selection has {count} characters; editor_state gives it whole)"
            ));
        }
    }
    // Text documents only: review and diff tabs have a `kind`.
    let documents: Vec<&Value> = state["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d.get("kind").is_none())
        .collect();
    let unsaved: Vec<String> = documents
        .iter()
        .filter(|d| d["unsaved_changes"] == true)
        .map(|d| name(d, cwd))
        .collect();
    if !unsaved.is_empty() {
        lines.push(format!(
            "- Unsaved changes in: {} (read_buffer has the user's version)",
            list(&unsaved)
        ));
    }
    let problems: Vec<String> = documents
        .iter()
        .filter_map(|d| {
            let (errors, warnings) = (d["errors"].as_u64()?, d["warnings"].as_u64()?);
            let count = |n: u64, what: &str| match n {
                0 => None,
                1 => Some(format!("1 {what}")),
                n => Some(format!("{n} {what}s")),
            };
            let counts: Vec<String> = [count(errors, "error"), count(warnings, "warning")]
                .into_iter()
                .flatten()
                .collect();
            (!counts.is_empty()).then(|| format!("{} ({})", name(d, cwd), counts.join(", ")))
        })
        .collect();
    if !problems.is_empty() {
        lines.push(format!("- Problems in open files: {}", list(&problems)));
    }
    let mut waiting = Vec::new();
    for proposal in state["proposals_waiting"].as_array().into_iter().flatten() {
        waiting.push(format!(
            "proposed change {} \"{}\"",
            proposal["id"],
            proposal["summary"].as_str().unwrap_or("")
        ));
    }
    for question in state["questions_waiting"].as_array().into_iter().flatten() {
        let text = question["question"].as_str().unwrap_or("");
        let first = text.lines().next().unwrap_or("");
        waiting.push(format!("question {} \"{first}\"", question["id"]));
    }
    if !waiting.is_empty() {
        lines.push(format!(
            "- Waiting for the user's decision: {}",
            waiting.join("; ")
        ));
    }
    if lines.len() == 1 {
        return String::new();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_is_told_in_a_few_lines() {
        let state = json!({
            "project_root": "/p",
            "active": {
                "path": "/p/src/main.rs",
                "unsaved_changes": true,
                "cursor": { "line": 7, "column": 22 },
                "selection": {
                    "start": { "line": 7, "column": 17 },
                    "end": { "line": 7, "column": 20 },
                    "text": "add",
                },
                "lines_in_view": { "first": 1, "last": 30 },
            },
            "documents": [
                { "path": "/p/src/main.rs", "unsaved_changes": true, "errors": 1, "warnings": 2 },
                { "path": "/elsewhere/x.rs", "unsaved_changes": false, "errors": 0, "warnings": 1 },
                { "title": "Proposed: main.rs", "unsaved_changes": false, "kind": "proposed change", "errors": 0, "warnings": 0 },
            ],
            "proposals_waiting": [ { "id": 3, "summary": "Rename to sum", "files": [] } ],
            "questions_waiting": [ { "id": 4, "question": "Which name?\nMore." } ],
        });
        let text = describe(&state, Path::new("/p"));
        let expected = "\
What the user has open in lighted, their editor, right now:
- Active: src/main.rs, line 7, column 22 (unsaved changes); lines 1–30 in view
- Selected (line 7, columns 17–20):
```
add
```
- Unsaved changes in: src/main.rs (read_buffer has the user's version)
- Problems in open files: src/main.rs (1 error, 2 warnings), /elsewhere/x.rs (1 warning)
- Waiting for the user's decision: proposed change 3 \"Rename to sum\"; question 4 \"Which name?\"";
        assert_eq!(text, expected);
    }

    #[test]
    fn a_long_selection_is_cut_and_nothing_much_says_little() {
        let long = "x".repeat(MAX_SELECTION + 5);
        let state = json!({
            "active": {
                "title": "untitled",
                "cursor": { "line": 1, "column": 1 },
                "selection": {
                    "start": { "line": 1, "column": 1 },
                    "end": { "line": 1, "column": 2006 },
                    "text": long,
                },
            },
            "documents": [],
        });
        let text = describe(&state, Path::new("/p"));
        assert!(text.contains("has 2005 characters"), "{text}");
        assert!(!text.contains(&"x".repeat(MAX_SELECTION + 1)));
        // No active document, nothing open: nothing to say.
        assert_eq!(describe(&json!({ "documents": [] }), Path::new("/p")), "");
        // A selection in the terminal is told, too.
        let terminal = json!({
            "documents": [],
            "terminal_selection": { "terminal": "fish", "text": "error[E0308]: mismatched types" },
        });
        assert_eq!(
            describe(&terminal, Path::new("/p")),
            "What the user has open in lighted, their editor, right now:\n\
             - Selected in the terminal (the fish tab):\n```\nerror[E0308]: mismatched types\n```"
        );
        // Nor an empty new document.
        let blank = json!({
            "active": { "title": "untitled", "unsaved_changes": false, "cursor": { "line": 1, "column": 1 } },
            "documents": [ { "title": "untitled", "unsaved_changes": false, "errors": 0, "warnings": 0 } ],
        });
        assert_eq!(describe(&blank, Path::new("/p")), "");
    }
}
