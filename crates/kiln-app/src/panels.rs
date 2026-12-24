//! The tools panel, the problem banner and the status bar.

use egui::{Align, FontId, Frame, Label, Layout, Margin, RichText, ScrollArea, Ui};

use crate::{
    app::{ConsoleTab, KilnApp},
    components::{action_button, group, icon_button, inset, led, meter, text_button, ButtonKind},
    dock::activity_strip,
    icons::{self, Icon},
    theme::{palette, Palette, SPACE_MD, SPACE_XS, TEXT_BODY, TEXT_META, TEXT_SMALL},
};

impl KilnApp {
    pub(crate) fn show_utilities_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        ScrollArea::vertical()
            .id_salt("utilities-scroll")
            .auto_shrink([false, false])
            .content_margin(Margin::symmetric(SPACE_MD as i8, SPACE_XS as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                self.instruments.show(ui);group(ui, "Voltage divider", |ui| {
                    number(ui, "Input", &mut self.utility_vin, "V", 0.1);
                    number(ui, "R1 (top)", &mut self.utility_r1, "Ω", 10.0);
                    number(ui, "R2 (to ground)", &mut self.utility_r2, "Ω", 10.0);
                    let total = self.utility_r1 + self.utility_r2;
                    if total > 0.0 {
                        let output = self.utility_vin * self.utility_r2 / total;
                        result(ui, "Output", &format!("{output:.3} V"));
                    } else {
                        hint(ui, "R1 and R2 cannot both be zero.");
                    }
                });
                group(ui, "LED resistor", |ui| {
                    number(ui, "Supply", &mut self.led_supply, "V", 0.1);
                    number(ui, "LED forward voltage", &mut self.led_forward, "V", 0.1);
                    number(ui, "LED current", &mut self.led_current_ma, "mA", 0.5);
                    let drop = self.led_supply - self.led_forward;
                    if drop > 0.0 && self.led_current_ma > 0.0 {
                        let exact = drop / (self.led_current_ma / 1_000.0);
                        result(ui, "Exact", &format!("{exact:.0} Ω"));
                        result(ui, "Use E12 value", &ohms(next_e12(exact)));
                    } else {
                        hint(
                            ui,
                            "The supply must be higher than the LED's forward voltage.",
                        );
                    }
                });
                group(ui, "Connect an external agent", |ui| {
                    hint(
                        ui,
                        "Other AI tools can read, edit and build this project over MCP.",
                    );
                    let root = self
                        .project
                        .as_ref()
                        .map(|project| project.root().display().to_string())
                        .unwrap_or_default();
                    let command = format!("kiln mcp --stdio --project \"{root}\"");
                    inset(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(&command)
                                    .font(FontId::monospace(TEXT_META))
                                    .color(colors.text_secondary),
                            )
                            .wrap(),
                        );
                    });
                    ui.add_space(SPACE_XS);
                    if action_button(
                        ui,
                        "Copy command",
                        Some(Icon::Copy),
                        ButtonKind::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        ui.ctx().copy_text(command);
                        self.status = "Copied MCP command".into();
                    }
                    hint(ui, "Add --allow upload to let it flash your board.");
                });
                group(ui, "Board not showing up?", |ui| {
                    hint(
                        ui,
                        if cfg!(windows) {
                            "Try another USB cable: many only carry power. Clone boards need the CH340, CP210x or FTDI driver."
                        } else if cfg!(target_os = "linux") {
                            "Add your user to the dialout group, install your vendor's udev rules, then sign in again."
                        } else {
                            "Try another USB cable: many only carry power. Clone boards may need a CH340 or CP210x driver."
                        },
                    );
                    ui.add_space(SPACE_XS);
                    ui.horizontal_wrapped(|ui| {
                        if text_button(ui, "Rescan ports", ButtonKind::Secondary, true).clicked() {
                            self.refresh_ports();
                        }
                        if text_button(ui, "Guide me", ButtonKind::Secondary, true).clicked() {
                            self.open_first_upload();
                        }
                    });
                });
            });
    }

    pub(crate) fn show_problem_banner(&mut self, ui: &mut Ui) {
        let Some(error) = self.error.clone() else {
            return;
        };
        let colors = palette(self.settings.theme);
        Frame::new()
            .fill(
                colors
                    .error
                    .gamma_multiply(if colors.is_dark() { 0.14 } else { 0.08 }),
            )
            .inner_margin(Margin::symmetric(SPACE_MD as i8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(28.0);
                    let (mark, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
                    icons::paint(ui.painter(), Icon::Warning, mark, colors.error);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, Icon::Close, false, "Dismiss").clicked() {
                            self.error = None;
                        }
                        if !self.diagnostics.is_empty()
                            && !(self.console_open && self.console_tab == ConsoleTab::Problems)
                            && text_button(ui, "Show problems", ButtonKind::Secondary, true)
                                .clicked()
                        {
                            self.open_dock(ConsoleTab::Problems);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                Label::new(
                                    RichText::new(error.replace('\n', "  "))
                                        .size(TEXT_BODY)
                                        .color(colors.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(error);
                        });
                    });
                });
            });
    }

    pub(crate) fn show_status(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let working = self.busy || self.agent_busy || self.packages.running;
        let tone = if working {
            colors.warning
        } else if self.error.is_some() || self.insight.crash.is_some() {
            colors.error
        } else {
            colors.success
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            self.update_notice(ui);
            if self.setup.is_preparing() {
                figure(
                    ui,
                    &colors,
                    &format!("Toolchain {:.0}%", self.setup.fraction() * 100.0),
                );
            }
            if self.project.is_none() {
                figure(ui, &colors, concat!("Kiln ", env!("CARGO_PKG_VERSION")));
            } else {
                if let Some(branch) = self.git.branch() {
                    let changed = self.git.changed_files();
                    let text = match changed {
                        0 => branch.to_owned(),
                        _ => format!("{branch}, {changed} changed"),
                    };
                    figure(ui, &colors, &text);
                }
                if self.active_file.is_some() {
                    figure(ui, &colors, "UTF-8");
                    figure(ui, &colors, self.editor_endings.label());
                    figure(
                        ui,
                        &colors,
                        &format!("Ln {}, Col {}", self.cursor_line, self.cursor_column),
                    );
                }
                if let Some(size) = self.last_build.as_ref().map(|build| &build.size) {
                    if let (Some(used), Some(total)) = (size.ram_used, size.ram_total) {
                        meter(ui, "RAM", used, total);
                    }
                    if let (Some(used), Some(total)) = (size.flash_used, size.flash_total) {
                        meter(ui, "Flash", used, total);
                    }
                }
                if !self.serial_activity.is_empty() {
                    activity_strip(ui, &self.serial_activity, &colors);
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                led(ui, tone);
                let elapsed = match (self.build_started, &self.last_build) {
                    (Some(started), _) => Some(started.elapsed()),
                    (None, Some(build))
                        if self.status == "Compiled" || self.status == "Uploaded" =>
                    {
                        Some(build.duration)
                    }
                    _ => None,
                };
                let text = match elapsed {
                    Some(time) => format!("{}  {:.1} s", self.status, time.as_secs_f32()),
                    None => self.status.clone(),
                };
                ui.add(
                    Label::new(
                        RichText::new(text)
                            .size(TEXT_SMALL)
                            .color(colors.text_secondary),
                    )
                    .truncate(),
                );
            });
        });
    }
}

fn figure(ui: &mut Ui, colors: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .size(TEXT_SMALL)
            .color(colors.text_secondary),
    );
}

/// Supporting text under a control.
pub(crate) fn hint(ui: &mut Ui, text: &str) {
    let colors = crate::components::app_palette(ui);
    ui.add(Label::new(RichText::new(text).size(TEXT_SMALL).color(colors.muted)).wrap());
}

fn number(ui: &mut Ui, label: &str, value: &mut f64, unit: &str, speed: f64) {
    let colors = crate::components::app_palette(ui);
    let row = egui::vec2(ui.available_width(), 30.0);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        ui.label(
            RichText::new(label)
                .size(TEXT_SMALL)
                .color(colors.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let response = ui.add_sized(
                [88.0, ui.spacing().interact_size.y],
                egui::DragValue::new(value)
                    .range(0.0..=10_000_000.0)
                    .max_decimals(2)
                    .suffix(format!(" {unit}"))
                    .speed(speed),
            );
            crate::components::name(ui, &response, label);
        });
    });
}

fn result(ui: &mut Ui, label: &str, value: &str) {
    let colors = crate::components::app_palette(ui);
    let row = egui::vec2(ui.available_width(), 24.0);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        ui.label(RichText::new(label).size(TEXT_SMALL).color(colors.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.0);
            ui.label(
                RichText::new(value)
                    .font(FontId::monospace(TEXT_BODY))
                    .color(colors.secondary),
            );
        });
    });
}

fn ohms(value: f64) -> String {
    if value >= 1_000_000.0 {
        format!("{} MΩ", trimmed(value / 1_000_000.0))
    } else if value >= 1_000.0 {
        format!("{} kΩ", trimmed(value / 1_000.0))
    } else {
        format!("{} Ω", trimmed(value))
    }
}

fn trimmed(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// The smallest E12 resistor that is not below `value`. Rounding down would
/// push the LED past its rated current.
fn next_e12(value: f64) -> f64 {
    const SERIES: [f64; 12] = [1.0, 1.2, 1.5, 1.8, 2.2, 2.7, 3.3, 3.9, 4.7, 5.6, 6.8, 8.2];
    if value <= 0.0 {
        return 0.0;
    }
    let decade = 10_f64.powf(value.log10().floor());
    SERIES
        .iter()
        .map(|base| base * decade)
        .find(|candidate| *candidate >= value * (1.0 - 1e-9))
        .unwrap_or(decade * 10.0)
}

#[test]
fn led_resistors_never_round_below_the_exact_value() {
    let close = |value: f64, expected: f64| (next_e12(value) - expected).abs() < 1e-6;
    assert!(close(150.0, 150.0));
    assert!(close(151.0, 180.0));
    assert!(close(130.0, 150.0));
    assert!(close(900.0, 1_000.0));
    assert_eq!(ohms(next_e12(4_500.0)), "4.7 kΩ");
}

pub(crate) struct Instruments {
    volts: f64,
    ohms: f64,
    adc: u16,
    bits: u8,
    reference: f64,
    pwm: u8,
    frequency: f64,
    baud: u32,
    bytes: u32,
    integer: u32,
    cap: f64,
}
impl Default for Instruments {
    fn default() -> Self {
        Self {
            volts: 5.,
            ohms: 1000.,
            adc: 512,
            bits: 10,
            reference: 5.,
            pwm: 128,
            frequency: 1000.,
            baud: 115200,
            bytes: 64,
            integer: 42,
            cap: 100.,
        }
    }
}
impl Instruments {
    fn show(&mut self, ui: &mut Ui) {
        group(ui, "Quick tools", |ui| {
            ui.collapsing("Ohm’s law & power", |ui| {
                number(ui, "Voltage", &mut self.volts, "V", 0.1);
                number(ui, "Resistance", &mut self.ohms, "Ω", 1.);
                if self.ohms > 0. {
                    result(
                        ui,
                        "Current",
                        &format!("{:.3} mA", 1000. * self.volts / self.ohms),
                    );
                    result(
                        ui,
                        "Power",
                        &format!("{:.3} mW", 1000. * self.volts.powi(2) / self.ohms),
                    );
                } else {
                    hint(ui, "Choose a positive resistance.");
                }
            });
            ui.collapsing("ADC → voltage", |ui| {
                number(ui, "Reference", &mut self.reference, "V", 0.1);
                ui.add(egui::Slider::new(&mut self.bits, 8..=16).suffix(" bits"));
                let max = ((1u32 << self.bits) - 1) as u16;
                self.adc = self.adc.min(max);
                ui.add(egui::Slider::new(&mut self.adc, 0..=max));
                result(
                    ui,
                    "Input",
                    &format!("{:.4} V", self.reference * self.adc as f64 / max as f64),
                );
            });
            ui.collapsing("PWM & period", |ui| {
                number(ui, "Frequency", &mut self.frequency, "Hz", 1.);
                ui.add(egui::Slider::new(&mut self.pwm, 0..=255));
                let duty = self.pwm as f64 / 255.;
                result(ui, "Duty", &format!("{:.1}%", duty * 100.));
                if self.frequency > 0. {
                    result(ui, "Period", &format!("{:.3} ms", 1000. / self.frequency));
                    result(
                        ui,
                        "High time",
                        &format!("{:.3} ms", 1000. * duty / self.frequency),
                    );
                }
                if text_button(ui, "Copy analogWrite", ButtonKind::Quiet, true)
                    .on_hover_text("Copy the call for this duty cycle")
                    .clicked()
                {
                    ui.ctx()
                        .copy_text(format!("analogWrite(LED_PIN, {});", self.pwm));
                }
            });
            ui.collapsing("UART transfer time", |ui| {
                crate::components::number(
                    ui,
                    "Serial speed",
                    egui::DragValue::new(&mut self.baud)
                        .range(1..=4000000)
                        .suffix(" baud"),
                );
                crate::components::number(
                    ui,
                    "Number of bytes",
                    egui::DragValue::new(&mut self.bytes).suffix(" bytes"),
                );
                result(
                    ui,
                    "8N1",
                    &format!("{:.3} ms", self.bytes as f64 * 10000. / self.baud as f64),
                );
            });
            ui.collapsing("Number converter", |ui| {
                crate::components::number(
                    ui,
                    "Number to convert",
                    egui::DragValue::new(&mut self.integer),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_XS;
                    for v in [
                        format!("0x{:X}", self.integer),
                        format!("0b{:b}", self.integer),
                    ] {
                        if text_button(ui, &v, ButtonKind::Quiet, true)
                            .on_hover_text("Copy")
                            .clicked()
                        {
                            ui.ctx().copy_text(v);
                        }
                    }
                });
            });
            ui.collapsing("RC filter", |ui| {
                number(ui, "Resistance", &mut self.ohms, "Ω", 1.);
                number(ui, "Capacitance", &mut self.cap, "nF", 1.);
                let tau = self.ohms * self.cap * 1e-9;
                if tau > 0. {
                    result(
                        ui,
                        "Cutoff",
                        &format!("{:.2} Hz", 1. / (std::f64::consts::TAU * tau)),
                    );
                    result(ui, "Time constant", &format!("{:.3} ms", tau * 1000.));
                }
            });
        });
    }
}
