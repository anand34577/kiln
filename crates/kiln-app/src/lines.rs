//! Editing whole lines, and finding the bracket that belongs to another.
//! Positions count characters, like the editor's.

use std::collections::BTreeMap;

use crate::editor::byte_at;

pub(crate) type Edit = (String, (usize, usize));

/// The bytes of the lines a selection touches, without the last line break.
fn block(text: &str, start: usize, end: usize) -> (usize, usize) {
    let (from, to) = (byte_at(text, start), byte_at(text, end));
    let first = text[..from].rfind('\n').map_or(0, |at| at + 1);
    // A selection ending at the start of a line does not include that line.
    let last = if to > from && text[..to].ends_with('\n') {
        to - 1
    } else {
        text[to..].find('\n').map_or(text.len(), |at| to + at)
    };
    (first, last)
}

fn length(text: &str) -> usize {
    text.chars().count()
}

/// Turn lines into comments, or back when all of them are.
pub(crate) fn toggle_comment(text: &str, start: usize, end: usize, mark: &str) -> Edit {
    let (first, last) = block(text, start, end);
    let lines: Vec<&str> = text[first..last].split('\n').collect();
    let filled = || lines.iter().filter(|line| !line.trim().is_empty());
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let remove = filled().count() > 0 && filled().all(|line| line.trim_start().starts_with(mark));
    let column = filled().map(|line| indent(line)).min().unwrap_or(0);
    let changed: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() && lines.len() > 1 {
                (*line).to_owned()
            } else if remove {
                let at = indent(line);
                let rest = &line[at + mark.len()..];
                format!("{}{}", &line[..at], rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                let at = column.min(line.len());
                format!("{}{mark} {}", &line[..at], &line[at..])
            }
        })
        .collect();
    let changed = changed.join("\n");
    let edited = format!("{}{changed}{}", &text[..first], &text[last..]);
    let line_start = length(&text[..first]);
    let range = if start == end {
        let grown = length(&changed) as isize - length(&text[first..last]) as isize;
        // A caret left of the mark stays where it is.
        let left = start - line_start < column || (remove && start - line_start == column);
        let caret = if left {
            start
        } else {
            start.saturating_add_signed(grown).max(line_start + column)
        };
        (caret, caret)
    } else {
        (line_start, line_start + length(&changed))
    };
    (edited, range)
}

/// Swap the lines with the one above or below.
pub(crate) fn move_lines(text: &str, start: usize, end: usize, up: bool) -> Option<Edit> {
    let (first, last) = block(text, start, end);
    let moved = &text[first..last];
    if up {
        let above = text[..first].strip_suffix('\n')?;
        let from = above.rfind('\n').map_or(0, |at| at + 1);
        let above = &above[from..];
        let shift = length(above) + 1;
        Some((
            format!("{}{moved}\n{above}{}", &text[..from], &text[last..]),
            (start - shift, end - shift),
        ))
    } else {
        let rest = text[last..].strip_prefix('\n')?;
        let below = rest.split('\n').next().unwrap_or_default();
        let shift = length(below) + 1;
        Some((
            format!("{}{below}\n{moved}{}", &text[..first], &rest[below.len()..]),
            (start + shift, end + shift),
        ))
    }
}

/// Repeat the lines below themselves.
pub(crate) fn duplicate_lines(text: &str, start: usize, end: usize) -> Edit {
    let (first, last) = block(text, start, end);
    let lines = &text[first..last];
    let shift = length(lines) + 1;
    (
        format!("{}\n{lines}{}", &text[..last], &text[last..]),
        (start + shift, end + shift),
    )
}

pub(crate) fn delete_lines(text: &str, start: usize, end: usize) -> Edit {
    let (first, last) = block(text, start, end);
    let (from, to) = if last < text.len() {
        (first, last + 1)
    } else {
        (first.saturating_sub(1), last)
    };
    let edited = format!("{}{}", &text[..from], &text[to..]);
    let line = edited[..first.min(edited.len())]
        .rfind('\n')
        .map_or(0, |at| at + 1);
    let caret = length(&edited[..line]);
    (edited, (caret, caret))
}

/// Every pair of braces on two lines, by the line of the first. Lines count
/// from 0, and the outermost pair on a line wins.
pub(crate) fn blocks(text: &str) -> BTreeMap<usize, usize> {
    let (mut found, mut open, mut line) = (BTreeMap::new(), Vec::new(), 0);
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let next = bytes.get(at + 1);
        match bytes[at] {
            b'\n' => line += 1,
            b'/' if next == Some(&b'/') => {
                at += text[at..].find('\n').unwrap_or(text.len() - at);
                continue;
            }
            b'/' if next == Some(&b'*') => {
                let end = text[at + 2..].find("*/");
                let end = end.map_or(text.len(), |end| at + end + 4);
                line += text[at..end].matches('\n').count();
                at = end;
                continue;
            }
            quote @ (b'"' | b'\'') => {
                // A text ends with its line at the latest.
                at += 1;
                while at < bytes.len() && bytes[at] != quote && bytes[at] != b'\n' {
                    at += if bytes[at] == b'\\' && bytes.get(at + 1) != Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                }
                if bytes.get(at) == Some(&b'\n') {
                    continue;
                }
            }
            b'{' => open.push(line),
            b'}' => {
                if let Some(first) = open.pop().filter(|first| *first < line) {
                    found.insert(first, line);
                }
            }
            _ => {}
        }
        at += 1;
    }
    found
}

/// The bracket at the caret and its partner. Brackets in comments, texts and
/// character constants do not count.
pub(crate) fn brackets(text: &str, caret: usize) -> Option<(usize, usize)> {
    let is_bracket = |c: char| "(){}[]".contains(c);
    let at = byte_at(text, caret);
    let after = text[at..].chars().next().is_some_and(is_bracket);
    let before = text[..at].chars().next_back().is_some_and(is_bracket);
    if !after && !before {
        return None;
    }
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut characters = text.chars().enumerate().peekable();
    let mut found = None;
    while let Some((index, character)) = characters.next() {
        match character {
            '/' if characters.peek().is_some_and(|next| next.1 == '/') => {
                while characters.next_if(|next| next.1 != '\n').is_some() {}
            }
            '/' if characters.peek().is_some_and(|next| next.1 == '*') => {
                characters.next();
                let mut star = false;
                for (_, next) in characters.by_ref() {
                    if star && next == '/' {
                        break;
                    }
                    star = next == '*';
                }
            }
            '"' | '\'' => {
                // A text ends with its line at the latest.
                while let Some((_, next)) = characters.next_if(|next| next.1 != '\n') {
                    if next == '\\' {
                        characters.next();
                    } else if next == character {
                        break;
                    }
                }
            }
            '(' | '[' | '{' => open.push((character, index)),
            ')' | ']' | '}' => {
                let Some((opened, start)) = open.pop() else {
                    continue;
                };
                if !matches!((opened, character), ('(', ')') | ('[', ']') | ('{', '}')) {
                    return None;
                }
                // What follows the caret wins over what is before it.
                if after && (start == caret || index == caret) {
                    return Some((start, index));
                }
                if before && (start + 1 == caret || index + 1 == caret) {
                    found = Some((start, index));
                    if !after {
                        return found;
                    }
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_go_on_and_off_again() {
        let text = "void f() {\n  int é;\n\n    g();\n}";
        let (on, range) = toggle_comment(text, 13, 28, "//");
        assert_eq!(on, "void f() {\n  // int é;\n\n  //   g();\n}");
        let (off, _) = toggle_comment(&on, range.0, range.1, "//");
        assert_eq!(off, text);
        let (on, caret) = toggle_comment("  x();", 4, 4, "//");
        assert_eq!((on.as_str(), caret), ("  // x();", (7, 7)));
        let (off, caret) = toggle_comment(&on, 7, 7, "//");
        assert_eq!((off.as_str(), caret), ("  x();", (4, 4)));
    }

    #[test]
    fn lines_move_repeat_and_go() {
        let text = "a\nbb\nccc";
        let up = move_lines(text, 3, 3, true);
        assert_eq!(up, Some(("bb\na\nccc".into(), (1, 1))));
        let down = move_lines(text, 3, 3, false);
        assert_eq!(down, Some(("a\nccc\nbb".into(), (7, 7))));
        assert_eq!(move_lines(text, 0, 0, true), None);
        assert_eq!(move_lines(text, 6, 6, false), None);
        let twice = duplicate_lines(text, 3, 3);
        assert_eq!(twice, ("a\nbb\nbb\nccc".into(), (6, 6)));
        assert_eq!(delete_lines(text, 3, 3), ("a\nccc".into(), (2, 2)));
        assert_eq!(delete_lines(text, 6, 6), ("a\nbb".into(), (2, 2)));
        assert_eq!(delete_lines("only", 1, 1), (String::new(), (0, 0)));
    }

    #[test]
    fn blocks_are_found_outside_comments_and_texts() {
        let text =
            "void f() { // {\n if (x) {\n '{'; \"}\\\"{\"; /* {\n */\n }\n}\nint a[] = {1};\n}";
        let found: Vec<_> = blocks(text).into_iter().collect();
        assert_eq!(found, [(0, 5), (1, 4)]);
        assert!(blocks("é \"\\").is_empty());
    }

    #[test]
    fn brackets_find_their_partner() {
        let text = "f(\")\", '(', /* } */ [1]) // (\n{ }";
        assert_eq!(brackets(text, 1), Some((1, 23)));
        assert_eq!(brackets(text, 2), Some((1, 23)));
        assert_eq!(brackets(text, 24), Some((1, 23)));
        assert_eq!(brackets(text, 22), Some((20, 22)));
        assert_eq!(brackets(text, 30), Some((30, 32)));
        assert_eq!(brackets(text, 0), None);
        assert_eq!(brackets("(]", 0), None);
        assert_eq!(brackets("((", 0), None);
    }
}
