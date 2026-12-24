//! Renders every screen offscreen to PNG files, for looking at a visual change
//! without a board or a desktop session:
//!
//! `KILN_GALLERY=out cargo test -p kiln-app gallery -- --ignored`

use std::path::{Path, PathBuf};

use egui_kittest::Harness;
use kiln_build::{BuildResult, Diagnostic, DiagnosticSeverity, SizeReport, Target};
use kiln_core::{Density, Settings, SettingsStore, Theme};
use kiln_insight::{
    crash::{Crash, Frame},
    memory::{Area, MemoryItem, MemoryMap},
};
use kiln_mcp::{Check, Health};
use kiln_project::Project;
use kiln_serial::{parse_plot_line, SerialPortInfo};
use tokio::runtime::Handle;

use crate::{
    app::{Activity, ConsoleTab, FileAction, KilnApp},
    assistant::Turn,
    dialogs::SettingsPage,
    insight::Found,
};

const SKETCH: &str = r#"#include <Arduino.h>
#include "motor.h"

// Blink the status LED and report the speed.
const int ledPin = LED_BUILTIN;
const unsigned long interval = 500;

unsigned long previous = 0;
bool ledOn = false;

void setup() {
  pinMode(ledPin, OUTPUT);
  Serial.begin(115200);
  motorBegin();
}

void loop() {
  unsigned long now = millis();
  if (now - previous >= interval) {
    previous = now;
    ledOn = !ledOn;
    digitalWrite(ledPin, ledOn ? HIGH : LOW);
    Serial.println(motorSpeed());
  }
}
"#;

const STRUCTURE: &str = r#"namespace hardware {

class StatusLed {
public:
    explicit StatusLed(int pin);
    void begin() { pinMode(pin_, OUTPUT); }
    void toggle() { digitalWrite(pin_, !digitalRead(pin_)); }

private:
    int pin_;
};

StatusLed statusLed(LED_BUILTIN);
}

void setup() { hardware::statusLed.begin(); }
void loop() { hardware::statusLed.toggle(); }
"#;

fn structured(app: &mut KilnApp) {
    app.editor_text = STRUCTURE.into();
    app.commit_editor_text();
    app.console_open = false;
    app.analyse_now();
}

struct Shot {
    name: &'static str,
    size: [f32; 2],
    scale: f32,
    theme: Theme,
    project: bool,
    prepare: fn(&mut KilnApp),
    act: fn(&mut App),
}

fn shot(name: &'static str, prepare: fn(&mut KilnApp)) -> Shot {
    Shot {
        name,
        size: [1360.0, 840.0],
        scale: 1.,
        theme: Theme::Dark,
        project: true,
        prepare,
        act: |_| {},
    }
}

fn workspace(app: &mut KilnApp) {
    app.console_open = true;
    app.ports = vec![SerialPortInfo {
        name: "COM3".into(),
        description: Some("Arduino Uno".into()),
        vid: Some(0x2341),
        pid: Some(0x0043),
        serial_number: None,
    }];
    app.selected_port = "COM3".into();
    app.boards = vec![
        Target {
            id: "arduino:avr:uno".into(),
            name: "Arduino Uno".into(),
            fqbn: None,
            environment: None,
        },
        Target {
            id: "arduino:avr:mega".into(),
            name: "Arduino Mega or Mega 2560".into(),
            fqbn: None,
            environment: None,
        },
        Target {
            id: "esp32:esp32:esp32".into(),
            name: "ESP32 Dev Module".into(),
            fqbn: None,
            environment: None,
        },
    ];
    app.selected_board = "arduino:avr:uno".into();
    app.boards_loading = false;
    app.status = "Compiled".into();
    app.build_output = "Compiling sketch...\nSketch uses 3462 bytes (10%) of program storage space. Maximum is 32256 bytes.\nGlobal variables use 236 bytes (11%) of dynamic memory, leaving 1812 bytes for local variables. Maximum is 2048 bytes.\n".into();
    app.last_build = Some(BuildResult {
        success: true,
        output: String::new(),
        diagnostics: Vec::new(),
        artifacts: Vec::new(),
        build_dir: PathBuf::new(),
        duration: std::time::Duration::from_millis(4_230),
        size: SizeReport {
            flash_used: Some(3_462),
            flash_total: Some(32_256),
            ram_used: Some(236),
            ram_total: Some(2_048),
        },
    });
}

fn problems(app: &mut KilnApp) {
    app.console_tab = ConsoleTab::Problems;
    app.status = "Build failed".into();
    app.error = Some("Build failed with 1 error and 1 warning.".into());
    let problem = |path: &str, line, severity, message: &str| Diagnostic {
        path: Some(app.project.as_ref().unwrap().root().join(path)),
        line: Some(line),
        column: Some(5),
        severity,
        message: message.into(),
    };
    app.diagnostics = vec![
        problem(
            "Blink.ino",
            22,
            DiagnosticSeverity::Error,
            "'digitalWrit' was not declared in this scope; did you mean 'digitalWrite'?",
        ),
        problem(
            "motor.h",
            4,
            DiagnosticSeverity::Warning,
            "unused variable 'duty' [-Wunused-variable]",
        ),
    ];
}

fn converse(app: &mut KilnApp) {
    let step = |tool: &str, subject: &str| kiln_agent::ToolEvent {
        step: 1,
        tool: tool.into(),
        subject: subject.into(),
        success: true,
        output: None,
        error: None,
    };
    app.assistant.turns = vec![Turn {
        prompt: "Why does the LED blink so slowly?".into(),
        answer: "The LED toggles every `interval`, which is **500 ms**, so one full blink takes a second.\n\nTo blink twice as fast:\n\n```cpp\nconst unsigned long interval = 250;\n```\n- Nothing else depends on it.\n- `motorSpeed()` then prints twice as often.".into(),
        events: vec![step("find_symbol", "interval"), step("read_file", "Blink.ino")],
        error: None,
        model: "Local model · qwen2.5-coder:14b".into(),
    }];
}

/// Draw until something came true. Slow computers get more time.
fn settle_until(app: &mut App, done: impl Fn(&App) -> bool) {
    for _ in 0..200 {
        settle(app, 50);
        if done(app) {
            return;
        }
    }
    panic!("it did not happen in time");
}

/// Let work on other threads finish.
fn settle(app: &mut App, milliseconds: u64) {
    for elapsed in (0..milliseconds).step_by(50) {
        std::thread::sleep(std::time::Duration::from_millis(
            (milliseconds - elapsed).min(50),
        ));
        app.state_mut().0.poll_messages();
        app.run_steps(1);
    }
}

fn git(root: &Path, arguments: &[&str]) {
    let done = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Ada",
            "-c",
            "user.email=ada@example.invalid",
        ])
        .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(arguments)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

/// The project in a repository with one commit and a few edits since.
fn versioned(app: &mut KilnApp) {
    let root = app.project.as_ref().unwrap().root().to_path_buf();
    git(&root, &["init", "--initial-branch=main"]);
    git(&root, &["add", "--all"]);
    git(&root, &["commit", "--message=Blink without delay"]);
    let edited = SKETCH
        .replace("interval = 500", "interval = 250")
        .replace("  motorBegin();\n", "")
        .replace("void loop() {\n", "void loop() {\n  readSensors();\n");
    std::fs::write(root.join("Blink.ino"), edited).unwrap();
    std::fs::write(root.join("sensors.h"), "void readSensors();\n").unwrap();
    std::fs::write(root.join("motor.h"), "#pragma once\nvoid motorBegin();\n").unwrap();
    git(&root, &["add", "motor.h"]);
    assert!(!app.editors.lock().unwrap().reload_changed().is_empty());
    app.sync_active_editor();
    app.read_git_now();
}

/// Two edits the assistant suggests but has not made.
fn propose(app: &mut KilnApp) {
    let helper = app.registry.as_ref().unwrap().proposing();
    let handle = app.handle.clone();
    let edits = async move {
        for (old, new) in [
            ("interval = 500", "interval = 250"),
            ("ledOn = !ledOn", "ledOn ^= true"),
        ] {
            let edit =
                serde_json::json!({"path": "Blink.ino", "old_string": old, "new_string": new});
            helper.call("edit_file", edit).await.unwrap();
        }
    };
    std::thread::scope(|scope| scope.spawn(|| handle.block_on(edits)).join().unwrap());
    app.refresh_changes();
}

/// A sketch with a few pins in use and two of them in trouble.
fn wired(app: &mut KilnApp) {
    let project = app.project.clone().unwrap();
    let code = "#pragma once\nconst int motorPin = 5;\nconst int button = 2;\nconst int sensor = A0;\n\nvoid motorBegin() {\n  pinMode(motorPin, OUTPUT);\n  pinMode(button, INPUT_PULLUP);\n  pinMode(0, OUTPUT);\n  analogWrite(4, 128);\n}\n\nint motorSpeed() {\n  return analogRead(sensor) / 4;\n}\n";
    project.write_file("motor.h", code).unwrap();
    app.activity = Activity::Pins;
    app.select_file("motor.h".into()).unwrap();
    app.analyse_now();
}

fn traced() -> Crash {
    let frame = |function: &str, path: &str, line| Frame {
        address: 0x400d_1234,
        function: Some(function.into()),
        path: Some(path.into()),
        line: Some(line),
    };
    Crash {
        reason: "LoadProhibited".into(),
        meaning: "The code used memory it must not touch. Look for a null pointer or an index past the end of an array.".into(),
        frames: vec![
            frame("readSensor(int)", "src/motor.cpp", 12),
            frame("loop()", "Blink.ino", 23),
            frame("loopTask(void*)", "cores/esp32/main.cpp", 74),
        ],
        unresolved: None,
    }
}

fn firmware() -> MemoryMap {
    let item = |name: &str, size, area| MemoryItem {
        name: name.into(),
        size,
        area,
        initialised: false,
    };
    MemoryMap {
        flash: 3_462,
        ram: 236,
        code_ram: 0,
        items: vec![
            item("vfprintf", 866, Area::Flash),
            item("Print::printFloat(double, unsigned char)", 420, Area::Flash),
            item("loop", 348, Area::Flash),
            item("HardwareSerial::write(unsigned char)", 238, Area::Flash),
            item("setup", 206, Area::Flash),
            item("pinMode", 124, Area::Flash),
            item("Serial", 157, Area::Ram),
            item("previous", 4, Area::Ram),
        ],
    }
}

fn check(name: &'static str, health: Health, detail: &str, fix: Option<&str>) -> Check {
    Check {
        name,
        health,
        detail: detail.into(),
        fix: fix.map(Into::into),
    }
}

fn shots() -> Vec<Shot> {
    let themed = |name, theme| Shot {
        theme,
        ..shot(name, |_| {})
    };
    vec![
        Shot {
            project: false,
            ..shot("welcome-dark", |_| {})
        },
        Shot {
            project: false,
            theme: Theme::Light,
            size: [940.0, 620.0],
            ..shot("welcome-light-small", |app| {
                app.settings.recent_projects = vec![
                    "C:/Users/maker/Documents/Arduino/WeatherStation".into(),
                    "C:/Users/maker/Documents/PlatformIO/robot-arm".into(),
                ];
            })
        },
        themed("editor-dark", Theme::Dark),
        themed("editor-light", Theme::Light),
        themed("editor-contrast", Theme::HighContrast),
        Shot {
            size: [940.0, 620.0],
            ..shot("editor-small", problems)
        },
        shot("problems", problems),
        shot("serial", |app| {
            app.console_tab = ConsoleTab::Serial;
            let sent: String = (0..40)
                .map(|n| {
                    format!(
                        "temperature:{:.1},humidity:{}\n",
                        20.0 + n as f32 / 7.0,
                        40 + n
                    )
                })
                .collect();
            app.consume_serial(sent.as_bytes());
            app.activity = Activity::Boards;
        }),
        shot("plotter", |app| {
            app.console_tab = ConsoleTab::Plotter;
            for n in 0..240 {
                let x = n as f32 / 18.0;
                let line = format!(
                    "temperature:{:.2},humidity:{:.2}",
                    21.0 + x.sin() * 4.0,
                    30.0 + (x * 0.6).cos() * 6.0
                );
                app.plot.push(parse_plot_line(&line).unwrap());
            }
            app.activity = Activity::Utilities;
        }),
        Shot {
            act: |app| {
                click(app, 600.0, 530.0);
                press(app, egui::Modifiers::CTRL, egui::Key::End);
                type_text(app, "digi");
                // A floating list is measured for one frame before it shows.
                app.run_steps(3);
            },
            ..shot("completion", |_| {})
        },
        Shot {
            act: |app| click(app, 180.0, 22.0),
            ..shot("board-menu", |_| {})
        },
        Shot {
            act: |app| {
                click(app, 180.0, 22.0);
                app.hover_at(egui::pos2(250.0, 300.0));
                for _ in 0..40 {
                    app.event(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::vec2(0.0, -200.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: egui::Modifiers::NONE,
                    });
                    app.run_steps(1);
                }
            },
            ..shot("board-menu-long", |app| {
                app.boards = (1..=200)
                    .map(|n| Target {
                        id: format!("vendor:arch:board{n}"),
                        name: format!("Board {n}"),
                        fqbn: None,
                        environment: None,
                    })
                    .collect();
            })
        },
        Shot {
            act: |app| click(app, 70.0, 22.0),
            theme: Theme::Light,
            ..shot("project-menu", |_| {})
        },
        Shot {
            act: |app| {
                for _ in 0..40 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    app.run_steps(1);
                }
            },
            ..shot("terminal", |app| app.console_tab = ConsoleTab::Terminal)
        },
        shot("assistant-reply", |app| {
            app.assistant_open = true;
            app.agent_config = toml::from_str(kiln_agent::AgentConfig::example_toml()).unwrap();
            converse(app);
        }),
        shot("review", |app| {
            app.assistant_open = true;
            app.agent_config = toml::from_str(kiln_agent::AgentConfig::example_toml()).unwrap();
            converse(app);
            propose(app);
        }),
        shot("approval", |app| {
            app.assistant_open = true;
            app.agent_config = toml::from_str(kiln_agent::AgentConfig::example_toml()).unwrap();
            converse(app);
            app.assistant.paused = serde_json::from_value(serde_json::json!({
                "mode": "agent", "content": "", "messages": [], "events": [], "steps": 2,
                "pending": [{"id": "1", "name": "upload", "arguments": {}}],
            }))
            .ok();
            assert!(app.assistant.paused.is_some());
        }),
        shot("starter-boards", |app| {
            app.activity = Activity::Boards;
            app.boards.clear();
            app.console_open = false;
        }),
        shot("workshop-serial", |app| {
            app.studio.open = true;
            app.console_open = false;
            app.studio.page = 2;
            app.studio.cfg.checks = vec!["led:1".into(), "led:0".into()];
            app.studio.cfg.commands = vec!["status".into()];
        }),
        shot("workshop-components", |app| {
            app.studio.open = true;
            app.console_open = false;
            app.studio.page = 9;
        }),
        Shot {
            size: [940., 700.],
            ..shot("workshop-python", |app| {
                let root = app
                    .project
                    .as_ref()
                    .unwrap()
                    .root()
                    .parent()
                    .unwrap()
                    .join("Thermostat");
                std::fs::create_dir_all(root.join("lib")).unwrap();
                std::fs::write(
                    root.join("main.py"),
                    "from lib.sensor import read\nprint(read())",
                )
                .unwrap();
                std::fs::write(root.join("lib/sensor.py"), "def read():\n    return 23").unwrap();
                app.open_project(Project::open(&root).unwrap()).unwrap();
                app.ports[0].description = Some("MicroPython board".into());
                app.ports[0].vid = None;
                app.ports[0].pid = None;
                app.studio.open = true;
                app.studio.page = 0;
                app.console_open = false;
                app.sidebar_open = false;
                let plan = kiln_build::micropython::plan(app.project.as_ref().unwrap()).unwrap();
                app.bench_done("micropython_plan", serde_json::json!({}), Ok(plan));
            })
        },
        shot("workshop-release", |app| {
            app.studio.open = true;
            app.console_open = false;
            app.studio.page = 6;
        }),
        shot("dashboard", |app| {
            app.studio.open = true;
            app.builds.image = crate::firmware::Image::capture(
                app.project.as_ref().unwrap().root(),
                app.selected_board.clone(),
                String::new(),
                app.last_build.as_ref(),
            );
            app.console_open = false;
        }),
        shot("search", |app| {
            app.activity = Activity::Search;
            app.insight.query = "ledPin".into();
            app.analyse_now();
        }),
        shot("replace", |app| {
            app.activity = Activity::Search;
            app.plan_replacement("ledPin", "statusPin");
        }),
        shot("git", |app| {
            app.activity = Activity::Git;
            versioned(app);
        }),
        Shot {
            act: |app| settle(app, 600),
            theme: Theme::Light,
            ..shot("git-diff-light", |app| {
                app.activity = Activity::Git;
                versioned(app);
                app.compare_first();
            })
        },
        shot("debug-start", |app| {
            app.activity = Activity::Debug;
            app.toggle_breakpoint(19);
            app.toggle_breakpoint(24);
        }),
        shot("providers", |app| {
            app.agent_config_path = std::env::temp_dir().join("kiln-none").join("agents.toml");
            app.open_providers();
            app.agent_config = toml::from_str(kiln_agent::AgentConfig::example_toml()).unwrap();
        }),
        shot("outline", |app| {
            app.activity = Activity::Outline;
            app.analyse_now();
        }),
        Shot {
            theme: Theme::Midnight,
            ..shot("review-structure", structured)
        },
        Shot {
            theme: Theme::Linen,
            ..shot("review-theme-pair", |app| {
                structured(app);
                app.settings.editor_theme = Some(Theme::Midnight);
            })
        },
        shot("review-library-manager", |app| {
            app.packages.preview_libraries();
            app.open_libraries();
        }),
        shot("review-source-control", |app| {
            app.activity = Activity::Git;
            versioned(app);
        }),
        shot("review-appearance", |app| {
            app.settings.editor_theme = Some(Theme::Linen);
            app.open_settings();
        }),
        shot("review-ai-settings", |app| {
            app.open_settings();
            app.settings_page = SettingsPage::Assistant;
        }),
        shot("pins", wired),
        Shot {
            theme: Theme::Light,
            size: [940.0, 900.0],
            ..shot("pins-mega-light", |app| {
                wired(app);
                app.selected_board = "arduino:avr:mega".into();
                app.analyse_now();
            })
        },
        shot("memory", |app| {
            app.analyse_now();
            app.console_tab = ConsoleTab::Memory;
            app.show_found(Found::Memory(Ok(firmware())));
        }),
        Shot {
            theme: Theme::Light,
            ..shot("memory-light", |app| {
                app.analyse_now();
                app.console_tab = ConsoleTab::Memory;
                app.show_found(Found::Memory(Ok(firmware())));
            })
        },
        Shot {
            size: [940.0, 620.0],
            ..shot("serial-hex-small", |app| {
                app.console_tab = ConsoleTab::Serial;
                app.consume_serial(b"boot ok\r\n\x01\x02\xfftemp:21.5\r\n");
                app.serial.hex = true;
            })
        },
        shot("crash", |app| {
            app.console_tab = ConsoleTab::Serial;
            app.consume_serial(
                b"I (312) wifi: connected\nW (420) sensor: slow reply\nGuru Meditation Error: Core  1 panic'ed (LoadProhibited). Exception was unhandled.\nBacktrace: 0x400d1234:0x3ffb1f90 0x400d5678:0x3ffb1fb0\n",
            );
            app.serial.timestamps = true;
            let crash = kiln_insight::crash::crash(&app.serial.text(), None);
            app.show_found(Found::Crash(crash));
        }),
        Shot {
            size: [940.0, 620.0],
            ..shot("crash-small", |app| {
                app.console_tab = ConsoleTab::Serial;
                app.consume_serial("value:1\n".repeat(40).as_bytes());
                app.show_found(Found::Crash(Some(traced())));
            })
        },
        shot("crash-traced", |app| {
            app.console_tab = ConsoleTab::Serial;
            app.consume_serial("value:1\n".repeat(40).as_bytes());
            app.show_found(Found::Crash(Some(traced())));
        }),
        shot("first-upload", |app| {
            app.first_upload.open = true;
            app.first_upload.missing = Some(Vec::new());
            app.first_upload.outcome = Some(Ok(()));
        }),
        shot("first-upload-none", |app| {
            app.ports.clear();
            app.selected_port.clear();
            app.first_upload.open = true;
            app.first_upload.missing = Some(vec![crate::first_upload::Driver {
                chip: "CH340",
                page: "https://www.wch-ic.com/downloads/CH341SER_EXE.html",
            }]);
        }),
        shot("setup-check", |app| {
            app.insight.show_checks = true;
            app.show_found(Found::Checks(
                Ok(vec![
                    check("Arduino CLI", Health::Good, "1.3.1", None),
                    check("Board", Health::Problem, "Support for esp32:esp32:esp32 is not installed.", Some("Install its platform in Boards and libraries, or choose another board.")),
                    check("Port", Health::Attention, "No serial port was found. You can still compile.", Some("Connect the board with a USB data cable. Boards with a CH340 or CP2102 chip may need a driver.")),
                    check("Sketch", Health::Good, "setup() and loop() are in place", None),
                ]),
            ));
        }),
        Shot {
            act: |app| {
                let pos = egui::pos2(130.0, 206.0);
                app.event(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    app.event(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                    app.run_steps(1);
                }
                app.run_steps(3);
            },
            ..shot("file-menu", |_| {})
        },
        shot("rename", |app| {
            app.new_file_name = "motor.h".into();
            app.file_action = Some(FileAction::Rename("motor.h".into()));
        }),
        shot("find", |app| {
            app.find.open();
            app.find.search_for("ledPin", "");
            app.console_open = false;
        }),
        shot("building", |app| {
            app.busy = true;
            app.status = "Compiling".into();
            app.build_started = Some(std::time::Instant::now());
        }),
        shot("assistant", |app| {
            app.assistant_open = true;
            app.agent_config = kiln_agent::AgentConfig::default();
        }),
        Shot {
            theme: Theme::Light,
            ..shot("palette", |app| app.open_command_palette())
        },
        shot("settings-appearance", |app| app.open_settings()),
        Shot {
            theme: Theme::Light,
            ..shot("settings-build", |app| {
                app.open_settings();
                app.settings_page = SettingsPage::Build;
            })
        },
        shot("settings-tools", |app| {
            app.open_settings();
            app.settings_page = SettingsPage::Tools;
        }),
        shot("settings-updates", |app| {
            app.open_settings();
            app.settings_page = SettingsPage::Updates;
        }),
        shot("examples", |app| {
            app.open_examples();
            app.examples_found(Ok([
                ("Servo", "Sweep"),
                ("Servo", "Knob"),
                ("Wire", "i2c_scanner"),
            ]
            .map(|(library, name)| kiln_build::Example {
                library: library.into(),
                name: name.into(),
                path: name.into(),
            })
            .to_vec()));
        }),
        shot("plugins", |app| {
            app.add_example_plugin(false);
            app.open_plugins();
        }),
        shot("bench-board-reference", |app| {
            app.board_reference
                .preview(crate::board_reference::Model::DevKit);
        }),
        shot("bench-plugin-catalog", |app| {
            app.open_plugins();
        }),
        shot("shortcuts", |app| app.show_shortcuts = true),
        shot("new-sketch", |app| {
            app.open_new_project();
            app.new_project_name = "Blink".into();
            app.dialog_error = Some("A folder named Blink already exists there.".into());
        }),
        shot("packages", |app| {
            app.packages.open = true;
            app.packages.shown = Some(kiln_build::packages::Operation::Search);
            app.packages.output =
                "ID Version Name\narduino:avr 1.8.6 Arduino AVR Boards\nesp32:esp32 3.1.0 esp32\n"
                    .into();
        }),
        shot("x-conflict", |app| {
            app.editor_text = SKETCH.replace("interval = 500", "interval = 250");
            app.commit_editor_text();
            let root = app.project.as_ref().unwrap().root().to_path_buf();
            let theirs = SKETCH.replace("ledPin = LED_BUILTIN", "ledPin = 7");
            std::fs::write(root.join("Blink.ino"), theirs).unwrap();
            app.save_active();
        }),
        shot("x-merge", |app| {
            app.editor_text = SKETCH.replace(
                "  motorBegin();\n",
                "<<<<<<< HEAD\n  motorBegin();\n=======\n  motorBegin(LOW);\n>>>>>>> speed\n",
            );
            app.commit_editor_text();
        }),
        shot("x-folded", |app| {
            app.highlight.fold_all();
            app.carets = vec![(30, 35), (120, 120)];
        }),
        shot("close-file", |app| {
            app.pending_close = Some("Blink.ino".into());
        }),
        Shot {
            theme: Theme::Light,
            ..shot("compact-density", |app| {
                app.settings.density = Density::Compact;
            })
        },
    ]
}

type App<'a> = Harness<'a, (KilnApp, bool)>;

/// The whole app in a fake window, with a small sketch open.
fn window(shot: &Shot, directory: &Path, pixels: bool) -> App<'static> {
    let settings = Settings {
        theme: shot.theme,
        check_for_updates: false,
        ..Settings::default()
    };
    let project = shot.project.then(|| {
        let project = Project::create_arduino(directory, "Blink").unwrap();
        std::fs::write(project.root().join("Blink.ino"), SKETCH).unwrap();
        std::fs::write(project.root().join("motor.h"), "#pragma once\n").unwrap();
        std::fs::create_dir(project.root().join("src")).unwrap();
        std::fs::write(project.root().join("src/motor.cpp"), "").unwrap();
        project
    });
    let store = SettingsStore::new(directory.join("settings.toml"));
    // As the window does: the bundled toolchain is copied out in the background.
    kiln_core::starter::prepare();
    let app = KilnApp::new(
        &egui::Context::default(),
        Handle::current(),
        store,
        settings.clone(),
        project,
    );
    let builder = Harness::builder()
        .with_pixels_per_point(shot.scale)
        .with_size(shot.size)
        .with_theme(if matches!(shot.theme, Theme::Light | Theme::Linen) {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
    let builder = if pixels { builder.wgpu() } else { builder };
    let mut harness = builder.build_ui_state(
        // Fonts take effect one frame after they are installed.
        |ui, (app, ready): &mut (KilnApp, bool)| {
            if *ready {
                app.handle_shortcuts(ui.ctx());
                // The harness insets its content; the app fills the window.
                let window = ui.ctx().content_rect();
                ui.set_clip_rect(window);
                ui.scope_builder(egui::UiBuilder::new().max_rect(window), |ui| app.render(ui));
            }
        },
        (app, false),
    );
    crate::theme::install_fonts(&harness.ctx, false);
    crate::theme::apply_theme(&harness.ctx, settings.theme, settings.density);
    harness.run_steps(2);
    harness.state_mut().1 = true;
    harness.run_steps(2);
    // The file list is read on a worker.
    let mut app = || {
        let app = &mut harness.state_mut().0;
        app.poll_messages();
        app.files_loading
    };
    for _ in 0..100 {
        if !app() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    harness.run_steps(2);
    if shot.project {
        workspace(&mut harness.state_mut().0);
    }
    (shot.prepare)(&mut harness.state_mut().0);
    let density = harness.state().0.settings.density;
    crate::theme::apply_theme(&harness.ctx, settings.theme, density);
    harness.run_steps(6);
    harness
}

fn click(app: &mut App, x: f32, y: f32) {
    let pos = egui::pos2(x, y);
    app.event(egui::Event::PointerMoved(pos));
    app.run_steps(2);
    for pressed in [true, false] {
        app.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        app.run_steps(1);
    }
    app.run_steps(2);
}

fn type_text(app: &mut App, text: &str) {
    for character in text.chars() {
        app.event(egui::Event::Text(character.to_string()));
        app.run_steps(1);
    }
    app.run_steps(1);
}

fn press(app: &mut App, modifiers: egui::Modifiers, key: egui::Key) {
    app.key_press_modifiers(modifiers, key);
    app.run_steps(2);
}

fn render(shot: &Shot, out: &Path) {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = window(shot, directory.path(), true);
    (shot.act)(&mut harness);
    let image = harness.render().unwrap();
    image.save(out.join(format!("{}.png", shot.name))).unwrap();
    if shot.name == "bench-board-reference" {
        use crate::board_reference::Model;
        for model in [Model::Uno, Model::Nano, Model::DevKit] {
            std::fs::write(out.join(model.file()), model.svg()).unwrap();
        }
    }
}

/// A frameless sketch to type into, with the caret at its end.
fn editing(directory: &Path) -> App<'static> {
    let mut app = window(
        &shot("typing", |app| app.console_open = false),
        directory,
        false,
    );
    click(&mut app, 600.0, 530.0);
    press(&mut app, egui::Modifiers::CTRL, egui::Key::End);
    app
}

fn tail(app: &App) -> String {
    let text = app.state().0.editor_text.clone();
    text.strip_prefix(SKETCH).unwrap_or(&text).to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_completes_indents_and_undoes() {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir().unwrap();
    let mut app = editing(directory.path());

    type_text(&mut app, "void blink() {");
    press(&mut app, Modifiers::NONE, Key::Enter);
    type_text(&mut app, "digitalWr");
    assert!(app.state().0.completion.is_open());
    press(&mut app, Modifiers::NONE, Key::Tab);
    assert_eq!(tail(&app), "void blink() {\n  digitalWrite()");
    // The caret sits between the parentheses.
    type_text(&mut app, "9");
    assert_eq!(tail(&app), "void blink() {\n  digitalWrite(9)");

    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::Z);
    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::Z);
    assert_eq!(tail(&app), "void blink() {\n  digitalWr");
    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::Y);
    assert_eq!(tail(&app), "void blink() {\n  digitalWrite()");
}

#[tokio::test(flavor = "multi_thread")]
async fn tab_and_closing_brace_follow_the_block() {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir().unwrap();
    let mut app = editing(directory.path());
    type_text(&mut app, "{");
    press(&mut app, Modifiers::NONE, Key::Enter);
    type_text(&mut app, "}");
    assert_eq!(tail(&app), "{\n}");
    press(&mut app, Modifiers::NONE, Key::Enter);
    press(&mut app, Modifiers::NONE, Key::Tab);
    assert_eq!(tail(&app), "{\n}\n  ");
    press(&mut app, Modifiers::SHIFT, Key::Tab);
    assert_eq!(tail(&app), "{\n}\n");
    // Escape never leaves a dirty state behind or moves focus elsewhere.
    type_text(&mut app, "x");
    assert_eq!(tail(&app), "{\n}\nx");
}

#[tokio::test(flavor = "multi_thread")]
async fn palette_filters_and_runs_a_command() {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("palette", |_| {}), directory.path(), false);
    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::K);
    assert!(app.state().0.command_palette_open);
    type_text(&mut app, "light theme");
    press(&mut app, Modifiers::NONE, Key::Enter);
    assert!(!app.state().0.command_palette_open);
    assert_eq!(app.state().0.settings.theme, Theme::Light);

    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::K);
    type_text(&mut app, "motor.h");
    press(&mut app, Modifiers::NONE, Key::Enter);
    assert_eq!(app.state().0.active_file, Some("motor.h".into()));

    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::P);
    assert!(app.state().0.quick_open);
    type_text(&mut app, "Blink.ino");
    press(&mut app, Modifiers::NONE, Key::Enter);
    assert_eq!(app.state().0.active_file, Some("Blink.ino".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn clicking_debug_keeps_it_visible_in_a_narrow_window() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &Shot {
            size: [960., 640.],
            ..shot("compact-debug", |app| {
                app.assistant_open = true;
                app.activity = Activity::Debug;
            })
        },
        directory.path(),
        false,
    );
    app.run_steps(2);
    for _ in 0..2 {
        app.get_by(|node| {
            node.role() == egui::accesskit::Role::Button && node.label().as_deref() == Some("Debug")
        })
        .click();
        app.run_steps(2);
        assert!(app.state().0.sidebar_open);
        assert!(!app.state().0.assistant_open);
        assert_eq!(app.state().0.activity, Activity::Debug);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn definitions_and_references_follow_the_caret() {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("wired", wired), directory.path(), false);
    let state = &mut app.state_mut().0;
    let line = SKETCH
        .lines()
        .position(|l| l.contains("motorBegin"))
        .unwrap()
        + 1;
    state.go_to("Blink.ino".into(), line, 5);
    app.run_steps(3);
    assert_eq!(app.state().0.cursor_line, line);

    press(&mut app, Modifiers::NONE, Key::F12);
    app.run_steps(3);
    let state = &mut app.state_mut().0;
    assert_eq!(state.active_file, Some("motor.h".into()));
    assert_eq!(state.cursor_line, 6);

    press(&mut app, Modifiers::SHIFT, Key::F12);
    let state = &mut app.state_mut().0;
    assert_eq!(state.activity, Activity::Search);
    // Nothing stands on line 6, column 1 but the word `void`.
    assert_eq!(state.insight.query, "void");
}

#[tokio::test(flavor = "multi_thread")]
async fn clicking_outline_and_structure_jumps_to_the_symbol() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("structure-click", structured),
        directory.path(),
        false,
    );
    app.get_by_label("toggle").click();
    app.run_steps(3);
    assert_eq!(app.state().0.cursor_line, 7, "{}", app.state().0.status);
    assert_eq!(app.state().0.cursor_column, 10);
    app.state_mut().0.open_outline();
    app.run_steps(2);
    app.get_by_label("begin").click();
    app.run_steps(3);
    assert_eq!(
        app.state().0.active_file.as_deref(),
        Some(Path::new("Blink.ino"))
    );
    assert_eq!(app.state().0.cursor_line, 6);
    let state = &mut app.state_mut().0;
    let project = state.project.as_ref().unwrap();
    std::fs::write(project.root().join("motor.h"), "int motorSpeed();\n").unwrap();
    state.analyse_now();
    app.run_steps(2);
    app.get_by_label("Project").click();
    app.run_steps(2);
    app.get_by_label("motorSpeed").click();
    app.run_steps(3);
    assert_eq!(
        app.state().0.active_file.as_deref(),
        Some(Path::new("motor.h"))
    );
    assert_eq!(app.state().0.cursor_column, 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn library_and_ai_setup_are_reachable_from_the_workbench() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("discover-tools", |state| {
            state.packages.preview_libraries();
            state.agent_config_path = state.settings_store.path().with_file_name("agents.toml");
            state.open_settings();
        }),
        directory.path(),
        false,
    );
    app.get_by_label("AI assistant").click();
    app.run_steps(2);
    app.get_by_label("Add AI provider…").click();
    settle(&mut app, 250);
    assert!(app.state().0.providers.open);
    app.get_by_label("Add provider").click();
    settle_until(&mut app, |app| {
        !app.state().0.agent_config.providers.is_empty()
    });
    assert!(app.state().0.assistant_open);
    assert_eq!(app.state().0.agent_provider, "claude");
    settle(&mut app, 300);
    app.get_by_label("Done").click();
    app.run_steps(2);
    app.get_by_label("Cancel").click();
    app.run_steps(2);
    app.get_by_label("Libraries").click();
    app.run_steps(2);
    assert!(app.state().0.packages.libraries_open());
    app.get_by_label("Library Manager");
}

#[tokio::test(flavor = "multi_thread")]
async fn remarks_stay_on_their_line_while_typing() {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("problems", problems), directory.path(), false);
    let lines = |app: &App| -> Vec<_> {
        let diagnostics = &app.state().0.diagnostics;
        diagnostics
            .iter()
            .map(|found| found.line.unwrap())
            .collect()
    };
    app.state_mut().0.go_to("Blink.ino".into(), 3, 1);
    app.run_steps(3);
    press(&mut app, Modifiers::NONE, Key::Enter);
    press(&mut app, Modifiers::NONE, Key::Enter);
    assert_eq!(lines(&app), [24, 4]);
    press(&mut app, Modifiers::NONE, Key::Backspace);
    assert_eq!(lines(&app), [23, 4]);
    // Undo moves them back; the other file's warning never moved.
    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::Z);
    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::Z);
    press(&mut app, Modifiers::COMMAND | Modifiers::CTRL, Key::Z);
    assert_eq!(app.state().0.editor_text, SKETCH);
    assert_eq!(lines(&app), [22, 4]);
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_renamed_and_deleted_only_after_the_dialog() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("files", wired), directory.path(), false);
    let root = app.state().0.project.as_ref().unwrap().root().to_path_buf();
    let state = &mut app.state_mut().0;
    state.new_file_name = "src/drive.h".into();
    state.file_action = Some(FileAction::Rename("motor.h".into()));
    app.run_steps(2);
    app.get_by_label("Rename").click();
    app.run_steps(3);
    let state = &mut app.state_mut().0;
    assert!(root.join("src/drive.h").is_file() && !root.join("motor.h").exists());
    assert_eq!(state.active_file, Some(["src", "drive.h"].iter().collect()));

    state.file_action = Some(FileAction::Delete(["src", "drive.h"].iter().collect()));
    app.run_steps(2);
    assert!(root.join("src/drive.h").exists());
    app.get_by_label("Delete file").click();
    app.run_steps(3);
    assert!(!root.join("src/drive.h").exists());

    // The main file is what makes the folder a project.
    app.state_mut().0.file_action = Some(FileAction::Delete("Blink.ino".into()));
    app.run_steps(2);
    app.get_by_label("Delete file").click();
    app.run_steps(3);
    assert!(root.join("Blink.ino").exists());
    assert!(app.state().0.dialog_error.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_run_waits_and_late_messages_are_dropped() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("assistant", |_| {}), directory.path(), false);
    let state = &mut app.state_mut().0;
    converse(state);
    let run: kiln_agent::AgentRun = serde_json::from_value(serde_json::json!({
        "mode": "agent", "content": "Ready to upload.", "messages": [], "events": [],
        "steps": 1, "pending": [{"id": "1", "name": "upload", "arguments": {}}],
    }))
    .unwrap();
    state.agent_finished(99, Ok(run.clone()));
    assert!(state.assistant.paused.is_none());
    // Opening the project started run number one.
    state.agent_finished(1, Ok(run));
    assert!(state.assistant.paused.is_some() && state.assistant_open);
    assert_eq!(state.assistant.turns[0].answer, "Ready to upload.");
}

#[tokio::test(flavor = "multi_thread")]
async fn replacing_in_the_project_skips_what_was_unticked_and_can_be_undone() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("replace", |_| {}), directory.path(), false);
    let state = &mut app.state_mut().0;
    let root = state.project.as_ref().unwrap().root().to_path_buf();
    std::fs::write(
        root.join("src/motor.cpp"),
        "int motorSpeed() { return 1; }\n",
    )
    .unwrap();
    state.show_activity(Activity::Search);
    state.plan_replacement("motor", "engine");
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let (sketch, source) = (read("Blink.ino"), read("src/motor.cpp"));
    assert!(source.contains("motor"));
    app.run_steps(3);
    app.get_by_label("Replace in Blink.ino:2 #include \"motor.h\"")
        .click();
    app.run_steps(3);
    app.get_by(|node| {
        node.role() == egui::accesskit::Role::Button
            && node
                .label()
                .is_some_and(|label| label.starts_with("Replace "))
    })
    .click();
    app.run_steps(3);
    assert!(read("Blink.ino").contains("#include \"motor.h\""));
    assert!(read("Blink.ino").contains("engineBegin"));
    assert!(read("src/motor.cpp").contains("engine"));
    assert!(app.state().0.editor_text.contains("engineBegin"));
    app.get_by_label("Undo").click();
    app.run_steps(3);
    assert_eq!((read("Blink.ino"), read("src/motor.cpp")), (sketch, source));
}

/// Clicks through allowing a plugin, then runs it on the open file.
#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_runs_only_after_it_was_allowed() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("plugins", |_| {}), directory.path(), false);
    let state = &mut app.state_mut().0;
    state.add_example_plugin(false);
    state.select_file("Blink.ino".into()).unwrap();
    let untidy = SKETCH.replace("bool ledOn = false;", "bool ledOn = false;   ");
    state.editor_text.clone_from(&untidy);
    state.commit_editor_text();
    state.run_plugin("tidy", "trim");
    state.open_plugins();
    assert!(state.plugin_commands().is_empty());
    settle(&mut app, 300);
    assert!(!app.state().0.plugins.showing() || app.state().0.plugins.open);
    app.get_by_label("Allow").click();
    app.run_steps(3);
    app.get_by_label("Done").click();
    app.run_steps(3);
    let state = &mut app.state_mut().0;
    assert_eq!(state.plugin_commands().len(), 2);
    state.run_plugin("tidy", "trim");
    settle_until(&mut app, |app| app.query_by_label("Apply").is_some());
    assert_eq!(
        app.state().0.editor_text,
        untidy,
        "applied without a review"
    );
    if let Some(out) = std::env::var_os("KILN_GALLERY") {
        std::fs::create_dir_all(&out).unwrap();
        let image = app.render().unwrap();
        image.save(Path::new(&out).join("plugin-edit.png")).unwrap();
    }
    app.get_by_label("Apply").click();
    app.run_steps(3);
    assert_eq!(app.state().0.editor_text, SKETCH);
    {
        let state = &mut app.state_mut().0;
        state.editors.lock().unwrap().undo("Blink.ino").unwrap();
        state.sync_active_editor();
    }
    assert_eq!(app.state().0.editor_text, untidy);
    let state = &mut app.state_mut().0;
    state.build_output = "one\ntwo\n".into();
    state.run_plugin("tidy", "lines");
    settle_until(&mut app, |app| app.query_by_label("2").is_some());
    app.get_by_label("2");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "fetches the pinned sample from GitHub"]
async fn catalog_install_and_allow_work_in_a_temporary_profile() {
    use egui_kittest::kittest::Queryable;

    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("bench-plugin-catalog", |app| app.open_plugins()),
        directory.path(),
        false,
    );
    app.get_by_label("Install").click();
    settle_until(&mut app, |app| app.query_by_label("Allow").is_some());
    settle(&mut app, 300);
    assert!(app.state().0.plugin_commands().is_empty());
    app.get_by_label("Allow").click();
    app.run_steps(3);
    assert!(app.state().0.settings.allowed_plugins.contains_key("tidy"));
    assert_eq!(app.state().0.plugin_commands().len(), 2);
    app.get_by_label("Done").click();
    app.run_steps(3);
    assert_eq!(app.state().0.plugin_commands().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn board_reference_fits_the_minimum_window_and_selects_a_pin() {
    use crate::board_reference::Model;
    use egui_kittest::kittest::Queryable;

    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &Shot {
            size: [940.0, 620.0],
            ..shot("bench-board-reference-compact", |app| {
                app.board_reference.preview(Model::DevKit);
            })
        },
        directory.path(),
        false,
    );
    app.run_steps(3);
    assert!(app.state().0.board_reference.open);
    app.get_by_label("Right 4 TX").click();
    app.run_steps(3);
    assert!(app.query_by_label("GPIO1 · TX · PWM").is_some());
}

/// A crash, which never asks about unsaved text, and then the next start.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_start_brings_everything_back() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("session", |_| {}), directory.path(), false);
    let state = &mut app.state_mut().0;
    let project = state.project.clone().unwrap();
    state.select_file("motor.h".into()).unwrap();
    state.editor_text.push_str("// not saved\n");
    state.commit_editor_text();
    state.select_file("Blink.ino".into()).unwrap();
    state.toggle_breakpoint(21);
    state.pending_jump = Some((12, 3));
    app.run_steps(3);
    let state = &mut app.state_mut().0;
    state.keep_session(true, true);
    let on_disk = std::fs::read_to_string(project.root().join("motor.h")).unwrap();
    assert!(!on_disk.contains("not saved"));

    let restart = |state: &mut KilnApp| {
        // As a new process would: nothing in memory survives.
        state.project = None;
        state.active_file = None;
        state.activate_project(project.clone()).unwrap();
    };
    restart(state);
    assert_eq!(state.active_file.as_deref(), Some(Path::new("Blink.ino")));
    assert_eq!(state.pending_jump, Some((12, 3)));
    assert!(state.debug.stop_at(Path::new("Blink.ino"), 21).is_some());
    assert!(state.has_changes());
    state.select_file("motor.h".into()).unwrap();
    assert!(state.editor_text.ends_with("// not saved\n"));

    // Someone else changed the file: theirs stays, ours is put aside.
    state.keep_session(true, true);
    std::fs::write(project.root().join("motor.h"), "// theirs\n").unwrap();
    restart(state);
    assert!(!state.has_changes());
    state.select_file("motor.h".into()).unwrap();
    assert_eq!(state.editor_text, "// theirs\n");
    let told = state.error.clone().unwrap();
    let place = told.split(" is in ").last().unwrap().trim_end_matches('.');
    let kept = std::fs::read_to_string(place).unwrap();
    assert!(kept.ends_with("// not saved\n"));

    // Someone deleted the file: the unsaved text comes back, still unsaved.
    state.editor_text.push_str("// only copy\n");
    state.commit_editor_text();
    state.keep_session(true, true);
    std::fs::remove_file(project.root().join("motor.h")).unwrap();
    restart(state);
    assert!(state.has_changes());
    state.select_file("motor.h".into()).unwrap();
    assert!(state.editor_text.ends_with("// only copy\n"));
    assert!(!project.root().join("motor.h").exists());
    std::fs::write(project.root().join("motor.h"), "// theirs\n").unwrap();

    // Given up on purpose: it does not come back.
    state.editor_text.push_str("// given up\n");
    state.commit_editor_text();
    state.keep_session(false, true);
    restart(state);
    assert!(!state.has_changes());
}

/// An example is copied, never edited in place.
#[tokio::test(flavor = "multi_thread")]
async fn esp32_starter_opens_a_copy_with_board_selection() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &Shot {
            project: false,
            ..shot("esp32", |_| {})
        },
        directory.path(),
        false,
    );
    let state = &mut app.state_mut().0;
    state.settings.sketchbook = Some(directory.path().join("book"));
    let (name, _, code) = crate::starters::EXAMPLES
        .iter()
        .find(|e| e.0 == "ESP32Info")
        .unwrap();
    state.new_starter(name, code).unwrap();
    assert_eq!(state.board_chip, Some("*"));
    assert_eq!(state.activity, Activity::Boards);
    assert!(state.sidebar_open);
    assert_eq!(state.current_target().unwrap().id, "esp32:esp32:esp32");
    assert!(state.editor_text.contains("ESP.getChipModel()"));
    state.select_target("esp32:esp32:XIAO_ESP32C3:CDCOnBoot=cdc".into());
    state.select_listed_target("esp32:esp32:XIAO_ESP32C3".into());
    assert_eq!(
        state.current_target().unwrap().fqbn.as_deref(),
        Some("esp32:esp32:XIAO_ESP32C3:CDCOnBoot=cdc")
    );
    app.run_steps(3);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_example_opens_as_a_copy() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("example", |_| {}), directory.path(), false);
    let library = directory.path().join("Servo/examples/Sweep");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("Sweep.ino"), "void setup() {}\n").unwrap();
    let example = kiln_build::Example {
        library: "Servo".into(),
        name: "Sweep".into(),
        path: library,
    };
    let state = &mut app.state_mut().0;
    let book = directory.path().join("book");
    state.settings.sketchbook = Some(book.clone());
    for name in ["Sweep", "Sweep_2"] {
        state.open_example(&example);
        assert_eq!(state.project.as_ref().unwrap().name(), name);
        assert!(book.join(name).join(format!("{name}.ino")).is_file());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn line_keys_and_go_to_line_work_in_the_editor() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("lines", |_| {}), directory.path(), false);
    app.state_mut().0.pending_jump = Some((13, 5));
    app.run_steps(4);
    let line = |app: &App, number: usize| {
        let text = &app.state().0.editor_text;
        text.lines().nth(number - 1).unwrap().to_owned()
    };
    let serial = line(&app, 13);
    app.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Slash);
    app.run_steps(2);
    assert_eq!(line(&app, 13), format!("  // {}", serial.trim_start()));
    assert!(!app.state().0.show_shortcuts);
    app.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Slash);
    app.run_steps(2);
    app.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowUp);
    app.run_steps(2);
    assert_eq!(line(&app, 12), serial);
    app.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::G);
    app.run_steps(2);
    app.state_mut().0.command_query = ":999".into();
    app.run_steps(2);
    app.key_press(egui::Key::Enter);
    app.run_steps(4);
    assert_eq!(app.state().0.cursor_line, SKETCH.lines().count());
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_are_staged_and_committed_from_the_panel() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("git", |_| {}), directory.path(), false);
    versioned(&mut app.state_mut().0);
    let root = app.state().0.project.as_ref().unwrap().root().to_path_buf();
    git(&root, &["config", "user.name", "Ada"]);
    git(&root, &["config", "user.email", "ada@example.invalid"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    app.state_mut().0.show_activity(Activity::Git);
    app.run_steps(3);
    // The status arrives from a worker, so wait for the button rather than
    // assuming it is drawn by the third frame: a slower machine is not a bug.
    let wait_for = |app: &mut App, label: &str| {
        for _ in 0..600 {
            if app.query_by_label(label).is_some() {
                return;
            }
            settle(app, 25);
        }
        panic!("{label} never appeared");
    };
    wait_for(&mut app, "Stage all");
    app.get_by_label("Stage all").click();
    settle_until(&mut app, |app| app.state().0.git.all_staged());
    app.state_mut().0.git.write_message("Read the sensors");
    app.run_steps(2);
    wait_for(&mut app, "Commit staged");
    app.get_by_label("Commit staged").click();
    settle_until(&mut app, |app| {
        let state = &app.state().0;
        state.error.is_some() || state.git.changed_files() == 0
    });
    assert_eq!(app.state().0.error, None);
    assert_eq!(app.state().0.git.changed_files(), 0);
    let text = app.state().0.editor_text.clone();
    assert!(app.state_mut().0.gutter_changes(&text).is_empty());
    app.get_by(|node| {
        node.role() == egui::accesskit::Role::RadioButton
            && node.label().as_deref() == Some("History")
    })
    .click();
    app.run_steps(3);
    app.get_by_label("Read the sensors");
}

/// The editor with a real clangd, named by `KILN_CLANGD`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs arduino-cli with the AVR core, and clangd"]
async fn clangd_helps_while_typing() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("language", wired), directory.path(), false);
    let state = &mut app.state_mut().0;
    state.settings.language_server = std::env::var_os("KILN_CLANGD").unwrap().into();
    state.apply_tool_settings();
    state.select_file("Blink.ino".into()).unwrap();
    let wait = |app: &mut App, what: &str, done: &dyn Fn(&mut KilnApp) -> bool| {
        for _ in 0..600 {
            settle(app, 50);
            if done(&mut app.state_mut().0) {
                return;
            }
        }
        let state = &app.state().0;
        panic!("{what}: {:?} {:?}", state.language.phase(), state.error);
    };
    wait(&mut app, "did not start", &|app| app.language.ready());
    // A sound sketch has no problems, calls before definitions included.
    let type_in = |app: &mut App, text: &str| {
        let state = &mut app.state_mut().0;
        state.editor_text = text.to_owned();
        state.commit_editor_text();
    };
    let early =
        SKETCH.replace("  motorBegin();\n", "  motorBegin();\n  late();\n") + "\nvoid late() {}\n";
    type_in(&mut app, &early);
    app.state_mut().0.analyse_now();
    settle(&mut app, 4_000);
    let of_file = |app: &mut KilnApp| {
        let problems = app.problems();
        let here = Path::new("Blink.ino");
        let here = problems
            .into_iter()
            .filter(|p| p.path.as_deref() == Some(here));
        here.map(|p| (p.line, p.message)).collect::<Vec<_>>()
    };
    assert_eq!(of_file(&mut app.state_mut().0), []);
    type_in(&mut app, &SKETCH.replace("digitalWrite(", "digitalWrit("));
    wait(&mut app, "no problem reported", &|app| {
        of_file(app)
            .iter()
            .any(|(line, text)| *line == 22 && text.contains("digitalWrit"))
    });
    if let Some(out) = std::env::var_os("KILN_GALLERY") {
        std::fs::create_dir_all(&out).unwrap();
        let image = app.render().unwrap();
        image.save(Path::new(&out).join("language.png")).unwrap();
    }
    let state = &mut app.state_mut().0;
    let word = crate::completion::word_at(SKETCH, SKETCH.find(".begin(").unwrap() + 3);
    state.editor_text = SKETCH.to_owned();
    state.ask_completion(SKETCH, &word);
    // Without drawing, which would close the list again.
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        app.state_mut().0.poll_messages();
        if !app.state().0.server_suggestions(&word).is_empty() {
            break;
        }
    }
    let found = app.state().0.server_suggestions(&word);
    assert!(
        found.iter().any(|item| item.text.starts_with("begin(")),
        "{found:?}"
    );
    let untidy = SKETCH.replace("  previous = now;", "      previous=now;");
    type_in(&mut app, &untidy);
    app.run_steps(2);
    app.state_mut().0.format_file();
    wait(&mut app, "not formatted", &|app| {
        app.status != "Formatting…"
    });
    assert_eq!(app.state().0.editor_text, SKETCH);
    // `setup` calls `motorBegin`, which motor.h defines in line 6.
    let state = &mut app.state_mut().0;
    (state.cursor_line, state.cursor_column) = (14, 5);
    state.go_to_definition();
    wait(&mut app, "no definition", &|app| {
        app.active_file.as_deref() == Some(Path::new("motor.h"))
    });
}

/// Compiles with the Arduino CLI, then steps through the sketch on the
/// built-in simulator: no board, no probe and no avr-gdb. Pictures go to
/// `KILN_GALLERY` when that is set.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs arduino-cli with the AVR core"]
async fn a_sketch_is_debugged_from_the_window() {
    use crate::debugger::Phase;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("debug", wired), directory.path(), false);
    let wait = |app: &mut App, phase: Phase, what: &str| {
        for _ in 0..1_200 {
            settle(app, 50);
            if app.state().0.debug.phase() == phase {
                settle(app, 200);
                return;
            }
        }
        panic!(
            "{what}: {:?}
{}",
            app.state().0.error,
            app.state().0.build_output
        );
    };
    let picture = |app: &mut App, name: &str| {
        if let Some(out) = std::env::var_os("KILN_GALLERY") {
            std::fs::create_dir_all(&out).unwrap();
            let image = app.render().unwrap();
            image.save(Path::new(&out).join(name)).unwrap();
        }
    };
    let line = SKETCH
        .lines()
        .position(|l| l.contains("ledOn = !ledOn"))
        .unwrap()
        + 1;
    // Debugging waits for the toolchain, so wait for it here too.
    for _ in 0..6_000 {
        settle(&mut app, 50);
        if !app.state().0.setup.is_preparing() {
            break;
        }
    }
    assert!(
        !app.state().0.setup.is_preparing(),
        "the toolchain was not ready: {:?}",
        app.state().0.setup
    );
    let state = &mut app.state_mut().0;
    state.select_file("Blink.ino".into()).unwrap();
    state.toggle_breakpoint(line);
    state.insight.touch();
    state.debug_continue();
    // The build runs first, then the simulator waits at its first instruction.
    wait(&mut app, Phase::Paused, "did not start");
    {
        let state = &app.state().0;
        assert_eq!(state.error, None);
        assert!(state.sim.loaded(), "no firmware in the simulator");
        assert_eq!(state.stopped_line(), None, "stopped before running");
    }
    app.state_mut().0.debug_continue();
    wait(&mut app, Phase::Paused, "did not reach the breakpoint");
    {
        let state = &app.state().0;
        assert_eq!(state.error, None);
        assert_eq!(state.stopped_line(), Some((line, true)));
    }
    picture(&mut app, "debug.png");
    // One step goes to the next line of the sketch, not the next instruction.
    press(&mut app, egui::Modifiers::NONE, egui::Key::F10);
    wait(&mut app, Phase::Paused, "did not step");
    assert_eq!(app.state().0.stopped_line(), Some((line + 1, true)));
    // With the breakpoint gone the sketch keeps printing its speed.
    app.state_mut().0.toggle_breakpoint(line);
    // A fast worker can exhaust the default budget before a fixed sleep
    // ends. Wait for the actual UART output and keep time for the F6 check.
    app.state_mut().0.sim.budget = 320_000_000;
    app.state_mut().0.debug_continue();
    settle_until(&mut app, |app| {
        let state = &app.state().0;
        !state.sim.serial().is_empty() || state.debug.phase() == Phase::Paused
    });
    {
        let state = &app.state().0;
        assert_eq!(state.debug.phase(), Phase::Running, "{}", state.sim.reason);
        assert!(!state.sim.serial().is_empty(), "nothing printed");
    }
    picture(&mut app, "debug-running.png");
    press(&mut app, egui::Modifiers::NONE, egui::Key::F6);
    wait(&mut app, Phase::Paused, "did not pause");
    app.state_mut().0.stop_debugging();
    assert_eq!(app.state().0.debug.phase(), Phase::Idle);
    assert_eq!(app.state().0.error, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suggested_edit_is_written_only_on_apply_and_can_be_undone() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("review", |_| {}), directory.path(), false);
    let state = &mut app.state_mut().0;
    state.assistant_open = true;
    state.agent_config = toml::from_str(kiln_agent::AgentConfig::example_toml()).unwrap();
    propose(state);
    app.run_steps(3);
    assert_eq!(app.state().0.editor_text, SKETCH);
    app.get_by_label("Apply all").click();
    app.run_steps(3);
    let state = &mut app.state_mut().0;
    assert!(state.editor_text.contains("interval = 250"));
    assert!(state.assistant.changes.is_empty());
    state.editors.lock().unwrap().undo("Blink.ino").unwrap();
    state.sync_active_editor();
    assert_eq!(state.editor_text, SKETCH);
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_all_goes_through_the_document() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = editing(directory.path());
    {
        let app = &mut app.state_mut().0;
        app.find.open();
        app.find.search_for("ledPin", "statusPin");
    }
    app.run_steps(2);
    use egui_kittest::kittest::Queryable;
    app.get_by_label("All").click();
    app.run_steps(3);
    let state = &app.state().0;
    assert_eq!(state.editor_text, SKETCH.replace("ledPin", "statusPin"));
    let editors = state.editors.lock().unwrap();
    assert!(editors.is_dirty(Path::new("Blink.ino")));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes screenshots to KILN_GALLERY"]
async fn gallery() {
    let Some(out) = std::env::var_os("KILN_GALLERY").map(PathBuf::from) else {
        panic!("set KILN_GALLERY to a folder");
    };
    std::fs::create_dir_all(&out).unwrap();
    let only = std::env::var("KILN_SHOT").unwrap_or_default();
    let shots: Vec<_> = shots()
        .into_iter()
        .filter(|shot| shot.name.contains(&only))
        .collect();
    let runtime = Handle::current();
    std::thread::scope(|scope| {
        for group in shots.chunks(shots.len().div_ceil(8).max(1)) {
            let (out, runtime) = (&out, &runtime);
            scope.spawn(move || {
                let _entered = runtime.enter();
                for shot in group {
                    render(shot, out);
                }
            });
        }
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn all_dashboard_pages_render_in_a_compact_window() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = window(
        &Shot {
            size: [960., 640.],
            theme: Theme::Light,
            ..shot("compact-dashboard", |a| {
                a.studio.open = true;
                a.console_open = false;
            })
        },
        tmp.path(),
        false,
    );
    for page in 0..10 {
        app.state_mut().0.studio.page = page;
        app.run_steps(3);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the Arduino AVR core"]
async fn real_avr_matrix_restores_target_and_records_sizes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = editing(tmp.path());
    let project = Project::create_arduino(tmp.path(), "Matrix").unwrap();
    project
        .write_file(
            Path::new("Matrix.ino"),
            include_str!("../../../examples/Blink/Blink.ino"),
        )
        .unwrap();
    let a = &mut app.state_mut().0;
    a.open_project(project).unwrap();
    a.selected_board = "arduino:avr:mega".into();
    a.studio.cfg.matrix = vec![
        "arduino:avr:uno".into(),
        "arduino:avr:nano:cpu=atmega328".into(),
    ];
    a.start_matrix(a.selected_board.clone());
    for _ in 0..3_000 {
        settle(&mut app, 50);
        if !app.state().0.busy {
            break;
        }
    }
    let a = &app.state().0;
    assert_eq!(a.builds.reports.len(), 2, "{:?}", a.error);
    assert!(
        a.builds.reports.iter().all(|(_, pass)| *pass),
        "{:?} {}",
        a.error,
        a.build_output
    );
    assert_eq!(a.selected_board, "arduino:avr:mega");
    assert_eq!(a.history.len(), 2);
    assert!(!a.builds.image.binaries.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn dashboard_saves_serial_steps_and_inspects_project_layout() {
    use egui_kittest::kittest::Queryable;
    let tmp = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("bench-actions", |a| {
            a.studio.open = true;
            a.console_open = false;
            a.studio.page = 2;
            a.studio.ops.pattern = "ready".into();
            a.serial_input = "status".into();
        }),
        tmp.path(),
        false,
    );
    app.run_steps(3);
    app.get_by_label("Add check").click();
    app.run_steps(3);
    app.get_by_label("Save command").click();
    app.run_steps(3);
    assert_eq!(app.state().0.studio.cfg.checks, ["ready"]);
    assert_eq!(app.state().0.studio.cfg.commands, ["status"]);
    app.state_mut().0.studio.page = 8;
    app.run_steps(3);
    app.get_by_label("Inspect ESP32").click();
    app.run_steps(2);
    settle_until(&mut app, |app| !app.state().0.busy);
    assert!(app.state().0.studio.ops.result.contains("partitions"));
}

#[tokio::test(flavor = "multi_thread")]
async fn micropython_window_and_component_search() {
    use egui_kittest::kittest::Queryable;
    let tmp = tempfile::tempdir().unwrap();
    let mut app = window(&shot("python-window", |_| {}), tmp.path(), false);
    let root = tmp.path().join("MicroPython");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("main.py"), "print(42)").unwrap();
    let a = &mut app.state_mut().0;
    a.open_project(Project::open(&root).unwrap()).unwrap();
    a.studio.open = true;
    a.console_open = false;
    assert_eq!(a.current_target().unwrap().id, "micropython");
    assert_eq!(a.editor_text, "print(42)");
    app.run_steps(4);
    app.get_by_label("Open REPL");
    std::fs::write(root.join("sensor.py"), "pass").unwrap();
    app.get_by_label("Review files").click();
    app.run_steps(2);
    settle_until(&mut app, |a| !a.state().0.busy);
    app.run_steps(3);
    app.get_by_label("sensor.py");
    app.get_by_label("Deploy to COM3");
    app.state_mut().0.selected_port.clear();
    app.run_steps(2);
    app.get_by_label("Select a port to deploy.");
    app.get_by_label("Cancel review").click();
    app.run_steps(3);
    assert!(app.query_by_label("Copy plan").is_none());
    app.state_mut().0.run_build(true);
    settle_until(&mut app, |a| !a.state().0.busy);
    app.run_steps(2);
    app.get_by_label("Copy plan");
    assert!(app.state().0.active_build.is_none());
    app.state_mut().0.studio.page = 9;
    app.state_mut().0.studio.ops.search = "lcd".into();
    app.run_steps(3);
    app.get_by_label("Create DisplayCounter");
}

#[tokio::test(flavor = "multi_thread")]
async fn dashboard_restores_profile_and_rejects_changed_archive() {
    use egui_kittest::kittest::Queryable;
    let tmp = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("profile-recovery", |a| {
            a.studio.open = true;
            a.console_open = false;
            a.studio.page = 1;
            a.studio.profile_name = "Test profile".into();
            a.baud_rate = 57600;
        }),
        tmp.path(),
        false,
    );
    app.run_steps(3);
    app.get_by_label("Save current settings").click();
    app.run_steps(3);
    app.state_mut().0.baud_rate = 9600;
    app.get_by_label("Apply").click();
    app.run_steps(3);
    assert_eq!(app.state().0.baud_rate, 57600);
    let dir = app
        .state()
        .0
        .project
        .as_ref()
        .unwrap()
        .root()
        .join("firmware-1.0.0");
    std::fs::create_dir(&dir).unwrap();
    let image = dir.join("Blink.ino.hex");
    std::fs::write(&image, b"known").unwrap();
    let manifest = serde_json::json!({"version":"1.0.0","target":"arduino:avr:uno",
        "sha256":{"Blink.ino.hex":crate::firmware::digest(b"known")}});
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    app.state_mut().0.studio.page = 6;
    app.state_mut().0.studio.ops.release = "firmware-1.0.0".into();
    for valid in [true, false] {
        app.run_steps(3);
        app.get_by_label("Inspect release").click();
        app.run_steps(2);
        settle_until(&mut app, |a| !a.state().0.busy);
        assert_eq!(
            app.state().0.studio.ops.passed,
            valid,
            "{}",
            app.state().0.studio.ops.result
        );
        std::fs::write(&image, b"changed").unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn release_controls_survive_narrow_high_dpi_layouts() {
    use egui_kittest::kittest::Queryable;
    for scale in [1.25, 1.5, 2.] {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = window(
            &Shot {
                scale,
                size: [940., 620.],
                ..shot("scaled", |a| {
                    a.studio.open = true;
                    a.studio.page = 6;
                    a.console_open = false;
                    a.sidebar_open = false;
                })
            },
            tmp.path(),
            false,
        );
        app.run_steps(3);
        app.get_by_label("Inspect release");
        app.get_by_label("Verify to create firmware");
        app.get_by_label("Devices").click();
        app.run_steps(3);
        app.get_by_label("Check setup");
    }
}

/// The time a frame takes with a large file open. Run it from a release build:
/// `cargo test --release -p kiln-app large_files -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement"]
async fn large_files_stay_quick() {
    for lines in [200usize, 5_000, 20_000] {
        let directory = tempfile::tempdir().unwrap();
        let mut app = window(
            &shot("large", |app| app.console_open = false),
            directory.path(),
            false,
        );
        let root = app.state().0.project.as_ref().unwrap().root().to_path_buf();
        let line = |i| format!("int value_{i} = compute({i}, \"text\"); // note {i}\n");
        let text: String = (0..lines).map(line).collect();
        std::fs::write(root.join("large.h"), text).unwrap();
        app.state_mut().0.select_file("large.h".into()).unwrap();
        app.run_steps(4);
        click(&mut app, 700.0, 300.0);
        // The harness describes every line to a screen reader, which would be
        // most of the time. This is a frame as most people get it.
        let context = egui::Context::default();
        crate::theme::install_fonts(&context, false);
        crate::theme::apply_theme(&context, Theme::Dark, Default::default());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let start = std::time::Instant::now();
            let mut output = context.run_ui(input, |ui| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(screen), |ui| {
                    app.state_mut().0.render(ui);
                });
            });
            let meshes = context.tessellate(output.shapes, output.pixels_per_point);
            let drawn: usize = meshes
                .iter()
                .map(|clipped| match &clipped.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
                    _ => 0,
                })
                .sum();
            assert!(drawn > 8_000, "the code was not drawn");
            output.textures_delta.clear();
            start.elapsed().as_secs_f64() * 1e3
        };
        let pos = egui::pos2(700.0, 300.0);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
        ] {
            frame(&mut app, events);
        }
        for (what, typing) in [("idle", false), ("typing", true)] {
            let mut times: Vec<f64> = (0..15)
                .map(|_| {
                    let key = egui::Event::Text("q".into());
                    frame(&mut app, if typing { vec![key] } else { vec![] })
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!(
                "{lines} lines, {what}: {:.1} ms, worst {:.1} ms",
                times[7], times[14]
            );
        }
        assert!(app.state().0.editor_text.contains("qqq"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn several_carets_folds_and_conflicts_work_in_the_editor() {
    use egui::{Key, Modifiers};
    let directory = tempfile::tempdir().unwrap();
    let mut app = editing(directory.path());
    press(&mut app, Modifiers::NONE, Key::Enter);
    type_text(&mut app, "int led;");
    press(&mut app, Modifiers::NONE, Key::Enter);
    type_text(&mut app, "led = 1;");
    let last = app.state().0.editor_text.lines().count();
    app.state_mut().0.pending_jump = Some((last, 2));
    app.run_steps(3);
    press(&mut app, Modifiers::COMMAND, Key::D);
    press(&mut app, Modifiers::COMMAND, Key::D);
    let count = |app: &App, word: &str| app.state().0.editor_text.matches(word).count();
    let before = count(&app, "led");
    type_text(&mut app, "lamp");
    assert_eq!(count(&app, "lamp"), 2, "{}", app.state().0.editor_text);
    assert_eq!(count(&app, "led"), before - 2);
    press(&mut app, Modifiers::NONE, Key::Escape);
    assert!(app.state().0.carets.is_empty());

    let text = "void f() {\n  a();\n  b();\n}\nint x;\n";
    app.state_mut().0.editor_text = text.into();
    app.state_mut().0.commit_editor_text();
    app.state_mut().0.pending_jump = Some((2, 3));
    app.run_steps(3);
    press(
        &mut app,
        Modifiers::COMMAND | Modifiers::SHIFT,
        Key::OpenBracket,
    );
    app.run_steps(3);
    app.state_mut().0.pending_jump = Some((1, 1));
    app.run_steps(3);
    if !app.state().0.highlight.is_folded(0) {
        press(
            &mut app,
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::OpenBracket,
        );
    }
    assert!(app.state().0.highlight.is_folded(0));
    press(&mut app, Modifiers::NONE, Key::ArrowDown);
    app.run_steps(2);
    assert_eq!(app.state().0.cursor_line, 4);
    press(&mut app, Modifiers::NONE, Key::ArrowUp);
    app.run_steps(2);
    assert_eq!(app.state().0.cursor_line, 1);
    app.state_mut().0.pending_jump = Some((3, 1));
    app.run_steps(3);
    assert!(!app.state().0.highlight.is_folded(0));
    assert_eq!(app.state().0.editor_text, text);

    app.state_mut().0.editor_text = "<<<<<<< a\n1\n=======\n2\n>>>>>>> b\n".into();
    app.state_mut().0.commit_editor_text();
    app.run_steps(3);
    use egui_kittest::kittest::Queryable;
    app.get_by_label("Keep theirs").click();
    app.run_steps(3);
    assert_eq!(app.state().0.editor_text, "2\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_changed_twice_asks_which_version_to_keep() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = editing(directory.path());
    let root = app.state().0.project.as_ref().unwrap().root().to_path_buf();
    let path = root.join(app.state().0.active_file.as_ref().unwrap());
    for (button, kept) in [
        ("Keep mine", "// mine"),
        ("Use the version on disk", "// theirs"),
    ] {
        click(&mut app, 600.0, 530.0);
        type_text(&mut app, "// mine");
        std::fs::write(&path, "// theirs\n").unwrap();
        app.state_mut().0.save_active();
        app.run_steps(8);
        assert!(app.state().0.conflict.is_some());
        app.get_by_label(button).click();
        app.run_steps(4);
        assert!(
            app.state().0.conflict.is_none(),
            "{button}: {}",
            app.state().0.status
        );
        assert!(std::fs::read_to_string(&path).unwrap().contains(kept));
        assert!(app.state().0.editor_text.contains(kept));
        assert!(!app.state().0.has_changes());
    }
}

/// Every control on every screen has to say what it is, or a screen reader
/// reads it as just "button".
#[tokio::test(flavor = "multi_thread")]
async fn every_control_has_a_name() {
    use egui_kittest::kittest::NodeT;
    let runtime = Handle::current();
    let all = shots();
    let unnamed: Vec<String> = std::thread::scope(|scope| {
        let groups = all.chunks(all.len().div_ceil(6)).map(|group| {
            let runtime = &runtime;
            scope.spawn(move || {
                let _entered = runtime.enter();
                let mut found = Vec::new();
                for shot in group {
                    let directory = tempfile::tempdir().unwrap();
                    let mut app = window(shot, directory.path(), false);
                    (shot.act)(&mut app);
                    for node in app.root().children_recursive() {
                        let node = node.accesskit_node();
                        let role = format!("{:?}", node.role());
                        let acts = [
                            "Button",
                            "CheckBox",
                            "TextInput",
                            "MultilineTextInput",
                            "PasswordInput",
                            "ComboBox",
                            "Slider",
                            "SpinButton",
                            "Tab",
                            "Link",
                            "RadioButton",
                            "MenuItem",
                        ]
                        .contains(&role.as_str());
                        let named = node.label().is_some_and(|label| !label.trim().is_empty());
                        let drawn = node
                            .bounding_box()
                            .is_some_and(|area| area.width() > 0.0 && area.height() > 0.0);
                        if acts && drawn && !named {
                            let area = node.bounding_box().unwrap();
                            found.push(format!(
                                "{}: {role} at {:.0},{:.0}",
                                shot.name, area.x0, area.y0
                            ));
                        }
                    }
                }
                found
            })
        });
        let groups: Vec<_> = groups.collect();
        groups
            .into_iter()
            .flat_map(|group| group.join().unwrap())
            .collect()
    });
    assert!(unnamed.is_empty(), "{}", unnamed.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sketch_name_is_checked_while_it_is_typed() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("name", |app| app.open_new_project()),
        directory.path(),
        false,
    );
    app.state_mut().0.new_project_name = "My Sketch".into();
    app.run_steps(4);
    app.get_by_label("Use My_Sketch").click();
    app.run_steps(4);
    assert_eq!(app.state().0.new_project_name, "My_Sketch");
    assert!(app.query_by_label("Use My_Sketch").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_task_can_be_stopped_before_closing_but_not_an_upload() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(&shot("closing", |_| {}), directory.path(), false);
    let job = app.state().0.jobs.start(kiln_core::JobKind::Upload);
    app.state_mut().0.busy = true;
    app.state_mut().0.transition = Some(crate::app::Transition::Stop);
    app.run_steps(6);
    assert!(app.query_by_label("Stop and close").is_none());
    app.get_by_label("Keep working").click();
    app.run_steps(4);
    job.finish(kiln_core::JobStatus::Succeeded, None);
    let job = app.state().0.jobs.start(kiln_core::JobKind::Compile);
    app.state_mut().0.transition = Some(crate::app::Transition::Stop);
    app.run_steps(6);
    app.get_by_label("Stop and close").click();
    app.run_steps(4);
    assert!(job.is_cancelled() && app.state().0.stopping);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_upload_is_guided_from_the_port_to_serial() {
    use egui_kittest::kittest::Queryable;
    let directory = tempfile::tempdir().unwrap();
    let mut app = window(
        &shot("guide", |app| {
            app.selected_port.clear();
            app.selected_board = "arduino:avr:nano".into();
        }),
        directory.path(),
        false,
    );
    // Upload without a port leads into the guide instead of an error. Without
    // an Arduino CLI there is one about the boards already.
    let before = app.state().0.error.clone();
    app.state_mut().0.run_build(true);
    assert!(app.state().0.first_upload.open);
    assert_eq!(app.state().0.error, before);
    // The real computer's ports and drivers must not arrive during the test.
    let ports = app.state().0.ports.clone();
    settle(&mut app, 200);
    app.state_mut().0.ports = ports;
    app.run_steps(8);
    app.get_by_label("Finish the steps above first.");
    app.get_by_label("Use COM3").click();
    app.run_steps(4);
    // An Arduino Uno says what it is, so the board is chosen with the port.
    assert_eq!(app.state().0.selected_port, "COM3");
    assert_eq!(app.state().0.selected_board, "arduino:avr:uno");

    app.state_mut().0.first_upload.outcome = Some(Err("The board did not answer.".into()));
    app.run_steps(4);
    app.get_by_label("Upload again");
    app.get_by_label("The board did not answer.");
    app.state_mut().0.first_upload.outcome = Some(Ok(()));
    app.run_steps(4);
    app.get_by_label("The sketch talks at 115200 baud. Serial shows what it says.");
}
