//! Formatting JSON without a language server: lighted lays it out itself,
//! one member or element to a line, indented by depth.
//!
//! This is a re-indenter, not a parser and printer: the text is read once,
//! strings and other values are copied as they are, and only the space
//! between them is made anew. So numbers keep their spelling (`1.0e5`,
//! integers too large for a 64-bit number), keys their order and
//! duplicates, and strings their escapes. Comments (`//`, `/* */`) and
//! trailing commas, as `.jsonc` files have them, stay; text that is not
//! valid JSON is laid out all the same, as far as its brackets go.

/// `text` formatted: each member and element on a line of its own,
/// indented by `indent` per level of nesting, `{}` and `[]` kept
/// together, a space after each `:`. Every line after the first starts
/// with `base`, the indentation of the line the text starts on (for a
/// selection inside a larger file). Space before the first value and
/// after the last is dropped.
pub(crate) fn format(text: &str, indent: &str, base: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Writer {
        out: String::with_capacity(text.len() + text.len() / 2),
        indent,
        base,
        space: false,
    };
    let mut depth = 0usize;
    // A value at the top level is complete: another one goes on a line of
    // its own (several values one after the other, as in JSON Lines).
    let mut top_done = false;
    // No line break since the last thing written: a comment here stays at
    // the end of its line.
    let mut same_line = false;
    // The last thing written was a value, with nothing but space since:
    // what is not JSON (`hello world`, `'a b'`) keeps a space between
    // its words.
    let mut after_value = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            same_line = false;
        }
        if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
            continue;
        }
        // (Only if space set them apart: `a"b"` stays as it is.)
        let spaced = i > 0 && matches!(bytes[i - 1], b' ' | b'\t' | b'\r' | b'\n');
        let follows_value = std::mem::take(&mut after_value) && spaced;
        match c {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let end = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
                out.comment(text[i..end].trim_end(), same_line, depth);
                out.break_line(depth);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + 2 + n + 2);
                if !out.comment(&text[i..end], same_line, depth) {
                    out.space = true;
                }
                i = end;
            }
            b'{' | b'[' => {
                out.value_start(depth, &mut top_done);
                let close = if c == b'{' { b'}' } else { b']' };
                let next = skip_space(bytes, i + 1);
                if bytes.get(next) == Some(&close) {
                    out.push(&text[i..i + 1]);
                    out.push(&text[next..next + 1]);
                    i = next + 1;
                    top_done = depth == 0;
                } else {
                    out.push(&text[i..i + 1]);
                    depth += 1;
                    out.break_line(depth);
                    i += 1;
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                out.break_line(depth);
                out.push(&text[i..i + 1]);
                top_done = depth == 0;
                i += 1;
            }
            b',' => {
                out.space = false;
                out.push(",");
                out.break_line(depth);
                top_done = false;
                i += 1;
            }
            b':' => {
                out.space = false;
                out.push(": ");
                i += 1;
            }
            b'"' => {
                out.space |= follows_value && !(depth == 0 && top_done);
                out.value_start(depth, &mut top_done);
                let (end, closed) = string_end(bytes, i);
                out.push(&text[i..end]);
                top_done = depth == 0;
                i = end;
                after_value = closed;
                if !closed {
                    // What follows was on the next line, and stays there.
                    out.break_line(depth);
                }
            }
            _ => {
                // A number, `true`, `false`, `null`, or something JSON does
                // not have: up to the next space or punctuation. (Those are
                // ASCII, so the end is always between two characters.)
                out.space |= follows_value && !(depth == 0 && top_done);
                out.value_start(depth, &mut top_done);
                let mut end = i + 1;
                while end < bytes.len() && !is_delimiter(bytes[end]) {
                    end += 1;
                }
                out.push(&text[i..end]);
                top_done = depth == 0;
                i = end;
                after_value = true;
            }
        }
        same_line = true;
    }
    let mut out = out.out;
    out.truncate(out.trim_end_matches([' ', '\t']).len());
    out
}

/// Where the output is being written to, with what each new line starts.
struct Writer<'a> {
    out: String,
    indent: &'a str,
    base: &'a str,
    /// A comment ended just before: what comes next on its line is set
    /// apart from it by a space.
    space: bool,
}

impl Writer<'_> {
    fn push(&mut self, s: &str) {
        if std::mem::take(&mut self.space) {
            self.out.push(' ');
        }
        self.out.push_str(s);
    }

    /// End the line (unless nothing is on it yet) and indent the next one
    /// for `depth`.
    fn break_line(&mut self, depth: usize) {
        self.space = false;
        if self.out.is_empty() {
            return;
        }
        let kept = self.out.trim_end_matches([' ', '\t']).len();
        self.out.truncate(kept);
        if !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        self.out.push_str(self.base);
        for _ in 0..depth {
            self.out.push_str(self.indent);
        }
    }

    /// Before a value: on a new line if it follows a complete one at the
    /// top level.
    fn value_start(&mut self, depth: usize, top_done: &mut bool) {
        if depth == 0 && std::mem::take(top_done) {
            self.break_line(0);
        }
    }

    /// A comment: after what is on the line already, set apart by a space.
    /// One that was at the end of a line (`same_line`) goes back to the end
    /// of the line before, if a line was just broken; then the line is
    /// broken after it instead, and true is returned.
    fn comment(&mut self, comment: &str, same_line: bool, depth: usize) -> bool {
        self.space = false;
        let kept = self.out.trim_end_matches([' ', '\t']).len();
        if same_line && kept > 1 && self.out[..kept].ends_with('\n') {
            self.out.truncate(kept - 1);
            self.out.push(' ');
            self.out.push_str(comment);
            self.break_line(depth);
            return true;
        }
        let line = self.out.rfind('\n').map_or(0, |n| n + 1);
        if !self.out[line..].trim().is_empty() && !self.out.ends_with(' ') {
            self.out.push(' ');
        }
        self.out.push_str(comment);
        false
    }
}

/// Just past the string starting with the quote at `start`: after its
/// closing quote (and then true), or at the end of its line if it has none.
fn string_end(bytes: &[u8], start: usize) -> (usize, bool) {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' | b'\r' => return (i, false),
            b'\\' if matches!(bytes.get(i + 1), Some(b'\n' | b'\r')) => return (i + 1, false),
            b'\\' => i += 2,
            b'"' => return (i + 1, true),
            _ => i += 1,
        }
    }
    (bytes.len(), false)
}

fn skip_space(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn is_delimiter(c: u8) -> bool {
    matches!(
        c,
        b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'[' | b']' | b',' | b':' | b'"' | b'/'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two(text: &str) -> String {
        format(text, "  ", "")
    }

    #[test]
    fn lays_out_objects_and_arrays() {
        assert_eq!(
            two(r#"{"a":1,"b":[true,false,null],"c":{"d":"e"}}"#),
            "{\n  \"a\": 1,\n  \"b\": [\n    true,\n    false,\n    null\n  ],\n  \"c\": {\n    \"d\": \"e\"\n  }\n}"
        );
    }

    #[test]
    fn keeps_empty_brackets_together() {
        assert_eq!(
            two(r#"{"a":{ },"b":[ ]}"#),
            "{\n  \"a\": {},\n  \"b\": []\n}"
        );
        assert_eq!(two("[]"), "[]");
    }

    #[test]
    fn copies_strings_and_numbers_as_they_are() {
        let text =
            r#"["a, b: {c}","q\"uote\\",1.0e5,123456789012345678901234567890,-0.0,"ünï ☃ 😀"]"#;
        assert_eq!(
            two(text),
            "[\n  \"a, b: {c}\",\n  \"q\\\"uote\\\\\",\n  1.0e5,\n  123456789012345678901234567890,\n  -0.0,\n  \"ünï ☃ 😀\"\n]"
        );
    }

    #[test]
    fn keeps_duplicate_keys_in_their_order() {
        assert_eq!(
            two(r#"{"b":1,"a":2,"b":3}"#),
            "{\n  \"b\": 1,\n  \"a\": 2,\n  \"b\": 3\n}"
        );
    }

    #[test]
    fn formatting_twice_changes_nothing() {
        let once = two(r#"{"a":[1,{"b":[]}],"c":"d" , "e" :  {"f":null}}"#);
        assert_eq!(two(&once), once);
    }

    #[test]
    fn indents_with_the_unit_and_the_base_given() {
        assert_eq!(
            format(r#"{"a":[1]}"#, "\t", "    "),
            "{\n    \t\"a\": [\n    \t\t1\n    \t]\n    }"
        );
    }

    #[test]
    fn keeps_comments_and_trailing_commas() {
        let text = "{ // settings\n\"a\": 1, /* one */ \"b\": [2,],\n// last\n}";
        assert_eq!(
            two(text),
            "{ // settings\n  \"a\": 1, /* one */\n  \"b\": [\n    2,\n  ],\n  // last\n}"
        );
        let again = two(&two(text));
        assert_eq!(again, two(text));
    }

    #[test]
    fn puts_values_one_after_another_on_lines_of_their_own() {
        assert_eq!(
            two(r#"{"a":1}{"b":2} 3 "x""#),
            "{\n  \"a\": 1\n}\n{\n  \"b\": 2\n}\n3\n\"x\""
        );
    }

    #[test]
    fn lays_out_broken_json_without_losing_text() {
        // Too many closing brackets, an unclosed string, a bare word.
        let text = r#"{"a":[1]]], "b": "open
, c}"#;
        let out = two(text);
        let squeeze = |s: &str| s.split_whitespace().collect::<String>();
        assert_eq!(squeeze(&out), squeeze(text));
        assert_eq!(two(&out), out, "formatting it again changes nothing");
        // A string cut off at the end of its line, after a backslash too.
        let text = "[\"open, 1,\r\n2, \"back\\\n3]";
        assert_eq!(two(text), "[\n  \"open, 1,\n  2,\n  \"back\\\n  3\n]");
        assert_eq!(two(&two(text)), two(text));
        assert_eq!(two(""), "");
        assert_eq!(two("   \n "), "");
    }

    #[test]
    fn words_that_are_not_json_keep_the_space_between_them() {
        // (They were written one after the other: `helloworld`.)
        assert_eq!(
            two(r#"{"a": hello   world, 'my key': 'x y'}"#),
            "{\n  \"a\": hello world,\n  'my key': 'x y'\n}"
        );
        // Only where there was space: what was written together stays so.
        assert_eq!(two(r#"[a"b"c, "d""e"]"#), "[\n  a\"b\"c,\n  \"d\"\"e\"\n]");
        let out = two(r#"{"a": hello world}"#);
        assert_eq!(two(&out), out, "formatting it again changes nothing");
        // Values one after the other at the top are lines, as before.
        assert_eq!(two("1 2 {}"), "1\n2\n{}");
    }
}
