//! Syntax highlighting via tree-sitter *queries*.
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
//! The highlighter is **incremental**. It keeps the syntax tree and the
//! spans of every line. After an edit (`update`) the old tree is told what
//! moved, the parser reuses every part of it the edit did not touch, and
//! the query runs again only over the lines that were edited or whose
//! syntax changed — so a keystroke costs about the same in a 100-line file
//! and a 100 000-line one. Typing something that changes the meaning of
//! everything after it (an opening `/*`) re-colors the rest of the file,
//! which is as much work as it has to be.
//!
//! The document is read straight from the editor's lines, both by the
//! parser and by the query's text predicates; it is never joined into one
//! string.

use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::{InputEdit, Node, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

use crate::editor::{Change, line_change};
use crate::language;
use crate::theme::{Rgb, Theme};

/// A colored stretch of one line, in byte offsets of that line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineSpan {
    pub range: Range<usize>,
    /// RGB color (each channel 0-255).
    pub color: Rgb,
}

/// Parses and highlights one document. Every document view has its own.
pub struct Highlighter {
    parser: Parser,
    /// `None` for unknown/unsupported file types, or if the query failed to
    /// compile -> plain text, no colors.
    query: Option<Query>,
    /// Capture-name -> color table, cloned from the active theme.
    syntax: HashMap<String, Rgb>,
    /// The syntax tree of the text as of the last `reset`/`update`.
    tree: Option<Tree>,
    /// The spans of every line, in order and without overlaps. Empty (no
    /// entries at all) when there is no query.
    spans: Vec<Vec<LineSpan>>,
}

impl Highlighter {
    /// Create a highlighter for a file. The extension decides the language;
    /// anything unrecognized degrades gracefully to no highlighting. Call
    /// `reset` with the text before asking for spans.
    pub fn new(path: Option<&str>, theme: &Theme) -> Self {
        let mut parser = Parser::new();
        let mut query = None;
        if let Some(language) = path.and_then(language::for_path) {
            let grammar = (language.grammar)();
            // A grammar failure here would be a build-time bug; panic loudly.
            parser
                .set_language(&grammar)
                .expect("failed to set language");
            // The first query that compiles against our grammar: a Zed
            // extension's (it may be written for another grammar version),
            // then the bundled one.
            query = zed_query_source(language.name)
                .into_iter()
                .chain([language.highlights.concat()])
                .find_map(|source| Query::new(&grammar, &source).ok());
            if query.is_none() {
                eprintln!(
                    "lighted: no highlighting query compiled for {}",
                    language.name
                );
            }
        }

        Self {
            parser,
            query,
            syntax: theme.syntax.clone(),
            tree: None,
            spans: Vec::new(),
        }
    }

    /// The spans of line `row` as of the last `reset`/`update`.
    pub fn line(&self, row: usize) -> &[LineSpan] {
        self.spans.get(row).map_or(&[], Vec::as_slice)
    }

    /// Parse and highlight `lines` from scratch.
    pub fn reset(&mut self, lines: &[String]) {
        self.tree = None;
        self.spans.clear();
        if self.query.is_none() {
            return;
        }
        self.tree = parse(&mut self.parser, lines, None);
        self.spans.resize(lines.len(), Vec::new());
        self.requery(lines, 0..lines.len());
    }

    /// Bring the highlighting up to date after `changes`, which must be
    /// everything that happened to the text since the last `reset` or
    /// `update`; `lines` is the text now. Returns the rows whose text or
    /// spans may differ from before, as ascending, non-overlapping ranges
    /// of the *new* line numbers.
    pub fn update(&mut self, changes: &[Change], lines: &[String]) -> Vec<Range<usize>> {
        let Some(edited) = line_change(changes) else {
            return Vec::new();
        };
        let edited_rows = edited.first..edited.new_end;
        let Some(mut old_tree) = self.tree.take() else {
            // Nothing to highlight (or nothing parsed yet): only the edited
            // lines themselves changed.
            if self.query.is_some() {
                self.reset(lines);
                let every_row = 0..lines.len();
                return vec![every_row];
            }
            return vec![edited_rows];
        };

        // Tell the old tree what moved, then let the parser reuse the rest.
        for change in changes {
            old_tree.edit(&InputEdit {
                start_byte: change.start_byte,
                old_end_byte: change.start_byte + change.removed_bytes,
                new_end_byte: change.start_byte + change.inserted.len(),
                start_position: Point::new(change.start.line, change.start.index),
                old_end_position: Point::new(change.old_end.line, change.old_end.index),
                new_end_position: Point::new(change.new_end.line, change.new_end.index),
            });
        }
        let Some(tree) = parse(&mut self.parser, lines, Some(&old_tree)) else {
            self.reset(lines);
            let every_row = 0..lines.len();
            return vec![every_row];
        };

        // Rows to re-color: the edited ones, plus wherever the syntax tree
        // changed shape (possibly far from the edit: a new `/*` turns
        // everything up to the next `*/` into a comment).
        let mut rows = vec![edited_rows];
        for range in old_tree.changed_ranges(&tree) {
            let end = (range.end_point.row + 1).min(lines.len());
            rows.push(range.start_point.row.min(end)..end);
        }
        let rows = merge_ranges(rows);

        // Keep the spans of the untouched lines, shifted to their new rows.
        self.tree = Some(tree);
        self.spans.splice(
            edited.first..edited.old_end,
            std::iter::repeat_n(Vec::new(), edited.new_end - edited.first),
        );
        debug_assert_eq!(self.spans.len(), lines.len());
        for range in &rows {
            self.requery(lines, range.clone());
        }
        rows
    }

    /// Recompute the spans of `rows` from the current tree.
    fn requery(&mut self, lines: &[String], rows: Range<usize>) {
        let (Some(query), Some(tree)) = (self.query.as_ref(), self.tree.as_ref()) else {
            return;
        };
        if rows.is_empty() {
            return;
        }

        // Every capture that touches the rows, as (start, end, color).
        let mut cursor = QueryCursor::new();
        cursor.set_point_range(Point::new(rows.start, 0)..Point::new(rows.end, 0));
        let mut matches = cursor.matches(query, tree.root_node(), |node: Node| {
            NodeText::new(lines, node)
        });
        let mut captures = Vec::new();
        loop {
            matches.advance();
            let Some(mat) = matches.get() else { break };
            for cap in mat.captures() {
                let name = query
                    .capture_names()
                    .get(cap.index as usize)
                    .copied()
                    .unwrap_or("");
                if let Some(color) = color_for(&self.syntax, name) {
                    captures.push((cap.node.start_position(), cap.node.end_position(), color));
                }
            }
        }

        // Where captures nest, the outermost wins: order them by start,
        // longer first on ties, and drop any that begin inside one already
        // taken. (Syntax nodes never partially overlap.)
        captures.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        for row in rows.clone() {
            self.spans[row].clear();
        }
        let mut taken_until = Point::new(0, 0);
        for (start, end, color) in captures {
            if start < taken_until {
                continue;
            }
            taken_until = end;
            // Cut the capture into one span per line it covers.
            for row in start.row.max(rows.start)..(end.row + 1).min(rows.end) {
                let line = &lines[row];
                let from = if row == start.row { start.column } else { 0 };
                let to = if row == end.row {
                    end.column.min(line.len())
                } else {
                    line.len()
                };
                if from < to && line.is_char_boundary(from) && line.is_char_boundary(to) {
                    self.spans[row].push(LineSpan {
                        range: from..to,
                        color,
                    });
                }
            }
        }
    }
}

/// Parse `lines` (joined by `\n`), reusing whatever `old_tree` — already
/// told about the edits — still has right.
fn parse(parser: &mut Parser, lines: &[String], old_tree: Option<&Tree>) -> Option<Tree> {
    // The parser asks for the text from a position on; hand it the rest of
    // that line, or the line break that follows it.
    let mut read = |_byte: usize, at: Point| -> &[u8] {
        match lines.get(at.row) {
            Some(line) if at.column < line.len() => &line.as_bytes()[at.column..],
            Some(_) if at.row + 1 < lines.len() => b"\n",
            _ => b"",
        }
    };
    parser.parse_with_options(&mut read, old_tree, None)
}

/// Sort `ranges` and fuse the ones that overlap or touch; empty ones go.
fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|r| !r.is_empty());
    ranges.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Capture names that grammars' own queries use, and the Zed theme scope
/// that plays the same role. Consulted when the name itself (and its base,
/// see `color_for`) is not in the theme.
const SCOPE_ALIASES: &[(&str, &str)] = &[
    ("text.title", "title"),
    ("text.literal", "string"),
    ("text.uri", "link_uri"),
    ("text.reference", "link_text"),
    ("text.emphasis", "emphasis"),
    ("text.strong", "emphasis.strong"),
    ("escape", "string.escape"),
    ("module", "type"),
    ("namespace", "type"),
    ("delimiter", "punctuation.delimiter"),
    ("embedded", "embedded"),
];

/// Resolve a capture name to a color from the theme's syntax table.
/// Tries the exact name ("string.special"), then ever shorter prefixes
/// ("string"), matching how Zed themes group scopes; then the same for the
/// name's alias, if it has one.
fn color_for(syntax: &HashMap<String, Rgb>, capture: &str) -> Option<Rgb> {
    let lookup = |name: &str| {
        let mut name = name;
        loop {
            if let Some(color) = syntax.get(name) {
                return Some(*color);
            }
            name = &name[..name.rfind('.')?];
        }
    };
    lookup(capture).or_else(|| {
        // The alias of the longest prefix that has one.
        let mut name = capture;
        loop {
            if let Some((_, alias)) = SCOPE_ALIASES.iter().find(|(from, _)| *from == name) {
                return lookup(alias);
            }
            name = &name[..name.rfind('.')?];
        }
    })
}

/// The text of a syntax node, as pieces of the document's lines (with a
/// `\n` between lines) — what the query's text predicates read.
struct NodeText<'a> {
    lines: &'a [String],
    start: Point,
    end: Point,
    /// The next row to yield.
    row: usize,
    /// A line break is due before the next row.
    line_break: bool,
}

impl<'a> NodeText<'a> {
    fn new(lines: &'a [String], node: Node) -> Self {
        let start = node.start_position();
        Self {
            lines,
            start,
            end: node.end_position(),
            row: start.row,
            line_break: false,
        }
    }
}

impl<'a> Iterator for NodeText<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.line_break {
            self.line_break = false;
            return Some(b"\n");
        }
        if self.row > self.end.row {
            return None;
        }
        let line = self.lines.get(self.row)?.as_bytes();
        let from = if self.row == self.start.row {
            self.start.column.min(line.len())
        } else {
            0
        };
        let to = if self.row == self.end.row {
            self.end.column.min(line.len())
        } else {
            self.line_break = true;
            line.len()
        };
        self.row += 1;
        Some(&line[from..to.max(from)])
    }
}

/// The highlighting query a Zed extension ships for `lang_name`
/// (`languages/<lang>/highlights.scm`), if one is installed. We reuse Zed's
/// query assets verbatim — see README "Plugin strategy".
fn zed_query_source(lang_name: &str) -> Option<String> {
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
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    fn lines(src: &str) -> Vec<String> {
        src.split('\n').map(String::from).collect()
    }

    /// Every span of a freshly highlighted `src`, as (row, text, color).
    fn spans_of(name: Option<&str>, src: &str) -> Vec<(usize, String, Rgb)> {
        let theme = Theme::default();
        let lines = lines(src);
        let mut h = Highlighter::new(name, &theme);
        h.reset(&lines);
        let mut out = Vec::new();
        for (row, line) in lines.iter().enumerate() {
            for span in h.line(row) {
                out.push((row, line[span.range.clone()].to_string(), span.color));
            }
        }
        out
    }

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
        let spans = spans_of(Some("test.rs"), src);

        // Colors come from the theme's syntax table.
        let has = |row: usize, text: &str, scope: &str| {
            spans.contains(&(row, text.to_string(), theme.syntax[scope]))
        };
        assert!(has(0, "fn", "keyword"), "missing keyword");
        assert!(has(1, "// a comment", "comment"), "missing comment");
        assert!(has(2, "\"hello\"", "string"), "missing string");
        assert!(has(3, "42", "number"), "missing number");
    }

    #[test]
    fn a_capture_spanning_lines_is_cut_at_the_line_ends() {
        let theme = Theme::default();
        let spans = spans_of(Some("test.rs"), "/* one\n   two\nthree */ fn f() {}");
        let comment = theme.syntax["comment"];
        assert_eq!(spans[0], (0, "/* one".to_string(), comment));
        assert_eq!(spans[1], (1, "   two".to_string(), comment));
        assert_eq!(spans[2], (2, "three */".to_string(), comment));
        assert!(spans.contains(&(2, "fn".to_string(), theme.syntax["keyword"])));
    }

    #[test]
    fn spans_within_a_line_are_ordered_and_do_not_overlap() {
        let theme = Theme::default();
        let source = lines(include_str!("highlight.rs"));
        let mut h = Highlighter::new(Some("highlight.rs"), &theme);
        h.reset(&source);
        let mut colored = 0;
        for (row, line) in source.iter().enumerate() {
            let mut at = 0;
            for span in h.line(row) {
                assert!(span.range.start >= at && span.range.start < span.range.end);
                assert!(line.get(span.range.clone()).is_some(), "row {row}");
                at = span.range.end;
                colored += 1;
            }
        }
        assert!(colored > 1000);
    }

    #[test]
    fn every_language_has_a_query_that_compiles_and_colors_something() {
        let samples = [
            ("a.py", "def f(x):\n    return \"s\"  # c\n"),
            ("a.js", "function f(x) { return 'three'; } // c\n"),
            ("a.jsx", "const a = <div className=\"x\">hi</div>;\n"),
            (
                "a.ts",
                "interface A { x: number }\nconst a: A = { x: 1 };\n",
            ),
            ("a.tsx", "const a: JSX.Element = <div>hi</div>;\n"),
            ("a.go", "package main\n\nfunc main() { println(\"hi\") }\n"),
            ("a.c", "#include <stdio.h>\nint main(void) { return 0; }\n"),
            ("a.cpp", "class A { public: int x; };\nnamespace n {}\n"),
            ("a.sh", "#!/bin/sh\nif [ -f x ]; then echo \"hi\"; fi\n"),
            ("a.json", "{\"a\": [1, true, null, \"s\"]}\n"),
            ("a.toml", "[package]\nname = \"x\" # c\n"),
            ("a.yaml", "a:\n  - b: 1\n  - \"s\"\n"),
            ("a.html", "<!DOCTYPE html>\n<p class=\"x\">hi</p>\n"),
            ("a.css", "p.x { color: red; } /* c */\n"),
            ("a.md", "# Title\n\n- item\n\n```rust\nfn f() {}\n```\n"),
        ];
        let covered: Vec<&str> = samples
            .iter()
            .map(|(name, _)| language::for_path(name).unwrap().name)
            .chain(["rust"])
            .collect();
        for language in language::LANGUAGES {
            assert!(
                covered.contains(&language.name),
                "no sample for {}",
                language.name
            );
            // The bundled query itself must compile (a Zed extension's
            // query, if installed, is tried first but may not).
            let grammar = (language.grammar)();
            if let Err(err) = Query::new(&grammar, &language.highlights.concat()) {
                panic!("{}: {err}", language.name);
            }
        }
        for (name, source) in samples {
            assert!(!spans_of(Some(name), source).is_empty(), "{name}: no spans");
        }
    }

    #[test]
    fn capture_names_resolve_through_prefixes_and_aliases() {
        let mut syntax = HashMap::new();
        syntax.insert("string".to_string(), (1, 1, 1));
        syntax.insert("title".to_string(), (2, 2, 2));
        syntax.insert("punctuation.delimiter".to_string(), (3, 3, 3));
        syntax.insert("type".to_string(), (4, 4, 4));
        let color = |name| color_for(&syntax, name);
        assert_eq!(color("string.special.regex"), Some((1, 1, 1)));
        assert_eq!(color("text.title"), Some((2, 2, 2)));
        assert_eq!(color("text.literal"), Some((1, 1, 1)));
        assert_eq!(color("delimiter"), Some((3, 3, 3)));
        assert_eq!(color("module.builtin"), Some((4, 4, 4)));
        assert_eq!(color("text.unknown"), None);
        assert_eq!(color(""), None);
    }

    #[test]
    fn non_rust_files_get_no_spans() {
        assert!(spans_of(Some("notes.txt"), "fn main() {}").is_empty());
    }

    #[test]
    fn no_path_gets_no_spans() {
        assert!(spans_of(None, "fn main() {}").is_empty());
    }

    #[test]
    fn capture_names_fall_back_to_base_scope() {
        // "string.special" isn't in the table; "string" is -> it must win.
        let mut syntax = HashMap::new();
        syntax.insert("string".to_string(), (1, 2, 3));
        assert_eq!(color_for(&syntax, "string.special"), Some((1, 2, 3)));
        assert_eq!(color_for(&syntax, "unknown.scope"), None);
    }

    #[test]
    fn merge_ranges_sorts_and_fuses() {
        assert_eq!(
            merge_ranges(vec![8..9, 0..2, 5..5, 2..4, 3..6]),
            vec![0..6, 8..9]
        );
    }

    #[test]
    fn plain_text_updates_report_only_the_edited_lines() {
        let theme = Theme::default();
        let mut editor = Editor::new_empty();
        editor.paste("one\ntwo\nthree");
        let mut h = Highlighter::new(None, &theme);
        h.reset(editor.lines());
        let seen = editor.revision();
        editor.set_cursor(1, 3, false);
        editor.insert_newline();
        let changes = editor.changes_since(seen).unwrap();
        assert_eq!(h.update(changes, editor.lines()), vec![1..3]);
        assert!(h.line(1).is_empty());
    }

    /// An edit that changes how the *rest* of the file reads must re-color
    /// lines far from it — and undoing it must bring the colors back.
    #[test]
    fn opening_a_comment_recolors_the_lines_after_it() {
        let theme = Theme::default();
        let mut editor = Editor::new_empty();
        editor.paste("fn a() {}\nfn b() {}\nfn c() {} // */\nfn d() {}");
        let mut h = Highlighter::new(Some("x.rs"), &theme);
        h.reset(editor.lines());
        let keyword = theme.syntax["keyword"];
        let comment = theme.syntax["comment"];
        assert_eq!(h.line(1)[0].color, keyword);

        let seen = editor.revision();
        editor.set_cursor(0, 0, false);
        editor.insert_text("/*");
        let rows = h.update(editor.changes_since(seen).unwrap(), editor.lines());
        assert!(rows.iter().any(|r| r.contains(&2)), "rows: {rows:?}");
        assert_eq!(
            h.line(1),
            [LineSpan {
                range: 0..9,
                color: comment
            }]
        );
        assert_eq!(h.line(3)[0].color, keyword);

        let seen = editor.revision();
        editor.undo();
        h.update(editor.changes_since(seen).unwrap(), editor.lines());
        assert_eq!(h.line(1)[0].color, keyword);
    }

    /// The real guarantee: after any sequence of edits, updating step by
    /// step leaves exactly the spans a fresh highlighter computes.
    #[test]
    fn incremental_updates_match_a_fresh_highlight() {
        let theme = Theme::default();
        let source = include_str!("find.rs");
        let snippets = [
            "x",
            " ",
            "(",
            ")",
            "{",
            "}",
            "\"",
            "/*",
            "*/",
            "//",
            "\n",
            "fn ",
            "let s = 1;\n",
            "é",
            "'a'",
            "#[test]\n",
        ];
        for seed in 0..12u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |bound: usize| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 33) as usize) % bound.max(1)
            };
            let mut editor = Editor::new_empty();
            editor.paste(source);
            let mut h = Highlighter::new(Some("find.rs"), &theme);
            h.reset(editor.lines());
            let mut seen = editor.revision();

            for step in 0..60 {
                let line = next(editor.lines().len());
                let index = next(editor.lines()[line].len() + 1);
                let index = (0..=index)
                    .rev()
                    .find(|i| editor.lines()[line].is_char_boundary(*i))
                    .unwrap();
                editor.set_cursor(line, index, false);
                match next(10) {
                    0 => editor.backspace(),
                    1 => editor.delete_forward(),
                    2 => editor.insert_newline(),
                    3 => {
                        editor.move_line(1);
                    }
                    4 => {
                        // Delete a few lines' worth of text.
                        let to = (line + next(4)).min(editor.lines().len() - 1);
                        editor.set_cursor(to, 0, true);
                        editor.backspace();
                    }
                    5 => {
                        editor.undo();
                    }
                    6 => {
                        editor.redo();
                    }
                    _ => editor.paste(snippets[next(snippets.len())]),
                }
                // Sometimes let two edits pile up before updating.
                if next(4) == 0 {
                    continue;
                }
                let changes = editor.changes_since(seen).unwrap().to_vec();
                seen = editor.revision();
                h.update(&changes, editor.lines());

                let mut fresh = Highlighter::new(Some("find.rs"), &theme);
                fresh.reset(editor.lines());
                assert_eq!(h.spans.len(), editor.lines().len());
                for row in 0..editor.lines().len() {
                    assert_eq!(
                        h.line(row),
                        fresh.line(row),
                        "seed {seed} step {step} row {row}: {:?}",
                        editor.lines()[row]
                    );
                }
            }
        }
    }
}
