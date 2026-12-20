//! Debugging a sketch: breakpoints, stepping, the call stack and variables
//! through GDB, and the simulated board when there is no probe.
//!
//! The default place is Kiln's own simulator, which needs no external tool at
//! all; GDB is used for a real probe and, when it is installed, for a simulated
//! board with variables.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use egui::{
    pos2, vec2, Align, Align2, FontId, Frame, Layout, Margin, Painter, Rect, RichText, ScrollArea,
    Sense, Stroke, StrokeKind, Ui,
};
use kiln_build::{BuildRequest, BuildResult};
use kiln_core::JobKind;
use kiln_debug::{Breakpoint, Event, Launch, Reason, Session, Variable};
use kiln_sim::Simulator;

use crate::{
    app::{Activity, AppMessage, ConsoleTab, KilnApp},
    components::{
        action_button, app_palette, field, icon_button_enabled, list_row, segmented, text_at,
        text_button, ButtonKind,
    },
    icons::Icon,
    theme::{
        palette, semibold, Palette, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_META, TEXT_SMALL,
    },
    views::note,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Building,
    Connecting,
    Running,
    Paused,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Place {
    /// Kiln's own simulator: no board, no probe, no avr-gdb.
    #[default]
    Simulator,
    /// The same simulated board, driven through avr-gdb so variables appear.
    GdbSimulator,
    /// A real board behind a GDB server such as OpenOCD.
    Server,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    Into,
    Over,
    Out,
}

pub(crate) enum DebugNews {
    Built(Result<BuildResult, String>),
    Ready(Result<Box<(Session, Option<Simulator>)>, String>),
    Event(Event),
}

struct Watch {
    expression: String,
    value: Option<Result<String, String>>,
}

#[derive(Default)]
pub(crate) struct Debugger {
    epoch: u64,
    phase: Phase,
    pub(crate) place: Place,
    /// Write the program to the board before debugging over a server.
    program_target: bool,
    /// Lines to stop at, by project file. A line with a message was refused.
    stops: BTreeMap<(PathBuf, usize), Option<String>>,
    session: Option<Session>,
    simulator: Option<Simulator>,
    stack: Vec<kiln_debug::Frame>,
    level: usize,
    variables: Vec<Variable>,
    registers: Vec<(String, String)>,
    show_registers: bool,
    watches: Vec<Watch>,
    new_watch: String,
    /// Why the program stopped, in words.
    reason: String,
}

impl Debugger {
    /// Everything starts over for another project.
    pub(crate) fn restarted(&self) -> Self {
        Self {
            epoch: self.epoch + 1,
            place: self.place,
            program_target: self.program_target,
            ..Self::default()
        }
    }

    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }

    pub(crate) fn simulating(&self) -> bool {
        self.simulator.is_some()
    }

    /// Whether a line has a breakpoint, and whether the debugger took it.
    pub(crate) fn stop_at(&self, path: &Path, line: usize) -> Option<Option<&str>> {
        self.stops
            .get(&(path.to_path_buf(), line))
            .map(Option::as_deref)
    }

    pub(crate) fn has_stops(&self) -> bool {
        !self.stops.is_empty()
    }

    /// Breakpoints and watches, for the session file.
    pub(crate) fn kept(&self) -> (Vec<(PathBuf, usize)>, Vec<String>) {
        (
            self.stops.keys().cloned().collect(),
            self.watches
                .iter()
                .map(|watch| watch.expression.clone())
                .collect(),
        )
    }

    pub(crate) fn restore(&mut self, stops: Vec<(PathBuf, usize)>, watches: Vec<String>) {
        for (path, line) in stops {
            self.stops.insert((path, line), None);
        }
        for expression in watches {
            if !self
                .watches
                .iter()
                .any(|watch| watch.expression == expression)
            {
                self.watches.push(Watch {
                    expression,
                    value: None,
                });
            }
        }
    }

    /// Follow an edit: a line that moved keeps its breakpoint.
    pub(crate) fn move_stops(&mut self, path: &Path, moved: impl Fn(usize) -> usize) {
        let mut next = BTreeMap::new();
        for ((known, line), refused) in std::mem::take(&mut self.stops) {
            if known == path {
                next.insert((known, moved(line)), refused);
            } else {
                next.insert((known, line), refused);
            }
        }
        self.stops = next;
    }

    /// What an expression is worth while the program is stopped.
    pub(crate) fn value_of(&self, name: &str) -> Option<String> {
        self.variables
            .iter()
            .find(|variable| variable.name == name)
            .map(|variable| variable.value.clone())
            .or_else(|| {
                self.watches
                    .iter()
                    .find(|watch| watch.expression == name)
                    .and_then(|watch| watch.value.as_ref())
                    // A watch that was refused says why, in place of a value.
                    .map(|value| match value {
                        Ok(text) | Err(text) => text.clone(),
                    })
            })
    }

    fn wanted(&self) -> BTreeSet<Breakpoint> {
        self.stops
            .keys()
            .map(|(path, line)| Breakpoint {
                path: path.clone(),
                line: *line,
            })
            .collect()
    }

    fn paused_somewhere(&self) -> bool {
        self.phase == Phase::Paused
    }
}

impl KilnApp {
    /// Whether an external GDB is available for a simulated board.
    pub(crate) fn gdb_available(&self) -> bool {
        self.settings.debugger.is_file() || kiln_core::tools::cached("avr-gdb").is_some()
    }

    fn start_debugging(&mut self) {
        if self.busy || self.packages.running || self.agent_busy {
            self.error = Some("Wait for the current task to finish.".into());
            return;
        }
        let Some(project) = self.project.clone() else {
            self.error = Some("Open a sketch or PlatformIO project first.".into());
            return;
        };
        let backend = self
            .registry
            .as_ref()
            .and_then(|registry| registry.backends().for_project(&project));
        let Some(backend) = backend else {
            self.error = Some("No build backend is available for this project".into());
            return;
        };
        let target = match self.current_target() {
            Ok(target) => target,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        if target
            .fqbn
            .as_deref()
            .is_some_and(kiln_build::catalog::is_esp32)
            && self.debug.place != Place::Server
        {
            self.show_activity(Activity::Debug);
            self.error = Some("ESP32 needs a hardware debug server. Choose Debug server and connect a compatible probe, or use Verify for a build check.".into());
            return;
        }
        if let Some(reason) = self.setup_blocks_builds() {
            self.error = Some(reason);
            return;
        }
        if let Err(error) = self.save_changes() {
            self.error = Some(format!("Save failed. {error}"));
            return;
        }
        let mut request = BuildRequest::new(project.root().to_path_buf(), target);
        // Kept apart from the normal build, which has other compiler settings.
        request.build_dir = project.root().join(".kiln").join("debug");
        request.optimize_for_debug = true;
        request.verbose = self.settings.verbose_build;
        request.jobs = self.settings.build_jobs;
        // Nothing changed since the last debug build: go straight to the program.
        if let Some(stamp) = crate::stamp::check_debug(project.root(), &request) {
            self.debug_built(Ok(stamp.result()));
            return;
        }
        let stamp_inputs = crate::stamp::inputs(&request);
        let stamp_target = request.target.clone();
        let stamp_root = project.root().to_path_buf();
        let job = self.jobs.start(JobKind::Compile);
        self.active_build = Some(job.id());
        self.build_started = Some(std::time::Instant::now());
        self.busy = true;
        self.error = None;
        self.diagnostics.clear();
        self.build_output.clear();
        self.status = "Compiling for debugging…".into();
        self.debug.epoch += 1;
        self.debug.phase = Phase::Building;
        for refused in self.debug.stops.values_mut() {
            *refused = None;
        }
        self.show_activity(Activity::Debug);
        let epoch = self.debug.epoch;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let result = backend.build(request, job).await;
            let result = result.map_err(|error| error.to_string());
            if let Some(build) = result.as_ref().ok().filter(|build| build.success) {
                if let Err(e) =
                    crate::stamp::write_debug(&stamp_root, stamp_inputs, &stamp_target, build)
                {
                    tracing::warn!("Debug stamp: {e}");
                }
            }
            let _ = sender.send(AppMessage::Debug(epoch, DebugNews::Built(result)));
        });
    }

    pub(crate) fn stop_debugging(&mut self) {
        if self.debug.phase == Phase::Idle && !self.sim.open {
            return;
        }
        if self.debug.phase == Phase::Building {
            if let Some(job) = self.active_build {
                if let Err(error) = self.jobs.cancel(job) {
                    self.error = Some(error.to_string());
                }
            }
            // The build reports back when it has stopped.
            return;
        }
        self.sim.close();
        self.end_debugging();
        self.status = "Stopped debugging".into();
    }

    fn end_debugging(&mut self) {
        self.debug.epoch += 1;
        self.debug.phase = Phase::Idle;
        self.debug.session = None;
        self.debug.simulator = None;
        self.forget_stop();
        for watch in &mut self.debug.watches {
            watch.value = None;
        }
    }

    fn forget_stop(&mut self) {
        self.debug.stack.clear();
        self.debug.variables.clear();
        self.debug.registers.clear();
        self.debug.level = 0;
        self.debug.reason.clear();
    }

    pub(crate) fn debug_news(&mut self, epoch: u64, news: DebugNews) {
        if epoch != self.debug.epoch {
            // A build of a project that was left still has to give way.
            if matches!(news, DebugNews::Built(_)) {
                self.active_build = None;
                self.build_started = None;
                self.busy = false;
            }
            return;
        }
        match news {
            DebugNews::Built(result) => self.debug_built(result),
            DebugNews::Ready(Ok(ready)) => {
                let (session, simulator) = *ready;
                self.debug.session = Some(session);
                self.debug.simulator = simulator;
                self.send_watches();
                self.send_stops();
            }
            DebugNews::Ready(Err(error)) => {
                self.end_debugging();
                self.status = "Debugging did not start".into();
                self.error = Some(error);
            }
            DebugNews::Event(event) => self.debug_event(event),
        }
    }

    fn debug_built(&mut self, result: Result<BuildResult, String>) {
        self.active_build = None;
        self.build_started = None;
        self.busy = false;
        let stopped = kiln_build::BuildError::Cancelled.to_string();
        let build = match result {
            Ok(build) if build.success => build,
            Ok(build) => {
                self.debug.phase = Phase::Idle;
                self.status = "Build failed".into();
                self.diagnostics = build.diagnostics;
                let tab = if self.diagnostics.is_empty() {
                    ConsoleTab::Output
                } else {
                    ConsoleTab::Problems
                };
                self.error = Some("The build failed, so there is nothing to debug yet.".into());
                self.open_dock(tab);
                return;
            }
            Err(error) => {
                self.debug.phase = Phase::Idle;
                self.status = "Debugging did not start".into();
                self.error = (error != stopped).then_some(error);
                return;
            }
        };
        let Some(program) = build
            .artifacts
            .into_iter()
            .find(|path| path.extension().is_some_and(|kind| kind == "elf"))
        else {
            self.debug.phase = Phase::Idle;
            self.error = Some("The build left no program with debug information.".into());
            return;
        };
        self.last_build = Some(BuildResult {
            success: true,
            output: build.output,
            diagnostics: build.diagnostics,
            artifacts: vec![program.clone()],
            build_dir: build.build_dir,
            duration: build.duration,
            size: build.size,
        });
        if self.debug.place == Place::Simulator {
            // Nothing to connect to: run the firmware inside Kiln.
            self.debug.phase = Phase::Paused;
            self.status = "Simulator ready".into();
            if let Err(error) = self.start_simulator(&program) {
                self.error = Some(error);
                self.sim.close();
                self.debug.phase = Phase::Idle;
            } else {
                self.error = None;
                self.refresh_stops();
            }
            return;
        }
        self.debug.phase = Phase::Connecting;
        self.status = "Starting the debugger…".into();
        let simulated = self.debug.place == Place::GdbSimulator;
        if simulated {
            // The simulated board takes over the serial monitor.
            self.arbiter.service().close(&self.selected_port);
            self.reconnect = None;
            self.clear_serial();
            self.plot.clear();
        }
        let mut gdb = self.settings.debugger.clone();
        if simulated && gdb.as_os_str().is_empty() {
            if let Some(found) = kiln_core::tools::cached("avr-gdb") {
                gdb = found;
            }
        }
        let launch = Launch {
            gdb,
            program,
            address: self.settings.debug_server.trim().to_owned(),
            program_target: !simulated && self.debug.program_target,
            breakpoints: self.debug.wanted(),
        };
        let epoch = self.debug.epoch;
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let events = sender.clone();
            let ready = launch_session(launch, simulated, move |event| {
                let _ = events.send(AppMessage::Debug(epoch, DebugNews::Event(event)));
            });
            let _ = sender.send(AppMessage::Debug(epoch, DebugNews::Ready(ready)));
        });
    }

    fn debug_event(&mut self, event: Event) {
        match event {
            Event::Connected => {
                self.debug.phase = Phase::Paused;
                self.status = "Debugger attached".into();
            }
            Event::Running => {
                self.debug.phase = Phase::Running;
                self.status = "Running".into();
                self.forget_stop();
            }
            Event::Stopped(reason) => {
                self.debug.phase = Phase::Paused;
                self.status = "Paused".into();
                self.debug.reason = match &reason {
                    Reason::Breakpoint => "Stopped at a breakpoint".into(),
                    Reason::Step => "Stepped".into(),
                    Reason::Paused => "Paused".into(),
                    Reason::Fault(fault) => format!("The program faulted: {fault}"),
                    Reason::Other(text) => text.clone(),
                };
                if let Reason::Breakpoint | Reason::Step = reason {
                    self.error = None;
                }
            }
            Event::Stack(frames) => {
                self.debug.stack = frames;
                if self.debug.level >= self.debug.stack.len() {
                    self.debug.level = 0;
                }
            }
            Event::Variables(variables) => self.debug.variables = variables,
            Event::Registers(registers) => self.debug.registers = registers,
            Event::Evaluated(expression, value) => {
                if let Some(watch) = self
                    .debug
                    .watches
                    .iter_mut()
                    .find(|watch| watch.expression == expression)
                {
                    watch.value = Some(value);
                }
            }
            Event::Placed(breakpoint, result) => {
                let key = (breakpoint.path.clone(), breakpoint.line);
                match result {
                    Ok(line) if line == breakpoint.line => {
                        self.debug.stops.insert(key, None);
                    }
                    Ok(line) => {
                        // The compiler put the statement on a later line.
                        self.debug.stops.insert(key, None);
                        self.debug.stops.insert((breakpoint.path, line), None);
                        self.status = format!("Breakpoint moved to line {line}");
                    }
                    Err(message) => {
                        self.debug.stops.insert(key, Some(message));
                    }
                }
            }
            Event::Failed(message) => {
                self.error = Some(message);
                self.debug.phase = Phase::Paused;
            }
            Event::Ended => {
                self.end_debugging();
                self.status = "The program ended".into();
            }
        }
    }

    pub(crate) fn debug_continue(&mut self) {
        if self.debug.phase == Phase::Idle {
            self.start_debugging();
            return;
        }
        if self.sim.open {
            let handle = self.handle.clone();
            self.sim.run(&handle);
            self.debug.phase = Phase::Running;
            self.status = "Running".into();
            return;
        }
        if let Some(session) = &self.debug.session {
            session.resume();
            self.debug.phase = Phase::Running;
            self.status = "Running".into();
        }
    }

    pub(crate) fn debug_pause(&mut self) {
        if self.sim.open {
            self.sim.pause();
            self.debug.phase = Phase::Paused;
            self.status = "Paused".into();
            return;
        }
        if let Some(session) = &self.debug.session {
            session.pause();
        }
    }

    pub(crate) fn debug_step(&mut self, step: Step) {
        if self.sim.open {
            match step {
                // A machine has no frames to step over: one instruction is one.
                Step::Into | Step::Over => self.sim.step(),
                Step::Out => {
                    let handle = self.handle.clone();
                    self.sim.run(&handle);
                }
            }
            self.debug.phase = Phase::Paused;
            self.status = "Paused".into();
            return;
        }
        let Some(session) = &self.debug.session else {
            return;
        };
        match step {
            Step::Into => session.step_into(),
            Step::Over => session.step_over(),
            Step::Out => session.run_back_to(self.debug.level.saturating_add(1)),
        }
        self.debug.phase = Phase::Running;
    }

    fn send_stops(&self) {
        if let Some(session) = &self.debug.session {
            session.set_breakpoints(self.debug.wanted());
        }
    }

    fn send_watches(&self) {
        if let Some(session) = &self.debug.session {
            let expressions: Vec<String> = self
                .debug
                .watches
                .iter()
                .map(|watch| watch.expression.clone())
                .collect();
            if !expressions.is_empty() {
                session.watch(expressions);
            }
        }
    }

    /// Take over what the simulated board printed.
    pub(crate) fn tick_debugger(&mut self, context: &egui::Context) {
        if matches!(self.debug.phase, Phase::Connecting | Phase::Running) {
            context.request_repaint_after(Duration::from_millis(33));
        } else if self.debug.phase == Phase::Paused {
            context.request_repaint_after(Duration::from_millis(200));
        }
        if self.sim.open {
            // Refresh even when another panel is in front: the editor marks the
            // line from here.
            self.sim.view();
            self.debug.phase = if self.sim.running() {
                Phase::Running
            } else {
                Phase::Paused
            };
            if self.debug.phase == Phase::Running {
                context.request_repaint_after(Duration::from_millis(50));
            }
        }
        let Some(simulator) = &self.debug.simulator else {
            return;
        };
        let bytes: Vec<u8> = simulator.output.try_iter().take(512).flatten().collect();
        if !bytes.is_empty() {
            self.consume_serial(&bytes);
        }
    }

    /// Send to the simulated board. False when there is none.
    pub(crate) fn send_to_simulator(&mut self, bytes: &[u8]) -> bool {
        if self.sim.open {
            let text = String::from_utf8_lossy(bytes).into_owned();
            self.sim.send(text.trim_end_matches(['\r', '\n']));
            return true;
        }
        let Some(simulator) = &self.debug.simulator else {
            return false;
        };
        let Ok(mut board) = simulator.board.lock() else {
            return false;
        };
        board.input.extend_from_slice(bytes);
        true
    }

    /// Stop at the line the caret is on, or let go of it.
    pub(crate) fn toggle_breakpoint(&mut self, line: usize) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        if self.debug.stops.remove(&(path.clone(), line)).is_none() {
            self.debug.stops.insert((path, line), None);
        }
        self.refresh_stops();
    }

    /// The line the program is on now, if it is stopped.
    pub(crate) fn stopped_line(&self) -> Option<(usize, bool)> {
        if let Some(line) = self
            .debug
            .stack
            .get(self.debug.level)
            .and_then(|frame| frame.line)
        {
            return Some((line, self.debug.level == 0));
        }
        // The built-in simulator stops on a line of one file, with no stack.
        let (file, line) = self.sim.stopped_at()?;
        let active = self.active_file.as_ref()?;
        let name = active.file_name().map(|name| name.to_string_lossy());
        (name.as_deref() == Some(file)).then_some((line as usize, true))
    }

    pub(crate) fn add_watch(&mut self, expression: &str) {
        let expression = expression.trim().to_owned();
        if expression.is_empty()
            || self
                .debug
                .watches
                .iter()
                .any(|w| w.expression == expression)
        {
            return;
        }
        self.debug.watches.push(Watch {
            expression,
            value: None,
        });
        self.send_watches();
    }

    /// The Debug panel in the sidebar.
    pub(crate) fn debug_header(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        ui.add_space(SPACE_SM);
        ui.horizontal(|ui| {
            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("Debug")
                    .font(semibold(TEXT_BODY))
                    .color(colors.text),
            );
        });
        ui.add_space(SPACE_SM);
        self.show_debug_panel(ui);
    }

    pub(crate) fn show_debug_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        match self.debug.phase {
            Phase::Idle => self.debug_start(ui, &colors),
            Phase::Building => {
                ui.add_space(SPACE_SM);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Compiling for debugging…")
                            .size(TEXT_SMALL)
                            .color(colors.text_secondary),
                    );
                });
                ui.add_space(SPACE_SM);
                if text_button(ui, "Stop", ButtonKind::Secondary, true).clicked() {
                    self.stop_debugging();
                }
            }
            Phase::Connecting => {
                ui.add_space(SPACE_SM);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Connecting to the debugger…")
                            .size(TEXT_SMALL)
                            .color(colors.text_secondary),
                    );
                });
            }
            Phase::Running | Phase::Paused => {
                ScrollArea::vertical()
                    .id_salt("debug-panel")
                    .show(ui, |ui| {
                        self.debug_controls(ui, &colors);
                        if self.sim.open {
                            // The built-in simulator has its own picture of the
                            // board: pins, registers and the serial output.
                            self.show_simulator(ui);
                        } else if self.debug.phase == Phase::Paused {
                            self.simulated_pins(ui, &colors);
                            self.debug_stack(ui, &colors);
                            self.debug_variables(ui, &colors);
                            self.debug_watches(ui, &colors);
                            self.debug_registers(ui, &colors);
                        }
                        self.debug_breakpoints(ui, &colors);
                    });
            }
        }
    }

    fn debug_start(&mut self, ui: &mut Ui, colors: &Palette) {
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_SM as i8, 0))
            .show(ui, |ui| {
                let mut places = vec![
                    (Place::Simulator, "Simulator"),
                    (Place::Server, "Debug server"),
                ];
                if self.gdb_available() {
                    places.insert(1, (Place::GdbSimulator, "Simulator + GDB"));
                }
                segmented(ui, &places, &mut self.debug.place);
                ui.add_space(SPACE_SM);
                let words = |ui: &mut Ui, text: &str| {
                    ui.label(RichText::new(text).size(TEXT_SMALL).color(colors.muted));
                };
                match self.debug.place {
                    Place::Simulator => words(
                        ui,
                        "Runs the sketch on a simulated Uno, Nano or Mega. No board, no probe and no extra tool: step, breakpoints, pins and serial.",
                    ),
                    Place::GdbSimulator => words(
                        ui,
                        "The same simulated board, driven through avr-gdb, so variables and expressions are listed too.",
                    ),
                    Place::Server => {
                        words(
                            ui,
                            "Connects to a running GDB server, such as OpenOCD, J-Link or pyOCD, that holds your debug probe.",
                        );
                        ui.add_space(6.0);
                        field(
                            ui,
                            &mut self.settings.debug_server,
                            "localhost:3333",
                            f32::INFINITY,
                        );
                        ui.add_space(6.0);
                        ui.checkbox(
                            &mut self.debug.program_target,
                            "Write the program to the board first",
                        );
                    }
                }
                ui.add_space(SPACE_SM);
                let ready = !self.busy
                    && (self.debug.place != Place::Server
                        || !self.settings.debug_server.trim().is_empty());
                if action_button(
                    ui,
                    "Start debugging",
                    Some(Icon::Play),
                    ButtonKind::Primary,
                    ready,
                )
                .on_hover_text("F5")
                .clicked()
                {
                    self.start_debugging();
                }
                ui.add_space(SPACE_SM);
                if self.debug.has_stops() {
                    note(ui, "Breakpoints are kept for the next run.");
                }
            });
    }

    fn debug_controls(&mut self, ui: &mut Ui, colors: &Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            let running = self.debug.phase == Phase::Running;
            if action_button(
                ui,
                "Continue",
                Some(Icon::Play),
                ButtonKind::Primary,
                !running,
            )
            .on_hover_text("F5")
            .clicked()
            {
                self.debug_continue();
            }
            if action_button(
                ui,
                "Pause",
                Some(Icon::Pause),
                ButtonKind::Secondary,
                running,
            )
            .on_hover_text("F6")
            .clicked()
            {
                self.debug_pause();
            }
            if action_button(ui, "Stop", Some(Icon::Stop), ButtonKind::Secondary, true)
                .on_hover_text("Shift+F5")
                .clicked()
            {
                self.stop_debugging();
            }
        });
        ui.add_space(SPACE_XS);
        let paused = self.debug.paused_somewhere();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_XS;
            if self.sim.loaded()
                && icon_button_enabled(
                    ui,
                    Icon::Refresh,
                    false,
                    !self.sim.running(),
                    "Start the program again",
                )
                .clicked()
            {
                self.sim.restart();
            }
            let steps = [
                (Icon::StepOver, "Step over (F10)", Step::Over),
                (Icon::StepInto, "Step into (F11)", Step::Into),
                (Icon::StepOut, "Step out (Shift+F11)", Step::Out),
            ];
            for (icon, tip, step) in steps {
                if icon_button_enabled(ui, icon, false, paused, tip)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.debug_step(step);
                }
            }
        });
        if !self.debug.reason.is_empty() {
            ui.add_space(SPACE_XS);
            ui.label(
                RichText::new(&self.debug.reason)
                    .size(TEXT_SMALL)
                    .color(colors.text_secondary),
            );
        }
    }

    /// The simulated board's pins, with what can be changed while it runs.
    fn simulated_pins(&mut self, ui: &mut Ui, colors: &Palette) {
        let Some(simulator) = &self.debug.simulator else {
            return;
        };
        heading(ui, "Simulated board");
        let used = self.insight.used_pins();
        let first_analog = usize::from(simulator.chip.first_analog);
        let Ok(mut board) = simulator.board.lock() else {
            return;
        };
        if used.is_empty() {
            note(ui, "The sketch uses no pins that Kiln can see.");
        }
        for (number, label, analog) in used {
            let index = usize::from(number);
            if index >= board.pins.len() {
                continue;
            }
            // A child of fixed size, so a row can never widen the panel.
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            let mut line = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("pin", index))
                    .max_rect(row)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let ui = &mut line;
            ui.add_space(6.0);
            let pin = board.pins[index];
            let (mark, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            let channel = index
                .checked_sub(first_analog)
                .filter(|c| analog && *c < 16);
            if channel.is_none() {
                if pin.high {
                    ui.painter()
                        .circle_filled(mark.center(), 4.5, colors.success);
                } else {
                    let stroke = Stroke::new(1.2, colors.muted);
                    ui.painter().circle_stroke(mark.center(), 4.0, stroke);
                }
            }
            // Whatever the control beside it leaves.
            let room = match channel {
                Some(_) => 136.0,
                None if pin.output => 42.0,
                None => 118.0,
            };
            let width = (ui.available_width() - room).max(30.0);
            let (place, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
            text_at(
                ui.painter(),
                place.left_center(),
                Align2::LEFT_CENTER,
                &label,
                FontId::proportional(TEXT_SMALL),
                colors.text,
                width,
            );
            if let Some(channel) = channel {
                let mut value = f32::from(board.analog[channel]);
                let width = ui.available_width() - 6.0;
                crate::components::slider(ui, &label, &mut value, 0.0..=1023.0, 1.0, width);
                board.analog[channel] = value.round() as u16;
            } else if pin.output {
                let level = if pin.high { "High" } else { "Low" };
                ui.label(RichText::new(level).size(TEXT_SMALL).color(colors.muted));
            } else {
                segmented(
                    ui,
                    &[(None, "Open"), (Some(false), "0"), (Some(true), "1")],
                    &mut board.driven[index],
                );
            }
        }
        ui.add_space(SPACE_MD);
    }

    fn debug_stack(&mut self, ui: &mut Ui, colors: &Palette) {
        if self.debug.stack.is_empty() {
            return;
        }
        heading(ui, "Call stack");
        let frames = self.debug.stack.clone();
        for (level, frame) in frames.iter().enumerate() {
            let name = if frame.function.is_empty() {
                frame.address.clone()
            } else {
                frame.function.clone()
            };
            let (rect, response) = list_row(ui, 24.0, level == self.debug.level, &name);
            let y = rect.center().y;
            text_at(
                ui.painter(),
                pos2(rect.left() + 10.0, y),
                Align2::LEFT_CENTER,
                &name,
                FontId::proportional(TEXT_SMALL),
                if level == self.debug.level {
                    colors.text
                } else {
                    colors.text_secondary
                },
                rect.width() - 20.0,
            );
            if response.clicked() {
                self.debug.level = level;
                if let Some(session) = &self.debug.session {
                    session.select_frame(level);
                }
            }
        }
        ui.add_space(SPACE_MD);
    }

    fn debug_variables(&mut self, ui: &mut Ui, colors: &Palette) {
        if self.debug.variables.is_empty() {
            return;
        }
        heading(ui, "Variables");
        let variables = self.debug.variables.clone();
        for variable in variables {
            let name = if variable.argument {
                format!("{} (argument)", variable.name)
            } else {
                variable.name.clone()
            };
            value_row(ui, colors, &name, &variable.value, colors.text);
        }
        ui.add_space(SPACE_MD);
    }

    fn debug_watches(&mut self, ui: &mut Ui, colors: &Palette) {
        heading(ui, "Watches");
        let mut remove = None;
        for (index, watch) in self.debug.watches.iter().enumerate() {
            let (value, tone) = match &watch.value {
                Some(Ok(value)) => (value.clone(), colors.text),
                Some(Err(error)) => (error.clone(), colors.warning),
                None => ("…".to_owned(), colors.muted),
            };
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let mut line = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("watch", index))
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let ui = &mut line;
            ui.add_space(4.0);
            let width = (ui.available_width() - 28.0).max(40.0);
            text_at(
                ui.painter(),
                rect.left_center() + vec2(4.0, 0.0),
                Align2::LEFT_CENTER,
                &format!("{} = {value}", watch.expression),
                FontId::monospace(TEXT_SMALL),
                tone,
                width,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button_enabled(ui, Icon::Close, false, true, "Remove this watch").clicked()
                {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            self.debug.watches.remove(index);
        }
        ui.add_space(SPACE_XS);
        ui.horizontal(|ui| {
            let width = ui.available_width() - 62.0;
            let input = field(ui, &mut self.debug.new_watch, "Expression", width);
            let ready = !self.debug.new_watch.trim().is_empty();
            if text_button(ui, "Add", ButtonKind::Secondary, ready).clicked()
                || (ready && crate::components::submitted(ui, &input))
            {
                let expression = std::mem::take(&mut self.debug.new_watch);
                self.add_watch(&expression);
            }
        });
        ui.add_space(SPACE_MD);
    }

    fn debug_registers(&mut self, ui: &mut Ui, colors: &Palette) {
        if self.debug.registers.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            if text_button(
                ui,
                if self.debug.show_registers {
                    "Hide registers"
                } else {
                    "Show registers"
                },
                ButtonKind::Quiet,
                true,
            )
            .clicked()
            {
                self.debug.show_registers = !self.debug.show_registers;
            }
        });
        if !self.debug.show_registers {
            return;
        }
        let registers = self.debug.registers.clone();
        let font = FontId::monospace(TEXT_META);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (name, value) in registers {
                ui.label(
                    RichText::new(format!("{name} {value}"))
                        .font(font.clone())
                        .size(TEXT_META)
                        .color(colors.text_secondary),
                );
            }
        });
        ui.add_space(SPACE_MD);
    }

    fn debug_breakpoints(&mut self, ui: &mut Ui, colors: &Palette) {
        heading(ui, "Breakpoints");
        let active = self.active_file.clone();
        if self.debug.stops.is_empty() {
            note(
                ui,
                "Click beside a line number, or press F9, to stop there.",
            );
            return;
        }
        let mut remove = None;
        let stops: Vec<((PathBuf, usize), Option<String>)> = self
            .debug
            .stops
            .iter()
            .map(|(key, refused)| (key.clone(), refused.clone()))
            .collect();
        for ((path, line), refused) in stops {
            let here = active.as_ref().is_some_and(|active| active == &path);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            // The simulator resolves the line to the address in the firmware.
            let text = match self
                .sim
                .stops
                .iter()
                .find(|(stop, _)| stop.file == name && stop.line == line as u32)
            {
                Some((stop, Some(at))) => format!("{} · 0x{at:x}", stop.label()),
                Some((stop, None)) => format!("{} · not in the firmware", stop.label()),
                None => format!("{name}:{line}"),
            };
            let (rect, response) = list_row(ui, 24.0, here, &text);
            let tone = match &refused {
                Some(_) => colors.warning,
                None => colors.text,
            };
            text_at(
                ui.painter(),
                pos2(rect.left() + 22.0, rect.center().y),
                Align2::LEFT_CENTER,
                &text,
                FontId::monospace(TEXT_SMALL),
                tone,
                rect.width() - 30.0,
            );
            let dot = pos2(rect.left() + 10.0, rect.center().y);
            paint_stop(ui.painter(), dot, colors, refused.is_none());
            if response.clicked() {
                self.pending_jump = Some((line, 1));
                self.select_file(path.clone()).ok();
            }
            if response.secondary_clicked() {
                remove = Some((path, line));
            }
        }
        if let Some(key) = remove {
            self.debug.stops.remove(&key);
            self.send_stops();
        }
        ui.add_space(SPACE_XS);
        note(ui, "Right-click a breakpoint to remove it.");
        ui.add_space(SPACE_MD);
    }

    /// Place every line breakpoint again after an edit or a build.
    fn refresh_stops(&mut self) {
        // A refusal was about the program as it was before the edit.
        for refused in self.debug.stops.values_mut() {
            *refused = None;
        }
        if self.sim.open {
            let stops = self
                .debug
                .stops
                .keys()
                .map(|(path, line)| crate::simulator::Stop {
                    file: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    line: *line as u32,
                })
                .collect();
            self.sim.set_stops(stops);
            return;
        }
        self.send_stops();
    }
}

/// A breakpoint in the gutter: filled when the debugger took it.
pub(crate) fn paint_stop(painter: &Painter, dot: egui::Pos2, colors: &Palette, taken: bool) {
    if taken {
        painter.circle_filled(dot, 4.0, colors.error);
    } else {
        painter.circle_stroke(dot, 3.6, Stroke::new(1.4, colors.warning));
    }
}

/// The line the program stopped on, marked behind the text.
pub(crate) fn paint_stopped(painter: &Painter, row: Rect, colors: &Palette, innermost: bool) {
    let fill = colors
        .accent
        .gamma_multiply(if innermost { 0.22 } else { 0.12 });
    painter.rect(row, 0.0, fill, Stroke::NONE, StrokeKind::Inside);
}

fn heading(ui: &mut Ui, text: &str) {
    let colors = app_palette(ui);
    ui.horizontal(|ui| {
        ui.set_height(26.0);
        ui.add_space(6.0);
        ui.label(
            RichText::new(text)
                .font(semibold(TEXT_SMALL))
                .color(colors.text_secondary),
        );
    });
}

/// A name and its value. Long values open in a tooltip.
fn value_row(ui: &mut Ui, colors: &Palette, name: &str, value: &str, tone: egui::Color32) -> Rect {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, colors.surface_hover);
    }
    let font = FontId::monospace(TEXT_SMALL);
    let y = rect.center().y;
    let name_width = (rect.width() * 0.45).max(60.0);
    text_at(
        ui.painter(),
        pos2(rect.left() + 10.0, y),
        Align2::LEFT_CENTER,
        name,
        font.clone(),
        colors.text_secondary,
        name_width,
    );
    text_at(
        ui.painter(),
        pos2(rect.left() + 10.0 + name_width, y),
        Align2::LEFT_CENTER,
        value,
        font,
        tone,
        (rect.width() - name_width - 24.0).max(40.0),
    );
    response.on_hover_text(value);
    rect
}

/// Find GDB, bring up the simulated board when one is wanted, and connect.
fn launch_session(
    mut launch: Launch,
    simulated: bool,
    report: impl Fn(Event) + Send + Sync + 'static,
) -> Result<Box<(Session, Option<Simulator>)>, String> {
    if launch.gdb.as_os_str().is_empty() {
        launch.gdb = kiln_debug::find_gdb(&launch.program).map_err(|error| error.to_string())?;
    }
    let simulator = simulated
        .then(|| Simulator::start(&launch.program))
        .transpose()
        .map_err(|error| format!("The simulator did not start: {error}"))?;
    if let Some(simulator) = &simulator {
        launch.address = format!("127.0.0.1:{}", simulator.port);
    }
    let session = Session::start(launch, report).map_err(|error| error.to_string())?;
    Ok(Box::new((session, simulator)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breakpoint_follows_the_line_it_was_put_on() {
        let mut debugger = Debugger::default();
        let path = PathBuf::from("Blink.ino");
        debugger.stops.insert((path.clone(), 10), None);
        debugger.stops.insert((PathBuf::from("Other.h"), 3), None);
        // Two lines were added above line 10.
        debugger.move_stops(&path, |line| line + 2);
        assert!(debugger.stop_at(&path, 12).is_some());
        assert!(debugger.stop_at(Path::new("Other.h"), 3).is_some());
        assert!(debugger.stop_at(&path, 10).is_none());
    }

    #[test]
    fn a_breakpoint_and_a_watch_survive_a_session() {
        let mut debugger = Debugger::default();
        debugger.restore(vec![(PathBuf::from("Blink.ino"), 7)], vec!["now".into()]);
        let (stops, watches) = debugger.kept();
        assert_eq!(stops, vec![(PathBuf::from("Blink.ino"), 7)]);
        assert_eq!(watches, vec!["now".to_owned()]);
        assert!(debugger.has_stops());
    }

    #[test]
    fn a_watch_shows_its_value_and_a_refusal() {
        let mut debugger = Debugger::default();
        debugger.watches.push(Watch {
            expression: "now".into(),
            value: Some(Ok("500".into())),
        });
        debugger.watches.push(Watch {
            expression: "nope".into(),
            value: Some(Err("no such variable".into())),
        });
        assert_eq!(debugger.value_of("now").as_deref(), Some("500"));
        assert_eq!(
            debugger.value_of("nope").as_deref(),
            Some("no such variable")
        );
        assert_eq!(debugger.value_of("other"), None);
    }

    #[test]
    fn a_refused_breakpoint_keeps_its_reason() {
        let mut debugger = Debugger::default();
        let key = (PathBuf::from("Blink.ino"), 4);
        debugger
            .stops
            .insert(key.clone(), Some("no code there".into()));
        assert_eq!(
            debugger.stop_at(&key.0, key.1).flatten(),
            Some("no code there")
        );
    }

    #[test]
    fn the_simulator_is_the_default_place() {
        assert_eq!(Place::default(), Place::Simulator);
        assert_eq!(Phase::default(), Phase::Idle);
    }
}
