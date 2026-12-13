//! Formatting: having the language server lay the document out (for Rust,
//! with rustfmt), on request or before every save. A file no server
//! formats, lighted formats itself if it knows how (JSON, `json_format`).

use std::time::Duration;

use crate::app::Application;
use crate::app::symbols::document_edits;
use crate::lsp;

/// How long a save waits for the server to format. (This is one of the
/// few answers that are waited for: the save must not happen before it,
/// and until it comes there is nothing else to do with the document.)
const PATIENCE: Duration = Duration::from_secs(2);

/// `text` formatted by lighted itself, if it formats files like `path`
/// (JSON): indented by `indent` per level, with `base` before every line
/// after the first. `None` for other files.
pub(crate) fn built_in(path: Option<&str>, text: &str, indent: &str, base: &str) -> Option<String> {
    let language = path.and_then(crate::language::for_path)?;
    (language.name == "json").then(|| crate::json_format::format(text, indent, base))
}

/// `selected`, part of a file like `path` that starts on line `first`,
/// formatted by lighted itself (see `built_in`), or `None`. The space
/// around it stays, and the lines after the first start as `first` does.
fn built_in_part(path: Option<&str>, selected: &str, first: &str, indent: &str) -> Option<String> {
    let base = &first[..first.len() - first.trim_start().len()];
    let body = selected.trim();
    let lead = &selected[..selected.len() - selected.trim_start().len()];
    let trail = &selected[lead.len() + body.len()..];
    let text = built_in(path, body, indent, base)?;
    Some(format!("{lead}{text}{trail}"))
}

impl Application {
    /// Format the active document. `say` reports what happened (the user
    /// asked for it by name); a save that formats on the way only says
    /// what went wrong.
    pub(crate) fn format_active(&mut self, say: bool) {
        self.notify_doc_change(); // the server formats the text it has
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &self.editors[doc];
        let client = self
            .lsp_server
            .as_ref()
            .filter(|_| self.lsp_open.contains_key(&editor.id))
            .and_then(|server| self.lsp_clients.get_mut(server));
        let (Some(client), Some(uri)) = (client, self.lsp_uri.as_deref()) else {
            let editor = &mut self.editors[doc];
            let formatted = built_in(
                editor.syntax_path(),
                &editor.text(),
                &editor.indent_unit(),
                "",
            );
            match formatted {
                Some(text) if editor.replace_text(&text) => self.sync_active_after_edit(),
                Some(_) if say => self.notify("Nothing to format".to_string()),
                None if say => self.notify("No language server for this file".to_string()),
                _ => {}
            }
            return;
        };
        let spaces = editor.indent_unit() != "\t";
        let answer = client
            .formatting(uri, self.settings.indent_width, spaces)
            .and_then(|id| client.wait_for(id, PATIENCE));
        self.apply_formatting(doc, answer, say);
    }

    /// Format the selected text of the active document: lighted itself
    /// for JSON, otherwise the language server, if it formats part of a
    /// document.
    pub(crate) fn format_selection(&mut self) {
        self.notify_doc_change();
        let Some(doc) = self.window_state.as_ref().map(|s| s.active_doc()) else {
            return;
        };
        let editor = &self.editors[doc];
        let Some(selected) = editor.selected_text() else {
            self.notify("Select the text to format".to_string());
            return;
        };
        let (start, end) = (
            editor.anchor.min(editor.cursor),
            editor.anchor.max(editor.cursor),
        );
        let indent = editor.indent_unit();
        let first = &editor.lines()[start.line];
        if let Some(text) = built_in_part(editor.syntax_path(), &selected, first, &indent) {
            if self.editors[doc].replace_selection(&text) {
                self.sync_active_after_edit();
            } else {
                self.notify("Nothing to format".to_string());
            }
            return;
        }

        let client = self
            .lsp_server
            .as_ref()
            .filter(|_| self.lsp_open.contains_key(&editor.id))
            .and_then(|server| self.lsp_clients.get_mut(server));
        let (Some(client), Some(uri)) = (client, self.lsp_uri.as_deref()) else {
            self.notify("No language server for this file".to_string());
            return;
        };
        if !client.has_range_formatting() {
            self.notify("The language server does not format part of a file".to_string());
            return;
        }
        let utf16 = |line: usize, index: usize| {
            let text = &editor.lines()[line];
            text[..index.min(text.len())].encode_utf16().count()
        };
        let range = (
            (start.line, utf16(start.line, start.index)),
            (end.line, utf16(end.line, end.index)),
        );
        let answer = client
            .range_formatting(
                uri,
                range.0,
                range.1,
                self.settings.indent_width,
                indent != "\t",
            )
            .and_then(|id| client.wait_for(id, PATIENCE));
        self.apply_formatting(doc, answer, true);
    }

    /// Apply the server's answer to a formatting request for `doc`, or say
    /// why not. `say` also says when there was nothing to change.
    fn apply_formatting(&mut self, doc: usize, answer: Option<serde_json::Value>, say: bool) {
        let Some(answer) = answer else {
            self.notify("Not formatted: the language server did not answer".to_string());
            return;
        };
        if let Some(error) = answer["error"]["message"].as_str() {
            self.notify(format!("Not formatted: {error}"));
            return;
        }
        let edits = lsp::parse_text_edits(&answer["result"]);
        let editor = &mut self.editors[doc];
        let before = editor.revision();
        let edits = document_edits(editor.lines(), &edits);
        editor.apply_edits(&edits);
        if editor.revision() == before {
            if say {
                self.notify("Nothing to format".to_string());
            }
            return;
        }
        self.sync_active_after_edit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_json_and_nothing_else() {
        assert_eq!(
            built_in(Some("a.json"), "[1,2]", " ", "").as_deref(),
            Some("[\n 1,\n 2\n]")
        );
        assert_eq!(
            built_in(Some("b.jsonc"), "[]", " ", "").as_deref(),
            Some("[]")
        );
        assert_eq!(built_in(Some("c.rs"), "fn main() {}", " ", ""), None);
        assert_eq!(built_in(None, "[1]", " ", ""), None);
    }

    #[test]
    fn a_selection_keeps_its_surroundings_and_its_line_s_indentation() {
        // `{"b":[1]}` selected, with a space before and a line break
        // after, in a line indented by four spaces.
        let first = r#"    "a": {"b":[1]}"#;
        assert_eq!(
            built_in_part(Some("x.json"), " {\"b\":[1]}\n", first, "  ").as_deref(),
            Some(" {\n      \"b\": [\n        1\n      ]\n    }\n")
        );
    }
}
