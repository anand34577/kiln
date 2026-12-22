use std::path::{Path, PathBuf};

use async_trait::async_trait;
use kiln_core::{JobHandle, JobStatus};
use kiln_project::{Project, ProjectKind};
use serde_json::Value;

use crate::{
    collect_artifacts, parse_diagnostics, parse_size_report, run_capture, run_streaming, BackendId,
    BuildBackend, BuildError, BuildRequest, BuildResult, CommandSpec, CompileDatabase,
    DiscoveredPort, ProcessResult, Result, Target, UploadRequest,
};

mod recovery;
pub use recovery::RecoveryRecipe;

/// PlatformIO Core adapter. Python and PlatformIO remain external prerequisites.
#[derive(Clone, Debug)]
pub struct PlatformIoBackend {
    pio: PathBuf,
    allow_package_installs: bool,
}

impl PlatformIoBackend {
    pub fn new(pio: PathBuf, allow_package_installs: bool) -> Self {
        Self {
            pio,
            allow_package_installs,
        }
    }

    fn ensure_package_installs_allowed(&self) -> Result<()> {
        if self.allow_package_installs {
            return Ok(());
        }
        Err(BuildError::InvalidRequest(
            "PlatformIO builds are blocked because pio may download platforms, toolchains, and libraries into your user profile. Review platformio.ini, then turn on \"Allow PlatformIO builds\" in Preferences".into(),
        ))
    }

    fn command(&self, subcommand: &str, root: &Path) -> CommandSpec {
        CommandSpec::new(&self.pio)
            .arg(subcommand)
            .arg("--project-dir")
            .arg(path_arg(root))
            .env("PYTHONIOENCODING", "utf-8")
            .env("PLATFORMIO_CALLER", "kiln")
    }

    pub async fn ports(&self) -> Result<Vec<DiscoveredPort>> {
        let command = CommandSpec::new(&self.pio)
            .args(["device", "list", "--json-output"])
            .env("PYTHONIOENCODING", "utf-8");
        let result = run_capture(&command).await?;
        if !result.success {
            return Err(BuildError::Backend(result.output));
        }
        let value: Value = serde_json::from_str(&result.output)?;
        Ok(value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|port| {
                let address = port
                    .get("port")
                    .or_else(|| port.get("address"))
                    .and_then(Value::as_str)?;
                Some(DiscoveredPort {
                    address: address.to_string(),
                    label: port
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or(address)
                        .to_string(),
                    protocol: None,
                })
            })
            .collect())
    }

    async fn build_inner(&self, request: BuildRequest, job: JobHandle) -> Result<BuildResult> {
        self.ensure_package_installs_allowed()?;
        let _guard = crate::backend::project_lock(&request.project_root)?;
        let environment = environment(&request.target)?;
        let config = std::fs::read(request.project_root.join("platformio.ini"))?;
        let debug_dir = request.project_root.join(".pio").join("kiln-debug");
        let result_dir = if request.optimize_for_debug {
            debug_dir.join(&environment)
        } else {
            platformio_build_dir(&request.project_root, &environment)
        };
        if request.clean {
            let clean_command = self
                .command("run", &request.project_root)
                .arg("--environment")
                .arg(&environment)
                .arg("--target")
                .arg("clean");
            let clean =
                run_streaming(&clean_command, Some(job.clone()), job.cancellation()).await?;
            if !clean.success {
                return Ok(result_from_process(clean, result_dir));
            }
        }
        let mut command = self
            .command("run", &request.project_root)
            .arg("--environment")
            .arg(environment);
        if request.optimize_for_debug {
            // Through the environment, so platformio.ini stays as it is.
            let added = |name: &str, flags: &str| {
                let own = std::env::var(name).unwrap_or_default();
                format!("{own} {flags}").trim().to_owned()
            };
            command = command
                .env("PLATFORMIO_BUILD_DIR", path_arg(&debug_dir))
                .env(
                    "PLATFORMIO_BUILD_FLAGS",
                    added("PLATFORMIO_BUILD_FLAGS", "-Og -g3"),
                )
                .env(
                    "PLATFORMIO_BUILD_UNFLAGS",
                    added("PLATFORMIO_BUILD_UNFLAGS", "-Os -flto"),
                );
        }
        command = command.secret_headers(request.secret_include.as_deref())?;
        if request.verbose {
            command = command.arg("--verbose");
        }
        let _lease = request
            .port
            .as_deref()
            .filter(|_| request.upload)
            .map(kiln_serial::identity::reserve)
            .transpose()
            .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
        if request.upload {
            kiln_serial::identity::confirm(
                request.port.as_deref().unwrap_or_default(),
                request.usb_id.as_deref(),
            )
            .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
            command = command.arg("--target").arg("upload");
            if let Some(port) = &request.port {
                command = command.arg("--upload-port").arg(port);
            }
        }
        let process = run_streaming(&command, Some(job.clone()), job.cancellation()).await?;
        if process.success && std::fs::read(request.project_root.join("platformio.ini"))? != config
        {
            return Err(BuildError::InvalidRequest("platformio.ini changed while the command ran. Check the device if uploading. Verify again before archiving.".into()));
        }
        Ok(result_from_process(process, result_dir))
    }

    fn recovery_command(&self, root: &Path, env: &str) -> CommandSpec {
        self.command("run", root)
            .cwd(root)
            .env("PLATFORMIO_BUILD_DIR", path_arg(&root.join(".pio/build")))
            .args([
                "--environment",
                env,
                "--disable-auto-clean",
                "--target",
                "nobuild",
            ])
    }

    async fn upload_inner(&self, request: UploadRequest, job: JobHandle) -> Result<BuildResult> {
        self.ensure_package_installs_allowed()?;
        let _lock = crate::backend::project_lock(&request.project_root)?;
        let env = environment(&request.target)?;
        let recipe = RecoveryRecipe::read(&request.project_root, &env)?;
        if request.recipe.as_ref() != Some(&recipe) {
            return Err(BuildError::InvalidRequest(
                "PlatformIO configuration changed. Inspect the release again.".into(),
            ));
        }
        let port = request
            .port
            .as_deref()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| BuildError::InvalidRequest("Choose an upload port".into()))?;
        let isolated = tempfile::tempdir()?;
        let result_dir = recipe.stage(isolated.path(), &request.build_dir)?;
        let mut command = self.recovery_command(isolated.path(), &env).args([
            "--target",
            "upload",
            "--upload-port",
            port,
        ]);
        let _lease = kiln_serial::identity::reserve(port)
            .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
        kiln_serial::identity::confirm(port, request.usb_id.as_deref())
            .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
        if request.verbose {
            command = command.arg("--verbose");
        }
        let process = run_streaming(&command, Some(job.clone()), job.cancellation()).await?;
        Ok(result_from_process(process, result_dir))
    }
}

#[async_trait]
impl BuildBackend for PlatformIoBackend {
    fn id(&self) -> BackendId {
        BackendId::PlatformIo
    }

    async fn version(&self) -> Result<String> {
        crate::process::tool_version(CommandSpec::new(&self.pio).arg("--version")).await
    }

    fn builds_allowed(&self) -> bool {
        self.allow_package_installs
    }

    async fn detect(&self, root: &Path) -> Option<ProjectKind> {
        root.join("platformio.ini")
            .is_file()
            .then_some(ProjectKind::PlatformIo)
    }

    async fn targets(&self, root: &Path) -> Result<Vec<Target>> {
        let contents = tokio::fs::read_to_string(root.join("platformio.ini")).await?;
        Ok(parse_environments(&contents)
            .into_iter()
            .map(Target::platformio)
            .collect())
    }

    async fn build(&self, request: BuildRequest, job: JobHandle) -> Result<BuildResult> {
        let result = self.build_inner(request, job.clone()).await;
        finish_job(&job, &result);
        result
    }

    async fn upload(&self, request: UploadRequest, job: JobHandle) -> Result<BuildResult> {
        let result = self.upload_inner(request, job.clone()).await;
        finish_job(&job, &result);
        result
    }

    async fn clean(&self, project: &Project, target: &Target) -> Result<()> {
        self.ensure_package_installs_allowed()?;
        let _lock = crate::backend::project_lock(project.root())?;
        let environment = environment(target)?;
        let command = self
            .command("run", project.root())
            .arg("--environment")
            .arg(environment)
            .arg("--target")
            .arg("clean");
        let result = run_capture(&command).await?;
        if result.success {
            Ok(())
        } else {
            Err(BuildError::Backend(result.output))
        }
    }

    async fn compile_db(&self, request: &BuildRequest) -> Result<CompileDatabase> {
        self.ensure_package_installs_allowed()?;
        let _lock = crate::backend::project_lock(&request.project_root)?;
        let environment = environment(&request.target)?;
        let command = CommandSpec::new(&self.pio)
            .args(["project", "metadata", "--json-output", "--project-dir"])
            .arg(path_arg(&request.project_root))
            .arg("--environment")
            .arg(&environment)
            .env("PYTHONIOENCODING", "utf-8")
            .env("PLATFORMIO_CALLER", "kiln");
        let result = run_capture(&command).await?;
        if !result.success {
            return Err(BuildError::Backend(result.output));
        }
        // Warnings may come before the data.
        let start = result.output.find('{').unwrap_or_default();
        let mut found = serde_json::Deserializer::from_str(&result.output[start..]).into_iter();
        let metadata: Value = found.next().transpose()?.unwrap_or_default();
        let entries = {
            let metadata = metadata.get(&environment).unwrap_or(&metadata);
            crate::database::from_platformio(&request.project_root, metadata)
        };
        let folder = request.project_root.join(".pio").join("kiln-lsp");
        crate::database::write(&folder.join(&environment), &entries)
    }
}

/// Read environment names without evaluating interpolation or executing project code.
pub fn parse_environments(contents: &str) -> Vec<String> {
    let mut environments = Vec::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix("[env:")
            .and_then(|line| line.strip_suffix(']'))
        {
            let name = name.trim();
            if !name.is_empty() {
                environments.push(name.to_string());
            }
        } else if line == "[env]" {
            environments.push("default".to_string());
        }
    }
    environments.sort();
    environments.dedup();
    environments
}

fn environment(target: &Target) -> Result<String> {
    target
        .environment
        .clone()
        .filter(|name| {
            !name.is_empty()
                && !name.starts_with(['-', '.'])
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
        .ok_or_else(|| BuildError::InvalidRequest("select a PlatformIO environment".into()))
}

fn platformio_build_dir(root: &Path, environment: &str) -> PathBuf {
    root.join(".pio").join("build").join(environment)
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

fn finish_job(job: &JobHandle, result: &Result<BuildResult>) {
    match result {
        Ok(build) if build.success => job.finish(JobStatus::Succeeded, None),
        Ok(_) => job.finish(
            JobStatus::Failed,
            Some("PlatformIO returned a non-zero status".into()),
        ),
        Err(BuildError::Cancelled) => job.finish(JobStatus::Cancelled, None),
        Err(error) => job.finish(JobStatus::Failed, Some(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `KILN_PIO_PROJECT` is a project with an `uno` environment whose packages
    /// are installed.
    #[tokio::test]
    #[ignore = "needs PlatformIO and a project"]
    async fn a_real_project_gets_compile_commands() {
        let root = PathBuf::from(std::env::var("KILN_PIO_PROJECT").unwrap());
        let request = BuildRequest::new(root, Target::platformio("uno"));
        let backend = PlatformIoBackend::new("pio".into(), true);
        let database = backend.compile_db(&request).await.unwrap();
        assert!(database.compilers[0].is_file(), "{database:?}");
        println!("{}", database.folder.display());
    }

    #[test]
    fn environment_must_be_a_single_directory_name() {
        for name in ["", "..", "../other", "x/y", r"c:\out", "--target"] {
            assert!(environment(&Target::platformio(name)).is_err());
        }
        assert!(environment(&Target::platformio("uno-2.0_debug")).is_ok());
    }

    #[test]
    fn parses_environments_and_ignores_comments() {
        let input = "; [env:ignored]\n[env:uno]\nplatform = atmelavr\n[env:esp32dev]\n[env:uno]\n";
        assert_eq!(parse_environments(input), vec!["esp32dev", "uno"]);
    }

    #[tokio::test]
    async fn build_is_blocked_before_starting_pio_without_opt_in() {
        use kiln_core::{EventBus, JobManager};

        let directory = tempfile::tempdir().unwrap();
        let backend = PlatformIoBackend::new(directory.path().join("missing-pio"), false);
        let request = BuildRequest::new(directory.path().to_path_buf(), Target::platformio("uno"));
        let jobs = JobManager::new(EventBus::default());
        let job = jobs.start(kiln_core::JobKind::Compile);
        let error = backend.build(request, job).await.unwrap_err();
        assert!(matches!(
            error,
            BuildError::InvalidRequest(message) if message.contains("builds are blocked")
        ));
    }
}
