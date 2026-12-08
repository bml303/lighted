//! Markdown, laid out as styled lines of text for the preview: headings
//! become big bold lines, lists get bullets, tables are aligned in columns,
//! and so on. What comes out is plain text plus styles — the view turns
//! the styles into fonts and colors (see `view::preview`).

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::theme::Rgb;

/// What a stretch of text is colored as.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) enum Tone {
    #[default]
    Text,
    /// Less important: quote bars, rules, raw HTML.
    Dim,
    Link,
    /// Inline code.
    Code,
    /// A syntax color inside a code block.
    Syntax(Rgb),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
    /// Font size relative to normal text.
    pub(crate) scale: f32,
    pub(crate) tone: Tone,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            bold: false,
            italic: false,
            mono: false,
            scale: 1.0,
            tone: Tone::Text,
        }
    }
}

/// One line of the preview.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Line {
    pub(crate) text: String,
    /// Styles of byte ranges of `text`, in order; unstyled text has none.
    pub(crate) spans: Vec<(Range<usize>, Style)>,
    /// Part of a code block (drawn on a tinted background).
    pub(crate) code: bool,
}

/// The syntax colors of a code block's lines: given the language named
/// after the opening fence and the lines, the colored ranges of each line.
pub(crate) type Highlight<'a> = &'a mut dyn FnMut(&str, &[String]) -> Vec<Vec<(Range<usize>, Rgb)>>;

/// How much bigger than normal text a heading is.
fn heading_scale(level: HeadingLevel) -> f32 {
    match level {
        HeadingLevel::H1 => 1.9,
        HeadingLevel::H2 => 1.55,
        HeadingLevel::H3 => 1.3,
        HeadingLevel::H4 => 1.15,
        _ => 1.0,
    }
}

const MONO: Style = Style {
    bold: false,
    italic: false,
    mono: true,
    scale: 1.0,
    tone: Tone::Text,
};
const DIM: Style = Style {
    bold: false,
    italic: false,
    mono: false,
    scale: 1.0,
    tone: Tone::Dim,
};

/// A list being laid out.
struct List {
    /// The next item's number, for an ordered list.
    next: Option<u64>,
    /// Characters its marker takes ("• ", "12. "): what the lines of an
    /// item after its first are indented by.
    width: usize,
}

#[derive(Default)]
struct Layout {
    lines: Vec<Line>,
    /// The line being written, and whether anything was written to it.
    line: Line,
    started: bool,

    bold: usize,
    italic: usize,
    link: usize,
    image: usize,
    heading: Option<f32>,
    /// For each block quote we are inside of: how many lines there were
    /// when it began.
    quotes: Vec<usize>,
    lists: Vec<List>,
    /// The marker of the list item that has just begun.
    marker: Option<String>,
    /// Inside a code block: its language and its text so far.
    code: Option<(String, String)>,
    /// Inside a table: its rows of cells, and whether the current row is
    /// the heading. `cell` is the text of the cell being read.
    table: Vec<Vec<String>>,
    cell: Option<String>,
    metadata: bool,
}

impl Layout {
    fn style(&self) -> Style {
        Style {
            bold: self.bold > 0 || self.heading.is_some(),
            italic: self.italic > 0,
            mono: false,
            scale: self.heading.unwrap_or(1.0),
            tone: if self.link > 0 {
                Tone::Link
            } else if self.image > 0 {
                Tone::Dim
            } else {
                Tone::Text
            },
        }
    }

    /// Append styled text to the current line.
    fn push(&mut self, text: &str, style: Style) {
        let start = self.line.text.len();
        self.line.text.push_str(text);
        let end = self.line.text.len();
        if style == Style::default() || start == end {
            return;
        }
        match self.line.spans.last_mut() {
            Some((range, last)) if *last == style && range.end == start => range.end = end,
            _ => self.line.spans.push((start..end, style)),
        }
    }

    /// Start the current line, if it has not been: quote bars, then the
    /// list indentation or a new item's marker.
    fn begin_line(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        for _ in 0..self.quotes.len() {
            self.push("▎ ", DIM);
        }
        let Some((last, outer)) = self.lists.split_last() else {
            return;
        };
        let indent: usize = outer.iter().map(|list| list.width).sum();
        let marker = self.marker.take().unwrap_or_else(|| " ".repeat(last.width));
        self.push(&" ".repeat(indent), Style::default());
        self.push(&marker, DIM);
    }

    /// Finish the current line, if anything was written to it.
    fn end_line(&mut self) {
        if self.started {
            self.lines.push(std::mem::take(&mut self.line));
            self.started = false;
        }
    }

    /// Leave one empty line after a block.
    fn blank(&mut self) {
        self.end_line();
        if self.lines.last().is_some_and(|line| !line.text.is_empty()) {
            self.lines.push(Line::default());
        }
    }

    /// Text in the running style; a line break in it starts a new line.
    fn write(&mut self, text: &str, style: Style) {
        if let Some(cell) = self.cell.as_mut() {
            cell.push_str(text);
            return;
        }
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                self.end_line();
            }
            if !part.is_empty() {
                self.begin_line();
                self.push(part, style);
            }
        }
    }

    /// Outside of lists and quotes, blocks are separated by an empty line.
    fn end_block(&mut self) {
        self.end_line();
        if self.lists.is_empty() && self.quotes.is_empty() {
            self.blank();
        }
    }

    fn code_block(&mut self, language: &str, text: &str, highlight: Highlight) {
        let lines: Vec<String> = text
            .strip_suffix('\n')
            .unwrap_or(text)
            .split('\n')
            .map(String::from)
            .collect();
        let mut colors = highlight(language, &lines);
        colors.resize(lines.len(), Vec::new());
        // A little room left of the code, inside its background.
        const PAD: &str = "  ";
        for (text, colors) in lines.iter().zip(colors) {
            let mut line = Line {
                text: format!("{PAD}{text}"),
                spans: Vec::new(),
                code: true,
            };
            // Everything is monospace; colored ranges on top of that.
            let mut at = 0;
            let mut span = |range: Range<usize>, tone| {
                if range.start < range.end {
                    let style = Style { tone, ..MONO };
                    line.spans
                        .push((range.start + PAD.len()..range.end + PAD.len(), style));
                }
            };
            for (range, color) in colors {
                if range.start < at || range.end > text.len() {
                    continue;
                }
                span(at..range.start, Tone::Text);
                span(range.clone(), Tone::Syntax(color));
                at = range.end;
            }
            span(at..text.len(), Tone::Text);
            self.lines.push(line);
        }
        self.blank();
    }

    /// Lay the table out in columns as wide as their widest cell.
    fn end_table(&mut self) {
        let rows = std::mem::take(&mut self.table);
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let width = |column: usize| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(0)
        };
        let widths: Vec<usize> = (0..columns).map(width).collect();
        for (r, row) in rows.iter().enumerate() {
            let cells: Vec<String> = widths
                .iter()
                .enumerate()
                .map(|(c, width)| {
                    let cell = row.get(c).map_or("", String::as_str);
                    format!("{cell:<width$}")
                })
                .collect();
            let text = cells.join(" │ ").trim_end().to_string();
            let style = Style {
                bold: r == 0,
                ..MONO
            };
            self.lines.push(Line {
                spans: vec![(0..text.len(), style)],
                text,
                code: false,
            });
            if r == 0 {
                let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
                let text = rule.join("─┼─");
                self.lines.push(Line {
                    spans: vec![(
                        0..text.len(),
                        Style {
                            tone: Tone::Dim,
                            ..MONO
                        },
                    )],
                    text,
                    code: false,
                });
            }
        }
        self.blank();
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                // A further paragraph of a quote: keep the bar going
                // through the gap.
                if self.lists.is_empty()
                    && self.quotes.last().is_some_and(|at| self.lines.len() > *at)
                {
                    self.begin_line();
                    self.end_line();
                }
            }
            Tag::Heading { level, .. } => {
                self.end_line();
                self.heading = Some(heading_scale(level));
            }
            Tag::BlockQuote(_) => {
                self.end_line();
                self.quotes.push(self.lines.len());
            }
            Tag::CodeBlock(kind) => {
                self.end_line();
                let language = match kind {
                    // "rust,ignore" and "rust title=…" name Rust.
                    CodeBlockKind::Fenced(info) => {
                        info.split([',', ' ']).next().unwrap_or("").to_lowercase()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::List(first) => {
                self.end_line(); // the text of the item this list is in
                let width = match first {
                    Some(_) => 4,
                    None => 2,
                };
                self.lists.push(List { next: first, width });
            }
            Tag::Item => {
                self.end_line();
                if let Some(list) = self.lists.last_mut() {
                    self.marker = Some(match list.next.as_mut() {
                        Some(n) => {
                            let marker = format!("{n}. ");
                            *n += 1;
                            format!("{marker:<width$}", width = list.width)
                        }
                        None => "• ".to_string(),
                    });
                }
            }
            Tag::Table(_) => self.end_line(),
            Tag::TableHead | Tag::TableRow => self.table.push(Vec::new()),
            Tag::TableCell => self.cell = Some(String::new()),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Link { .. } => self.link += 1,
            Tag::Image { .. } => {
                self.write("[image: ", DIM);
                self.image += 1;
            }
            Tag::MetadataBlock(_) => self.metadata = true,
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd, highlight: Highlight) {
        match tag {
            TagEnd::Paragraph => self.end_block(),
            TagEnd::Heading(_) => {
                self.end_line();
                self.heading = None;
                self.blank();
            }
            TagEnd::BlockQuote(_) => {
                self.end_line();
                self.quotes.pop();
                self.end_block();
            }
            TagEnd::CodeBlock => {
                if let Some((language, text)) = self.code.take() {
                    self.code_block(&language, &text, highlight);
                }
            }
            TagEnd::List(_) => {
                self.end_line();
                self.lists.pop();
                self.marker = None;
                self.end_block();
            }
            TagEnd::Item => {
                // An item without text still shows its marker.
                if self.marker.is_some() {
                    self.begin_line();
                }
                self.end_line();
            }
            TagEnd::Table => self.end_table(),
            TagEnd::TableCell => {
                if let (Some(cell), Some(row)) = (self.cell.take(), self.table.last_mut()) {
                    row.push(cell.trim().to_string());
                }
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Link => self.link = self.link.saturating_sub(1),
            TagEnd::Image => {
                self.image = self.image.saturating_sub(1);
                self.write("]", DIM);
            }
            TagEnd::MetadataBlock(_) => self.metadata = false,
            _ => {}
        }
    }

    fn event(&mut self, event: Event, highlight: Highlight) {
        if self.metadata && !matches!(event, Event::End(_)) {
            return;
        }
        if let (Some((_, code)), Event::Text(text)) = (self.code.as_mut(), &event) {
            code.push_str(text);
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag, highlight),
            Event::Text(text) => self.write(&text, self.style()),
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                let style = Style {
                    mono: true,
                    tone: Tone::Code,
                    ..self.style()
                };
                self.write(&text, style);
            }
            // Raw HTML is shown as it was written. A block of it comes
            // line by line.
            Event::Html(text) => {
                for line in text.lines() {
                    self.write(
                        line,
                        Style {
                            tone: Tone::Dim,
                            ..MONO
                        },
                    );
                    self.end_line();
                }
            }
            Event::InlineHtml(text) => self.write(
                &text,
                Style {
                    tone: Tone::Dim,
                    ..MONO
                },
            ),
            Event::FootnoteReference(name) => self.write(&format!("[{name}]"), DIM),
            Event::SoftBreak => self.write(" ", self.style()),
            Event::HardBreak => {
                self.begin_line();
                self.end_line();
            }
            Event::Rule => {
                self.end_line();
                self.write(&"─".repeat(48), DIM);
                self.blank();
            }
            Event::TaskListMarker(done) => {
                self.write(if done { "☑ " } else { "☐ " }, self.style());
            }
        }
    }
}

/// Lay `source` out for the preview. Never empty: an empty document is
/// one empty line.
pub(crate) fn render(source: &str, highlight: Highlight) -> Vec<Line> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut layout = Layout::default();
    for event in Parser::new_ext(source, options) {
        // An HTML block is a block of its own.
        let ends_block = matches!(event, Event::End(TagEnd::HtmlBlock));
        layout.event(event, highlight);
        if ends_block {
            layout.end_block();
        }
    }
    layout.end_line();
    while layout.lines.last().is_some_and(|line| line.text.is_empty()) {
        layout.lines.pop();
    }
    if layout.lines.is_empty() {
        layout.lines.push(Line::default());
    }
    layout.lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(source: &str) -> Vec<Line> {
        render(source, &mut |_, _| Vec::new())
    }

    fn text(source: &str) -> Vec<String> {
        plain(source).into_iter().map(|line| line.text).collect()
    }

    /// The style of the first occurrence of `word` in `line`.
    fn style_of(line: &Line, word: &str) -> Style {
        let at = line.text.find(word).expect("word not in line");
        line.spans
            .iter()
            .find(|(range, _)| range.start <= at && at < range.end)
            .map_or(Style::default(), |(_, style)| *style)
    }

    #[test]
    fn blocks_are_separated_by_an_empty_line() {
        assert_eq!(
            text("# Title\nsome *text*\nmore\n\nsecond\n\n---\nend\n"),
            [
                "Title",
                "",
                "some text more",
                "",
                "second",
                "",
                &"─".repeat(48),
                "",
                "end"
            ]
        );
        assert_eq!(text(""), [""]);
    }

    #[test]
    fn inline_styles_cover_their_text() {
        let lines = plain("# Big\n\nplain **bold** *slanted* `code` [link](http://x) ***both***\n");
        let heading = style_of(&lines[0], "Big");
        assert!(heading.bold && heading.scale > 1.5);
        let line = &lines[2];
        assert_eq!(line.text, "plain bold slanted code link both");
        assert_eq!(style_of(line, "plain"), Style::default());
        assert!(style_of(line, "bold").bold && !style_of(line, "bold").italic);
        assert!(style_of(line, "slanted").italic);
        let code = style_of(line, "code");
        assert!(code.mono && code.tone == Tone::Code);
        assert_eq!(style_of(line, "link").tone, Tone::Link);
        assert!(style_of(line, "both").bold && style_of(line, "both").italic);
    }

    #[test]
    fn lists_get_markers_and_indentation() {
        assert_eq!(
            text("- one\n- two\n  - inner\n  - [x] done\n- three\n\n9. nine\n10. ten\n"),
            [
                "• one",
                "• two",
                "  • inner",
                "  • ☑ done",
                "• three",
                "",
                "9.  nine",
                "10. ten"
            ]
        );
        // A hard break continues under the item's text.
        assert_eq!(text("- one  \n  more\n"), ["• one", "  more"]);
    }

    #[test]
    fn quotes_carry_a_bar_on_every_line() {
        assert_eq!(
            text("> first\n>\n> second\n\nafter\n"),
            ["▎ first", "▎ ", "▎ second", "", "after"]
        );
    }

    #[test]
    fn code_blocks_keep_their_lines_and_take_colors() {
        let red: Rgb = (255, 0, 0);
        let mut asked = Vec::new();
        let lines = render(
            "```rust,ignore\nlet x = 1;\n\n  indented\n```\nafter\n",
            &mut |language, lines| {
                asked.push((language.to_string(), lines.to_vec()));
                vec![vec![(0..3, red)]]
            },
        );
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "rust");
        assert_eq!(asked[0].1, ["let x = 1;", "", "  indented"]);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["  let x = 1;", "  ", "    indented", "", "after"]);
        assert_eq!(
            lines.iter().map(|l| l.code).collect::<Vec<_>>(),
            [true, true, true, false, false]
        );
        // `let` is colored, the rest of the line plain monospace.
        assert_eq!(style_of(&lines[0], "let").tone, Tone::Syntax(red));
        let rest = style_of(&lines[0], "x = 1");
        assert!(rest.mono && rest.tone == Tone::Text);
    }

    #[test]
    fn tables_are_aligned_in_columns() {
        assert_eq!(
            text("| a | long name |\n|---|---|\n| wide cell | b |\n| c | |\n"),
            [
                "a         │ long name",
                "──────────┼──────────",
                "wide cell │ b",
                "c         │"
            ]
        );
    }

    #[test]
    fn images_and_html_are_shown_as_text() {
        assert_eq!(
            text("see ![a cat](cat.png) here\n"),
            ["see [image: a cat] here"]
        );
        assert_eq!(
            text("<div>\nraw\n</div>\n\ntext\n"),
            ["<div>", "raw", "</div>", "", "text"]
        );
    }
}
