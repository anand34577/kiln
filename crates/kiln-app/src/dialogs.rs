//! Modal surfaces: confirmations, forms, preferences, shortcuts and the command
//! palette. They share one frame so titles and buttons never move around.

use std::path::PathBuf;

use egui::{
    pos2, vec2, Align, Align2, CornerRadius, FontId, Frame, Key, Label, Layout, Margin, Modifiers,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
};
use kiln_core::{Density, Theme};
use kiln_project::{
    project::{sketch_name_problem, suggest_sketch_name},
    Project,
};

use crate::{
    app::{Activity, ConsoleTab, FileAction, KilnApp, Transition},
    components::{
        app_palette, combo, field, focus_ring, form_row, hairline, icon_button, inset, keycaps,
        list_row, name, segmented, slider, submitted, text_at, text_button, ButtonKind,
    },
    icons::{self, Icon},
    panels::hint,
    theme::{
        apply_theme, palette, semibold, Palette, RADIUS_LG, RADIUS_SM, SPACE_LG, SPACE_MD,
        SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_META, TEXT_SMALL, TEXT_TITLE,
    },
    views::caption,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum SettingsPage {
    #[default]
    Appearance,
    Build,
    Tools,
    Updates,
    Assistant,
}

impl KilnApp {
    pub(crate) fn open_new_project(&mut self) {
        self.show_new_project = true;
        self.dialog_focus = true;
    }

    pub(crate) fn open_new_file(&mut self) {
        self.new_file_name.clear();
        self.show_new_file_dialog = true;
        self.dialog_focus = true;
    }

    pub(crate) fn show_agent_confirmation(&mut self, ui: &mut Ui) {
        let provider = self
            .agent_config
            .provider((!self.agent_provider.is_empty()).then_some(&self.agent_provider));
        let closed = dialog(
            ui,
            "send-context",
            "Send this to your AI provider?",
            460.0,
            self,
            |ui, app| {
                let colors = app_palette(ui);
                let provider = match &provider {
                    Ok(provider) => provider,
                    Err(error) => {
                        ui.label(RichText::new(error.to_string()).color(colors.error));
                        return;
                    }
                };
                inset(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("{}, {}", provider.display_name(), provider.model))
                            .color(colors.text),
                    );
                    ui.label(
                        RichText::new(&provider.base_url)
                            .font(FontId::monospace(TEXT_SMALL))
                            .color(colors.muted),
                    );
                });
                ui.add_space(SPACE_SM);
                ui.label(
                    "Each request includes the conversation, the open file, the project name, the board and port, the last build and recent serial output. The assistant can also read any other file in this project.",
                );
                if app.agent_mode == kiln_agent::AgentMode::Agent {
                    ui.add_space(SPACE_XS);
                    ui.label(
                        RichText::new(
                            "Agent mode can also change project files and run builds, for up to 20 steps at a time. Uploading, writing to serial and deleting files always ask you first.",
                        )
                        .color(colors.warning),
                    );
                }
                ui.add_space(SPACE_XS);
                hint(
                    ui,
                    "Kiln asks this once per project for each mode and provider.",
                );
            },
            |ui, app| {
                if text_button(ui, "Send", ButtonKind::Primary, provider.is_ok()).clicked() {
                    app.confirm_agent = false;
                    app.agree_and_start_agent();
                }
                if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                    app.confirm_agent = false;
                }
            },
        );
        if closed {
            self.confirm_agent = false;
        }
    }

    fn show_stop_dialog(&mut self, ui: &mut Ui) {
        if !(self.packages.running || self.agent_writing || self.busy) {
            // It finished while the question was open.
            self.transition = None;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let writing = self.writing_board();
        let closed = dialog(
            ui,
            "stop-and-close",
            if writing {
                "Kiln is writing to a board"
            } else {
                "Stop and close Kiln?"
            },
            420.0,
            self,
            |ui, _| {
                ui.label(if writing {
                    "Wait until it is done. Stopping now could leave the board without a working program."
                } else {
                    "A task is still running. Its result is lost if you stop it."
                });
            },
            |ui, app| {
                if !writing
                    && text_button(ui, "Stop and close", ButtonKind::Primary, true).clicked()
                {
                    app.transition = None;
                    app.stop_and_close();
                }
                if text_button(ui, "Keep working", ButtonKind::Secondary, true).clicked() {
                    app.transition = None;
                }
            },
        );
        if closed {
            self.transition = None;
        }
    }

    pub(crate) fn show_transition(&mut self, ui: &mut Ui) {
        if matches!(self.transition, Some(Transition::Stop)) {
            self.show_stop_dialog(ui);
            return;
        }
        let exit = matches!(self.transition, Some(Transition::Exit));
        let mut decision = None;
        let decide = &mut decision;
        let closed = dialog(
            ui,
            "leave-workspace",
            "Save your changes?",
            420.0,
            self,
            |ui, app| {
                ui.label(if exit {
                    "Some files have unsaved changes. They are lost if you close Kiln without saving."
                } else {
                    "Some files have unsaved changes. They are lost if you switch projects without saving."
                });
                app.dialog_error_line(ui);
            },
            |ui, app| {
                if text_button(ui, "Save all", ButtonKind::Primary, true).clicked() {
                    *decide = Some(true);
                }
                if text_button(ui, "Don't save", ButtonKind::Secondary, true).clicked() {
                    *decide = Some(false);
                }
                if text_button(ui, "Cancel", ButtonKind::Quiet, true).clicked() {
                    app.transition = None;
                }
            },
        );
        if closed {
            self.transition = None;
            return;
        }
        let Some(save) = decision else {
            return;
        };
        if save && !self.save_first() {
            self.dialog_error = self.error.take();
            return;
        }
        match self.transition.take() {
            Some(Transition::Exit) => {
                self.exiting = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(Transition::Switch(project)) => {
                if let Err(error) = self.activate_project(project) {
                    self.error = Some(error.to_string());
                }
            }
            Some(Transition::Stop) | None => {}
        }
    }

    pub(crate) fn dialog_error_line(&self, ui: &mut Ui) {
        if let Some(error) = &self.dialog_error {
            ui.add_space(SPACE_SM);
            ui.add(Label::new(RichText::new(error).color(app_palette(ui).error)).wrap());
        }
    }

    pub(crate) fn open_settings(&mut self) {
        if !self.show_settings {
            self.settings_backup = Some(self.settings.clone());
            self.settings_urls = self.settings.additional_board_urls.join("\n");
        }
        self.show_settings = true;
    }

    pub(crate) fn show_settings_dialog(&mut self, ui: &mut Ui) {
        let mut done = None;
        let finish = &mut done;
        let height = (ui.ctx().content_rect().height() - 180.0).clamp(240.0, 400.0);
        let closed = dialog(
            ui,
            "settings-dialog",
            "Preferences",
            680.0,
            self,
            |ui, app| {
                ui.horizontal_top(|ui| {
                    ui.set_height(height);
                    ui.spacing_mut().item_spacing.x = SPACE_LG;
                    ui.vertical(|ui| {
                        ui.set_width(136.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (page, name) in [
                            (SettingsPage::Appearance, "Appearance"),
                            (SettingsPage::Build, "Build"),
                            (SettingsPage::Tools, "Tools"),
                            (SettingsPage::Updates, "Updates"),
                            (SettingsPage::Assistant, "AI assistant"),
                        ] {
                            let selected = app.settings_page == page;
                            let (rect, response) = list_row(ui, 30.0, selected, name);
                            let color = if selected {
                                app_palette(ui).text
                            } else {
                                app_palette(ui).text_secondary
                            };
                            text_at(
                                ui.painter(),
                                pos2(rect.left() + 10.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                name,
                                FontId::proportional(TEXT_BODY),
                                color,
                                rect.width() - 16.0,
                            );
                            if response.clicked() {
                                app.settings_page = page;
                            }
                        }
                    });
                    ui.vertical(|ui| {
                        ScrollArea::vertical()
                            .id_salt(("settings-page", app.settings_page as u8))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width() - 10.0);
                                match app.settings_page {
                                    SettingsPage::Appearance => app.appearance_settings(ui),
                                    SettingsPage::Build => app.build_settings(ui),
                                    SettingsPage::Tools => app.tool_settings(ui),
                                    SettingsPage::Updates => app.update_settings(ui),
                                    SettingsPage::Assistant => app.assistant_settings(ui),
                                }
                            });
                    });
                });
                app.dialog_error_line(ui);
            },
            |ui, _| {
                if text_button(ui, "Save", ButtonKind::Primary, true).clicked() {
                    *finish = Some(true);
                }
                if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                    *finish = Some(false);
                }
            },
        );
        match done.or(closed.then_some(false)) {
            Some(true) => self.save_settings(ui.ctx()),
            Some(false) => {
                if let Some(backup) = self.settings_backup.take() {
                    if self.settings.code_ligatures != backup.code_ligatures {
                        crate::theme::install_fonts(ui.ctx(), backup.code_ligatures);
                    }
                    self.settings = backup;
                    apply_theme(ui.ctx(), self.settings.theme, self.settings.density);
                }
                self.show_settings = false;
            }
            None => {}
        }
    }

    fn save_settings(&mut self, context: &egui::Context) {
        self.settings.additional_board_urls = self
            .settings_urls
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        if let Err(error) = self.settings_store.save(&self.settings) {
            self.dialog_error = Some(error.to_string());
            return;
        }
        let previous = self.settings_backup.take();
        self.show_settings = false;
        self.agent_provider.clone_from(&self.settings.ai_provider);
        self.persist_preferences();
        apply_theme(context, self.settings.theme, self.settings.density);
        self.status = "Preferences saved".into();
        let tools_changed = previous.is_none_or(|previous| {
            let key = |settings: &kiln_core::Settings| {
                (
                    settings.arduino_cli.clone(),
                    settings.platformio.clone(),
                    settings.language_server.clone(),
                    settings.use_language_server,
                    settings.platformio_allow_package_installs,
                    settings.additional_board_urls.clone(),
                )
            };
            key(&previous) != key(&self.settings)
        });
        if tools_changed {
            if let Some(project) = &self.project {
                crate::stamp::forget(project.root());
            }
            self.apply_tool_settings();
        }
    }

    fn appearance_settings(&mut self, ui: &mut Ui) {
        caption(ui, "Workbench theme");
        let mut chosen = self.settings.theme;
        for row in Theme::ALL.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE_SM;
                let width = (ui.available_width() - SPACE_SM * 2.0) / 3.0;
                for &theme in row {
                    theme_tile(ui, theme, theme.label(), width, &mut chosen);
                }
            });
        }
        if chosen != self.settings.theme {
            self.settings.theme = chosen;
            apply_theme(ui.ctx(), chosen, self.settings.density);
        }
        ui.add_space(SPACE_SM);
        form_row(ui, "Editor theme", "Colors for the code editor", |ui| {
            combo("editor-theme", "Editor theme")
                .width(156.0)
                .selected_text(
                    self.settings
                        .editor_theme
                        .map_or("Follow workbench", Theme::label),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.settings.editor_theme, None, "Follow workbench");
                    for theme in Theme::ALL {
                        ui.selectable_value(
                            &mut self.settings.editor_theme,
                            Some(theme),
                            theme.label(),
                        );
                    }
                });
        });
        let theme = self.settings.editor_theme.unwrap_or(self.settings.theme);
        let syntax = crate::theme::syntax_colors(theme);
        Frame::new()
            .fill(palette(theme).canvas)
            .corner_radius(CornerRadius::same(RADIUS_SM))
            .inner_margin(Margin::same(SPACE_MD as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(crate::syntax::highlight_cpp(
                    "void setup() {\n  if (speed != 0) Serial.begin(115200);\n}",
                    &FontId::monospace(TEXT_SMALL),
                    syntax,
                    &mut false,
                ));
            });
        ui.add_space(SPACE_LG);
        form_row(ui, "Density", "Height of rows and controls", |ui| {
            let options = [Density::Comfortable, Density::Compact].map(|d| (d, d.label()));
            if segmented(ui, &options, &mut self.settings.density) {
                apply_theme(ui.ctx(), self.settings.theme, self.settings.density);
            }
        });
        form_row(
            ui,
            "Interface scale",
            "Everything: text, buttons and panels",
            |ui| {
                let colors = app_palette(ui);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_XS;
                    let mut scale = self.settings.ui_scale;
                    slider(ui, "Interface scale", &mut scale, 0.75..=1.5, 0.05, 190.0);
                    ui.label(
                        RichText::new(format!("{:.0}%", scale * 100.0))
                            .size(TEXT_SMALL)
                            .color(colors.text_secondary),
                    );
                    if (scale - self.settings.ui_scale).abs() > f32::EPSILON {
                        // Whole percent steps, so keyboard nudges land cleanly.
                        self.settings.ui_scale = (scale * 100.0).round() / 100.0;
                    }
                });
            },
        );
        form_row(
            ui,
            "Code size",
            "Editor and terminal text. Ctrl and the wheel in the editor change it",
            |ui| {
                slider(
                    ui,
                    "Code size",
                    &mut self.settings.editor_font_size,
                    10.0..=24.0,
                    0.5,
                    190.0,
                );
            },
        );
        form_row(
            ui,
            "Joined symbols",
            "Draw pairs such as != and -> as one sign",
            |ui| {
                let options = [(false, "Off"), (true, "On")];
                if segmented(ui, &options, &mut self.settings.code_ligatures) {
                    crate::theme::install_fonts(ui.ctx(), self.settings.code_ligatures);
                }
            },
        );
        form_row(
            ui,
            "Format on save",
            "Tidy C and C++ files. Needs clangd",
            |ui| {
                let options = [(false, "Off"), (true, "On")];
                segmented(ui, &options, &mut self.settings.format_on_save);
            },
        );
    }

    fn assistant_settings(&mut self, ui: &mut Ui) {
        let selected = self
            .agent_config
            .providers
            .iter()
            .find(|provider| provider.id == self.settings.ai_provider);
        caption(ui, "Provider");
        if self.agent_config.providers.is_empty() {
            crate::panels::hint(
                ui,
                "Add a hosted model or a model running on this computer.",
            );
        } else {
            combo("preferred-ai-provider", "AI provider")
                .selected_text(
                    selected.map_or("Default provider", |provider| provider.display_name()),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.settings.ai_provider,
                        String::new(),
                        "Default provider",
                    );
                    for provider in &self.agent_config.providers {
                        ui.selectable_value(
                            &mut self.settings.ai_provider,
                            provider.id.clone(),
                            provider.display_name(),
                        );
                    }
                });
        }
        ui.add_space(SPACE_MD);
        let label = if self.agent_config.providers.is_empty() {
            "Add AI provider…"
        } else {
            "Manage providers and keys…"
        };
        if text_button(ui, label, ButtonKind::Primary, !self.agent_busy).clicked() {
            self.open_providers();
        }
        ui.add_space(SPACE_MD);
        caption(ui, "Modes");
        let colors = app_palette(ui);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            let width = (ui.available_width() - 2.0 * SPACE_SM) / 3.0;
            for (icon, name, use_case) in [
                (Icon::Search, "Ask", "Understand code and diagnostics"),
                (Icon::File, "Edit", "Prepare changes for review"),
                (Icon::Play, "Agent", "Build, test and request approval"),
            ] {
                Frame::new()
                    .fill(colors.sunken)
                    .stroke(Stroke::new(1.0, colors.border))
                    .corner_radius(CornerRadius::same(RADIUS_SM))
                    .inner_margin(Margin::same(SPACE_SM as i8))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(width - 2.0 * SPACE_SM - 2.0, 60.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.horizontal(|ui| {
                                    let (rect, _) =
                                        ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                    icons::paint(ui.painter(), icon, rect, colors.accent);
                                    ui.label(
                                        RichText::new(name)
                                            .font(semibold(TEXT_SMALL))
                                            .color(colors.text),
                                    );
                                });
                                ui.add_space(SPACE_XS);
                                crate::panels::hint(ui, use_case);
                            },
                        );
                    });
            }
        });
    }

    fn build_settings(&mut self, ui: &mut Ui) {
        form_row(
            ui,
            "Compiler warnings",
            "How much the compiler reports",
            |ui| {
                combo("warnings-level", "Compiler warnings")
                    .width(120.0)
                    .selected_text(warning_name(&self.settings.warning_level))
                    .show_ui(ui, |ui| {
                        for level in ["none", "default", "more", "all"] {
                            ui.selectable_value(
                                &mut self.settings.warning_level,
                                level.to_string(),
                                warning_name(level),
                            );
                        }
                    });
            },
        );
        form_row(
            ui,
            "Verbose output",
            "Show every command the toolchain runs",
            |ui| {
                let check = egui::Checkbox::without_text(&mut self.settings.verbose_build);
                let check = ui.add(check);
                name(ui, &check, "Verbose output");
            },
        );
        form_row(ui, "Parallel jobs", "0 uses every processor core", |ui| {
            let jobs = ui.add_sized(
                [64.0, ui.spacing().interact_size.y],
                egui::DragValue::new(&mut self.settings.build_jobs).range(0..=64),
            );
            name(ui, &jobs, "Parallel jobs");
        });
        form_row(
            ui,
            "Allow PlatformIO builds",
            "PlatformIO downloads platforms, toolchains and libraries into your user folder when it builds.",
            |ui| {
                let allowed = &mut self.settings.platformio_allow_package_installs;
                let check = ui.add(egui::Checkbox::without_text(allowed));
                name(ui, &check, "Allow PlatformIO builds");
            },
        );
    }

    fn tool_settings(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let tools = self.tools.clone();
        let mut install_clangd = false;
        for (index, path) in [
            &mut self.settings.arduino_cli,
            &mut self.settings.platformio,
            &mut self.settings.language_server,
        ]
        .into_iter()
        .enumerate()
        {
            let (tool, checked, found) = &tools[index];
            caption(ui, tool);
            let mut text = path.to_string_lossy().into_owned();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let width = ui.available_width() - 88.0;
                let program = field(ui, &mut text, "Program name or full path", width);
                name(ui, &program, tool);
                if program.changed() {
                    *path = PathBuf::from(&text);
                }
                if text_button(ui, "Browse…", ButtonKind::Secondary, true).clicked() {
                    if let Some(chosen) = rfd::FileDialog::new().pick_file() {
                        *path = chosen;
                    }
                }
            });
            ui.add_space(SPACE_XS);
            if checked == path {
                match found {
                    Some(found) => hint(ui, &format!("Found at {}", found.display())),
                    None => {
                        let missing = if *tool == crate::app::LANGUAGE_SERVER {
                            "Not found. Optional: it adds errors while typing, better completion and formatting."
                        } else {
                            "Not found. Install it or point to the program."
                        };
                        ui.label(
                            RichText::new(missing)
                                .size(TEXT_SMALL)
                                .color(colors.warning),
                        );
                        install_clangd = true;
                    }
                }
            } else {
                hint(ui, "Checked when you save.");
            }
            ui.add_space(SPACE_MD);
        }
        // Drawn after the loop, which borrows the tool paths while it runs.
        if install_clangd {
            self.clangd_setup_controls(ui);
            ui.add_space(SPACE_MD);
        }
        caption(ui, "Additional board URLs");
        let urls = ui.add(
            TextEdit::multiline(&mut self.settings_urls)
                .hint_text("https://…/package_index.json, one per line")
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .font(FontId::monospace(TEXT_SMALL)),
        );
        name(ui, &urls, "Additional board URLs");
        ui.add_space(SPACE_MD);
        caption(ui, "Terminal shell");
        let shell = field(
            ui,
            &mut self.settings.terminal_shell,
            if cfg!(windows) {
                "PowerShell"
            } else {
                "Your login shell"
            },
            f32::INFINITY,
        );
        name(ui, &shell, "Terminal shell");
        ui.add_space(SPACE_XS);
        hint(ui, "Used the next time the terminal starts.");
        ui.add_space(SPACE_MD);
        ui.checkbox(
            &mut self.settings.use_language_server,
            "Use clangd while editing, when it is installed",
        );
        if let crate::language::Phase::Failed(why) = self.language.phase() {
            let why = why.lines().next().unwrap_or_default().to_owned();
            ui.add_space(SPACE_XS);
            hint(ui, &format!("clangd is off for this project: {why}"));
        }
        ui.add_space(SPACE_MD);
        caption(ui, "Debugger");
        let mut debugger = self.settings.debugger.to_string_lossy().into_owned();
        let hint_text = "Found with the board's toolchain";
        let program = field(ui, &mut debugger, hint_text, f32::INFINITY);
        name(ui, &program, "Debugger program");
        if program.changed() {
            self.settings.debugger = PathBuf::from(debugger);
        }
        ui.add_space(SPACE_XS);
        hint(
            ui,
            "A GDB for your board's processor. Leave empty to let Kiln find it.",
        );
        ui.add_space(SPACE_MD);
        caption(ui, "Settings file");
        ui.add(
            Label::new(
                RichText::new(self.settings_store.path().display().to_string())
                    .font(FontId::monospace(TEXT_META))
                    .color(colors.text_secondary),
            )
            .wrap()
            .selectable(true),
        );
        ui.add_space(SPACE_SM);
    }

    pub(crate) fn show_shortcuts_dialog(&mut self, ui: &mut Ui) {
        let height = (ui.ctx().content_rect().height() - 160.0).clamp(240.0, 470.0);
        let closed = dialog(
            ui,
            "shortcuts-dialog",
            "Keyboard shortcuts",
            680.0,
            self,
            |ui, _| {
                let colors = app_palette(ui);
                ScrollArea::vertical()
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.columns(2, |columns| {
                            for (index, (group, rows)) in SHORTCUTS.iter().enumerate() {
                                let ui = &mut columns[index % 2];
                                ui.spacing_mut().item_spacing.y = 0.0;
                                caption(ui, group);
                                for (keys, description) in *rows {
                                    let (rect, _) = ui.allocate_exact_size(
                                        vec2(ui.available_width() - 14.0, 28.0),
                                        Sense::hover(),
                                    );
                                    let left =
                                        keycaps(ui.painter(), rect.right_center(), keys, &colors);
                                    text_at(
                                        ui.painter(),
                                        rect.left_center(),
                                        Align2::LEFT_CENTER,
                                        description,
                                        FontId::proportional(TEXT_BODY),
                                        colors.text,
                                        left - rect.left() - 10.0,
                                    );
                                }
                                ui.add_space(SPACE_LG);
                            }
                        });
                    });
            },
            |ui, app| {
                if text_button(ui, "Close", ButtonKind::Secondary, true).clicked() {
                    app.show_shortcuts = false;
                }
            },
        );
        if closed {
            self.show_shortcuts = false;
        }
    }

    pub(crate) fn show_new_project_dialog(&mut self, ui: &mut Ui) {
        let closed = dialog(
            ui,
            "new-project-dialog",
            "New Arduino sketch",
            460.0,
            self,
            |ui, app| {
                caption(ui, "Name");
                let input = field(ui, &mut app.new_project_name, "Blink", f32::INFINITY);
                name(ui, &input, "Name of the sketch");
                if std::mem::take(&mut app.dialog_focus) {
                    input.request_focus();
                }
                let typed = app.new_project_name.trim().to_owned();
                let problem = sketch_name_problem(&typed).filter(|_| !typed.is_empty());
                if let Some(problem) = problem {
                    ui.add_space(SPACE_XS);
                    let color = app_palette(ui).warning;
                    ui.label(RichText::new(problem).size(TEXT_SMALL).color(color));
                    if let Some(better) = suggest_sketch_name(&typed) {
                        let label = format!("Use {better}");
                        if text_button(ui, &label, ButtonKind::Secondary, true).clicked() {
                            app.new_project_name = better;
                            app.dialog_error = None;
                        }
                    }
                }
                ui.add_space(SPACE_MD);
                caption(ui, "Location");
                let parent = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let width = ui.available_width() - 88.0;
                        let parent = field(ui, &mut app.new_project_parent, "Folder", width);
                        if text_button(ui, "Browse…", ButtonKind::Secondary, true).clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                app.new_project_parent = path.to_string_lossy().into_owned();
                            }
                        }
                        parent
                    })
                    .inner;
                ui.add_space(SPACE_SM);
                let name_text = app.new_project_name.trim();
                if sketch_name_problem(name_text).is_none() {
                    let file = PathBuf::from(app.new_project_parent.trim())
                        .join(name_text)
                        .join(format!("{name_text}.ino"));
                    hint(ui, &format!("Creates {}", file.display()));
                }
                app.dialog_error_line(ui);
                let valid = sketch_name_problem(app.new_project_name.trim()).is_none();
                if valid && (submitted(ui, &input) || submitted(ui, &parent)) {
                    app.create_project();
                }
            },
            |ui, app| {
                let ready = sketch_name_problem(app.new_project_name.trim()).is_none();
                if text_button(ui, "Create sketch", ButtonKind::Primary, ready).clicked() {
                    app.create_project();
                }
                if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                    app.show_new_project = false;
                }
            },
        );
        if closed {
            self.show_new_project = false;
        }
    }

    fn create_project(&mut self) {
        let created = Project::create_arduino(
            PathBuf::from(self.new_project_parent.trim()),
            self.new_project_name.trim(),
        )
        .map_err(anyhow::Error::from)
        .and_then(|project| self.open_project(project));
        match created {
            Ok(()) => self.show_new_project = false,
            Err(error) => self.dialog_error = Some(error.to_string()),
        }
    }

    pub(crate) fn show_new_file_dialog(&mut self, ui: &mut Ui) {
        let closed = dialog(
            ui,
            "new-file-dialog",
            "New file",
            400.0,
            self,
            |ui, app| {
                caption(ui, "Name");
                let input = field(
                    ui,
                    &mut app.new_file_name,
                    "motor.h or src/motor.cpp",
                    f32::INFINITY,
                );
                name(ui, &input, "Name of the file");
                if std::mem::take(&mut app.dialog_focus) {
                    input.request_focus();
                }
                app.dialog_error_line(ui);
                if submitted(ui, &input) {
                    app.create_file();
                }
            },
            |ui, app| {
                let ready = !app.new_file_name.trim().is_empty();
                if text_button(ui, "Create file", ButtonKind::Primary, ready).clicked() {
                    app.create_file();
                }
                if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                    app.show_new_file_dialog = false;
                }
            },
        );
        if closed {
            self.show_new_file_dialog = false;
        }
    }

    fn create_file(&mut self) {
        // Keep the separators the file listing uses, so the new file and its
        // row in the explorer are recognised as the same path.
        let relative: PathBuf = self
            .new_file_name
            .trim()
            .split(['/', '\\'])
            .collect::<PathBuf>();
        let created = self
            .project
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Open a project first."))
            .and_then(|project| Ok(project.create_file(&relative, "")?))
            .and_then(|()| self.select_file(relative));
        self.refresh_files();
        match created {
            Ok(()) => {
                self.show_new_file_dialog = false;
                self.status = format!("Created {}", self.new_file_name.trim());
            }
            Err(error) => self.dialog_error = Some(error.to_string()),
        }
    }

    /// Rename or delete a file, whichever the explorer asked for.
    pub(crate) fn show_file_dialog(&mut self, ui: &mut Ui) {
        let Some(action) = self.file_action.clone() else {
            return;
        };
        let closed = match &action {
            FileAction::Rename(_) => dialog(
                ui,
                "rename-file",
                "Rename file",
                400.0,
                self,
                |ui, app| {
                    caption(ui, "New name, with its folder");
                    let input = field(ui, &mut app.new_file_name, "", f32::INFINITY);
                    name(ui, &input, "New name");
                    if std::mem::take(&mut app.dialog_focus) {
                        input.request_focus();
                    }
                    ui.add_space(SPACE_XS);
                    hint(ui, "#include lines that name this file are not changed.");
                    app.dialog_error_line(ui);
                    if submitted(ui, &input) {
                        app.apply_file_action();
                    }
                },
                |ui, app| {
                    let ready = !app.new_file_name.trim().is_empty();
                    if text_button(ui, "Rename", ButtonKind::Primary, ready).clicked() {
                        app.apply_file_action();
                    }
                    if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                        app.file_action = None;
                    }
                },
            ),
            FileAction::Delete(path) => dialog(
                ui,
                "delete-file",
                "Delete this file?",
                420.0,
                self,
                |ui, app| {
                    ui.label(format!(
                        "{} is deleted from your disk. It does not go to the recycle bin, so this cannot be undone.",
                        crate::views::slashed(path)
                    ));
                    app.dialog_error_line(ui);
                },
                |ui, app| {
                    if text_button(ui, "Delete file", ButtonKind::Primary, true).clicked() {
                        app.apply_file_action();
                    }
                    if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                        app.file_action = None;
                    }
                },
            ),
        };
        if closed {
            self.file_action = None;
        }
    }

    fn apply_file_action(&mut self) {
        let Some(action) = self.file_action.clone() else {
            return;
        };
        let (Some(project), false) = (self.project.clone(), self.agent_busy || self.busy) else {
            self.dialog_error = Some("Wait for the running task to finish.".into());
            return;
        };
        let (FileAction::Rename(path) | FileAction::Delete(path)) = &action;
        if project.main_file().is_ok_and(|main| main == *path) {
            self.dialog_error = Some("This is the project's main file, so it has to stay.".into());
            return;
        }
        let (open, dirty) = self
            .editors
            .lock()
            .map(|editors| (editors.contains(path), editors.is_dirty(path)))
            .unwrap_or_default();
        let result =
            match &action {
                FileAction::Rename(_) if dirty => {
                    Err(anyhow::anyhow!("Save the file before renaming it."))
                }
                FileAction::Rename(_) => {
                    let to: PathBuf = self.new_file_name.trim().split(['/', '\\']).collect();
                    let active = self.active_file.as_ref() == Some(path);
                    project
                        .rename_file(path, &to)
                        .map_err(anyhow::Error::from)
                        .and_then(|()| {
                            if open {
                                self.close_file(path);
                            }
                            self.status = format!("Renamed to {}", crate::views::slashed(&to));
                            if active {
                                self.select_file(to)?;
                            }
                            Ok(())
                        })
                }
                FileAction::Delete(_) => project
                    .delete_file(path)
                    .map_err(anyhow::Error::from)
                    .map(|()| {
                        if open {
                            self.close_file(path);
                        }
                        self.status = format!("Deleted {}", crate::views::slashed(path));
                    }),
            };
        match result {
            Ok(()) => self.file_action = None,
            Err(error) => self.dialog_error = Some(error.to_string()),
        }
        self.refresh_files();
    }

    pub(crate) fn show_close_confirmation(&mut self, ui: &mut Ui) {
        let Some(path) = self.pending_close.clone() else {
            return;
        };
        let closed = dialog(
            ui,
            "close-file-dialog",
            "Save before closing?",
            420.0,
            self,
            |ui, app| {
                ui.label(format!(
                    "{} has unsaved changes. They are lost if you close it without saving.",
                    path.display()
                ));
                app.dialog_error_line(ui);
            },
            |ui, app| {
                if text_button(ui, "Save", ButtonKind::Primary, true).clicked() {
                    let saved = match app.editors.lock() {
                        Ok(mut editors) => editors.save(&path).map_err(|e| e.to_string()),
                        Err(_) => Err("The editor is unavailable.".into()),
                    };
                    match saved {
                        Ok(()) => app.close_file(&path),
                        Err(error) => {
                            app.save_failed(&error);
                            app.dialog_error = app.error.take();
                        }
                    }
                }
                if text_button(ui, "Don't save", ButtonKind::Secondary, true).clicked() {
                    app.close_file(&path);
                }
                if text_button(ui, "Cancel", ButtonKind::Quiet, true).clicked() {
                    app.pending_close = None;
                }
            },
        );
        if closed {
            self.pending_close = None;
        }
    }

    /// What `:42` offers.
    fn line_entry(&self, line: &str) -> Option<PaletteEntry> {
        self.active_file.as_ref()?;
        let lines = self.editor_text.lines().count().max(1);
        let line: usize = line.parse().ok()?;
        let line = line.clamp(1, lines);
        Some(PaletteEntry {
            label: format!("Go to line {line}"),
            detail: format!("of {lines}"),
            keys: "",
            action: PaletteAction::GoToLine(line),
        })
    }

    pub(crate) fn show_command_palette(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let query = self.command_query.trim().to_lowercase();
        let entries: Vec<_> = match query.strip_prefix(':').filter(|_| !self.quick_open) {
            Some(line) => self.line_entry(line.trim()).into_iter().collect(),
            None => palette_entries(self)
                .into_iter()
                .filter(|entry| {
                    if self.quick_open {
                        matches!(entry.action, PaletteAction::OpenFile(_))
                            && (query.is_empty() || entry.matches(&query))
                    } else {
                        entry.matches(&query)
                    }
                })
                .collect(),
        };
        let last = entries.len().saturating_sub(1);
        self.command_index = self.command_index.min(last);
        let key = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        let mut moved = true;
        if key(Key::ArrowDown) {
            self.command_index = if self.command_index == last {
                0
            } else {
                self.command_index + 1
            };
        } else if key(Key::ArrowUp) {
            self.command_index = self.command_index.checked_sub(1).unwrap_or(last);
        } else {
            moved = false;
        }
        let accept = key(Key::Enter);
        let mut chosen = accept
            .then(|| entries.get(self.command_index))
            .flatten()
            .map(|entry| entry.action.clone());

        let window = ui.ctx().content_rect();
        let width = 580.0_f32.min(window.width() - 48.0);
        let id = ui.make_persistent_id("command-palette");
        let response = egui::Modal::new(id)
            .area(egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, [0.0, 84.0]))
            .frame(dialog_frame(&colors))
            .backdrop_color(egui::Color32::from_black_alpha(70))
            .show(ui.ctx(), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new()
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(30.0);
                            let (mark, _) =
                                ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
                            icons::paint(ui.painter(), Icon::Search, mark, colors.muted);
                            let hint = if self.quick_open {
                                "Open a project file by name"
                            } else {
                                "Type a command, file or function, or : and a line"
                            };
                            let input = ui.add(
                                TextEdit::singleline(&mut self.command_query)
                                    .hint_text(hint)
                                    .desired_width(f32::INFINITY)
                                    .font(FontId::proportional(14.0))
                                    .min_size(vec2(0.0, 28.0))
                                    .align(Align2::LEFT_CENTER)
                                    .frame(Frame::NONE),
                            );
                            name(ui, &input, "Search commands, files and functions");
                            input.request_focus();
                            if input.changed() {
                                self.command_index = 0;
                            }
                        });
                    });
                hairline(ui);
                if entries.is_empty() {
                    crate::views::note(ui, "Nothing matches. Try another word.");
                    return;
                }
                ScrollArea::vertical()
                    .id_salt("command-results")
                    .max_height((window.height() - 220.0).clamp(120.0, 384.0))
                    .content_margin(Margin::same(6))
                    .show(ui, |ui| {
                        for (index, entry) in entries.iter().enumerate() {
                            let selected = index == self.command_index;
                            let (rect, response) = list_row(ui, 32.0, selected, &entry.label);
                            if selected && moved {
                                response.scroll_to_me(None);
                            }
                            let y = rect.center().y;
                            let right = if entry.keys.is_empty() {
                                rect.right() - 4.0
                            } else {
                                let end = pos2(rect.right() - 8.0, y);
                                keycaps(ui.painter(), end, entry.keys, &colors)
                            };
                            let label = text_at(
                                ui.painter(),
                                pos2(rect.left() + 10.0, y),
                                Align2::LEFT_CENTER,
                                &entry.label,
                                FontId::proportional(TEXT_BODY),
                                colors.text,
                                right - rect.left() - 20.0,
                            );
                            let room = right - label.right() - 20.0;
                            if !entry.detail.is_empty() && room > 40.0 {
                                text_at(
                                    ui.painter(),
                                    pos2(label.right() + 10.0, y),
                                    Align2::LEFT_CENTER,
                                    &entry.detail,
                                    FontId::proportional(TEXT_SMALL),
                                    colors.muted,
                                    room,
                                );
                            }
                            if response.clicked() {
                                chosen = Some(entry.action.clone());
                            }
                        }
                    });
            });
        if chosen.is_some() || response.should_close() {
            self.command_palette_open = false;
        }
        if let Some(action) = chosen {
            self.run_palette_action(action, ui.ctx());
        }
    }

    fn run_palette_action(&mut self, action: PaletteAction, context: &egui::Context) {
        match action {
            PaletteAction::Packages => self.open_packages(),
            PaletteAction::Libraries => self.open_libraries(),
            PaletteAction::Providers => self.open_providers(),
            PaletteAction::Plugins => self.open_plugins(),
            PaletteAction::BoardReference => self.open_board_reference(),
            PaletteAction::Examples => self.open_examples(),
            PaletteAction::GoToLine(line) => self.pending_jump = Some((line, 1)),
            PaletteAction::RunPlugin(plugin, command) => self.run_plugin(&plugin, &command),
            PaletteAction::DebugContinue => {
                self.show_activity(Activity::Debug);
                self.debug_continue();
            }
            PaletteAction::Format => self.format_file(),
            PaletteAction::SaveCopy => self.save_copy(),
            PaletteAction::FoldAll => self.highlight.fold_all(),
            PaletteAction::UnfoldAll => self.highlight.unfold_all(),
            PaletteAction::RestartLanguage => self.restart_language_server(),
            PaletteAction::DebugStop => self.stop_debugging(),
            PaletteAction::Breakpoint => self.toggle_breakpoint(self.cursor_line),
            PaletteAction::OpenProject => self.open_folder(),
            PaletteAction::OpenRecent(path) => {
                self.open_path = path.to_string_lossy().into_owned();
                self.open_path_from_input();
            }
            PaletteAction::OpenFile(path) => {
                if let Err(error) = self.select_file(path) {
                    self.error = Some(error.to_string());
                }
            }
            PaletteAction::NewSketch => self.open_new_project(),
            PaletteAction::NewFile => self.open_new_file(),
            PaletteAction::Save => self.save_active(),
            PaletteAction::SaveAll => self.save_all(),
            PaletteAction::CloseFile => {
                if let Some(path) = self.active_file.clone() {
                    self.request_close(path);
                }
            }
            PaletteAction::Find => self.find.open(),
            PaletteAction::Verify => self.run_build(false),
            PaletteAction::Rebuild => self.run_rebuild(),
            PaletteAction::Upload => self.run_build(true),
            PaletteAction::Settings => self.open_settings(),
            PaletteAction::Refresh => {
                self.refresh_files();
                self.refresh_boards();
                self.refresh_ports();
            }
            PaletteAction::Theme(theme) => {
                self.settings.theme = theme;
                apply_theme(context, theme, self.settings.density);
                self.persist_preferences();
            }
            PaletteAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.persist_preferences();
            }
            PaletteAction::ToggleConsole => {
                self.console_open = !self.console_open;
                self.persist_preferences();
            }
            PaletteAction::ToggleAssistant => {
                self.assistant_open = !self.assistant_open;
                self.persist_preferences();
            }
            PaletteAction::Activity(activity) => self.show_activity(activity),
            PaletteAction::Dock(tab) => self.open_dock(tab),
            PaletteAction::Shortcuts => self.show_shortcuts = true,
            PaletteAction::SearchFiles => self.open_search(),
            PaletteAction::Definition => self.go_to_definition(),
            PaletteAction::References => self.find_references(),
            PaletteAction::CheckSetup => self.run_checks(),
            PaletteAction::FirstUpload => self.open_first_upload(),
            PaletteAction::Symbol(path, line) => self.go_to_symbol(&path, line),
        }
    }
}

struct PaletteEntry {
    label: String,
    detail: String,
    keys: &'static str,
    action: PaletteAction,
}

impl PaletteEntry {
    /// Every typed word must appear somewhere, in any order.
    fn matches(&self, query: &str) -> bool {
        let text = format!("{} {}", self.label, self.detail).to_lowercase();
        match self.action {
            // A project has many files; offer them once there is a query.
            PaletteAction::OpenFile(_) | PaletteAction::Symbol(..) if query.is_empty() => false,
            _ => query.split_whitespace().all(|word| text.contains(word)),
        }
    }
}

#[derive(Clone)]
enum PaletteAction {
    Plugins,
    BoardReference,
    Examples,
    GoToLine(usize),
    RunPlugin(String, String),
    Packages,
    Libraries,
    Providers,
    OpenProject,
    OpenRecent(PathBuf),
    OpenFile(PathBuf),
    NewSketch,
    NewFile,
    Save,
    SaveAll,
    CloseFile,
    Find,
    Verify,
    Rebuild,
    Upload,
    Format,
    SaveCopy,
    FoldAll,
    UnfoldAll,
    RestartLanguage,
    DebugContinue,
    DebugStop,
    Breakpoint,
    Settings,
    Refresh,
    Theme(Theme),
    ToggleSidebar,
    ToggleConsole,
    ToggleAssistant,
    Activity(Activity),
    Dock(ConsoleTab),
    Shortcuts,
    SearchFiles,
    Definition,
    References,
    CheckSetup,
    FirstUpload,
    Symbol(String, usize),
}

fn palette_entries(app: &KilnApp) -> Vec<PaletteEntry> {
    use PaletteAction as Action;
    let mut entries = Vec::new();
    let mut add = |label: &str, detail: &str, keys, action| {
        entries.push(PaletteEntry {
            label: label.to_owned(),
            detail: detail.to_owned(),
            keys,
            action,
        });
    };
    let project = app.project.is_some();
    if project {
        add("Verify", "Compile the project", "Ctrl+R", Action::Verify);
        add(
            "Rebuild",
            "Compile again even though nothing changed",
            "Ctrl+Shift+R",
            Action::Rebuild,
        );
        add("Upload", "Flash the board", "Ctrl+U", Action::Upload);
        if app.debug.phase() == crate::debugger::Phase::Idle {
            let detail = "Run step by step on the simulator or a debug server";
            add("Start debugging", detail, "F5", Action::DebugContinue);
        } else {
            add(
                "Continue the program",
                "Debugger",
                "F5",
                Action::DebugContinue,
            );
            add("Stop debugging", "", "Shift+F5", Action::DebugStop);
        }
        if app.active_file.is_some() {
            add("Save file", "", "Ctrl+S", Action::Save);
            add("Save all files", "", "Ctrl+Shift+S", Action::SaveAll);
            add("Save a copy…", "Somewhere else", "", Action::SaveCopy);
            add("Find and replace", "", "Ctrl+F", Action::Find);
            add("Fold every block", "", "", Action::FoldAll);
            add("Unfold every block", "", "", Action::UnfoldAll);
            add("Close file", "", "Ctrl+W", Action::CloseFile);
            add("Go to definition", "", "F12", Action::Definition);
            if app.language.ready() {
                let detail = "With .clang-format when the project has one";
                add("Format this file", detail, "Shift+Alt+F", Action::Format);
            }
            add("Add or remove a breakpoint", "", "F9", Action::Breakpoint);
            add(
                "Find where a name is used",
                "",
                "Shift+F12",
                Action::References,
            );
        }
        add("AI providers and keys", "", "", Action::Providers);
        for (plugin, command, title, name) in app.plugin_commands() {
            let detail = format!("Plugin {name}");
            add(&title, &detail, "", Action::RunPlugin(plugin, command));
        }
        let keys = "Ctrl+Shift+F";
        add("Search in every file", "", keys, Action::SearchFiles);
        let detail = "Toolchain, board, port and sketch";
        add("Check setup", detail, "", Action::CheckSetup);
        let detail = "Connect, choose the board, upload, open Serial";
        add("Guided first upload", detail, "", Action::FirstUpload);
        let detail = "After installing a library, for example";
        add("Restart clangd", detail, "", Action::RestartLanguage);
        add("New file", "", "", Action::NewFile);
    }
    add(
        "Plugins",
        "Discover, install and manage",
        "",
        Action::Plugins,
    );
    add(
        "Board reference",
        "Physical headers and SVG pinouts",
        "",
        Action::BoardReference,
    );
    add("Open folder", "", "Ctrl+O", Action::OpenProject);
    add("New sketch", "", "Ctrl+N", Action::NewSketch);
    let detail = "From installed libraries";
    add("Open an example", detail, "", Action::Examples);
    if project {
        for (label, keys, tab) in [
            ("Show serial monitor", "Ctrl+Shift+M", ConsoleTab::Serial),
            ("Show plotter", "Ctrl+Shift+L", ConsoleTab::Plotter),
            ("Show memory use", "", ConsoleTab::Memory),
            ("Show firmware history", "", ConsoleTab::History),
            ("Show tests", "", ConsoleTab::Tests),
            ("Show terminal", "Ctrl+`", ConsoleTab::Terminal),
            ("Show output", "", ConsoleTab::Output),
            ("Show problems", "", ConsoleTab::Problems),
        ] {
            add(label, "", keys, Action::Dock(tab));
        }
        for activity in Activity::ALL {
            let label = format!("Show {}", activity.label().to_lowercase());
            add(&label, "Sidebar", "", Action::Activity(activity));
        }
        add("Toggle sidebar", "", "Ctrl+B", Action::ToggleSidebar);
        add("Toggle bottom panel", "", "Ctrl+J", Action::ToggleConsole);
        add(
            "Toggle assistant",
            "",
            "Ctrl+Shift+A",
            Action::ToggleAssistant,
        );
        add("Rescan files, boards and ports", "", "", Action::Refresh);
    }
    add(
        "Boards Manager",
        "Install board support",
        "",
        Action::Packages,
    );
    add(
        "Library Manager",
        "Search and install Arduino libraries",
        "",
        Action::Libraries,
    );
    for (label, theme) in [
        ("Use dark theme", Theme::Dark),
        ("Use light theme", Theme::Light),
        ("Use Midnight theme", Theme::Midnight),
        ("Use Linen theme", Theme::Linen),
        ("Use high contrast theme", Theme::HighContrast),
    ] {
        if app.settings.theme != theme {
            add(label, "", "", Action::Theme(theme));
        }
    }
    add("Preferences", "", "Ctrl+,", Action::Settings);
    add("Keyboard shortcuts", "", "F1", Action::Shortcuts);
    let root = app.project.as_ref().map(|project| project.root());
    for path in &app.settings.recent_projects {
        if root == Some(path.as_path()) {
            continue;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let parent = path
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        add(
            &format!("Open {name}"),
            &parent,
            "",
            Action::OpenRecent(path.clone()),
        );
    }
    for path in &app.files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = path.parent().map(crate::views::slashed).unwrap_or_default();
        add(&name, &parent, "", Action::OpenFile(path.clone()));
    }
    for symbol in &app.insight.symbols {
        if symbol.kind == kiln_insight::source::SymbolKind::Declaration {
            continue;
        }
        let place = format!("{}, {}:{}", symbol.kind.label(), symbol.path, symbol.line);
        let action = Action::Symbol(symbol.path.clone(), symbol.line);
        add(&symbol.name, &place, "", action);
    }
    entries
}

const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Build and board",
        &[
            ("Ctrl+R", "Verify"),
            ("Ctrl+Shift+R", "Rebuild"),
            ("Ctrl+U", "Upload"),
            ("Ctrl+Shift+M", "Serial monitor"),
            ("Ctrl+Shift+L", "Plotter"),
        ],
    ),
    (
        "Edit",
        &[
            ("Ctrl+F", "Find and replace"),
            ("Ctrl+Z", "Undo"),
            ("Ctrl+Y", "Redo"),
            ("Tab", "Indent, or accept a suggestion"),
            ("Shift+Tab", "Remove indentation"),
            ("Shift+Alt+F", "Format the file"),
            ("Ctrl+/", "Comment lines in or out"),
            ("Alt+Up", "Move lines up"),
            ("Alt+Down", "Move lines down"),
            ("Shift+Alt+Down", "Repeat lines"),
            ("Ctrl+Shift+K", "Delete lines"),
            ("Ctrl+D", "Select the next same word too"),
            ("Alt+Click", "Add a caret"),
            ("Ctrl+Shift+[", "Fold the block"),
            ("Ctrl+Shift+]", "Unfold the block"),
            ("Ctrl+Up", "Scroll without moving the caret"),
            ("Ctrl+G", "Go to a line"),
            ("F12", "Go to definition"),
            ("Shift+F12", "Find where a name is used"),
        ],
    ),
    (
        "Debug",
        &[
            ("F5", "Start or continue"),
            ("Shift+F5", "Stop"),
            ("F6", "Pause"),
            ("F9", "Breakpoint on this line"),
            ("F10", "Step over"),
            ("F11", "Step into"),
            ("Shift+F11", "Step out"),
        ],
    ),
    (
        "Panels",
        &[
            ("Ctrl+K", "Commands, files and functions"),
            ("Ctrl+Shift+F", "Search in every file"),
            ("Ctrl+Shift+O", "Outline"),
            ("Ctrl+P", "Quick open project file"),
            ("Ctrl+B", "Sidebar"),
            ("Ctrl+J", "Bottom panel"),
            ("Ctrl+`", "Terminal"),
            ("Ctrl+Shift+A", "Assistant"),
        ],
    ),
    (
        "Files",
        &[
            ("Ctrl+S", "Save"),
            ("Ctrl+Shift+S", "Save all"),
            ("Ctrl+W", "Close file"),
            ("Ctrl+Tab", "Next open file"),
            ("Ctrl+O", "Open a folder"),
            ("Ctrl+N", "New sketch"),
        ],
    ),
    ("Kiln", &[("Ctrl+,", "Preferences"), ("F1", "This list")]),
];

/// A modal with a title, a body and right-aligned buttons. Returns true when it
/// was dismissed. A click beside it does nothing, so typed text is never lost
/// to a stray click.
pub(crate) fn dialog<S>(
    ui: &Ui,
    id: &str,
    title: &str,
    width: f32,
    state: &mut S,
    body: impl FnOnce(&mut Ui, &mut S),
    footer: impl FnOnce(&mut Ui, &mut S),
) -> bool {
    let colors = app_palette(ui);
    let id = egui::Id::unique(id);
    let mut dismissed = false;
    let width = width.min(ui.ctx().content_rect().width() - 48.0);
    let response = egui::Modal::new(id)
        .frame(dialog_frame(&colors))
        .backdrop_color(egui::Color32::from_black_alpha(if colors.is_dark() {
            130
        } else {
            70
        }))
        .show(ui.ctx(), |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            Frame::new()
                .inner_margin(Margin {
                    left: SPACE_LG as i8,
                    right: 10,
                    top: 10,
                    bottom: 6,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(title)
                                .font(semibold(TEXT_TITLE - 1.0))
                                .color(colors.text),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            dismissed = icon_button(ui, Icon::Close, false, "Close").clicked();
                        });
                    });
                });
            Frame::new()
                .inner_margin(Margin {
                    left: SPACE_LG as i8,
                    right: SPACE_LG as i8,
                    top: 6,
                    bottom: SPACE_LG as i8,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.set_width(ui.available_width());
                    body(ui, state);
                });
            hairline(ui);
            Frame::new()
                .inner_margin(Margin::symmetric(SPACE_MD as i8, 10))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 28.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = SPACE_SM;
                            footer(ui, state);
                        },
                    );
                });
        });
    dismissed || (response.should_close() && !response.backdrop_response.clicked())
}

fn dialog_frame(colors: &Palette) -> Frame {
    Frame::new()
        .fill(colors.overlay)
        .stroke(Stroke::new(1.0, colors.border_strong))
        .corner_radius(CornerRadius::same(RADIUS_LG))
        .shadow(egui::epaint::Shadow {
            offset: [0, 12],
            blur: 36,
            spread: 0,
            color: colors.shadow,
        })
}

fn warning_name(level: &str) -> &str {
    match level {
        "none" => "None",
        "more" => "More",
        "all" => "All",
        _ => "Default",
    }
}

/// A miniature of the workbench in a theme, with its name below.
fn theme_tile(ui: &mut Ui, theme: Theme, label: &str, width: f32, selected: &mut Theme) {
    let colors = app_palette(ui);
    let preview = palette(theme);
    let on = *selected == theme;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 104.0), Sense::click());
    let window = rect.with_max_y(rect.bottom() - 26.0);
    let painter = ui.painter();
    painter.rect(
        window,
        CornerRadius::same(RADIUS_SM),
        preview.background,
        Stroke::new(
            if on { 2.0 } else { 1.0 },
            if on {
                colors.accent
            } else if response.hovered() {
                colors.border_strong
            } else {
                colors.border
            },
        ),
        StrokeKind::Inside,
    );
    let inner = window.shrink(8.0);
    let bar = |x: f32, y: f32, width: f32, color| {
        painter.rect_filled(
            egui::Rect::from_min_size(inner.min + vec2(x, y), vec2(width, 3.0)),
            CornerRadius::same(1),
            color,
        );
    };
    bar(0.0, 0.0, 22.0, preview.accent);
    bar(28.0, 0.0, 16.0, preview.secondary);
    let canvas = egui::Rect::from_min_max(inner.min + vec2(34.0, 10.0), inner.max);
    painter.rect_filled(canvas, CornerRadius::same(2), preview.canvas);
    let side = egui::Rect::from_min_max(
        inner.min + vec2(0.0, 10.0),
        pos2(canvas.left() - 4.0, inner.bottom()),
    );
    painter.rect_filled(side, CornerRadius::same(2), preview.surface_active);
    for (line, (length, color)) in [
        (0.55, preview.text),
        (0.35, preview.muted),
        (0.70, preview.text_secondary),
        (0.45, preview.muted),
    ]
    .into_iter()
    .enumerate()
    {
        bar(
            40.0,
            16.0 + line as f32 * 9.0,
            (canvas.width() - 12.0) * length,
            color,
        );
    }
    text_at(
        painter,
        pos2(rect.center().x, rect.bottom() - 11.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(TEXT_SMALL),
        if on {
            colors.text
        } else {
            colors.text_secondary
        },
        width,
    );
    focus_ring(ui, rect, &response);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
    if response.clicked() {
        *selected = theme;
    }
}
