//! GUI-independent services shared by the Kiln desktop application and headless tools.

pub mod error;
pub mod events;
pub mod jobs;
pub mod plain;
pub mod settings;
pub mod starter;
pub mod text;
pub mod tools;

pub use error::{CoreError, Result};
pub use events::{Event, EventBus, JobKind, JobStatus, OutputStream};
pub use jobs::{JobHandle, JobManager, JobSnapshot};
pub use settings::{default_sketchbook, Density, LineEnding, Settings, SettingsStore, Theme};

/// Replace one file using a unique sibling. A failed write leaves the original
/// intact. A file that did not exist is readable by its owner only.
pub fn atomic_write(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    replace(path, data, false)
}

/// The same for a file in a project, which is as open as any other new file.
pub fn write_project_file(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    replace(path, data, true)
}

fn replace(path: &std::path::Path, data: &[u8], shared: bool) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = tempfile::Builder::new();
    // Temporary files are private to one user on Unix. The umask still applies.
    #[cfg(unix)]
    if shared {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    #[cfg(not(unix))]
    let _ = shared;
    let mut temp = builder.tempfile_in(parent)?;
    temp.write_all(data)?;
    if let Ok(metadata) = path.metadata() {
        temp.as_file().set_permissions(metadata.permissions())?;
    }
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
