//! Exact hardware references. A generic build target is never hardware identification.

use std::fmt::Write as _;

use egui::{
    vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, Ui,
};
use kiln_insight::pins::{self, Board};

use crate::{
    app::KilnApp,
    components::{app_palette, combo, field, focus_ring, text_at, text_button, ButtonKind},
    dialogs::dialog,
    panels::hint,
    theme::{semibold, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_SMALL, TEXT_TITLE},
};

const LEFT_UNO: &[&str] = &[
    "NC", "IOREF", "RESET", "3V3", "5V", "GND", "GND", "VIN", "A0", "A1", "A2", "A3", "A4", "A5",
];
const LEFT_ESP: &[&str] = &[
    "3V3", "EN", "VP", "VN", "IO34", "IO35", "IO32", "IO33", "IO25", "IO26", "IO27", "IO14",
    "IO12", "GND", "IO13", "D2", "D3", "CMD", "5V",
];
const RIGHT_ESP: &[&str] = &[
    "GND", "IO23", "IO22", "TX", "RX", "IO21", "GND", "IO19", "IO18", "IO5", "IO17", "IO16", "IO4",
    "IO0", "IO2", "IO15", "D1", "D0", "CLK",
];

const WIDTH: f32 = 520.0;
const CENTER: f32 = WIDTH / 2.0;
const TOP: f32 = 48.0;
const PITCH: f32 = 18.0;
const PCB: Color32 = Color32::from_rgb(30, 83, 73);
const PCB_EDGE: Color32 = Color32::from_rgb(75, 140, 115);
const CHIP: Color32 = Color32::from_rgb(27, 35, 39);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Model {
    #[default]
    Uno,
    Nano,
    DevKit,
}

impl Model {
    const ALL: [Self; 3] = [Self::Uno, Self::Nano, Self::DevKit];

    fn name(self) -> &'static str {
        match self {
            Self::Uno => "Arduino Uno R3",
            Self::Nano => "Arduino Nano (classic)",
            Self::DevKit => "ESP32-DevKitC V4 · WROOM-32E",
        }
    }

    pub(crate) fn file(self) -> &'static str {
        match self {
            Self::Uno => "arduino-uno-r3.svg",
            Self::Nano => "arduino-nano-classic.svg",
            Self::DevKit => "esp32-devkitc-v4-wroom-32e.svg",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Uno => "https://content.arduino.cc/assets/A000066-full-pinout.pdf",
            Self::Nano => "https://docs.arduino.cc/static/11f0c2880b9a2f2add7890e0de0ff192/A000005-full-pinout.pdf",
            Self::DevKit => "https://docs.espressif.com/projects/esp-dev-kits/en/latest/esp32/esp32-devkitc/user_guide.html#header-block",
        }
    }

    fn board(self) -> &'static Board {
        pins::board(match self {
            Self::Uno => "arduino:avr:uno",
            Self::Nano => "arduino:avr:nano",
            Self::DevKit => "esp32:esp32:esp32",
        })
        .expect("built-in board")
    }

    fn headers(self) -> (&'static [&'static str], &'static [&'static str]) {
        let board = self.board();
        match self {
            Self::Uno => (LEFT_UNO, board.right),
            Self::Nano => (board.left, board.right),
            Self::DevKit => (LEFT_ESP, RIGHT_ESP),
        }
    }

    fn component(self) -> &'static str {
        match self {
            Self::Uno | Self::Nano => "ATmega328P",
            Self::DevKit => "ESP32-WROOM-32E",
        }
    }

    fn span(self) -> f32 {
        match self {
            Self::Uno => 176.0,
            Self::Nano => 108.0,
            Self::DevKit => 140.0,
        }
    }

    fn height(self) -> f32 {
        let (left, right) = self.headers();
        let gaps = if self == Self::Uno { 1 } else { 0 };
        TOP + (left.len().max(right.len()) + gaps) as f32 * PITCH + 43.0
    }

    fn pads(self) -> impl Iterator<Item = Pad> {
        let (left, right) = self.headers();
        [(left, true), (right, false)]
            .into_iter()
            .flat_map(move |(labels, left)| {
                labels.iter().enumerate().map(move |(index, &label)| {
                    let sign = if left { -1.0 } else { 1.0 };
                    let y = if self == Self::Uno {
                        // Each side has two socket blocks. Leave a whole pin row
                        // between them so corresponding rows stay opposite each other.
                        let (offset, split) = if left { (4, 8) } else { (0, 10) };
                        TOP + (index + offset) as f32 * PITCH
                            + if index >= split { PITCH } else { 0.0 }
                    } else {
                        TOP + index as f32 * PITCH
                    };
                    Pad {
                        label,
                        left,
                        index,
                        x: CENTER + sign * (self.span() / 2.0 - 10.0),
                        y,
                    }
                })
            })
    }

    fn number(self, pad: Pad) -> Option<u8> {
        let label = if self == Self::DevKit {
            // J2/J3 names D0–D3 refer to flash wiring, not sort order or
            // the numbering printed by other breakout boards.
            let (left, right) = self.headers();
            debug_assert_eq!((left.len(), right.len()), (19, 19));
            let board = self.board();
            *(if pad.left { board.left } else { board.right }).get(pad.index)?
        } else {
            pad.label
        };
        self.board().number(label)
    }

    fn details(self, pad: Pad) -> String {
        let Some(number) = self.number(pad) else {
            return match pad.label {
                "GND" => "Ground".into(),
                "5V" | "3V3" | "VIN" => "Power header · see manufacturer limits".into(),
                "RESET" | "EN" => "Reset".into(),
                "AREF" => "Analog reference".into(),
                "IOREF" => "I/O voltage reference".into(),
                "NC" => "No connection".into(),
                _ => "See the manufacturer pinout".into(),
            };
        };
        let can = self.board().abilities(number);
        let gpio = if self == Self::DevKit {
            format!("GPIO{number}")
        } else {
            format!("Arduino pin {number}")
        };
        if can.flash {
            return format!("{gpio} · reserved for module flash");
        }
        let mut parts = vec![gpio];
        if let Some(role) = can.role {
            parts.push(role.to_owned());
        }
        for (on, label) in [
            (can.analog, "ADC"),
            (can.pwm, "PWM"),
            (can.input_only, "Input only"),
            (can.boot, "Boot strap"),
        ] {
            if on {
                parts.push(label.into());
            }
        }
        if self == Self::DevKit && matches!(number, 16 | 17) {
            parts.push("module-dependent".into());
        }
        parts.join(" · ")
    }

    fn tone(self, pad: Pad) -> Color32 {
        match pad.label {
            "GND" => Color32::from_rgb(160, 174, 188),
            "5V" | "3V3" | "VIN" => Color32::from_rgb(246, 171, 107),
            _ if self
                .number(pad)
                .is_some_and(|n| self.board().abilities(n).flash) =>
            {
                Color32::from_rgb(236, 133, 126)
            }
            _ => Color32::from_rgb(127, 220, 183),
        }
    }

    pub(crate) fn svg(self) -> String {
        let height = self.height();
        let x = CENTER - self.span() / 2.0;
        let mut out = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {}" role="img">
<title>{}</title>
<desc>Component-side header reference. Pin functions and electrical limits are documented by the manufacturer.</desc>
<rect width="{WIDTH}" height="{}" rx="18" fill="#121a22"/>
<text x="{CENTER}" y="24" text-anchor="middle" font-family="sans-serif" font-size="15" fill="#e7edf2">{}</text>
<g transform="translate(0 14)">
<rect x="{x}" y="34" width="{}" height="{}" rx="12" fill="#1e5349" stroke="#4b8c73"/>
<rect x="{}" y="{}" width="40" height="22" rx="5" fill="#9dabb6"/>
<rect x="{}" y="{}" width="82" height="66" rx="7" fill="#1b2327"/>
<text x="{CENTER}" y="{}" text-anchor="middle" font-family="monospace" font-size="7.4" fill="#d5e2e0">{}</text>
<g font-family="monospace" font-size="12" dominant-baseline="middle" fill="#e7edf2">
"##,
            height + 54.0,
            self.name(),
            height + 54.0,
            self.name(),
            self.span(),
            height - 55.0,
            CENTER - 20.0,
            if self == Self::DevKit {
                height - 37.0
            } else {
                21.0
            },
            CENTER - 41.0,
            height / 2.0 - 33.0,
            height / 2.0,
            self.component()
        );
        for pad in self.pads() {
            let tone = self.tone(pad);
            let rgb = format!("#{:02x}{:02x}{:02x}", tone.r(), tone.g(), tone.b());
            let (text_x, anchor, end_x) = pad.leader();
            let _ = writeln!(
                out,
                r##"<g><title>{}</title><path d="M{} {} H{}" stroke="{rgb}" stroke-opacity=".55" fill="none"/><circle cx="{}" cy="{}" r="4" fill="#121a22" stroke="{rgb}"/><text x="{text_x}" y="{}" text-anchor="{anchor}">{}</text></g>"##,
                self.details(pad),
                pad.x,
                pad.y,
                end_x,
                pad.x,
                pad.y,
                pad.y,
                pad.label
            );
        }
        let _ = writeln!(
            out,
            r##"</g></g><a href="{}"><text x="{CENTER}" y="{}" text-anchor="middle" font-family="sans-serif" font-size="11" fill="#8edcb9">Manufacturer pinout and electrical limits</text></a></svg>"##,
            self.source(),
            height + 39.0
        );
        out
    }
}

#[derive(Clone, Copy)]
struct Pad {
    label: &'static str,
    left: bool,
    index: usize,
    x: f32,
    y: f32,
}

impl Pad {
    fn leader(self) -> (f32, &'static str, f32) {
        if self.left {
            (122.0, "end", 131.0)
        } else {
            (WIDTH - 122.0, "start", WIDTH - 131.0)
        }
    }
}

#[derive(Default)]
pub(crate) struct BoardsReference {
    pub open: bool,
    model: Option<Model>,
    selected: Option<(bool, usize)>,
    filter: String,
    note: String,
}

impl KilnApp {
    pub(crate) fn open_board_reference(&mut self) {
        self.board_reference = BoardsReference {
            open: true,
            ..Default::default()
        };
        let target = self.current_target().ok().and_then(|target| target.fqbn);
        self.board_reference.model =
            match target.as_deref().map(kiln_build::catalog::base).as_deref() {
                Some("arduino:avr:uno") => Some(Model::Uno),
                Some("arduino:avr:nano") => Some(Model::Nano),
                _ => None,
            };
    }

    pub(crate) fn show_board_reference(&mut self, ui: &mut Ui) {
        let mut export = false;
        let mut close = false;
        let height = (ui.ctx().content_rect().height() - 240.0).clamp(220.0, 525.0);
        let closed = dialog(
            ui,
            "board-reference",
            "Board reference",
            740.0,
            self,
            |ui, app| {
                let reference = &mut app.board_reference;
                let before = reference.model;
                ui.horizontal(|ui| {
                    combo("physical-board", "Board")
                        .width(250.0)
                        .selected_text(
                            reference
                                .model
                                .map_or("Choose the physical board", Model::name),
                        )
                        .show_ui(ui, |ui| {
                            for model in Model::ALL {
                                ui.selectable_value(
                                    &mut reference.model,
                                    Some(model),
                                    model.name(),
                                );
                            }
                        });
                    if let Some(model) = reference.model {
                        ui.hyperlink_to("Manufacturer documentation", model.source());
                    }
                });
                if before != reference.model {
                    reference.selected = None;
                    reference.filter.clear();
                }
                ui.add_space(SPACE_SM);
                hint(ui, "Match the revision printed on your board. This reference is independent of the build target.");
                let Some(model) = reference.model else {
                    ui.add_space(SPACE_MD);
                    hint(ui, "Generic build targets can match several physical boards. Choose the exact reference above before wiring.");
                    return;
                };
                ui.add_space(SPACE_SM);
                field(
                    ui,
                    &mut reference.filter,
                    "Find a header pin, GPIO or function",
                    f32::INFINITY,
                );
                ui.add_space(SPACE_SM);
                ScrollArea::vertical().id_salt("reference-map").max_height(height)
                .show(ui, |ui| ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_MD;
                    reference.show_map(ui, model);
                    ui.vertical(|ui| {
                        let colors = app_palette(ui);
                        ui.set_width(173.0);
                        ui.label(RichText::new("Header details").font(semibold(TEXT_TITLE)).color(colors.text));
                        ui.add_space(SPACE_XS);
                        if let Some(pad) = model.pads().find(|pad| reference.selected == Some((pad.left, pad.index))) {
                            ui.label(RichText::new(pad.label).monospace().color(model.tone(pad)));
                            hint(ui, &model.details(pad));
                        } else {
                            hint(ui, "Select a pin on the diagram to see its identifier and functions.");
                        }
                        ui.add_space(SPACE_MD);
                        hint(ui, "Component side. Header positions only. Refer to the manufacturer for other connectors and electrical limits.");
                        if model == Model::DevKit {
                            ui.add_space(SPACE_SM);
                            hint(ui, "WROOM-32E layout. Verify the module marking before using GPIO16 or GPIO17.");
                        }
                    });
                }));
                if !reference.note.is_empty() {
                    hint(ui, &reference.note);
                }
            },
            |ui, app| {
                close = text_button(ui, "Done", ButtonKind::Secondary, true).clicked();
                export = text_button(
                    ui,
                    "Save SVG…",
                    ButtonKind::Primary,
                    app.board_reference.model.is_some(),
                )
                .clicked();
            },
        );
        if let Some(model) = self.board_reference.model.filter(|_| export) {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(model.file())
                .add_filter("SVG", &["svg"])
                .save_file()
            {
                self.board_reference.note = match std::fs::write(&path, model.svg()) {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(error) => format!("Could not save the SVG. {error}"),
                };
            }
        }
        self.board_reference.open = !(closed || close);
    }
}

impl BoardsReference {
    #[cfg(test)]
    pub(crate) fn preview(&mut self, model: Model) {
        self.open = true;
        self.model = Some(model);
        self.selected = Some(if model == Model::DevKit {
            (false, 3)
        } else {
            (true, 9)
        });
    }

    fn matches(filter: &str, model: Model, pad: Pad) -> bool {
        let filter = filter.trim().to_ascii_lowercase();
        let text = format!("{} {}", pad.label, model.details(pad)).to_ascii_lowercase();
        filter.is_empty()
            || text.contains(&filter)
            || text.replace(' ', "").contains(&filter.replace(' ', ""))
    }

    fn show_map(&mut self, ui: &mut Ui, model: Model) {
        let colors = app_palette(ui);
        let height = model.height();
        let (area, _) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
        let point = |x, y| area.min + vec2(x, y);
        let painter = ui.painter_at(area);
        let radius = CornerRadius::same(10);
        painter.rect_filled(area, radius, colors.sunken);
        painter.rect(
            Rect::from_center_size(
                point(CENTER, (height + 13.0) / 2.0),
                vec2(model.span(), height - 55.0),
            ),
            radius,
            PCB,
            Stroke::new(1.0, PCB_EDGE),
            StrokeKind::Inside,
        );
        let usb_y = if model == Model::DevKit {
            height - 26.0
        } else {
            32.0
        };
        painter.rect_filled(
            Rect::from_center_size(point(CENTER, usb_y), vec2(40.0, 22.0)),
            CornerRadius::same(4),
            colors.muted,
        );
        painter.rect_filled(
            Rect::from_center_size(point(CENTER, height / 2.0), vec2(82.0, 66.0)),
            CornerRadius::same(7),
            CHIP,
        );
        painter.text(
            point(CENTER, height / 2.0),
            Align2::CENTER_CENTER,
            model.component(),
            FontId::monospace(8.0),
            Color32::WHITE,
        );
        for pad in model.pads() {
            let (label_x, _, end_x) = pad.leader();
            let on = self.selected == Some((pad.left, pad.index));
            let matching = Self::matches(&self.filter, model, pad);
            let tone = model
                .tone(pad)
                .gamma_multiply(if matching { 1.0 } else { 0.28 });
            let align = if pad.left {
                Align2::RIGHT_CENTER
            } else {
                Align2::LEFT_CENTER
            };
            let hit = Rect::from_two_pos(
                point(if pad.left { 16.0 } else { pad.x - 7.0 }, pad.y - 8.5),
                point(
                    if pad.left { pad.x + 7.0 } else { WIDTH - 16.0 },
                    pad.y + 8.5,
                ),
            );
            let response = ui.interact(
                hit,
                ui.scope_id()
                    .with(("reference", model.file(), pad.left, pad.index)),
                Sense::click(),
            );
            if on || response.hovered() {
                painter.rect_filled(hit, CornerRadius::same(4), colors.surface_active);
            }
            painter.line_segment(
                [point(pad.x, pad.y), point(end_x, pad.y)],
                Stroke::new(1.0, tone.gamma_multiply(0.65)),
            );
            painter.circle(
                point(pad.x, pad.y),
                4.0,
                colors.sunken,
                Stroke::new(1.4, tone),
            );
            text_at(
                &painter,
                point(label_x, pad.y),
                align,
                pad.label,
                FontId::monospace(TEXT_SMALL),
                colors
                    .text
                    .gamma_multiply(if matching { 1.0 } else { 0.48 }),
                105.0,
            );
            focus_ring(ui, hit, &response);
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    on,
                    format!(
                        "{} {} {}",
                        if pad.left { "Left" } else { "Right" },
                        pad.index + 1,
                        pad.label
                    ),
                )
            });
            if response.on_hover_text(model.details(pad)).clicked() {
                self.selected = Some((pad.left, pad.index));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(model: Model, left: bool, index: usize) -> Pad {
        model
            .pads()
            .find(|pad| pad.left == left && pad.index == index)
            .unwrap()
    }

    #[test]
    fn uno_split_headers_keep_manufacturer_rows_aligned() {
        let model = Model::Uno;
        for (left, right) in [
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
            (4, 8),
            (5, 9),
            (7, 10),
            (8, 12),
            (9, 13),
            (10, 14),
            (11, 15),
            (12, 16),
            (13, 17),
        ] {
            assert_eq!(
                pad(model, true, left).y,
                pad(model, false, right).y,
                "left {left} should be opposite right {right}"
            );
        }
        assert_eq!(
            pad(model, false, 10).y - pad(model, false, 9).y,
            2.0 * PITCH
        );
        assert_eq!(pad(model, true, 8).y - pad(model, true, 7).y, 2.0 * PITCH);
        assert!(model.pads().all(|pad| pad.y < model.height()));
    }

    #[test]
    fn special_pins_and_esp_flash_aliases_are_explicit() {
        let uno = Model::Uno;
        assert_eq!(uno.details(pad(uno, true, 0)), "No connection");
        assert_eq!(uno.details(pad(uno, true, 2)), "Reset");
        assert!(uno.details(pad(uno, true, 3)).contains("Power header"));
        assert_eq!(uno.details(pad(uno, true, 5)), "Ground");
        assert_eq!(uno.number(pad(uno, true, 8)), Some(14));

        let nano = Model::Nano;
        assert_eq!(nano.number(pad(nano, true, 9)), Some(20));
        assert_eq!(nano.number(pad(nano, true, 10)), Some(21));
        assert!(nano.details(pad(nano, true, 10)).contains("Input only"));

        let devkit = Model::DevKit;
        assert_eq!(devkit.pads().count(), 38);
        for (left, index, number) in [
            (true, 2, 36),
            (true, 3, 39),
            (true, 15, 9),
            (true, 16, 10),
            (true, 17, 11),
            (false, 16, 8),
            (false, 17, 7),
            (false, 18, 6),
        ] {
            let pin = pad(devkit, left, index);
            assert_eq!(devkit.number(pin), Some(number));
            if (6..=11).contains(&number) {
                assert!(devkit.details(pin).contains("reserved for module flash"));
            }
        }
        for index in [10, 11] {
            assert!(devkit
                .details(pad(devkit, false, index))
                .contains("module-dependent"));
        }
        assert!(Model::DevKit.name().contains("WROOM-32E"));
        assert_eq!(Model::Uno.pads().count(), 32);
        assert_eq!(Model::Nano.pads().count(), 30);
    }

    #[test]
    fn search_changes_emphasis_without_moving_pins() {
        let model = Model::DevKit;
        let positions = |model: Model| {
            model
                .pads()
                .map(|pad| (pad.left, pad.index, pad.x, pad.y))
                .collect::<Vec<_>>()
        };
        let before = positions(model);
        let mut reference = BoardsReference {
            filter: "  GPIO 9  ".into(),
            ..Default::default()
        };
        let matching: Vec<_> = model
            .pads()
            .filter(|pad| BoardsReference::matches(&reference.filter, model, *pad))
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].label, "D2");
        assert_eq!(positions(model), before);
        reference.filter = "ground".into();
        assert!(model
            .pads()
            .any(|pad| BoardsReference::matches(&reference.filter, model, pad)));
    }

    #[test]
    fn exports_keep_revision_component_and_manufacturer_link() {
        for model in Model::ALL {
            let svg = model.svg();
            assert!(svg.starts_with("<svg "));
            assert!(svg.contains(model.name()));
            assert!(svg.contains(model.component()));
            assert!(svg.contains(model.source()));
            assert!(svg.contains(&format!(
                "viewBox=\"0 0 {WIDTH} {}\"",
                model.height() + 54.0
            )));
            assert!(!svg.contains("\\\""));
        }
    }
}
