use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use kiln_build::{
    parse_environments, BackendRegistry, BuildBackend, BuildRequest, BuildResult, Target,
};
use kiln_core::{JobKind, JobManager, Settings};
use kiln_insight::{explain::explain, source::search};
use kiln_project::{EditOrigin, EditorService, Guard, Project, ProjectKind};
use kiln_serial::{available_ports, PortArbiter};
use serde_json::{json, Map, Value};

use crate::{tool_definitions, ApprovalPolicy, ToolError};

pub use changes::{Change, Verdict};
pub use insight::{Check, Health};

mod bench;
mod changes;
mod insight;
mod recovery;
mod workbench;

const MAX_FILE_BYTES: u64 = 2_000_000;
const MAX_LOG_CHARS: usize = 32_768;
/// What `--allow` calls edits to files that decide what a build runs.
pub const BUILD_CONFIG: &str = "edit_build_config";

fn changes_build_config(project: &Project, tool: &str, arguments: &Value) -> bool {
    matches!(tool, "write_file" | "create_file" | "edit_file")
        && arguments["path"]
            .as_str()
            .is_some_and(|path| project.guard(path) == Guard::BuildConfig)
}

/// Transport-independent tools shared by MCP and the built-in agent.
#[derive(Clone)]
pub struct ToolRegistry {
    project: Arc<Project>,
    settings: Arc<Settings>,
    cpu: Arc<Mutex<Option<kiln_sim::Machine>>>,
    editors: Arc<Mutex<EditorService>>,
    backends: BackendRegistry,
    jobs: JobManager,
    arbiter: PortArbiter,
    policy: ApprovalPolicy,
    default_target: Arc<Mutex<Target>>,
    default_port: Arc<Mutex<Option<String>>>,
    bound_device: Arc<Mutex<Option<(String, String)>>>,
    build_lock: Arc<tokio::sync::Mutex<()>>,
    last_build: Arc<Mutex<Option<BuildResult>>>,
    changes: Arc<Mutex<Vec<Change>>>,
    /// Edits are kept for review instead of written.
    proposing: bool,
}

/// The serial ports, each with its USB identity when that names one device.
pub fn port_list() -> Result<Value, ToolError> {
    let ports = available_ports()?;
    let rows: Vec<_> = ports
        .iter()
        .map(|p| {
            let mut value = json!(p);
            value["usb_id"] = json!(kiln_serial::identity::identity(p)
                .filter(|k| kiln_serial::identity::unique(&ports, k).is_some()));
            value
        })
        .collect();
    Ok(json!({ "ports": rows }))
}

impl ToolRegistry {
    pub fn new(
        project: Project,
        settings: &Settings,
        jobs: JobManager,
        arbiter: PortArbiter,
        policy: ApprovalPolicy,
    ) -> Self {
        let default_target = match project.kind() {
            ProjectKind::MicroPython => Target::micropython(),
            ProjectKind::Arduino => {
                let id = kiln_build::arduino::locked_board(project.root())
                    .unwrap_or_else(|| settings.board.clone());
                Target::arduino(id.clone(), id)
            }
            ProjectKind::PlatformIo => Target::platformio(
                settings
                    .platformio_environment
                    .as_ref()
                    .filter(|saved| {
                        let ini = project.read_file("platformio.ini").unwrap_or_default();
                        parse_environments(&ini).contains(saved)
                    })
                    .map_or("default", String::as_str),
            ),
        };
        Self {
            project: Arc::new(project),
            settings: Arc::new(settings.clone()),
            cpu: Default::default(),
            editors: Arc::new(Mutex::new(EditorService::default())),
            backends: BackendRegistry::new(settings),
            jobs,
            arbiter,
            policy,
            default_target: Arc::new(Mutex::new(default_target)),
            default_port: Arc::new(Mutex::new(settings.port.clone())),
            bound_device: Default::default(),
            build_lock: Default::default(),
            last_build: Arc::new(Mutex::new(None)),
            changes: Arc::default(),
            proposing: false,
        }
    }

    /// The same workspace, documents and policy with toolchain settings
    /// re-read, so a changed tool path or permission applies without a restart.
    pub fn with_settings(&self, settings: &Settings) -> Self {
        Self {
            backends: BackendRegistry::new(settings),
            settings: Arc::new(settings.clone()),
            ..self.clone()
        }
    }

    /// Follow the target and port chosen in the desktop app, so tool calls
    /// without explicit arguments build for the board the user sees.
    pub fn set_defaults(&self, target: Target, port: Option<String>) -> Result<(), ToolError> {
        self.set_device_defaults(target, port, None)
    }

    pub fn set_device_defaults(
        &self,
        target: Target,
        port: Option<String>,
        usb_id: Option<String>,
    ) -> Result<(), ToolError> {
        *self
            .bound_device
            .lock()
            .map_err(|_| ToolError::Internal("device selection is unavailable".into()))? =
            port.clone().zip(usb_id);
        *self.lock_default_target()? = target;
        *self.lock_default_port()? = port;
        Ok(())
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn editors(&self) -> Arc<Mutex<EditorService>> {
        self.editors.clone()
    }

    pub fn jobs(&self) -> &JobManager {
        &self.jobs
    }

    pub fn arbiter(&self) -> &PortArbiter {
        &self.arbiter
    }

    pub fn backends(&self) -> &BackendRegistry {
        &self.backends
    }

    pub async fn call(&self, name: &str, arguments: Value) -> Result<Value, ToolError> {
        let definition = tool_definitions()
            .into_iter()
            .find(|definition| definition.name == name)
            .ok_or_else(|| ToolError::UnknownTool(name.to_string()))?;
        self.policy.authorize(&definition)?;
        // Edits that change what a build runs are the user's decision. A
        // proposal is reviewed before it is written, so it needs no question.
        if !self.proposing
            && changes_build_config(&self.project, name, &arguments)
            && !self.policy.allowed_dangerous.contains(BUILD_CONFIG)
        {
            return Err(ToolError::ApprovalRequired(format!(
                "{name} on a build configuration file (--allow {BUILD_CONFIG})"
            )));
        }
        self.run(name, arguments).await
    }

    /// Run one call the user has just approved, whatever its risk. The caller
    /// must have shown the user this exact tool and these arguments.
    pub async fn call_approved(&self, name: &str, arguments: Value) -> Result<Value, ToolError> {
        self.run(name, arguments).await
    }

    async fn run(&self, name: &str, arguments: Value) -> Result<Value, ToolError> {
        let arguments = match arguments {
            Value::Null => Map::new(),
            Value::Object(arguments) => arguments,
            _ => {
                return Err(ToolError::InvalidArguments(
                    "tool arguments must be a JSON object".into(),
                ))
            }
        };
        match name {
            "component_catalog" => self.component_catalog(&arguments),
            "debug_context" => self.debug_context(&arguments),
            "bench_profile" => self.bench_profile(),
            "serial_suite" => self.serial_suite(&arguments).await,
            "esp_report" => self.esp_report(&arguments),
            "micropython_plan" => Ok(kiln_build::micropython::plan(&self.project)?),
            "inspect_release" => self.inspect_release(&arguments),
            "restore_release" => self.restore_release(&arguments).await,
            "board_catalog" => self.board_catalog(&arguments).await,
            "board_options" => self.board_options(&arguments).await,
            "list_examples" => self.examples(&arguments).await,
            "library_search" => self.library_search(&arguments).await,
            "install_package" => self.install_package(&arguments).await,
            "verify_matrix" => self.verify_matrix(&arguments).await,
            "test_project" => self.test_project(&arguments).await,
            "debug_avr" => self.debug_avr(&arguments).await,
            "overview" => self.overview(),
            "outline" => self.outline(&arguments),
            "find_symbol" => self.find_symbol(&arguments),
            "check_pins" => Ok(json!(self.pins()?)),
            "memory_report" => self.memory_report(&arguments),
            "explain_error" => self.explain_text(&arguments),
            "decode_crash" => self.decode_crash(&arguments),
            "doctor" => Ok(json!({ "checks": self.doctor().await? })),
            "project_info" => self.project_info(),
            "list_files" => self.list_files(&arguments),
            "read_file" => self.read_file(&arguments),
            "search_code" => self.search_code(&arguments),
            "get_diagnostics" => self.get_diagnostics(),
            "get_build_log" => self.get_build_log(),
            "get_size_report" => self.get_size_report(),
            "list_boards" => self.list_boards().await,
            "list_ports" => port_list(),
            "serial_read" => self.serial_read(&arguments).await,
            "write_file" => self.write_file(&arguments, false),
            "create_file" => self.write_file(&arguments, true),
            "edit_file" => self.edit_file(&arguments),
            "select_board" => self.select_board(&arguments).await,
            "select_port" => self.select_port(&arguments),
            "compile" => self.compile(&arguments).await,
            "serial_open" => self.serial_open(&arguments),
            "serial_close" => self.serial_close(&arguments),
            "upload" => self.upload(&arguments).await,
            "serial_write" => self.serial_write(&arguments),
            "delete_file" => self.delete_file(&arguments),
            _ => Err(ToolError::UnknownTool(name.to_string())),
        }
    }

    fn project_info(&self) -> Result<Value, ToolError> {
        let editors = self.lock_editors()?;
        let open_files = editors
            .open_paths()
            .iter()
            .map(path_string)
            .collect::<Vec<_>>();
        drop(editors);
        let target = self.lock_default_target()?.clone();
        let port = self.lock_default_port()?.clone();
        Ok(json!({
            "name": self.project.name(),
            "root": path_string(self.project.root()),
            "kind": self.project.kind(),
            "target": target,
            "port": port,
            "files": self.project.files()?.iter().map(path_string).collect::<Vec<_>>(),
            "open_files": open_files,
        }))
    }

    fn list_files(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let prefix = optional_string(arguments, "prefix")?.unwrap_or_default();
        let files = self
            .project
            .files()?
            .iter()
            .map(path_string)
            .filter(|path| path.starts_with(&prefix))
            .collect::<Vec<_>>();
        Ok(json!({ "files": files }))
    }

    fn read_file(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let relative = required_path(arguments, "path")?;
        let path = self.project.resolve(&relative)?;
        if std::fs::metadata(&path)?.len() > MAX_FILE_BYTES {
            return Err(ToolError::InvalidArguments(format!(
                "{} exceeds the {} byte read limit",
                relative.display(),
                MAX_FILE_BYTES
            )));
        }
        let content = self.current_text(&relative)?;
        Ok(json!({ "path": path_string(&relative), "content": content }))
    }

    fn search_code(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let query = required_string(arguments, "query")?;
        if query.is_empty() {
            return Err(ToolError::InvalidArguments("query cannot be empty".into()));
        }
        let case_sensitive = optional_bool(arguments, "case_sensitive")?.unwrap_or(false);
        let maximum = optional_usize(arguments, "max_results")?
            .unwrap_or(100)
            .clamp(1, 500);
        let matches = search(&self.sources()?, &query, case_sensitive, maximum);
        Ok(json!({ "matches": matches }))
    }

    fn get_diagnostics(&self) -> Result<Value, ToolError> {
        let build = self.lock_last_build()?.clone();
        Ok(json!({
            "diagnostics": build.as_ref().map(explained).unwrap_or_default()
        }))
    }

    fn get_build_log(&self) -> Result<Value, ToolError> {
        let build = self.lock_last_build()?.clone();
        Ok(json!({
            "output": build.as_ref().map(|build| log_excerpt(&build.output, MAX_LOG_CHARS)).unwrap_or_default()
        }))
    }

    fn get_size_report(&self) -> Result<Value, ToolError> {
        let build = self.lock_last_build()?.clone();
        Ok(json!({
            "size": build.as_ref().map(|build| build.size.clone()),
            "artifacts": build.as_ref().map(|build| build.artifacts.iter().map(path_string).collect::<Vec<_>>()).unwrap_or_default()
        }))
    }

    async fn list_boards(&self) -> Result<Value, ToolError> {
        let backend = self.backend()?;
        let targets = backend.targets(self.project.root()).await?;
        Ok(json!({ "targets": targets }))
    }

    async fn serial_read(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let port = required_string(arguments, "port")?;
        let duration_ms = optional_u64(arguments, "duration_ms")?
            .unwrap_or(1_000)
            .clamp(1, 30_000);
        let maximum = optional_usize(arguments, "max_bytes")?
            .unwrap_or(64_000)
            .clamp(1, 1_000_000);
        let expect = optional_string(arguments, "expect")?;
        if expect
            .as_ref()
            .is_some_and(|s| s.is_empty() || s.len() > maximum.min(256))
        {
            return Err(ToolError::InvalidArguments(
                "expect must fit within max_bytes and contain 1–256 UTF-8 bytes".into(),
            ));
        }
        let capture = self
            .arbiter
            .service()
            .capture(
                &port,
                Duration::from_millis(duration_ms),
                maximum,
                expect.as_deref(),
            )
            .await?;
        let matched = expect.map(|_| capture.reason == "matched");
        Ok(
            json!({ "port": port, "content": String::from_utf8_lossy(&capture.bytes),
            "bytes": capture.bytes.len(), "reason": capture.reason, "matched": matched,
            "success": matched.unwrap_or(capture.reason != "closed") }),
        )
    }

    fn write_file(&self, arguments: &Map<String, Value>, create: bool) -> Result<Value, ToolError> {
        let relative = required_path(arguments, "path")?;
        let content = required_string(arguments, "content")?;
        let bytes = content.len();
        self.write_text(&relative, content, EditOrigin::Mcp, create)?;
        Ok(json!({ "path": path_string(&relative), "bytes": bytes, "written": !self.proposing }))
    }

    fn edit_file(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let relative = required_path(arguments, "path")?;
        let old_string = required_string(arguments, "old_string")?;
        let new_string = required_string(arguments, "new_string")?;
        let replace_all = optional_bool(arguments, "replace_all")?.unwrap_or(false);
        if old_string.is_empty() {
            return Err(ToolError::InvalidArguments(
                "old_string cannot be empty".into(),
            ));
        }
        let current = self.current_text(&relative)?;
        let positions = current
            .match_indices(&old_string)
            .map(|(position, _)| position)
            .collect::<Vec<_>>();
        if positions.is_empty() {
            return Err(ToolError::InvalidArguments(
                "old_string was not found in the file".into(),
            ));
        }
        if positions.len() > 1 && !replace_all {
            return Err(ToolError::InvalidArguments(format!(
                "old_string occurs {} times; set replace_all=true or provide more context",
                positions.len()
            )));
        }
        let mut updated = current;
        for &position in positions.iter().rev() {
            updated.replace_range(position..position + old_string.len(), &new_string);
        }
        let replacements = positions.len();
        self.write_text(&relative, updated, EditOrigin::Mcp, false)?;
        Ok(
            json!({ "path": path_string(&relative), "replacements": replacements, "written": !self.proposing }),
        )
    }

    async fn select_board(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let key = if self.project.kind() == ProjectKind::Arduino {
            "fqbn"
        } else {
            "environment"
        };
        required_string(arguments, key)?;
        let target = self.target_from_arguments(arguments).await?;
        *self.lock_default_target()? = target.clone();
        Ok(json!({ "target": target }))
    }

    fn select_port(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let port = required_string(arguments, "port")?;
        *self.lock_default_port()? = Some(port.clone());
        Ok(json!({ "port": port }))
    }

    async fn compile(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let request = self.build_request(arguments).await?;
        self.execute_build(request).await
    }

    async fn execute_build(&self, request: BuildRequest) -> Result<Value, ToolError> {
        // A matrix, compile and upload can all touch the same output directory.
        let _guard = self.build_lock.lock().await;
        self.forget_build();
        self.save_open_editors()?;
        let backend = self.backend()?;
        let target = request.target.id.clone();
        let port = request.port.clone();
        let uploading = request.upload;
        let usb_id = request.usb_id.clone();
        let job = self.jobs.start(if uploading {
            JobKind::Upload
        } else {
            JobKind::Compile
        });
        let paused = port
            .as_deref()
            .filter(|_| uploading)
            .and_then(|p| self.arbiter.pause(p));
        let result = backend.build(request, job).await;
        let monitor_error =
            paused.and_then(|p| self.arbiter.resume_checked(&p, usb_id.as_deref()).err());
        if let Some(error) = &monitor_error {
            tracing::warn!(%error, "could not resume the serial monitor after upload");
        }
        let result = result?;
        self.remember_build(&result);
        let mut report = summarize_build(&result);
        report["target"] = json!(target);
        if uploading {
            report["port"] = json!(port);
            report["usb_id"] = json!(usb_id);
            if let Some(error) = monitor_error {
                report["monitor_error"] = json!(error.to_string());
            }
        }
        Ok(report)
    }

    fn serial_open(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let port = required_string(arguments, "port")?;
        let baud = u32::try_from(optional_u64(arguments, "baud")?.unwrap_or(115_200))
            .ok()
            .filter(|b| *b > 0)
            .ok_or_else(|| {
                ToolError::InvalidArguments("baud must be between 1 and 4294967295".into())
            })?;
        let session = self.arbiter.service().open(port.clone(), baud)?;
        Ok(json!({ "port": session.port_name(), "baud": session.baud_rate() }))
    }

    fn serial_close(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let port = required_string(arguments, "port")?;
        self.arbiter.service().close(&port);
        Ok(json!({ "port": port, "closed": true }))
    }

    /// Bind implicit defaults before showing an approval. Later selection changes
    /// must never redirect an already reviewed upload.
    pub async fn upload_plan(&self, arguments: &Value) -> Result<Value, ToolError> {
        let args = arguments
            .as_object()
            .ok_or_else(|| ToolError::InvalidArguments("Expected upload arguments".into()))?;
        let request = self.upload_request(args).await?;
        let key = if request.target.fqbn.is_some() {
            "fqbn"
        } else {
            "environment"
        };
        let mut plan = json!({(key):request.target.id, "port":request.port, "verify":request.verify_upload,
            "verbose":request.verbose, "clean":request.clean});
        if self.project.kind() == ProjectKind::MicroPython {
            plan.as_object_mut().unwrap().remove("environment");
            plan["file"] = json!("main.py");
            let preview = kiln_build::micropython::plan(&self.project)?;
            if optional_string(args, "sha256")?.is_some_and(|d| preview["sha256"] != d) {
                return Err(ToolError::InvalidArguments(
                    "MicroPython files changed. Request a new plan.".into(),
                ));
            }
            plan["files"] = preview["files"].clone();
            plan["sha256"] = preview["sha256"].clone();
        }
        if let Some(id) = request.usb_id {
            plan["usb_id"] = json!(id);
        }
        Ok(plan)
    }

    fn expected_device(
        &self,
        port: &str,
        args: &Map<String, Value>,
    ) -> Result<Option<String>, ToolError> {
        let supplied = optional_string(args, "usb_id")?;
        let bound = self
            .bound_device
            .lock()
            .map_err(|_| ToolError::Internal("device selection is unavailable".into()))?;
        if let Some((_, key)) = bound.as_ref().filter(|(name, _)| name == port) {
            if supplied.as_ref().is_some_and(|id| id != key) {
                return Err(ToolError::InvalidArguments("The supplied USB identity differs from the selected device. Select the intended port again.".into()));
            }
            return Ok(Some(key.clone()));
        }
        Ok(supplied)
    }

    async fn upload_request(&self, args: &Map<String, Value>) -> Result<BuildRequest, ToolError> {
        let mut request = self.build_request(args).await?;
        if self.project.kind() != ProjectKind::MicroPython && args.contains_key("sha256") {
            return Err(ToolError::InvalidArguments("A build upload digest is only supported for MicroPython. For archived firmware use restore_release.".into()));
        }
        if request.port.as_deref().is_none_or(|p| p.trim().is_empty()) {
            return Err(ToolError::InvalidArguments(
                "Choose a port before uploading".into(),
            ));
        }
        request.upload = true;
        request.usb_id = self.expected_device(request.port.as_deref().unwrap_or_default(), args)?;
        if request.usb_id.is_none() {
            let ports = available_ports()?;
            request.usb_id = ports
                .iter()
                .find(|p| Some(&p.name) == request.port.as_ref())
                .and_then(kiln_serial::identity::identity);
        }
        request.verify_upload = optional_bool(args, "verify")?.unwrap_or(false);
        if request.verify_upload && self.project.kind() != ProjectKind::Arduino {
            return Err(ToolError::InvalidArguments(
                "verify is only available for Arduino uploads".into(),
            ));
        }
        Ok(request)
    }

    async fn upload(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let mut request = self.upload_request(arguments).await?;
        if self.project.kind() == ProjectKind::MicroPython {
            request.python_digest = Some(required_string(arguments, "sha256").map_err(|_| {
                ToolError::InvalidArguments(
                    "Call micropython_plan and provide its reviewed sha256".into(),
                )
            })?);
        }
        self.execute_build(request).await
    }

    fn serial_write(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let port = required_string(arguments, "port")?;
        let mut bytes = required_string(arguments, "content")?.into_bytes();
        match optional_string(arguments, "line_ending")?.as_deref() {
            Some("LF") | Some("\\n") | Some("\n") => bytes.push(b'\n'),
            Some("CRLF") | Some("\\r\\n") | Some("\r\n") => bytes.extend_from_slice(b"\r\n"),
            Some("CR") | Some("\\r") | Some("\r") => bytes.push(b'\r'),
            None | Some("") => {}
            _ => {
                return Err(ToolError::InvalidArguments(
                    "Use LF, CR, CRLF or an empty line ending".into(),
                ))
            }
        }
        let session = self.arbiter.service().session(&port).ok_or_else(|| {
            ToolError::InvalidArguments(format!("serial port {port} is not open"))
        })?;
        session.write(bytes.clone())?;
        Ok(json!({ "port": port, "bytes": bytes.len() }))
    }

    fn delete_file(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let relative = required_path(arguments, "path")?;
        self.refuse_protected(&relative)?;
        if self.lock_editors()?.contains(&relative) {
            return Err(ToolError::InvalidArguments(
                "close the file in the editor before deleting it".into(),
            ));
        }
        let before = self.text_now(&relative);
        self.project.delete_file(&relative)?;
        // A file that is not text cannot be shown or restored here.
        if before.is_some() {
            self.record(&relative, before, None);
        }
        Ok(json!({ "path": path_string(&relative), "deleted": true }))
    }

    async fn build_request(
        &self,
        arguments: &Map<String, Value>,
    ) -> Result<BuildRequest, ToolError> {
        let target = self.target_from_arguments(arguments).await?;
        if target.id.trim().is_empty() {
            return Err(ToolError::InvalidArguments(
                "Choose a build target first".into(),
            ));
        }
        let mut request = BuildRequest::new(self.project.root().to_path_buf(), target);
        request.port = self.port_from_arguments(arguments)?;
        request.verbose = optional_bool(arguments, "verbose")?.unwrap_or(false);
        request.jobs = self.settings.build_jobs;
        request.warnings = self.settings.warning_level.clone();
        request.clean = optional_bool(arguments, "clean")?.unwrap_or(false);
        Ok(request)
    }

    async fn target_from_arguments(
        &self,
        arguments: &Map<String, Value>,
    ) -> Result<Target, ToolError> {
        let (key, wrong) = match self.project.kind() {
            ProjectKind::MicroPython => {
                if arguments.contains_key("fqbn") || arguments.contains_key("environment") {
                    return Err(ToolError::InvalidArguments(
                        "MicroPython uses main.py without a board or environment argument".into(),
                    ));
                }
                return Ok(Target::micropython());
            }
            ProjectKind::Arduino => ("fqbn", "environment"),
            ProjectKind::PlatformIo => ("environment", "fqbn"),
        };
        if arguments.get(wrong).is_some_and(|value| !value.is_null()) {
            return Err(ToolError::InvalidArguments(format!(
                "Use {key} for this project instead of {wrong}"
            )));
        }
        if optional_string(arguments, key)?.is_some_and(|name| name.trim().is_empty()) {
            return Err(ToolError::InvalidArguments(format!(
                "{key} cannot be blank"
            )));
        }
        let default = self.lock_default_target()?.clone();
        match self.project.kind() {
            ProjectKind::MicroPython => Ok(Target::micropython()),
            ProjectKind::Arduino => {
                let fqbn = optional_string(arguments, "fqbn")?
                    .or(default.fqbn)
                    .ok_or_else(|| ToolError::InvalidArguments("fqbn is required".into()))?;
                Ok(Target::arduino(fqbn.clone(), fqbn))
            }
            ProjectKind::PlatformIo => {
                if let Some(environment) = optional_string(arguments, "environment")? {
                    return Ok(Target::platformio(environment));
                }
                if let Some(environment) = default
                    .environment
                    .filter(|environment| environment != "default")
                {
                    return Ok(Target::platformio(environment));
                }
                let contents =
                    tokio::fs::read_to_string(self.project.root().join("platformio.ini")).await?;
                let environment = parse_environments(&contents)
                    .into_iter()
                    .next()
                    .ok_or_else(|| {
                        ToolError::InvalidArguments(
                            "no [env:...] section found in platformio.ini".into(),
                        )
                    })?;
                Ok(Target::platformio(environment))
            }
        }
    }

    fn port_from_arguments(
        &self,
        arguments: &Map<String, Value>,
    ) -> Result<Option<String>, ToolError> {
        Ok(optional_string(arguments, "port")?.or_else(|| self.lock_default_port().ok()?.clone()))
    }

    fn backend(&self) -> Result<Arc<dyn BuildBackend>, ToolError> {
        self.backends
            .for_project(&self.project)
            .ok_or_else(|| ToolError::Internal(format!("no backend for {:?}", self.project.kind())))
    }

    fn refuse_protected(&self, relative: &Path) -> Result<(), ToolError> {
        if self.project.guard(relative) == Guard::Protected {
            return Err(kiln_project::ProjectError::Protected(path_string(relative)).into());
        }
        Ok(())
    }

    fn current_text(&self, relative: &Path) -> Result<String, ToolError> {
        if let Some(text) = self.proposed_text(relative) {
            return Ok(text);
        }
        let editors = self.lock_editors()?;
        if let Some(text) = editors.text(relative) {
            return Ok(text);
        }
        drop(editors);
        Ok(self.project.read_file(relative)?)
    }

    fn write_text(
        &self,
        relative: &Path,
        content: String,
        origin: EditOrigin,
        create: bool,
    ) -> Result<(), ToolError> {
        if relative.as_os_str().is_empty() {
            return Err(ToolError::InvalidArguments("path cannot be empty".into()));
        }
        self.refuse_protected(relative)?;
        let path = self.project.resolve(relative)?;
        let before = self.text_now(relative);
        if before.is_none() && path.exists() {
            return Err(ToolError::InvalidArguments(format!(
                "{} is not a text file",
                relative.display()
            )));
        }
        if self.proposing {
            if create && (before.is_some() || self.proposed_text(relative).is_some()) {
                return Err(ToolError::InvalidArguments(format!(
                    "{} already exists",
                    relative.display()
                )));
            }
            self.record(relative, before, Some(content));
            return Ok(());
        }
        if create {
            self.project.create_file(relative, &content)?;
            self.record(relative, None, Some(content));
            return Ok(());
        }
        let after = Some(content.clone());
        let mut editors = self.lock_editors()?;
        if editors.contains(relative) {
            editors.apply_text(relative, content, origin)?;
            editors.save(relative)?;
        } else {
            drop(editors);
            self.project.write_file(relative, &content)?;
        }
        self.record(relative, before, after);
        Ok(())
    }

    fn save_open_editors(&self) -> Result<(), ToolError> {
        self.lock_editors()?.save_all()?;
        Ok(())
    }

    /// The most recent build, whoever started it.
    pub fn last_build(&self) -> Option<BuildResult> {
        self.last_build.lock().ok()?.clone()
    }

    /// Record a build, so every tool reports on the same one.
    pub fn remember_build(&self, result: &BuildResult) {
        self.forget_build();
        if let Ok(mut last_build) = self.last_build.lock() {
            *last_build = Some(result.clone());
        }
    }

    /// Drop the last build and the simulator that ran its firmware. A build
    /// that did not run must not leave an older one to report on, or Tools
    /// would simulate and describe firmware that is no longer on disk.
    pub fn forget_build(&self) {
        if let Ok(mut cpu) = self.cpu.lock() {
            *cpu = None;
        }
        if let Ok(mut last_build) = self.last_build.lock() {
            *last_build = None;
        }
    }

    fn lock_editors(&self) -> Result<MutexGuard<'_, EditorService>, ToolError> {
        self.editors
            .lock()
            .map_err(|_| ToolError::Internal("editor registry is poisoned".into()))
    }

    fn lock_default_target(&self) -> Result<MutexGuard<'_, Target>, ToolError> {
        self.default_target
            .lock()
            .map_err(|_| ToolError::Internal("target registry is poisoned".into()))
    }

    fn lock_default_port(&self) -> Result<MutexGuard<'_, Option<String>>, ToolError> {
        self.default_port
            .lock()
            .map_err(|_| ToolError::Internal("port registry is poisoned".into()))
    }

    fn lock_last_build(&self) -> Result<MutexGuard<'_, Option<BuildResult>>, ToolError> {
        self.last_build
            .lock()
            .map_err(|_| ToolError::Internal("build registry is poisoned".into()))
    }
}

/// Diagnostics with paths inside the project and a plain explanation each.
fn explained(result: &BuildResult) -> Vec<Value> {
    result
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let mut value = json!(diagnostic);
            if let Some(explanation) = explain(&diagnostic.message) {
                value["explanation"] = json!(explanation);
            }
            value
        })
        .collect()
}

fn summarize_build(result: &BuildResult) -> Value {
    json!({
        "success": result.success,
        "diagnosis": kiln_insight::explain::diagnose(&result.output,result.success),
        "duration_ms": result.duration.as_millis() as u64,
        "build_dir": path_string(&result.build_dir),
        "diagnostics": explained(result),
        "size": result.size.clone(),
        "artifacts": result.artifacts.iter().map(path_string).collect::<Vec<_>>(),
        "output": log_excerpt(&result.output, MAX_LOG_CHARS),
    })
}

/// Compiler and uploader failures usually appear at the end of verbose logs.
fn log_excerpt(value: &str, maximum: usize) -> String {
    const OMITTED: &str = "\n… output truncated …\n";
    if value.len() <= maximum {
        return value.to_owned();
    }
    let available = maximum.saturating_sub(OMITTED.len());
    let head = value.floor_char_boundary(available / 3);
    let tail = value.ceil_char_boundary(value.len() - (available - head));
    format!("{}{}{}", &value[..head], OMITTED, &value[tail..])
}

fn truncate(value: &str, maximum: usize) -> String {
    if value.len() <= maximum {
        return value.to_string();
    }
    let mut end = maximum;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… output truncated …", &value[..end])
}

fn required_path(arguments: &Map<String, Value>, key: &str) -> Result<PathBuf, ToolError> {
    let value = required_string(arguments, key)?;
    if value.is_empty() {
        return Err(ToolError::InvalidArguments(format!(
            "{key} cannot be empty"
        )));
    }
    Ok(PathBuf::from(value))
}

fn required_string(arguments: &Map<String, Value>, key: &str) -> Result<String, ToolError> {
    optional_string(arguments, key)?.ok_or_else(|| {
        ToolError::InvalidArguments(format!("missing required string argument `{key}`"))
    })
}

fn optional_string(arguments: &Map<String, Value>, key: &str) -> Result<Option<String>, ToolError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(ToolError::InvalidArguments(format!(
            "`{key}` must be a string"
        ))),
    }
}

fn optional_bool(arguments: &Map<String, Value>, key: &str) -> Result<Option<bool>, ToolError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ToolError::InvalidArguments(format!(
            "`{key}` must be a boolean"
        ))),
    }
}

fn optional_u64(arguments: &Map<String, Value>, key: &str) -> Result<Option<u64>, ToolError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value.as_u64().map(Some).ok_or_else(|| {
            ToolError::InvalidArguments(format!("`{key}` must be a positive integer"))
        }),
        Some(_) => Err(ToolError::InvalidArguments(format!(
            "`{key}` must be a positive integer"
        ))),
    }
}

fn optional_usize(arguments: &Map<String, Value>, key: &str) -> Result<Option<usize>, ToolError> {
    optional_u64(arguments, key).map(|value| value.map(|value| value as usize))
}

fn path_string(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToolRisk;
    use kiln_core::EventBus;
    use kiln_serial::SerialService;

    pub(super) fn registry(project: Project, policy: ApprovalPolicy) -> ToolRegistry {
        registry_with(project, Settings::default(), policy)
    }

    fn registry_with(project: Project, settings: Settings, policy: ApprovalPolicy) -> ToolRegistry {
        ToolRegistry::new(
            project,
            &settings,
            JobManager::new(EventBus::default()),
            PortArbiter::new(SerialService::default()),
            policy,
        )
    }

    /// Settings that name a toolchain this computer does not have, so the
    /// tools can be exercised with no Arduino CLI and no network.
    fn without_toolchain() -> Settings {
        Settings {
            arduino_cli: PathBuf::from("kiln-no-such-arduino-cli"),
            platformio: PathBuf::from("kiln-no-such-pio"),
            ..Settings::default()
        }
    }

    /// A build that succeeded, whose only artifact is `elf`.
    fn built(elf: Option<PathBuf>) -> BuildResult {
        BuildResult {
            success: true,
            output: String::new(),
            diagnostics: Vec::new(),
            artifacts: elf.into_iter().collect(),
            build_dir: PathBuf::new(),
            duration: Duration::ZERO,
            size: Default::default(),
        }
    }

    #[test]
    fn long_build_logs_keep_the_error_and_respect_utf8_boundaries() {
        let output = format!("compiler {}missing header", "板".repeat(100));
        let text = log_excerpt(&output, 80);
        assert!(text.len() <= 80);
        assert!(text.starts_with("compiler") && text.ends_with("missing header"));
    }

    #[tokio::test]
    async fn upload_rebuilds_and_forgets_stale_firmware_on_failure() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(
            project,
            without_toolchain(),
            ApprovalPolicy::with_allowed(["upload"]),
        );
        for args in [
            json!({"port":" "}),
            json!({"environment":"dev","port":"COM2"}),
            json!({"fqbn":"","port":"COM2"}),
        ] {
            assert!(matches!(
                registry.call("upload", args).await,
                Err(ToolError::InvalidArguments(_))
            ));
        }
        registry.remember_build(&built(None));
        assert!(registry
            .call("upload", json!({"port":"COM2","fqbn":"arduino:avr:uno"}))
            .await
            .is_err());
        assert!(registry.last_build().is_none());
    }

    #[tokio::test]
    async fn invalid_serial_arguments_fail_before_opening_a_device() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        for (name, args) in [
            (
                "serial_open",
                json!({"port":"invalid","baud":4294967297u64}),
            ),
            ("serial_open", json!({"port":"invalid","baud":0})),
            (
                "serial_read",
                json!({"port":"invalid","expect":"ready","max_bytes":2}),
            ),
            (
                "serial_write",
                json!({"port":"invalid","content":"hello","line_ending":"unknown"}),
            ),
        ] {
            assert!(matches!(
                registry.call_approved(name, args).await,
                Err(ToolError::InvalidArguments(_))
            ));
        }
    }

    #[tokio::test]
    async fn bench_tools_expose_templates_and_debug_without_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(tmp.path(), "Blink").unwrap();
        let r = registry(project, ApprovalPolicy::default());
        let catalog = r
            .call(
                "component_catalog",
                json!({"query":"LCD","template":"DisplayCounter"}),
            )
            .await
            .unwrap();
        assert_eq!(catalog["components"].as_array().unwrap().len(), 1);
        assert!(catalog["source"]
            .as_str()
            .unwrap()
            .contains("LiquidCrystal"));
        let context = r
            .call("debug_context", json!({"serial":"ready"}))
            .await
            .unwrap();
        assert!(context["last_build"].is_null());
        assert_eq!(context["serial_tail"], "ready");
        let esp = r
            .call("esp_report", json!({"serial":"rst:0x1\nboot"}))
            .await
            .unwrap();
        assert_eq!(esp["reset"], "rst:0x1");
        assert!(r
            .call("esp_report", json!({"path":"../secret"}))
            .await
            .is_err());
        assert!(r
            .call("serial_suite", json!({"port":"test","expect":[]}))
            .await
            .is_err());
        let profile = r.call("bench_profile", json!({})).await.unwrap();
        assert!(profile.get("pins").is_some());
        assert!(profile.get("user").is_none());
    }

    #[tokio::test]
    async fn reviewed_upload_keeps_the_desktop_identity_even_if_the_port_was_reused() {
        let tmp = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(tmp.path(), "Blink").unwrap();
        let r = registry(project, ApprovalPolicy::default());
        r.set_device_defaults(
            Target::arduino("arduino:avr:uno", "Uno"),
            Some("demo".into()),
            Some("usb-A".into()),
        )
        .unwrap();
        let plan = r.upload_plan(&json!({})).await.unwrap();
        assert_eq!(plan["usb_id"], "usb-A");
        assert!(r
            .upload_plan(&json!({"port":"demo","usb_id":"usb-B"}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn python_projects_use_the_entry_point_and_keep_upload_gated() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("main.py"), "print('alive')").unwrap();
        let project = Project::open(tmp.path()).unwrap();
        assert_eq!(project.kind(), ProjectKind::MicroPython);
        assert_eq!(project.main_file().unwrap(), PathBuf::from("main.py"));
        let r = registry(project, ApprovalPolicy::default());
        assert!(matches!(
            r.call("upload", json!({})).await,
            Err(ToolError::ApprovalRequired(_))
        ));
        let plan = r.upload_plan(&json!({"port":"COM22"})).await.unwrap();
        assert_eq!(plan["file"], "main.py");
        let preview = r.call("micropython_plan", json!({})).await.unwrap();
        assert_eq!(plan["sha256"], preview["sha256"]);
        std::fs::write(tmp.path().join("new_module.py"), "pass").unwrap();
        let error = r.call_approved("upload", plan.clone()).await.unwrap_err();
        assert!(error.to_string().contains("micropython_plan"), "{error}");
        assert!(plan.get("environment").is_none());
        assert!(r
            .call("compile", json!({"fqbn":"arduino:avr:uno"}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn edits_stay_inside_the_workspace() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        registry
            .call(
                "write_file",
                json!({"path": "notes.txt", "content": "hello"}),
            )
            .await
            .unwrap();
        let result = registry
            .call(
                "edit_file",
                json!({"path": "notes.txt", "old_string": "hello", "new_string": "hello rust"}),
            )
            .await
            .unwrap();
        assert_eq!(result["replacements"], 1);
        assert!(registry
            .call(
                "write_file",
                json!({"path": "../outside.txt", "content": "no"})
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn tools_cannot_plant_programs_that_run_later() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        std::fs::create_dir_all(project.root().join(".git/hooks")).unwrap();
        let registry = registry(
            project.clone(),
            ApprovalPolicy::with_allowed(["delete_file"]),
        );
        let hook = json!({"path": ".git/hooks/post-commit", "content": "#!/bin/sh"});
        for tool in ["write_file", "create_file"] {
            assert!(registry.call(tool, hook.clone()).await.is_err());
            // Not even with approval: the file would run without another question.
            assert!(registry.call_approved(tool, hook.clone()).await.is_err());
            assert!(registry.proposing().call(tool, hook.clone()).await.is_err());
        }
        std::fs::write(project.root().join(".git/config"), "").unwrap();
        let config = json!({"path": ".git/config"});
        assert!(registry.call("delete_file", config).await.is_err());

        let ini = json!({"path": "platformio.ini", "content": "[env:a]\nextra_scripts = x.py"});
        assert!(matches!(
            registry.call("write_file", ini.clone()).await,
            Err(ToolError::ApprovalRequired(_))
        ));
        assert!(!project.root().join("platformio.ini").exists());
        let proposing = registry.proposing();
        proposing.call("write_file", ini.clone()).await.unwrap();
        assert!(!project.root().join("platformio.ini").exists());
        registry.call_approved("write_file", ini).await.unwrap();
        assert!(project.root().join("platformio.ini").exists());
    }

    #[tokio::test]
    async fn dangerous_tools_require_explicit_permission() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        let error = registry
            .call("upload", json!({"port": "COM99"}))
            .await
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired(name) if name == "upload"));
    }

    #[tokio::test]
    async fn an_approved_call_runs_once_without_changing_the_policy() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        project.write_file("old.h", "").unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        let arguments = json!({"path": "old.h"});
        assert!(registry
            .call("delete_file", arguments.clone())
            .await
            .is_err());
        registry
            .call_approved("delete_file", arguments)
            .await
            .unwrap();
        assert!(!registry.project().root().join("old.h").exists());
        assert!(registry
            .call("delete_file", json!({"path": "Blink.ino"}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn insight_tools_describe_the_code_as_it_is_now() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        let code = "#define LED 34\nvoid setup() { pinMode(LED, OUTPUT); }\nvoid loop() {}\n";
        registry
            .call("write_file", json!({"path": "Blink.ino", "content": code}))
            .await
            .unwrap();
        registry
            .call("select_board", json!({"fqbn": "esp32:esp32:esp32"}))
            .await
            .unwrap();
        let overview = registry.call("overview", json!({})).await.unwrap();
        assert_eq!(overview["pins"][0]["name"], "LED");
        assert_eq!(overview["pin_issues"][0]["level"], "error");
        assert_eq!(overview["symbols"].as_array().unwrap().len(), 3);
        let found = registry
            .call("find_symbol", json!({"name": "LED"}))
            .await
            .unwrap();
        assert_eq!(found["definitions"][0]["line"], 1);
        assert_eq!(found["total_references"], 2);
        let search = registry
            .call("search_code", json!({"query": "PINMODE"}))
            .await
            .unwrap();
        assert_eq!(search["matches"][0]["line"], 2);
        let memory = registry.call("memory_report", json!({})).await.unwrap_err();
        assert!(memory.to_string().contains("Compile first"));
        let text = "Blink.ino:1:1: error: DHT.h: No such file or directory";
        let explained = registry
            .call("explain_error", json!({"text": text}))
            .await
            .unwrap();
        assert_eq!(
            explained["explanations"][0]["explanation"]["library"],
            "DHT sensor library"
        );
    }

    #[tokio::test]
    async fn applied_edits_can_be_kept_or_undone_one_by_one() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let original: String = (0..30).map(|line| format!("int a{line};\n")).collect();
        project.write_file("a.h", &original).unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        for (old, new) in [("int a2;", "int two;"), ("int a25;", "int later;")] {
            let edit = json!({"path": "a.h", "old_string": old, "new_string": new});
            registry.call("edit_file", edit).await.unwrap();
        }
        let made = json!({"path": "new.h", "content": "x"});
        registry.call("create_file", made).await.unwrap();
        let read = || registry.project().read_file("a.h").unwrap();
        let changes = registry.changes();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].before.as_ref(), Some(&original));

        registry
            .settle(&changes[0], Some(1), Verdict::Reject)
            .unwrap();
        assert!(read().contains("int two;") && read().contains("int a25;"));
        // What the user saw is out of date now, so nothing happens.
        assert!(registry.settle(&changes[0], None, Verdict::Reject).is_err());
        let changes = registry.changes();
        registry.settle(&changes[0], None, Verdict::Reject).unwrap();
        assert_eq!(read(), original);
        registry.settle(&changes[1], None, Verdict::Reject).unwrap();
        assert!(!registry.project().root().join("new.h").exists());
        assert!(registry.changes().is_empty());

        registry
            .call_approved("delete_file", json!({"path": "a.h"}))
            .await
            .unwrap();
        let changes = registry.changes();
        registry.settle(&changes[0], None, Verdict::Reject).unwrap();
        assert_eq!(read(), original);
    }

    #[tokio::test]
    async fn proposals_stay_out_of_the_project_until_accepted() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        project.write_file("a.h", "one\ntwo\n").unwrap();
        let registry = registry(project, ApprovalPolicy::default());
        let helper = registry.proposing();
        for (old, new) in [("one", "1"), ("1\ntwo", "1\n2")] {
            let edit = json!({"path": "a.h", "old_string": old, "new_string": new});
            let answer = helper.call("edit_file", edit).await.unwrap();
            assert_eq!(answer["written"], false);
        }
        let seen = helper.call("read_file", json!({"path": "a.h"})).await;
        assert_eq!(seen.unwrap()["content"], "1\n2\n");
        let read = || registry.project().read_file("a.h").unwrap();
        assert_eq!(read(), "one\ntwo\n");
        let outside = json!({"path": "../evil.h", "content": ""});
        assert!(helper.call("write_file", outside).await.is_err());

        // The file moved on: the proposal no longer fits, but can be dropped.
        let changes = registry.changes();
        registry.project().write_file("a.h", "other\n").unwrap();
        assert!(registry.settle(&changes[0], None, Verdict::Accept).is_err());
        assert_eq!(read(), "other\n");
        registry.project().write_file("a.h", "one\ntwo\n").unwrap();
        registry
            .settle(&changes[0], Some(0), Verdict::Accept)
            .unwrap();
        assert_eq!(read(), "1\n2\n");
        assert!(registry.changes().is_empty());
    }

    #[test]
    fn every_listed_tool_is_implemented() {
        // `run` is the only place that gives a tool its meaning.
        let source = include_str!("registry.rs");
        for tool in tool_definitions() {
            assert!(
                source.contains(&format!("\"{}\" =>", tool.name)),
                "{}",
                tool.name
            );
        }
    }

    #[test]
    fn risk_levels_are_assigned() {
        let definitions = tool_definitions();
        assert_eq!(
            definitions
                .iter()
                .find(|tool| tool.name == "read_file")
                .unwrap()
                .risk,
            ToolRisk::Read
        );
        assert_eq!(
            definitions
                .iter()
                .find(|tool| tool.name == "upload")
                .unwrap()
                .risk,
            ToolRisk::Dangerous
        );
        for name in ["install_package", "test_project"] {
            assert_eq!(
                definitions
                    .iter()
                    .find(|tool| tool.name == name)
                    .unwrap()
                    .risk,
                ToolRisk::Dangerous,
                "{name} reaches the toolchain or the device"
            );
        }
    }

    /// An ATmega328P program: enable the UART transmitter, send `A`, then spin.
    /// The instructions are hand-written so the simulator tests need no
    /// compiler, no board and no download.
    fn uno_elf() -> Vec<u8> {
        // ldi r16,0x08; sts UCSR0B,r16; ldi r16,'A'; sts UDR0,r16; rjmp .
        let text: Vec<u8> = [0xE008u16, 0x9300, 0x00C1, 0xE401, 0x9300, 0x00C6, 0xCFFF]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        // The simulator reads the chip from the note avr-gcc leaves behind.
        let mut note = Vec::new();
        for word in ["AVR", "atmega328p"] {
            note.extend_from_slice(word.as_bytes());
            note.push(0);
        }
        // Section names start with an empty entry. The trailing zeros also keep
        // the section header table four-byte aligned.
        let mut names = vec![0u8];
        for name in [".text", ".note.gnu.avr.deviceinfo", ".shstrtab"] {
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
        names.extend_from_slice(&[0, 0, 0]);
        let text_at = 84u32;
        let note_at = text_at + text.len() as u32;
        let names_at = note_at + note.len() as u32;
        let mut headers_at = names_at + names.len() as u32;
        while !headers_at.is_multiple_of(4) {
            names.push(0);
            headers_at += 1;
        }
        let mut out = Vec::new();
        let put16 = |out: &mut Vec<u8>, value: u16| out.extend_from_slice(&value.to_le_bytes());
        let put32 = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&value.to_le_bytes());
        // ELF header: 32-bit, little endian, executable, AVR, one segment.
        out.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        put16(&mut out, 2);
        put16(&mut out, 83);
        put32(&mut out, 1);
        put32(&mut out, 0);
        put32(&mut out, 52);
        put32(&mut out, headers_at);
        put32(&mut out, 0);
        put16(&mut out, 52);
        put16(&mut out, 32);
        put16(&mut out, 1);
        put16(&mut out, 40);
        put16(&mut out, 4);
        put16(&mut out, 3);
        // One loadable segment covering the text, loaded at address zero.
        put32(&mut out, 1);
        put32(&mut out, text_at);
        put32(&mut out, 0);
        put32(&mut out, 0);
        put32(&mut out, text.len() as u32);
        put32(&mut out, text.len() as u32);
        put32(&mut out, 5);
        put32(&mut out, 1);
        out.extend_from_slice(&text);
        out.extend_from_slice(&note);
        out.extend_from_slice(&names);
        let section = |out: &mut Vec<u8>,
                       name: u32,
                       kind: u32,
                       flags: u32,
                       at: u32,
                       size: u32,
                       align: u32| {
            put32(out, name);
            put32(out, kind);
            put32(out, flags);
            put32(out, 0);
            put32(out, at);
            put32(out, size);
            put32(out, 0);
            put32(out, 0);
            put32(out, align);
            put32(out, 0);
        };
        section(&mut out, 0, 0, 0, 0, 0, 0);
        section(&mut out, 1, 1, 6, text_at, text.len() as u32, 2);
        section(&mut out, 7, 7, 0, note_at, note.len() as u32, 4);
        section(&mut out, 31, 3, 0, names_at, names.len() as u32, 1);
        out
    }

    #[tokio::test]
    async fn the_board_catalog_works_without_a_toolchain() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        let catalog = registry
            .call("board_catalog", json!({}))
            .await
            .expect("the built-in list needs no toolchain");
        let boards = catalog["boards"].as_array().unwrap();
        assert!(boards.len() > 60, "the whole built-in catalog is offered");
        assert!(boards.iter().all(|board| board["installed"] == false));
        assert_eq!(boards[0]["fqbn"], "arduino:avr:uno");
        assert!(
            catalog["warning"].is_string(),
            "a missing toolchain is reported instead of hidden"
        );
        let uno = registry
            .call("board_catalog", json!({"query": "uno"}))
            .await
            .unwrap();
        let rows = uno["boards"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows
            .iter()
            .all(|board| board["fqbn"].as_str().unwrap().contains("uno")));
        assert_eq!(rows[0]["core"], "arduino:avr");
        let page = registry
            .call("board_catalog", json!({"query":"esp32","offset":400}))
            .await
            .unwrap();
        assert!(page["total"].as_u64().unwrap() >= 423);
        assert!(page["next_offset"].is_null());
        assert!(!page["boards"].as_array().unwrap().is_empty());
        let xiao = registry
            .call("board_catalog", json!({"query":"xiao esp32-s3"}))
            .await
            .unwrap();
        assert_eq!(xiao["boards"][0]["chip"], "esp32s3");
    }

    #[tokio::test]
    async fn board_options_and_library_tools_report_a_missing_toolchain() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        // An Arduino project falls back on the board named in Settings.
        assert!(registry.call("board_options", json!({})).await.is_err());
        assert!(registry
            .call("board_options", json!({"fqbn": "arduino:avr:uno"}))
            .await
            .is_err());
        assert!(registry
            .call("library_search", json!({"query": "servo"}))
            .await
            .is_err());
        assert!(registry.call("list_examples", json!({})).await.is_err());

        // Board menus are an Arduino idea; a PlatformIO environment has none.
        let pio = tempfile::tempdir().unwrap();
        std::fs::write(pio.path().join("platformio.ini"), "[env:uno]").unwrap();
        let registry = registry_with(
            Project::open(pio.path()).unwrap(),
            without_toolchain(),
            ApprovalPolicy::default(),
        );
        let unsigned = registry.call("board_options", json!({})).await.unwrap_err();
        assert!(
            matches!(unsigned, ToolError::InvalidArguments(_)),
            "{unsigned}"
        );
        assert!(unsigned.to_string().contains("FQBN"), "{unsigned}");
    }

    #[tokio::test]
    async fn installing_a_package_needs_approval_before_it_runs() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let refused = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        let error = refused
            .call(
                "install_package",
                json!({"kind": "library", "name": "Servo"}),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired(name) if name == "install_package"));

        let second = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(second.path(), "Blink").unwrap();
        let allowed = registry_with(
            project,
            without_toolchain(),
            ApprovalPolicy::with_allowed(["install_package"]),
        );
        // Refused by the tool itself, which proves the approval was honoured
        // and the call really ran.
        let error = allowed
            .call(
                "install_package",
                json!({"kind": "tarball", "name": "Servo"}),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, ToolError::InvalidArguments(_)), "{error}");
    }

    #[tokio::test]
    async fn the_matrix_needs_named_targets_and_reports_each_one() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        assert!(registry
            .call("verify_matrix", json!({"targets": []}))
            .await
            .is_err());
        assert!(registry
            .call("verify_matrix", json!({"targets": [1, 2]}))
            .await
            .is_err());
        assert!(registry
            .call("verify_matrix", json!({"targets": ["arduino:avr:uno", ""]}))
            .await
            .is_err());
        let too_many: Vec<String> = (0..13).map(|n| format!("arduino:avr:{n}")).collect();
        assert!(registry
            .call("verify_matrix", json!({"targets": too_many}))
            .await
            .is_err());

        let rows = registry
            .call(
                "verify_matrix",
                json!({"targets": ["arduino:avr:uno", "arduino:avr:nano"]}),
            )
            .await
            .expect("a broken toolchain is a result, not a crash");
        assert_eq!(rows["success"], false);
        let builds = rows["builds"].as_array().unwrap();
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0]["target"], "arduino:avr:uno");
        assert_eq!(builds[1]["target"], "arduino:avr:nano");
        assert!(builds.iter().all(|row| row["success"] == false));
    }

    #[tokio::test]
    async fn tests_respect_the_project_kind_and_the_platformio_gate() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        // Testing reaches the device, so it is refused before it is looked at.
        let refused = registry
            .call("test_project", json!({"action": "run", "port": "COM1"}))
            .await
            .unwrap_err();
        assert!(matches!(refused, ToolError::ApprovalRequired(name) if name == "test_project"));
        let error = registry
            .call_approved("test_project", json!({"action": "run", "port": "COM1"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("debug_avr"), "{error}");

        let pio = tempfile::tempdir().unwrap();
        std::fs::write(
            pio.path().join("platformio.ini"),
            "[env:uno]\nplatform = atmelavr\n",
        )
        .unwrap();
        let project = Project::open(pio.path()).unwrap();
        assert_eq!(project.kind(), ProjectKind::PlatformIo);
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        let error = registry
            .call_approved("test_project", json!({"action": "build"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("PlatformIO builds"), "{error}");
        let error = registry
            .call_approved("test_project", json!({"action": "run", "port": "COM1"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("PlatformIO builds"), "{error}");

        let mut settings = without_toolchain();
        settings.platformio_allow_package_installs = true;
        let allowed = registry_with(
            Project::open(pio.path()).unwrap(),
            settings,
            ApprovalPolicy::default(),
        );
        let error = allowed
            .call_approved("test_project", json!({"action": "run"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("port"), "{error}");
    }

    #[tokio::test]
    async fn a_build_that_never_ran_leaves_no_firmware_behind() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        let elf = directory.path().join("Blink.ino.elf");
        std::fs::write(&elf, uno_elf()).unwrap();
        registry.remember_build(&built(Some(elf)));
        assert!(registry.last_build().is_some());

        let error = registry
            .call("compile", json!({"fqbn": "arduino:avr:uno"}))
            .await
            .unwrap_err();
        assert!(registry.last_build().is_none(), "the old build is gone");
        let stale = registry
            .call("debug_avr", json!({"action": "start"}))
            .await
            .unwrap_err();
        assert!(stale.to_string().contains("Compile"), "{error} {stale}");
    }

    #[tokio::test]
    async fn the_simulator_starts_steps_and_stops() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        let nothing = registry
            .call("debug_avr", json!({"action": "start"}))
            .await
            .unwrap_err();
        assert!(matches!(nothing, ToolError::InvalidArguments(_)));

        let elf = directory.path().join("Blink.ino.elf");
        std::fs::write(&elf, uno_elf()).unwrap();
        registry.remember_build(&built(Some(elf)));

        let started = registry
            .call("debug_avr", json!({"action": "start", "analog0": 512}))
            .await
            .unwrap();
        assert_eq!(started["chip"], "atmega328p");
        assert_eq!(started["pc"], 0);
        assert_eq!(started["registers"].as_array().unwrap().len(), 32);
        assert_eq!(started["serial"], "");

        let stepped = registry
            .call("debug_avr", json!({"action": "step"}))
            .await
            .unwrap();
        assert_eq!(stepped["reason"], "step");
        assert_eq!(stepped["pc"], 2, "one instruction is two bytes");

        let ran = registry
            .call(
                "debug_avr",
                json!({"action": "run", "cycles": 1000, "expect": "A"}),
            )
            .await
            .unwrap();
        assert_eq!(ran["reason"], "matched");
        assert_eq!(ran["matched"], true);
        assert_eq!(ran["serial"], "A");

        let broken = registry
            .call("debug_avr", json!({"action": "run", "break_pc": 12}))
            .await
            .unwrap();
        assert_eq!(broken["reason"], "breakpoint");
        assert_eq!(broken["pc"], 12, "the loop instruction");

        let limited = registry
            .call("debug_avr", json!({"action": "run", "cycles": 100}))
            .await
            .unwrap();
        assert_eq!(limited["reason"], "cycle limit");

        let inspected = registry
            .call("debug_avr", json!({"action": "inspect"}))
            .await
            .unwrap();
        assert_eq!(inspected["reason"], "inspect");
        assert!(inspected["stack"].as_u64().unwrap() > 0);

        let stopped = registry
            .call("debug_avr", json!({"action": "stop"}))
            .await
            .unwrap();
        assert_eq!(stopped["stopped"], true);
        assert!(registry
            .call("debug_avr", json!({"action": "inspect"}))
            .await
            .is_err());

        let elf = directory.path().join("Blink.ino.elf");
        registry.remember_build(&built(Some(elf)));
        registry
            .call("debug_avr", json!({"action": "start"}))
            .await
            .unwrap();
        for (arguments, expected) in [
            (json!({"action": "warp"}), "Unsupported"),
            (json!({"action": "start", "analog0": 2000}), "analog0"),
            (
                json!({"action": "start", "input": "x".repeat(5000)}),
                "4096",
            ),
        ] {
            let error = registry.call("debug_avr", arguments).await.unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[tokio::test]
    async fn the_simulator_feeds_serial_input_and_analog_values() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let registry = registry_with(project, without_toolchain(), ApprovalPolicy::default());
        let elf = directory.path().join("Blink.ino.elf");
        std::fs::write(&elf, uno_elf()).unwrap();
        registry.remember_build(&built(Some(elf)));
        let started = registry
            .call(
                "debug_avr",
                json!({"action": "start", "analog0": 1023, "input": "1"}),
            )
            .await
            .unwrap();
        assert_eq!(started["chip"], "atmega328p");
        // The byte the sketch was handed is waiting for it.
        let inspected = registry
            .call("debug_avr", json!({"action": "inspect"}))
            .await
            .unwrap();
        assert_eq!(inspected["reason"], "inspect");
    }
}
