use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use kiln_core::{JobHandle, Settings};
use kiln_project::{Project, ProjectKind};

use crate::{
    ArduinoBackend, BackendId, BuildError, BuildRequest, BuildResult, CompileDatabase,
    PlatformIoBackend, Result, Target, UploadRequest,
};

#[async_trait]
pub trait BuildBackend: Send + Sync {
    fn id(&self) -> BackendId;

    async fn detect(&self, root: &Path) -> Option<ProjectKind>;

    /// The toolchain's own version line. An error means it cannot be started.
    async fn version(&self) -> Result<String>;

    /// Whether settings permit a build to start.
    fn builds_allowed(&self) -> bool {
        true
    }

    async fn targets(&self, root: &Path) -> Result<Vec<Target>>;

    async fn build(&self, request: BuildRequest, job: JobHandle) -> Result<BuildResult>;

    async fn upload(&self, request: UploadRequest, job: JobHandle) -> Result<BuildResult>;

    async fn clean(&self, project: &Project, target: &Target) -> Result<()>;

    /// How every source file of the project is compiled, for a language server.
    async fn compile_db(&self, request: &BuildRequest) -> Result<CompileDatabase>;
}

/// Selects a backend from the project kind, keeping the UI backend-agnostic.
#[derive(Clone)]
pub struct BackendRegistry {
    backends: Vec<Arc<dyn BuildBackend>>,
}

impl BackendRegistry {
    pub fn new(settings: &Settings) -> Self {
        Self {
            backends: vec![
                Arc::new(crate::micropython::MicroPython),
                Arc::new(ArduinoBackend::new(
                    settings.arduino_cli.clone(),
                    settings.additional_board_urls.clone(),
                )),
                Arc::new(PlatformIoBackend::new(
                    settings.platformio.clone(),
                    settings.platformio_allow_package_installs,
                )),
            ],
        }
    }

    pub fn with_backends(backends: Vec<Arc<dyn BuildBackend>>) -> Self {
        Self { backends }
    }

    pub fn for_project(&self, project: &Project) -> Option<Arc<dyn BuildBackend>> {
        let id = BackendId::for_project(project.kind());
        self.backends
            .iter()
            .find(|backend| backend.id() == id)
            .cloned()
    }

    pub fn get(&self, id: BackendId) -> Option<Arc<dyn BuildBackend>> {
        self.backends
            .iter()
            .find(|backend| backend.id() == id)
            .cloned()
    }

    pub fn all(&self) -> &[Arc<dyn BuildBackend>] {
        &self.backends
    }
}

pub fn validate_build_dir(request: &BuildRequest) -> Result<()> {
    let mut root = dunce::canonicalize(&request.project_root)?;
    let work = crate::types::work_folder(&root);
    if !work.starts_with(&root) {
        std::fs::create_dir_all(&work)?;
        root = dunce::canonicalize(&work)?;
    }
    let relative = request.build_dir.strip_prefix(&root).map_err(|_| {
        BuildError::InvalidRequest("Build directory must be inside the project".into())
    })?;
    let mut path = root.clone();
    for segment in relative.components() {
        if !matches!(segment, std::path::Component::Normal(_)) {
            return Err(BuildError::InvalidRequest("Invalid build directory".into()));
        }
        path.push(segment);
        if path.is_symlink()
            || (path.try_exists()? && !dunce::canonicalize(&path)?.starts_with(&root))
        {
            return Err(BuildError::InvalidRequest(
                "Build path contains a link outside the workspace or a symlink".into(),
            ));
        }
    }
    if path == root {
        return Err(BuildError::InvalidRequest(
            "the build directory must be inside the project and not the project root".into(),
        ));
    }
    Ok(())
}

#[test]
fn build_directories_stay_in_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let mut request = BuildRequest::new(root.clone(), Target::arduino("uno", "arduino:avr:uno"));
    assert!(validate_build_dir(&request).is_ok());
    request.build_dir = root.join("../other");
    assert!(validate_build_dir(&request).is_err());
}

/// A workspace build lock that is released explicitly when dropped.
pub struct ProjectLock(std::fs::File);

impl Drop for ProjectLock {
    fn drop(&mut self) {
        // Closing one descriptor does not release flock while a cloned or
        // inherited descriptor remains open in another thread or child.
        let _ = self.0.unlock();
    }
}

/// One writer per workspace across the GUI and independent MCP/CLI processes.
/// The OS releases this advisory lock even if Kiln terminates mid-build.
pub fn project_lock(root: &Path) -> Result<ProjectLock> {
    let dir = root.join(".kiln");
    std::fs::create_dir_all(&dir)?;
    if dir.is_symlink() || dunce::canonicalize(&dir)? != dir {
        return Err(BuildError::InvalidRequest(
            "Expected a local .kiln directory".into(),
        ));
    }
    let path = dir.join("build.lock");
    if path.is_symlink() {
        return Err(BuildError::InvalidRequest(
            "Refusing a linked build lock".into(),
        ));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock().map_err(|_| {
        BuildError::Backend(
            "Another Kiln build is using this project. Wait for it to finish or stop it.".into(),
        )
    })?;
    Ok(ProjectLock(file))
}

#[test]
fn workspace_build_lock_excludes_a_second_writer_and_releases_on_drop() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let guard = project_lock(&root).unwrap();
    assert!(project_lock(&root).is_err());
    drop(guard);
    assert!(project_lock(&root).is_ok());
}

#[test]
fn workspace_lock_releases_with_a_cloned_handle_still_open() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let guard = project_lock(&root).unwrap();
    let inherited = guard.0.try_clone().unwrap();
    assert!(project_lock(&root).is_err());

    drop(guard);

    assert!(project_lock(&root).is_ok());
    drop(inherited);
}
