//! Positions. Kiln counts characters; a server may count something else.

/// How a server counts columns.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Encoding {
    Utf8,
    /// What the protocol assumes when nothing was agreed on.
    #[default]
    Utf16,
    Utf32,
}

impl Encoding {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "utf-8" => Some(Self::Utf8),
            "utf-16" => Some(Self::Utf16),
            "utf-32" => Some(Self::Utf32),
            _ => None,
        }
    }

    fn width(self, character: char) -> usize {
        match self {
            Self::Utf8 => character.len_utf8(),
            Self::Utf16 => character.len_utf16(),
            Self::Utf32 => 1,
        }
    }

    /// A character column as the server counts it.
    pub fn to_server(self, text: &str, line: usize, column: usize) -> usize {
        let line = text.split('\n').nth(line).unwrap_or_default();
        line.chars().take(column).map(|c| self.width(c)).sum()
    }

    /// The server's column as a character column.
    pub fn to_characters(self, text: &str, line: usize, column: usize) -> usize {
        let line = text.split('\n').nth(line).unwrap_or_default();
        let mut seen = 0;
        line.chars()
            .take_while(|character| {
                seen += self.width(*character);
                seen <= column
            })
            .count()
    }
}

/// The character position of a line and column, both from zero.
pub(crate) fn offset(text: &str, line: usize, column: usize) -> usize {
    let before: usize = text
        .split_inclusive('\n')
        .take(line)
        .map(|line| line.chars().count())
        .sum();
    (before + column).min(text.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_survive_the_trip_in_every_encoding() {
        let text = "int x;\n// 😀 é ok";
        for encoding in [Encoding::Utf8, Encoding::Utf16, Encoding::Utf32] {
            for column in 0..10 {
                let there = encoding.to_server(text, 1, column);
                assert_eq!(encoding.to_characters(text, 1, there), column);
            }
        }
        assert_eq!(Encoding::Utf16.to_server(text, 1, 5), 6);
        assert_eq!(Encoding::Utf8.to_server(text, 1, 5), 8);
        assert_eq!(offset(text, 1, 3), 10);
        assert_eq!(offset(text, 9, 3), 16);
    }
}
