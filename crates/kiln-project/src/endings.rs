//! Line endings. The editor works with `\n`; a file keeps the endings it has,
//! line by line, so an edit never rewrites lines nobody touched.

/// How the lines of a text end.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Endings {
    #[default]
    Lf,
    Crlf,
    Mixed,
}

impl Endings {
    pub fn of(text: &str) -> Self {
        let all = text.matches('\n').count();
        match text.matches("\r\n").count() {
            0 => Self::Lf,
            windows if windows == all => Self::Crlf,
            _ => Self::Mixed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
            Self::Mixed => "Mixed",
        }
    }
}

fn content(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// Give the edited text, which has `\n` endings, the endings of `old`. Lines
/// that are new end like most of the others.
pub fn restore(old: &str, edited: String) -> String {
    match Endings::of(old) {
        Endings::Lf => return edited,
        Endings::Crlf => return edited.replace('\n', "\r\n"),
        Endings::Mixed => {}
    }
    let before: Vec<&str> = old.split_inclusive('\n').collect();
    let after: Vec<&str> = edited.split_inclusive('\n').collect();
    let windows = |line: &str| line.ends_with("\r\n");
    let usual = before.iter().filter(|line| windows(line)).count() * 2 >= before.len();
    let same = |pair: &(&&str, &&str)| content(pair.0) == content(pair.1);
    let head = before.iter().zip(&after).take_while(same).count();
    let room = before.len().min(after.len()) - head;
    let tail = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(room)
        .take_while(same)
        .count();
    let mut text = String::with_capacity(edited.len() + after.len());
    for (index, line) in after.iter().enumerate() {
        let source = if index >= after.len() - tail {
            Some(before.len() - (after.len() - index))
        } else {
            (index < before.len() - tail).then_some(index)
        };
        let Some(body) = line.strip_suffix('\n') else {
            text.push_str(line);
            continue;
        };
        text.push_str(body);
        let known = source
            .map(|at| before[at])
            .filter(|line| line.ends_with('\n'));
        text.push_str(if known.map_or(usual, windows) {
            "\r\n"
        } else {
            "\n"
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_leaves_the_endings_of_other_lines_alone() {
        let old = "one\r\ntwo\nthree\nfour\r\n";
        assert_eq!(Endings::of(old), Endings::Mixed);
        let edit = |text: &str| restore(old, text.to_owned());
        assert_eq!(edit("one\ntwo\nthree\nfour\n"), old);
        assert_eq!(
            edit("one\ntwo!\nthree\nfour\n"),
            "one\r\ntwo!\nthree\nfour\r\n"
        );
        assert_eq!(edit("one\nthree\nfour\n"), "one\r\nthree\nfour\r\n");
        assert_eq!(
            edit("one\ntwo\nnew\nthree\nfour\n"),
            "one\r\ntwo\nnew\r\nthree\nfour\r\n"
        );
        assert_eq!(
            edit("one\ntwo\nthree\nfour\nx"),
            "one\r\ntwo\nthree\nfour\r\nx"
        );
        assert_eq!(edit(""), "");
        assert_eq!(restore("a\r\nb\r\n", "a\nc\n".into()), "a\r\nc\r\n");
        assert_eq!(restore("a\nb\n", "a\nc\n".into()), "a\nc\n");
    }
}
