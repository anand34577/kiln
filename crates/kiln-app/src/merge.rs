//! Files where Git could not join two versions by itself.

use egui::{Align, Frame, Layout, Margin, RichText, Ui};

use crate::{
    app::KilnApp,
    components::{app_palette, text_button, ButtonKind},
    theme::{SPACE_SM, TEXT_BODY},
};

/// One place with two versions, as byte positions in the file.
#[derive(Debug, Eq, PartialEq)]
struct Clash {
    all: std::ops::Range<usize>,
    mine: std::ops::Range<usize>,
    theirs: std::ops::Range<usize>,
    /// Counted from 1.
    line: usize,
}

#[derive(Clone, Copy)]
enum Keep {
    Mine,
    Theirs,
    Both,
}

/// Every complete conflict that Git marked in the text.
fn clashes(text: &str) -> Vec<Clash> {
    let (mut found, mut at) = (Vec::new(), 0);
    // Where the conflict starts, its line, and the ends of the parts so far.
    let mut open: Option<(usize, usize, usize)> = None;
    let mut mine_end = None;
    let mut middle = None;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let next = at + line.len();
        let mark = |mark: &str| {
            line.strip_prefix(mark)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\r', '\n']))
        };
        if mark("<<<<<<<") {
            (open, mine_end, middle) = (Some((at, index + 1, next)), None, None);
        } else if mark("|||||||") && open.is_some() {
            // The common version, which some settings add. Nobody keeps it.
            mine_end = Some(at);
        } else if mark("=======") && open.is_some() && middle.is_none() {
            mine_end = mine_end.or(Some(at));
            middle = Some(next);
        } else if mark(">>>>>>>") {
            if let (Some((start, line, mine)), Some(end), Some(theirs)) =
                (open.take(), mine_end, middle)
            {
                found.push(Clash {
                    all: start..next,
                    mine: mine..end,
                    theirs: theirs..at,
                    line,
                });
            }
        }
        at = next;
    }
    found
}

fn settle(text: &str, clash: &Clash, keep: Keep) -> String {
    let (mine, theirs) = (&text[clash.mine.clone()], &text[clash.theirs.clone()]);
    let kept = match keep {
        Keep::Mine => mine.to_owned(),
        Keep::Theirs => theirs.to_owned(),
        Keep::Both => format!("{mine}{theirs}"),
    };
    format!(
        "{}{kept}{}",
        &text[..clash.all.start],
        &text[clash.all.end..]
    )
}

impl KilnApp {
    /// A strip above the code while the file has conflicts from Git.
    pub(crate) fn show_merge_bar(&mut self, ui: &mut Ui) {
        // A quick look first: this runs on every frame.
        if !self.editor_text.contains("<<<<<<<") {
            return;
        }
        let found = clashes(&self.editor_text);
        // The one at the caret, or the next below it, or the first.
        let Some(clash) = found
            .iter()
            .rev()
            .find(|clash| clash.line <= self.cursor_line)
            .filter(|clash| {
                let lines = self.editor_text[clash.all.clone()].lines().count();
                self.cursor_line < clash.line + lines
            })
            .or_else(|| found.iter().find(|clash| clash.line > self.cursor_line))
            .or(found.first())
        else {
            return;
        };
        let colors = app_palette(ui);
        let (mut keep, mut go) = (None, None);
        Frame::new()
            .fill(colors.surface)
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    let count = match found.len() {
                        1 => "1 place has two versions".to_owned(),
                        count => format!("{count} places have two versions"),
                    };
                    ui.label(RichText::new(count).size(TEXT_BODY).color(colors.warning))
                        .on_hover_text(
                            "Git could not join these changes. Choose what to keep in each place.",
                        );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (label, choice, tip) in [
                            ("Keep both", Keep::Both, "Your lines, then the other lines"),
                            (
                                "Keep theirs",
                                Keep::Theirs,
                                "The lines from the other branch",
                            ),
                            ("Keep mine", Keep::Mine, "The lines from your branch"),
                        ] {
                            if text_button(ui, label, ButtonKind::Secondary, true)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                keep = Some(choice);
                            }
                        }
                        let label = format!("Go to line {}", clash.line);
                        if text_button(ui, &label, ButtonKind::Quiet, true).clicked() {
                            go = Some(clash.line);
                        }
                    });
                });
            });
        crate::components::hairline(ui);
        if let Some(line) = go {
            self.pending_jump = Some((line, 1));
        }
        if let Some(keep) = keep {
            let before = self.editor_text.clone();
            let line = clash.line;
            self.editor_text = settle(&before, clash, keep);
            self.follow_edit(&before);
            self.commit_editor_text();
            self.pending_jump = Some((line, 1));
            self.status = match found.len() - 1 {
                0 => "Every conflict in this file is settled. Save it, then stage it".into(),
                left => format!("{left} left in this file"),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conflict_can_be_settled_three_ways() {
        let text = "a\n<<<<<<< HEAD\nmine\n||||||| base\nold\n=======\ntheirs\n>>>>>>> other\nb\n";
        let found = clashes(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 2);
        assert_eq!(settle(text, &found[0], Keep::Mine), "a\nmine\nb\n");
        assert_eq!(settle(text, &found[0], Keep::Theirs), "a\ntheirs\nb\n");
        assert_eq!(settle(text, &found[0], Keep::Both), "a\nmine\ntheirs\nb\n");
        assert!(clashes("x\n=======\n>>>>>>> a\n").is_empty());
        assert!(clashes("<<<<<<< a\nx\n").is_empty());
        assert!(clashes("cout <<<<<<<x;\n").is_empty());
    }
}
