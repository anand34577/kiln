//! Differences between two versions of a file, split into hunks that can be
//! taken over or put back one at a time.

use std::ops::Range;

use similar::{ChangeTag, TextDiff};

/// Unchanged lines shown around each change.
const CONTEXT: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineKind {
    Same,
    Removed,
    Added,
}

/// One line of a diff with its number on each side, counted from 1.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    /// The text without its line ending.
    pub text: String,
}

/// Nearby changes with a little of what surrounds them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hunk {
    pub lines: Vec<DiffLine>,
    old: Range<usize>,
    new: Range<usize>,
}

impl Hunk {
    /// The first changed line in the new version, counted from 1.
    pub fn first_line(&self) -> usize {
        let changed = self
            .lines
            .iter()
            .position(|line| line.kind != LineKind::Same)
            .unwrap_or(0);
        self.lines[changed..]
            .iter()
            .find_map(|line| line.new)
            .or_else(|| self.lines[..changed].iter().rev().find_map(|line| line.new))
            .unwrap_or(1)
    }

    /// `from` with only this change made.
    pub fn taken(&self, from: &str, to: &str) -> String {
        splice(from, self.old.clone(), &lines(to)[self.new.clone()])
    }

    /// `to` with only this change put back.
    pub fn undone(&self, from: &str, to: &str) -> String {
        splice(to, self.new.clone(), &lines(from)[self.old.clone()])
    }
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn splice(text: &str, range: Range<usize>, replacement: &[&str]) -> String {
    let mut all = lines(text);
    all.splice(range, replacement.iter().copied());
    all.concat()
}

pub fn hunks(from: &str, to: &str) -> Vec<Hunk> {
    let (old, new) = (lines(from), lines(to));
    let diff = TextDiff::from_slices(&old, &new);
    diff.grouped_ops(CONTEXT)
        .iter()
        .filter_map(|group| {
            let (first, last) = (group.first()?, group.last()?);
            let lines = group
                .iter()
                .flat_map(|op| diff.iter_changes(op))
                .map(|change| DiffLine {
                    kind: match change.tag() {
                        ChangeTag::Equal => LineKind::Same,
                        ChangeTag::Delete => LineKind::Removed,
                        ChangeTag::Insert => LineKind::Added,
                    },
                    old: change.old_index().map(|index| index + 1),
                    new: change.new_index().map(|index| index + 1),
                    text: change.value().trim_end_matches(['\r', '\n']).to_owned(),
                })
                .collect();
            Some(Hunk {
                lines,
                old: first.old_range().start..last.old_range().end,
                new: first.new_range().start..last.new_range().end,
            })
        })
        .collect()
}

/// How many lines were added and removed.
pub fn counts(hunks: &[Hunk]) -> (usize, usize) {
    let count = |kind| {
        hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == kind)
            .count()
    };
    (count(LineKind::Added), count(LineKind::Removed))
}

/// How one line of the new version differs from the old one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineChange {
    Added,
    Modified,
    /// Lines were removed just above this one.
    RemovedAbove,
}

/// A mark for every changed line of `to`, for the editor's gutter.
pub fn line_changes(from: &str, to: &str) -> Vec<(usize, LineChange)> {
    let (old, new) = (lines(from), lines(to));
    let mut marks = Vec::new();
    for op in TextDiff::from_slices(&old, &new).ops() {
        let range = op.new_range();
        match (op.old_range().is_empty(), range.is_empty()) {
            _ if matches!(op, similar::DiffOp::Equal { .. }) => {}
            (_, true) => marks.push((range.start + 1, LineChange::RemovedAbove)),
            (true, _) => marks.extend(range.map(|line| (line + 1, LineChange::Added))),
            (false, _) => marks.extend(range.map(|line| (line + 1, LineChange::Modified))),
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(changes: &[(usize, &str)]) -> String {
        (1..=30)
            .map(|line| {
                changes
                    .iter()
                    .find(|change| change.0 == line)
                    .map_or_else(|| format!("line {line}\n"), |change| change.1.to_owned())
            })
            .collect()
    }

    #[test]
    fn each_hunk_can_be_taken_or_undone_alone() {
        let from = numbered(&[]);
        let to = numbered(&[(3, "three\nand a half\n"), (25, "")]);
        let found = hunks(&from, &to);
        assert_eq!(found.len(), 2);
        assert_eq!(counts(&found), (2, 2));
        assert_eq!(found[0].first_line(), 3);
        let first = numbered(&[(3, "three\nand a half\n")]);
        let second = numbered(&[(25, "")]);
        assert_eq!(found[0].taken(&from, &to), first);
        assert_eq!(found[1].taken(&from, &to), second);
        assert_eq!(found[0].undone(&from, &to), second);
        assert_eq!(found[1].undone(&from, &to), first);
    }

    #[test]
    fn empty_files_missing_newlines_and_windows_endings_survive() {
        for (from, to) in [
            ("", "a\nb"),
            ("a\nb", ""),
            ("a\r\nb", "a\r\nc\r\n"),
            ("x", "x\n"),
        ] {
            let found = hunks(from, to);
            assert_eq!(found.len(), 1, "{from:?} {to:?}");
            assert_eq!(found[0].taken(from, to), to);
            assert_eq!(found[0].undone(from, to), from);
        }
        assert!(hunks("same\n", "same\n").is_empty());
    }

    #[test]
    fn the_gutter_tells_added_changed_and_removed_lines_apart() {
        let marks = line_changes("a\nb\nc\nd\n", "a\nB\nc\nnew\nd\n");
        assert_eq!(marks, [(2, LineChange::Modified), (4, LineChange::Added)]);
        assert_eq!(
            line_changes("a\nb\nc\n", "a\nc\n"),
            [(2, LineChange::RemovedAbove)]
        );
    }
}
