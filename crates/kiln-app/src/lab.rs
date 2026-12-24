use crate::{
    app::{ConsoleTab, KilnApp},
    components::{field, text_button, ButtonKind},
    studio::heading,
    theme::palette,
};
use egui::{DragValue, Ui};
use kiln_insight::pins;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, PartialEq, Clone)]
pub struct Power {
    capacity: f64,
    active: f64,
    sleep: f64,
    on: f64,
    off: f64,
    usable: f64,
}
impl Default for Power {
    fn default() -> Self {
        Self {
            capacity: 2000.,
            active: 80.,
            sleep: 0.1,
            on: 5.,
            off: 55.,
            usable: 80.,
        }
    }
}
impl Power {
    fn estimate(&self) -> (f64, f64) {
        let avg = (self.active * self.on + self.sleep * self.off) / (self.on + self.off).max(0.001);
        (avg, self.capacity * self.usable / 100. / avg)
    }
    pub fn ui(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Battery runtime",
            "Use measured current at the battery, including peripherals and regulator losses.",
        );
        egui::Grid::new("power-cycle")
            .spacing([24., 9.])
            .show(ui, |ui| {
                for (label, v, unit) in [
                    ("Rated capacity", &mut self.capacity, " mAh"),
                    ("Active current", &mut self.active, " mA"),
                    ("Sleep current", &mut self.sleep, " mA"),
                    ("Awake", &mut self.on, " s"),
                    ("Asleep", &mut self.off, " s"),
                    ("Usable capacity", &mut self.usable, " %"),
                ] {
                    ui.label(label);
                    crate::components::number(
                        ui,
                        label,
                        DragValue::new(v)
                            .range(0.0..=if unit == " %" { 100. } else { 1e8 })
                            .max_decimals(6)
                            .speed(0.1)
                            .suffix(unit),
                    );
                    ui.end_row();
                }
            });
        let (avg, hours) = self.estimate();
        ui.separator();
        if avg > 0. && hours.is_finite() {
            ui.heading(format!("{:.1} days", hours / 24.));
            ui.label(format!("{hours:.1} hours at {avg:.4} mA average"));
            ui.add(
                egui::ProgressBar::new((self.on / (self.on + self.off)) as f32)
                    .text("Active duty cycle")
                    .show_percentage(),
            );
        } else {
            ui.label("Enter a positive duration and current.");
        }
        ui.weak(
            "Estimate only. Temperature, aging, bursts and self-discharge can shorten runtime.",
        );
    }
}
#[derive(Default)]
pub struct Lab {
    file: Option<Recording>,
    trigger: String,
    recent: Vec<u8>,
    triggered: bool,
    frames: Vec<(u64, Vec<u8>)>,
    play: Option<Instant>,
    index: usize,
    speed: f64,
    last: Vec<u8>,
    partial: Vec<u8>,
    json: String,
    mode: usize,
    layout: String,
    hex: String,
    freeze: bool,
    error: String,
}
const MAGIC: &[u8] = b"KILNREC1";
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_FRAMES: usize = 500_000;

/// Every segment can be replayed independently. Never truncate an older capture.
struct Recording {
    base: std::path::PathBuf,
    file: File,
    started: Instant,
    segment: usize,
    bytes: usize,
    count: usize,
}

impl Recording {
    fn new(base: &Path) -> std::io::Result<Self> {
        let file = Self::open(base)?;
        Ok(Self {
            base: base.into(),
            file,
            started: Instant::now(),
            segment: 1,
            bytes: MAGIC.len(),
            count: 0,
        })
    }

    fn open(path: &Path) -> std::io::Result<File> {
        let mut file = File::create_new(path)?;
        file.write_all(MAGIC)?;
        Ok(file)
    }

    fn append(&mut self, data: &[u8]) -> std::io::Result<()> {
        if data.len() > MAX_BYTES - MAGIC.len() - 12 {
            return Err(std::io::Error::other(
                "Serial frame exceeds recording size limit",
            ));
        }
        let size = data.len() + 12;
        if self.count >= MAX_FRAMES || self.bytes + size > MAX_BYTES {
            let path = self
                .base
                .with_extension(format!("{:04}.krec", self.segment + 1));
            self.file = Self::open(&path).map_err(|e| {
                std::io::Error::new(
                    e.kind(),
                    format!("Recording stopped before {}. {e}", path.display()),
                )
            })?;
            self.segment += 1;
            self.bytes = MAGIC.len();
            self.count = 0;
            self.started = Instant::now();
        }
        write_frame(
            &mut self.file,
            self.started.elapsed().as_micros() as u64,
            data,
        )?;
        self.count += 1;
        self.bytes += size;
        Ok(())
    }
}

fn load(path: &Path) -> anyhow::Result<Vec<(u64, Vec<u8>)>> {
    let f = File::open(path)?;
    anyhow::ensure!(
        f.metadata()?.len() <= MAX_BYTES as u64,
        "Capture exceeds 32 MiB"
    );
    let mut bytes = Vec::new();
    f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "Capture exceeds 32 MiB");
    let mut data = bytes
        .strip_prefix(MAGIC)
        .ok_or_else(|| anyhow::anyhow!("Choose a Kiln .krec capture"))?;
    let mut frames = Vec::new();
    let mut prev = 0;
    while !data.is_empty() {
        let mut stamp = [0; 8];
        let mut size = [0; 4];
        data.read_exact(&mut stamp)?;
        data.read_exact(&mut size)?;
        let t = u64::from_le_bytes(stamp);
        let n = u32::from_le_bytes(size) as usize;
        anyhow::ensure!(
            t >= prev && n <= data.len() && frames.len() < MAX_FRAMES,
            "Invalid or oversized recording"
        );
        frames.push((t, data[..n].to_vec()));
        prev = t;
        data = &data[n..];
    }
    anyhow::ensure!(!frames.is_empty(), "Recording is empty");
    Ok(frames)
}
fn write_frame(file: &mut File, t: u64, bytes: &[u8]) -> std::io::Result<()> {
    file.write_all(&t.to_le_bytes())?;
    file.write_all(&(bytes.len() as u32).to_le_bytes())?;
    file.write_all(bytes)
}
fn modbus(b: &[u8]) -> String {
    if b.len() < 4 {
        return "Need a complete Modbus RTU frame".into();
    }
    let mut crc = 0xffffu16;
    for byte in &b[..b.len() - 2] {
        crc ^= *byte as u16;
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xa001
            } else {
                crc >> 1
            };
        }
    }
    format!(
        "Unit {}   Function 0x{:02X}   CRC {}\nPayload {:02X?}",
        b[0],
        b[1],
        if b.ends_with(&crc.to_le_bytes()) {
            "valid"
        } else {
            "mismatch"
        },
        &b[2..b.len() - 2]
    )
}
fn decode(mut b: &[u8], layout: &str) -> String {
    let mut result = String::new();
    for spec in layout.split_whitespace() {
        let (name, kind) = spec.split_once(':').unwrap_or((spec, spec));
        let n = match kind {
            "u8" => 1,
            "u16le" | "u16be" | "i16le" => 2,
            "u32le" | "f32le" => 4,
            _ => return format!("Unknown field {kind}"),
        };
        if b.len() < n {
            return format!("{result}Missing bytes for {name}");
        }
        let value = match kind {
            "u8" => b[0].to_string(),
            "u16le" => u16::from_le_bytes([b[0], b[1]]).to_string(),
            "u16be" => u16::from_be_bytes([b[0], b[1]]).to_string(),
            "i16le" => i16::from_le_bytes([b[0], b[1]]).to_string(),
            "u32le" => u32::from_le_bytes(b[..4].try_into().unwrap()).to_string(),
            _ => f32::from_le_bytes(b[..4].try_into().unwrap()).to_string(),
        };
        result.push_str(&format!("{name}    {value}\n"));
        b = &b[n..];
    }
    if !b.is_empty() {
        result.push_str(&format!("{} trailing bytes", b.len()));
    }
    result
}
impl Lab {
    pub fn ingest(&mut self, b: &[u8]) {
        if let Some(rec) = &mut self.file {
            if let Err(e) = rec.append(b) {
                self.error = e.to_string();
                self.file = None;
            }
        }
        if self.file.is_some() && !self.trigger.is_empty() {
            self.recent.extend_from_slice(b);
            let pattern = self.trigger.as_bytes();
            if self.recent.windows(pattern.len()).any(|w| w == pattern) {
                self.file = None;
                self.triggered = true;
            }
            let keep = pattern.len() - 1;
            self.recent.drain(..self.recent.len().saturating_sub(keep));
        }
        self.inspect(b);
    }
    fn inspect(&mut self, b: &[u8]) {
        if self.freeze {
            return;
        }
        self.last = b.iter().take(4096).copied().collect();
        for c in b {
            if *c == 10 {
                self.json = String::from_utf8_lossy(&self.partial).to_string();
                self.partial.clear();
            } else if self.partial.len() < 16384 {
                self.partial.push(*c);
            }
        }
    }
}
impl KilnApp {
    pub fn replay_tick(&mut self, ctx: &egui::Context) {
        let Some(start) = self.studio.lab.play else {
            return;
        };
        if self.monitoring() || self.debug.simulating() || self.reconnect.is_some() {
            self.studio.lab.play = None;
            return;
        }
        for _ in 0..128 {
            let l = &mut self.studio.lab;
            let Some((t, data)) = l.frames.get(l.index) else {
                l.play = None;
                self.status = "Replay complete".into();
                return;
            };
            if *t as f64 > start.elapsed().as_micros() as f64 * l.speed {
                break;
            }
            let bytes = data.clone();
            l.index += 1;
            l.inspect(&bytes);
            self.consume_serial(&bytes);
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    pub fn serial_lab(&mut self, ui: &mut Ui) {
        self.serial_automation(ui);
        heading(ui,"Record & replay","Capture board A with arrival times. Replay replaces the monitor and plot locally without writing to a device.");
        let live = self.monitoring();
        let offline = !live && !self.debug.simulating() && self.reconnect.is_none();
        let mut replay = false;
        let l = &mut self.studio.lab;
        ui.horizontal_wrapped(|ui| {
            ui.label("Stop recording on");
            ui.add_enabled_ui(l.file.is_none(), |ui| {
                field(ui, &mut l.trigger, "Text that ends the recording", 220.0)
            });
            let end = l.trigger.floor_char_boundary(128);
            l.trigger.truncate(end);
            if l.triggered {
                ui.label("Trigger matched · recording saved");
            }
        });
        ui.horizontal_wrapped(|ui| {
            if let Some(rec) = &l.file {
                ui.label(format!(
                    "Part {} · {:.2} MiB",
                    rec.segment,
                    rec.bytes as f64 / 1048576.
                ))
                .on_hover_text(
                    "Each part holds up to 32 MiB or 500,000 frames. Replay each file separately.",
                );
                if text_button(ui, "Stop recording", ButtonKind::Secondary, true).clicked() {
                    l.file = None;
                }
            } else if text_button(ui, "Record A…", ButtonKind::Secondary, live).clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name("capture.krec")
                    .save_file()
                {
                    match Recording::new(&p) {
                        Ok(f) => {
                            l.triggered = false;
                            l.recent.clear();
                            l.error.clear();
                            l.file = Some(f);
                        }
                        Err(e) => l.error = e.to_string(),
                    }
                }
            }
            if text_button(
                ui,
                "Open recording…",
                ButtonKind::Secondary,
                l.play.is_none(),
            )
            .clicked()
            {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Kiln capture", &["krec"])
                    .pick_file()
                {
                    match load(&p) {
                        Ok(data) => {
                            l.frames = data;
                            l.index = 0;
                            l.error.clear()
                        }
                        Err(e) => l.error = e.to_string(),
                    }
                }
            }
            if l.speed == 0. {
                l.speed = 1.;
            }
            if l.play.is_some() {
                if text_button(ui, "Stop replay", ButtonKind::Secondary, true).clicked() {
                    l.play = None;
                }
            } else {
                crate::components::number(
                    ui,
                    "Replay speed",
                    DragValue::new(&mut l.speed)
                        .range(0.1..=16.)
                        .speed(0.1)
                        .suffix("×"),
                );
                replay = text_button(
                    ui,
                    "Replay",
                    ButtonKind::Secondary,
                    offline && !l.frames.is_empty() && l.file.is_none(),
                )
                .clicked();
            }
            ui.weak(format!("{} / {} reads", l.index, l.frames.len()));
        });
        if !offline {
            ui.weak("Close the primary monitor before replaying.");
        }
        if !l.error.is_empty() {
            ui.label(&l.error);
        }
        heading(ui,"Protocol inspector","Inspect the latest read, or paste a complete frame as space-separated hex. Reads may split packets.");
        ui.horizontal_wrapped(|ui| {
            for (i, name) in ["Hex", "JSON lines", "Modbus RTU", "Custom"]
                .iter()
                .enumerate()
            {
                ui.selectable_value(&mut l.mode, i, *name);
            }
            ui.checkbox(&mut l.freeze, "Freeze");
        });
        field(
            ui,
            &mut l.hex,
            "Optional frame · 01 03 00 00 00 0A C5 CD",
            f32::INFINITY,
        );
        if l.mode == 3 {
            field(ui, &mut l.layout, "id:u8 temperature:i16le", f32::INFINITY);
            ui.weak("Types   u8   u16le   u16be   i16le   u32le   f32le");
        }
        let manual = !l.hex.trim().is_empty();
        let bytes = if manual {
            l.hex
                .split_whitespace()
                .map(|x| u8::from_str_radix(x, 16))
                .collect()
        } else {
            Ok(l.last.clone())
        };
        match bytes {
            Err(_) => {
                ui.label("Invalid hex. Use one byte per field.");
            }
            Ok(b) => {
                let out = match l.mode {
                    1 => {
                        let s = if manual {
                            String::from_utf8_lossy(&b).to_string()
                        } else {
                            l.json.clone()
                        };
                        serde_json::from_str::<serde_json::Value>(&s)
                            .map(|v| format!("{v:#}"))
                            .unwrap_or_else(|e| e.to_string())
                    }
                    2 => modbus(&b),
                    3 => decode(&b, &l.layout),
                    _ => format!("{b:02X?}"),
                };
                ui.monospace(out);
            }
        }
        if replay {
            l.index = 0;
            l.partial.clear();
            l.play = Some(Instant::now());
            self.clear_serial();
            self.plot.clear();
            self.open_dock(ConsoleTab::Serial);
        }
        if text_button(ui, "Show monitor", ButtonKind::Secondary, true).clicked() {
            self.open_dock(ConsoleTab::Serial);
        }
    }
    pub fn wiring_ui(&mut self, ui: &mut Ui) {
        heading(ui,"Wiring plan","Name a signal, then select a header pin. Assign a second signal to see conflicts. Click × to remove.");
        let Ok(target) = self.current_target() else {
            return;
        };
        let id = target.id;
        let board = if target.environment.is_some() {
            self.project
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p.root().join("platformio.ini")).ok())
                .and_then(|ini| pins::platformio_board(&ini, &id))
                .and_then(|s| pins::board(&s))
        } else {
            pins::board(&id)
        };
        let Some(board) = board else {
            ui.label("No header map for this target. Select a supported board such as Uno, Nano or Mega.");
            return;
        };
        field(
            ui,
            &mut self.studio.component,
            "Signal name, e.g. Pump relay IN",
            f32::INFINITY,
        );
        let report = &self.insight.pins;
        let wires = self.studio.cfg.wires.entry(id).or_default();
        if text_button(
            ui,
            "Copy wiring table",
            ButtonKind::Secondary,
            !wires.is_empty(),
        )
        .clicked()
        {
            let mut table = String::from("Signal\tPin\tSketch use\n");
            for (name, pin) in wires.iter() {
                let modes = report
                    .pins
                    .iter()
                    .find(|p| Some(p.number) == board.number(pin))
                    .map(|p| p.modes.join(", "))
                    .unwrap_or_default();
                table.push_str(&format!("{name}\t{pin}\t{modes}\n"));
            }
            ui.ctx().copy_text(table);
        }
        let c = palette(self.settings.theme);
        ui.strong(format!("{}   ·   USB ↑", board.name));
        ui.columns(2, |cols| {
            for (col, pins) in [board.left, board.right].into_iter().enumerate() {
                let ui = &mut cols[col];
                for pin in pins {
                    let Some(n) = board.number(pin) else {
                        ui.weak(*pin);
                        continue;
                    };
                    let info = board.abilities(n);
                    let names: Vec<_> = wires
                        .iter()
                        .filter(|(_, v)| board.number(v) == Some(n))
                        .map(|(k, _)| k.clone())
                        .collect();
                    let conflict = names.len() > 1 || info.flash;
                    let color = if conflict {
                        c.error
                    } else if info.boot || info.input_only {
                        c.warning
                    } else if names.is_empty() {
                        c.text
                    } else {
                        c.secondary
                    };
                    let name = self.studio.component.trim();
                    let note = if info.flash {
                        "Reserved"
                    } else if info.input_only {
                        "Input only"
                    } else if info.boot {
                        "Boot pin"
                    } else {
                        info.role.unwrap_or("")
                    };
                    let used = report
                        .pins
                        .iter()
                        .find(|p| p.number == n)
                        .map(|p| p.modes.join(", "))
                        .unwrap_or_default();
                    let label = format!("● {pin}    {note}  {}  {used}", names.join(" + "));
                    if ui
                        .add_enabled(
                            !name.is_empty() && !info.flash,
                            egui::Button::new(egui::RichText::new(label).color(color)),
                        )
                        .clicked()
                    {
                        wires.insert(name.into(), pin.to_string());
                    }
                }
            }
        });
        for (name, pin) in wires.clone() {
            ui.horizontal_wrapped(|ui| {
                if text_button(ui, "Remove", ButtonKind::Quiet, true)
                    .on_hover_text(format!("Remove {name}"))
                    .clicked()
                {
                    wires.remove(&name);
                }
                ui.label(format!("{name} → {pin}"));
                if wires
                    .values()
                    .filter(|p| board.number(p) == board.number(&pin))
                    .count()
                    > 1
                {
                    ui.colored_label(c.error, "Shared GPIO · check for conflicts");
                }
            });
        }
        for p in &report.pins {
            if wires.values().any(|v| board.number(v) == Some(p.number)) {
                ui.weak(format!(
                    "Sketch also uses {} for {}",
                    p.label,
                    p.modes.join(", ")
                ));
            }
        }
    }
}
#[test]
fn protocol_and_power() {
    assert!(modbus(&[1, 3, 0, 0, 0, 10, 197, 205]).contains("valid"));
    assert_eq!(decode(&[0xff, 0xff], "x:i16le"), "x    -1\n");
    let p = Power {
        active: 20.,
        sleep: 0.,
        on: 1.,
        off: 1.,
        ..Power::default()
    };
    assert_eq!(p.estimate(), (10., 160.));
}
#[test]
fn recording_round_trip() {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(MAGIC).unwrap();
    write_frame(f.as_file_mut(), 10, &[0, 255]).unwrap();
    assert_eq!(load(f.path()).unwrap(), vec![(10, vec![0, 255])]);
    f.write_all(&[0]).unwrap();
    assert!(load(f.path()).is_err());
}

#[test]
fn recording_trigger_matches_across_usb_frames() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("capture.krec");
    let mut lab = Lab {
        file: Some(Recording::new(&path).unwrap()),
        trigger: "PANIC".into(),
        ..Default::default()
    };
    lab.ingest(b"ok PAN");
    assert!(lab.file.is_some());
    lab.ingest(b"IC!");
    lab.ingest(b"ignored");
    assert!(lab.triggered && lab.file.is_none());
    assert_eq!(load(&path).unwrap().len(), 2);
}

#[test]
fn rotation_keeps_segments_replayable_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("capture.krec");
    let mut rec = Recording::new(&base).unwrap();
    rec.append(b"one").unwrap();
    rec.count = MAX_FRAMES;
    rec.append(b"two").unwrap();
    rec.bytes = MAX_BYTES;
    rec.append(b"three").unwrap();
    let existing = base.with_extension("0004.krec");
    std::fs::write(&existing, "previous").unwrap();
    rec.bytes = MAX_BYTES;
    assert!(rec.append(b"four").is_err());
    drop(rec);
    assert_eq!(std::fs::read(existing).unwrap(), b"previous");
    for (path, expected) in [
        (base.clone(), "one"),
        (base.with_extension("0002.krec"), "two"),
        (base.with_extension("0003.krec"), "three"),
    ] {
        let frames = load(&path).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].1, expected.as_bytes());
    }
}
