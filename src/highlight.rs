//! Syntax highlighting via tree-sitter *queries* — Phase 4a.
//!
//! How it works:
//!
//!   1. Detect the language from the file extension.
//!   2. Load a highlighting query (`.scm`) for that language. A **Zed
//!      extension asset** (`languages/<lang>/highlights.scm` from
//!      `~/.local/share/zed/extensions/...`) wins — per the plugin-strategy
//!      decision, Zed's query files are portable and we reuse them as-is;
//!      lighted's bundled query (`assets/queries/<lang>.scm`, embedded at
//!      compile time) is the fallback.
//!   3. Parse the document, run the query, and turn captures into colored
//!      spans. Capture names (@comment, @string, @keyword, …) are looked up
//!      in the active **theme's** syntax table — that's what makes Zed theme
//!      JSONs drop onto highlighting with zero extra mapping.
//!
//! The spans feed cosmic-text via `set_rich_text` in `main.rs`, so colors
//! ride the normal shaping pipeline — no extra render passes.

use std::collections::HashMap;

use tree_sitter::{Parser, Query, QueryCursor, StreamingIterator};

use crate::theme::{Rgb, Theme};

/// A colored span of the document, in byte offsets of the full text.
pub struct Span {
    pub range: std::ops::Range<usize>,
    /// RGB color (each channel 0-255).
    pub color: Rgb,
}

/// Parses and highlights a document. One per editor window.
pub struct Highlighter {
    parser: Parser,
    /// `None` for unknown/unsupported file types, or if the query failed to
    /// compile -> plain text, no colors.
    query: Option<Query>,
    /// Capture-name -> color table, cloned from the active theme.
    syntax: HashMap<String, Rgb>,
}

impl Highlighter {
    /// Create a highlighter for a file. The extension decides the language;
    /// anything unrecognized degrades gracefully to no highlighting.
    pub fn new(path: Option<&str>, theme: &Theme) -> Self {
        let ext = path.and_then(|p| p.rsplit('.').next());
        let (lang_name, language) = ext.and_then(language_for_ext).unzip();

        let mut parser = Parser::new();
        if let Some(lang) = language.as_ref() {
            // A grammar failure here would be a build-time bug; panic loudly.
            parser.set_language(lang).expect("failed to set language");
        }

        // Query: Zed extension asset first, bundled fallback second.
        let query = match (language.as_ref(), lang_name) {
            (Some(lang), Some(name)) => {
                query_source(name).and_then(|src| Query::new(lang, &src).ok())
            }
            _ => None,
        };
        if let (None, Some(name)) = (&query, lang_name) {
            eprintln!("lighted: no highlighting query compiled for {name}");
        }

        Self {
            parser,
            query,
            syntax: theme.syntax.clone(),
        }
    }

    /// Highlight the full document text. Spans are in byte offsets of `text`,
    /// exactly what cosmic-text's `set_rich_text` expects.
    ///
    /// Re-parses the whole document each call — fine for a spike (parsing is
    /// fast and edits are small); incremental re-parse is the obvious upgrade.
    pub fn highlight(&mut self, text: &str) -> Vec<Span> {
        let (Some(query), Some(tree)) = (self.query.as_ref(), self.parser.parse(text, None)) else {
            return Vec::new();
        };

        let mut cursor = QueryCursor::new();
        // &[u8] implements TextProvider, which queries need for predicates.
        let mut matches = cursor.matches(query, tree.root_node(), text.as_bytes());

        let mut spans = Vec::new();
        loop {
            matches.advance();
            let Some(mat) = matches.get() else { break };
            for cap in mat.captures() {
                let name = query
                    .capture_names()
                    .get(cap.index as usize)
                    .copied()
                    .unwrap_or("");
                if let Some(color) = self.color_for(name) {
                    spans.push(Span {
                        range: cap.node.byte_range(),
                        color,
                    });
                }
            }
        }

        // Deterministic order for the overlap resolution in `rich_text`:
        // by start, longer spans first on ties (outermost wins).
        spans.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then(b.range.end.cmp(&a.range.end))
        });
        spans
    }

    /// Resolve a capture name to a color from the theme's syntax table.
    /// Tries the exact name ("string.special"), then the base scope before
    /// the first dot ("string"), matching how Zed themes group scopes.
    fn color_for(&self, capture: &str) -> Option<Rgb> {
        if let Some(c) = self.syntax.get(capture) {
            return Some(*c);
        }
        let base = capture.split('.').next()?;
        self.syntax.get(base).copied()
    }
}

/// Pick a grammar (and its query name) from the file extension.
fn language_for_ext(ext: &str) -> Option<(&'static str, tree_sitter::Language)> {
    match ext {
        "rs" => Some(("rust", tree_sitter_rust::LANGUAGE.into())),
        // Extension point: add grammars here, e.g.
        //   "toml" => Some(("toml", tree_sitter_toml::language())),
        _ => None,
    }
}

/// Locate the highlighting query for `lang_name`:
///
/// 1. A Zed extension that ships `languages/<lang>/highlights.scm` (we reuse
///    Zed's query assets verbatim — see README "Plugin strategy").
/// 2. lighted's bundled query, embedded via `include_str!`.
fn query_source(lang_name: &str) -> Option<String> {
    for dir in crate::theme::zed_extension_dirs() {
        for sub in ["installed", "work"] {
            let Ok(exts) = std::fs::read_dir(dir.join(sub)) else {
                continue;
            };
            for ext in exts.flatten() {
                let candidate = ext
                    .path()
                    .join("languages")
                    .join(lang_name)
                    .join("highlights.scm");
                if let Ok(src) = std::fs::read_to_string(&candidate) {
                    return Some(src);
                }
            }
        }
    }
    match lang_name {
        "rust" => Some(include_str!("../assets/queries/rust.scm").to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_rust_query_compiles() {
        // Guards the .scm file against grammar drift: if tree-sitter-rust
        // changes node kinds, this test fails instead of the app going dark.
        let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
        let src = include_str!("../assets/queries/rust.scm");
        assert!(
            Query::new(&lang, src).is_ok(),
            "bundled rust.scm must compile against the grammar"
        );
    }

    #[test]
    fn highlights_rust_keywords_strings_comments_numbers() {
        let theme = Theme::default();
        let src = "fn main() {\n    // a comment\n    let s = \"hello\";\n    let n = 42;\n}\n";
        let mut h = Highlighter::new(Some("test.rs"), &theme);
        let spans = h.highlight(src);

        // Every span must be valid UTF-8 boundaries within the text.
        for span in &spans {
            assert!(span.range.start <= span.range.end);
            assert!(span.range.end <= src.len());
            let _ = &src[span.range.clone()]; // slicing must not panic
        }

        // Colors come from the theme's syntax table.
        let keyword = theme.syntax["keyword"];
        let string = theme.syntax["string"];
        let comment = theme.syntax["comment"];
        let number = theme.syntax["number"];
        assert!(spans.iter().any(|s| s.color == keyword), "missing keyword");
        assert!(spans.iter().any(|s| s.color == string), "missing string");
        assert!(spans.iter().any(|s| s.color == comment), "missing comment");
        assert!(spans.iter().any(|s| s.color == number), "missing number");

        // The `fn` keyword span must cover exactly "fn".
        let fn_span = spans.iter().find(|s| s.color == keyword).unwrap();
        assert_eq!(&src[fn_span.range.clone()], "fn");
    }

    #[test]
    fn non_rust_files_get_no_spans() {
        let theme = Theme::default();
        let mut h = Highlighter::new(Some("notes.txt"), &theme);
        assert!(h.highlight("fn main() {}").is_empty());
    }

    #[test]
    fn no_path_gets_no_spans() {
        let theme = Theme::default();
        let mut h = Highlighter::new(None, &theme);
        assert!(h.highlight("fn main() {}").is_empty());
    }

    #[test]
    fn capture_names_fall_back_to_base_scope() {
        // "string.special" isn't in the table; "string" is -> it must win.
        let mut syntax = HashMap::new();
        syntax.insert("string".to_string(), (1, 2, 3));
        let h = Highlighter {
            parser: Parser::new(),
            query: None,
            syntax,
        };
        assert_eq!(h.color_for("string.special"), Some((1, 2, 3)));
        assert_eq!(h.color_for("unknown.scope"), None);
    }
}
