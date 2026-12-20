//! Running an AVR sketch inside Kiln, with no board, probe or `avr-gdb`.
//!
//! `kiln_sim` executes real firmware at about five times real time, so this is
//! the whole debugger: stepping, breakpoints, the pins the sketch drives and
//! its serial output. A breakpoint on a source line is placed by reading the
//! addresses `avr-objdump` prints, so no DWARF parser of our own is needed.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use egui::{vec2, Align2, FontId, Frame, Margin, RichText, ScrollArea, Sense, Stroke, Ui};
use kiln_insight::disassembly::{self, LineMap};
use kiln_sim::Machine;

use crate::{
    app::{Activity, KilnApp},
    components::{field, text_at, text_button, ButtonKind},
    theme::{palette, semibold, Palette, SPACE_SM, SPACE_XS, TEXT_META, TEXT_SMALL},
};

/// Steps between two looks at the clock, so a long run never freezes a frame.
const CHUNK: u64 = 4096;
/// Pin changes kept for the waveform.
const TRACE_POINTS: usize = 2048;
/// Serial bytes kept for the panel.
const SERIAL_LIMIT: usize = 32 * 1024;
/// Pins the panel watches and draws at most.
const WATCHED: usize = 24;
/// Instructions one step may take before it gives up on reaching a new line.
const STEP_LIMIT: usize = 20_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Phase {
    /// Nothing is loaded.
    #[default]
    Idle,
    /// The firmware is loaded and waiting to run.
    Ready,
    Running,
    /// Stopped by a step, a breakpoint, a budget or a fault.
    Stopped,
}

/// What the panel draws, copied out of the engine.
#[derive(Clone, Debug)]
pub(crate) struct View {
    pub(crate) chip: &'static str,
    pub(crate) pc: u32,
    pub(crate) cycles: u64,
    pub(crate) sp: u16,
    pub(crate) sreg: u8,
    pub(crate) registers: [u8; 32],
    pub(crate) pins: Vec<(u8, bool, bool)>,
    pub(crate) serial: String,
    pub(crate) trace: Vec<(u64, u32)>,
}

/// A place to stop, in the order the user made them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Stop {
    /// The project file the line is in.
    pub(crate) file: String,
    pub(crate) line: u32,
}

impl Stop {
    pub(crate) fn label(&self) -> String {
        format!("{}:{}", self.file, self.line)
    }
}

struct Inner {
    machine: Machine,
    /// Pins the panel shows, so the waveform stays small.
    watch: Vec<u8>,
    trace: VecDeque<(u64, u32)>,
    last_mask: u32,
    serial: Vec<u8>,
    /// How much of `serial` has been searched for the text a run waits for.
    searched: usize,
}

impl Inner {
    fn mask(&self) -> u32 {
        let mut mask = 0;
        for (bit, number) in self.watch.iter().enumerate() {
            if self.machine.pin(usize::from(*number)).1 {
                mask |= 1 << bit;
            }
        }
        mask
    }

    /// Note a pin change, so the waveform has something to draw.
    fn sample(&mut self) {
        let mask = self.mask();
        if mask != self.last_mask || self.trace.is_empty() {
            self.last_mask = mask;
            self.trace.push_back((self.machine.cycles, mask));
            while self.trace.len() > TRACE_POINTS {
                self.trace.pop_front();
            }
        }
    }

    /// Take what the sketch printed, and say whether it printed `expect`.
    ///
    /// One character of a message can span several looks at the machine, so
    /// the search runs over the whole record, not just what arrived now.
    fn take_serial(&mut self, expect: &[u8]) -> bool {
        if self.machine.sent.is_empty() {
            return false;
        }
        let start = self.serial.len().saturating_sub(SERIAL_LIMIT / 2);
        self.serial.drain(..start);
        self.searched = self.searched.saturating_sub(start);
        self.serial.extend_from_slice(&self.machine.sent);
        self.machine.sent.clear();
        if expect.is_empty() {
            return false;
        }
        let from = self.searched.min(self.serial.len());
        let found = self.serial[from..]
            .windows(expect.len())
            .any(|window| window == expect);
        self.searched = self.serial.len().saturating_sub(expect.len() - 1);
        found
    }
}

/// The built-in simulator as the debugger sees it.
#[derive(Default)]
pub(crate) struct Sim {
    pub(crate) phase: Phase,
    pub(crate) open: bool,
    /// Why the last run stopped, in words.
    pub(crate) reason: String,
    /// A stop the user asked for, with the address it resolved to.
    pub(crate) stops: Vec<(Stop, Option<u32>)>,
    /// Cycles one Run click may take.
    pub(crate) budget: u64,
    /// Text that ends a run when the sketch prints it.
    pub(crate) expect: String,
    pub(crate) input: String,
    /// A remark about what was found, for example a missing objdump.
    pub(crate) note: Option<String>,
    pub(crate) watch: Vec<u8>,
    /// What A0 reads, so a sketch that samples it can be exercised.
    pub(crate) analog0: u16,
    /// The line the program is stopped on, in the file it belongs to.
    pub(crate) stop: Option<(String, u32)>,
    lines: LineMap,
    program: Option<(PathBuf, Vec<u8>)>,
    inner: Arc<Mutex<Option<Inner>>>,
    pause: Arc<AtomicBool>,
    working: Arc<AtomicBool>,
    said: Arc<Mutex<Option<String>>>,
    view: Option<View>,
}

impl Sim {
    pub(crate) fn running(&self) -> bool {
        self.working.load(Ordering::Relaxed)
    }

    pub(crate) fn loaded(&self) -> bool {
        self.view.is_some()
    }

    /// What the sketch has printed, as far as the last look.
    pub(crate) fn serial(&self) -> String {
        self.view
            .as_ref()
            .map(|view| view.serial.clone())
            .unwrap_or_default()
    }

    /// The line the program stopped on, and the file it is in.
    pub(crate) fn stopped_at(&self) -> Option<(&str, u32)> {
        self.stop
            .as_ref()
            .map(|(file, line)| (file.as_str(), *line))
    }

    /// Read a firmware file and the line map beside it.
    pub(crate) fn load(&mut self, elf: &Path, pins: Vec<u8>) -> Result<(), String> {
        let bytes = std::fs::read(elf).map_err(|error| format!("{}: {error}", elf.display()))?;
        let mut machine = kiln_sim::load(&bytes)
            .map_err(|error| format!("The firmware was not readable: {error}"))?;
        self.lines = line_map(elf);
        self.note = self.lines.is_empty().then(|| {
            "No line map: source breakpoints need avr-objdump from the Arduino toolchain.".into()
        });
        machine.sent.clear();
        self.watch = pins.into_iter().take(WATCHED).collect();
        if self.watch.is_empty() {
            let count = machine.chip.pin_count().min(WATCHED);
            self.watch = (0..count as u8).collect();
        }
        *self.said.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.inner = Arc::new(Mutex::new(Some(Inner {
            machine,
            watch: self.watch.clone(),
            trace: VecDeque::new(),
            last_mask: 0,
            serial: Vec::new(),
            searched: 0,
        })));
        self.program = Some((elf.to_path_buf(), bytes));
        self.phase = Phase::Ready;
        self.open = true;
        self.reason = "Ready".into();
        self.resolve_stops();
        self.refresh();
        Ok(())
    }

    /// Put the firmware back at its first instruction.
    pub(crate) fn restart(&mut self) {
        let Some((_, bytes)) = &self.program else {
            return;
        };
        let Ok(mut machine) = kiln_sim::load(bytes) else {
            return;
        };
        machine.sent.clear();
        if let Ok(mut slot) = self.inner.lock() {
            if let Some(inner) = slot.as_mut() {
                inner.machine = machine;
                inner.trace.clear();
                inner.serial.clear();
                inner.last_mask = 0;
                inner.sample();
            }
        }
        self.phase = Phase::Ready;
        self.reason = "Ready".into();
        self.refresh();
    }

    /// Stop and forget the program, keeping the panel's settings.
    pub(crate) fn close(&mut self) {
        self.pause.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.inner.lock() {
            *slot = None;
        }
        self.phase = Phase::Idle;
        self.reason.clear();
        self.stop = None;
        self.view = None;
        self.program = None;
        self.lines.clear();
    }

    /// One line of source: steps until the program is somewhere else, or stops
    /// at a breakpoint or a fault first.
    ///
    /// A machine has no line table to consult while it runs, so the line is
    /// read from the disassembly after each instruction.
    pub(crate) fn step(&mut self) {
        let stops: Vec<u32> = self.stops.iter().filter_map(|(_, at)| *at).collect();
        let before = self.stop.clone();
        let file = before.as_ref().map(|(file, _)| file.clone());
        let mut halted = None;
        let mut moved = false;
        if let Ok(mut slot) = self.inner.lock() {
            if let Some(inner) = slot.as_mut() {
                for _ in 0..STEP_LIMIT {
                    if let Err(fault) = inner.machine.step() {
                        halted = Some(format!("{fault:?}"));
                        break;
                    }
                    let at = inner.machine.program_counter();
                    if stops.contains(&at) {
                        halted = Some("Breakpoint".into());
                        break;
                    }
                    let here = disassembly::line_at(&self.lines, u64::from(at), file.as_deref());
                    if here != before {
                        moved = true;
                        break;
                    }
                }
                inner.take_serial(b"");
                inner.sample();
            }
        }
        self.phase = Phase::Stopped;
        self.reason = match halted {
            Some(fault) => fault,
            None if moved => "Step".into(),
            None => "Step: the line did not change".into(),
        };
        self.refresh();
    }

    /// Run up to the cycle budget in a worker, stopping at a breakpoint.
    pub(crate) fn run(&mut self, handle: &tokio::runtime::Handle) {
        if self.phase == Phase::Idle || self.running() {
            return;
        }
        self.pause.store(false, Ordering::SeqCst);
        self.working.store(true, Ordering::SeqCst);
        *self.said.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.phase = Phase::Running;
        self.reason = "Running".into();
        let inner = self.inner.clone();
        let pause = self.pause.clone();
        let working = self.working.clone();
        let said = self.said.clone();
        let budget = self.budget.max(1);
        let stops: Vec<u32> = self.stops.iter().filter_map(|(_, at)| *at).collect();
        let expect = self.expect.clone().into_bytes();
        handle.spawn_blocking(move || {
            let reason = drive(&inner, &pause, budget, &stops, &expect);
            // The reason is in place before the run is said to be over, so a
            // reader never sees a stopped run with nothing to report.
            *said.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
            working.store(false, Ordering::SeqCst);
        });
    }

    /// Ask a running program to stop after the chunk in hand.
    pub(crate) fn pause(&mut self) {
        if self.running() {
            self.pause.store(true, Ordering::SeqCst);
            self.reason = "Pausing".into();
        }
    }

    /// Text for the sketch's serial input.
    pub(crate) fn send(&mut self, line: &str) {
        if let Ok(mut slot) = self.inner.lock() {
            if let Some(inner) = slot.as_mut() {
                let mut bytes = line.as_bytes().to_vec();
                if !bytes.ends_with(b"\n") {
                    bytes.push(b'\n');
                }
                inner.machine.receive(&bytes);
            }
        }
    }

    /// What each analog channel reads, so a sketch can be exercised.
    pub(crate) fn set_analog(&mut self, channel: usize, value: u16) {
        if let Ok(mut slot) = self.inner.lock() {
            if let Some(inner) = slot.as_mut() {
                if channel < inner.machine.analog.len() {
                    inner.machine.analog[channel] = value.min(1023);
                }
            }
        }
    }

    /// The breakpoints the window holds, resolved to addresses in the firmware.
    pub(crate) fn set_stops(&mut self, stops: Vec<Stop>) {
        let lines = std::mem::take(&mut self.lines);
        self.stops = stops
            .into_iter()
            .map(|stop| {
                let address =
                    disassembly::address(&lines, &stop.file, stop.line).map(|at| at as u32);
                (stop, address)
            })
            .collect();
        self.lines = lines;
    }

    fn place(&self, stop: &Stop) -> Option<u32> {
        disassembly::address(&self.lines, &stop.file, stop.line).map(|address| address as u32)
    }

    /// Re-place every line stop, after an edit or a new build.
    pub(crate) fn resolve_stops(&mut self) {
        let placed: Vec<Option<u32>> = self
            .stops
            .iter()
            .map(|(stop, _)| self.place(stop))
            .collect();
        for ((_, address), found) in self.stops.iter_mut().zip(placed) {
            *address = found;
        }
    }

    /// The current state, refreshed from the engine and any finished worker.
    pub(crate) fn view(&mut self) -> Option<View> {
        // Taken out first: the guard would keep `self` borrowed for the body.
        let said = self.said.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(reason) = said {
            self.phase = Phase::Stopped;
            self.reason = reason;
            self.resolve_stops();
        }
        self.refresh();
        self.view.clone()
    }

    fn refresh(&mut self) {
        let Ok(slot) = self.inner.lock() else {
            return;
        };
        let Some(inner) = slot.as_ref() else {
            self.view = None;
            return;
        };
        let machine = &inner.machine;
        let mut registers = [0u8; 32];
        for (index, slot) in registers.iter_mut().enumerate() {
            *slot = machine.peek(index as u16);
        }
        let pins = (0..machine.chip.pin_count())
            .filter_map(|index| {
                let (output, high) = machine.pin(index);
                u8::try_from(index)
                    .ok()
                    .map(|number| (number, output, high))
            })
            .collect();
        let pc = machine.program_counter();
        self.view = Some(View {
            chip: machine.chip.name,
            pc,
            cycles: machine.cycles,
            sp: machine.stack(),
            sreg: machine.peek(0x5f),
            registers,
            pins,
            serial: String::from_utf8_lossy(&inner.serial).into_owned(),
            trace: inner.trace.iter().copied().collect(),
        });
        // Only a stopped machine has a line to point at, and it stays in the
        // file the program was stopped in.
        let file = self.stop.as_ref().map(|(file, _)| file.clone());
        self.stop = (self.phase == Phase::Stopped)
            .then(|| disassembly::line_at(&self.lines, u64::from(pc), file.as_deref()))
            .flatten();
    }
}

/// Step the machine in bounded chunks until something says stop.
fn drive(
    inner: &Arc<Mutex<Option<Inner>>>,
    pause: &AtomicBool,
    budget: u64,
    stops: &[u32],
    expect: &[u8],
) -> String {
    // Each Continue gets a fresh budget, including after a breakpoint.
    let mut remaining = budget;
    loop {
        if pause.load(Ordering::Relaxed) {
            return "Paused".into();
        }
        let Ok(mut slot) = inner.lock() else {
            return "The simulator went away".into();
        };
        let Some(state) = slot.as_mut() else {
            return "The simulator went away".into();
        };
        let start = state.machine.cycles;
        let mut said = None;
        while state.machine.cycles - start < CHUNK.min(remaining) {
            if let Err(fault) = state.machine.step() {
                said = Some(format!("Fault: {fault:?}"));
                break;
            }
            if stops.contains(&state.machine.program_counter()) {
                said = Some("Breakpoint".to_owned());
                break;
            }
        }
        let printed = state.take_serial(expect);
        state.sample();
        remaining = remaining.saturating_sub(state.machine.cycles - start);
        drop(slot);
        if let Some(said) = said {
            return said;
        }
        if printed {
            return "Expected text".into();
        }
        if remaining == 0 {
            return format!("Ran {budget} cycles");
        }
    }
}

/// The line map for a firmware file, from the disassembly the toolchain prints.
fn line_map(elf: &Path) -> LineMap {
    let Some(objdump) = kiln_core::tools::cached("avr-objdump") else {
        return LineMap::new();
    };
    std::process::Command::new(objdump)
        .arg("-d")
        .arg("-l")
        .arg(elf)
        .output()
        .map(|output| disassembly::from_objdump(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

impl KilnApp {
    /// Start the built-in simulator on the last successful build.
    pub(crate) fn start_simulator(&mut self, elf: &Path) -> Result<(), String> {
        let pins = self
            .insight
            .used_pins()
            .into_iter()
            .map(|pin| pin.0)
            .collect();
        self.sim.close();
        // Two simulated seconds at 16 MHz leave room for delayed loop bodies.
        self.sim.budget = self.sim.budget.max(32_000_000);
        self.sim.load(elf, pins)?;
        self.sim.set_analog(0, self.sim.analog0);
        self.show_activity(Activity::Debug);
        Ok(())
    }

    pub(crate) fn show_simulator(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let Some(view) = self.sim.view() else {
            ui.label(
                RichText::new("Compile the sketch, then start the simulator.")
                    .size(TEXT_SMALL)
                    .color(colors.muted),
            );
            return;
        };
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Simulator")
                    .font(semibold(TEXT_SMALL))
                    .color(colors.text),
            );
            ui.label(
                RichText::new(format!("{} · {} cycles", view.chip, view.cycles))
                    .size(TEXT_META)
                    .color(colors.muted),
            );
        });
        ui.label(
            RichText::new(&self.sim.reason)
                .size(TEXT_SMALL)
                .color(if self.sim.running() {
                    colors.warning
                } else {
                    colors.text_secondary
                }),
        );
        if let Some(note) = &self.sim.note {
            ui.label(RichText::new(note).size(TEXT_META).color(colors.muted));
        }

        self.sim_waveform(ui, &colors, &view);
        self.sim_registers(ui, &colors, &view);
        self.sim_serial(ui, &colors);
        ui.add_space(SPACE_SM);
    }

    /// The pins the sketch drives, lit as they are now, with their history.
    fn sim_waveform(&mut self, ui: &mut Ui, colors: &Palette, view: &View) {
        if view.pins.is_empty() {
            return;
        }
        let used: Vec<(u8, String, bool)> = self.insight.used_pins();
        let show: Vec<(u8, String)> = if used.is_empty() {
            view.pins
                .iter()
                .filter(|(number, output, _)| *output || *number == 13)
                .map(|(number, _, _)| (*number, format!("D{number}")))
                .collect()
        } else {
            used.iter()
                .map(|(number, label, _)| (*number, label.clone()))
                .collect()
        };
        if show.is_empty() {
            return;
        }
        ui.label(RichText::new("Pins").size(TEXT_META).color(colors.muted));
        let first = view.trace.first().map(|(cycle, _)| *cycle).unwrap_or(0);
        let last = view
            .trace
            .last()
            .map(|(cycle, _)| *cycle)
            .unwrap_or(first + 1);
        let span = (last - first).max(1);
        for (number, label) in show.iter().take(WATCHED) {
            let Some(bit) = self.sim.watch.iter().position(|pin| pin == number) else {
                continue;
            };
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            let name = row.width().min(96.0);
            text_at(
                ui.painter(),
                row.left_center(),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(TEXT_SMALL),
                colors.text,
                name,
            );
            let strip = egui::Rect::from_min_max(
                egui::pos2(row.left() + name, row.top() + 5.0),
                egui::pos2(row.right(), row.bottom() - 5.0),
            );
            ui.painter().rect_filled(strip, 2.0, colors.sunken);
            let level = view
                .pins
                .iter()
                .find(|(pin, _, _)| pin == number)
                .is_some_and(|(_, _, high)| *high);
            if view.trace.len() > 1 {
                // A stepped line: each level holds until the next change.
                let mut points: Vec<egui::Pos2> = Vec::new();
                let mut previous = None;
                for (cycle, mask) in view.trace.iter() {
                    let high = mask & (1 << bit) != 0;
                    let x = strip.left() + strip.width() * (*cycle - first) as f32 / span as f32;
                    let y = if high { strip.top() } else { strip.bottom() };
                    if let Some(before) = previous {
                        if before != y {
                            points.push(egui::pos2(x, before));
                        }
                    }
                    points.push(egui::pos2(x, y));
                    previous = Some(y);
                }
                if let Some(last) = previous {
                    points.push(egui::pos2(strip.right(), last));
                }
                ui.painter()
                    .add(egui::Shape::line(points, Stroke::new(1.2, colors.success)));
            }
            // A lamp for the level right now, so Blink is visible at a glance.
            let lamp = egui::pos2(row.right() - 8.0, row.center().y);
            if level {
                ui.painter().circle_filled(lamp, 4.5, colors.success);
            } else {
                ui.painter()
                    .circle_stroke(lamp, 4.0, Stroke::new(1.2, colors.muted));
            }
        }
        ui.add_space(SPACE_XS);
    }

    fn sim_registers(&mut self, ui: &mut Ui, colors: &Palette, view: &View) {
        ui.label(
            RichText::new("Processor")
                .size(TEXT_META)
                .color(colors.muted),
        );
        let monotone = FontId::monospace(TEXT_SMALL);
        ui.label(
            RichText::new(format!(
                "PC 0x{:04x}   SP 0x{:04x}   SREG 0b{:08b}   A0 {}",
                view.pc, view.sp, view.sreg, self.sim.analog0
            ))
            .font(monotone.clone())
            .size(TEXT_SMALL)
            .color(colors.text_secondary),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (index, value) in view.registers.iter().enumerate() {
                ui.label(
                    RichText::new(format!("r{index:<2} {value:02x}"))
                        .font(monotone.clone())
                        .size(TEXT_META)
                        .color(if *value == 0 {
                            colors.muted
                        } else {
                            colors.text
                        }),
                );
            }
        });
    }

    fn sim_serial(&mut self, ui: &mut Ui, colors: &Palette) {
        let serial = self.sim.serial();
        ui.label(RichText::new("Serial").size(TEXT_META).color(colors.muted));
        Frame::new()
            .fill(colors.sunken)
            .inner_margin(Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("sim-serial")
                    .max_height(140.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.monospace(
                            RichText::new(if serial.is_empty() {
                                "Nothing yet."
                            } else {
                                &serial
                            })
                            .size(TEXT_META)
                            .color(colors.text_secondary),
                        );
                    });
            });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            let width = ui.available_width() - 74.0;
            let field_ui = field(ui, &mut self.sim.input, "Send to the sketch", width);
            let ready = !self.sim.input.trim().is_empty();
            if text_button(ui, "Send", ButtonKind::Secondary, ready).clicked()
                || (ready && crate::components::submitted(ui, &field_ui))
            {
                let line = std::mem::take(&mut self.sim.input);
                self.sim.send(&line);
            }
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Stop when it prints")
                    .size(TEXT_META)
                    .color(colors.muted),
            );
            field(ui, &mut self.sim.expect, "led:1", 150.0);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real sketch for the Uno, kept beside the simulator's own tests.
    fn firmware() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../kiln-sim/tests/fixtures/board_check.elf")
    }

    #[test]
    fn the_firmware_loads_and_reports_what_it_is() {
        let mut sim = Sim::default();
        assert!(!sim.loaded());
        sim.load(&firmware(), Vec::new()).expect("not readable");
        assert!(sim.loaded());
        assert_eq!(sim.phase, Phase::Ready);
        assert_eq!(sim.stopped_at(), None, "nothing has run yet");
        let view = sim.view().unwrap();
        assert_eq!(view.chip, "atmega328p");
        assert_eq!(view.pc, 0, "the program does not start at the vectors");
        assert!(!view.pins.is_empty(), "no pins to show");
        sim.close();
        assert!(!sim.loaded());
        assert_eq!(sim.stop, None);
    }

    #[test]
    fn a_step_moves_the_program_and_collects_serial_output() {
        let mut sim = Sim::default();
        sim.load(&firmware(), Vec::new()).unwrap();
        let start = sim.view().unwrap().pc;
        for _ in 0..40 {
            sim.step();
        }
        let view = sim.view().unwrap();
        assert_ne!(view.pc, start, "the program never moved");
        assert!(view.cycles > view.pc as u64, "cycles are not counted");
        // The sketch prints during setup, so the panel has something to show.
        let printed = sim.serial();
        assert!(printed.contains("waited"), "{printed:?}");
    }

    /// Run in a worker and wait for it to stop.
    fn launched(sim: &mut Sim) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        sim.run(runtime.handle());
        for _ in 0..300 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            sim.view();
            if !sim.running() {
                // The reason is written before the run reports itself over.
                sim.view();
                return;
            }
        }
        panic!("the run did not finish");
    }

    #[test]
    fn continuing_uses_a_fresh_cycle_budget() {
        let mut sim = Sim::default();
        sim.load(&firmware(), Vec::new()).unwrap();
        sim.budget = 20_000;
        launched(&mut sim);
        let first = sim.view().unwrap().cycles;
        launched(&mut sim);
        assert!(sim.view().unwrap().cycles >= first + sim.budget);
    }

    #[test]
    fn a_run_stops_on_the_address_it_was_told_to() {
        let mut sim = Sim::default();
        sim.load(&firmware(), Vec::new()).unwrap();
        // The first instruction jumps away from the vector table; wherever it
        // lands is certain to be run again from the start.
        sim.step();
        let target = sim.view().unwrap().pc;
        assert_ne!(target, 0);
        sim.stops = vec![(
            Stop {
                file: "board_check.ino".into(),
                line: 0,
            },
            Some(target),
        )];
        sim.restart();
        sim.budget = 100_000;
        launched(&mut sim);
        assert_eq!(sim.phase, Phase::Stopped);
        assert_eq!(sim.reason, "Breakpoint", "{:?}", sim.reason);
        assert_eq!(sim.view().unwrap().pc, target);
    }

    #[test]
    fn a_run_can_stop_when_the_sketch_prints_what_it_waits_for() {
        let mut sim = Sim::default();
        sim.load(&firmware(), Vec::new()).unwrap();
        sim.expect = "waited".into();
        sim.budget = 20_000_000;
        launched(&mut sim);
        assert_eq!(sim.phase, Phase::Stopped);
        assert_eq!(sim.reason, "Expected text", "{:?}", sim.reason);
        assert!(sim.serial().contains("waited"), "{}", sim.serial());
    }
}
