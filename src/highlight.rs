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
//! **Embedded languages.** Some documents contain others: a `<script>` in
//! HTML is JavaScript, a fenced block in Markdown is whatever its first
//! line says. The host language's *injection query* finds these parts;
//! each becomes a `Layer` with a syntax tree of its own, parsed by the
//! embedded language's grammar over just that part of the document (so
//! its positions are document positions), and colored by that language's
//! query. Layers are kept across edits like the main tree: one the edit
//! did not touch is only moved, one it did is re-parsed incrementally.
//! Embedding goes one level deep (the JavaScript in an HTML block of a
//! Markdown file stays uncolored).
//!
//! The document is read straight from the editor's lines, both by the
//! parser and by the query's text predicates; it is never joined into one
//! string.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use tree_sitter::{
    InputEdit, Node, Parser, Point, Query, QueryCursor, QueryProperty, StreamingIterator, Tree,
};

use crate::editor::{Change, Pos, line_change, map_pos};
use crate::language;
use crate::language_pack;
use crate::theme::{Rgb, Theme};

/// How long a row is (in bytes) for an edit in it to re-color only the
/// part around the edit, not the whole row: the length of a line that
/// takes noticeably long to query (see `requery_part`).
const LONG_ROW: usize = 2000;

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
    /// Finds the embedded parts; `None` if the language embeds nothing.
    injections: Option<Query>,
    /// The embedded parts, in document order.
    layers: Vec<Layer>,
    /// What it takes to color an embedded language, by language name,
    /// loaded when first needed (`None`: it cannot be colored).
    grammars: HashMap<&'static str, Option<Rc<Grammar>>>,
    /// Parses the layers (each parse sets its language and ranges).
    layer_parser: Parser,
}

/// A language's grammar and highlighting query.
struct Grammar {
    language: tree_sitter::Language,
    query: Query,
}

/// A part of the document written in another language.
struct Layer {
    language: &'static str,
    grammar: Rc<Grammar>,
    /// Where the part starts and ends. (The text that is parsed — the
    /// tree's included ranges — may leave out pieces in between, such as
    /// the `>` before each line of a quoted code block.)
    extent: (Point, Point),
    /// The byte offset of the extent's start.
    start_byte: usize,
    /// Whether the host's colors stay where this language has none.
    overlay: bool,
    tree: Tree,
    /// Where the tree thinks the part starts. An edit elsewhere moves the
    /// part (`extent`, `start_byte`) but leaves the tree alone — there may
    /// be thousands of them — until it is needed: see `Layer::settle`.
    tree_start: (usize, Point),
}

impl Layer {
    /// Move the tree to where the part is now. Since the tree was last
    /// right, no edit has touched the part itself, so everything in it
    /// has moved by as much as its start has.
    fn settle(&mut self) {
        let now = (self.start_byte, self.extent.0);
        if self.tree_start != now {
            self.tree.edit(&InputEdit {
                start_byte: 0,
                old_end_byte: self.tree_start.0,
                new_end_byte: now.0,
                start_position: Point::new(0, 0),
                old_end_position: self.tree_start.1,
                new_end_position: now.1,
            });
            self.tree_start = now;
        }
    }
}

/// A part of the document found by the injection query, not yet parsed.
struct Region {
    language: &'static language::Language,
    extent: (Point, Point),
    start_byte: usize,
    ranges: Vec<tree_sitter::Range>,
    overlay: bool,
}

/// The first highlighting query for `language` that compiles against its
/// grammar: a Zed extension's (it may be written for another grammar
/// version), then the bundled one. A language pack's is the only one.
fn load_query(language: &language::Language, grammar: &tree_sitter::Language) -> Option<Query> {
    if let language::Grammar::Pack(_) = language.grammar {
        return pack_query(
            language,
            "highlights",
            &language.highlights.concat(),
            grammar,
        );
    }
    let query = zed_query_source(language.name)
        .into_iter()
        .chain([language.highlights.concat()])
        .find_map(|source| Query::new(grammar, &source).ok());
    if query.is_none() {
        eprintln!(
            "lighted: no highlighting query compiled for {}",
            language.name
        );
    }
    query
}

/// A query of a language pack; what is wrong with it is reported.
fn pack_query(
    language: &language::Language,
    file: &str,
    source: &str,
    grammar: &tree_sitter::Language,
) -> Option<Query> {
    Query::new(grammar, source)
        .map_err(|err| {
            let line = err.row + 1;
            language_pack::report(format!(
                "Language pack: {file}.scm of {}, line {line}, does not fit its grammar",
                language.name
            ));
        })
        .ok()
}

fn input_edit(change: &Change) -> InputEdit {
    InputEdit {
        start_byte: change.start_byte,
        old_end_byte: change.start_byte + change.removed_bytes,
        new_end_byte: change.start_byte + change.inserted.len(),
        start_position: Point::new(change.start.line, change.start.index),
        old_end_position: Point::new(change.old_end.line, change.old_end.index),
        new_end_position: Point::new(change.new_end.line, change.new_end.index),
    }
}

/// The rows `from..=to` reach over, as a range.
fn rows_between(from: Point, to: Point) -> Range<usize> {
    from.row..to.row + 1
}

impl Highlighter {
    /// Create a highlighter for a file. The extension decides the language;
    /// anything unrecognized degrades gracefully to no highlighting. Call
    /// `reset` with the text before asking for spans.
    pub fn new(path: Option<&str>, theme: &Theme) -> Self {
        Self::for_language(path.and_then(language::for_path), theme)
    }

    /// Create a highlighter for a language (`None`: no highlighting).
    fn for_language(language: Option<&language::Language>, theme: &Theme) -> Self {
        let mut parser = Parser::new();
        let mut query = None;
        let mut injections = None;
        if let Some(language) = language
            && let Some(grammar) = language.grammar.get()
            && language_pack::set_language(&mut parser, &grammar)
        {
            query = load_query(language, &grammar);
            if query.is_some() && !language.injections.is_empty() {
                injections = match language.grammar {
                    language::Grammar::BuiltIn(_) => Query::new(&grammar, language.injections).ok(),
                    language::Grammar::Pack(_) => {
                        pack_query(language, "injections", language.injections, &grammar)
                    }
                };
            }
        }

        Self {
            parser,
            query,
            syntax: theme.syntax.clone(),
            tree: None,
            spans: Vec::new(),
            injections,
            layers: Vec::new(),
            grammars: HashMap::new(),
            layer_parser: Parser::new(),
        }
    }

    /// The spans of line `row` as of the last `reset`/`update`.
    pub fn line(&self, row: usize) -> &[LineSpan] {
        self.spans.get(row).map_or(&[], Vec::as_slice)
    }

    /// Where the bracket is that pairs with the one at byte `column` of
    /// line `row`, as a line and a byte column — going by the syntax
    /// tree, so brackets in strings and comments pair with nothing.
    /// (Not in embedded code: only the document's own language is asked.)
    pub fn matching_bracket(&self, row: usize, column: usize) -> Option<(usize, usize)> {
        let tree = self.tree.as_ref()?;
        let (start, end) = (Point::new(row, column), Point::new(row, column + 1));
        let node = tree.root_node().descendant_for_point_range(start, end)?;
        if node.start_position() != start || node.end_position() != end {
            return None;
        }
        let (partner, opens) = match node.kind() {
            "(" => (")", true),
            "[" => ("]", true),
            "{" => ("}", true),
            ")" => ("(", false),
            "]" => ("[", false),
            "}" => ("{", false),
            _ => return None,
        };
        // The pair are children of the same node: its first and last of
        // their kinds.
        let parent = node.parent()?;
        let mut cursor = parent.walk();
        let mut partners = parent.children(&mut cursor).filter(|c| c.kind() == partner);
        let other = if opens {
            partners.last().filter(|c| c.start_position() > start)
        } else {
            partners.next().filter(|c| c.start_position() < start)
        }?;
        Some((other.start_position().row, other.start_position().column))
    }

    /// The innermost pair of brackets around byte `column` of line `row`
    /// (anywhere after the opener, up to the closer): where the opener and
    /// the closer are, each as a line and a byte column. Going by the
    /// syntax tree, as `matching_bracket` does.
    pub fn enclosing_brackets(
        &self,
        row: usize,
        column: usize,
    ) -> Option<((usize, usize), (usize, usize))> {
        let tree = self.tree.as_ref()?;
        let at = Point::new(row, column);
        let mut node = tree.root_node().descendant_for_point_range(at, at)?;
        loop {
            let mut cursor = node.walk();
            let children: Vec<_> = node.children(&mut cursor).collect();
            for (open, close) in [("(", ")"), ("[", "]"), ("{", "}")] {
                let opener = children.iter().find(|c| c.kind() == open);
                let closer = children.iter().rev().find(|c| c.kind() == close);
                if let (Some(o), Some(c)) = (opener, closer)
                    && o.end_position() <= at
                    && at <= c.start_position()
                {
                    let (o, c) = (o.start_position(), c.start_position());
                    return Some(((o.row, o.column), (c.row, c.column)));
                }
            }
            node = node.parent()?;
        }
    }

    /// The next larger piece of syntax around the text from `start` to
    /// `end` (each a line and a byte column): the smallest named node of
    /// the syntax tree that holds more than that, or, inside a pair of
    /// brackets, what is between them before the pair itself. `None` when
    /// nothing is larger, or without a syntax tree.
    pub fn larger_syntax(
        &self,
        start: (usize, usize),
        end: (usize, usize),
    ) -> Option<((usize, usize), (usize, usize))> {
        let tree = self.tree.as_ref()?;
        let (from, to) = (Point::new(start.0, start.1), Point::new(end.0, end.1));
        let mut node = tree
            .root_node()
            .named_descendant_for_point_range(from, to)?;
        loop {
            // Inside brackets: their content first.
            let count = node.child_count();
            if count >= 2
                && let (Some(first), Some(last)) = (node.child(0), node.child(count - 1))
                && matches!(
                    (first.kind(), last.kind()),
                    ("(", ")") | ("[", "]") | ("{", "}")
                )
            {
                let (inner_from, inner_to) = (first.end_position(), last.start_position());
                if inner_from <= from && to <= inner_to && (inner_from, inner_to) != (from, to) {
                    return Some((
                        (inner_from.row, inner_from.column),
                        (inner_to.row, inner_to.column),
                    ));
                }
            }
            let (node_from, node_to) = (node.start_position(), node.end_position());
            if node_from <= from && to <= node_to && (node_from, node_to) != (from, to) {
                return Some((
                    (node_from.row, node_from.column),
                    (node_to.row, node_to.column),
                ));
            }
            node = node.parent()?;
        }
    }

    /// Parse and highlight `lines` from scratch.
    pub fn reset(&mut self, lines: &[String]) {
        self.tree = None;
        self.spans.clear();
        self.layers.clear();
        if self.query.is_none() {
            return;
        }
        self.tree = parse(&mut self.parser, lines, None);
        self.spans.resize(lines.len(), Vec::new());
        self.update_layers(lines, None);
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
            old_tree.edit(&input_edit(change));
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
        let changed: Vec<tree_sitter::Range> = old_tree.changed_ranges(&tree).collect();
        for range in &changed {
            let end = (range.end_point.row + 1).min(lines.len());
            rows.push(range.start_point.row.min(end)..end);
        }
        let mut rows = merge_ranges(rows);

        // The embedded parts follow: where they are may have changed, and
        // so may what is in them.
        self.tree = Some(tree);
        let in_layers = self.update_layers(lines, Some((changes, &rows)));
        rows.extend(in_layers);
        let rows = merge_ranges(rows);

        // One edit within one long row, and nothing beyond it to re-color
        // (a keystroke in a file that is a single line): only the part of
        // the row around the edit is queried again.
        if let [change] = changes
            && change.start.line == change.old_end.line
            && change.start.line == change.new_end.line
            && matches!(rows.as_slice(), [only] if *only == (change.start.line..change.start.line + 1))
            && self.layers.is_empty()
            && lines[change.start.line].len() >= LONG_ROW
        {
            self.requery_part(lines, change, &changed);
            return rows;
        }

        // Keep the spans of the untouched lines, shifted to their new rows.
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

    /// What it takes to color `language` when it is embedded.
    fn grammar(&mut self, language: &'static language::Language) -> Option<Rc<Grammar>> {
        self.grammars
            .entry(language.name)
            .or_insert_with(|| {
                let grammar = language.grammar.get()?;
                let query = load_query(language, &grammar)?;
                Some(Rc::new(Grammar {
                    language: grammar,
                    query,
                }))
            })
            .clone()
    }

    /// Bring the layers in line with the main tree, which is up to date.
    /// After an edit `changed` holds the changes and the rows the main
    /// tree says look different (`None`: start from nothing). Returns the
    /// rows whose colors may differ on account of the layers.
    fn update_layers(
        &mut self,
        lines: &[String],
        changed: Option<(&[Change], &[Range<usize>])>,
    ) -> Vec<Range<usize>> {
        let (Some(query), Some(tree)) = (self.injections.as_ref(), self.tree.as_ref()) else {
            return Vec::new();
        };
        let last_row = lines.len().saturating_sub(1);
        let mut affected = Vec::new();
        let mut kept = Vec::new();
        // Layers the changed rows reach: whether they are still there is
        // for the query to say.
        let mut doubtful: Vec<Layer> = Vec::new();
        let mut regions = match changed {
            None => find_regions(query, tree, lines, None),
            Some((changes, rows)) => {
                // A row more on either side: a change next to a part can
                // be what ends it.
                let reach: Vec<Range<Point>> = rows
                    .iter()
                    .map(|r| Point::new(r.start.saturating_sub(1), 0)..Point::new(r.end + 1, 0))
                    .collect();
                // Before the first change nothing moves.
                let first = changes
                    .iter()
                    .map(|c| Point::new(c.start.line, c.start.index))
                    .min()
                    .unwrap_or(Point::new(0, 0));
                for mut layer in std::mem::take(&mut self.layers) {
                    // Where the part is now: it moves with the text.
                    let moved = |point: Point| {
                        let pos = changes
                            .iter()
                            .fold(Pos::new(point.row, point.column), map_pos);
                        Point::new(pos.line, pos.index)
                    };
                    let (extent, start_byte) = if layer.extent.1 < first {
                        (layer.extent, layer.start_byte)
                    } else {
                        let start_byte = changes.iter().fold(layer.start_byte, |byte, c| {
                            let old_end = c.start_byte + c.removed_bytes;
                            if byte <= c.start_byte {
                                byte
                            } else if byte < old_end {
                                c.start_byte + c.inserted.len()
                            } else {
                                byte - c.removed_bytes + c.inserted.len()
                            }
                        });
                        ((moved(layer.extent.0), moved(layer.extent.1)), start_byte)
                    };
                    let reached = reach.iter().any(|r| extent.1 > r.start && extent.0 < r.end);
                    if reached {
                        // Its tree is about to be compared and reused, so
                        // it has to follow these changes exactly.
                        layer.settle();
                        for change in changes {
                            layer.tree.edit(&input_edit(change));
                        }
                        layer.tree_start = (start_byte, extent.0);
                    }
                    (layer.extent, layer.start_byte) = (extent, start_byte);
                    if reached {
                        doubtful.push(layer);
                    } else {
                        kept.push(layer);
                    }
                }
                let mut regions: Vec<Region> = reach
                    .iter()
                    .flat_map(|r| find_regions(query, tree, lines, Some(r.clone())))
                    .collect();
                // The query also reports parts it merely passed by.
                regions.retain(|region| kept.iter().all(|l| l.extent.0 != region.extent.0));
                regions
            }
        };
        regions.sort_by_key(|region| region.extent.0);
        regions.dedup_by_key(|region| region.extent.0);

        for region in regions {
            let Some(grammar) = self.grammar(region.language) else {
                continue;
            };
            // The same part as before the edit? Then its old tree helps.
            let before = doubtful
                .iter()
                .position(|l| l.language == region.language.name && l.extent.0 == region.extent.0)
                .map(|i| doubtful.swap_remove(i));
            let parser = &mut self.layer_parser;
            let ready = parser.language().is_some_and(|l| *l == grammar.language)
                || language_pack::set_language(parser, &grammar.language);
            if !ready || parser.set_included_ranges(&region.ranges).is_err() {
                continue;
            }
            let Some(tree) = parse(parser, lines, before.as_ref().map(|l| &l.tree)) else {
                continue;
            };
            match &before {
                Some(before) => {
                    for range in before.tree.changed_ranges(&tree) {
                        affected.push(rows_between(range.start_point, range.end_point));
                    }
                    // Rows that joined or left the part at its end.
                    let (a, b) = (before.extent.1, region.extent.1);
                    if a != b {
                        affected.push(rows_between(a.min(b), a.max(b)));
                    }
                }
                None => affected.push(rows_between(region.extent.0, region.extent.1)),
            }
            kept.push(Layer {
                language: region.language.name,
                grammar,
                extent: region.extent,
                start_byte: region.start_byte,
                overlay: region.overlay,
                tree,
                tree_start: (region.start_byte, region.extent.0),
            });
        }
        // What is left is no longer embedded: back to the host's colors.
        for layer in doubtful {
            affected.push(rows_between(layer.extent.0, layer.extent.1));
        }
        kept.sort_by_key(|layer| layer.extent.0);
        self.layers = kept;
        for range in &mut affected {
            range.end = range.end.min(last_row + 1);
            range.start = range.start.min(range.end);
        }
        affected
    }

    /// Recompute the spans of the row `change` edited (within it, with
    /// nothing else to re-color), from the edit outwards. The window queried
    /// starts as the new text with a byte either side (so that a node the
    /// edit is in or next to is found again) and wherever the tree changed,
    /// and grows until no capture reaches past it. The spans before the
    /// window stay, those after it move with the text.
    fn requery_part(&mut self, lines: &[String], change: &Change, changed: &[tree_sitter::Range]) {
        let (Some(query), Some(tree)) = (self.query.as_ref(), self.tree.as_ref()) else {
            return;
        };
        let row = change.start.line;
        let len = lines[row].len();
        let mut from = change.start.index.saturating_sub(1);
        let mut to = (change.new_end.index + 1).min(len);
        for range in changed {
            let start = if range.start_point.row < row {
                0
            } else {
                range.start_point.column
            };
            let end = if range.end_point.row > row {
                len
            } else {
                range.end_point.column
            };
            from = from.min(start);
            to = to.max(end.min(len));
        }
        let old = std::mem::take(&mut self.spans[row]);
        let (at, edit_end, new_end) = (
            change.start.index,
            change.old_end.index,
            change.new_end.index,
        );
        // Where an old span is in the new text (cut back to the edit if it
        // reached into it), and whether it stays: before the window, or
        // after the edit and the window.
        let moved = |range: &Range<usize>| {
            let start = if range.start <= at {
                range.start
            } else if range.start >= edit_end {
                range.start - edit_end + new_end
            } else {
                at
            };
            let end = if range.end <= at {
                range.end
            } else if range.end >= edit_end {
                range.end - edit_end + new_end
            } else {
                new_end
            };
            start..end
        };
        let stays = |range: &Range<usize>, from: usize, to: usize| {
            range.end <= from || (range.start >= edit_end && moved(range).start >= to)
        };
        let fresh = loop {
            let points = Point::new(row, from)..Point::new(row, to);
            let captures = captures_in(query, tree, lines, &points, &self.syntax);
            let fresh = line_spans(captures, lines, &(row..row + 1))
                .pop()
                .unwrap_or_default();
            // The window takes in every capture found, and every old span
            // that goes (what was colored there is to be colored anew).
            let (mut lo, mut hi) = (from, to);
            if let (Some(first), Some(last)) = (fresh.first(), fresh.last()) {
                (lo, hi) = (lo.min(first.range.start), hi.max(last.range.end));
            }
            for span in old.iter().filter(|s| !stays(&s.range, from, to)) {
                let range = moved(&span.range);
                (lo, hi) = (lo.min(range.start), hi.max(range.end));
            }
            if (lo, hi) == (from, to) {
                break fresh;
            }
            (from, to) = (lo, hi);
        };
        let mut spans: Vec<LineSpan> = old
            .iter()
            .filter(|s| s.range.end <= from)
            .cloned()
            .collect();
        spans.extend(fresh);
        spans.extend(
            old.iter()
                .filter(|s| s.range.start >= edit_end && moved(&s.range).start >= to)
                .map(|s| LineSpan {
                    range: moved(&s.range),
                    color: s.color,
                }),
        );
        self.spans[row] = spans;
    }

    /// Recompute the spans of `rows` from the current trees.
    fn requery(&mut self, lines: &[String], rows: Range<usize>) {
        let (Some(query), Some(tree)) = (self.query.as_ref(), self.tree.as_ref()) else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        let captures = captures_in(query, tree, lines, &whole_rows(&rows), &self.syntax);
        let mut spans = line_spans(captures, lines, &rows);

        // Embedded parts are colored by their own language.
        let (first, end) = (Point::new(rows.start, 0), Point::new(rows.end, 0));
        // (The layers are in order: go straight to the first in reach.)
        let from = self.layers.partition_point(|layer| layer.extent.1 <= first);
        for layer in &mut self.layers[from..] {
            if layer.extent.0 >= end {
                break;
            }
            layer.settle();
            // Only the rows the part is on (of thousands, maybe).
            let all = rows.clone();
            let rows = rows.start.max(layer.extent.0.row)..rows.end.min(layer.extent.1.row + 1);
            let spans = &mut spans[rows.start - all.start..rows.end - all.start];
            let captures = captures_in(
                &layer.grammar.query,
                &layer.tree,
                lines,
                &whole_rows(&rows),
                &self.syntax,
            );
            let own = line_spans(captures, lines, &rows);
            // Make room: the whole part, or just where it has colors.
            if layer.overlay {
                for (host, own) in spans.iter_mut().zip(&own) {
                    for span in own {
                        cut(host, span.range.clone());
                    }
                }
            } else {
                for range in layer.tree.included_ranges() {
                    let (from, to) = (range.start_point, range.end_point);
                    for row in from.row.max(rows.start)..(to.row + 1).min(rows.end) {
                        let start = if row == from.row { from.column } else { 0 };
                        let end = if row == to.row { to.column } else { usize::MAX };
                        cut(&mut spans[row - rows.start], start..end);
                    }
                }
            }
            for (host, own) in spans.iter_mut().zip(own) {
                if !own.is_empty() {
                    host.extend(own);
                    host.sort_by_key(|span| span.range.start);
                }
            }
        }
        for (row, spans) in rows.zip(spans) {
            self.spans[row] = spans;
        }
    }
}

/// The text of `rows`, as points.
fn whole_rows(rows: &Range<usize>) -> Range<Point> {
    Point::new(rows.start, 0)..Point::new(rows.end, 0)
}

/// Every capture of `query` in `tree` that touches `points` and has a
/// color in `syntax`, as (start, end, color).
fn captures_in(
    query: &Query,
    tree: &Tree,
    lines: &[String],
    points: &Range<Point>,
    syntax: &HashMap<String, Rgb>,
) -> Vec<(Point, Point, Rgb)> {
    let mut cursor = QueryCursor::new();
    cursor.set_point_range(points.clone());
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
            if let Some(color) = color_for(syntax, name) {
                captures.push((cap.node.start_position(), cap.node.end_position(), color));
            }
        }
    }
    captures
}

/// Turn captures into the spans of each of `rows`, in order and without
/// overlaps.
fn line_spans(
    mut captures: Vec<(Point, Point, Rgb)>,
    lines: &[String],
    rows: &Range<usize>,
) -> Vec<Vec<LineSpan>> {
    // Where captures nest, the innermost wins: what is around it keeps its
    // color before and after. So they are ordered by start, the outer ones
    // first, and laid on top of each other. (Syntax nodes never partially
    // overlap.) Of several captures of one node, the first found counts.
    captures.retain(|(start, end, _)| start < end);
    captures.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    captures.dedup_by_key(|(start, end, _)| (*start, *end));
    let mut spans = vec![Vec::new(); rows.len()];
    // One span per line that `from..to` covers.
    let mut paint = |from: Point, to: Point, color: Rgb| {
        for row in from.row.max(rows.start)..(to.row + 1).min(rows.end) {
            let line = &lines[row];
            let start = if row == from.row { from.column } else { 0 };
            let end = if row == to.row {
                to.column.min(line.len())
            } else {
                line.len()
            };
            if start < end && line.is_char_boundary(start) && line.is_char_boundary(end) {
                spans[row - rows.start].push(LineSpan {
                    range: start..end,
                    color,
                });
            }
        }
    };
    // The captures around `at`, the innermost last; all before it is done.
    let mut around: Vec<(Point, Rgb)> = Vec::new();
    let mut at = Point::new(0, 0);
    for (start, end, color) in captures {
        while let Some(&(until, outer)) = around.last() {
            let to = until.min(start);
            if at < to {
                paint(at, to, outer);
                at = to;
            }
            if until > start {
                break;
            }
            around.pop();
        }
        at = start;
        around.push((end, color));
    }
    while let Some((until, outer)) = around.pop() {
        if at < until {
            paint(at, until, outer);
            at = until;
        }
    }
    spans
}

/// Remove `hole` from a line's spans: spans inside it go, spans reaching
/// into it are shortened or split.
fn cut(spans: &mut Vec<LineSpan>, hole: Range<usize>) {
    if !spans
        .iter()
        .any(|s| s.range.start < hole.end && s.range.end > hole.start)
    {
        return;
    }
    let mut out = Vec::with_capacity(spans.len() + 1);
    for span in spans.drain(..) {
        if span.range.end <= hole.start || span.range.start >= hole.end {
            out.push(span);
            continue;
        }
        if span.range.start < hole.start {
            out.push(LineSpan {
                range: span.range.start..hole.start,
                color: span.color,
            });
        }
        if span.range.end > hole.end {
            out.push(LineSpan {
                range: hole.end..span.range.end,
                color: span.color,
            });
        }
    }
    *spans = out;
}

/// The embedded parts `query` finds in `tree` — all of them, or those
/// within `within` — whose language is one we know.
fn find_regions(
    query: &Query,
    tree: &Tree,
    lines: &[String],
    within: Option<Range<Point>>,
) -> Vec<Region> {
    let names = query.capture_names();
    let mut cursor = QueryCursor::new();
    if let Some(within) = within {
        cursor.set_point_range(within);
    }
    let mut matches = cursor.matches(query, tree.root_node(), |node: Node| {
        NodeText::new(lines, node)
    });
    let mut regions = Vec::new();
    loop {
        matches.advance();
        let Some(mat) = matches.get() else { break };
        // (Zed's own queries leave out the `injection.`, in captures and
        // in settings.)
        let node_of = |name: &str| {
            mat.captures()
                .iter()
                .find(|cap| {
                    names
                        .get(cap.index as usize)
                        .is_some_and(|n| n.strip_prefix("injection.").unwrap_or(n) == name)
                })
                .map(|cap| cap.node)
        };
        let Some(content) = node_of("content") else {
            continue;
        };
        let settings = query.property_settings(mat.pattern_index);
        let setting = |key: &str| {
            let is = |p: &&QueryProperty| p.key.strip_prefix("injection.").unwrap_or(&p.key) == key;
            settings.iter().find(is)
        };
        // The language: fixed by the pattern, or read from the document.
        let tag = match setting("language").and_then(|p| p.value.as_deref()) {
            Some(tag) => tag.to_string(),
            None => match node_of("language") {
                Some(node) => {
                    let text: Vec<u8> = NodeText::new(lines, node).flatten().copied().collect();
                    String::from_utf8_lossy(&text).into_owned()
                }
                None => continue,
            },
        };
        let Some(language) = language::for_tag(&tag) else {
            continue;
        };
        // The text to parse: the node's, without its named children's
        // (they are the host's own markup within the part, like the `>`
        // that starts each line of a quoted code block).
        let mut ranges = Vec::new();
        let mut from = (content.start_byte(), content.start_position());
        let mut walk = content.walk();
        let ends = content
            .named_children(&mut walk)
            .map(|child| {
                (
                    (child.start_byte(), child.start_position()),
                    (child.end_byte(), child.end_position()),
                )
            })
            .chain([(
                (content.end_byte(), content.end_position()),
                (content.end_byte(), content.end_position()),
            )]);
        for (until, next) in ends {
            if until.0 > from.0 {
                ranges.push(tree_sitter::Range {
                    start_byte: from.0,
                    end_byte: until.0,
                    start_point: from.1,
                    end_point: until.1,
                });
            }
            from = next;
        }
        if ranges.is_empty() {
            continue;
        }
        regions.push(Region {
            language,
            extent: (content.start_position(), content.end_position()),
            start_byte: content.start_byte(),
            ranges,
            overlay: setting("overlay").is_some(),
        });
    }
    regions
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
/// query assets verbatim — see "Plugin strategy" in docs/DEVELOPMENT.md.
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

/// The bracket a cursor at byte `index` of `line` is next to, as its byte
/// column. The pair the cursor is just outside of comes first (a closer
/// before it, an opener after it), then the one it is just inside of (a
/// closer after it, an opener before it), so that going to the partner
/// and back again finds the same pair.
pub fn bracket_near(line: &str, index: usize) -> Option<usize> {
    const OPENERS: &[u8] = b"([{";
    const CLOSERS: &[u8] = b")]}";
    let is = |at: Option<usize>, set: &[u8]| {
        at.filter(|&at| line.as_bytes().get(at).is_some_and(|b| set.contains(b)))
    };
    let before = index.checked_sub(1);
    is(before, CLOSERS)
        .or_else(|| is(Some(index), OPENERS))
        .or_else(|| is(Some(index), CLOSERS))
        .or_else(|| is(before, OPENERS))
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
    fn a_language_packs_files_are_colored_with_what_they_embed() {
        let theme = Theme::default();
        let packs = language_pack::tests::test_pack();
        let fresh = |lines: &[String]| {
            let mut h = Highlighter::for_language(Some(&packs[0]), &theme);
            h.reset(lines);
            h
        };
        let text = "<!-- c -->\n<script>\nlet a = 1;\n</script>\n<script lang=\"ts\">\n\
                    let b: number = 2;\n</script>\n<style>\np { color: red; }\n</style>";
        let lines = lines(text);
        let h = fresh(&lines);
        let embedded: Vec<_> = h.layers.iter().map(|l| l.language).collect();
        assert_eq!(embedded, ["javascript", "typescript", "css"]);
        let color = |row: usize, part: &str| {
            let spans = h.line(row).iter();
            let mut of = spans.filter(|s| &lines[row][s.range.clone()] == part);
            of.next().map(|s| s.color)
        };
        assert_eq!(color(0, "<!-- c -->"), Some(theme.syntax["comment"]));
        assert_eq!(color(1, "script"), Some(theme.syntax["tag"]));
        assert_eq!(color(2, "let"), Some(theme.syntax["keyword"]));
        assert_eq!(color(5, "let"), Some(theme.syntax["keyword"]));
        assert!(color(8, "color").is_some());

        // Typed into, each letter of it, it looks as if opened that way.
        let mut editor = Editor::new_empty();
        editor.paste(text);
        let mut h = fresh(editor.lines());
        for (row, typed) in [(2, "/* x"), (9, " <b>"), (0, "<script>x"), (5, "\"")] {
            for letter in typed.chars() {
                let before = editor.revision();
                let end = editor.lines()[row].len();
                editor.cursor = glyphon::Cursor::new(row, end);
                editor.anchor = editor.cursor;
                editor.paste(&letter.to_string());
                let changes: Vec<Change> = editor.changes_since(before).unwrap().to_vec();
                h.update(&changes, editor.lines());
                let whole = fresh(editor.lines());
                for row in 0..editor.lines().len() {
                    assert_eq!(h.line(row), whole.line(row), "row {row} after {letter:?}");
                }
            }
        }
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
    fn what_is_inside_a_capture_has_its_own_color() {
        let theme = Theme::default();
        let color = |scope: &str| color_for(&theme.syntax, scope).unwrap();
        let check = |name: &str, source: &str, wanted: &[(usize, &str, &str)]| {
            let spans = spans_of(Some(name), source);
            for (row, text, scope) in wanted {
                let span = (*row, text.to_string(), color(scope));
                assert!(spans.contains(&span), "{name}: {span:?} in {spans:?}");
            }
        };
        // (The whole pair is a property to TOML's query.)
        let toml = "a = \"x\" # c\nb = [1,\n  true]";
        check(
            "a.toml",
            toml,
            &[
                (0, "\"x\"", "string"),
                (0, "# c", "comment"),
                (1, "1", "number"),
                (2, "true", "boolean"),
            ],
        );
        // What is around it goes on after it, also on another line.
        let js = "`a ${f(1)} b\n${2} c`";
        check(
            "a.js",
            js,
            &[
                (0, "`a ", "string"),
                (0, "f", "function"),
                (0, "1", "number"),
                (0, " b", "string"),
                (1, "2", "number"),
                (1, " c`", "string"),
            ],
        );
    }

    #[test]
    fn captures_are_laid_on_top_of_each_other() {
        let at = |row, column| Point::new(row, column);
        let color = |n: u8| (n, n, n);
        let captures = vec![
            (at(0, 4), at(0, 6), color(3)),
            (at(0, 1), at(1, 4), color(1)),
            (at(0, 2), at(0, 6), color(2)),
            (at(0, 2), at(0, 6), color(9)), // the same node again
            (at(1, 0), at(1, 2), color(4)),
            (at(1, 3), at(1, 3), color(9)), // empty
            (at(1, 4), at(1, 5), color(5)),
        ];
        let text = lines("abcdefgh\nabcdef");
        let spans: Vec<Vec<_>> = line_spans(captures, &text, &(0..2))
            .into_iter()
            .map(|row| row.into_iter().map(|s| (s.range, s.color.0)).collect())
            .collect();
        assert_eq!(spans[0], [(1..2, 1), (2..4, 2), (4..6, 3), (6..8, 1)]);
        assert_eq!(spans[1], [(0..2, 4), (2..4, 1), (4..5, 5)]);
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
            .chain(["rust", "markdown_inline"])
            .collect();
        for language in language::LANGUAGES {
            assert!(
                covered.contains(&language.name),
                "no sample for {}",
                language.name
            );
            // The bundled query itself must compile (a Zed extension's
            // query, if installed, is tried first but may not).
            let grammar = language.grammar.get().unwrap();
            if let Err(err) = Query::new(&grammar, &language.highlights.concat()) {
                panic!("{}: {err}", language.name);
            }
        }
        for (name, source) in samples {
            assert!(!spans_of(Some(name), source).is_empty(), "{name}: no spans");
        }
    }

    #[test]
    fn brackets_pair_by_the_syntax_tree() {
        let theme = Theme::default();
        let mut h = Highlighter::new(Some("x.rs"), &theme);
        let lines: Vec<String> = ["fn f(a: [u8; 2]) {", "    g(\"(\", a[0]); // )", "}"]
            .iter()
            .map(|l| l.to_string())
            .collect();
        h.reset(&lines);
        // Parameters, the array type, the body (over lines), both ways.
        assert_eq!(h.matching_bracket(0, 4), Some((0, 15)));
        assert_eq!(h.matching_bracket(0, 15), Some((0, 4)));
        assert_eq!(h.matching_bracket(0, 8), Some((0, 14)));
        assert_eq!(h.matching_bracket(0, 17), Some((2, 0)));
        assert_eq!(h.matching_bracket(2, 0), Some((0, 17)));
        // The call's, not the one in the string or the comment.
        assert_eq!(h.matching_bracket(1, 5), Some((1, 15)));
        assert_eq!(h.matching_bracket(1, 7), None);
        assert_eq!(h.matching_bracket(1, 21), None);
        // Not a bracket; no such place; no language.
        assert_eq!(h.matching_bracket(0, 0), None);
        assert_eq!(h.matching_bracket(9, 0), None);
        let mut plain = Highlighter::new(None, &theme);
        plain.reset(&lines);
        assert_eq!(plain.matching_bracket(0, 4), None);
    }

    #[test]
    fn brackets_around_a_place() {
        let theme = Theme::default();
        let mut h = Highlighter::new(Some("x.rs"), &theme);
        let lines: Vec<String> = ["fn f(a: u8) {", "    g(a, \"[\");", "}"]
            .iter()
            .map(|l| l.to_string())
            .collect();
        h.reset(&lines);
        // In the call's arguments, also in the string; just inside it.
        assert_eq!(h.enclosing_brackets(1, 7), Some(((1, 5), (1, 12))));
        assert_eq!(h.enclosing_brackets(1, 10), Some(((1, 5), (1, 12))));
        assert_eq!(h.enclosing_brackets(1, 6), Some(((1, 5), (1, 12))));
        // In the body, outside the call; in the parameters.
        assert_eq!(h.enclosing_brackets(1, 2), Some(((0, 12), (2, 0))));
        assert_eq!(h.enclosing_brackets(0, 6), Some(((0, 4), (0, 10))));
        // Outside every pair.
        assert_eq!(h.enclosing_brackets(0, 1), None);
    }

    #[test]
    fn selections_grow_by_syntax() {
        let theme = Theme::default();
        let mut h = Highlighter::new(Some("x.rs"), &theme);
        let lines: Vec<String> = ["fn f() {", "    g(a, b);", "}"]
            .iter()
            .map(|l| l.to_string())
            .collect();
        h.reset(&lines);
        let mut at = ((1, 6), (1, 6)); // in `a`
        let mut steps = Vec::new();
        while let Some(next) = h.larger_syntax(at.0, at.1) {
            steps.push(next);
            at = next;
        }
        assert_eq!(
            steps,
            [
                ((1, 6), (1, 7)),  // a
                ((1, 6), (1, 10)), // a, b
                ((1, 5), (1, 11)), // (a, b)
                ((1, 4), (1, 11)), // g(a, b)
                ((1, 4), (1, 12)), // g(a, b);
                ((0, 8), (2, 0)),  // the body's content
                ((0, 7), (2, 1)),  // the body
                ((0, 0), (2, 1)),  // the function
            ]
        );
        let mut plain = Highlighter::new(None, &theme);
        plain.reset(&lines);
        assert_eq!(plain.larger_syntax((1, 6), (1, 6)), None);
    }

    #[test]
    fn the_bracket_next_to_a_cursor() {
        // Just outside a pair first: after a closer, before an opener.
        assert_eq!(bracket_near("f()(x)", 3), Some(2));
        assert_eq!(bracket_near("f (x)", 2), Some(2));
        // Then just inside: before a closer, after an opener.
        assert_eq!(bracket_near("(x)", 2), Some(2));
        assert_eq!(bracket_near("(x)", 1), Some(0));
        assert_eq!(bracket_near("a b", 1), None);
        assert_eq!(bracket_near("", 0), None);
    }

    #[test]
    fn embedded_languages_get_their_own_colors() {
        let theme = Theme::default();
        let color = |scope: &str| color_for(&theme.syntax, scope).unwrap();
        let has = |spans: &[(usize, String, Rgb)], text: &str, scope: &str| {
            spans
                .iter()
                .any(|(_, t, c)| t == text && *c == color(scope))
        };

        // HTML: a script is JavaScript, a style sheet CSS.
        let spans = spans_of(Some("page.html"), HTML);
        assert!(has(&spans, "function", "keyword"), "{spans:?}");
        assert!(has(&spans, "'three'", "string"), "{spans:?}");
        assert!(has(&spans, "// c", "comment"), "{spans:?}");
        assert!(has(&spans, "/* c */", "comment"), "{spans:?}");
        assert!(has(&spans, "const", "keyword"), "{spans:?}");
        // The host's own markup is still colored.
        assert!(
            spans.iter().any(|(row, text, _)| *row == 13 && text == "p"),
            "{spans:?}"
        );

        // Markdown: code blocks by their label, also inside a quote.
        let spans = spans_of(Some("notes.md"), MARKDOWN);
        assert!(has(&spans, "fn", "keyword"), "{spans:?}");
        assert!(has(&spans, "\"hi\"", "string"), "{spans:?}");
        assert!(has(&spans, "def", "keyword"), "{spans:?}");
        assert!(has(&spans, "let", "keyword"), "{spans:?}");
        // Inline markup, and the heading around it keeps its color.
        assert!(has(&spans, "code", "text.literal"), "{spans:?}");
        assert!(has(&spans, "title", "text.title"), "{spans:?}");
        assert!(has(&spans, "http://x.y", "text.uri"), "{spans:?}");
        assert!(has(&spans, "A ", "text.title"), "{spans:?}");
    }

    #[test]
    fn spans_are_cut_around_a_hole() {
        let span = |range: Range<usize>| LineSpan {
            range,
            color: (1, 2, 3),
        };
        let mut spans = vec![span(0..4), span(5..9), span(10..12)];
        cut(&mut spans, 2..6);
        assert_eq!(spans, [span(0..2), span(6..9), span(10..12)]);
        cut(&mut spans, 7..8);
        assert_eq!(spans, [span(0..2), span(6..7), span(8..9), span(10..12)]);
        cut(&mut spans, 0..usize::MAX);
        assert!(spans.is_empty());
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
        edits_match_a_fresh_highlight("find.rs", include_str!("find.rs"), &snippets, 12);
    }

    /// The same for files of one long line, where an edit re-colors only
    /// the part of the line around it (`requery_part`).
    #[test]
    fn incremental_updates_match_a_fresh_highlight_in_long_lines() {
        let item = r#"{"name":"lib","version":"1.2","ok":true,"n":[1,2.5e3,null],"s":"a\"b"},"#;
        let json = format!("[{}{{}}]", item.repeat(80));
        assert!(json.len() > 2000);
        let snippets = [
            "x", " ", "\"", "\\", "{", "}", "[", "]", ",", ":", "1", "true", "é", "\"k\":",
        ];
        edits_match_a_fresh_highlight("a.json", &json, &snippets, 12);
        let js =
            "function f(a){return a+1/*c*/}var s='x\\'y',t=`a${b}c`;if(s){g(/re+/g)}".repeat(60);
        let snippets = [
            "x", "'", "`", "/*", "*/", "//", "(", ")", "{", "}", "${", "1", "é", "\n",
        ];
        edits_match_a_fresh_highlight("a.js", &js, &snippets, 12);
        // One capture around the whole line, others inside it.
        let toml = format!("a = [{}]", "{b = \"c\", d = [1, true]}, ".repeat(80));
        let snippets = [
            "x", "'", "\"", "\"\"\"", "#", "[", "]", "{", "}", ",", "=", "1", "é", "\n",
        ];
        edits_match_a_fresh_highlight("a.toml", &toml, &snippets, 12);
    }

    const MARKDOWN: &str = "---\ntitle: x\n---\n\n# A *title* here\n\nSome `code` and **bold** text,\n\
        with a [link](http://x.y).\n\n```rust\nfn main() {\n    let s = \"hi\"; // c\n}\n```\n\n\
        > quoted *text*\n> ```py\n> def f(): return 1\n> ```\n\n- item `one`\n- item two\n\n\
        <div class=\"x\">html</div>\n\n```\nplain\n```\n\n```js\nlet a = 'b';\n```\n\nThe end.\n";

    const HTML: &str = "<!DOCTYPE html>\n<html>\n<head>\n<style>\np.x { color: red; }\n/* c */\n\
        </style>\n<script>\nfunction f(x) { return 'three'; } // c\nlet a = 1;\n</script>\n</head>\n\
        <body>\n<p class=\"x\">hi</p>\n<script>const b = \"two\";</script>\n</body>\n</html>\n";

    /// The same for documents with embedded languages, where an edit can
    /// also start, end, move or re-label an embedded part.
    #[test]
    fn incremental_updates_match_a_fresh_highlight_with_embedded_languages() {
        let markdown = [
            "x",
            " ",
            "*",
            "`",
            "```",
            "```rust\n",
            "```\n",
            "\n",
            "\n\n",
            "# ",
            "> ",
            "fn f() {}\n",
            "\"",
            "/*",
            "<b>",
            "é",
            "- ",
            "py",
            "[a](b)",
        ];
        edits_match_a_fresh_highlight("notes.md", MARKDOWN, &markdown, 6);
        let html = [
            "x",
            " ",
            "<",
            ">",
            "</script>",
            "<script>",
            "<style>",
            "</style>",
            "\n",
            "'",
            "\"",
            "/*",
            "*/",
            "//",
            "let s = 1;\n",
            "{",
            "}",
            "é",
            "<p>",
            "function ",
        ];
        edits_match_a_fresh_highlight("page.html", HTML, &html, 6);
    }

    fn edits_match_a_fresh_highlight(name: &str, source: &str, snippets: &[&str], seeds: u64) {
        let theme = Theme::default();
        for seed in 0..seeds {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |bound: usize| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 33) as usize) % bound.max(1)
            };
            let mut editor = Editor::new_empty();
            editor.paste(source);
            let mut h = Highlighter::new(Some(name), &theme);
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

                let mut fresh = Highlighter::new(Some(name), &theme);
                fresh.reset(editor.lines());
                assert_eq!(h.spans.len(), editor.lines().len());
                for row in 0..editor.lines().len() {
                    assert_eq!(
                        h.line(row),
                        fresh.line(row),
                        "{name} seed {seed} step {step} row {row}: {:?}",
                        editor.lines()[row]
                    );
                }
            }
        }
    }
}
