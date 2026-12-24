use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use kiln_agent::{default_config_path, AgentConfig, AgentMode, AgentRun, AgentService, Progress};
use kiln_build::{BuildRequest, BuildResult, Diagnostic, Target};
use kiln_core::{EventBus, JobKind, JobManager, LineEnding, Settings, SettingsStore};
use kiln_mcp::{ApprovalPolicy, ToolRegistry};
use kiln_project::{EditorService, Project, ProjectKind};
use kiln_serial::{
    available_ports, parse_plot_line, PlotBuffer, PortArbiter, SerialPortInfo, SerialService,
};
use tokio::{
    runtime::Handle,
    sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender},
};

use crate::debugger::Step;
use crate::toast::TargetEvent;
use crate::{
    icons::Icon,
    theme::{
        apply_theme, install_fonts, palette, ASSISTANT_WIDTH, COMPACT_BREAKPOINT, DOCK_HEIGHT,
        RAIL_WIDTH, SIDEBAR_WIDTH, SPACE_MD, STATUS_HEIGHT, TITLEBAR_HEIGHT,
    },
};

const PORT_SCAN_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) enum AppMessage {
    Operation(
        &'static str,
        serde_json::Value,
        Result<serde_json::Value, String>,
    ),
    Package(Result<String, String>),
    Drivers(Vec<crate::first_upload::Driver>),
    Build {
        firmware: Box<crate::firmware::Image>,
        upload: bool,
        resume_failed: bool,
        result: Result<BuildResult, String>,
    },
    Files(u64, Result<Vec<PathBuf>, String>),
    Ports(Result<Vec<SerialPortInfo>, String>),
    Boards(u64, Result<Vec<Target>, String>),
    AgentStep(u64, Progress),
    Agent(u64, Box<Result<AgentRun, String>>),
    Keys(crate::providers::KeysChecked),
    /// The model IDs a provider offers, by provider id.
    Models(String, Result<Vec<String>, String>),
    Git(u64, crate::source_control::GitNews),
    Debug(u64, crate::debugger::DebugNews),
    Language(u64, crate::language::LanguageNews),
    Plugin(crate::plugins::Answer),
    PluginCatalog(crate::plugins::CatalogEvent),
    Updates(crate::updates::Updates),
    Clangd(crate::clangd_setup::State),
    Examples(Result<Vec<kiln_build::Example>, String>),
    Insight(u64, crate::insight::Found),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Activity {
    Explorer,
    Search,
    Outline,
    Git,
    Debug,
    Boards,
    Pins,
    Utilities,
}

impl Activity {
    pub(crate) const ALL: [Self; 8] = [
        Self::Explorer,
        Self::Search,
        Self::Git,
        Self::Debug,
        Self::Outline,
        Self::Boards,
        Self::Pins,
        Self::Utilities,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Explorer => "Explorer",
            Self::Search => "Search",
            Self::Outline => "Outline",
            Self::Git => "Source control",
            Self::Debug => "Debug",
            Self::Boards => "Boards",
            Self::Pins => "Pins",
            Self::Utilities => "Tools",
        }
    }

    pub(crate) fn icon(self) -> Icon {
        match self {
            Self::Explorer => Icon::Explorer,
            Self::Search => Icon::Search,
            Self::Outline => Icon::Outline,
            Self::Git => Icon::Branch,
            Self::Debug => Icon::Debug,
            Self::Boards => Icon::Boards,
            Self::Pins => Icon::Pins,
            Self::Utilities => Icon::Utilities,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConsoleTab {
    Output,
    Problems,
    Serial,
    Plotter,
    Memory,
    Terminal,
    Tests,
    History,
}

/// A change to a file on disk that waits for an answer in a dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FileAction {
    Rename(PathBuf),
    Delete(PathBuf),
}

pub(crate) enum Transition {
    Exit,
    /// Something is still running. It can be stopped first.
    Stop,
    Switch(Project),
}

pub struct KilnApp {
    pub(crate) studio: crate::studio::Studio,
    pub(crate) builds: crate::firmware::Builds,
    pub(crate) bench: crate::bench::Bench,
    pub(crate) second: crate::second::Second,
    pub(crate) history: Vec<crate::history::Entry>,
    pub(crate) packages: crate::packages::Packages,
    pub(crate) transition: Option<Transition>,
    /// Kiln closes as soon as nothing runs any more.
    pub(crate) stopping: bool,
    pub(crate) exiting: bool,
    pub(crate) tree: Vec<crate::views::TreeRow>,
    pub(crate) collapsed: HashSet<PathBuf>,
    pub(crate) files: Vec<PathBuf>,
    /// Where the configured toolchains resolve to, checked once rather than on
    /// every frame.
    pub(crate) tools: Vec<(&'static str, PathBuf, Option<PathBuf>)>,
    window_size: Option<[f32; 2]>,
    window_maximized: bool,
    file_request: u64,
    board_request: u64,
    ports_loading: bool,
    next_port_scan: Instant,
    pub(crate) files_loading: bool,
    pub(crate) handle: Handle,
    pub(crate) settings: Settings,
    pub(crate) settings_store: SettingsStore,
    pub(crate) jobs: JobManager,
    events: tokio::sync::broadcast::Receiver<kiln_core::Event>,
    pub(crate) active_build: Option<u64>,
    pub(crate) build_started: Option<Instant>,
    pub(crate) arbiter: PortArbiter,
    pub(crate) project: Option<Project>,
    pub(crate) registry: Option<Arc<ToolRegistry>>,
    pub(crate) agent: Option<AgentService>,
    pub(crate) agent_config: AgentConfig,
    pub(crate) agent_config_path: PathBuf,
    pub(crate) agent_config_error: Option<String>,
    pub(crate) editors: Arc<Mutex<EditorService>>,
    pub(crate) message_tx: UnboundedSender<AppMessage>,
    pub(crate) message_rx: UnboundedReceiver<AppMessage>,
    pub(crate) activity: Activity,
    pub(crate) sidebar_open: bool,
    pub(crate) console_open: bool,
    pub(crate) console_tab: ConsoleTab,
    pub(crate) assistant_open: bool,
    pub(crate) compact_layout: bool,
    /// Set while the window is too narrow for the sidebar and the assistant
    /// side by side, so a panel asked for can give the other way.
    panels_crowded: bool,
    pub(crate) command_palette_open: bool,
    pub(crate) command_query: String,
    pub(crate) quick_open: bool,
    pub(crate) command_index: usize,
    pub(crate) file_filter: String,
    pub(crate) active_file: Option<PathBuf>,
    /// The active document with `\n` line endings; `editor_endings` tells how
    /// the file itself ends them.
    pub(crate) editor_text: String,
    pub(crate) editor_endings: kiln_project::Endings,
    /// A caret position to apply before the editor is next drawn.
    pub(crate) pending_caret: Option<usize>,
    pub(crate) highlight: crate::code_view::CodeView,
    /// Selections beside the main one, which the text field keeps.
    pub(crate) carets: Vec<crate::cursors::Range>,
    pub(crate) find: crate::editor::Find,
    pub(crate) status: String,
    pub(crate) toasts: crate::toast::Toasts,
    pub(crate) error: Option<String>,
    pub(crate) busy: bool,
    pub(crate) build_output: String,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) last_build: Option<BuildResult>,
    pub(crate) boards: Vec<Target>,
    pub(crate) boards_loading: bool,
    pub(crate) board_filter: String,
    pub(crate) board_chip: Option<&'static str>,
    pub(crate) selected_board: String,
    pub(crate) selected_environment: String,
    pub(crate) ports: Vec<SerialPortInfo>,
    pub(crate) selected_port: String,
    pub(crate) baud_rate: u32,
    pub(crate) line_ending: LineEnding,
    pub(crate) serial: crate::monitor::Monitor,
    /// When to try the port again after the board went away.
    pub(crate) reconnect: Option<Instant>,
    pub(crate) first_upload: crate::first_upload::FirstUpload,
    pub(crate) serial_input: String,
    pub(crate) serial_history: Vec<String>,
    pub(crate) serial_history_index: Option<usize>,
    /// Bytes received per frame over the last few frames, for the status strip.
    pub(crate) serial_activity: Vec<u8>,
    pub(crate) plot: PlotBuffer,
    pub(crate) plot_paused: bool,
    /// The integrated shell, started the first time the terminal tab is shown.
    pub(crate) terminal: Option<kiln_terminal::Terminal>,
    pub(crate) terminal_grid: (u16, u16),
    pub(crate) terminal_scroll: usize,
    pub(crate) terminal_selection: Option<crate::terminal::Selection>,
    pub(crate) terminal_focused: bool,
    pub(crate) terminal_error: Option<String>,
    /// Set when the terminal is opened so the first keystroke reaches the shell.
    pub(crate) terminal_focus_pending: bool,
    /// Which completion row is highlighted, and whether the popup is open.
    pub(crate) completion: crate::completion::Popup,
    pub(crate) agent_mode: AgentMode,
    pub(crate) agent_provider: String,
    /// The model IDs providers list, fetched in the background.
    pub(crate) models: crate::assistant::Models,
    pub(crate) agent_prompt: String,
    pub(crate) assistant: crate::assistant::Assistant,
    pub(crate) providers: crate::providers::Providers,
    pub(crate) git: crate::source_control::SourceControl,
    pub(crate) debug: crate::debugger::Debugger,
    pub(crate) language: crate::language::LanguageServer,
    pub(crate) plugins: crate::plugins::Plugins,
    pub(crate) board_reference: crate::board_reference::BoardsReference,
    pub(crate) updates: crate::updates::Updates,
    pub(crate) clangd: crate::clangd_setup::Clangd,
    pub(crate) sessions: crate::session::Sessions,
    pub(crate) examples: crate::examples::Examples,
    /// A long build ended and nobody was told yet.
    attention: bool,
    pub(crate) agent_busy: bool,
    pub(crate) confirm_agent: bool,
    pub(crate) agent_writing: bool,
    pub(crate) show_new_project: bool,
    pub(crate) show_new_file_dialog: bool,
    pub(crate) show_settings: bool,
    pub(crate) show_shortcuts: bool,
    pub(crate) settings_backup: Option<Settings>,
    pub(crate) settings_page: crate::dialogs::SettingsPage,
    pub(crate) settings_urls: String,
    /// Set when a dialog opens so its first field takes the focus.
    pub(crate) dialog_focus: bool,
    /// A failure that belongs to the open dialog rather than the workspace.
    pub(crate) dialog_error: Option<String>,
    pub(crate) insight: crate::insight::Insight,
    pub(crate) file_action: Option<FileAction>,
    pub(crate) pending_close: Option<PathBuf>,
    pub(crate) conflict: Option<crate::conflict::Conflict>,
    pub(crate) pending_jump: Option<(usize, usize)>,
    pub(crate) cursor_line: usize,
    pub(crate) cursor_column: usize,
    pub(crate) new_project_name: String,
    pub(crate) new_project_parent: String,
    pub(crate) new_file_name: String,
    pub(crate) open_path: String,
    /// How far the private copy of the bundled toolchain has got.
    pub(crate) setup: kiln_core::starter::Setup,
    /// The built-in simulator, which needs no board, probe or avr-gdb.
    pub(crate) sim: crate::simulator::Sim,
    pub(crate) instruments: crate::panels::Instruments,
    pub(crate) utility_vin: f64,
    pub(crate) utility_r1: f64,
    pub(crate) utility_r2: f64,
    pub(crate) led_supply: f64,
    pub(crate) led_forward: f64,
    pub(crate) led_current_ma: f64,
}

impl KilnApp {
    pub fn new(
        context: &egui::Context,
        handle: Handle,
        settings_store: SettingsStore,
        settings: Settings,
        project: Option<Project>,
    ) -> Self {
        install_fonts(context, settings.code_ligatures);
        apply_theme(context, settings.theme, settings.density);
        let events = EventBus::default();
        let jobs = JobManager::new(events.clone());
        let arbiter = PortArbiter::new(SerialService::default());
        let editors = Arc::new(Mutex::new(EditorService::default()));
        let (message_tx, message_rx) = unbounded_channel();
        let agent_config_path =
            default_config_path().unwrap_or_else(|_| PathBuf::from("agents.toml"));
        let (agent_config, agent_config_error) = match AgentConfig::load(&agent_config_path) {
            Ok(config) => (config, None),
            Err(error) => (AgentConfig::default(), Some(error.to_string())),
        };
        let new_project_parent = settings
            .sketchbook
            .clone()
            .or_else(|| Some(settings.recent_projects.first()?.parent()?.to_path_buf()))
            .or_else(kiln_core::default_sketchbook)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let selected_port = settings.port.clone().unwrap_or_default();
        let selected_board = settings.board.clone();
        let agent_provider = settings.ai_provider.clone();
        let selected_environment = settings
            .platformio_environment
            .clone()
            .unwrap_or_else(|| "default".into());
        let mut app = Self {
            packages: Default::default(),
            handle,
            sidebar_open: settings.sidebar_open,
            console_open: settings.console_open,
            assistant_open: settings.assistant_open,
            transition: None,
            stopping: false,
            exiting: false,
            files: Vec::new(),
            tree: Vec::new(),
            collapsed: HashSet::new(),
            tools: find_tools(&settings),
            window_size: settings.window_size,
            window_maximized: settings.window_maximized,
            baud_rate: settings.baud_rate,
            line_ending: settings.line_ending,
            file_request: 0,
            board_request: 0,
            studio: Default::default(),
            builds: Default::default(),
            bench: Default::default(),
            second: Default::default(),
            history: vec![],
            ports_loading: false,
            next_port_scan: Instant::now() + PORT_SCAN_INTERVAL,
            files_loading: false,
            settings,
            settings_store,
            events: events.subscribe(),
            active_build: None,
            build_started: None,
            jobs,
            arbiter,
            project: None,
            registry: None,
            agent: None,
            agent_config,
            agent_config_path,
            agent_config_error,
            editors,
            message_tx,
            message_rx,
            activity: Activity::Explorer,
            console_tab: ConsoleTab::Output,
            compact_layout: false,
            panels_crowded: false,
            command_palette_open: false,
            command_query: String::new(),
            quick_open: false,
            command_index: 0,
            file_filter: String::new(),
            active_file: None,
            editor_text: String::new(),
            editor_endings: Default::default(),
            pending_caret: None,
            highlight: Default::default(),
            carets: Vec::new(),
            find: Default::default(),
            status: "Ready".into(),
            toasts: Default::default(),
            error: None,
            busy: false,
            build_output: String::new(),
            diagnostics: Vec::new(),
            last_build: None,
            boards: Vec::new(),
            boards_loading: false,
            board_filter: String::new(),
            board_chip: None,
            selected_board,
            selected_environment,
            ports: Vec::new(),
            selected_port,
            serial: Default::default(),
            reconnect: None,
            first_upload: Default::default(),
            serial_input: String::new(),
            serial_history: Vec::new(),
            serial_history_index: None,
            serial_activity: Vec::new(),
            plot: PlotBuffer::default(),
            plot_paused: false,
            terminal: None,
            terminal_grid: (100, 30),
            terminal_scroll: 0,
            terminal_selection: None,
            terminal_focused: false,
            terminal_error: None,
            terminal_focus_pending: false,
            completion: Default::default(),
            agent_mode: AgentMode::Ask,
            agent_provider,
            models: Default::default(),
            agent_prompt: String::new(),
            assistant: Default::default(),
            providers: Default::default(),
            git: Default::default(),
            debug: Default::default(),
            language: Default::default(),
            plugins: Default::default(),
            board_reference: Default::default(),
            updates: Default::default(),
            clangd: Default::default(),
            sessions: Default::default(),
            examples: Default::default(),
            attention: false,
            agent_busy: false,
            confirm_agent: false,
            agent_writing: false,
            show_new_project: false,
            show_new_file_dialog: false,
            show_settings: false,
            show_shortcuts: false,
            settings_backup: None,
            settings_page: Default::default(),
            settings_urls: String::new(),
            dialog_focus: false,
            dialog_error: None,
            insight: Default::default(),
            file_action: None,
            pending_close: None,
            conflict: None,
            pending_jump: None,
            cursor_line: 1,
            cursor_column: 1,
            new_project_name: "Blink".into(),
            new_project_parent,
            new_file_name: "notes.h".into(),
            open_path: String::new(),
            setup: kiln_core::starter::setup(),
            sim: Default::default(),
            instruments: Default::default(),
            utility_vin: 5.0,
            utility_r1: 1_000.0,
            utility_r2: 1_000.0,
            led_supply: 5.0,
            led_forward: 2.0,
            led_current_ma: 20.0,
        };
        if let Some(project) = project {
            if let Err(error) = app.open_project(project) {
                app.error = Some(error.to_string());
            }
        }
        // A kit that was copied out on an earlier run is used from the first
        // build, without waiting for a change to report itself.
        if app.setup == kiln_core::starter::Setup::Ready {
            kiln_core::starter::adopt(&mut app.settings.arduino_cli);
            app.apply_tool_settings();
        }
        app.refresh_ports();
        app.refresh_plugins();
        app.check_updates_at_start();
        app
    }

    pub(crate) fn open_project(&mut self, project: Project) -> anyhow::Result<()> {
        if self.busy || self.agent_busy || self.packages.running {
            anyhow::bail!("Wait for the running task to finish before switching projects.");
        }
        if self.has_changes() {
            self.transition = Some(Transition::Switch(project));
            return Ok(());
        }
        self.activate_project(project)
    }

    pub(crate) fn has_changes(&self) -> bool {
        self.editors.lock().map(|e| e.has_changes()).unwrap_or(true)
    }

    pub(crate) fn save_changes(&self) -> anyhow::Result<()> {
        self.editors
            .lock()
            .map_err(|_| anyhow::anyhow!("Editor unavailable"))?
            .save_all()?;
        Ok(())
    }

    pub(crate) fn activate_project(&mut self, project: Project) -> anyhow::Result<()> {
        // Whatever was not saved by now was given up.
        self.keep_session(false, true);
        let registry = Arc::new(ToolRegistry::new(
            project.clone(),
            &self.settings,
            self.jobs.clone(),
            self.arbiter.clone(),
            ApprovalPolicy::workspace_default(),
        ));
        let main_file = project.main_file()?;
        let editors = registry.editors();
        let text = {
            let mut service = editors
                .lock()
                .map_err(|_| anyhow::anyhow!("Editor unavailable"))?;
            service.open(&project, &main_file)?;
            service
                .text(&main_file)
                .ok_or_else(|| anyhow::anyhow!("Cannot read main file"))?
        };
        if self.monitoring() {
            self.arbiter.service().close(&self.selected_port);
        }
        self.reconnect = None;
        self.editors = editors;
        self.load_text(text);
        self.find = Default::default();
        self.active_file = Some(main_file);
        self.file_filter.clear();
        self.board_filter.clear();
        self.board_chip = None;
        self.files.clear();
        self.tree.clear();
        self.collapsed.clear();
        self.boards.clear();
        self.assistant = self.assistant.restarted();
        self.agent_prompt.clear();
        self.insight = self.insight.restarted();
        self.git = self.git.restarted();
        self.debug = self.debug.restarted();
        self.language = self.language.restarted();
        self.clear_serial();
        self.plot.clear();
        // A shell started in the previous project must not follow the user into
        // the new one.
        if self.terminal.is_some() {
            self.restart_terminal();
        }
        self.cursor_line = 1;
        self.cursor_column = 1;
        self.agent = Some(AgentService::new(
            self.agent_config.clone(),
            (*registry).clone(),
        ));
        self.registry = Some(registry);
        self.project = Some(project.clone());
        self.second = Default::default();
        self.builds = Default::default();
        self.studio = crate::studio::Studio::load(project.root(), self.settings_store.path());
        self.bench = Default::default();
        let (history, damaged) = crate::history::read_or_restart(project.root());
        self.history = history;
        if project.kind() == ProjectKind::Arduino {
            if let Some(board) = kiln_build::arduino::locked_board(project.root()) {
                self.selected_board = board;
            }
        }
        let root = project.root().to_path_buf();
        self.settings
            .recent_projects
            .retain(|recent| recent != &root);
        self.settings.recent_projects.insert(0, root);
        self.settings.recent_projects.truncate(8);
        if let Err(error) = self.settings_store.save(&self.settings) {
            tracing::warn!(%error, "could not persist recent projects");
        }
        self.activity = Activity::Explorer;
        self.refresh_files();
        self.pending_jump = None;
        if project.kind() == ProjectKind::PlatformIo {
            if let Ok(contents) = std::fs::read_to_string(project.root().join("platformio.ini")) {
                let environments = kiln_build::parse_environments(&contents);
                let preferred = self
                    .settings
                    .platformio_environment
                    .as_ref()
                    .filter(|environment| environments.contains(environment));
                if let Some(environment) = preferred.or_else(|| environments.first()) {
                    self.selected_environment = environment.clone();
                }
            }
        }
        self.status = if damaged {
            "The build history was damaged, so a new one was started".into()
        } else {
            format!("Opened {}", project.name())
        };
        self.error = None;
        self.build_output.clear();
        self.diagnostics.clear();
        self.last_build = None;
        self.refresh_boards();
        // Last, because it may have something to say.
        self.restore_session();
        self.restore_profile();
        self.match_device();
        Ok(())
    }

    pub(crate) fn select_file(&mut self, path: PathBuf) -> anyhow::Result<()> {
        self.studio.open = false;
        let project = self
            .project
            .clone()
            .ok_or_else(|| anyhow::anyhow!("open a project first"))?;
        let path = path
            .strip_prefix(project.root())
            .unwrap_or(&path)
            .to_path_buf();
        let mut editors = self
            .editors
            .lock()
            .map_err(|_| anyhow::anyhow!("editor registry is unavailable"))?;
        editors.open(&project, &path)?;
        self.git.comparison = None;
        if self.active_file.as_ref() == Some(&path) {
            return Ok(());
        }
        let text = editors.text(&path).unwrap_or_default();
        let legacy = editors.is_legacy(&path);
        drop(editors);
        if legacy {
            self.status = format!(
                "{} uses an older text format. Saving a change makes it UTF-8.",
                crate::views::slashed(&path)
            );
        }
        self.load_text(text);
        self.find.reset_match();
        self.carets.clear();
        self.completion.close();
        self.cursor_line = 1;
        self.cursor_column = 1;
        self.active_file = Some(path);
        Ok(())
    }

    /// Show a document in the editor, which works in `\n` line endings.
    fn load_text(&mut self, text: String) {
        self.editor_endings = kiln_project::Endings::of(&text);
        self.editor_text = if self.editor_endings != kiln_project::Endings::Lf {
            text.replace("\r\n", "\n")
        } else {
            text
        };
    }

    /// Hand the edited text to the document, in the file's own line endings.
    pub(crate) fn commit_editor_text(&mut self) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        let text = self.editor_text.clone();
        let result = match self.editors.lock() {
            Ok(mut editors) => editors
                .apply_editor_text(&path, text, kiln_project::EditOrigin::User)
                .map_err(|error| error.to_string()),
            Err(_) => Err("The editor is unavailable.".into()),
        };
        if let Err(error) = result {
            self.error = Some(error);
        }
        self.insight.touch();
    }

    /// Re-read the active document after something other than typing changed
    /// it, leaving the caret where the change ends.
    pub(crate) fn sync_active_editor(&mut self) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        let text = match self.editors.lock() {
            Ok(editors) => editors.text(&path),
            Err(_) => None,
        };
        if let Some(text) = text {
            let before = std::mem::take(&mut self.editor_text);
            self.load_text(text);
            self.follow_edit(&before);
            self.insight.touch();
            self.pending_caret = crate::editor::end_of_change(&before, &self.editor_text);
        }
    }

    pub(crate) fn refresh_ports(&mut self) {
        self.next_port_scan = Instant::now() + PORT_SCAN_INTERVAL;
        if self.ports_loading {
            return;
        }
        self.ports_loading = true;
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let _ = sender.send(AppMessage::Ports(
                available_ports().map_err(|e| e.to_string()),
            ));
        });
    }

    fn poll_ports(&mut self, context: &egui::Context) {
        if self.project.is_none() {
            return;
        }
        if Instant::now() >= self.next_port_scan {
            self.refresh_ports();
        }
        let until_next = self
            .next_port_scan
            .saturating_duration_since(Instant::now());
        context.request_repaint_after(until_next);
    }

    pub(crate) fn refresh_files(&mut self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        self.file_request += 1;
        self.files_loading = true;
        let id = self.file_request;
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let _ = sender.send(AppMessage::Files(
                id,
                project.files().map_err(|e| e.to_string()),
            ));
        });
    }

    pub(crate) fn refresh_boards(&mut self) {
        let Some(registry) = self.registry.clone() else {
            return;
        };
        let Some(project) = self.project.clone() else {
            return;
        };
        let Some(backend) = registry.backends().for_project(&project) else {
            return;
        };
        self.board_request += 1;
        let id = self.board_request;
        self.boards_loading = true;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let result = backend
                .targets(project.root())
                .await
                .map_err(|error| error.to_string());
            let _ = sender.send(AppMessage::Boards(id, result));
        });
    }

    /// The board or environment the next build is for.
    pub(crate) fn current_target(&self) -> Result<Target, String> {
        let kind = self
            .project
            .as_ref()
            .map(Project::kind)
            .ok_or("Open a sketch or PlatformIO project first.")?;
        match kind {
            ProjectKind::MicroPython => Ok(Target::micropython()),
            ProjectKind::Arduino if self.selected_board.trim().is_empty() => {
                Err("Choose a board first.".into())
            }
            ProjectKind::Arduino => Ok(Target::arduino(
                self.selected_board.trim(),
                self.selected_board.trim(),
            )),
            ProjectKind::PlatformIo if self.selected_environment.trim().is_empty() => {
                Err("Choose a PlatformIO environment first.".into())
            }
            ProjectKind::PlatformIo => Ok(Target::platformio(self.selected_environment.trim())),
        }
    }

    /// Point the tools at the board and port shown in the header.
    pub(crate) fn sync_target(&self) {
        let (Some(registry), Ok(target)) = (&self.registry, self.current_target()) else {
            return;
        };
        let port = (!self.selected_port.is_empty()).then(|| self.selected_port.clone());
        let usb_id =
            (!self.studio.cfg.selected.is_empty()).then(|| self.studio.cfg.selected.clone());
        if let Err(error) = registry.set_device_defaults(target, port, usb_id) {
            tracing::warn!(%error, "could not update the target of the tools");
        }
    }

    /// Put a finished build on screen, whoever started it.
    /// Answer a verify from the last build, without compiling.
    fn reuse_build(
        &mut self,
        stamp: crate::stamp::Stamp,
        root: std::path::PathBuf,
        identity: String,
        profile: String,
    ) {
        let spent = stamp.seconds();
        let build = stamp.result();
        self.builds.image = crate::firmware::Image::capture(&root, identity, profile, Some(&build));
        if let Some(registry) = &self.registry {
            registry.remember_build(&build);
        }
        self.show_build(build);
        self.status = if spent > 0.0 {
            format!("Up to date · nothing changed since the {spent:.1} s build")
        } else {
            "Up to date · nothing changed".into()
        };
        self.error = None;
        self.simulate_built(true);
    }

    pub(crate) fn show_build(&mut self, build: BuildResult) {
        self.build_output = tail(&build.output, 250_000);
        self.diagnostics = build.diagnostics.clone();
        self.last_build = Some(build);
        self.insight.forget_memory();
    }

    /// Start a build and bring its output into view.
    pub(crate) fn run_build(&mut self, upload: bool) {
        if upload && self.selected_port.is_empty() && !self.busy {
            self.open_first_upload();
            return;
        }
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == ProjectKind::Arduino)
            && !self.boards_loading
            && kiln_build::catalog::core(&self.selected_board).is_some()
            && !kiln_build::catalog::installed(&self.boards, &self.selected_board)
            && kiln_build::arduino::locked_board(self.project.as_ref().unwrap().root()).is_none()
        {
            self.activity = Activity::Boards;
            self.sidebar_open = true;
            self.error = Some("Choose Install support in Boards, then verify again.".into());
            return;
        }
        self.start_build(upload, false);
        if self.active_build.is_some() {
            self.open_dock(ConsoleTab::Output);
        }
    }

    /// Compile again even though nothing appears to have changed.
    pub(crate) fn run_rebuild(&mut self) {
        self.start_build(false, true);
        if self.active_build.is_some() {
            self.open_dock(ConsoleTab::Output);
        }
    }

    pub(crate) fn start_build(&mut self, upload: bool, force: bool) {
        self.start_reviewed_build(upload, force, None);
    }

    pub(crate) fn start_reviewed_build(
        &mut self,
        upload: bool,
        force: bool,
        review: Option<String>,
    ) {
        if self.busy || self.packages.running || self.agent_busy {
            self.error = Some("Wait for the current task to finish.".into());
            return;
        }
        if let Some(reason) = self.setup_blocks_builds() {
            self.error = Some(reason);
            return;
        }
        let Some(project) = self.project.clone() else {
            self.error = Some("Open a sketch or PlatformIO project first.".into());
            return;
        };
        let Some(registry) = self.registry.clone() else {
            return;
        };
        let Some(backend) = registry.backends().for_project(&project) else {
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
        if project.kind() == ProjectKind::MicroPython && upload && review.is_none() {
            self.review_python();
            return;
        }
        if upload && self.selected_port.trim().is_empty() {
            self.error = Some("Choose the port your board is on before uploading.".into());
            return;
        }
        if upload && !self.studio.matches_port(&self.ports, &self.selected_port) {
            self.error = Some(
                "The selected port is offline or the remembered device is ambiguous. Choose a connected port and try again."
                    .into(),
            );
            self.refresh_ports();
            return;
        }
        if !self.save_first() {
            return;
        }
        self.last_build = None;
        self.diagnostics.clear();
        self.build_output.clear();
        let history_target = target.id.clone();
        let identity = history_target.clone();
        let profile = self.builds.profile.clone();
        let header = self.builds.header.take();
        let mut request = BuildRequest::new(project.root().to_path_buf(), target);
        if project.kind() == ProjectKind::Arduino {
            request.build_dir = crate::stamp::arduino_cache(
                project.root(),
                &request.target,
                &self.settings.arduino_cli,
            );
        }
        request.port = (!self.selected_port.is_empty()).then(|| self.selected_port.clone());
        request.clean = header.is_some() || force;
        request.secret_include = header.as_ref().map(|d| d.path().to_owned());
        request.verbose = self.settings.verbose_build;
        request.warnings = self.settings.warning_level.clone();
        request.jobs = self.settings.build_jobs;
        request.upload = upload;
        request.python_digest = review;
        request.verify_upload = upload && project.kind() == ProjectKind::Arduino;
        if upload {
            request.usb_id = (!self.studio.cfg.selected.is_empty())
                .then(|| self.studio.cfg.selected.clone())
                .or_else(|| {
                    self.ports
                        .iter()
                        .find(|p| p.name == self.selected_port)
                        .and_then(kiln_serial::identity::identity)
                });
        }
        // Nothing has changed since the last build of this target: say so
        // instead of compiling the same sources again.
        if !upload && !force {
            if let Some(stamp) = crate::stamp::check(project.root(), &request) {
                self.reuse_build(stamp, project.root().to_path_buf(), identity, profile);
                return;
            }
        }
        if force {
            // A rebuild is also how a change outside the project, such as a
            // library, is picked up, so the record of the last build goes.
            crate::stamp::forget(project.root());
        }
        let inputs = crate::stamp::inputs(&request);
        let stamp_target = request.target.clone();
        let stamp_root = project.root().to_path_buf();
        let job = self.jobs.start(if upload {
            JobKind::Upload
        } else {
            JobKind::Compile
        });
        let arbiter = self.arbiter.clone();
        let sender = self.message_tx.clone();
        self.active_build = Some(job.id());
        self.build_started = Some(Instant::now());
        self.busy = true;
        self.error = None;
        self.status = if upload {
            "Compiling and uploading…".into()
        } else {
            "Compiling…".into()
        };
        self.handle.spawn(async move {
            let usb_id = request.usb_id.clone();
            let paused = if upload {
                request.port.as_deref().and_then(|port| arbiter.pause(port))
            } else {
                None
            };
            let result = backend
                .build(request, job)
                .await
                .map_err(|error| error.to_string());
            let resume_failed = paused
                .is_some_and(|port| arbiter.resume_checked(&port, usb_id.as_deref()).is_err());
            if let Ok(build) = &result {
                if build.success {
                    if let Err(e) = crate::history::record(project.root(), history_target, build) {
                        tracing::warn!("History: {e}");
                    }
                    if let Err(e) = crate::stamp::write(&stamp_root, inputs, &stamp_target, build) {
                        tracing::warn!("Stamp: {e}");
                    }
                }
            }
            drop(header);
            let firmware = Box::new(crate::firmware::Image::capture(
                project.root(),
                identity,
                profile,
                result.as_ref().ok(),
            ));
            let _ = sender.send(AppMessage::Build {
                upload,
                resume_failed,
                result,
                firmware,
            });
        });
    }

    pub(crate) fn select_port(&mut self, port: String) {
        if self.selected_port == port
            && (port.is_empty() || self.studio.matches_port(&self.ports, &port))
        {
            return;
        }
        if self.busy
            || self
                .arbiter
                .service()
                .session(&self.selected_port)
                .is_some()
        {
            self.error = Some(
                "Close the serial monitor and let the build finish before changing ports.".into(),
            );
            return;
        }
        if self.second.owns(&port) {
            self.error = Some("Disconnect the second board before selecting its port.".into());
            return;
        }
        self.second.primary = None;
        self.studio.remember_port(&self.ports, &port);
        self.selected_port = port;
        self.sync_target();
        self.reconnect = None;
        self.clear_serial();
        self.plot.clear();
        self.persist_preferences();
    }

    pub(crate) fn select_target(&mut self, id: String) {
        match self.project.as_ref().map(Project::kind) {
            Some(ProjectKind::MicroPython) => return,
            Some(ProjectKind::PlatformIo) => self.selected_environment = id,
            _ => self.selected_board = id,
        }
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == ProjectKind::Arduino)
            && !kiln_build::catalog::installed(&self.boards, &self.selected_board)
        {
            self.sidebar_open = true;
            self.activity = Activity::Boards;
        }
        self.insight.touch();
        self.sync_target();
        self.persist_preferences();
    }

    pub(crate) fn clear_serial(&mut self) {
        self.serial.clear();
        self.insight.crash = None;
    }

    /// Whether the serial monitor holds the selected port.
    pub(crate) fn monitoring(&self) -> bool {
        self.arbiter
            .service()
            .session(&self.selected_port)
            .is_some()
    }

    pub(crate) fn selected_port_present(&self) -> bool {
        self.ports
            .iter()
            .any(|port| port.name == self.selected_port)
    }

    pub(crate) fn open_dock(&mut self, tab: ConsoleTab) {
        self.console_open = true;
        self.console_tab = tab;
        if tab == ConsoleTab::Terminal {
            self.ensure_terminal();
            self.terminal_focus_pending = true;
        }
        self.persist_preferences();
    }

    /// Show a dock tab, or hide the dock when that tab is already showing.
    pub(crate) fn toggle_dock(&mut self, tab: ConsoleTab) {
        if self.console_open && self.console_tab == tab {
            self.console_open = false;
            self.persist_preferences();
        } else {
            self.open_dock(tab);
        }
    }

    pub(crate) fn show_activity(&mut self, activity: Activity) {
        self.activity = activity;
        self.sidebar_open = true;
        // When both side panels do not fit next to the code, the panel that
        // was asked for stays and the other gives way.
        if self.compact_layout || (self.panels_crowded && self.assistant_open) {
            self.assistant_open = false;
        }
        self.persist_preferences();
    }

    pub(crate) fn open_command_palette(&mut self) {
        self.command_palette_open = true;
        self.command_query.clear();
        self.quick_open = false;
        self.command_index = 0;
        self.dialog_focus = true;
    }

    /// Why a build cannot start yet, or `None` when the toolchain is usable.
    /// The first run copies the bundled toolchain, which takes a moment.
    pub(crate) fn setup_blocks_builds(&self) -> Option<String> {
        match &self.setup {
            kiln_core::starter::Setup::Pending
            | kiln_core::starter::Setup::Preparing { .. } => Some(format!(
                "The bundled toolchain is still being prepared ({:.0}%). Kiln will say when it is ready.",
                self.setup.fraction() * 100.0
            )),
            kiln_core::starter::Setup::Failed(_) => Some(
                "The bundled toolchain is not ready. Retry the copy in Toolchains, or set another Arduino CLI path in Preferences."
                    .into(),
            ),
            _ => None,
        }
    }

    /// Apply changed tool paths and permissions to the open workspace.
    pub(crate) fn apply_tool_settings(&mut self) {
        self.tools = find_tools(&self.settings);
        if let Some(registry) = &self.registry {
            let registry = Arc::new(registry.with_settings(&self.settings));
            self.agent = Some(AgentService::new(
                self.agent_config.clone(),
                (*registry).clone(),
            ));
            self.registry = Some(registry);
            self.refresh_boards();
        }
        self.language = self.language.restarted();
    }

    pub(crate) fn toggle_serial(&mut self) {
        if self.busy {
            self.error = Some("Wait for the build to finish before opening the monitor.".into());
            return;
        }
        if self.debug.simulating() {
            self.error =
                Some("The monitor shows the simulated board. Stop debugging first.".into());
            return;
        }
        if self.selected_port.is_empty() {
            self.error = Some("Choose a port first.".into());
            return;
        }
        if self.reconnect.take().is_some() {
            self.status = format!("Stopped waiting for {}", self.selected_port);
            return;
        }
        if self
            .arbiter
            .service()
            .session(&self.selected_port)
            .is_some()
        {
            self.second.primary = None;
            self.arbiter.service().close(&self.selected_port);
            self.status = format!("Closed {}", self.selected_port);
            self.toasts
                .push(TargetEvent::MonitorDisconnected(self.selected_port.clone()));
            return;
        }
        if !self.studio.matches_port(&self.ports, &self.selected_port) {
            self.error = Some(
                "The selected port is offline or the remembered device is ambiguous. Choose a connected port."
                    .into(),
            );
            self.refresh_ports();
            return;
        }
        match self
            .arbiter
            .service()
            .open(self.selected_port.clone(), self.baud_rate)
        {
            Ok(_) => {
                self.status = format!("Opened {} at {} baud", self.selected_port, self.baud_rate);
                self.error = None;
                self.toasts
                    .push(TargetEvent::MonitorConnected(self.selected_port.clone()));
            }
            Err(error) => self.error = Some(format!("Could not open serial port: {error}")),
        }
    }

    pub(crate) fn send_serial(&mut self) {
        let session = self.arbiter.service().session(&self.selected_port);
        if session.is_none() && !self.debug.simulating() {
            self.error = Some("Open the serial monitor before sending data".into());
            return;
        };
        let mut bytes = self.serial_input.clone().into_bytes();
        bytes.extend_from_slice(self.line_ending.bytes());
        if bytes.is_empty() {
            return;
        }
        if !self.send_to_simulator(&bytes) {
            if let Some(Err(error)) = session.map(|session| session.write(bytes)) {
                self.error = Some(error.to_string());
                return;
            }
        }
        let sent = std::mem::take(&mut self.serial_input);
        if !sent.is_empty() && self.serial_history.last() != Some(&sent) {
            self.serial_history.push(sent);
            if self.serial_history.len() > 50 {
                self.serial_history.remove(0);
            }
        }
        self.serial_history_index = None;
    }

    pub(crate) fn reload_agent_config(&mut self) {
        match AgentConfig::load(&self.agent_config_path) {
            Ok(config) => {
                self.agent_config = config;
                self.agent_config_error = None;
                if let Some(registry) = self.registry.clone() {
                    self.agent = Some(AgentService::new(
                        self.agent_config.clone(),
                        (*registry).clone(),
                    ));
                }
                self.status = "Reloaded AI provider configuration".into();
            }
            Err(error) => self.agent_config_error = Some(error.to_string()),
        }
    }

    /// Follow the private copy of the bundled toolchain. The moment it is
    /// ready, the tool paths, the boards and the agent move onto it, so a first
    /// run that is still copying cannot leave Kiln pointed at a missing tool.
    pub(crate) fn poll_setup(&mut self) {
        let setup = kiln_core::starter::setup();
        if setup == self.setup {
            return;
        }
        let _ = std::mem::replace(&mut self.setup, setup.clone());
        match setup {
            kiln_core::starter::Setup::Ready => {
                kiln_core::starter::adopt(&mut self.settings.arduino_cli);
                self.apply_tool_settings();
                if self.status == "Ready" {
                    self.status = "Bundled toolchain ready".into();
                }
            }
            kiln_core::starter::Setup::Failed(error) => {
                self.error = Some(format!(
                    "The bundled toolchain could not be prepared. {error} Retry in Toolchains, or set another Arduino CLI path in Preferences."
                ));
            }
            _ => {}
        }
    }

    pub(crate) fn poll_messages(&mut self) {
        use tokio::sync::broadcast::error::TryRecvError;
        for _ in 0..512 {
            match self.events.try_recv() {
                Ok(kiln_core::Event::JobOutput { job_id, line, .. })
                    if Some(job_id) == self.active_build =>
                {
                    push_capped(&mut self.build_output, &format!("{line}\n"), 250_000);
                }
                Ok(kiln_core::Event::JobOutput { job_id, line, .. })
                    if Some(job_id) == self.packages.install_job =>
                {
                    if let Some(progress) = line.rsplit('\r').find(|s| !s.trim().is_empty()) {
                        self.packages.output = progress.chars().take(240).collect();
                    }
                }
                Ok(_) => {}
                Err(TryRecvError::Lagged(_)) => self.build_output.push_str("… output skipped …\n"),
                Err(_) => break,
            }
        }
        while let Ok(message) = self.message_rx.try_recv() {
            match message {
                AppMessage::Operation(name, args, result) => self.bench_done(name, args, result),
                AppMessage::Build {
                    upload,
                    resume_failed,
                    result,
                    firmware,
                } => {
                    self.builds.image = *firmware;
                    self.active_build = None;
                    let started = self.build_started.take();
                    self.attention = started.is_some_and(|at| at.elapsed().as_secs() >= 5);
                    self.busy = false;
                    let passed = result.as_ref().is_ok_and(|b| b.success);
                    let stopped = result
                        .as_ref()
                        .is_err_and(|e| *e == kiln_build::BuildError::Cancelled.to_string());
                    match result {
                        Ok(build) => {
                            let success = build.success;
                            if let Some(registry) = &self.registry {
                                registry.remember_build(&build);
                            }
                            if let Some(p) = &self.project {
                                self.history = crate::history::read(p.root()).unwrap_or_default();
                            }
                            self.show_build(build);
                            self.status = if success {
                                if upload {
                                    "Uploaded".into()
                                } else {
                                    "Compiled".into()
                                }
                            } else {
                                "Build failed".into()
                            };
                            self.error = None;
                            if success {
                                self.follow_includes();
                            } else {
                                let problems = !self.diagnostics.is_empty();
                                self.error = Some(if problems {
                                    "The build failed. See Problems for what to fix.".into()
                                } else {
                                    "The build failed. See Output for details.".into()
                                });
                                if let Some(why) = self.last_build.as_ref().and_then(|b| {
                                    kiln_insight::explain::diagnose(&b.output, b.success)
                                }) {
                                    self.error = Some(format!("{} {}", why.cause, why.fix));
                                }
                                if problems {
                                    self.open_dock(ConsoleTab::Problems);
                                }
                            }
                        }
                        Err(error) if error == kiln_build::BuildError::Cancelled.to_string() => {
                            self.status = "Build stopped".into();
                        }
                        Err(error) => {
                            // Nothing was compiled, so the tools and the
                            // simulator must not fall back on an older build.
                            if let Some(registry) = &self.registry {
                                registry.forget_build();
                            }
                            self.status = "Build did not complete".into();
                            self.error = Some(error);
                        }
                    }
                    if let Some(registry) = self.registry.as_ref().filter(|_| stopped) {
                        registry.forget_build();
                    }
                    if resume_failed {
                        self.reconnect = Some(Instant::now());
                        self.status.push_str(" · Waiting for serial reconnect");
                    }
                    if upload {
                        // Reset and bootloader launches can change or briefly remove the port.
                        self.refresh_ports();
                    }
                    if upload {
                        self.first_upload_ended(passed);
                    }
                    self.finish_matrix_step(passed, stopped);
                    self.simulate_built(passed);
                }
                AppMessage::Drivers(drivers) => self.drivers_found(drivers),
                AppMessage::Package(result) => {
                    self.packages.running = false;
                    self.packages.install_job = None;
                    self.packages.output = match result {
                        Ok(message) => {
                            kiln_core::tools::forget();
                            self.status = "Package command finished".into();
                            if self.packages.changed_installation() {
                                if let Some(project) = &self.project {
                                    crate::stamp::forget(project.root());
                                }
                                self.restart_language_server();
                                self.refresh_boards();
                            }
                            message
                        }
                        Err(error) => {
                            self.status = "Package command failed".into();
                            self.packages.failed = true;
                            error
                        }
                    };
                }
                AppMessage::Ports(result) => {
                    self.ports_loading = false;
                    match result {
                        Ok(ports) => {
                            if self
                                .error
                                .as_deref()
                                .is_some_and(|error| error.starts_with("Port discovery failed."))
                            {
                                self.error = None;
                            }
                            let target_was_present =
                                self.studio.target_present(&self.ports, &self.selected_port);
                            let was_present = self.selected_port_present();
                            self.ports = ports;
                            let selected_missing =
                                !self.selected_port.is_empty() && !self.selected_port_present();
                            if selected_missing && self.monitoring() {
                                self.serial_disconnected();
                            } else if selected_missing && was_present {
                                self.status =
                                    format!("Device unavailable on {}", self.selected_port);
                            }
                            if let Some(port) = self.second.disconnect_missing(&self.ports) {
                                self.status = format!("Second board on {port} disconnected");
                                self.toasts.push(TargetEvent::SecondBoardDisconnected(port));
                            }
                            self.match_device();
                            let target_now_present =
                                self.studio.target_present(&self.ports, &self.selected_port);
                            if self.reconnect.is_none() {
                                if target_was_present && !target_now_present {
                                    self.toasts.push(TargetEvent::DeviceDisconnected(
                                        self.selected_port.clone(),
                                    ));
                                } else if !target_was_present && target_now_present {
                                    self.status = format!("{} is back online", self.selected_port);
                                    self.toasts.push(TargetEvent::DeviceConnected(
                                        self.selected_port.clone(),
                                    ));
                                }
                            }
                        }
                        Err(e) => {
                            self.error = Some(format!(
                                "Port discovery failed. Kiln will retry automatically. {e}"
                            ))
                        }
                    }
                }
                AppMessage::Files(id, result) => {
                    if id != self.file_request {
                        continue;
                    }
                    self.files_loading = false;
                    match result {
                        Ok(files) => {
                            self.tree = crate::views::tree_rows(&files);
                            self.insight.touch();
                            self.files = files;
                        }
                        Err(e) => {
                            self.error =
                                Some(format!("Cannot list project files. Refresh to retry. {e}"))
                        }
                    }
                }
                AppMessage::Boards(id, result) => {
                    if id != self.board_request {
                        continue;
                    }
                    self.boards_loading = false;
                    match result {
                        Ok(boards) => {
                            self.boards = boards;
                            self.invalidate_board_options();
                        }
                        Err(error) => self.error = Some(format!("Could not load boards: {error}")),
                    }
                }
                AppMessage::AgentStep(id, event) => self.agent_step(id, event),
                AppMessage::Agent(id, result) => self.agent_finished(id, *result),
                AppMessage::Keys(checked) => self.keys_checked(checked),
                AppMessage::Models(provider, models) => self.models_found(&provider, models),
                AppMessage::Git(epoch, news) => self.git_news(epoch, news),
                AppMessage::Debug(epoch, news) => self.debug_news(epoch, news),
                AppMessage::Language(epoch, news) => self.language_news(epoch, news),
                AppMessage::Plugin(answer) => self.plugin_answered(answer),
                AppMessage::PluginCatalog(event) => self.plugin_catalog_event(event),
                AppMessage::Updates(state) => self.updates_news(state),
                AppMessage::Clangd(state) => self.clangd_news(state),
                AppMessage::Examples(found) => self.examples_found(found),
                AppMessage::Insight(epoch, found) => self.accept_insight(epoch, found),
            }
        }
    }

    fn serial_disconnected(&mut self) {
        self.arbiter.service().close(&self.selected_port);
        self.status = format!("{} disconnected", self.selected_port);
        self.reconnect = Some(Instant::now());
        self.serial_activity.clear();
        self.toasts
            .push(TargetEvent::DeviceDisconnected(self.selected_port.clone()));
    }

    fn poll_serial(&mut self) {
        let Some(session) = self.arbiter.service().session(&self.selected_port) else {
            self.serial_activity.clear();
            self.retry_serial();
            return;
        };
        let mut received = 0usize;
        for _ in 0..128 {
            let Some(event) = session.try_recv() else {
                break;
            };
            match event {
                kiln_serial::service::SerialEvent::Data(bytes) => {
                    received += bytes.len();
                    crate::second::log(&mut self.second.primary, &bytes, &mut self.error);
                    self.studio.lab.ingest(&bytes);
                    self.consume_serial(&bytes);
                }
                kiln_serial::service::SerialEvent::Error(error) => {
                    self.error = Some(format!("Serial error: {error}"));
                }
                kiln_serial::service::SerialEvent::Closed => {
                    self.serial_disconnected();
                    break;
                }
            }
        }
        self.serial_activity.push(received.min(255) as u8);
        if self.serial_activity.len() > 32 {
            self.serial_activity.remove(0);
        }
    }

    /// Boards with native USB drop off the bus on every reset. Pick the port up
    /// again when it returns, unless something else needs it.
    fn retry_serial(&mut self) {
        let due = |at: &Instant| at.elapsed() >= Duration::from_secs(1);
        if self.busy || self.agent_busy || !self.reconnect.as_ref().is_some_and(due) {
            return;
        }
        if self.ports_loading {
            return;
        }
        if !self.studio.matches_port(&self.ports, &self.selected_port) {
            self.refresh_ports();
            self.reconnect = Some(Instant::now());
            return;
        }
        let service = self.arbiter.service();
        if service
            .open(self.selected_port.clone(), self.baud_rate)
            .is_ok()
        {
            self.reconnect = None;
            self.error = None;
            self.status = format!("Reconnected to {}", self.selected_port);
            self.toasts
                .push(TargetEvent::DeviceReconnected(self.selected_port.clone()));
        } else {
            self.reconnect = Some(Instant::now());
        }
    }

    pub(crate) fn consume_serial(&mut self, bytes: &[u8]) {
        for line in self.serial.push(bytes) {
            if kiln_insight::crash::begins(&line) {
                self.insight.crash_began();
            }
            if !self.plot_paused {
                if let Some(frame) = parse_plot_line(&line) {
                    self.plot.push(frame);
                }
            }
        }
    }

    pub(crate) fn request_close(&mut self, path: PathBuf) {
        let dirty = self
            .editors
            .lock()
            .map(|editors| editors.is_dirty(&path))
            .unwrap_or(false);
        if dirty {
            self.pending_close = Some(path);
        } else {
            self.close_file(&path);
        }
    }

    pub(crate) fn open_paths(&self) -> Vec<PathBuf> {
        self.editors
            .lock()
            .map(|editors| editors.open_paths())
            .unwrap_or_default()
    }

    /// Move to the next or previous open file, wrapping around.
    pub(crate) fn cycle_files(&mut self, backwards: bool) {
        let paths = self.open_paths();
        let Some(current) = paths
            .iter()
            .position(|path| Some(path) == self.active_file.as_ref())
        else {
            return;
        };
        let step = if backwards { paths.len() - 1 } else { 1 };
        let next = paths[(current + step) % paths.len()].clone();
        if let Err(error) = self.select_file(next) {
            self.error = Some(error.to_string());
        }
    }

    pub(crate) fn close_file(&mut self, path: &Path) {
        let paths = self.open_paths();
        if let Ok(mut editors) = self.editors.lock() {
            editors.close(path);
        }
        if self.active_file.as_deref() == Some(path) {
            // Continue with the neighbour that takes the closed tab's place.
            let index = paths.iter().position(|open| open == path).unwrap_or(0);
            let next = paths
                .get(index + 1)
                .or_else(|| index.checked_sub(1).and_then(|left| paths.get(left)))
                .cloned();
            self.active_file = None;
            self.editor_text.clear();
            if let Some(next) = next {
                if let Err(error) = self.select_file(next) {
                    self.error = Some(error.to_string());
                }
            }
        }
        self.pending_close = None;
    }

    pub(crate) fn persist_preferences(&mut self) {
        self.settings.sidebar_open = self.sidebar_open;
        self.settings.console_open = self.console_open;
        self.settings.assistant_open = self.assistant_open;
        self.settings.ai_provider.clone_from(&self.agent_provider);
        self.settings.baud_rate = self.baud_rate;
        self.settings.line_ending = self.line_ending;
        self.settings.window_size = self.window_size;
        self.settings.window_maximized = self.window_maximized;
        self.settings.board = self.selected_board.clone();
        self.settings.port = (!self.selected_port.is_empty()).then(|| self.selected_port.clone());
        self.settings.platformio_environment =
            (self.selected_environment != "default").then(|| self.selected_environment.clone());
        if let Err(error) = self.settings_store.save(&self.settings) {
            tracing::warn!(%error, "could not persist workspace preferences");
        }
    }

    /// Whether a board is being written. Stopping then can leave it without a
    /// working program. Work without a job of its own counts too, because
    /// nothing can stop it.
    pub(crate) fn writing_board(&self) -> bool {
        let running: Vec<_> = self
            .jobs
            .snapshots()
            .into_iter()
            .filter(|job| job.status == kiln_core::JobStatus::Running)
            .collect();
        (self.busy && running.is_empty()) || running.iter().any(|job| job.kind == JobKind::Upload)
    }

    /// Ask everything that runs to stop, then close.
    pub(crate) fn stop_and_close(&mut self) {
        for job in self.jobs.snapshots() {
            if job.status == kiln_core::JobStatus::Running {
                let _ = self.jobs.cancel(job.id);
            }
        }
        if self.agent_busy {
            self.stop_agent();
        }
        self.stopping = true;
        self.status = "Stopping, then closing…".into();
    }

    fn modal_open(&self) -> bool {
        self.confirm_agent
            || self.providers.open
            || self.examples.open
            || self.plugins.showing()
            || self.board_reference.open
            || self.git.discarding.is_some()
            || self.packages.open
            || self.show_settings
            || self.show_shortcuts
            || self.show_new_project
            || self.show_new_file_dialog
            || self.pending_close.is_some()
            || self.conflict.is_some()
            || self.file_action.is_some()
            || self.insight.show_checks
            || self.first_upload.open
            || self.command_palette_open
            || self.transition.is_some()
    }

    pub(crate) fn handle_shortcuts(&mut self, context: &egui::Context) {
        use egui::{Key, Modifiers};
        if self.modal_open() || egui::Popup::is_any_open(context) {
            return;
        }

        // `consume_key` ignores extra Shift, so chords with Shift come first.
        let pressed = |modifiers, key| context.input_mut(|i| i.consume_key(modifiers, key));
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        if pressed(shift, Key::P) || (!self.terminal_focused && pressed(Modifiers::COMMAND, Key::K))
        {
            self.open_command_palette();
            return;
        }
        if self.project.is_some() && !self.agent_writing {
            if pressed(shift, Key::M) {
                self.toggle_dock(ConsoleTab::Serial);
            }
            if pressed(shift, Key::L) {
                self.toggle_dock(ConsoleTab::Plotter);
            }
            if pressed(shift, Key::A) {
                self.assistant_open = !self.assistant_open;
                self.persist_preferences();
            }
            if pressed(shift, Key::F) {
                self.open_search();
            }
            if pressed(shift, Key::O) {
                self.open_outline();
            }
            if !self.terminal_focused {
                if pressed(Modifiers::COMMAND, Key::P) {
                    self.open_command_palette();
                    self.quick_open = true;
                    return;
                }
                if pressed(Modifiers::SHIFT, Key::F5) {
                    self.stop_debugging();
                }
                if pressed(Modifiers::NONE, Key::F5) {
                    self.debug_continue();
                }
                if pressed(Modifiers::NONE, Key::F6) {
                    self.debug_pause();
                }
                if pressed(Modifiers::NONE, Key::F9) {
                    self.toggle_breakpoint(self.cursor_line);
                }
                if pressed(Modifiers::NONE, Key::F10) {
                    self.debug_step(Step::Over);
                }
                if pressed(Modifiers::SHIFT, Key::F11) {
                    self.debug_step(Step::Out);
                }
                if pressed(Modifiers::NONE, Key::F11) {
                    self.debug_step(Step::Into);
                }
                if pressed(Modifiers::ALT | Modifiers::SHIFT, Key::F) {
                    self.format_file();
                }
                if pressed(Modifiers::SHIFT, Key::F12) {
                    self.find_references();
                }
                if pressed(Modifiers::NONE, Key::F12) {
                    self.go_to_definition();
                }
                if self.active_file.is_some() && pressed(Modifiers::COMMAND, Key::F) {
                    self.find.open();
                }
                if pressed(shift, Key::S) {
                    self.save_all();
                }
                if pressed(Modifiers::COMMAND, Key::S) {
                    self.save_active();
                }
                if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::R) {
                    self.run_rebuild();
                } else if pressed(Modifiers::COMMAND, Key::R) {
                    self.run_build(false);
                }
                if pressed(Modifiers::COMMAND, Key::U) {
                    self.run_build(true);
                }
                if pressed(Modifiers::COMMAND, Key::B) {
                    self.sidebar_open = !self.sidebar_open;
                    self.persist_preferences();
                }
                if pressed(Modifiers::COMMAND, Key::J) {
                    self.console_open = !self.console_open;
                    self.persist_preferences();
                }
                if pressed(Modifiers::COMMAND, Key::G) {
                    self.open_command_palette();
                    self.command_query = ":".into();
                }
                if pressed(Modifiers::COMMAND, Key::W) {
                    if let Some(path) = self.active_file.clone() {
                        self.request_close(path);
                    }
                }
                if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                    self.cycle_files(true);
                }
                if pressed(Modifiers::CTRL, Key::Tab) {
                    self.cycle_files(false);
                }
            }
        }
        if !self.terminal_focused {
            // Zoom the whole interface, the way other editors do.
            let mut zoom = 0.0f32;
            if pressed(Modifiers::COMMAND, Key::Equals) || pressed(Modifiers::COMMAND, Key::Plus) {
                zoom = 0.05;
            }
            if pressed(Modifiers::COMMAND, Key::Minus) {
                zoom = -0.05;
            }
            if pressed(Modifiers::COMMAND, Key::Num0) {
                self.settings.ui_scale = 1.0;
                self.status = "Interface scale 100%".into();
                self.persist_preferences();
            } else if zoom != 0.0 {
                let scaled = (self.settings.ui_scale + zoom) * 100.0;
                self.settings.ui_scale = (scaled.round() / 100.0).clamp(0.75, 1.5);
                self.status = format!("Interface scale {:.0}%", self.settings.ui_scale * 100.0);
                self.persist_preferences();
            }
        }
        if pressed(Modifiers::COMMAND, Key::Comma) {
            self.open_settings();
        }
        if !self.terminal_focused && pressed(Modifiers::NONE, Key::F1) {
            self.show_shortcuts = true;
        }
        // A shell owns the letter keys while it has focus, so opening it stays on
        // a key no shell wants.
        // Matched by hand: this key can arrive with both `ctrl` and `command`
        // set, which the exact-match consume_key helper ignores.
        let backtick = context.input_mut(|input| {
            let before = input.events.len();
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key: Key::Backtick,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.command
                )
            });
            before != input.events.len()
        });
        if backtick {
            self.toggle_dock(ConsoleTab::Terminal);
        }
        if self.terminal_focused {
            return;
        }
        if context.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::O)) {
            self.open_folder();
        }
        if context.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::N)) {
            self.open_new_project();
        }
    }
}

impl eframe::App for KilnApp {
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        let working = self.packages.running || self.agent_writing || self.busy;
        if self.stopping && !working {
            self.stopping = false;
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if working && context.input(|i| i.viewport().close_requested()) {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.stopping {
                self.transition = Some(Transition::Stop);
            }
        } else if !self.exiting
            && context.input(|i| i.viewport().close_requested())
            && self.has_changes()
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.transition = Some(Transition::Exit);
        }
        context.input(|input| {
            let viewport = input.viewport();
            self.window_maximized = viewport.maximized.unwrap_or(self.window_maximized);
            if viewport.minimized != Some(true) && !self.window_maximized {
                if let Some(rect) = viewport.inner_rect {
                    self.window_size = Some([rect.width(), rect.height()]);
                }
            }
        });
        self.handle_shortcuts(context);
        self.poll_setup();
        self.poll_messages();
        self.poll_ports(context);
        let behind = context.input(|input| input.viewport().focused) == Some(false);
        if std::mem::take(&mut self.attention) && behind {
            // The taskbar or dock tells that a long build is done.
            context.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        self.poll_serial();
        self.poll_second();
        self.studio_tick(context);
        self.poll_bench();
        if self.reconnect.is_some() {
            context.request_repaint_after(Duration::from_millis(250));
        }
        if self.busy
            || self.packages.running
            || self.boards_loading
            || self.files_loading
            || self.ports_loading
            || self.agent_busy
            || self.examples.loading
            || self.models.loading.is_some()
            || self.providers.models_loading
            || self.git.busy()
            || self.clangd.state.busy()
            || self.second.connected()
            || self.monitoring()
            || self.setup.is_preparing()
            || matches!(
                self.updates,
                crate::updates::Updates::Checking | crate::updates::Updates::Downloading(_)
            )
        {
            context.request_repaint_after(Duration::from_millis(33));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.render(ui);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // The window fills every pixel itself, so the clear colour only shows
        // on the very first frame. Keeping it in step with the theme avoids a
        // dark flash when Kiln opens on the light palette.
        palette(self.settings.theme)
            .background
            .to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        if let Some(previous) = self.settings_backup.take() {
            self.settings = previous;
        }
        // Leaving on purpose settled what happens to unsaved text. Otherwise
        // keep it, for example when the system shuts down.
        self.keep_session(!self.exiting, true);
        self.persist_preferences();
    }
}

impl KilnApp {
    pub(crate) fn render(&mut self, ui: &mut egui::Ui) {
        let colors = palette(self.settings.theme);
        // The interface zoom, on top of the screen's own scale.
        ui.ctx()
            .set_zoom_factor(self.settings.ui_scale.clamp(0.75, 1.5));
        self.toasts.show(ui.ctx(), &colors);
        if !self.modal_open() {
            // An old failure must not greet the next dialog.
            self.dialog_error = None;
        }
        // Derive the breakpoint from the size of the frame being drawn, so the
        // very first frame is already laid out for the real window.
        let compact = ui.ctx().content_rect().width() < COMPACT_BREAKPOINT;
        if compact != self.compact_layout {
            self.compact_layout = compact;
            ui.ctx().request_repaint();
        }
        self.show_window_edges(ui.ctx());
        self.tick_insight(ui.ctx());
        self.tick_git(ui.ctx());
        self.tick_debugger(ui.ctx());
        self.tick_language(ui.ctx());
        self.tick_session(ui.ctx());
        // Set again by the terminal when it is drawn with focus, so hiding the
        // dock gives the shortcuts back.
        self.terminal_focused = false;
        egui::Panel::top("title-bar")
            .exact_size(TITLEBAR_HEIGHT)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(colors.background))
            .show(ui, |ui| self.show_title_bar(ui));
        egui::Panel::bottom("status-bar")
            .exact_size(STATUS_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(colors.background)
                    .inner_margin(egui::Margin::symmetric(SPACE_MD as i8, 0)),
            )
            .show(ui, |ui| self.show_status(ui));
        if self.project.is_some() {
            egui::Panel::left("activity-rail")
                .exact_size(RAIL_WIDTH)
                .resizable(false)
                .frame(egui::Frame::new().fill(colors.background))
                .show(ui, |ui| self.show_activity_rail(ui));
            let panel = egui::Frame::new().fill(colors.surface);
            // Both side panels at once leave no room for code in a small
            // window. Remember it, so a sidebar asked for closes the assistant
            // instead of being hidden behind it.
            self.panels_crowded = ui.available_width() < 990.;
            if self.sidebar_open && !(self.panels_crowded && self.assistant_open) {
                egui::Panel::left("activity-panel")
                    .default_size(SIDEBAR_WIDTH)
                    .min_size(200.0)
                    .max_size(420.0)
                    .resizable(true)
                    .frame(panel)
                    .show(ui, |ui| self.show_activity_panel(ui));
            }
            if self.assistant_open {
                egui::Panel::right("assistant-panel")
                    .default_size(ASSISTANT_WIDTH)
                    .min_size(280.0)
                    .max_size(520.0)
                    .resizable(true)
                    .frame(panel)
                    .show(ui, |ui| self.show_agent(ui));
            }
            if self.console_open {
                let room = (ui.available_height() - 160.0).max(140.0);
                egui::Panel::bottom("console-panel")
                    .default_size(DOCK_HEIGHT.min(room))
                    .min_size(120.0)
                    .max_size(room)
                    .resizable(true)
                    .frame(panel)
                    .show(ui, |ui| self.show_console(ui));
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.canvas))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.show_problem_banner(ui);
                if self.project.is_some() {
                    ui.add_enabled_ui(!self.agent_writing, |ui| self.show_editor_workspace(ui));
                } else {
                    self.show_welcome(ui);
                }
            });
        // Leaving the workspace outranks whatever dialog is open.
        if self.transition.is_some() {
            self.show_transition(ui);
            return;
        }
        if self.conflict.is_some() {
            self.show_conflict_dialog(ui);
            return;
        }
        if self.confirm_agent {
            self.show_agent_confirmation(ui);
            return;
        }
        if self.git.discarding.is_some() {
            self.show_discard_dialog(ui);
            return;
        }
        if self.providers.open {
            self.show_providers_dialog(ui);
            return;
        }
        if self.examples.open {
            self.show_examples(ui);
            return;
        }
        if self.plugins.open {
            self.show_plugins_dialog(ui);
            return;
        }
        if self.plugins.showing() {
            self.show_plugin_answer(ui);
            return;
        }
        if self.board_reference.open {
            self.show_board_reference(ui);
            return;
        }
        if self.packages.open {
            self.show_packages(ui);
            return;
        }
        if self.show_new_project {
            self.show_new_project_dialog(ui);
        }
        if self.show_new_file_dialog {
            self.show_new_file_dialog(ui);
        }
        if self.show_settings {
            self.show_settings_dialog(ui);
        }
        if self.show_shortcuts {
            self.show_shortcuts_dialog(ui);
        }
        if self.pending_close.is_some() {
            self.show_close_confirmation(ui);
        }
        if self.file_action.is_some() {
            self.show_file_dialog(ui);
        }
        if self.insight.show_checks {
            self.show_checks_dialog(ui);
        }
        // Installing a board covers the guide, which comes back afterwards.
        if self.first_upload.open && !self.packages.open {
            self.show_first_upload(ui);
        }
        if self.command_palette_open {
            self.show_command_palette(ui);
        }
    }
}

/// Where each configured toolchain resolves to, if anywhere.
/// What the language server is called in the list of tools.
pub(crate) const LANGUAGE_SERVER: &str = "clangd";

fn find_tools(settings: &Settings) -> Vec<(&'static str, PathBuf, Option<PathBuf>)> {
    [
        ("Arduino CLI", &settings.arduino_cli),
        ("PlatformIO", &settings.platformio),
        (LANGUAGE_SERVER, &settings.language_server),
    ]
    .map(|(name, program)| {
        let found = find_program(program).or_else(|| {
            // A bare name also hides in the folders tool managers install to,
            // such as PlatformIO's own clangd.
            (name == LANGUAGE_SERVER && program.components().count() <= 1)
                .then(|| {
                    program
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .and_then(kiln_core::tools::find)
                })
                .flatten()
        });
        (name, program.clone(), found)
    })
    .into()
}

/// Resolve a program the way the system would when starting it.
fn find_program(program: &Path) -> Option<PathBuf> {
    if program.as_os_str().is_empty() {
        return None;
    }
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat", "com"]
    } else {
        &[]
    };
    let locate = |base: PathBuf| {
        if base.is_file() && (!cfg!(windows) || base.extension().is_some()) {
            return Some(base);
        }
        extensions.iter().find_map(|extension| {
            let mut name = base.clone().into_os_string();
            name.push(".");
            name.push(extension);
            let path = PathBuf::from(name);
            path.is_file().then_some(path)
        })
    };
    if program.components().count() > 1 {
        return locate(program.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .find_map(|directory| locate(directory.join(program)))
}

fn push_capped(target: &mut String, text: &str, maximum: usize) {
    target.push_str(text);
    if target.len() <= maximum {
        return;
    }
    let mut start = target.len() - maximum;
    while !target.is_char_boundary(start) {
        start += 1;
    }
    target.drain(..start);
}

pub(crate) fn tail(value: &str, maximum: usize) -> String {
    if value.len() <= maximum {
        return value.to_string();
    }
    let mut start = value.len() - maximum;
    while !value.is_char_boundary(start) {
        start += 1;
    }
    value[start..].to_string()
}

#[test]
fn bounded_logs_keep_utf8_boundaries() {
    let mut value = String::from("old");
    push_capped(&mut value, "🦀new", 5);
    assert_eq!(value, "new");
    assert_eq!(tail("🦀new", 6), "new");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dirty_switch_and_failed_open_keep_existing_document() {
        let dir = tempfile::tempdir().unwrap();
        let first = Project::create_arduino(dir.path(), "First").unwrap();
        let next = Project::create_arduino(dir.path(), "Next").unwrap();
        let context = egui::Context::default();
        let mut app = KilnApp::new(
            &context,
            Handle::current(),
            SettingsStore::new(dir.path().join("settings.toml")),
            Settings::default(),
            Some(first),
        );
        app.editors
            .lock()
            .unwrap()
            .apply_text("First.ino", "local".into(), kiln_project::EditOrigin::User)
            .unwrap();
        app.open_project(next.clone()).unwrap();
        assert!(matches!(app.transition, Some(Transition::Switch(_))));
        assert!(app.has_changes());
        app.transition = None;
        app.save_changes().unwrap();
        std::fs::remove_file(next.root().join("Next.ino")).unwrap();
        assert!(app.open_project(next).is_err());
        assert_eq!(app.active_file.unwrap(), PathBuf::from("First.ino"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("First/First.ino")).unwrap(),
            "local"
        );
    }

    #[tokio::test]
    async fn settings_block_background_shortcuts_and_escape_restores_theme() {
        let dir = tempfile::tempdir().unwrap();
        let context = egui::Context::default();
        let mut app = KilnApp::new(
            &context,
            Handle::current(),
            SettingsStore::new(dir.path().join("settings.toml")),
            Settings::default(),
            None,
        );
        app.open_settings();
        app.settings.theme = kiln_core::Theme::Light;
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        for events in [
            vec![],
            vec![key(egui::Key::N, egui::Modifiers::COMMAND)],
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        ] {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 600.),
                )),
                ..Default::default()
            };
            let mut output = context.run_ui(input, |ui| {
                app.handle_shortcuts(ui.ctx());
                app.render(ui);
            });
            output.textures_delta.clear();
            assert!(!app.show_new_project);
        }
        assert!(!app.show_settings);
        assert_eq!(app.settings.theme, kiln_core::Theme::Dark);
    }
}
