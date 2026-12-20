use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// The kind of work represented by a job in the status tray.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Compile,
    Upload,
    Clean,
    BoardDiscovery,
    LibraryInstall,
    Debug,
    Agent,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    Stdout,
    Stderr,
    Info,
}

/// Events are the only way long-running services update the UI.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    JobStarted {
        job_id: u64,
        kind: JobKind,
    },
    JobOutput {
        job_id: u64,
        stream: OutputStream,
        line: String,
    },
    JobFinished {
        job_id: u64,
        status: JobStatus,
        message: Option<String>,
    },
    PortsChanged,
    ProjectChanged {
        path: Option<PathBuf>,
    },
    SerialData {
        port: String,
        data: String,
    },
    SerialError {
        port: String,
        message: String,
    },
    AgentMessage {
        message: String,
    },
}

/// A cloneable broadcast bus. Slow UI consumers never block hardware services.
#[derive(Clone, Debug)]
pub struct EventBus {
    sender: broadcast::Sender<Event>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(16));
        Self { sender }
    }

    pub fn publish(&self, event: Event) {
        // A send error means there are no subscribers, which is normal in headless use.
        let _ = self.sender.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}
