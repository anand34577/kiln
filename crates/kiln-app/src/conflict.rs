//! Saving, and what to do when another program changed the same file.

use std::path::PathBuf;

use egui::{RichText, ScrollArea, Ui};
use kiln_project::diff::{hunks, Hunk};

use crate::{
    app::KilnApp,
    components::{app_palette, inset, text_button, ButtonKind},
    dialogs::dialog,
    panels::hint,
    review::diff_lines,
    theme::SPACE_SM,
    views::slashed,
};

/// Longest comparison drawn.
const MAX_HUNKS: usize = 40;

/// One file with two newer versions: the one on disk and the one being edited.
pub(crate) struct Conflict {
    pub path: PathBuf,
    hunks: Vec<Hunk>,
}

impl KilnApp {
    /// Save every changed file before something reads them from disk. False,
    /// with the reason on screen, when that did not work.
    pub(crate) fn save_first(&mut self) -> bool {
        match self.save_changes() {
            Ok(()) => true,
            Err(error) => {
                self.save_failed(&error.to_string());
                false
            }
        }
    }

    /// Ask about a conflict, or say why a file could not be saved.
    pub(crate) fn save_failed(&mut self, error: &str) {
        let found = self.editors.lock().ok().and_then(|editors| {
            let path = editors.conflict()?;
            let mine = editors.text(&path)?;
            Some((path, mine))
        });
        let theirs = found.and_then(|(path, mine)| {
            let disk = self.project.as_ref()?.read_file(&path).ok()?;
            Some(Conflict {
                hunks: hunks(&disk, &mine),
                path,
            })
        });
        self.error = theirs.is_none().then(|| error.to_owned());
        if theirs.is_some() {
            self.transition = None;
            self.pending_close = None;
            self.status = "Two versions of a file".into();
        }
        self.conflict = theirs;
    }

    pub(crate) fn save_all(&mut self) {
        if self.save_first() {
            self.git.touch();
            self.status = "Saved all files".into();
            self.error = None;
        }
    }

    pub(crate) fn save_active(&mut self) {
        if self.save_now() {
            self.format_saved();
        }
    }

    pub(crate) fn save_now(&mut self) -> bool {
        let Some(path) = self.active_file.clone() else {
            return false;
        };
        let saved = match self.editors.lock() {
            Ok(mut editors) => editors.save(&path).map_err(|error| error.to_string()),
            Err(_) => Err("The editor is unavailable.".into()),
        };
        match saved {
            Ok(()) => {
                self.sync_active_editor();
                self.git.touch();
                self.status = format!("Saved {}", slashed(&path));
                self.error = None;
            }
            Err(error) => {
                self.save_failed(&error);
                return false;
            }
        }
        true
    }

    /// Write the open file somewhere else and keep editing the original.
    pub(crate) fn save_copy(&mut self) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(place) = rfd::FileDialog::new()
            .set_title("Save a copy")
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        let text = self
            .editors
            .lock()
            .ok()
            .and_then(|editors| editors.text(&path));
        match kiln_core::write_project_file(&place, text.unwrap_or_default().as_bytes()) {
            Ok(()) => {
                self.status = format!("Saved a copy as {}", place.display());
                self.error = None;
                self.refresh_files();
            }
            Err(error) => {
                self.error = Some(format!(
                    "Could not save the copy. {}",
                    kiln_core::text::plain_io(&error)
                ));
            }
        }
    }

    pub(crate) fn show_conflict_dialog(&mut self, ui: &mut Ui) {
        let Some(conflict) = self.conflict.take() else {
            return;
        };
        let name = slashed(&conflict.path);
        let mut mine = None;
        let choose = &mut mine;
        let height = (ui.ctx().content_rect().height() - 330.0).clamp(120.0, 360.0);
        let closed = dialog(
            ui,
            "conflict-dialog",
            "This file was changed twice",
            640.0,
            self,
            |ui, app| {
                ui.label(format!(
                    "Another program changed {name} while you were editing it. Choose which version to keep."
                ));
                ui.add_space(SPACE_SM);
                hint(
                    ui,
                    "Red lines are only on disk. Green lines are only in your version.",
                );
                ui.add_space(SPACE_SM);
                let colors = app_palette(ui);
                inset(ui, |ui| {
                    ScrollArea::both()
                        .id_salt("conflict-lines")
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (index, hunk) in conflict.hunks.iter().take(MAX_HUNKS).enumerate() {
                                if index > 0 {
                                    ui.label(RichText::new("…").color(colors.muted));
                                }
                                diff_lines(ui, &colors, hunk);
                            }
                            if conflict.hunks.is_empty() {
                                hint(ui, "Both versions are the same now.");
                            }
                        });
                });
                app.dialog_error_line(ui);
            },
            |ui, _| {
                if text_button(ui, "Keep mine", ButtonKind::Primary, true).clicked() {
                    *choose = Some(Some(true));
                }
                if text_button(ui, "Use the version on disk", ButtonKind::Secondary, true).clicked()
                {
                    *choose = Some(Some(false));
                }
                if text_button(ui, "Cancel", ButtonKind::Quiet, true).clicked() {
                    *choose = Some(None);
                }
            },
        );
        match mine {
            Some(Some(mine)) => self.settle_conflict(conflict, mine),
            Some(None) => {}
            None if closed => {}
            None => self.conflict = Some(conflict),
        }
    }

    pub(crate) fn settle_conflict(&mut self, conflict: Conflict, mine: bool) {
        let settled = match self.editors.lock() {
            Ok(mut editors) => {
                let result = if mine {
                    editors.overwrite(&conflict.path)
                } else {
                    editors.take_disk(&conflict.path)
                };
                result.map_err(|error| error.to_string())
            }
            Err(_) => Err("The editor is unavailable.".into()),
        };
        if let Err(error) = settled {
            self.dialog_error = Some(error);
            self.conflict = Some(conflict);
            return;
        }
        if !mine && self.active_file.as_ref() == Some(&conflict.path) {
            self.sync_active_editor();
        }
        self.git.touch();
        self.status = if mine {
            format!("Saved your version of {}", slashed(&conflict.path))
        } else {
            format!(
                "Now showing {} from disk. Undo brings your version back.",
                slashed(&conflict.path)
            )
        };
    }
}
