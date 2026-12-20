//! GUI-independent services shared by the Kiln desktop application and headless tools.

pub mod error;
pub mod events;
pub mod jobs;
pub mod settings;
pub mod starter;
pub mod tools;

pub use error::{CoreError, Result};
pub use events::{Event, EventBus, JobKind, JobStatus, OutputStream};
pub use jobs::{JobHandle, JobManager, JobSnapshot};
pub use settings::{default_sketchbook, Density, LineEnding, Settings, SettingsStore, Theme};

/// Replace one file using a unique sibling. A failed write leaves the original intact.
pub fn atomic_write(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(data)?;
    if let Ok(metadata) = path.metadata() {
        temp.as_file().set_permissions(metadata.permissions())?;
    }
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
