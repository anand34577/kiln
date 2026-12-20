//! One debugging session: a GDB process and what it was asked.

use std::{
    collections::{BTreeSet, HashMap},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
};

use crate::{
    mi::{self, Record, Value},
    Breakpoint, DebugError, Event, Frame, Launch, Reason, Result, Variable,
};

/// What an answer is for.
enum Asked {
    Nothing,
    Connect,
    /// Failing is an answer too.
    Try,
    Place(Breakpoint),
    Stack,
    Variables,
    RegisterNames,
    Registers,
    Evaluate(String),
}

struct State {
    input: ChildStdin,
    next: u64,
    asked: HashMap<u64, Asked>,
    /// GDB's numbers for the breakpoints that are in place.
    placed: HashMap<Breakpoint, String>,
    wanted: BTreeSet<Breakpoint>,
    register_names: Vec<String>,
    watches: Vec<String>,
    running: bool,
    /// The program was only stopped to change breakpoints.
    brief: bool,
    connected: bool,
    ended: bool,
}

type Report = Arc<dyn Fn(Event) + Send + Sync>;

/// Dropping it ends GDB.
pub struct Session {
    state: Arc<Mutex<State>>,
    child: Child,
}

impl Session {
    /// Start GDB and connect. Everything that happens is told to `report`, on
    /// another thread.
    pub fn start(launch: Launch, report: impl Fn(Event) + Send + Sync + 'static) -> Result<Self> {
        let mut command = Command::new(&launch.gdb);
        command
            // `-nx` keeps start-up files, which can run anything, out of it.
            .args(["-nx", "-q", "--interpreter=mi2"])
            .arg(&launch.program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(DebugError::Failed("GDB has no input or output.".into()));
        };
        let state = Arc::new(Mutex::new(State {
            input,
            next: 1,
            asked: HashMap::new(),
            placed: HashMap::new(),
            wanted: launch.breakpoints.clone(),
            register_names: Vec::new(),
            watches: Vec::new(),
            running: false,
            brief: false,
            connected: false,
            ended: false,
        }));
        {
            let mut state = lock(&state);
            for setting in [
                "-gdb-set mi-async on",
                "-gdb-set target-async on",
                "-gdb-set confirm off",
                "-gdb-set print elements 64",
                "-gdb-set python print-stack none",
            ] {
                state.ask(Asked::Try, setting);
            }
            // An address is a host and a port, never a command for GDB to run.
            let address: String = launch
                .address
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || ".:-[]_".contains(*c))
                .collect();
            state.ask(
                Asked::Connect,
                &format!("-target-select extended-remote {address}"),
            );
            if launch.program_target {
                state.ask(Asked::Nothing, "-target-download");
            }
            state.ask(Asked::RegisterNames, "-data-list-register-names");
        }
        let reader = state.clone();
        let report: Report = Arc::new(report);
        std::thread::Builder::new()
            .name("gdb".into())
            .spawn(move || {
                for line in BufReader::new(output).split(b'\n') {
                    let Ok(line) = line else { break };
                    let line = String::from_utf8_lossy(&line);
                    tracing::trace!(%line, "gdb");
                    let events = lock(&reader).hear(mi::parse(&line));
                    for event in events {
                        report(event);
                    }
                }
                lock(&reader).ended = true;
                report(Event::Ended);
            })?;
        Ok(Self { state, child })
    }

    fn when_stopped(&self, command: &str) {
        let mut state = lock(&self.state);
        if !state.running && state.connected {
            state.ask(Asked::Nothing, command);
        }
    }

    pub fn resume(&self) {
        self.when_stopped("-exec-continue");
    }

    pub fn step_over(&self) {
        self.when_stopped("-exec-next");
    }

    pub fn step_into(&self) {
        self.when_stopped("-exec-step");
    }

    /// Run until the function `level` places up the stack goes on.
    pub fn run_back_to(&self, level: usize) {
        self.when_stopped(&format!("-stack-select-frame {}", level.saturating_sub(1)));
        self.when_stopped("-exec-finish");
    }

    pub fn pause(&self) {
        let mut state = lock(&self.state);
        state.brief = false;
        if state.running {
            state.ask(Asked::Nothing, "-exec-interrupt");
        }
    }

    /// Start the program from its beginning, where the target knows how.
    pub fn restart(&self) {
        let mut state = lock(&self.state);
        if state.running {
            return;
        }
        state.ask(
            Asked::Nothing,
            "-interpreter-exec console \"monitor reset\"",
        );
        // GDB keeps registers it read before the reset.
        state.ask(
            Asked::Try,
            "-interpreter-exec console \"maintenance flush register-cache\"",
        );
        state.ask(Asked::Try, "-interpreter-exec console \"flushregs\"");
        state.ask(Asked::Nothing, "-exec-continue");
    }

    /// Show the variables of another function in the stack.
    pub fn select_frame(&self, level: usize) {
        let mut state = lock(&self.state);
        if state.running {
            return;
        }
        state.ask(Asked::Nothing, &format!("-stack-select-frame {level}"));
        state.look(false);
    }

    /// Expressions to work out at every stop.
    pub fn watch(&self, expressions: Vec<String>) {
        let mut state = lock(&self.state);
        state.watches = expressions;
        if !state.running && state.connected {
            state.evaluate_watches();
        }
    }

    pub fn set_breakpoints(&self, wanted: BTreeSet<Breakpoint>) {
        let mut state = lock(&self.state);
        if state.wanted == wanted {
            return;
        }
        state.wanted = wanted;
        if state.running {
            state.brief = true;
            state.ask(Asked::Nothing, "-exec-interrupt");
        } else if state.connected {
            state.place_breakpoints();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl State {
    fn ask(&mut self, asked: Asked, command: &str) {
        let token = self.next;
        self.next += 1;
        self.asked.insert(token, asked);
        // A closed pipe means GDB is gone, which its reader reports.
        let _ = writeln!(self.input, "{token}{command}");
        let _ = self.input.flush();
    }

    fn place_breakpoints(&mut self) {
        let gone: Vec<Breakpoint> = self
            .placed
            .keys()
            .filter(|placed| !self.wanted.contains(placed))
            .cloned()
            .collect();
        for breakpoint in gone {
            if let Some(number) = self.placed.remove(&breakpoint) {
                self.ask(Asked::Nothing, &format!("-break-delete {number}"));
            }
        }
        let new: Vec<Breakpoint> = self
            .wanted
            .iter()
            .filter(|wanted| !self.placed.contains_key(wanted))
            .cloned()
            .collect();
        for breakpoint in new {
            // GDB takes forward slashes everywhere.
            let path = breakpoint.path.to_string_lossy().replace('\\', "/");
            let place = mi::quote(&format!("\"{path}\":{}", breakpoint.line));
            self.ask(Asked::Place(breakpoint), &format!("-break-insert {place}"));
        }
    }

    fn evaluate_watches(&mut self) {
        for expression in self.watches.clone() {
            let command = format!("-data-evaluate-expression {}", mi::quote(&expression));
            self.ask(Asked::Evaluate(expression), &command);
        }
    }

    fn look(&mut self, stack: bool) {
        if stack {
            self.ask(Asked::Stack, "-stack-list-frames 0 63");
        }
        self.ask(Asked::Variables, "-stack-list-variables --all-values");
        self.evaluate_watches();
        self.ask(Asked::Registers, "-data-list-register-values x");
    }

    fn hear(&mut self, record: Record) -> Vec<Event> {
        match record {
            Record::Result(Some(token), state, fields) => {
                let Some(asked) = self.asked.remove(&token) else {
                    return Vec::new();
                };
                let result = if state == "error" {
                    let message = fields.text("msg").unwrap_or("GDB refused a command.");
                    Err(message.to_owned())
                } else {
                    Ok(fields)
                };
                self.answer(asked, result).into_iter().collect()
            }
            Record::Event(name, _) if name == "running" => {
                let was = std::mem::replace(&mut self.running, true);
                if was || self.brief {
                    Vec::new()
                } else {
                    vec![Event::Running]
                }
            }
            Record::Event(name, fields) if name == "stopped" => self.stopped(&fields),
            _ => Vec::new(),
        }
    }

    fn stopped(&mut self, fields: &Value) -> Vec<Event> {
        self.running = false;
        if !self.connected {
            // The stop that comes with connecting.
            return Vec::new();
        }
        let reason = match fields.text("reason") {
            Some("breakpoint-hit") => Reason::Breakpoint,
            Some("end-stepping-range" | "function-finished" | "location-reached") => Reason::Step,
            Some("signal-received") => match fields.text("signal-name") {
                Some("SIGINT" | "0") => Reason::Paused,
                Some("SIGILL") => Reason::Fault(String::new()),
                Some("SIGTRAP") => Reason::Step,
                other => Reason::Other(other.unwrap_or_default().to_owned()),
            },
            Some(other) if other.starts_with("exited") => {
                return vec![Event::Failed("The program ended.".into())]
            }
            // Asynchronous targets leave the reason out after an interrupt.
            None => Reason::Paused,
            Some(other) => Reason::Other(other.replace('-', " ")),
        };
        self.place_breakpoints();
        if std::mem::take(&mut self.brief) && reason == Reason::Paused {
            self.ask(Asked::Nothing, "-exec-continue");
            // Stay quiet about the short stop.
            self.running = true;
            return Vec::new();
        }
        self.look(true);
        vec![Event::Stopped(reason)]
    }

    fn answer(
        &mut self,
        asked: Asked,
        result: std::result::Result<Value, String>,
    ) -> Option<Event> {
        match (asked, result) {
            (Asked::Try, _) => None,
            (Asked::Connect, Ok(_)) => {
                self.connected = true;
                self.place_breakpoints();
                self.look(true);
                Some(Event::Connected)
            }
            (Asked::Connect, Err(error)) => {
                let _ = writeln!(self.input, "-gdb-exit");
                Some(Event::Failed(format!("GDB could not connect: {error}")))
            }
            (Asked::Place(breakpoint), Ok(fields)) => {
                let found = fields.get("bkpt")?;
                self.placed
                    .insert(breakpoint.clone(), found.text("number")?.to_owned());
                let line = found.text("line").and_then(|line| line.parse().ok());
                let line = line.unwrap_or(breakpoint.line);
                Some(Event::Placed(breakpoint, Ok(line)))
            }
            (Asked::Place(breakpoint), Err(error)) => Some(Event::Placed(breakpoint, Err(error))),
            (Asked::Evaluate(expression), result) => {
                let value = result.map(|fields| fields.text("value").unwrap_or_default().into());
                Some(Event::Evaluated(expression, value))
            }
            // Without debug information there is nothing to list.
            (Asked::Stack | Asked::Variables | Asked::Registers | Asked::RegisterNames, Err(_)) => {
                None
            }
            (Asked::Nothing, Err(error)) => Some(Event::Failed(error)),
            (Asked::Nothing, Ok(_)) => None,
            (Asked::Stack, Ok(fields)) => Some(Event::Stack(
                fields.list("stack").iter().map(frame).collect(),
            )),
            (Asked::Variables, Ok(fields)) => Some(Event::Variables(
                fields
                    .list("variables")
                    .iter()
                    .filter_map(|variable| {
                        Some(Variable {
                            name: variable.text("name")?.to_owned(),
                            value: variable.text("value").unwrap_or_default().to_owned(),
                            argument: variable.text("arg").is_some(),
                        })
                    })
                    .collect(),
            )),
            (Asked::RegisterNames, Ok(fields)) => {
                self.register_names = fields
                    .list("register-names")
                    .iter()
                    .map(|name| match name {
                        Value::Text(name) => name.clone(),
                        _ => String::new(),
                    })
                    .collect();
                None
            }
            (Asked::Registers, Ok(fields)) => Some(Event::Registers(
                fields
                    .list("register-values")
                    .iter()
                    .filter_map(|register| {
                        let number: usize = register.text("number")?.parse().ok()?;
                        let name = self.register_names.get(number)?;
                        (!name.is_empty())
                            .then(|| Some((name.clone(), register.text("value")?.to_owned())))?
                    })
                    .collect(),
            )),
        }
    }
}

fn frame(fields: &Value) -> Frame {
    let number = |name| fields.text(name).and_then(|text: &str| text.parse().ok());
    Frame {
        level: number("level").unwrap_or(0),
        function: fields.text("func").unwrap_or("??").to_owned(),
        path: fields
            .text("fullname")
            .or_else(|| fields.text("file"))
            .map(PathBuf::from),
        line: number("line"),
        address: fields.text("addr").unwrap_or_default().to_owned(),
    }
}
