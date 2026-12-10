//! Places in a line of text, in the units each side counts in.
//!
//! The tools speak of columns as people do: characters, counted from 1.
//! The editor keeps byte offsets into the line, and language servers count
//! UTF-16 code units. These convert to and from characters; a place past
//! the end of the line is taken as its end.

/// The byte offset of 0-based character `column` in `line`.
pub(crate) fn char_to_byte(line: &str, column: usize) -> usize {
    line.char_indices()
        .nth(column)
        .map_or(line.len(), |(byte, _)| byte)
}

/// The 0-based character at byte offset `byte` of `line`.
pub(crate) fn byte_to_char(line: &str, byte: usize) -> usize {
    line.get(..byte.min(line.len()))
        .map_or_else(|| line.chars().count(), |before| before.chars().count())
}

/// The UTF-16 offset of 0-based character `column` in `line`.
pub(crate) fn char_to_utf16(line: &str, column: usize) -> usize {
    line.chars().take(column).map(char::len_utf16).sum()
}

/// The 0-based character at UTF-16 offset `units` of `line`.
pub(crate) fn utf16_to_char(line: &str, units: usize) -> usize {
    let mut counted = 0;
    for (column, c) in line.chars().enumerate() {
        if counted >= units {
            return column;
        }
        counted += c.len_utf16();
    }
    line.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_convert_between_units() {
        // "é" is two bytes and one UTF-16 unit; "𝄞" four bytes and two.
        let line = "aé𝄞b";
        assert_eq!(char_to_byte(line, 0), 0);
        assert_eq!(char_to_byte(line, 2), 3);
        assert_eq!(char_to_byte(line, 3), 7);
        assert_eq!(char_to_byte(line, 9), line.len());
        assert_eq!(byte_to_char(line, 0), 0);
        assert_eq!(byte_to_char(line, 3), 2);
        assert_eq!(byte_to_char(line, 7), 3);
        assert_eq!(byte_to_char(line, 99), 4);
        assert_eq!(char_to_utf16(line, 3), 4);
        assert_eq!(utf16_to_char(line, 4), 3);
        assert_eq!(utf16_to_char(line, 99), 4);
        for column in 0..=4 {
            assert_eq!(utf16_to_char(line, char_to_utf16(line, column)), column);
            assert_eq!(byte_to_char(line, char_to_byte(line, column)), column);
        }
    }
}
