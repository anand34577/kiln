//! The bottom dock: build output, problems, the serial monitor, the plotter and
//! the terminal.

use std::{borrow::Cow, collections::BTreeMap, path::Path};

use egui::{
    pos2, Align, Align2, Color32, FontId, Frame, Key, Label, Layout, Margin, Modifiers, RichText,
    ScrollArea, Ui,
};
use egui_plot::{Line, Plot, PlotPoints};
use kiln_build::DiagnosticSeverity;
use kiln_core::LineEnding;

use crate::{
    app::{ConsoleTab, KilnApp},
    components::{
        action_button, combo, empty_state, field, hairline, icon_button, icon_button_enabled, led,
        list_row, segmented, tab, text_at, text_button, ButtonKind,
    },
    icons::{self, Icon},
    insight::severity_tone,
    theme::{palette, Palette, SPACE_MD, SPACE_SM, STRIP_HEIGHT, TEXT_BODY, TEXT_SMALL},
    views::slashed,
};

const BAUD_RATES: [u32; 13] = [
    300, 9_600, 19_200, 38_400, 57_600, 74_880, 115_200, 230_400, 250_000, 460_800, 500_000,
    1_000_000, 2_000_000,
];

impl KilnApp {
    pub(crate) fn show_console(&mut self, ui: &mut Ui) {
        // Short contents must not pull the panel's edge down.
        ui.set_min_height(ui.available_height());
        ui.spacing_mut().item_spacing.y = 0.0;
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_MD as i8, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(STRIP_HEIGHT - 1.0);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    self.dock_tabs(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_SM;
                        if icon_button(ui, Icon::Close, false, "Hide panel  (Ctrl+J)").clicked() {
                            self.console_open = false;
                            self.persist_preferences();
                        }
                        self.dock_actions(ui);
                    });
                });
            });
        hairline(ui);
        match self.console_tab {
            ConsoleTab::Output => self.show_output(ui),
            ConsoleTab::Problems => self.show_problems(ui),
            ConsoleTab::Serial => self.show_serial(ui),
            ConsoleTab::Plotter => self.show_plotter(ui),
            ConsoleTab::Memory => self.show_memory(ui),
            ConsoleTab::Terminal => self.show_terminal(ui),
            ConsoleTab::Tests => self.tests_panel(ui),
            ConsoleTab::History => self.history_panel(ui),
        }
    }

    fn dock_tabs(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let found = self.problems();
        let errors = found
            .iter()
            .any(|problem| problem.severity == DiagnosticSeverity::Error);
        let problems = (!found.is_empty()).then(|| {
            let tone = if errors { colors.error } else { colors.warning };
            (found.len().to_string(), tone)
        });
        let live = (self.monitoring() || self.second.connected() || self.debug.simulating())
            .then(|| ("●".to_owned(), colors.secondary));
        let tabs = [
            (ConsoleTab::Output, "Output", None),
            (ConsoleTab::Problems, "Problems", problems),
            (ConsoleTab::Serial, "Serial", live),
            (ConsoleTab::Plotter, "Plotter", None),
            (ConsoleTab::Memory, "Memory", None),
            (ConsoleTab::Terminal, "Terminal", None),
            (ConsoleTab::Tests, "Tests", None),
            (ConsoleTab::History, "History", None),
        ];
        if ui.available_width() < 920. {
            combo("dock-pages", "Panel")
                .selected_text(tabs.iter().find(|t| t.0 == self.console_tab).unwrap().1)
                .show_ui(ui, |ui| {
                    for (kind, label, _) in tabs {
                        if ui
                            .selectable_label(self.console_tab == kind, label)
                            .clicked()
                        {
                            self.open_dock(kind);
                        }
                    }
                });
            return;
        }
        for (kind, label, badge) in tabs {
            if tab(ui, label, badge, self.console_tab == kind).clicked() {
                self.open_dock(kind);
            }
        }
    }

    /// The controls that belong to the visible tab, right to left.
    fn dock_actions(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        match self.console_tab {
            ConsoleTab::Output => {
                let any = !self.build_output.is_empty();
                if text_button(ui, "Clear", ButtonKind::Quiet, any && !self.busy).clicked() {
                    self.build_output.clear();
                }
                if icon_button_enabled(ui, Icon::Copy, false, any, "Copy output").clicked() {
                    ui.ctx().copy_text(self.build_output.clone());
                    self.status = "Copied build output".into();
                }
            }
            ConsoleTab::Problems => {
                let any = !self.diagnostics.is_empty();
                if text_button(ui, "Clear", ButtonKind::Quiet, any)
                    .on_hover_text("Forget the last build's messages")
                    .clicked()
                {
                    self.diagnostics.clear();
                }
                if any && text_button(ui, "Ask assistant", ButtonKind::Quiet, true).clicked() {
                    self.ask_assistant(
                        kiln_agent::AgentMode::Agent,
                        "The last build failed. Find the cause, fix it and compile again.",
                    );
                }
            }
            ConsoleTab::Serial => {
                self.serial_controls(ui);
            }
            ConsoleTab::Plotter => {
                self.serial_controls(ui);
            }
            ConsoleTab::Memory => {}
            ConsoleTab::Tests | ConsoleTab::History => {}
            ConsoleTab::Terminal => {
                let running = self.terminal.as_ref().is_some_and(|t| t.running());
                if text_button(ui, "Clear", ButtonKind::Quiet, running).clicked() {
                    self.clear_terminal();
                }
                if text_button(ui, "Restart", ButtonKind::Quiet, true).clicked() {
                    self.restart_terminal();
                }
                if let Some(terminal) = &self.terminal {
                    let program = Path::new(terminal.program())
                        .file_stem()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| terminal.program().to_owned());
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if running {
                            program
                        } else {
                            format!("{program} exited")
                        })
                        .size(TEXT_SMALL)
                        .color(colors.muted),
                    )
                    .on_hover_text(terminal.directory().display().to_string());
                    led(
                        ui,
                        if running {
                            colors.secondary
                        } else {
                            colors.muted
                        },
                    );
                }
            }
        }
    }

    /// Connect, line ending and baud rate: shared by the monitor and plotter.
    fn serial_controls(&mut self, ui: &mut Ui) {
        if self.debug.simulating() {
            let colors = palette(self.settings.theme);
            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("Simulated board")
                    .size(TEXT_SMALL)
                    .color(colors.secondary),
            );
            return;
        }
        let open = self.monitoring();
        let present = self.selected_port_present();
        let waiting = self.reconnect.is_some();
        let valid = self.studio.matches_port(&self.ports, &self.selected_port);
        ui.add_space(4.0);
        let ready = !self.busy && (open || waiting || valid);
        let label = if open {
            "Disconnect"
        } else if waiting {
            "Stop waiting"
        } else if !self.selected_port.is_empty() && !present {
            "Port offline"
        } else {
            "Connect"
        };
        let connect = text_button(ui, label, ButtonKind::Secondary, ready);
        let connect = if self.selected_port.is_empty() {
            connect.on_disabled_hover_text("Choose a port in the header first")
        } else if !present && !waiting {
            connect.on_disabled_hover_text(
                "This port is offline. Kiln refreshes the port list automatically.",
            )
        } else if !valid && !open && !waiting {
            connect.on_disabled_hover_text(
                "The remembered device is offline or ambiguous. Choose its current port.",
            )
        } else {
            connect
        };
        if connect.clicked() {
            self.toggle_serial();
        }
        let more = self.second.expanded || self.second.connected();
        let tip = "Record to a file, or watch a second board";
        if self.console_tab == ConsoleTab::Serial
            && icon_button(ui, Icon::Boards, more, tip).clicked()
            && !self.second.connected()
        {
            self.second.expanded = !self.second.expanded;
        }
        ui.add_enabled_ui(!open, |ui| {
            let before = self.baud_rate;
            combo("serial-baud", "Serial speed")
                .width(96.0)
                .selected_text(format!("{} baud", self.baud_rate))
                .height(320.0)
                .show_ui(ui, |ui| {
                    for baud in BAUD_RATES {
                        ui.selectable_value(&mut self.baud_rate, baud, baud.to_string());
                    }
                })
                .response
                .on_disabled_hover_text("Disconnect to change the baud rate");
            if before != self.baud_rate {
                self.persist_preferences();
            }
        });
    }

    fn show_output(&mut self, ui: &mut Ui) {
        if self.build_output.is_empty() {
            if self.busy {
                empty_state(ui, Icon::Terminal, &self.status, "", None);
            } else if empty_state(
                ui,
                Icon::Terminal,
                "No build output yet",
                "Verify compiles the project and shows the toolchain's output here.",
                Some("Verify"),
            ) {
                self.run_build(false);
            }
            return;
        }
        let colors = palette(self.settings.theme);
        log_view(ui, "build-output", &self.build_output, |line| {
            line_tone(line, &colors)
        });
    }

    fn show_problems(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let problems = self.problems();
        if problems.is_empty() {
            empty_state(
                ui,
                Icon::Check,
                "No problems",
                "Errors and warnings from the last build, and pin conflicts, are listed here.",
                None,
            );
            return;
        }
        let (mut jump, mut library) = (None, None);
        let explained = problems.iter().any(|problem| problem.explanation.is_some());
        let height = if explained { 44.0 } else { 28.0 };
        let list = ScrollArea::vertical()
            .id_salt("problems-list")
            .auto_shrink([false, false]);
        crate::components::virtual_rows(ui, list, height, problems.len(), |ui, range| {
            Frame::new()
                .inner_margin(Margin::symmetric(6, 0))
                .show(ui, |ui| {
                    for problem in &problems[range] {
                        let tone = severity_tone(problem.severity, &colors);
                        let kind = match problem.severity {
                            DiagnosticSeverity::Error => "Error",
                            DiagnosticSeverity::Warning => "Warning",
                            DiagnosticSeverity::Note => "Note",
                        };
                        let name = format!("{kind}: {}", problem.message);
                        let (rect, response) = list_row(ui, height, false, &name);
                        let center = rect.center().y;
                        let y = center
                            - if problem.explanation.is_some() {
                                9.0
                            } else {
                                0.0
                            };
                        icons::paint_centered(
                            ui.painter(),
                            Icon::Warning,
                            pos2(rect.left() + 14.0, y),
                            14.0,
                            tone,
                        );
                        let location = problem
                            .path
                            .as_ref()
                            .map(|path| match problem.column {
                                1 => format!("{}:{}", slashed(path), problem.line),
                                column => format!("{}:{}:{column}", slashed(path), problem.line),
                            })
                            .unwrap_or_default();
                        let place = text_at(
                            ui.painter(),
                            pos2(rect.right() - 8.0, y),
                            Align2::RIGHT_CENTER,
                            &location,
                            FontId::monospace(TEXT_SMALL),
                            colors.muted,
                            rect.width() * 0.4,
                        );
                        let left = rect.left() + 28.0;
                        text_at(
                            ui.painter(),
                            pos2(left, y),
                            Align2::LEFT_CENTER,
                            &problem.message,
                            FontId::proportional(TEXT_BODY),
                            colors.text,
                            place.left() - left - 16.0,
                        );
                        let mut about = format!("{}\n{location}", problem.message);
                        if let Some(found) = &problem.explanation {
                            let advice = format!("{} {}", found.cause, found.fix);
                            let mut right = rect.right() - 8.0;
                            if let Some(name) = &found.library {
                                let area = egui::Rect::from_min_max(
                                    pos2(right - 150.0, center),
                                    pos2(right, rect.bottom()),
                                );
                                let mut side = ui.new_child(
                                    egui::UiBuilder::new()
                                        .id_salt(("library", response.id))
                                        .max_rect(area)
                                        .layout(Layout::right_to_left(Align::Center)),
                                );
                                let label = format!("Find {name}");
                                let find = side
                                    .link(RichText::new(label).size(TEXT_SMALL))
                                    .on_hover_text("Look for this library in the library manager");
                                if find.clicked() {
                                    library = Some(name.clone());
                                }
                                right = find.rect.left();
                            }
                            text_at(
                                ui.painter(),
                                pos2(left, center + 9.0),
                                Align2::LEFT_CENTER,
                                &advice,
                                FontId::proportional(TEXT_SMALL),
                                colors.text_secondary,
                                right - left - 16.0,
                            );
                            about = format!("{about}\n\n{advice}");
                        }
                        if response.on_hover_text(about).clicked() {
                            let path = problem.path.clone();
                            jump = path.map(|path| (path, problem.line, problem.column));
                        }
                    }
                });
        });
        if let Some(name) = library {
            self.find_library(&name);
        } else if let Some((path, line, column)) = jump {
            self.go_to(path, line, column);
        }
    }

    fn show_serial(&mut self, ui: &mut Ui) {
        self.second_controls(ui);
        let colors = palette(self.settings.theme);
        let simulated = self.debug.simulating();
        let open = simulated || self.monitoring();
        egui::Panel::bottom("serial-input")
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(colors.surface)
                    .inner_margin(Margin::symmetric(SPACE_SM as i8, 6)),
            )
            .show(ui, |ui| {
                ui.add_enabled_ui(open, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let send = action_button(
                            ui,
                            "Send",
                            Some(Icon::ArrowUp),
                            ButtonKind::Secondary,
                            open,
                        )
                        .clicked();
                        let before = self.line_ending;
                        combo("serial-line-ending", "Line ending")
                            .width(92.0)
                            .selected_text(self.line_ending.label())
                            .show_ui(ui, |ui| {
                                for ending in LineEnding::ALL {
                                    ui.selectable_value(
                                        &mut self.line_ending,
                                        ending,
                                        ending.label(),
                                    );
                                }
                            })
                            .response
                            .on_hover_text("Added to the end of every line you send");
                        if before != self.line_ending {
                            self.persist_preferences();
                        }
                        let hint = if open {
                            "Send to the board"
                        } else {
                            "Connect to send"
                        };
                        let width = ui.available_width() - 8.0;
                        let input = field(ui, &mut self.serial_input, hint, width);
                        if input.has_focus() {
                            self.recall_serial_history(ui);
                        }
                        if crate::components::submitted(ui, &input) || send {
                            self.send_serial();
                            input.request_focus();
                        }
                    });
                });
            });
        let empty = self.serial.is_empty();
        if !empty {
            self.serial_tools(ui);
        }
        self.crash_card(ui);
        if !empty {
            self.serial_log(ui, &colors);
        } else if self.reconnect.is_some() {
            empty_state(
                ui,
                Icon::Serial,
                "Waiting for the board",
                &format!(
                    "{} went away. Kiln connects again when it is back.",
                    self.selected_port
                ),
                None,
            );
        } else if open {
            empty_state(
                ui,
                Icon::Serial,
                "Waiting for data",
                &if simulated {
                    "The simulated board has printed nothing yet.".to_owned()
                } else {
                    format!(
                    "Connected to {} at {} baud. If text looks scrambled, match the rate in Serial.begin().",
                    self.selected_port, self.baud_rate
                )
                },
                None,
            );
        } else if self.selected_port.is_empty() {
            if empty_state(
                ui,
                Icon::Serial,
                "No port chosen",
                "Plug in a board. Kiln detects it automatically; then choose its port in the header.",
                Some("Rescan ports"),
            ) {
                self.refresh_ports();
            }
        } else if !self.selected_port_present() {
            empty_state(
                ui,
                Icon::Serial,
                "Port offline",
                &format!(
                    "{} is not connected. Kiln checks for boards automatically; connect when it reappears.",
                    self.selected_port
                ),
                None,
            );
        } else if !self.studio.matches_port(&self.ports, &self.selected_port) {
            empty_state(
                ui,
                Icon::Serial,
                "Device unavailable",
                &format!(
                    "The selected device is not available on {}. Choose its current port in the header.",
                    self.selected_port
                ),
                None,
            );
        } else {
            empty_state(
                ui,
                Icon::Serial,
                "Not connected",
                &format!("Connect to read what {} sends.", self.selected_port),
                None,
            );
        }
    }

    /// How the log is shown, and what to do with it.
    fn serial_tools(&mut self, ui: &mut Ui) {
        tool_row(ui, |ui| {
            if text_button(ui, "Clear", ButtonKind::Quiet, true).clicked() {
                self.clear_serial();
            }
            if text_button(ui, "Save…", ButtonKind::Quiet, true).clicked() {
                let text = self.serial.export();
                self.save_text("serial-log.txt", &text);
            }
            if icon_button(ui, Icon::Copy, false, "Copy what is shown").clicked() {
                ui.ctx().copy_text(self.serial.export());
                self.status = "Copied serial log".into();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(SPACE_SM);
                segmented(ui, &[(false, "Text"), (true, "Hex")], &mut self.serial.hex);
                if !self.serial.hex {
                    ui.checkbox(&mut self.serial.timestamps, "Times")
                        .on_hover_text("Time since the first byte, as minutes:seconds");
                    let width = (ui.available_width() - 8.0).clamp(60.0, 220.0);
                    field(ui, &mut self.serial.filter, "Filter lines", width);
                }
            });
        });
    }

    fn serial_log(&self, ui: &mut Ui, colors: &Palette) {
        if self.serial.hex {
            let rows = self.serial.hex_rows();
            log_rows(ui, "serial-hex", rows, |row| {
                (self.serial.hex_row(row).into(), colors.text)
            });
            return;
        }
        let lines = self.serial.shown();
        if lines.is_empty() {
            crate::views::note(ui, "No line matches the filter.");
            return;
        }
        log_rows(ui, "serial-log", lines.len(), |row| {
            let (at, text) = lines[row];
            let shown = if self.serial.timestamps {
                format!("{}  {text}", crate::monitor::clock(at)).into()
            } else {
                text.into()
            };
            (shown, serial_tone(text, colors))
        });
    }

    /// Ask where to put `text` and write it there.
    fn save_text(&mut self, name: &str, text: &str) {
        let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() else {
            return;
        };
        match std::fs::write(&path, text) {
            Ok(()) => self.status = format!("Saved {}", path.display()),
            Err(error) => self.error = Some(format!("Could not save the file. {error}")),
        }
    }

    /// Up and Down step through earlier lines, as in a shell.
    fn recall_serial_history(&mut self, ui: &Ui) {
        let (up, down) = ui.input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::ArrowUp),
                input.consume_key(Modifiers::NONE, Key::ArrowDown),
            )
        });
        let count = self.serial_history.len();
        if count == 0 || up == down {
            return;
        }
        let next = match self.serial_history_index {
            None if up => Some(count - 1),
            None => return,
            Some(index) if up => Some(index.saturating_sub(1)),
            Some(index) => Some(index + 1).filter(|index| *index < count),
        };
        self.serial_history_index = next;
        self.serial_input = next
            .map(|index| self.serial_history[index].clone())
            .unwrap_or_default();
    }

    fn show_plotter(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        if self.plot.frames().is_empty() {
            empty_state(
                ui,
                Icon::Plotter,
                "Nothing to plot yet",
                "Connect, then print numbers from the sketch. Separate values with commas, or name them: temperature:21.5",
                None,
            );
            return;
        }
        let mut series: BTreeMap<String, Vec<[f64; 2]>> = BTreeMap::new();
        for (index, frame) in self.plot.decimated(2_000) {
            for (name, value) in &frame.values {
                series
                    .entry(name.clone())
                    .or_default()
                    .push([index as f64, *value]);
            }
        }
        tool_row(ui, |ui| {
            if text_button(ui, "Clear", ButtonKind::Quiet, true).clicked() {
                self.plot.clear();
            }
            if text_button(ui, "Save CSV…", ButtonKind::Quiet, true).clicked() {
                let text = self.plot.to_csv();
                self.save_text("plot.csv", &text);
            }
            let label = if self.plot_paused { "Resume" } else { "Pause" };
            if text_button(ui, label, ButtonKind::Quiet, true).clicked() {
                self.plot_paused = !self.plot_paused;
            }
            let legend = ScrollArea::horizontal().auto_shrink([false, true]);
            legend.show(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_space(SPACE_MD);
                    for (index, (name, points)) in series.iter().enumerate() {
                        led(ui, colors.series(index));
                        ui.label(
                            RichText::new(name)
                                .size(TEXT_SMALL)
                                .color(colors.text_secondary),
                        );
                        if let Some([_, value]) = points.last() {
                            ui.label(
                                RichText::new(format!("{value}"))
                                    .font(FontId::monospace(TEXT_SMALL))
                                    .color(colors.text),
                            );
                        }
                        let bounds = |pick: fn(f64, f64) -> f64, from: f64| {
                            points.iter().map(|point| point[1]).fold(from, pick)
                        };
                        let low = bounds(f64::min, f64::INFINITY);
                        let high = bounds(f64::max, f64::NEG_INFINITY);
                        ui.label(
                            RichText::new(format!("{low} to {high}"))
                                .size(TEXT_SMALL)
                                .color(colors.muted),
                        )
                        .on_hover_text("Lowest and highest value on the plot");
                        ui.add_space(10.0);
                    }
                });
            });
        });
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
            .show(ui, |ui| {
                Plot::new("kiln-serial-plot")
                    .height(ui.available_height().max(60.0))
                    .show_background(false)
                    .grid_color(colors.border_strong)
                    .allow_scroll(false)
                    .label_formatter(|_| None)
                    .show(ui, |plot| {
                        for (index, (name, points)) in series.into_iter().enumerate() {
                            plot.line(
                                Line::new(name, PlotPoints::from(points))
                                    .color(colors.series(index))
                                    .width(1.5),
                            );
                        }
                    });
            });
    }
}

/// A selectable log that only lays out the lines in view, so a long build
/// scrolls as smoothly as a short one.
pub(crate) fn log_rows<'a>(
    ui: &mut Ui,
    id: &str,
    count: usize,
    line: impl Fn(usize) -> (Cow<'a, str>, Color32),
) {
    let font = FontId::monospace(TEXT_SMALL);
    let height = ui.fonts_mut(|fonts| fonts.row_height(&font)) + 2.0;
    let list = ScrollArea::both()
        .id_salt(id)
        .min_scrolled_height(0.0)
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .content_margin(Margin::symmetric(SPACE_MD as i8, 6));
    crate::components::virtual_rows(ui, list, height, count, |ui, range| {
        for (text, tone) in range.map(line) {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    // An empty label would collapse and take no selection.
                    let shown = if text.is_empty() { " " } else { &text };
                    ui.add(
                        Label::new(RichText::new(shown).font(font.clone()).color(tone))
                            .extend()
                            .selectable(true),
                    );
                },
            );
        }
    });
}

fn log_view(ui: &mut Ui, id: &str, text: &str, tone: impl Fn(&str) -> Color32) {
    let lines: Vec<&str> = text.lines().collect();
    log_rows(ui, id, lines.len(), |row| {
        (lines[row].into(), tone(lines[row]))
    });
}

/// A strip of controls inside a dock tab, filled from the right.
fn tool_row(ui: &mut Ui, controls: impl FnOnce(&mut Ui)) {
    let row = egui::vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(SPACE_SM);
        controls(ui);
    });
}

/// Log levels as ESP-IDF and Arduino-ESP32 print them, such as `E (12) wifi:`.
fn serial_tone(line: &str, colors: &Palette) -> Color32 {
    let level = |letter: char| {
        line.strip_prefix(letter)
            .is_some_and(|rest| rest.starts_with(" ("))
            || line.contains(&format!("][{letter}]["))
    };
    if level('E') || kiln_insight::crash::begins(line) {
        colors.error
    } else if level('W') {
        colors.warning
    } else {
        colors.text
    }
}

/// Colour build output so errors and warnings separate from the noise.
fn line_tone(line: &str, colors: &Palette) -> Color32 {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error:") || lower.starts_with("error ") || lower.contains("exit status") {
        colors.error
    } else if lower.contains("warning:") {
        colors.warning
    } else if lower.contains("sketch uses") || lower.contains("global variables use") {
        colors.secondary
    } else if lower.contains("note:")
        || lower.contains("in file included from")
        || lower.trim_start().starts_with("from ")
    {
        colors.muted
    } else {
        colors.text_secondary
    }
}

/// Recent serial traffic as small bars, newest on the right.
pub(crate) fn activity_strip(ui: &mut Ui, samples: &[u8], colors: &Palette) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(48.0, 12.0), egui::Sense::hover());
    let peak = samples.iter().copied().max().unwrap_or(1).max(1) as f32;
    for (index, sample) in samples.iter().rev().take(16).enumerate() {
        let height = (*sample as f32 / peak * rect.height()).max(1.0);
        let right = rect.right() - index as f32 * 3.0;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                pos2(right - 2.0, rect.bottom() - height),
                pos2(right, rect.bottom()),
            ),
            0.0,
            if *sample == 0 {
                colors.border_strong
            } else {
                colors.secondary
            },
        );
    }
    response.on_hover_text("Serial data received");
}
