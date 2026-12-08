//! Find in file (Phase 5c): the pure search logic.
//!
//! `find_matches` scans the document's lines for a query and returns byte
//! ranges; `next_match` / `prev_match` pick the match to jump to relative to
//! a position, wrapping around the document. Everything here is plain data
//! in, plain data out — the find bar's UI state lives in `view/search.rs`.
//!
//! Matching is "smart case": a query without uppercase letters matches
//! case-insensitively (ASCII), a query with any uppercase letter matches
//! exactly. Queries never span lines.

/// One match: `line` index plus the byte range `start..end` within it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// Whether `query` is matched exactly (it has an uppercase letter) rather
/// than ignoring ASCII case.
pub fn is_exact(query: &str) -> bool {
    query.chars().any(|c| c.is_uppercase())
}

/// The byte index of the first match of `query` in `text` at or after byte
/// `from`. `exact` is `is_exact(query)`, passed in so that searching many
/// lines works it out once. An empty query matches nothing.
pub fn find_in_line(text: &str, query: &str, exact: bool, from: usize) -> Option<usize> {
    let (hay, needle) = (text.as_bytes(), query.as_bytes());
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    // Comparing bytes (ignoring ASCII case only) keeps offsets valid: a
    // window equal to a whole UTF-8 string starts and ends on char
    // boundaries, because lead and continuation bytes never coincide.
    (from..=hay.len() - needle.len()).find(|&i| {
        let window = &hay[i..i + needle.len()];
        if exact {
            window == needle
        } else {
            window.eq_ignore_ascii_case(needle)
        }
    })
}

/// All non-overlapping matches of `query` in `lines`, in document order.
/// An empty query matches nothing.
pub fn find_matches(lines: &[String], query: &str) -> Vec<Match> {
    let exact = is_exact(query);
    let mut out = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        let mut from = 0;
        while let Some(start) = find_in_line(text, query, exact, from) {
            from = start + query.len();
            out.push(Match {
                line,
                start,
                end: from,
            });
        }
    }
    out
}

/// Index of the first match starting at or after `(line, index)` — or
/// strictly after it when `inclusive` is false. Wraps to the first match.
pub fn next_match(matches: &[Match], line: usize, index: usize, inclusive: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let pos = (line, index);
    let found = matches.iter().position(|m| {
        let start = (m.line, m.start);
        if inclusive { start >= pos } else { start > pos }
    });
    Some(found.unwrap_or(0))
}

/// Index of the last match starting strictly before `(line, index)`.
/// Wraps to the last match.
pub fn prev_match(matches: &[Match], line: usize, index: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let pos = (line, index);
    let found = matches.iter().rposition(|m| (m.line, m.start) < pos);
    Some(found.unwrap_or(matches.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(find_matches(&doc(&["abc"]), "").is_empty());
    }

    #[test]
    fn lowercase_query_ignores_case() {
        let m = find_matches(&doc(&["Foo foo FOO", "", "xfoo"]), "foo");
        let got: Vec<_> = m.iter().map(|m| (m.line, m.start, m.end)).collect();
        assert_eq!(got, vec![(0, 0, 3), (0, 4, 7), (0, 8, 11), (2, 1, 4)]);
    }

    #[test]
    fn uppercase_in_query_makes_it_exact() {
        let m = find_matches(&doc(&["Foo foo FOO"]), "Foo");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].start, 0);
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(find_matches(&doc(&["aaaaa"]), "aa").len(), 2);
    }

    #[test]
    fn offsets_stay_on_char_boundaries_with_multibyte_text() {
        let lines = doc(&["héllo wörld — hé"]);
        for m in find_matches(&lines, "hé") {
            assert_eq!(&lines[0][m.start..m.end], "hé");
        }
        assert_eq!(find_matches(&lines, "hé").len(), 2);
        assert_eq!(find_matches(&lines, "ö").len(), 1);
    }

    #[test]
    fn next_and_prev_wrap_around() {
        let m = find_matches(&doc(&["ab ab", "ab"]), "ab");
        assert_eq!(next_match(&m, 0, 0, true), Some(0));
        assert_eq!(next_match(&m, 0, 0, false), Some(1));
        assert_eq!(next_match(&m, 1, 0, false), Some(0)); // wraps
        assert_eq!(prev_match(&m, 0, 3), Some(0));
        assert_eq!(prev_match(&m, 0, 0), Some(2)); // wraps
        assert_eq!(next_match(&[], 0, 0, true), None);
        assert_eq!(prev_match(&[], 0, 0), None);
    }
}
