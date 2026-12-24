use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use kiln_project::ProjectKind;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendId {
    Arduino,
    PlatformIo,
    MicroPython,
}

impl BackendId {
    pub fn for_project(kind: ProjectKind) -> Self {
        match kind {
            ProjectKind::Arduino => Self::Arduino,
            ProjectKind::MicroPython => Self::MicroPython,
            ProjectKind::PlatformIo => Self::PlatformIo,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub fqbn: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
}

impl Target {
    pub fn micropython() -> Self {
        Self {
            id: "micropython".into(),
            name: "MicroPython".into(),
            fqbn: None,
            environment: None,
        }
    }
    pub fn arduino(fqbn: impl Into<String>, name: impl Into<String>) -> Self {
        let fqbn = fqbn.into();
        Self {
            id: fqbn.clone(),
            name: name.into(),
            fqbn: Some(fqbn),
            environment: None,
        }
    }

    pub fn platformio(environment: impl Into<String>) -> Self {
        let environment = environment.into();
        Self {
            id: environment.clone(),
            name: environment.clone(),
            fqbn: None,
            environment: Some(environment),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BuildRequest {
    pub project_root: PathBuf,
    pub target: Target,
    pub build_dir: PathBuf,
    pub port: Option<String>,
    pub verbose: bool,
    pub warnings: String,
    pub jobs: usize,
    pub clean: bool,
    pub export_binaries: bool,
    /// Compile for a debugger: names and lines kept, little rearranged.
    pub optimize_for_debug: bool,
    pub upload: bool,
    pub verify_upload: bool,
    pub usb_id: Option<String>,
    pub python_digest: Option<String>,
    pub secret_include: Option<PathBuf>,
}

/// Kiln's own folder for the files a build makes. It is in the project, unless
/// the project's path has letters the compilers for Windows cannot open.
pub fn work_folder(project_root: &Path) -> PathBuf {
    if kiln_core::plain::is_plain(project_root) {
        project_root.join(".kiln")
    } else {
        kiln_core::plain::place(project_root, "projects")
    }
}

impl BuildRequest {
    pub fn new(project_root: PathBuf, target: Target) -> Self {
        let build_dir = work_folder(&project_root).join("build");
        Self {
            project_root,
            target,
            build_dir,
            port: None,
            verbose: false,
            warnings: "default".to_string(),
            jobs: 0,
            clean: false,
            export_binaries: false,
            optimize_for_debug: false,
            upload: false,
            verify_upload: false,
            usb_id: None,
            python_digest: None,
            secret_include: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UploadRequest {
    pub project_root: PathBuf,
    pub target: Target,
    pub build_dir: PathBuf,
    pub port: Option<String>,
    pub recipe: Option<crate::platformio::RecoveryRecipe>,
    pub programmer: Option<String>,
    pub usb_id: Option<String>,
    pub verify: bool,
    pub verbose: bool,
}

impl UploadRequest {
    pub fn from_build(request: &BuildRequest) -> Self {
        Self {
            project_root: request.project_root.clone(),
            target: request.target.clone(),
            build_dir: request.build_dir.clone(),
            port: request.port.clone(),
            recipe: None,
            programmer: None,
            usb_id: request.usb_id.clone(),
            verify: request.verify_upload,
            verbose: request.verbose,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Diagnostic {
    pub path: Option<PathBuf>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub severity: DiagnosticSeverity,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SizeReport {
    pub flash_used: Option<u64>,
    pub flash_total: Option<u64>,
    pub ram_used: Option<u64>,
    pub ram_total: Option<u64>,
}

impl SizeReport {
    pub fn is_empty(&self) -> bool {
        self.flash_used.is_none()
            && self.flash_total.is_none()
            && self.ram_used.is_none()
            && self.ram_total.is_none()
    }

    pub fn merge(&mut self, other: Self) {
        if other.flash_used.is_some() {
            self.flash_used = other.flash_used;
        }
        if other.flash_total.is_some() {
            self.flash_total = other.flash_total;
        }
        if other.ram_used.is_some() {
            self.ram_used = other.ram_used;
        }
        if other.ram_total.is_some() {
            self.ram_total = other.ram_total;
        }
    }
}

#[derive(Clone, Debug)]
pub struct BuildResult {
    pub success: bool,
    pub output: String,
    pub diagnostics: Vec<Diagnostic>,
    pub artifacts: Vec<PathBuf>,
    pub build_dir: PathBuf,
    pub duration: Duration,
    pub size: SizeReport,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiscoveredPort {
    pub address: String,
    pub label: String,
    #[serde(default)]
    pub protocol: Option<String>,
}
