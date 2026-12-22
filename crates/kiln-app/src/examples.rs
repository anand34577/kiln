//! The examples that come with the installed libraries and the board.

use std::path::PathBuf;

use egui::{vec2, Align2, CornerRadius, FontId, ScrollArea, Sense, Ui};
use kiln_build::Example;

use crate::{
    app::{AppMessage, KilnApp},
    components::{app_palette, field, text_at, text_button, ButtonKind},
    dialogs::dialog,
    panels::hint,
    theme::{RADIUS_XS, SPACE_SM, TEXT_BODY, TEXT_META},
};

const ROW: f32 = 28.0;

#[derive(Default)]
pub(crate) struct Examples {
    pub open: bool,
    query: String,
    pub loading: bool,
    found: Vec<Example>,
    error: Option<String>,
}

impl KilnApp {
    pub(crate) fn open_examples(&mut self) {
        self.examples = Examples {
            open: true,
            loading: true,
            ..Default::default()
        };
        self.dialog_focus = true;
        let backend = kiln_build::ArduinoBackend::new(
            self.settings.arduino_cli.clone(),
            self.settings.additional_board_urls.clone(),
        );
        let board = self.current_target().ok().and_then(|target| target.fqbn);
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let found = backend.examples(board.as_deref()).await;
            let found = found.map_err(|error| error.to_string());
            let _ = sender.send(AppMessage::Examples(found));
        });
    }

    pub(crate) fn examples_found(&mut self, found: Result<Vec<Example>, String>) {
        self.examples.loading = false;
        match found {
            Ok(found) => self.examples.found = found,
            Err(error) => self.examples.error = Some(error),
        }
    }

    /// Open a copy, so that the library's own example stays as it is.
    pub(crate) fn open_example(&mut self, example: &Example) {
        let parent = self.example_folder();
        let copied = kiln_project::Project::copy_sketch(&example.path, &parent)
            .map_err(anyhow::Error::from)
            .and_then(|project| {
                let place = project.root().display().to_string();
                self.open_project(project).map(|()| place)
            });
        match copied {
            Ok(place) => {
                self.status = format!("Copied the example to {place}");
                self.examples.open = false;
            }
            Err(error) => self.examples.error = Some(error.to_string()),
        }
    }

    pub(crate) fn example_folder(&self) -> PathBuf {
        let sketchbook = self.settings.sketchbook.clone();
        sketchbook
            .or_else(kiln_core::default_sketchbook)
            .unwrap_or_else(|| PathBuf::from(&self.new_project_parent))
    }

    pub(crate) fn show_examples(&mut self, ui: &mut Ui) {
        let mut chosen = None;
        let mut done = false;
        let height = (ui.ctx().content_rect().height() - 280.0).clamp(140.0, 380.0);
        let closed = dialog(
            ui,
            "examples",
            "Examples",
            560.0,
            self,
            |ui, app| {
                let colors = app_palette(ui);
                let hints = "Search libraries and examples";
                let query = field(ui, &mut app.examples.query, hints, f32::INFINITY);
                if std::mem::take(&mut app.dialog_focus) {
                    query.request_focus();
                }
                ui.add_space(SPACE_SM);
                if app.examples.loading {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0).color(colors.muted));
                        hint(ui, "Asking the Arduino CLI…");
                    });
                }
                let query = app.examples.query.to_lowercase();
                let words: Vec<&str> = query.split_whitespace().collect();
                let fits = |example: &&Example| {
                    let text = format!("{} {}", example.library, example.name).to_lowercase();
                    words.iter().all(|word| text.contains(word))
                };
                let shown: Vec<&Example> = app.examples.found.iter().filter(fits).collect();
                let nothing = shown.is_empty() && !app.examples.loading;
                if nothing && app.examples.error.is_none() {
                    hint(
                        ui,
                        "No example matches. Installing a library adds its examples.",
                    );
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                ScrollArea::vertical()
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show_rows(ui, ROW, shown.len(), |ui, range| {
                        for example in &shown[range] {
                            if example_row(ui, example) {
                                chosen = Some((*example).clone());
                            }
                        }
                    });
                if let Some(error) = &app.examples.error {
                    ui.colored_label(colors.error, error);
                }
                ui.add_space(SPACE_SM);
                let folder = app.example_folder();
                hint(ui, &format!("A copy is put in {}.", folder.display()));
            },
            |ui, _| {
                done = text_button(ui, "Close", ButtonKind::Secondary, true).clicked();
            },
        );
        if let Some(example) = chosen {
            self.open_example(&example);
        }
        if closed || done {
            self.examples.open = false;
        }
    }
}

fn example_row(ui: &mut Ui, example: &Example) -> bool {
    let colors = app_palette(ui);
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        let label = format!("{}, {}", example.name, example.library);
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_XS), colors.surface_hover);
    }
    text_at(
        ui.painter(),
        rect.left_center() + vec2(8.0, 0.0),
        Align2::LEFT_CENTER,
        &example.name,
        FontId::proportional(TEXT_BODY),
        colors.text,
        rect.width() * 0.6,
    );
    text_at(
        ui.painter(),
        rect.right_center() - vec2(8.0, 0.0),
        Align2::RIGHT_CENTER,
        &example.library,
        FontId::proportional(TEXT_META),
        colors.muted,
        rect.width() * 0.35,
    );
    response.clicked()
}
