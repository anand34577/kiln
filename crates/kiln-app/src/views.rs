//! The left side of the workbench: the activity rail, the explorer, the board
//! picker, and the menu rows shared with the header.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use egui::{pos2, Align, Align2, FontId, Frame, Layout, Margin, RichText, ScrollArea, Ui};
use kiln_project::{Project, ProjectKind};

use crate::{
    app::{Activity, FileAction, KilnApp},
    components::{app_palette, field, icon_button, list_row, rail_button, text_at},
    icons::{self, Icon},
    theme::{
        palette, semibold, SPACE_MD, SPACE_SM, SPACE_XS, STRIP_HEIGHT, TEXT_BODY, TEXT_META,
        TEXT_SMALL,
    },
};

/// One line of the project tree, in display order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TreeRow {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub folder: bool,
}

/// Arrange a flat file list as a tree: folders first, each level sorted without
/// regard to case.
pub(crate) fn tree_rows(files: &[PathBuf]) -> Vec<TreeRow> {
    #[derive(Default)]
    struct Folder {
        folders: BTreeMap<(String, String), Folder>,
        files: BTreeMap<(String, String), PathBuf>,
    }
    fn key(name: &std::ffi::OsStr) -> (String, String) {
        let name = name.to_string_lossy().into_owned();
        (name.to_lowercase(), name)
    }
    fn flatten(folder: Folder, parent: &Path, depth: usize, rows: &mut Vec<TreeRow>) {
        for ((_, name), child) in folder.folders {
            let path = parent.join(&name);
            rows.push(TreeRow {
                path: path.clone(),
                name,
                depth,
                folder: true,
            });
            flatten(child, &path, depth + 1, rows);
        }
        for ((_, name), path) in folder.files {
            rows.push(TreeRow {
                path,
                name,
                depth,
                folder: false,
            });
        }
    }

    let mut root = Folder::default();
    for path in files {
        let Some(name) = path.file_name() else {
            continue;
        };
        let mut folder = &mut root;
        for part in path.parent().into_iter().flat_map(Path::iter) {
            folder = folder.folders.entry(key(part)).or_default();
        }
        folder.files.insert(key(name), path.clone());
    }
    let mut rows = Vec::new();
    flatten(root, Path::new(""), 0, &mut rows);
    rows
}

/// The rows left once the contents of collapsed folders are skipped.
fn visible_rows<'a>(rows: &'a [TreeRow], collapsed: &HashSet<PathBuf>) -> Vec<&'a TreeRow> {
    let mut hidden_below = None;
    rows.iter()
        .filter(|row| {
            if hidden_below.is_some_and(|depth| row.depth > depth) {
                return false;
            }
            hidden_below = (row.folder && collapsed.contains(&row.path)).then_some(row.depth);
            true
        })
        .collect()
}

impl KilnApp {
    pub(crate) fn show_activity_rail(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            for activity in Activity::ALL {
                let selected = self.activity == activity && self.sidebar_open;
                let tooltip = match activity {
                    Activity::Search => "Search  (Ctrl+Shift+F)",
                    Activity::Outline => "Outline · Jump to a symbol  (Ctrl+Shift+O)",
                    _ => activity.label(),
                };
                if !rail_button(ui, activity.icon(), selected, tooltip).clicked() {
                    continue;
                }
                if selected && !matches!(activity, Activity::Debug | Activity::Outline) {
                    self.sidebar_open = false;
                    self.persist_preferences();
                } else {
                    self.show_activity(activity);
                }
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            ui.add_space(6.0);
            if rail_button(
                ui,
                Icon::Settings,
                self.show_settings,
                "Preferences  (Ctrl+,)",
            )
            .clicked()
            {
                self.open_settings();
            }
            if rail_button(
                ui,
                Icon::Libraries,
                self.packages.libraries_open(),
                "Libraries",
            )
            .clicked()
            {
                self.open_libraries();
            }
            if rail_button(
                ui,
                Icon::Packages,
                self.packages.boards_open(),
                "Boards Manager",
            )
            .clicked()
            {
                self.open_packages();
            }
            if rail_button(ui, Icon::Plugin, self.plugins.open, "Plugins").clicked() {
                self.open_plugins();
            }
        });
    }

    pub(crate) fn show_activity_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        ui.spacing_mut().item_spacing.y = 0.0;
        panel_header(ui, self.activity.label(), |ui| match self.activity {
            Activity::Explorer => {
                if icon_button(
                    ui,
                    Icon::Outline,
                    self.settings.structure_open,
                    "Show or hide structure",
                )
                .clicked()
                {
                    self.settings.structure_open = !self.settings.structure_open;
                    self.persist_preferences();
                }
                if icon_button(ui, Icon::Refresh, false, "Reload files").clicked() {
                    self.refresh_files();
                }
                if icon_button(ui, Icon::Plus, false, "New file").clicked() {
                    self.open_new_file();
                }
            }
            Activity::Boards => {
                if icon_button(ui, Icon::Refresh, false, "Rescan boards and ports").clicked() {
                    self.refresh_boards();
                    self.refresh_ports();
                }
                if self.boards_loading {
                    ui.add(egui::Spinner::new().size(12.0).color(colors.muted));
                }
            }
            Activity::Git => self.git_header(ui),
            Activity::Debug => self.debug_header(ui),
            Activity::Pins => {
                if icon_button(ui, Icon::File, false, "Open board reference").clicked() {
                    self.open_board_reference();
                }
            }
            Activity::Search | Activity::Outline | Activity::Utilities => {}
        });
        match self.activity {
            Activity::Explorer => self.show_explorer_panel(ui),
            Activity::Search => self.show_search_panel(ui),
            Activity::Outline => self.show_outline_panel(ui, false),
            Activity::Git => self.show_git_panel(ui),
            Activity::Debug => self.show_debug_panel(ui),
            Activity::Boards => self.show_boards_panel(ui),
            Activity::Pins => self.show_pins_panel(ui),
            Activity::Utilities => self.show_utilities_panel(ui),
        }
    }

    fn show_explorer_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        if self.settings.structure_open && ui.available_height() >= 210.0 {
            let height = ui.available_height();
            egui::Panel::bottom("explorer-structure")
                .default_size((height * 0.40).clamp(125.0, 320.0))
                .min_size(105.0)
                .max_size(height - 105.0)
                .resizable(true)
                .frame(Frame::new().fill(colors.background))
                .show(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    panel_header(ui, "Structure", |ui| {
                        if icon_button(ui, Icon::Close, false, "Hide structure").clicked() {
                            self.settings.structure_open = false;
                            self.persist_preferences();
                        }
                    });
                    self.show_outline_panel(ui, true);
                });
        }
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_SM as i8, 0))
            .show(ui, |ui| {
                field(ui, &mut self.file_filter, "Filter files", f32::INFINITY);
            });
        ui.add_space(6.0);

        let filter = self.file_filter.trim().to_lowercase();
        let matches: Vec<TreeRow>;
        let rows = if filter.is_empty() {
            visible_rows(&self.tree, &self.collapsed)
        } else {
            matches = self
                .tree
                .iter()
                .filter(|row| !row.folder && slashed(&row.path).to_lowercase().contains(&filter))
                .map(|row| TreeRow {
                    depth: 0,
                    ..row.clone()
                })
                .collect();
            matches.iter().collect()
        };
        if rows.is_empty() {
            let message = if self.files_loading {
                "Reading files…"
            } else if filter.is_empty() {
                "This folder has no source files."
            } else {
                "No file matches the filter."
            };
            note(ui, message);
            return;
        }

        let dirty: Vec<PathBuf> = self
            .editors
            .lock()
            .map(|editors| {
                let mut open = editors.open_paths();
                open.retain(|path| editors.is_dirty(path));
                open
            })
            .unwrap_or_default();
        let height = crate::theme::active_metrics(ui.ctx()).row - 2.0;
        let mut clicked = None;
        let mut chosen = None;
        let list = ScrollArea::vertical()
            .id_salt("explorer-files")
            .auto_shrink([false, false]);
        crate::components::virtual_rows(ui, list, height, rows.len(), |ui, range| {
            Frame::new()
                .inner_margin(Margin::symmetric(6, 0))
                .show(ui, |ui| {
                    for row in &rows[range] {
                        let active = self.active_file.as_ref() == Some(&row.path);
                        let (rect, response) = list_row(ui, height, active, &row.name);
                        let y = rect.center().y;
                        let left = rect.left() + 6.0 + row.depth as f32 * 14.0;
                        let modified = dirty.contains(&row.path);
                        let color = if active || row.folder {
                            colors.text
                        } else {
                            colors.text_secondary
                        };
                        if row.folder {
                            let icon = if self.collapsed.contains(&row.path) {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            };
                            icons::paint_centered(
                                ui.painter(),
                                icon,
                                pos2(left + 6.0, y),
                                12.0,
                                colors.muted,
                            );
                        } else {
                            file_mark(ui, &row.path, pos2(left + 7.0, y));
                        }
                        let label = text_at(
                            ui.painter(),
                            pos2(left + 18.0, y),
                            Align2::LEFT_CENTER,
                            &row.name,
                            FontId::proportional(TEXT_BODY),
                            color,
                            rect.right() - left - 36.0,
                        );
                        if !filter.is_empty() {
                            if let Some(parent) =
                                row.path.parent().filter(|p| !p.as_os_str().is_empty())
                            {
                                text_at(
                                    ui.painter(),
                                    pos2(label.right() + 8.0, y),
                                    Align2::LEFT_CENTER,
                                    &slashed(parent),
                                    FontId::proportional(TEXT_META),
                                    colors.muted,
                                    rect.right() - label.right() - 28.0,
                                );
                            }
                        }
                        if modified {
                            ui.painter().circle_filled(
                                pos2(rect.right() - 10.0, y),
                                3.0,
                                colors.accent,
                            );
                        }
                        if response.clicked() {
                            clicked = Some((row.path.clone(), row.folder));
                        }
                        egui::Popup::context_menu(&response)
                            .width(200.0)
                            .show(|ui| {
                                if let Some(choice) = file_menu(ui, row, self.project.as_ref()) {
                                    chosen = Some((row.path.clone(), row.folder, choice));
                                }
                            });
                    }
                });
        });
        match clicked {
            Some((path, true)) => {
                if !self.collapsed.remove(&path) {
                    self.collapsed.insert(path);
                }
            }
            Some((path, false)) => {
                if let Err(error) = self.select_file(path) {
                    self.error = Some(error.to_string());
                }
            }
            None => {}
        }
        if let Some((path, folder, choice)) = chosen {
            self.run_file_choice(ui, path, folder, choice);
        }
    }

    fn run_file_choice(&mut self, ui: &Ui, path: PathBuf, folder: bool, choice: FileChoice) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            return;
        };
        match choice {
            FileChoice::NewFile => {
                self.open_new_file();
                let parent = if folder {
                    Some(path.as_path())
                } else {
                    path.parent()
                };
                if let Some(parent) = parent.filter(|parent| !parent.as_os_str().is_empty()) {
                    self.new_file_name = format!("{}/", slashed(parent));
                }
            }
            FileChoice::Rename => {
                self.new_file_name = slashed(&path);
                self.dialog_focus = true;
                self.file_action = Some(FileAction::Rename(path));
            }
            FileChoice::Delete => self.file_action = Some(FileAction::Delete(path)),
            FileChoice::CopyPath => {
                ui.ctx().copy_text(root.join(&path).display().to_string());
                self.status = format!("Copied the path of {}", slashed(&path));
            }
            FileChoice::Reveal => {
                if let Err(error) = reveal(&root.join(&path)) {
                    self.error = Some(format!("The file manager did not open. {error}"));
                }
            }
        }
    }

    /// The filterable list of boards or environments. Returns a new choice.
    pub(crate) fn target_list(&mut self, ui: &mut Ui, max_height: f32) -> Option<String> {
        let colors = palette(self.settings.theme);
        let arduino = self.project.as_ref().map(Project::kind) == Some(ProjectKind::Arduino);
        let mut targets = if arduino {
            kiln_build::catalog::choices(&self.boards)
        } else {
            self.boards.iter().map(|t| (t, true)).collect()
        };
        if targets.len() > 8 {
            field(
                ui,
                &mut self.board_filter,
                "Search by board, family or ID",
                f32::INFINITY,
            );
            let filter = self.board_filter.trim().to_lowercase();
            targets.retain(|(t, _)| kiln_build::catalog::matches(t, &filter));
            ui.add_space(SPACE_XS);
        }
        if arduino {
            use kiln_build::catalog::{chip_label, esp_chip, is_esp32, ESP_FAMILIES};
            let chip_title = |value| match value {
                None => "All boards".to_owned(),
                Some("*") => "All ESP32".to_owned(),
                Some(id) => chip_label(id),
            };
            ui.horizontal_wrapped(|ui| {
                crate::components::combo("chip-family", "Board family")
                    .width(116.0)
                    .selected_text(chip_title(self.board_chip))
                    .show_ui(ui, |ui| {
                        for option in [None, Some("*")]
                            .into_iter()
                            .chain(ESP_FAMILIES.iter().copied().map(Some))
                        {
                            ui.selectable_value(&mut self.board_chip, option, chip_title(option));
                        }
                    });
                targets.retain(|(t, _)| match self.board_chip {
                    None => true,
                    Some("*") => is_esp32(&t.id),
                    Some(chip) => esp_chip(&t.id) == Some(chip),
                });
                let installed = targets.iter().filter(|(_, ready)| *ready).count();
                note(ui, &format!("{} of {} ready", installed, targets.len()));
            });
            ui.add_space(SPACE_XS);
        }
        let current = if arduino {
            kiln_build::catalog::base(&self.selected_board)
        } else {
            self.selected_environment.clone()
        };
        if targets.is_empty() {
            note(ui, "No matches. Try a shorter name.");
        }
        let height = if arduino { 40.0 } else { 28.0 };
        let mut chosen = None;
        let list = ScrollArea::vertical()
            .id_salt(("target-list", self.board_chip, &self.board_filter))
            .max_height(max_height)
            .auto_shrink([false, true]);
        crate::components::virtual_rows(ui, list, height, targets.len(), |ui, range| {
            for (target, ready) in &targets[range] {
                let selected = current == target.id;
                let (rect, response) = list_row(ui, height, selected, &target.name);
                let width = rect.width() - 34.0;
                let y = rect.center().y - if arduino { 8.0 } else { 0.0 };
                text_at(
                    ui.painter(),
                    pos2(rect.left() + 8.0, y),
                    Align2::LEFT_CENTER,
                    &target.name,
                    FontId::proportional(TEXT_BODY),
                    colors.text,
                    width,
                );
                if arduino {
                    text_at(
                        ui.painter(),
                        pos2(rect.left() + 8.0, rect.center().y + 8.0),
                        Align2::LEFT_CENTER,
                        &format!(
                            "{} · {}",
                            if *ready { "Ready" } else { "Install" },
                            target.id
                        ),
                        FontId::monospace(TEXT_META),
                        if *ready {
                            colors.secondary
                        } else {
                            colors.text_secondary
                        },
                        width,
                    );
                }
                let response = if let Some(chip) = kiln_build::catalog::esp_chip(&target.id) {
                    response.on_hover_text(format!(
                        "{} · {}\n{}",
                        target.name,
                        chip.to_uppercase(),
                        target.id
                    ))
                } else {
                    response
                };
                if selected {
                    check(ui, pos2(rect.right() - 14.0, rect.center().y));
                }
                if response.clicked() {
                    chosen = Some(target.id.clone());
                }
            }
        });
        chosen
    }

    fn show_boards_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let arduino = self.project.as_ref().map(Project::kind) == Some(ProjectKind::Arduino);
        let inset = Frame::new().inner_margin(Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8));
        let details_height = ui.available_height() * 0.58;
        // Ports and the manual entry stay put while the board list scrolls.
        egui::Panel::bottom("board-details")
            .resizable(false)
            .frame(Frame::new().fill(colors.surface).inner_margin(Margin {
                left: SPACE_SM as i8,
                right: SPACE_SM as i8,
                top: SPACE_MD as i8,
                bottom: SPACE_SM as i8,
            }))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("board-settings")
                    .max_height(details_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = SPACE_XS;
                        self.board_details(ui, arduino);
                        ui.add_space(SPACE_MD);
                        caption(ui, "Ports");
                        let mut chosen = None;
                        if self.ports.is_empty() {
                            note(ui, "No serial ports found.");
                        }
                        ScrollArea::vertical()
                            .id_salt("port-list")
                            .max_height(140.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for port in &self.ports {
                                    let selected = self.selected_port == port.name;
                                    let detail = port.description.as_deref().unwrap_or_default();
                                    if menu_row(ui, &port.name, detail, selected) {
                                        chosen = Some(port.name.clone());
                                    }
                                }
                            });
                        if let Some(port) = chosen {
                            self.select_port(port);
                        }
                    });
            });
        inset.show(ui, |ui| {
            if !arduino && self.boards.is_empty() {
                note(ui, "Add an environment to platformio.ini.");
                return;
            }
            let height = ui.available_height();
            if let Some(id) = self.target_list(ui, height) {
                self.select_listed_target(id);
            }
        });
    }

    fn board_details(&mut self, ui: &mut Ui, arduino: bool) {
        if self.project.as_ref().map(Project::kind) == Some(ProjectKind::MicroPython) {
            ui.label("MicroPython · main.py");
            ui.label("Verify checks Python syntax. Upload opens a review of the files to replace on a board already running MicroPython. Reset to start it.");
            return;
        }
        if crate::components::text_button(
            ui,
            "Board reference…",
            crate::components::ButtonKind::Quiet,
            true,
        )
        .clicked()
        {
            self.open_board_reference();
        }
        let (label, selected, hint) = if arduino {
            ("Board ID (FQBN)", &self.selected_board, "arduino:avr:uno")
        } else {
            ("Environment", &self.selected_environment, "uno")
        };
        caption(ui, label);
        let draft = ui.scope_id().with(("target-draft", arduino));
        let mut id = ui
            .data_mut(|data| data.remove_temp::<String>(draft))
            .unwrap_or_else(|| selected.clone());
        let input = field(ui, &mut id, hint, f32::INFINITY);
        if input.lost_focus() {
            if !id.trim().is_empty() && id.trim() != selected {
                self.select_target(id.trim().to_owned());
            }
        } else if input.has_focus() {
            ui.data_mut(|data| data.insert_temp(draft, id));
        }
        if arduino {
            if let Some(firmware) = pico_firmware(&self.selected_board) {
                ui.hyperlink_to("MicroPython firmware", firmware)
                    .on_hover_text("Open the firmware and BOOTSEL instructions for this model. Kiln builds Arduino sketches for this board.");
            }
            self.board_form(ui);
        }
    }

    pub(crate) fn select_listed_target(&mut self, id: String) {
        if self.project.as_ref().map(Project::kind) == Some(ProjectKind::Arduino)
            && kiln_build::catalog::base(&self.selected_board) == id
        {
            if !kiln_build::catalog::installed(&self.boards, &id) {
                self.show_activity(Activity::Boards);
            }
            return;
        }
        self.select_target(id);
    }

    pub(crate) fn editor_history(&mut self, redo: bool) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        if let Ok(mut editors) = self.editors.lock() {
            let result = if redo {
                editors.redo(&path)
            } else {
                editors.undo(&path)
            };
            if let Err(error) = result {
                self.error = Some(error.to_string());
            }
        }
        self.completion.close();
        self.sync_active_editor();
    }

    pub(crate) fn open_folder(&mut self) {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            self.open_path = path.to_string_lossy().into_owned();
            self.open_path_from_input();
        }
    }

    pub(crate) fn open_path_from_input(&mut self) {
        // Explorer's "Copy as path" wraps the path in quotes.
        let path = PathBuf::from(self.open_path.trim().trim_matches('"'));
        match Project::open(path) {
            Ok(project) => {
                if let Err(error) = self.open_project(project) {
                    self.error = Some(error.to_string());
                }
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
}

fn pico_firmware(id: &str) -> Option<&'static str> {
    match kiln_build::catalog::base(id).as_str() {
        "rp2040:rp2040:rpipico" | "arduino:mbed_rp2040:pico" => {
            Some("https://micropython.org/download/RPI_PICO/")
        }
        "rp2040:rp2040:rpipicow" => Some("https://micropython.org/download/RPI_PICO_W/"),
        "rp2040:rp2040:rpipico2" => Some("https://micropython.org/download/RPI_PICO2/"),
        "rp2040:rp2040:rpipico2w" => Some("https://micropython.org/download/RPI_PICO2_W/"),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum FileChoice {
    NewFile,
    Rename,
    Delete,
    CopyPath,
    Reveal,
}

fn file_menu(ui: &mut Ui, row: &TreeRow, project: Option<&Project>) -> Option<FileChoice> {
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut choice = None;
    let mut add = |ui: &mut Ui, label: &str, value| {
        if menu_row(ui, label, "", false) {
            choice = Some(value);
            ui.close();
        }
    };
    add(ui, "New file here…", FileChoice::NewFile);
    // Without its main file the folder is no longer a project.
    let main = project.and_then(|project| project.main_file().ok());
    if !row.folder && main.as_ref() != Some(&row.path) {
        add(ui, "Rename…", FileChoice::Rename);
        add(ui, "Delete…", FileChoice::Delete);
    }
    ui.separator();
    add(ui, "Copy path", FileChoice::CopyPath);
    add(ui, "Show in file manager", FileChoice::Reveal);
    choice
}

/// Show a file in the system's file manager.
pub(crate) fn reveal(path: &Path) -> std::io::Result<()> {
    let mut command;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command = std::process::Command::new("explorer.exe");
        // Explorer reads its own command line and wants only the path quoted.
        command.raw_arg(format!("/select,\"{}\"", path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        command = std::process::Command::new("open");
        command.arg("-R").arg(path);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        command = std::process::Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(path));
    }
    command.spawn().map(drop)
}

/// The title strip of a side panel, with its actions on the right.
pub(crate) fn panel_header(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    let colors = app_palette(ui);
    Frame::new()
        .inner_margin(Margin {
            left: SPACE_MD as i8,
            right: 6,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(STRIP_HEIGHT);
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.label(
                    RichText::new(title)
                        .font(semibold(TEXT_BODY))
                        .color(colors.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), actions);
            });
        });
}

/// A small heading over a block of controls.
pub(crate) fn caption(ui: &mut Ui, text: &str) {
    let colors = app_palette(ui);
    ui.label(
        RichText::new(text)
            .font(semibold(TEXT_SMALL))
            .color(colors.text_secondary),
    );
    ui.add_space(SPACE_XS);
}

/// One quiet line standing in for an empty list.
pub(crate) fn note(ui: &mut Ui, text: &str) {
    let colors = app_palette(ui);
    Frame::new()
        .inner_margin(Margin::symmetric(SPACE_SM as i8, 6))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(TEXT_SMALL).color(colors.muted));
        });
}

fn check(ui: &Ui, center: egui::Pos2) {
    icons::paint_centered(
        ui.painter(),
        Icon::Check,
        center,
        13.0,
        app_palette(ui).accent,
    );
}

/// A coloured letter for the file type: quicker to scan than identical icons.
pub(crate) fn file_mark(ui: &Ui, path: &Path, center: egui::Pos2) {
    let colors = app_palette(ui);
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let (letter, color) = match extension.as_str() {
        "ino" | "pde" => ("A", colors.accent),
        "h" | "hpp" => ("H", colors.series(3)),
        "c" | "cpp" | "cc" => ("C", colors.series(2)),
        "ini" => ("P", colors.secondary),
        _ => {
            icons::paint_centered(ui.painter(), Icon::File, center, 13.0, colors.muted);
            return;
        }
    };
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        letter,
        semibold(TEXT_SMALL),
        color,
    );
}

pub(crate) fn menu_heading(ui: &mut Ui, text: &str) {
    let colors = app_palette(ui);
    ui.horizontal(|ui| {
        ui.add_space(SPACE_SM);
        ui.label(
            RichText::new(text)
                .font(semibold(TEXT_SMALL))
                .color(colors.muted),
        );
    });
    ui.add_space(SPACE_XS);
}

pub(crate) fn menu_note(ui: &mut Ui, text: &str) {
    note(ui, text);
}

/// A menu line: a label, and a quieter detail or shortcut on the right.
pub(crate) fn menu_row(ui: &mut Ui, title: &str, detail: &str, selected: bool) -> bool {
    let colors = app_palette(ui);
    let (rect, response) = list_row(ui, 28.0, selected, title);
    let y = rect.center().y;
    let label = text_at(
        ui.painter(),
        pos2(rect.left() + 8.0, y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(TEXT_BODY),
        colors.text,
        rect.width() - 34.0,
    );
    let right = rect.right() - if selected { 28.0 } else { 8.0 };
    if selected {
        check(ui, pos2(rect.right() - 14.0, y));
    }
    let room = right - label.right() - 14.0;
    if !detail.is_empty() && room > 24.0 {
        text_at(
            ui.painter(),
            pos2(right, y),
            Align2::RIGHT_CENTER,
            detail,
            FontId::proportional(TEXT_SMALL),
            colors.muted,
            room,
        );
    }
    response.clicked()
}

pub(crate) fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(crate) fn board_label(targets: &[kiln_build::Target], fqbn: &str) -> String {
    let base = kiln_build::catalog::base(fqbn);
    targets
        .iter()
        .chain(kiln_build::catalog::STARTERS.iter())
        .find(|target| target.id == base)
        .map(|target| target.name.clone())
        .unwrap_or_else(|| {
            // An unlisted board is named by its last ID segment, without
            // options such as `:cpu=atmega328`.
            fqbn.split(':')
                .take(3)
                .last()
                .filter(|value| !value.is_empty())
                .unwrap_or("Choose a board")
                .to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<TreeRow> {
        tree_rows(&["Blink.ino", "src/b.cpp", "src/deep/x.h", "Arduino.h"].map(PathBuf::from))
    }

    #[test]
    fn root_files_are_not_listed_inside_a_folder() {
        let shape: Vec<_> = rows()
            .into_iter()
            .map(|row| (row.name, row.depth, row.folder))
            .collect();
        assert_eq!(
            shape,
            [
                ("src".into(), 0, true),
                ("deep".into(), 1, true),
                ("x.h".into(), 2, false),
                ("b.cpp".into(), 1, false),
                ("Arduino.h".into(), 0, false),
                ("Blink.ino".into(), 0, false),
            ]
        );
    }

    #[test]
    fn collapsing_hides_only_what_is_inside() {
        let rows = rows();
        let names = |collapsed: &[&str]| -> Vec<String> {
            let collapsed = collapsed.iter().map(PathBuf::from).collect();
            visible_rows(&rows, &collapsed)
                .into_iter()
                .map(|row| row.name.clone())
                .collect()
        };
        assert_eq!(names(&["src"]), ["src", "Arduino.h", "Blink.ino"]);
        let deep = Path::new("src").join("deep");
        assert_eq!(
            names(&[deep.to_str().unwrap()]),
            ["src", "deep", "b.cpp", "Arduino.h", "Blink.ino"]
        );
    }

    #[test]
    fn unlisted_boards_are_named_without_their_options() {
        assert_eq!(
            board_label(&[], "arduino:avr:nano:cpu=atmega328"),
            "Arduino Nano"
        );
        assert_eq!(board_label(&[], ""), "Choose a board");
    }
}
