use std::path::{Path, PathBuf};

use async_trait::async_trait;
use kiln_core::{JobHandle, JobStatus};
use kiln_project::{Project, ProjectKind};
use serde_json::Value;

use crate::{
    collect_artifacts, parse_diagnostics, parse_size_report, run_capture, run_streaming,
    validate_build_dir, BackendId, BuildBackend, BuildError, BuildRequest, BuildResult,
    CommandSpec, CompileDatabase, DiscoveredPort, ProcessResult, Result, Target, UploadRequest,
};

/// A sketch that comes with a library.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Example {
    pub library: String,
    pub name: String,
    pub path: PathBuf,
}

fn parse_examples(answer: &Value) -> Vec<Example> {
    let libraries = answer["examples"].as_array().into_iter().flatten();
    let mut found: Vec<Example> = libraries
        .flat_map(|entry| {
            let library = &entry["library"];
            let name = library["name"].as_str().unwrap_or_default();
            let examples = library["examples"].as_array().into_iter().flatten();
            examples.filter_map(move |path| {
                let path = PathBuf::from(path.as_str()?);
                Some(Example {
                    library: name.to_owned(),
                    name: path.file_name()?.to_string_lossy().into_owned(),
                    path,
                })
            })
        })
        .collect();
    found.sort_by_key(|e| (e.library.to_lowercase(), e.name.to_lowercase()));
    found
}

/// Only profiles created by Kiln opt into the board mismatch guard.
pub fn locked_board(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("sketch.yaml")).ok()?;
    let mut lines = text.lines();
    if lines.next()? != "# Kiln pinned build" {
        return None;
    }
    lines.find_map(|l| l.trim().strip_prefix("fqbn: ").map(str::to_owned))
}

/// The esp32 prelink hook, rewritten so it survives a path with a space.
///
/// The core names the script straight after `cmd /c`, and cmd ends the command
/// at the first space, so `C:\Users\Ada Lovelace\...\configure_link_libs.cmd`
/// runs as `C:\Users\Ada` and the build stops with "is not recognized". `call`
/// makes cmd read the quoted path as one piece. The script takes the build path
/// and the SDK path as arguments, which are already quoted in the recipe and
/// stay so.
pub const ESP32_LINK_LIBS: &str =
    r#"cmd /d /c call "{runtime.platform.path}\tools\configure_link_libs.cmd""#;

/// Whether this board is one of the esp32 cores that invoke the hook above.
fn esp32_platform(fqbn: &str) -> bool {
    let mut parts = fqbn.split(':');
    let package = parts.next().unwrap_or_default();
    let architecture = parts.next().unwrap_or_default();
    // `esp32:esp32` is the Espressif core; `arduino:esp32` is the Arduino Nano
    // ESP32, which shares the hook. Neither is read by any other platform.
    architecture == "esp32" && matches!(package, "esp32" | "arduino")
}

/// The build properties a platform needs before it can compile on this host.
///
/// Only Windows needs the rewrite, and only the esp32 cores read it, so the
/// AVR, mbed, Renesas and PlatformIO paths are untouched.
pub fn platform_properties(fqbn: &str) -> &'static [(&'static str, &'static str)] {
    const PROPERTIES: &[(&str, &str)] = &[
        ("tools.configure_link_libs.cmd", ESP32_LINK_LIBS),
        // The core also ships a Windows variant of the property, and which one
        // wins depends on the CLI version, so both carry the same command.
        ("tools.configure_link_libs.cmd.windows", ESP32_LINK_LIBS),
    ];
    if cfg!(windows) && esp32_platform(fqbn) {
        PROPERTIES
    } else {
        &[]
    }
}

/// Add the build properties this board needs, leaving the command as it was
/// otherwise. Every compile goes through here so a pinned build, an agent call
/// and the GUI build cannot disagree.
pub fn with_platform_properties(mut command: CommandSpec, fqbn: &str) -> CommandSpec {
    for (property, value) in platform_properties(fqbn) {
        command = command
            .arg("--build-property")
            .arg(format!("{property}={value}"));
    }
    command
}

/// Arduino CLI adapter. The CLI owns cores, tools, preprocessing and uploaders.
#[derive(Clone, Debug)]
pub struct ArduinoBackend {
    cli: PathBuf,
    additional_urls: Vec<String>,
}

impl ArduinoBackend {
    pub fn new(cli: PathBuf, additional_urls: Vec<String>) -> Self {
        Self {
            cli,
            additional_urls,
        }
    }

    pub(crate) fn add_index(&mut self, url: &str) {
        if !self.additional_urls.iter().any(|u| u == url) {
            self.additional_urls.push(url.into());
        }
    }
    pub fn cli(&self) -> &Path {
        &self.cli
    }

    /// The examples of installed libraries, for one board if it is given.
    pub async fn examples(&self, fqbn: Option<&str>) -> Result<Vec<Example>> {
        let mut command = self.command("lib").args(["examples", "--json"]);
        if let Some(fqbn) = fqbn {
            command = command.arg("--fqbn").arg(fqbn);
        }
        let result = run_capture(&command).await?;
        if !result.success {
            return Err(BuildError::Backend(result.output));
        }
        let start = result.output.find('{').unwrap_or_default();
        let mut found = serde_json::Deserializer::from_str(&result.output[start..]).into_iter();
        Ok(parse_examples(
            &found.next().transpose()?.unwrap_or_default(),
        ))
    }

    pub(crate) fn command(&self, subcommand: &str) -> CommandSpec {
        let mut command = CommandSpec::new(&self.cli)
            .arg(subcommand)
            .arg("--no-color");
        if !self.additional_urls.is_empty() {
            command = command
                .arg("--additional-urls")
                .arg(self.additional_urls.join(","));
        }
        command
    }

    pub async fn ports(&self) -> Result<Vec<DiscoveredPort>> {
        let result = run_capture(&self.command("board").arg("list").arg("--json")).await?;
        if !result.success {
            return Err(BuildError::Backend(result.output));
        }
        let value: Value = serde_json::from_str(&result.output)?;
        Ok(parse_ports(&value))
    }

    async fn build_inner(&self, request: BuildRequest, job: JobHandle) -> Result<BuildResult> {
        validate_build_dir(&request)?;
        let _lock = crate::backend::project_lock(&request.project_root)?;
        if let Some(board) = locked_board(&request.project_root) {
            if board != fqbn(&request.target)? {
                return Err(BuildError::InvalidRequest(format!(
                    "This project pins {board}. Select it or update sketch.yaml."
                )));
            }
        }
        let fqbn = fqbn(&request.target)?;
        crate::database::own_folder(&request.project_root)?;
        tokio::fs::create_dir_all(&request.build_dir).await?;
        let avr = fqbn.split(':').nth(1) == Some("avr");
        let mut command = self
            .command("compile")
            .arg("--fqbn")
            .arg(&fqbn)
            .arg("--build-path")
            .arg(path_arg(&request.build_dir))
            .arg("--warnings")
            .arg(&request.warnings);
        command = with_platform_properties(command, &fqbn);
        command = command.secret_headers(request.secret_include.as_deref())?;
        if request.verbose {
            command = command.arg("--verbose");
        }
        if request.jobs > 0 {
            command = command.arg("--jobs").arg(request.jobs.to_string());
        }
        if request.clean {
            command = command.arg("--clean");
        }
        if request.export_binaries {
            command = command.arg("--export-binaries");
        }
        if request.optimize_for_debug {
            command = command.arg("--optimize-for-debug");
            if avr {
                // The AVR core has no settings for that option. The last flag
                // of a kind counts, and these come after the core's own.
                for (tool, flags) in [
                    ("c", "-Og -g3 -fno-lto"),
                    ("cpp", "-Og -g3 -fno-lto"),
                    ("c.elf", "-fno-lto"),
                ] {
                    command = command
                        .arg("--build-property")
                        .arg(format!("compiler.{tool}.extra_flags={flags}"));
                }
            }
        }
        command = command.arg(path_arg(&request.project_root));
        let cancellation = job.cancellation();
        let mut process = run_streaming(&command, Some(job.clone()), cancellation.clone()).await?;
        if request.upload && process.success {
            if cancellation.is_cancelled() {
                return Err(BuildError::Cancelled);
            }
            // Recheck the approved USB identity after compilation, just before the vendor uploader.
            let uploaded = self
                .upload_inner(UploadRequest::from_build(&request), job)
                .await?;
            process.success = uploaded.success;
            process.duration += uploaded.duration;
            process.output.push_str("\n--- Upload ---\n");
            process.output.push_str(&uploaded.output);
        }
        Ok(result_from_process(process, request.build_dir))
    }

    async fn upload_inner(&self, request: UploadRequest, job: JobHandle) -> Result<BuildResult> {
        let _lease = request
            .port
            .as_deref()
            .map(kiln_serial::identity::reserve)
            .transpose()
            .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
        kiln_serial::identity::confirm(
            request.port.as_deref().unwrap_or_default(),
            request.usb_id.as_deref(),
        )
        .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
        if !request.build_dir.is_dir() {
            return Err(BuildError::InvalidRequest(
                "no compiled binaries found; compile the sketch before uploading".into(),
            ));
        }
        let fqbn = fqbn(&request.target)?;
        let mut command = self
            .command("upload")
            .arg("--fqbn")
            .arg(fqbn)
            .arg("--input-dir")
            .arg(path_arg(&request.build_dir));
        if let Some(port) = &request.port {
            command = command.arg("--port").arg(port);
        }
        if let Some(programmer) = &request.programmer {
            command = command.arg("--programmer").arg(programmer);
        }
        if request.verify {
            command = command.arg("--verify");
        }
        if request.verbose {
            command = command.arg("--verbose");
        }
        command = command.arg(path_arg(&request.project_root));
        let cancellation = job.cancellation();
        let process = run_streaming(&command, Some(job), cancellation).await?;
        Ok(result_from_process(process, request.build_dir))
    }
}

#[async_trait]
impl BuildBackend for ArduinoBackend {
    fn id(&self) -> BackendId {
        BackendId::Arduino
    }

    async fn version(&self) -> Result<String> {
        crate::process::tool_version(CommandSpec::new(&self.cli).arg("version")).await
    }

    async fn detect(&self, root: &Path) -> Option<ProjectKind> {
        root.read_dir()
            .ok()?
            .flatten()
            .any(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "ino")
            })
            .then_some(ProjectKind::Arduino)
    }

    async fn targets(&self, _root: &Path) -> Result<Vec<Target>> {
        let json = crate::process::capture_json(&self.command("board").args(["listall", "--json"]))
            .await?;
        let mut targets = visible_targets(&json)?;
        targets.sort_by(|left, right| left.name.cmp(&right.name));
        targets.dedup_by(|left, right| left.id == right.id);
        Ok(targets)
    }

    async fn build(&self, request: BuildRequest, job: JobHandle) -> Result<BuildResult> {
        let result = self.build_inner(request, job.clone()).await;
        finish_job(&job, &result);
        result
    }

    async fn upload(&self, request: UploadRequest, job: JobHandle) -> Result<BuildResult> {
        let result = match crate::backend::project_lock(&request.project_root) {
            Ok(_guard) => self.upload_inner(request, job.clone()).await,
            Err(e) => Err(e),
        };
        finish_job(&job, &result);
        result
    }

    async fn clean(&self, project: &Project, _target: &Target) -> Result<()> {
        let build_dir = crate::types::work_folder(project.root()).join("build");
        match tokio::fs::remove_dir_all(&build_dir).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    async fn compile_db(&self, request: &BuildRequest) -> Result<CompileDatabase> {
        validate_build_dir(request)?;
        let fqbn = fqbn(&request.target)?;
        crate::database::own_folder(&request.project_root)?;
        tokio::fs::create_dir_all(&request.build_dir).await?;
        let command = self
            .command("compile")
            .arg("--fqbn")
            .arg(fqbn)
            .arg("--build-path")
            .arg(path_arg(&request.build_dir))
            .arg("--only-compilation-database")
            .arg(path_arg(&request.project_root));
        let result = run_capture(&command).await?;
        if !result.success {
            return Err(BuildError::Backend(result.output));
        }
        let commands = request.build_dir.join("compile_commands.json");
        let commands: Value = serde_json::from_slice(&tokio::fs::read(commands).await?)?;
        let entries = crate::database::from_arduino(&request.project_root, &commands);
        crate::database::write(&request.build_dir.join("edited"), &entries)
    }
}

pub(crate) fn finish_job(job: &JobHandle, result: &Result<BuildResult>) {
    match result {
        Ok(build) if build.success => job.finish(JobStatus::Succeeded, None),
        Ok(build) => job.finish(
            JobStatus::Failed,
            Some(format!(
                "tool exited with status {}",
                if build.success { "0" } else { "non-zero" }
            )),
        ),
        Err(BuildError::Cancelled) => job.finish(JobStatus::Cancelled, None),
        Err(error) => job.finish(JobStatus::Failed, Some(error.to_string())),
    }
}

fn fqbn(target: &Target) -> Result<String> {
    target
        .fqbn
        .clone()
        .filter(|fqbn| !fqbn.trim().is_empty())
        .ok_or_else(|| {
            BuildError::InvalidRequest("select an Arduino FQBN, for example arduino:avr:uno".into())
        })
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn result_from_process(process: ProcessResult, build_dir: PathBuf) -> BuildResult {
    let diagnostics = parse_diagnostics(&process.output);
    let size = parse_size_report(&process.output);
    let artifacts = collect_artifacts(&build_dir);
    BuildResult {
        success: process.success,
        output: process.output,
        diagnostics,
        artifacts,
        build_dir,
        duration: process.duration,
        size,
    }
}

fn visible_targets(json: &[u8]) -> Result<Vec<Target>> {
    // Nested platform.release.boards includes hidden entries and is repeated
    // on every row. Deserialize only the CLI's top-level, selectable boards.
    #[derive(serde::Deserialize)]
    struct Listing {
        #[serde(default)]
        boards: Vec<Board>,
    }
    #[derive(serde::Deserialize)]
    struct Board {
        fqbn: String,
        #[serde(alias = "board")]
        name: Option<String>,
    }
    let boards = if json.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
        serde_json::from_slice::<Vec<Board>>(json)?
    } else {
        serde_json::from_slice::<Listing>(json)?.boards
    };
    Ok(boards
        .into_iter()
        .map(|b| {
            let name = b.name.unwrap_or_else(|| b.fqbn.clone());
            Target::arduino(b.fqbn, name)
        })
        .collect())
}

#[test]
fn hidden_boards_in_release_metadata_are_not_selectable() {
    let listing = br#"{"boards":[{"name":"C3","fqbn":"esp32:esp32:esp32c3",
        "platform":{"release":{"boards":[{"fqbn":"esp32:esp32:esp32c2"}]}}}]}"#;
    let visible = visible_targets(listing).unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, "esp32:esp32:esp32c3");
    assert!(visible_targets(b"{}").unwrap().is_empty());
}

fn parse_ports(value: &Value) -> Vec<DiscoveredPort> {
    value
        .get("detected_ports")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|port| {
            let address = port
                .get("address")
                .or_else(|| port.get("port"))
                .and_then(Value::as_str)?;
            Some(DiscoveredPort {
                address: address.to_string(),
                label: port
                    .get("label")
                    .or_else(|| port.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or(address)
                    .to_string(),
                protocol: port
                    .get("protocol")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_are_listed_by_library() {
        let answer = serde_json::json!({"examples": [
            {"library": {"name": "Wire", "examples": ["/l/Wire/examples/scan"]}},
            {"library": {"name": "Servo", "examples": ["/l/Sweep", "/l/Knob"]}},
            {"library": {"name": "Empty"}}
        ]});
        let names: Vec<_> = parse_examples(&answer)
            .into_iter()
            .map(|example| format!("{} {}", example.library, example.name))
            .collect();
        assert_eq!(names, ["Servo Knob", "Servo Sweep", "Wire scan"]);
    }

    #[test]
    fn the_esp32_hook_is_rewritten_on_windows() {
        let properties = platform_properties("esp32:esp32:esp32:UploadSpeed=115200");
        if !cfg!(windows) {
            assert!(properties.is_empty(), "{properties:?}");
            return;
        }
        assert_eq!(
            properties.to_vec(),
            vec![
                ("tools.configure_link_libs.cmd", ESP32_LINK_LIBS),
                ("tools.configure_link_libs.cmd.windows", ESP32_LINK_LIBS),
            ]
        );
        // The Nano ESP32 is a different package with the same hook.
        assert!(!platform_properties("arduino:esp32:nano_nora").is_empty());
    }

    #[test]
    fn other_platforms_keep_their_command() {
        for fqbn in [
            "arduino:avr:uno",
            "arduino:mbed_nano:nanorp2040connect",
            "arduino:renesas_uno:unor4wifi",
        ] {
            let command = with_platform_properties(CommandSpec::new("arduino-cli"), fqbn);
            assert!(command.args.is_empty(), "{fqbn} gained {:?}", command.args);
        }
    }

    #[test]
    fn the_esp32_property_keeps_its_quotes_and_placeholder() {
        if !cfg!(windows) {
            return;
        }
        let command =
            with_platform_properties(CommandSpec::new("arduino-cli"), "esp32:esp32:esp32cam");
        assert_eq!(
            command.args,
            [
                "--build-property",
                r#"tools.configure_link_libs.cmd=cmd /d /c call "{runtime.platform.path}\tools\configure_link_libs.cmd""#,
                "--build-property",
                r#"tools.configure_link_libs.cmd.windows=cmd /d /c call "{runtime.platform.path}\tools\configure_link_libs.cmd""#,
            ]
        );
    }

    #[tokio::test]
    #[ignore = "needs arduino-cli with the AVR core"]
    async fn the_board_package_has_examples() {
        let backend = ArduinoBackend::new("arduino-cli".into(), Vec::new());
        let found = backend.examples(Some("arduino:avr:uno")).await.unwrap();
        let wire = found.iter().find(|example| example.library == "Wire");
        assert!(wire.unwrap().path.is_dir());
    }
}

#[tokio::test]
async fn upload_only_runs_after_success_and_checks_device_again() {
    use kiln_core::{EventBus, JobKind, JobManager};
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    // Build a private stand-in, so this test cannot reach a real uploader.
    let stub = root.join("vendor.rs");
    let executable = root.join(format!("vendor tool{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &stub,
        r#"
        use std::{fs,path::Path};
        fn main(){
            let args:Vec<_>=std::env::args().collect();
            let root=Path::new(args.last().unwrap());
            if args[1]=="compile" {
                assert!(!args.iter().any(|a|a=="--upload"));
                if root.join("fail").exists(){std::process::exit(1);}
                fs::write(root.join("compiled"),"ok").unwrap();
            }else{
                assert_eq!(args[1],"upload");
                assert!(root.join("compiled").exists());
                assert!(args.iter().any(|a|a=="--verify"));
                assert!(args.iter().any(|a|a=="--input-dir"));
                assert!(args.windows(2).any(|pair|pair==["--port","dummy"]));
                fs::write(root.join("flashed"),"ok").unwrap();
            }
        }
    "#,
    )
    .unwrap();
    let status = std::process::Command::new("rustc")
        .arg(&stub)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap();
    assert!(status.success());
    let backend = ArduinoBackend::new(executable, vec![]);
    let mut request = BuildRequest::new(root.clone(), Target::arduino("arduino:avr:uno", "Uno"));
    request.upload = true;
    request.verify_upload = true;
    request.port = Some("dummy".into());
    let job = || JobManager::new(EventBus::default()).start(JobKind::Upload);
    std::fs::write(root.join("fail"), "").unwrap();
    assert!(!backend.build(request.clone(), job()).await.unwrap().success);
    assert!(!root.join("flashed").exists());
    std::fs::remove_file(root.join("fail")).unwrap();
    request.usb_id = Some("missing-device".into());
    assert!(backend.build(request.clone(), job()).await.is_err());
    assert!(root.join("compiled").exists() && !root.join("flashed").exists());
    request.usb_id = None;
    assert!(backend.build(request, job()).await.unwrap().success);
    assert!(root.join("flashed").exists());
}
