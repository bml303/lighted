//! Syntax highlighting via tree-sitter.
//!
//! How it works:
//!
//!   1. Detect the language from the file extension.
//!   2. Parse the document text with tree-sitter (a concrete syntax tree).
//!   3. Walk the tree and emit colored spans (byte ranges + RGB color).
//!
//! The spans are turned into a cosmic-text `AttrsList` in `main.rs`, so the
//! colors ride along with the existing shaping pipeline — no extra render
//! passes, no per-glyph work.
//!
//! Design note: this is a *kind-based* highlighter — it colors nodes by their
//! tree-sitter node kind ("line_comment", "string_literal", keywords, ...).
//! Zed itself uses tree-sitter *queries* (`.scm` files with scheme captures),
//! which is more flexible but adds query-parsing machinery. This version keeps
//! the logic readable; upgrading to queries is a drop-in replacement for
//! `spans_for_tree`.

use tree_sitter::{Node, Parser};

/// A colored span of the document, in byte offsets of the full text.
pub struct Span {
    pub range: std::ops::Range<usize>,
    /// RGB color (each channel 0-255).
    pub color: (u8, u8, u8),
}

// Zed-ish palette (adjusted for a dark background).
const KEYWORD: (u8, u8, u8) = (0xFF, 0x7B, 0xCD); // pink
const STRING: (u8, u8, u8) = (0x98, 0xC3, 0x79); // green
const COMMENT: (u8, u8, u8) = (0x5C, 0x63, 0x70); // gray
const NUMBER: (u8, u8, u8) = (0xD1, 0x9A, 0x66); // orange
const TYPE: (u8, u8, u8) = (0x61, 0xAF, 0xEF); // blue

/// Rust keywords worth coloring. Anonymous keyword nodes report their
/// literal text via `Node::kind()`; `Node::is_keyword()` filters them out
/// from structural punctuation.
const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "pub", "ref", "return",
    "static", "struct", "super", "trait", "type", "unsafe", "use", "where", "while",
];

/// Parses and highlights a document. One per editor window.
pub struct Highlighter {
    parser: Parser,
    /// `None` for unknown/unsupported file types -> plain text, no colors.
    language: Option<tree_sitter::Language>,
}

impl Highlighter {
    /// Create a highlighter for a file. The extension decides the language;
    /// anything unrecognized degrades gracefully to no highlighting.
    pub fn new(path: Option<&str>) -> Self {
        let language = path.and_then(language_for_path);
        let mut parser = Parser::new();
        if let Some(lang) = language.as_ref() {
            // A grammar failure here would be a build-time bug; panic loudly.
            parser.set_language(lang).expect("failed to set language");
        }
        Self { parser, language }
    }

    /// Highlight the full document text. Spans are in byte offsets of `text`,
    /// exactly what cosmic-text's `AttrsList::add_span` expects.
    ///
    /// Re-parses the whole document each call — fine for a spike (parsing is
    /// fast and edits are small); incremental re-parse is the obvious upgrade.
    pub fn highlight(&mut self, text: &str) -> Vec<Span> {
        if self.language.is_none() {
            return Vec::new();
        }
        let Some(tree) = self.parser.parse(text, None) else {
            return Vec::new();
        };

        let mut spans = Vec::new();
        walk(tree.root_node(), &mut spans);
        spans
    }
}

/// Pick a grammar from the file extension.
fn language_for_path(path: &str) -> Option<tree_sitter::Language> {
    let ext = path.rsplit('.').next()?;
    match ext {
        "rs" => Some(tree_sitter_rust::LANGUAGE.into()),
        // Extension point: add grammars here, e.g.
        //   "py" => Some(tree_sitter_python::language()),
        //   "toml" => Some(tree_sitter_toml::language()),
        _ => None,
    }
}

/// Recursively walk the syntax tree, emitting colored spans.
fn walk(node: Node, spans: &mut Vec<Span>) {
    let kind = node.kind();

    // Keywords: tree-sitter marks keywords as *anonymous* nodes (not
    // `is_named()`), and their `kind()` is the literal text ("fn", "let",
    // ...). Punctuation is also anonymous, so we still check the keyword list.
    if !node.is_named() && RUST_KEYWORDS.contains(&kind) {
        spans.push(Span {
            range: node.start_byte()..node.end_byte(),
            color: KEYWORD,
        });
        return;
    }

    match kind {
        "line_comment" | "block_comment" => {
            spans.push(Span {
                range: node.start_byte()..node.end_byte(),
                color: COMMENT,
            });
            // Don't descend: comment internals are token noise.
        }
        "string_literal" | "char_literal" => {
            spans.push(Span {
                range: node.start_byte()..node.end_byte(),
                color: STRING,
            });
        }
        "integer_literal" | "float_literal" => {
            spans.push(Span {
                range: node.start_byte()..node.end_byte(),
                color: NUMBER,
            });
        }
        "type_identifier" | "generic_type" => {
            spans.push(Span {
                range: node.start_byte()..node.end_byte(),
                color: TYPE,
            });
            recurse(node, spans);
        }
        _ => {
            // Structural node (function_item, call_expression, ...):
            // no color of its own, but its children may be colored.
            recurse(node, spans);
        }
    }
}

/// Walk all children of a node.
fn recurse(node: Node, spans: &mut Vec<Span>) {
    for i in 0..node.child_count() {
        if let Some(child) = node.child(i) {
            walk(child, spans);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_keywords_strings_comments_numbers() {
        let src = "fn main() {\n    // a comment\n    let s = \"hello\";\n    let n = 42;\n}\n";
        let mut h = Highlighter::new(Some("test.rs"));
        let spans = h.highlight(src);

        // Every span must be valid UTF-8 boundaries within the text.
        for span in &spans {
            assert!(span.range.start <= span.range.end);
            assert!(span.range.end <= src.len());
            // slicing must not panic
            let _ = &src[span.range.clone()];
        }

        // We expect at least: `fn` keyword, the string, the comment, a number.
        assert!(spans.iter().any(|s| s.color == KEYWORD), "missing keyword");
        assert!(spans.iter().any(|s| s.color == STRING), "missing string");
        assert!(spans.iter().any(|s| s.color == COMMENT), "missing comment");
        assert!(spans.iter().any(|s| s.color == NUMBER), "missing number");

        // The `fn` keyword span must cover exactly "fn".
        let fn_span = spans.iter().find(|s| s.color == KEYWORD).unwrap();
        assert_eq!(&src[fn_span.range.clone()], "fn");
    }

    #[test]
    fn non_rust_files_get_no_spans() {
        let mut h = Highlighter::new(Some("notes.txt"));
        assert!(h.highlight("fn main() {}").is_empty());
    }

    #[test]
    fn no_path_gets_no_spans() {
        let mut h = Highlighter::new(None);
        assert!(h.highlight("fn main() {}").is_empty());
    }
}
