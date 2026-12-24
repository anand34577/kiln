//! Typing in several places at once. The text field knows one caret; the others
//! are kept here, and every key goes to all of them.

use egui::{Event, Key, Modifiers, Ui};

use crate::editor::byte_at;

/// A selection in characters, or a caret when both ends are the same.
pub(crate) type Range = (usize, usize);

enum Action {
    /// One text for all, or one for each.
    Insert(Vec<String>),
    NewLine,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
}

fn action(event: &Event, count: usize) -> Option<Action> {
    Some(match event {
        Event::Text(text) => Action::Insert(vec![text.clone()]),
        Event::Paste(text) => {
            let text = text.replace("\r\n", "\n");
            let lines: Vec<String> = text.lines().map(str::to_owned).collect();
            Action::Insert(if lines.len() == count {
                lines
            } else {
                vec![text]
            })
        }
        Event::Key {
            key,
            pressed: true,
            modifiers: Modifiers::NONE,
            ..
        } => match key {
            Key::Enter => Action::NewLine,
            Key::Tab => Action::Insert(vec!["  ".into()]),
            Key::Backspace => Action::Backspace,
            Key::Delete => Action::Delete,
            Key::ArrowLeft => Action::Left,
            Key::ArrowRight => Action::Right,
            Key::Home => Action::Home,
            Key::End => Action::End,
            _ => return None,
        },
        _ => return None,
    })
}

/// Do the same thing at every caret. `ranges` are in order and do not overlap.
fn apply(text: &str, ranges: &[Range], action: &Action) -> (String, Vec<Range>) {
    let length = text.chars().count();
    let line = |at: usize| {
        let at = byte_at(text, at);
        let start = text[..at].rfind('\n').map_or(0, |found| found + 1);
        let end = text[at..].find('\n').map_or(text.len(), |found| at + found);
        (start, end)
    };
    let count = |bytes: usize| text[..bytes].chars().count();
    let move_to = |to: &dyn Fn(Range) -> usize| {
        let carets = ranges.iter().map(|range| to(*range)).map(|at| (at, at));
        (text.to_owned(), carets.collect())
    };
    match action {
        Action::Left => return move_to(&|(s, e)| if s == e { s.saturating_sub(1) } else { s }),
        Action::Right => return move_to(&|(s, e)| if s == e { (e + 1).min(length) } else { e }),
        Action::Home => return move_to(&|(s, _)| count(line(s).0)),
        Action::End => return move_to(&|(_, e)| count(line(e).1)),
        _ => {}
    }
    let (mut edited, mut carets) = (String::with_capacity(text.len() + 64), Vec::new());
    let (mut copied, mut written) = (0, 0);
    for (index, &(start, end)) in ranges.iter().enumerate() {
        let (start, end) = match action {
            Action::Backspace if start == end => (start.saturating_sub(1), end),
            Action::Delete if start == end => (start, (end + 1).min(length)),
            _ => (start, end),
        };
        let start = start.max(copied);
        let new = match action {
            Action::Insert(texts) => texts[index % texts.len()].clone(),
            Action::NewLine => {
                let line = &text[line(start).0..byte_at(text, start)];
                let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
                format!("\n{}", &line[..indent])
            }
            _ => String::new(),
        };
        edited.push_str(&text[byte_at(text, copied)..byte_at(text, start)]);
        edited.push_str(&new);
        written += start - copied + new.chars().count();
        carets.push((written, written));
        copied = end.max(start);
    }
    edited.push_str(&text[byte_at(text, copied)..]);
    (edited, carets)
}

/// Send this frame's keys to all carets. Returns the new text and the place of
/// the main caret, or nothing when there was no key for them.
pub(crate) fn keys(
    ui: &Ui,
    text: &str,
    main: Range,
    others: &mut Vec<Range>,
) -> Option<(String, Range)> {
    let mut actions = Vec::new();
    let mut leave = false;
    let count = others.len() + 1;
    ui.input_mut(|input| {
        input.events.retain(|event| {
            if let Some(action) = action(event, count) {
                actions.push(action);
                return false;
            }
            match event {
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } => {
                    leave = true;
                    false
                }
                // Other keys that move or change something mean one caret.
                Event::Key {
                    key: Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown,
                    pressed: true,
                    ..
                }
                | Event::Key {
                    key: Key::Z | Key::Y,
                    pressed: true,
                    modifiers: Modifiers { command: true, .. },
                    ..
                }
                | Event::Cut
                | Event::Ime(_) => {
                    leave = true;
                    true
                }
                _ => true,
            }
        });
    });
    let mut result = None;
    let (mut now, mut main) = (text.to_owned(), main);
    for action in &actions {
        let mut ranges = others.clone();
        ranges.push(main);
        ranges.sort_unstable();
        ranges.dedup();
        let at = ranges.iter().position(|range| *range == main).unwrap_or(0);
        let (edited, moved) = apply(&now, &ranges, action);
        main = moved[at];
        *others = moved;
        others.dedup();
        others.retain(|range| *range != main);
        now = edited;
        result = Some(());
    }
    if leave {
        others.clear();
    }
    result.map(|()| (now, main))
}

/// The next place, going round, that has the same text as the selection.
pub(crate) fn next_match(text: &str, main: Range, others: &[Range]) -> Option<Range> {
    let (from, to) = (byte_at(text, main.0), byte_at(text, main.1));
    let needle = &text[from..to];
    if needle.is_empty() {
        return None;
    }
    let taken = |range: &Range| *range == main || others.contains(range);
    let length = main.1 - main.0;
    let around = text[to..]
        .match_indices(needle)
        .map(|(at, _)| to + at)
        .chain(text[..from].match_indices(needle).map(|(at, _)| at));
    around
        .map(|at| text[..at].chars().count())
        .map(|start| (start, start + length))
        .find(|range| !taken(range))
}

/// The whole name around a caret.
pub(crate) fn word_around(text: &str, caret: usize) -> Range {
    let at = byte_at(text, caret);
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let before = text[..at].chars().rev().take_while(word).count();
    let after = text[at..].chars().take_while(word).count();
    (caret - before, caret + after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_caret_types_and_deletes() {
        let text = "é led;\nled = 1;";
        let main = (2, 5);
        let next = next_match(text, main, &[]).unwrap();
        assert_eq!(next, (7, 10));
        assert_eq!(next_match(text, next, &[main]), None);
        let (edited, carets) = apply(text, &[main, next], &Action::Insert(vec!["lamp".into()]));
        assert_eq!(edited, "é lamp;\nlamp = 1;");
        assert_eq!(carets, [(6, 6), (12, 12)]);
        let (edited, carets) = apply(&edited, &carets, &Action::Backspace);
        assert_eq!(edited, "é lam;\nlam = 1;");
        assert_eq!(carets, [(5, 5), (10, 10)]);
        let (edited, carets) = apply(&edited, &carets, &Action::Delete);
        assert_eq!(edited, "é lam\nlam= 1;");
        assert_eq!(carets, [(5, 5), (9, 9)]);
        let (_, carets) = apply(&edited, &carets, &Action::Home);
        assert_eq!(carets, [(0, 0), (6, 6)]);
        let (_, carets) = apply(&edited, &carets, &Action::End);
        assert_eq!(carets, [(5, 5), (13, 13)]);
        let each = Action::Insert(vec!["1".into(), "2".into()]);
        assert_eq!(apply("a\nb", &[(1, 1), (3, 3)], &each).0, "a1\nb2");
        let lines = apply("  a\n b", &[(3, 3), (6, 6)], &Action::NewLine);
        assert_eq!(lines.0, "  a\n  \n b\n ");
    }

    #[test]
    fn a_word_is_found_around_the_caret() {
        assert_eq!(word_around("int led_1;", 6), (4, 9));
        assert_eq!(word_around("a  b", 2), (2, 2));
    }
}
