//! Snippets: the user's own, from a file, and stepping through the stops
//! of whichever snippet was inserted last (the language servers' come in
//! through completion: see `app::completion`).
//!
//! The file maps a language's name — or `"*"` for every language — to
//! its snippets, each a word and what the word expands to when Tab is
//! pressed after it:
//!
//! ```json
//! { "rust": { "pfn": "pub fn ${1:name}($2) {\n\t$0\n}" },
//!   "*":    { "todo": ["TODO(${1:me}): $0"] } }
//! ```
//!
//! A body may be a list of lines. The syntax is `snippet`'s.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::app::Application;
use crate::app::completion::word_start;
use crate::app::keymap::config_dir;
use crate::language;

/// What a new snippets file starts with: one snippet to show the form.
const SNIPPETS_TEMPLATE: &str = "{\n  \"*\": {\n    \"todo\": \"TODO(${1:name}): $0\"\n  }\n}\n";

/// The snippets file's location: `$LIGHTED_SNIPPETS` if set, otherwise
/// `lighted/snippets.json` in the user's config directory.
pub(crate) fn snippets_path() -> Option<PathBuf> {
    if let Some(path) = crate::platform::var_os("LIGHTED_SNIPPETS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    Some(config_dir()?.join("snippets.json"))
}

/// The user's snippets: by language (or `*`), by the word that expands.
pub(crate) type Snippets = HashMap<String, HashMap<String, String>>;

/// Read a snippets file. What cannot be understood is left out and
/// described in the list returned with the rest. Text that is no JSON
/// object is an error. (An empty file is one without snippets.)
fn parse(json: &str) -> Result<(Snippets, Vec<String>), String> {
    let mut snippets = Snippets::new();
    let mut problems = Vec::new();
    if json.trim().is_empty() {
        return Ok((snippets, problems));
    }
    let languages = match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(languages)) => languages,
        Ok(_) => return Err("the file must be a JSON object".to_string()),
        Err(err) => return Err(format!("not valid JSON ({err})")),
    };
    for (name, entries) in languages {
        let Value::Object(entries) = entries else {
            problems.push(format!("\"{name}\" must be an object of snippets"));
            continue;
        };
        for (word, body) in entries {
            let body = match body {
                Value::String(body) => Some(body),
                Value::Array(lines) => lines
                    .iter()
                    .map(|line| line.as_str())
                    .collect::<Option<Vec<&str>>>()
                    .map(|lines| lines.join("\n")),
                _ => None,
            };
            match body {
                Some(body) if !word.is_empty() => {
                    snippets.entry(name.clone()).or_default().insert(word, body);
                }
                _ => problems.push(format!("\"{word}\" must be text or a list of lines")),
            }
        }
    }
    Ok((snippets, problems))
}

impl Application {
    /// (Re)load the snippets file. Problems are reported in the status
    /// bar; with `confirm`, so is success. A file that cannot be read at
    /// all changes nothing. (Saved with a bracket missing, in the middle of
    /// editing it, it left no snippets.)
    pub(crate) fn reload_snippets(&mut self, confirm: bool) {
        let json = match snippets_path().map(std::fs::read_to_string) {
            Some(Ok(json)) => Ok(json),
            // No snippets file is the normal case.
            Some(Err(err)) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
            _ => Ok(String::new()),
        };
        let problems = match json.and_then(|json| parse(&json)) {
            Ok((snippets, problems)) => {
                self.snippets = snippets;
                problems
            }
            Err(why) => vec![why, "nothing changed".to_string()],
        };
        if !problems.is_empty() {
            let problem = format!("Snippets: {}", problems.join("; "));
            eprintln!("lighted: {problem}");
            self.notify(problem);
        } else if confirm {
            self.notify("Snippets applied".to_string());
        }
    }

    /// Open the snippets file in a tab, creating it first if need be.
    pub(crate) fn open_snippets_file(&mut self) {
        let Some(path) = snippets_path() else {
            self.notify("No config directory found for the snippets file".to_string());
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, SNIPPETS_TEMPLATE));
            if let Err(err) = created {
                self.notify(format!("Could not create {}: {err}", path.display()));
                return;
            }
        }
        self.open_file(path);
        self.notify(
            "Per language (or \"*\"): \"word\": \"text with ${1:stops} and $0\". Tab after the word expands it. Saving applies."
                .to_string(),
        );
    }

    /// Whether `source` (a document's path) is the snippets file.
    pub(crate) fn is_snippets_file(source: &str) -> bool {
        let Some(path) = snippets_path() else {
            return false;
        };
        let canonical = |p: &std::path::Path| crate::platform::canonicalize(p).ok();
        let source = std::path::Path::new(source);
        source == path || (canonical(source).is_some() && canonical(source) == canonical(&path))
    }

    /// Tab (or, `back`, Shift+Tab) in the document: move to the next stop
    /// of the snippet being filled in, or expand the word in front of the
    /// cursor if it is one of the user's snippets. False if the key is
    /// just a Tab.
    pub(crate) fn snippet_tab(&mut self, back: bool) -> bool {
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return false;
        };
        let editor = &mut self.editors[doc];
        if editor.read_only {
            return false;
        }
        if editor.in_snippet() && editor.snippet_step(!back) {
            self.sync_active_after_edit();
            return true;
        }
        if back || editor.has_selection() || !editor.extras.is_empty() {
            return false;
        }
        let line = &editor.lines()[editor.cursor.line];
        let index = editor.cursor.index.min(line.len());
        let start = word_start(line, index);
        let word = &line[start..index];
        if word.is_empty() {
            return false;
        }
        let name = editor
            .source
            .as_deref()
            .and_then(language::for_path)
            .map(|language| language.name);
        let body = name
            .and_then(|name| self.snippets.get(name)?.get(word))
            .or_else(|| self.snippets.get("*")?.get(word));
        let Some(body) = body.cloned() else {
            return false;
        };
        editor.insert_snippet(start, &body);
        self.close_completion();
        self.sync_active_after_edit();
        true
    }

    /// Escape: the snippet being filled in is done with.
    pub(crate) fn end_snippet(&mut self) {
        if let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) {
            self.editors[doc].end_snippet();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_are_read_per_language() {
        let (snippets, problems) = parse(
            r##"{ "rust": { "pfn": "pub fn $1() {}", "t": ["#[test]", "fn ${1:name}() {", "\t$0", "}"] },
                 "*": { "todo": "TODO: $0", "bad": 5, "lines": ["a", 1] },
                 "python": "nope" }"##,
        )
        .expect("a JSON object");
        assert_eq!(snippets["rust"]["pfn"], "pub fn $1() {}");
        assert_eq!(snippets["rust"]["t"], "#[test]\nfn ${1:name}() {\n\t$0\n}");
        assert_eq!(snippets["*"].len(), 1);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(parse(""), Ok((Snippets::new(), Vec::new())));
        assert!(parse("[]").is_err());
        assert!(parse("{").is_err());
        // The file a new one starts with is a good one.
        let (snippets, problems) = parse(SNIPPETS_TEMPLATE).expect("a JSON object");
        assert!(problems.is_empty());
        assert_eq!(snippets["*"]["todo"], "TODO(${1:name}): $0");
    }
}
