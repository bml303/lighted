//! Snippets: text with places to fill in, in the syntax language servers
//! and VSCode use.
//!
//! - `$1`, `$2` … are tab stops, visited in that order; `$0` is where the
//!   cursor ends up (the end of the text, if there is none).
//! - `${1:name}` is a tab stop with text already there, selected when it
//!   is reached; `${1|a,b|}` offers choices, of which the first is put in.
//! - `$NAME` and `${NAME:fallback}` are variables: we know none, so the
//!   fallback (or nothing) stands in.
//! - `\$`, `\}` and `\\` are those characters themselves.
//!
//! A stop that appears more than once is filled in at its first place only.

use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;

/// A snippet ready to insert: its text, and the stops in the order they
/// are visited, as byte ranges of the text. The last stop is where the
/// cursor ends up.
#[derive(Debug, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    pub stops: Vec<Range<usize>>,
}

struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    out: String,
    /// (number, range in `out`), as they come.
    stops: Vec<(u32, Range<usize>)>,
    indent: &'a str,
    tab: &'a str,
}

impl Parser<'_> {
    /// Digits, as a number.
    fn number(&mut self) -> Option<u32> {
        let mut digits = String::new();
        while let Some(c) = self.chars.next_if(char::is_ascii_digit) {
            digits.push(c);
        }
        digits.parse().ok()
    }

    /// A variable's name; true if there was one.
    fn name(&mut self) -> bool {
        let mut any = false;
        while self
            .chars
            .next_if(|c| c.is_ascii_alphanumeric() || *c == '_')
            .is_some()
        {
            any = true;
        }
        any
    }

    /// Skip to the `}` that closes the `${` we are in.
    fn skip_to_close(&mut self) {
        let mut depth = 1;
        while let Some(c) = self.chars.next() {
            match c {
                '\\' => {
                    self.chars.next();
                }
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// What follows a `$`.
    fn dollar(&mut self) {
        if let Some(number) = self.number() {
            self.stops.push((number, self.out.len()..self.out.len()));
        } else if self.name() {
            // A variable we do not know: nothing.
        } else if self.chars.next_if_eq(&'{').is_some() {
            let start = self.out.len();
            let number = self.number();
            if number.is_none() {
                self.name();
            }
            match self.chars.next() {
                // `${1:text}`: the text is there, and may hold stops itself.
                Some(':') => self.text(true),
                // `${1|one,two|}`: the first choice.
                Some('|') => {
                    let mut first = true;
                    while let Some(c) = self.chars.next() {
                        match c {
                            '\\' => {
                                if let (Some(c), true) = (self.chars.next(), first) {
                                    self.out.push(c);
                                }
                            }
                            ',' => first = false,
                            '|' => break,
                            c if first => self.out.push(c),
                            _ => {}
                        }
                    }
                    self.chars.next_if_eq(&'}');
                }
                Some('}') | None => {}
                // `${1/…/…/}` and whatever else: not for us.
                Some(_) => self.skip_to_close(),
            }
            if let Some(number) = number {
                self.stops.push((number, start..self.out.len()));
            }
        } else {
            self.out.push('$');
        }
    }

    /// Text up to the end — or, `nested`, up to the `}` that closes the
    /// placeholder it is in.
    fn text(&mut self, nested: bool) {
        while let Some(c) = self.chars.next() {
            match c {
                '\\' => match self.chars.next_if(|c| "$}\\".contains(*c)) {
                    Some(escaped) => self.out.push(escaped),
                    None => self.out.push('\\'),
                },
                '$' => self.dollar(),
                '}' if nested => return,
                // Lines after the first start where the first does.
                '\n' => {
                    self.out.push('\n');
                    self.out.push_str(self.indent);
                }
                '\t' => self.out.push_str(self.tab),
                '\r' => {}
                c => self.out.push(c),
            }
        }
    }
}

/// Read the snippet `body`. Every line after its first is indented by
/// `indent` (the indentation of the line it is inserted on), and a tab
/// in it becomes `tab` (one step of indentation).
pub fn parse(body: &str, indent: &str, tab: &str) -> Snippet {
    let mut parser = Parser {
        chars: body.chars().peekable(),
        out: String::new(),
        stops: Vec::new(),
        indent,
        tab,
    };
    parser.text(false);
    let Parser { out, mut stops, .. } = parser;
    // In the order visited: 1, 2, … and 0 last. (Stable: of the places a
    // number appears at, the first is kept — or the one with text.)
    stops.sort_by_key(|(number, range)| (*number == 0, *number, range.is_empty()));
    stops.dedup_by_key(|(number, _)| *number);
    if stops.last().is_none_or(|(number, _)| *number != 0) {
        stops.push((0, out.len()..out.len()));
    }
    Snippet {
        text: out,
        stops: stops.into_iter().map(|(_, range)| range).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(body: &str) -> (String, Vec<Range<usize>>) {
        let snippet = parse(body, "", "    ");
        (snippet.text, snippet.stops)
    }

    #[test]
    fn plain_text_ends_with_the_cursor() {
        let end = |at: usize| std::iter::once(at..at).collect::<Vec<_>>();
        assert_eq!(read("push"), ("push".to_string(), end(4)));
        assert_eq!(read(""), (String::new(), end(0)));
        assert_eq!(read("costs $ 5"), ("costs $ 5".to_string(), end(9)));
    }

    #[test]
    fn stops_come_in_their_order() {
        assert_eq!(
            read("for ${2:item} in ${1:list} {$0}"),
            (
                "for item in list {}".to_string(),
                vec![12..16, 4..8, 18..18]
            )
        );
        assert_eq!(read("push($1)$0"), ("push()".to_string(), vec![5..5, 6..6]));
        assert_eq!(read("a${1}b"), ("ab".to_string(), vec![1..1, 2..2]));
    }

    #[test]
    fn placeholders_nest_and_repeat() {
        // The second `$1` mirrors the first: only the first is a stop.
        assert_eq!(
            read("${1:name}: ${2:Vec<${3:T}>} = $1;"),
            (
                "name: Vec<T> = ;".to_string(),
                vec![0..4, 6..12, 10..11, 16..16]
            )
        );
        // Of two places, the one with text is the stop.
        assert_eq!(read("$1 = ${1:x}").1, vec![3..4, 4..4]);
    }

    #[test]
    fn choices_variables_and_escapes() {
        assert_eq!(read("${1|pub,pub(crate)|} fn").0, "pub fn");
        assert_eq!(
            read("$TM_FILENAME ${TM_SELECTED_TEXT:nothing} ${CLIPBOARD}!").0,
            " nothing !"
        );
        assert_eq!(read("\\$1 \\} \\\\ \\n").0, "$1 } \\ \\n");
        assert_eq!(read("${1:a\\}b}").0, "a}b");
        assert_eq!(read("${1/(.*)/${1:/upcase}/} x").0, " x");
    }

    #[test]
    fn lines_are_indented_like_the_first() {
        let snippet = parse("if $1 {\n\t$0\n}", "  ", "    ");
        assert_eq!(snippet.text, "if  {\n      \n  }");
        assert_eq!(snippet.stops, vec![3..3, 12..12]);
    }
}
