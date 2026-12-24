//! Boards and libraries, managed through Arduino CLI.

use egui::{pos2, vec2, Align, Align2, FontId, Label, Layout, RichText, ScrollArea, Ui};
use kiln_build::{
    packages::{Catalog, Operation},
    ArduinoBackend,
};

use crate::{
    app::{AppMessage, KilnApp},
    components::{app_palette, field, segmented, submitted, text_at, text_button, ButtonKind},
    dialogs::dialog,
    panels::hint,
    theme::{SPACE_SM, TEXT_BODY, TEXT_SMALL},
};

#[derive(Default)]
pub(crate) struct Packages {
    pub open: bool,
    pub running: bool,
    pub install_job: Option<u64>,
    pub failed: bool,
    pub output: String,
    catalog: Catalog,
    query: String,
    /// What the output on screen came from.
    pub shown: Option<Operation>,
    pending: Option<(Operation, String)>,
}

impl Packages {
    pub(crate) fn libraries_open(&self) -> bool {
        self.open && self.catalog == Catalog::Libraries
    }

    pub(crate) fn boards_open(&self) -> bool {
        self.open && self.catalog == Catalog::Boards
    }

    pub(crate) fn changed_installation(&self) -> bool {
        matches!(self.shown, Some(Operation::Install | Operation::Remove))
    }

    #[cfg(test)]
    pub(crate) fn preview_libraries(&mut self) {
        self.catalog = Catalog::Libraries;
        self.shown = Some(Operation::Search);
        self.query = "Adafruit".into();
        self.output = serde_json::json!({"libraries": [
            {"name": "Adafruit NeoPixel", "latest": {"version": "1.15.0", "sentence": "Drive addressable RGB LEDs"}},
            {"name": "Adafruit GFX Library", "latest": {"version": "1.12.0", "sentence": "Graphics primitives for embedded displays"}},
            {"name": "Adafruit BusIO", "latest": {"version": "1.17.0", "sentence": "Shared I²C and SPI device interfaces"}}
        ]}).to_string();
    }
}

/// A package parsed out of the command's output.
#[derive(Debug, Eq, PartialEq)]
struct Entry {
    id: String,
    detail: String,
}

impl KilnApp {
    pub(crate) fn setup_board(&mut self, ui: &mut Ui) {
        let Some(core) = kiln_build::catalog::core(&self.selected_board) else {
            return;
        };
        if self
            .tools
            .iter()
            .any(|(name, _, exe)| *name == "Arduino CLI" && exe.is_none())
        {
            hint(
                ui,
                "Install Kiln with the starter kit, or select Arduino CLI in Preferences.",
            );
            if text_button(ui, "Preferences", ButtonKind::Secondary, true).clicked() {
                self.open_settings();
            }
            return;
        }
        if core == kiln_build::catalog::ESP_CORE {
            hint(ui, "One download for the ESP32 family. Allow several GB for compilers and board libraries.");
        }
        if let Some(url) = kiln_build::catalog::index(&core) {
            hint(
                ui,
                &format!("Downloads from {}", url.split('/').nth(2).unwrap_or(url)),
            );
        }
        if text_button(
            ui,
            &format!("Install support · {core}"),
            ButtonKind::Secondary,
            !self.busy && !self.agent_busy && !self.packages.running,
        )
        .clicked()
        {
            self.install_board_support();
        }
    }
    /// Get what the selected board needs. Opens the list, which shows progress.
    pub(crate) fn install_board_support(&mut self) {
        self.packages.open = true;
        self.packages.catalog = Catalog::Boards;
        if let Some(core) = kiln_build::catalog::core(&self.selected_board) {
            self.run_package_command(Operation::Install, core);
        }
    }

    pub(crate) fn open_packages(&mut self) {
        self.open_catalog(Catalog::Boards);
    }

    pub(crate) fn open_libraries(&mut self) {
        self.open_catalog(Catalog::Libraries);
    }

    fn open_catalog(&mut self, catalog: Catalog) {
        self.packages.open = true;
        self.dialog_focus = true;
        if self.packages.running {
            return;
        }
        if self.packages.catalog != catalog || self.packages.shown.is_none() {
            self.packages.catalog = catalog;
            self.packages.shown = None;
            self.packages.query.clear();
            self.packages.output.clear();
            self.run_package_command(Operation::List, String::new());
        }
    }

    /// Search for the library that provides a missing header.
    pub(crate) fn find_library(&mut self, name: &str) {
        self.packages.open = true;
        if self.packages.running {
            return;
        }
        self.packages.catalog = Catalog::Libraries;
        self.packages.query = name.to_owned();
        self.run_package_command(Operation::Search, name.to_owned());
    }

    pub(crate) fn show_packages(&mut self, ui: &mut Ui) {
        if self.packages.shown.is_none() {
            self.run_package_command(Operation::List, String::new());
        }
        let window = ui.ctx().content_rect().height();
        let title = if self.packages.catalog == Catalog::Libraries {
            "Library Manager"
        } else {
            "Boards Manager"
        };
        let closed = dialog(
            ui,
            "packages",
            title,
            704.0,
            self,
            |ui, app| {
                let idle = !app.packages.running && !app.busy && !app.agent_busy;
                ui.add_enabled_ui(idle, |ui| app.package_controls(ui));
                ui.add_space(SPACE_SM);
                ui.allocate_ui(
                    vec2(ui.available_width(), (window - 280.0).clamp(140.0, 340.0)),
                    |ui| {
                        ui.set_min_size(ui.available_size());
                        app.package_results(ui, idle);
                    },
                );
                app.package_confirmation(ui, idle);
            },
            |ui, app| {
                if text_button(ui, "Done", ButtonKind::Secondary, true).clicked() {
                    app.packages.open = false;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let idle = !app.packages.running && !app.busy && !app.agent_busy;
                    if text_button(ui, "Update index", ButtonKind::Quiet, idle)
                        .on_hover_text("Fetch the latest list of packages")
                        .clicked()
                    {
                        app.run_package_command(Operation::Refresh, String::new());
                    }
                });
            },
        );
        if closed {
            self.packages.open = false;
        }
        if !self.packages.open {
            self.packages.pending = None;
        }
    }

    fn package_controls(&mut self, ui: &mut Ui) {
        let mut run = None;
        ui.spacing_mut().item_spacing.x = SPACE_SM;
        let catalogs = [
            (Catalog::Boards, "Boards"),
            (Catalog::Libraries, "Libraries"),
        ];
        if segmented(ui, &catalogs, &mut self.packages.catalog) {
            self.packages.query.clear();
            run = Some(Operation::List);
        }
        ui.add_space(SPACE_SM);
        ui.horizontal(|ui| {
            let hint = match self.packages.catalog {
                Catalog::Boards => "Search boards, for example esp32",
                Catalog::Libraries => "Search libraries, for example Servo",
            };
            let width = ui.available_width() - 168.0;
            let query = field(ui, &mut self.packages.query, hint, width);
            if std::mem::take(&mut self.dialog_focus) {
                query.request_focus();
            }
            let ready = !self.packages.query.trim().is_empty();
            let search = text_button(ui, "Search", ButtonKind::Primary, ready).clicked();
            if ready && (search || submitted(ui, &query)) {
                run = Some(Operation::Search);
            }
            if text_button(ui, "Installed", ButtonKind::Secondary, true).clicked() {
                run = Some(Operation::List);
            }
        });
        if self.packages.catalog == Catalog::Libraries && self.packages.query.is_empty() {
            ui.add_space(SPACE_SM);
            ui.horizontal_wrapped(|ui| {
                for library in ["ArduinoJson", "Adafruit NeoPixel", "Servo"] {
                    if text_button(ui, library, ButtonKind::Quiet, true).clicked() {
                        self.packages.query = library.into();
                        run = Some(Operation::Search);
                    }
                }
            });
        }
        if let Some(operation) = run {
            let query = self.packages.query.trim().to_owned();
            self.run_package_command(operation, query);
        }
    }

    fn package_results(&mut self, ui: &mut Ui, idle: bool) {
        let colors = app_palette(ui);
        if self.packages.shown.is_none() {
            hint(
                ui,
                "Waiting for the Arduino toolchain or the current task to finish.",
            );
            return;
        }
        let state = &mut self.packages;
        if state.running {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(colors.accent));
                ui.label(RichText::new("Running Arduino CLI…").color(colors.text_secondary));
            });
            if let Some(id) = state.install_job {
                ui.label(if state.output.is_empty() {
                    "Updating package indexes…"
                } else {
                    state.output.as_str()
                });
                hint(
                    ui,
                    "You can close this window while installation continues.",
                );
                if text_button(ui, "Cancel installation", ButtonKind::Secondary, true).clicked() {
                    let _ = self.jobs.cancel(id);
                }
            }
            return;
        }
        if state.catalog == Catalog::Boards
            && state.query.trim().to_ascii_lowercase().starts_with("esp32")
            && !self.boards.iter().any(|b| b.id.starts_with("esp32:esp32:"))
            && !state.output.contains("esp32:esp32 ")
            && text_button(
                ui,
                "Install Espressif ESP32 support…",
                ButtonKind::Secondary,
                idle,
            )
            .clicked()
        {
            state.pending = Some((Operation::Install, kiln_build::catalog::ESP_CORE.into()));
        }
        if state.failed {
            ui.label(RichText::new("The command did not finish.").color(colors.error));
            hint(
                ui,
                "Check the name and your network connection. If the package is new, update the index first.",
            );
            ui.add_space(SPACE_SM);
            log(ui, &state.output);
            return;
        }
        let listing = matches!(state.shown, Some(Operation::List | Operation::Search));
        let entries = if listing {
            entries(state.catalog, &state.output)
        } else {
            Vec::new()
        };
        if entries.is_empty() {
            if listing {
                let installed = state.shown == Some(Operation::List);
                hint(
                    ui,
                    if !state.output.trim().is_empty() && !no_results(&state.output) {
                        state.output.as_str()
                    } else if installed {
                        "Nothing installed yet. Search above to add something."
                    } else {
                        "No results. Try a shorter name, or update the index."
                    },
                );
            } else if state.output.trim().is_empty() {
                hint(ui, "Done.");
            } else {
                log(ui, &state.output);
            }
            return;
        }
        let (label, operation) = if state.shown == Some(Operation::List) {
            ("Remove", Operation::Remove)
        } else {
            ("Install", Operation::Install)
        };
        let height = 48.0;
        let list = ScrollArea::vertical()
            .id_salt("package-list")
            .auto_shrink([false, false]);
        crate::components::virtual_rows(ui, list, height, entries.len(), |ui, range| {
            for entry in &entries[range] {
                ui.horizontal(|ui| {
                    ui.set_height(height);
                    let width = (ui.available_width() - 110.0).max(0.0);
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
                    text_at(
                        ui.painter(),
                        pos2(rect.left() + SPACE_SM, rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        &entry.id,
                        FontId::proportional(TEXT_BODY),
                        colors.text,
                        width - SPACE_SM,
                    );
                    text_at(
                        ui.painter(),
                        pos2(rect.left() + SPACE_SM, rect.center().y + 10.0),
                        Align2::LEFT_CENTER,
                        &entry.detail,
                        FontId::proportional(TEXT_SMALL),
                        colors.muted,
                        width - SPACE_SM,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(10.0);
                        if text_button(ui, label, ButtonKind::Secondary, idle).clicked() {
                            state.pending = Some((operation, entry.id.clone()));
                        }
                    });
                });
            }
        });
    }

    /// Installing and removing change the shared Arduino setup, so both ask.
    fn package_confirmation(&mut self, ui: &mut Ui, idle: bool) {
        let Some((operation, id)) = self.packages.pending.clone() else {
            return;
        };
        let colors = app_palette(ui);
        ui.add_space(SPACE_SM);
        crate::components::hairline(ui);
        ui.add_space(SPACE_SM);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            let text = if catalog_is_esp_install(self.packages.catalog, operation, &id) {
                "Install esp32:esp32 from espressif.github.io? Allow several GB for tools and libraries.".to_owned()
            } else if operation == Operation::Install {
                format!("Install {id}? It may download several hundred megabytes of tools.")
            } else {
                format!("Remove {id}? Every sketch on this computer loses access to it.")
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if text_button(ui, operation.label(), ButtonKind::Primary, idle).clicked() {
                    self.run_package_command(operation, id);
                }
                if text_button(ui, "Cancel", ButtonKind::Quiet, true).clicked() {
                    self.packages.pending = None;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(text).color(colors.text)).wrap());
                });
            });
        });
    }

    fn run_package_command(&mut self, operation: Operation, query: String) {
        if self.packages.running || self.busy || self.agent_busy || self.setup.is_preparing() {
            return;
        }
        let esp_install = catalog_is_esp_install(self.packages.catalog, operation, &query);
        if esp_install {
            let url = kiln_build::catalog::index(kiln_build::catalog::ESP_CORE).unwrap();
            if !self.settings.additional_board_urls.iter().any(|v| v == url) {
                self.settings.additional_board_urls.push(url.into());
                self.persist_preferences();
                self.apply_tool_settings();
            }
        }
        let state = &mut self.packages;
        state.running = true;
        state.failed = false;
        state.pending = None;
        state.output.clear();
        state.shown = Some(operation);
        let catalog = state.catalog;
        self.status = "Running Arduino CLI…".into();
        let backend = ArduinoBackend::new(
            self.settings.arduino_cli.clone(),
            self.settings.additional_board_urls.clone(),
        );
        let job = (operation == Operation::Install && catalog == Catalog::Boards)
            .then(|| self.jobs.start(kiln_core::JobKind::Other));
        state.install_job = job.as_ref().map(|j| j.id());
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let result = if operation == Operation::Install && catalog == Catalog::Boards {
                backend.install_core_job(&query, job.clone()).await
            } else if catalog == Catalog::Libraries
                && matches!(operation, Operation::List | Operation::Search)
            {
                backend.library_catalog(operation, &query).await
            } else {
                backend.packages(catalog, operation, &query).await
            }
            .map_err(|error| error.to_string());
            if let Some(job) = job {
                use kiln_core::JobStatus;
                let status = if job.is_cancelled() {
                    JobStatus::Cancelled
                } else if result.is_ok() {
                    JobStatus::Succeeded
                } else {
                    JobStatus::Failed
                };
                job.finish(status, None);
            }
            let _ = sender.send(AppMessage::Package(result));
        });
    }
}
fn catalog_is_esp_install(catalog: Catalog, operation: Operation, query: &str) -> bool {
    catalog == Catalog::Boards
        && operation == Operation::Install
        && query.split('@').next() == Some(kiln_build::catalog::ESP_CORE)
}

fn log(ui: &mut Ui, text: &str) {
    let colors = app_palette(ui);
    ScrollArea::both()
        .id_salt("package-log")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add(
                Label::new(
                    RichText::new(text)
                        .font(FontId::monospace(TEXT_SMALL))
                        .color(colors.text_secondary),
                )
                .extend()
                .selectable(true),
            );
        });
}

fn no_results(output: &str) -> bool {
    let output = output.trim().to_lowercase();
    output.starts_with("no ") && output.lines().count() == 1
}

/// Read the packages out of Arduino CLI's text output. Anything unexpected
/// yields no entries and the caller shows the text itself.
fn entries(catalog: Catalog, output: &str) -> Vec<Entry> {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    match catalog {
        // `arduino:avr  1.8.6  1.8.6  Arduino AVR Boards`
        Catalog::Boards => output
            .lines()
            .filter_map(|line| {
                let (id, rest) = line.trim().split_once(char::is_whitespace)?;
                let parts: Vec<_> = id.split(':').collect();
                (parts.len() == 2 && parts.iter().all(|part| !part.is_empty())).then(|| Entry {
                    id: id.to_owned(),
                    detail: words(rest),
                })
            })
            .collect(),
        Catalog::Libraries => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(output) {
                let installed = json
                    .get("installed_libraries")
                    .and_then(|value| value.as_array());
                let found =
                    installed.or_else(|| json.get("libraries").and_then(|value| value.as_array()));
                return found
                    .into_iter()
                    .flatten()
                    .filter_map(|row| {
                        let details = if installed.is_some() {
                            &row["library"]
                        } else {
                            &row["latest"]
                        };
                        let id = if installed.is_some() {
                            &details["name"]
                        } else {
                            &row["name"]
                        };
                        let id = id.as_str()?.to_owned();
                        let detail = [details["version"].as_str(), details["sentence"].as_str()]
                            .into_iter()
                            .flatten()
                            .filter(|text| !text.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        Some(Entry { id, detail })
                    })
                    .collect();
            }
            // Search prints blocks that start with `Name: "Servo"`.
            let mut found: Vec<Entry> = Vec::new();
            for line in output.lines() {
                if let Some(name) = line.trim().strip_prefix("Name:") {
                    found.push(Entry {
                        id: name.trim().trim_matches('"').to_owned(),
                        detail: String::new(),
                    });
                } else if let Some(text) = line.trim().strip_prefix("Sentence:") {
                    if let Some(entry) = found.last_mut() {
                        entry.detail = words(text);
                    }
                }
            }
            if !found.is_empty() {
                return found;
            }
            // List prints a table; names contain spaces, so use its columns.
            let mut lines = output.lines();
            let Some(column) = lines
                .by_ref()
                .find(|line| line.starts_with("Name"))
                .and_then(|header| header.find("Installed"))
            else {
                return found;
            };
            lines
                .filter_map(|line| {
                    let (name, rest) = (line.get(..column)?.trim(), line.get(column..)?);
                    (!name.is_empty()).then(|| Entry {
                        id: name.to_owned(),
                        detail: words(rest),
                    })
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, detail: &str) -> Entry {
        Entry {
            id: id.into(),
            detail: detail.into(),
        }
    }

    #[test]
    fn board_tables_become_entries() {
        let output =
            "ID          Installed Latest Name\narduino:avr 1.8.6     1.8.7  Arduino AVR Boards\n";
        assert_eq!(
            entries(Catalog::Boards, output),
            [entry("arduino:avr", "1.8.6 1.8.7 Arduino AVR Boards")]
        );
    }

    #[test]
    fn library_search_and_list_become_entries() {
        let search = "Name: \"Servo\"\n  Author: Arduino\n  Sentence: Controls servo motors.\n";
        assert_eq!(
            entries(Catalog::Libraries, search),
            [entry("Servo", "Controls servo motors.")]
        );
        let list =
            "Name            Installed Available Location\nAdafruit NeoPixel 1.12  1.13 user\n";
        // A row wider than its header is not trusted to line up, but it must
        // never panic or split a character.
        let _ = entries(Catalog::Libraries, list);
        let list = "Name              Installed Location\nAdafruit NeoPixel 1.12.0    user\n";
        assert_eq!(
            entries(Catalog::Libraries, list),
            [entry("Adafruit NeoPixel", "1.12.0 user")]
        );
    }

    #[test]
    fn other_text_yields_nothing() {
        assert!(entries(Catalog::Boards, "No platforms matching your search.").is_empty());
        assert!(no_results("No platforms matching your search.\n"));
    }
}
