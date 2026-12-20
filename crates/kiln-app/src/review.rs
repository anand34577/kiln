//! Reviewing what the assistant changed or would like to change.

use egui::{Color32, FontId, Frame, Label, Margin, RichText, ScrollArea, Ui};
use kiln_mcp::{Change, Verdict};
use kiln_project::diff::{counts, hunks, Hunk, LineKind};

use crate::{
    app::KilnApp,
    components::{inset, text_button, ButtonKind},
    panels::hint,
    theme::{semibold, Palette, SPACE_SM, TEXT_BODY, TEXT_SMALL},
    views::slashed,
};

/// Longest diff drawn per file; a whole-file button still covers the rest.
const MAX_HUNKS: usize = 40;

/// An answer to one change, or to one hunk of it.
pub(crate) struct Choice {
    change: usize,
    hunk: Option<usize>,
    verdict: Verdict,
}

impl KilnApp {
    pub(crate) fn refresh_changes(&mut self) {
        self.assistant.changes = self
            .registry
            .as_ref()
            .map(|registry| registry.changes())
            .unwrap_or_default();
    }

    pub(crate) fn settle_change(&mut self, choice: Choice) {
        let Some(registry) = self.registry.clone() else {
            return;
        };
        let Some(change) = self.assistant.changes.get(choice.change) else {
            return;
        };
        match registry.settle(change, choice.hunk, choice.verdict) {
            Ok(()) => self.error = None,
            Err(error) => self.error = Some(error.to_string()),
        }
        self.refresh_changes();
        let gone = self
            .active_file
            .clone()
            .filter(|path| !self.open_paths().contains(path));
        match gone {
            Some(path) => self.close_file(&path),
            None => self.sync_active_editor(),
        }
        self.refresh_files();
    }
}

pub(crate) fn card(
    ui: &mut Ui,
    colors: &Palette,
    changes: &[Change],
    ready: bool,
) -> Option<Choice> {
    let mut choice = None;
    for (index, change) in changes.iter().enumerate() {
        let (accept, reject) = if change.applied {
            ("Keep", "Undo")
        } else {
            ("Apply", "Discard")
        };
        let found = hunks(
            change.before.as_deref().unwrap_or_default(),
            change.after.as_deref().unwrap_or_default(),
        );
        let (added, removed) = counts(&found);
        let what = match (&change.before, &change.after) {
            (None, _) => "New file",
            (_, None) => "Deleted file",
            _ if change.applied => "Changed",
            _ => "Suggested edit",
        };
        ui.push_id(("change", index), |ui| {
            inset(ui, |ui| {
                ui.label(
                    RichText::new(slashed(&change.path))
                        .font(semibold(TEXT_BODY))
                        .color(colors.text),
                );
                hint(ui, &format!("{what}, +{added} −{removed}"));
                ui.horizontal(|ui| {
                    for (label, verdict, kind) in [
                        (accept, Verdict::Accept, ButtonKind::Primary),
                        (reject, Verdict::Reject, ButtonKind::Secondary),
                    ] {
                        if text_button(ui, &format!("{label} all"), kind, ready).clicked() {
                            choice = Some(Choice {
                                change: index,
                                hunk: None,
                                verdict,
                            });
                        }
                    }
                });
                for (number, hunk) in found.iter().take(MAX_HUNKS).enumerate() {
                    ui.add_space(SPACE_SM);
                    ui.push_id(number, |ui| {
                        ScrollArea::horizontal()
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                diff_lines(ui, colors, hunk);
                            });
                        if found.len() > 1 {
                            ui.horizontal(|ui| {
                                for (label, verdict) in
                                    [(accept, Verdict::Accept), (reject, Verdict::Reject)]
                                {
                                    if text_button(ui, label, ButtonKind::Quiet, ready).clicked() {
                                        choice = Some(Choice {
                                            change: index,
                                            hunk: Some(number),
                                            verdict,
                                        });
                                    }
                                }
                            });
                        }
                    });
                }
                if found.len() > MAX_HUNKS {
                    hint(
                        ui,
                        &format!("{} more changes are not shown.", found.len() - MAX_HUNKS),
                    );
                }
            });
        });
    }
    choice
}

/// The lines of one hunk. Scrolls sideways with whatever it is in.
pub(crate) fn diff_lines(ui: &mut Ui, colors: &Palette, hunk: &Hunk) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for line in &hunk.lines {
        let (mark, tone) = match line.kind {
            LineKind::Same => (' ', None),
            LineKind::Added => ('+', Some(colors.success)),
            LineKind::Removed => ('-', Some(colors.error)),
        };
        let row = line.new.or(line.old).unwrap_or(0);
        let fill = tone.map_or(Color32::TRANSPARENT, |tone| tone.gamma_multiply(0.14));
        Frame::new()
            .fill(fill)
            .inner_margin(Margin::symmetric(4, 1))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let text = RichText::new(format!("{row:>4} {mark} {}", line.text))
                    .font(FontId::monospace(TEXT_SMALL))
                    .color(colors.text);
                ui.add(Label::new(text).extend());
            });
    }
}
