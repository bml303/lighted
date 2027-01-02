//! Links in a line of text, as a terminal shows it: web addresses, and
//! files with the place in them that a compiler, a test or a stack trace
//! names (`src/main.rs:12:5`). Pure functions: what is a file is asked of
//! the caller.

use std::ops::Range;
use std::path::PathBuf;

/// What a click on a link opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Link {
    /// A web address, for the browser.
    Url(String),
    /// A file, and the place in it, if one was named (1-based, as people
    /// write them).
    File {
        path: PathBuf,
        line: Option<usize>,
        column: Option<usize>,
    },
}

/// The link at character `at` of `line`, and the characters of the line it
/// takes. `file` says which file a path written in the line is, if it is
/// one: only then is it a link.
pub(crate) fn link_at(
    line: &str,
    at: usize,
    file: impl Fn(&str) -> Option<PathBuf>,
) -> Option<(Link, Range<usize>)> {
    let chars: Vec<char> = line.chars().collect();
    if at >= chars.len() {
        return None;
    }
    if let Some(range) = urls(&chars).into_iter().find(|range| range.contains(&at)) {
        let url = chars[range.clone()].iter().collect();
        return Some((Link::Url(url), range));
    }
    file_at(&chars, at, file)
}

/// Where the web addresses in `chars` are.
fn urls(chars: &[char]) -> Vec<Range<usize>> {
    let starts_with = |from: usize, word: &str| {
        let mut word = word.chars();
        chars[from..]
            .iter()
            .zip(word.by_ref())
            .all(|(a, b)| *a == b)
            && word.next().is_none()
    };
    let mut found = Vec::new();
    let mut from = 0;
    while from < chars.len() {
        let scheme = ["https://", "http://"]
            .into_iter()
            .find(|scheme| starts_with(from, scheme));
        let Some(scheme) = scheme else {
            from += 1;
            continue;
        };
        let mut to = chars[from..]
            .iter()
            .position(|c| ends_url(*c))
            .map_or(chars.len(), |i| from + i);
        // What ends a sentence, or closes brackets the address was put in,
        // is not the address's: "(see https://example.com/a_(b))."
        loop {
            let url = &chars[from..to];
            let count = |c: char| url.iter().filter(|x| **x == c).count();
            let trim = match url.last() {
                Some('.' | ',' | ';' | ':' | '!' | '?' | '\'') => true,
                Some(')') => count(')') > count('('),
                Some(']') => count(']') > count('['),
                Some('}') => count('}') > count('{'),
                _ => false,
            };
            if !trim {
                break;
            }
            to -= 1;
        }
        if to > from + scheme.len() {
            found.push(from..to);
        }
        from = to.max(from + 1);
    }
    found
}

/// Is `c` no part of a web address? Spaces, quotes, angle brackets, and
/// the lines programs draw frames with.
fn ends_url(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '"' | '<' | '>' | '`' | '|' | '\\' | '^')
        || ('\u{2500}'..='\u{259f}').contains(&c)
}

/// Is `c` part of a path, or of the place after it (`:12:5`)?
fn in_path(c: char) -> bool {
    c.is_alphanumeric() || "_-./\\~+@%:".contains(c)
}

/// The file named at `at`, with the place that follows its name.
fn file_at(
    chars: &[char],
    at: usize,
    file: impl Fn(&str) -> Option<PathBuf>,
) -> Option<(Link, Range<usize>)> {
    if !in_path(chars[at]) {
        return None;
    }
    let from = chars[..at]
        .iter()
        .rposition(|c| !in_path(*c))
        .map_or(0, |i| i + 1);
    let mut to = chars[at..]
        .iter()
        .position(|c| !in_path(*c))
        .map_or(chars.len(), |i| at + i);
    // (The colon after the place, the full stop of a sentence.)
    while to > from && matches!(chars[to - 1], ':' | '.') {
        to -= 1;
    }
    let word: String = chars[from..to].iter().collect();
    let (name, mut line, mut column) = place(&word, &file)?;
    let path = file(&name)?;
    // The place may also follow the name: `main.ts(12,5)`, as TypeScript
    // and Microsoft's compilers write it, and Python's `"x.py", line 12`.
    if line.is_none() {
        let rest: String = chars[to..].iter().take(40).collect();
        if let Some((l, c, len)) = place_in_brackets(&rest) {
            (line, column) = (Some(l), c);
            to += len;
        } else if let Some(l) = place_in_words(&rest) {
            line = Some(l);
        }
    }
    Some((Link::File { path, line, column }, from..to))
}

/// `word` as a file's name and the line and column after it, whichever of
/// these it has: `name`, `name:12`, `name:12:5`, and with more after them
/// (`name:12:5:error`, `tests/test_a.py::test_b`). A name with colons in
/// it is a name if it is a file; so is one with a `a/` or `b/` before it,
/// as `git diff` writes them, if it is a file without.
fn place(
    word: &str,
    file: impl Fn(&str) -> Option<PathBuf>,
) -> Option<(String, Option<usize>, Option<usize>)> {
    if word.is_empty() {
        return None;
    }
    if file(word).is_some() {
        return Some((word.to_string(), None, None));
    }
    // The first colon ends the name (but not the one after a Windows
    // drive's letter).
    let colon = word
        .char_indices()
        .skip(2)
        .find(|(_, c)| *c == ':')
        .map(|(i, _)| i);
    let (name, rest) = match colon {
        Some(i) => (&word[..i], &word[i + 1..]),
        None => (word, ""),
    };
    let mut numbers = rest
        .split(':')
        .map(|part| part.parse::<usize>().ok().filter(|n| *n > 0));
    let line = numbers.next().flatten();
    let column = line.and_then(|_| numbers.next().flatten());
    let name = if file(name).is_some() {
        name
    } else {
        let without = name
            .strip_prefix("a/")
            .or_else(|| name.strip_prefix("b/"))?;
        file(without)?;
        without
    };
    Some((name.to_string(), line, column))
}

/// `(12,5)` or `(12)` at the start of `rest`: the line, the column, and
/// how many characters they take.
fn place_in_brackets(rest: &str) -> Option<(usize, Option<usize>, usize)> {
    let inside = rest.strip_prefix('(')?;
    let end = inside.find(')')?;
    let mut numbers = inside[..end].split(',').map(|n| n.trim().parse::<usize>());
    let line = numbers.next()?.ok().filter(|n| *n > 0)?;
    let column = match numbers.next() {
        Some(column) => Some(column.ok().filter(|n| *n > 0)?),
        None => None,
    };
    // (All of it is ASCII: bytes are characters.)
    numbers.next().is_none().then_some((line, column, end + 2))
}

/// `", line 12` at the start of `rest`.
fn place_in_words(rest: &str) -> Option<usize> {
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let rest = rest.strip_prefix(", line ")?;
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..digits].parse().ok().filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files there are, for these tests.
    fn file(name: &str) -> Option<PathBuf> {
        let there = [
            "src/main.rs",
            "main.ts",
            "/x/y.py",
            r"C:\x\y.rs",
            "odd:3",
            "tests/test_a.py",
            "README.md",
        ];
        there.contains(&name).then(|| PathBuf::from(name))
    }

    /// The link at the first character of `word` in `line`, and the text
    /// it takes.
    fn at(line: &str, word: &str) -> Option<(Link, String)> {
        let bytes = line.find(word).expect("the word is in the line");
        let index = line[..bytes].chars().count();
        let (link, range) = link_at(line, index, file)?;
        let text = line.chars().skip(range.start).take(range.len()).collect();
        Some((link, text))
    }

    fn place_of(line: &str, word: &str) -> (String, Option<usize>, Option<usize>) {
        match at(line, word) {
            Some((Link::File { path, line, column }, _)) => {
                (path.to_string_lossy().into_owned(), line, column)
            }
            other => panic!("no file at {word} in {line}: {other:?}"),
        }
    }

    fn url_of(line: &str) -> String {
        match at(line, "http") {
            Some((Link::Url(url), text)) => {
                assert_eq!(url, text);
                url
            }
            other => panic!("no address in {line}: {other:?}"),
        }
    }

    #[test]
    fn web_addresses_are_found() {
        assert_eq!(
            url_of("see https://example.com/a?b=1&c#d now"),
            "https://example.com/a?b=1&c#d"
        );
        assert_eq!(url_of("http://localhost:8000/"), "http://localhost:8000/");
        // What ends the sentence, or closes its brackets, is left out.
        assert_eq!(
            url_of("Read https://example.com/docs."),
            "https://example.com/docs"
        );
        assert_eq!(url_of("(https://example.com/a)"), "https://example.com/a");
        assert_eq!(
            url_of("(see https://en.wikipedia.org/wiki/A_(b))."),
            "https://en.wikipedia.org/wiki/A_(b)"
        );
        assert_eq!(url_of("<https://example.com>, and"), "https://example.com");
        assert_eq!(
            url_of("\"https://example.com/x\","),
            "https://example.com/x"
        );
        assert_eq!(url_of("│ https://example.com/x│"), "https://example.com/x");
        // Anywhere in it is on it; beside it is not.
        let line = "go to https://example.com/x now";
        assert!(link_at(line, 6, file).is_some());
        assert!(link_at(line, 26, file).is_some());
        assert_eq!(link_at(line, 27, file), None);
        assert_eq!(link_at(line, 3, file), None);
        assert_eq!(link_at(line, 99, file), None);
        // The second of two.
        let line = "http://a.example http://b.example";
        let (link, range) = link_at(line, 20, file).unwrap();
        assert_eq!(link, Link::Url("http://b.example".to_string()));
        assert_eq!(range, 17..33);
        // A scheme alone is no address.
        assert_eq!(at("https:// is how they start", "https"), None);
    }

    #[test]
    fn files_are_found_with_their_places() {
        let some = Some;
        // rustc, gcc, Go.
        assert_eq!(
            place_of("  --> src/main.rs:12:5", "src"),
            ("src/main.rs".into(), some(12), some(5))
        );
        assert_eq!(
            place_of("src/main.rs:7:1: error: no", "main"),
            ("src/main.rs".into(), some(7), some(1))
        );
        assert_eq!(
            at("src/main.rs:7:1: error: no", "src").unwrap().1,
            "src/main.rs:7:1"
        );
        assert_eq!(
            place_of("at src/main.rs:12.", "src"),
            ("src/main.rs".into(), some(12), None)
        );
        assert_eq!(
            place_of("modified:   src/main.rs", "src"),
            ("src/main.rs".into(), None, None)
        );
        // A stack trace's brackets, quotes.
        assert_eq!(
            place_of("at run (src/main.rs:3:9)", "src"),
            ("src/main.rs".into(), some(3), some(9))
        );
        assert_eq!(
            place_of("'README.md'", "README"),
            ("README.md".into(), None, None)
        );
        // TypeScript and Python name the place after the name.
        let (link, text) = at("main.ts(12,5): error TS2322", "main").unwrap();
        assert_eq!(text, "main.ts(12,5)");
        assert_eq!(
            link,
            Link::File {
                path: "main.ts".into(),
                line: some(12),
                column: some(5)
            }
        );
        assert_eq!(
            place_of("main.ts(3): no", "main"),
            ("main.ts".into(), some(3), None)
        );
        assert_eq!(
            place_of("main.ts(is) odd", "main"),
            ("main.ts".into(), None, None)
        );
        assert_eq!(
            place_of("  File \"/x/y.py\", line 12, in <module>", "/x"),
            ("/x/y.py".into(), some(12), None)
        );
        // pytest's names of tests, git's names in a diff, a Windows path.
        assert_eq!(
            place_of("tests/test_a.py::test_b FAILED", "tests"),
            ("tests/test_a.py".into(), None, None)
        );
        assert_eq!(
            place_of("+++ b/src/main.rs", "b/"),
            ("src/main.rs".into(), None, None)
        );
        assert_eq!(
            place_of(r"C:\x\y.rs:4:2: warning", "C:"),
            (r"C:\x\y.rs".into(), some(4), some(2))
        );
        // A file whose name has a colon is that file.
        assert_eq!(place_of("see odd:3", "odd"), ("odd:3".into(), None, None));
        // What is no file is no link, nor is a place without one.
        assert_eq!(at("error: src/other.rs:1:1", "src"), None);
        assert_eq!(at("error: src/other.rs:1:1", "error"), None);
        assert_eq!(at("12:5", "12"), None);
        assert_eq!(at("a (b)", "(b)"), None);
    }
}
