mod app;
mod assistant;
mod bench;
mod board_reference;
mod clangd_setup;
mod code_view;
mod completion;
mod components;
mod conflict;
mod cursors;
mod debugger;
mod dialogs;
mod dock;
mod editor;
mod examples;
mod firmware;
mod first_upload;
#[cfg(test)]
mod gallery;
mod history;
mod icons;
mod insight;
mod lab;
mod language;
mod lines;
mod merge;
mod monitor;
mod mqtt;
mod operations;
mod packages;
mod panels;
mod plugin_catalog;
mod plugins;
mod providers;
mod report;
mod review;
mod second;
mod session;
mod simulator;
mod source_control;
mod stamp;
mod starters;
mod studio;
mod syntax;
mod terminal;
mod theme;
mod titlebar;
mod toast;
mod transport;
mod updates;
mod views;
mod welcome;
mod zip;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use app::KilnApp;
use clap::{Args, Parser, Subcommand};
use kiln_build::Target;
use kiln_core::{EventBus, JobManager, Settings, SettingsStore};
use kiln_mcp::{serve_stdio, ApprovalPolicy, ToolRegistry};
use kiln_project::{Project, ProjectKind};
use kiln_serial::{PortArbiter, SerialService};
use serde_json::{json, Map, Value};

const WINDOW_TITLE: &str = "Kiln";
const MIN_WINDOW: [f32; 2] = [940.0, 620.0];

/// Window and taskbar icon, generated from `tools/make-icon.py`.
fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../../../assets/icon/kiln-128.rgba").to_vec(),
        width: 128,
        height: 128,
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "kiln",
    version,
    about = "Kiln — a native workbench for Arduino and PlatformIO"
)]
struct Cli {
    /// Open this project in the desktop app.
    #[arg(long)]
    project: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Expose workspace tools over the Model Context Protocol.
    Mcp(McpArgs),
    /// Compile a project, optionally flashing it after a successful build.
    Build(BuildArgs),
    /// List targets reported by the project's toolchain.
    Boards(ProjectArgs),
    /// List detected serial ports. Needs no project.
    Ports(PortsArgs),
    /// Check that the toolchain, board, port and sketch are ready.
    Doctor(ReportArgs),
    /// Show the pins a project uses and any conflicts.
    Pins(ReportArgs),
    /// Show what fills flash and RAM in the last build.
    Memory(ReportArgs),
    /// Explain an ESP crash or compiler output read from standard input.
    Explain(ReportArgs),
    /// Run any workspace tool and print its JSON result.
    Call(CallArgs),
}

#[derive(Debug, Args)]
struct ProjectArgs {
    #[arg(long, default_value = ".")]
    project: PathBuf,
}

#[derive(Debug, Args)]
struct PortsArgs {
    /// Not needed. Accepted so that older scripts keep working.
    #[arg(long, hide = true)]
    project: Option<PathBuf>,
}

/// The board to work for, instead of the one last chosen in the window.
#[derive(Clone, Debug, Default, Args)]
struct TargetArgs {
    /// Arduino board, for example arduino:avr:uno.
    #[arg(long, conflicts_with = "environment")]
    fqbn: Option<String>,
    /// PlatformIO environment.
    #[arg(long)]
    environment: Option<String>,
}

#[derive(Debug, Args)]
struct ReportArgs {
    #[arg(long, default_value = ".")]
    project: PathBuf,
    #[command(flatten)]
    target: TargetArgs,
    /// Print JSON for scripts and agents.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct CallArgs {
    /// Tool name. Leave it out to list the tools.
    tool: Option<String>,
    /// Arguments as a JSON object.
    #[arg(default_value = "{}")]
    arguments: String,
    #[arg(long, default_value = ".")]
    project: PathBuf,
    #[command(flatten)]
    target: TargetArgs,
    /// Permit a dangerous tool, for example --allow upload. Repeatable.
    #[arg(long = "allow")]
    allow: Vec<String>,
}

#[derive(Debug, Args)]
struct McpArgs {
    #[arg(long)]
    project: PathBuf,
    #[command(flatten)]
    target: TargetArgs,
    /// Serve over stdio (the only transport in this milestone).
    #[arg(long)]
    stdio: bool,
    /// Permit a dangerous tool, for example --allow upload. Repeatable.
    #[arg(long = "allow")]
    allow: Vec<String>,
}

#[derive(Debug, Args)]
struct BuildArgs {
    #[arg(long)]
    project: PathBuf,
    #[arg(long)]
    fqbn: Option<String>,
    #[arg(long)]
    environment: Option<String>,
    #[arg(long)]
    port: Option<String>,
    #[arg(long)]
    upload: bool,
    /// Reviewed SHA-256 from micropython_plan. Required for MicroPython uploads.
    #[arg(long, requires="upload", conflicts_with_all=["fqbn","environment","verify"])]
    sha256: Option<String>,
    /// Exact unique device identity from list_ports.
    #[arg(long, requires = "upload")]
    usb_id: Option<String>,
    /// Ask Arduino CLI to verify the firmware after flashing.
    #[arg(long, requires = "upload")]
    verify: bool,
    #[arg(long)]
    verbose: bool,
    #[arg(long)]
    clean: bool,
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {}", plain_chain(&error));
            std::process::ExitCode::FAILURE
        }
    }
}

/// An error and its causes in one line, without saying anything twice.
fn plain_chain(error: &anyhow::Error) -> String {
    let mut text = error.to_string();
    for cause in error.chain().skip(1) {
        let cause = cause.to_string();
        // The system's own wording repeats the plain one before it.
        if !text.contains(&cause) && !cause.contains("(os error") {
            text = format!("{}: {cause}", text.trim_end_matches(['.', ':']));
        }
    }
    text
}

fn run() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .try_init();
    let cli = Cli::parse();
    if cli.command.is_none() {
        // Copy the kit beside the window, so a first run shows progress instead
        // of nothing at all.
        kiln_core::starter::prepare();
    } else if let Err(e) = kiln_core::starter::initialize() {
        tracing::warn!("Starter kit unavailable: {e}");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("create the async runtime")?;
    match cli.command {
        Some(Command::Mcp(arguments)) => runtime.block_on(run_mcp(arguments))?,
        Some(Command::Build(arguments)) => runtime.block_on(run_build(arguments))?,
        Some(Command::Boards(arguments)) => {
            runtime.block_on(run_query(arguments, "list_boards"))?
        }
        Some(Command::Ports(arguments)) => list_ports(arguments)?,
        Some(Command::Doctor(arguments)) => runtime.block_on(report::doctor(arguments))?,
        Some(Command::Pins(arguments)) => report::pins(arguments)?,
        Some(Command::Memory(arguments)) => report::memory(arguments)?,
        Some(Command::Explain(arguments)) => report::explain(arguments)?,
        Some(Command::Call(arguments)) => runtime.block_on(run_call(arguments))?,
        None => {
            let settings_store = SettingsStore::platform_default()?;
            let (settings, warning) = load_settings(&settings_store);
            let project = cli.project.map(Project::open).transpose()?;
            release_console();
            let size = settings.window_size.unwrap_or([1280.0, 800.0]);
            let handle = runtime.handle().clone();
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_title(WINDOW_TITLE)
                    .with_app_id("kiln")
                    .with_inner_size([size[0].max(MIN_WINDOW[0]), size[1].max(MIN_WINDOW[1])])
                    .with_min_inner_size(MIN_WINDOW)
                    .with_maximized(settings.window_maximized)
                    // The shell draws its own title bar and window buttons.
                    .with_decorations(false)
                    .with_icon(window_icon()),
                centered: true,
                ..Default::default()
            };
            let result = eframe::run_native(
                WINDOW_TITLE,
                options,
                Box::new(move |creation| {
                    let mut app = KilnApp::new(
                        &creation.egui_ctx,
                        handle,
                        settings_store,
                        settings,
                        project,
                    );
                    app.error = app.error.or(warning);
                    Ok(Box::new(app))
                }),
            );
            drop(runtime);
            result.map_err(|error| anyhow!(error.to_string()))?;
        }
    }
    Ok(())
}

/// Read the preferences, or start with defaults when the file is damaged. The
/// damaged file is copied aside because the app writes a new one.
fn load_settings(store: &SettingsStore) -> (Settings, Option<String>) {
    let error = match store.load() {
        Ok(settings) => return (settings, None),
        Err(error) => error,
    };
    let copy = store.path().with_file_name("settings.invalid.toml");
    let kept = match std::fs::copy(store.path(), &copy) {
        Ok(_) => format!("Your old file is kept as {}.", copy.display()),
        Err(_) => "The old file could not be copied.".to_owned(),
    };
    let warning = format!("Preferences could not be read, so defaults are in use. {kept} {error}");
    (Settings::default(), Some(warning))
}

/// Started from the desktop, Windows opens a console just for Kiln; close it.
/// Started from a shell, the console is shared and stays.
#[cfg(windows)]
fn release_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(processes: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut processes = [0u32; 2];
    // SAFETY: the buffer outlives the call and its length is passed with it;
    // both functions are safe to call with or without a console attached.
    unsafe {
        if GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32) == 1 {
            FreeConsole();
        }
    }
}

#[cfg(not(windows))]
fn release_console() {}

async fn run_mcp(arguments: McpArgs) -> Result<()> {
    if !arguments.stdio {
        return Err(anyhow!("kiln mcp currently requires --stdio"));
    }
    let registry = make_registry(&arguments.project, &arguments.target, arguments.allow)?;
    serve_stdio(registry).await?;
    Ok(())
}

async fn run_build(arguments: BuildArgs) -> Result<()> {
    let allow = if arguments.upload {
        vec!["upload".to_string()]
    } else {
        Vec::new()
    };
    let registry = make_registry(&arguments.project, &TargetArgs::default(), allow)?;
    let mut compile_arguments = Map::new();
    insert_option(&mut compile_arguments, "fqbn", arguments.fqbn);
    insert_option(&mut compile_arguments, "environment", arguments.environment);
    insert_option(&mut compile_arguments, "port", arguments.port);
    insert_option(&mut compile_arguments, "sha256", arguments.sha256);
    insert_option(&mut compile_arguments, "usb_id", arguments.usb_id);
    compile_arguments.insert("verbose".into(), json!(arguments.verbose));
    compile_arguments.insert("clean".into(), json!(arguments.clean));
    let tool = if arguments.upload {
        compile_arguments.insert("verify".into(), json!(arguments.verify));
        "upload"
    } else {
        "compile"
    };
    let report = registry
        .call(tool, Value::Object(compile_arguments))
        .await?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    ensure_success(
        &report,
        if arguments.upload {
            "Build and upload"
        } else {
            "Compilation"
        },
    )
}

fn ensure_success(result: &Value, action: &str) -> Result<()> {
    if result.get("success").and_then(Value::as_bool) != Some(true) {
        return Err(anyhow!("{action} failed. Check the tool output above."));
    }
    Ok(())
}

async fn run_query(arguments: ProjectArgs, tool: &str) -> Result<()> {
    let registry = make_registry(&arguments.project, &TargetArgs::default(), Vec::new())?;
    let result = registry.call(tool, json!({})).await?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

async fn run_call(arguments: CallArgs) -> Result<()> {
    let Some(tool) = arguments.tool else {
        for tool in kiln_mcp::tool_definitions() {
            println!("{:<16} {}", tool.name, tool.description);
        }
        return Ok(());
    };
    let values: Value = serde_json::from_str(&arguments.arguments)
        .context("the arguments must be a JSON object, for example '{\"path\": \"Blink.ino\"}'")?;
    let registry = make_registry(&arguments.project, &arguments.target, arguments.allow)?;
    let result = registry.call(&tool, values).await?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    if result.get("success").is_some() {
        ensure_success(&result, &tool)?;
    }
    Ok(())
}

fn list_ports(_: PortsArgs) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&kiln_mcp::port_list()?)?);
    Ok(())
}

fn make_registry(project: &Path, target: &TargetArgs, allow: Vec<String>) -> Result<ToolRegistry> {
    let settings_store = SettingsStore::platform_default()?;
    let settings = settings_store.load()?;
    let project = Project::open(project)
        .with_context(|| format!("Could not open the project folder {}", project.display()))?;
    let chosen = match (project.kind(), &target.fqbn, &target.environment) {
        (_, None, None) => None,
        (ProjectKind::Arduino, Some(board), _) => Some(Target::arduino(board, board)),
        (ProjectKind::PlatformIo, _, Some(name)) => Some(Target::platformio(name)),
        (ProjectKind::Arduino, ..) => return Err(anyhow!("Choose an Arduino board with --fqbn.")),
        (ProjectKind::PlatformIo, ..) => {
            return Err(anyhow!(
                "Choose a PlatformIO environment with --environment."
            ))
        }
        (ProjectKind::MicroPython, ..) => {
            return Err(anyhow!("A MicroPython project has no board to choose."))
        }
    };
    let events = EventBus::default();
    let jobs = JobManager::new(events);
    let arbiter = PortArbiter::new(SerialService::default());
    let policy = ApprovalPolicy::with_allowed(allow);
    let registry = ToolRegistry::new(project, &settings, jobs, arbiter, policy);
    if let Some(chosen) = chosen {
        registry.set_defaults(chosen, None)?;
    }
    Ok(registry)
}

fn insert_option(arguments: &mut Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(value) = value {
        arguments.insert(key.to_string(), json!(value));
    }
}

#[test]
fn damaged_preferences_are_kept_and_replaced_by_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(directory.path().join("settings.toml"));
    assert!(load_settings(&store).1.is_none());
    std::fs::write(store.path(), "board = [").unwrap();
    let (settings, warning) = load_settings(&store);
    assert_eq!(settings.board, Settings::default().board);
    assert!(warning.unwrap().contains("settings.invalid.toml"));
    let kept = directory.path().join("settings.invalid.toml");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "board = [");
}

#[test]
fn failed_commands_propagate_to_exit_status() {
    assert!(ensure_success(&json!({"success":false}), "Compilation").is_err());
    assert!(ensure_success(&json!({}), "Upload").is_err());
    assert!(ensure_success(&json!({"success":true}), "Compilation").is_ok());
}

#[test]
fn reviewed_upload_flags_require_explicit_upload() {
    for flag in ["--sha256", "--usb-id"] {
        assert!(Cli::try_parse_from(["kiln", "build", "--project", ".", flag, "example"]).is_err());
    }
    assert!(Cli::try_parse_from([
        "kiln",
        "build",
        "--project",
        ".",
        "--upload",
        "--port",
        "test",
        "--usb-id",
        "sample",
        "--sha256",
        "example"
    ])
    .is_ok());
    assert!(Cli::try_parse_from([
        "kiln",
        "build",
        "--project",
        ".",
        "--upload",
        "--verify",
        "--sha256",
        "example"
    ])
    .is_err());
}

#[test]
fn an_error_says_everything_once() {
    let inner = std::io::Error::other("The folder does not exist.");
    let error = anyhow::Error::new(inner).context("Could not open the project folder x");
    assert_eq!(
        plain_chain(&error),
        "Could not open the project folder x: The folder does not exist."
    );
    let same = anyhow!("The port is busy.").context("Upload failed. The port is busy.");
    assert_eq!(plain_chain(&same), "Upload failed. The port is busy.");
}

#[test]
fn every_report_takes_a_board_and_ports_needs_no_project() {
    for command in ["doctor", "pins", "memory", "explain", "call", "mcp"] {
        let line = [
            "kiln",
            command,
            "--project",
            ".",
            "--fqbn",
            "arduino:avr:uno",
        ];
        assert!(Cli::try_parse_from(line).is_ok(), "{command}");
    }
    assert!(Cli::try_parse_from(["kiln", "ports"]).is_ok());
    assert!(Cli::try_parse_from(["kiln", "ports", "--project", "."]).is_ok());
}
