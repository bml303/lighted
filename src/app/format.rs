//! Formatting: having the language server lay the document out (for Rust,
//! with rustfmt), on request or before every save. A file no server
//! formats, lighted formats itself if it knows how: JSON (`json_format`),
//! YAML (with pretty_yaml) and TOML (with taplo, as `taplo fmt` does).

use std::time::Duration;

use crate::app::Application;
use crate::app::symbols::document_edits;
use crate::lsp;

/// How long a save waits for the server to format. (This is one of the
/// few answers that are waited for: the save must not happen before it,
/// and until it comes there is nothing else to do with the document.)
const PATIENCE: Duration = Duration::from_secs(2);

/// `text` formatted by lighted itself, if it formats files like `path`
/// (JSON, YAML, TOML): indented by `indent` per level, with `base` before
/// every line after the first, and no line break at the end. `None` for
/// other files; why not, for text that does not parse.
pub(crate) fn built_in(
    path: Option<&str>,
    text: &str,
    indent: &str,
    base: &str,
) -> Option<Result<String, String>> {
    let language = path.and_then(crate::language::for_path)?;
    let formatted = match language.name {
        "json" => return Some(Ok(crate::json_format::format(text, indent, base))),
        "yaml" => yaml(text, indent),
        "toml" => toml(text, indent),
        _ => return None,
    };
    Some(formatted.map(|text| {
        let text = text.trim_end_matches(['\n', '\r']);
        let mut lines = text.split('\n');
        let mut out = lines.next().unwrap_or_default().to_string();
        for line in lines {
            out.push('\n');
            if !line.is_empty() {
                out.push_str(base);
            }
            out.push_str(line);
        }
        out
    }))
}

/// Line `n` (from 1) of `text` is the one byte `offset` is in.
fn line_of(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text.as_bytes()[..offset]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// YAML, by pretty_yaml: indented by as many spaces as `indent` is wide
/// (YAML is never indented with tabs), strings in double quotes where
/// that changes nothing else, what strings say kept to the letter.
fn yaml(text: &str, indent: &str) -> Result<String, String> {
    use pretty_yaml::config::{FormatOptions, LanguageOptions, LayoutOptions, LineBreak};
    let options = FormatOptions {
        layout: LayoutOptions {
            indent_width: if indent == "\t" {
                2
            } else {
                indent.len().max(1)
            },
            line_break: if text.contains("\r\n") {
                LineBreak::Crlf
            } else {
                LineBreak::Lf
            },
            ..LayoutOptions::default()
        },
        language: LanguageOptions {
            // (Spaces at the ends of lines of a block scalar are part of
            // the string: two make a line break in Markdown.)
            trim_trailing_whitespaces: false,
            ..LanguageOptions::default()
        },
    };
    pretty_yaml::format_text(text, &options).map_err(|error| {
        format!(
            "line {}: {}",
            line_of(text, error.offset()),
            error.message().lines().next().unwrap_or("not YAML")
        )
    })
}

/// TOML, by taplo, as `taplo fmt` does it, indented by `indent`. Text with
/// errors is left alone.
fn toml(text: &str, indent: &str) -> Result<String, String> {
    if let Some(error) = taplo::parser::parse(text).errors.first() {
        let at = usize::from(error.range.start());
        return Err(format!("line {}: {}", line_of(text, at), error.message));
    }
    let options = taplo::formatter::Options {
        indent_string: indent.to_string(),
        crlf: text.contains("\r\n"),
        ..taplo::formatter::Options::default()
    };
    Ok(taplo::formatter::format(text, options))
}

/// `selected`, part of a file like `path` that starts on line `first`,
/// formatted by lighted itself (see `built_in`), or `None`. The space
/// around it stays, and the lines after the first start as `first` does
/// (they are formatted without that indentation, which YAML needs).
fn built_in_part(
    path: Option<&str>,
    selected: &str,
    first: &str,
    indent: &str,
) -> Option<Result<String, String>> {
    let base = &first[..first.len() - first.trim_start().len()];
    let body = selected.trim();
    let lead = &selected[..selected.len() - selected.trim_start().len()];
    let trail = &selected[lead.len() + body.len()..];
    let body = body
        .split('\n')
        .map(|line| line.strip_prefix(base).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let text = built_in(path, &body, indent, base)?;
    Some(text.map(|text| format!("{lead}{text}{trail}")))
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
        if self.editors[doc].broken.is_some() {
            self.format_broken(doc, say);
            return;
        }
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
                Some(Ok(text)) if editor.replace_text(&text) => self.sync_active_after_edit(),
                Some(Ok(_)) if say => self.notify("Nothing to format".to_string()),
                Some(Err(why)) => self.notify(format!("Not formatted: {why}")),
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

    /// Format document `doc`, shown broken up (see `Editor::broken`):
    /// formatted with no line too long, it becomes an ordinary document.
    fn format_broken(&mut self, doc: usize, say: bool) {
        let editor = &mut self.editors[doc];
        let formatted = built_in(
            editor.syntax_path(),
            &editor.whole_text(),
            &editor.indent_unit(),
            "",
        );
        let said = match formatted {
            Some(Ok(text)) if editor.make_whole(&text) => {
                self.sync_active_after_edit();
                "Formatted: editable now, and saving writes it so".to_string()
            }
            Some(Ok(_)) => "Formatted, it still has a line over 4 MB: left as it was".to_string(),
            Some(Err(why)) => format!("Not formatted: {why}"),
            None => "A line over 4 MB is shown broken up, read-only: lighted formats only JSON, YAML and TOML".to_string(),
        };
        if say || !said.starts_with("Formatted:") {
            self.notify(said);
        }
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
        if let Some(formatted) = built_in_part(editor.syntax_path(), &selected, first, &indent) {
            let text = match formatted {
                Ok(text) => text,
                Err(why) => {
                    self.notify(format!("Not formatted: {why}"));
                    return;
                }
            };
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

    /// What lighted makes of `text` in a file like `path`, or why not.
    fn formatted(path: &str, text: &str, indent: &str) -> Option<Result<String, String>> {
        built_in(Some(path), text, indent, "")
    }

    #[test]
    fn formats_json_yaml_and_toml_and_nothing_else() {
        assert_eq!(
            formatted("a.json", "[1,2]", " "),
            Some(Ok("[\n 1,\n 2\n]".to_string()))
        );
        assert_eq!(formatted("b.jsonc", "[]", " "), Some(Ok("[]".to_string())));
        assert!(matches!(formatted("c.yaml", "a: 1", "  "), Some(Ok(_))));
        assert!(matches!(formatted("d.yml", "a: 1", "  "), Some(Ok(_))));
        assert!(matches!(formatted("e.toml", "a = 1", "  "), Some(Ok(_))));
        assert_eq!(formatted("f.rs", "fn main() {}", " "), None);
        assert_eq!(built_in(None, "[1]", " ", ""), None);
    }

    #[test]
    fn yaml_is_indented_as_the_document_is() {
        let text = "a:\n      b:   1\n      c:\n       - x\n       - 'y'\n# end\n";
        assert_eq!(
            formatted("x.yaml", text, "  "),
            Some(Ok(
                "a:\n  b: 1\n  c:\n    - x\n    - \"y\"\n# end".to_string()
            ))
        );
        assert_eq!(
            formatted("x.yaml", text, "    "),
            Some(Ok(
                "a:\n    b: 1\n    c:\n        - x\n        - \"y\"\n# end".to_string()
            ))
        );
        // (Tabs are not YAML's; two spaces then.)
        assert_eq!(
            formatted("x.yaml", "a:\n    b: 1", "\t"),
            Some(Ok("a:\n  b: 1".to_string()))
        );
    }

    /// (taplo keeps up to two blank lines in a row.)
    #[test]
    fn toml_is_formatted_as_taplo_does_it() {
        let text = "[package]\nname=\"x\"\nlist=[1,2,   3]\n\n\n\n[deps]\na   =   { version = \"1\" }  # why\n";
        assert_eq!(
            formatted("Cargo.toml", text, "    "),
            Some(Ok("[package]\nname = \"x\"\nlist = [1, 2, 3]\n\n\n[deps]\na = { version = \"1\" } # why".to_string()))
        );
    }

    #[test]
    fn text_that_does_not_parse_is_left_alone_and_says_where() {
        let toml = formatted("a.toml", "a = 1\nb = = 2\n", "  ");
        assert!(
            matches!(&toml, Some(Err(why)) if why.starts_with("line 2:")),
            "{toml:?}"
        );
        let yaml = formatted("a.yaml", "a: 1\nb: [1, 2\nc: 3\n", "  ");
        assert!(
            matches!(&yaml, Some(Err(why)) if why.starts_with("line ")),
            "{yaml:?}"
        );
    }

    #[test]
    fn a_selection_keeps_its_surroundings_and_its_line_s_indentation() {
        // `{"b":[1]}` selected, with a space before and a line break
        // after, in a line indented by four spaces.
        let first = r#"    "a": {"b":[1]}"#;
        assert_eq!(
            built_in_part(Some("x.json"), " {\"b\":[1]}\n", first, "  "),
            Some(Ok(
                " {\n      \"b\": [\n        1\n      ]\n    }\n".to_string()
            ))
        );
        // Nested YAML: formatted as if it started the line, then put back.
        let selected = "  b:    1\n  c:\n       - x\n";
        assert_eq!(
            built_in_part(Some("x.yaml"), selected, "  b:    1", "  "),
            Some(Ok("  b: 1\n  c:\n    - x\n".to_string()))
        );
        // A part of a TOML file is TOML too.
        assert_eq!(
            built_in_part(Some("x.toml"), "a=1\nb=[1,2]", "a=1", "  "),
            Some(Ok("a = 1\nb = [1, 2]".to_string()))
        );
    }
}
