use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{CoreError, Event, EventBus, JobKind, JobStatus, OutputStream, Result};

const MAX_OUTPUT_LINES: usize = 2_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobSnapshot {
    pub id: u64,
    pub kind: JobKind,
    pub status: JobStatus,
    pub output: Vec<String>,
    pub message: Option<String>,
}

#[derive(Debug)]
struct Job {
    kind: JobKind,
    status: JobStatus,
    output: VecDeque<String>,
    message: Option<String>,
    cancellation: CancellationToken,
}

#[derive(Debug, Default)]
struct Inner {
    jobs: HashMap<u64, Job>,
}

/// Owns job state and cancellation tokens independently of the UI thread.
#[derive(Clone, Debug)]
pub struct JobManager {
    inner: Arc<Mutex<Inner>>,
    next_id: Arc<AtomicU64>,
    events: EventBus,
}

impl JobManager {
    pub fn new(events: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::default())),
            next_id: Arc::new(AtomicU64::new(1)),
            events,
        }
    }

    pub fn start(&self, kind: JobKind) -> JobHandle {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let cancellation = CancellationToken::new();
        let mut inner = self.inner.lock();
        while inner.jobs.len() >= 32 {
            let Some(oldest) = inner
                .jobs
                .iter()
                .filter(|(_, j)| j.status != JobStatus::Running)
                .map(|(&id, _)| id)
                .min()
            else {
                break;
            };
            inner.jobs.remove(&oldest);
        }
        inner.jobs.insert(
            id,
            Job {
                kind,
                status: JobStatus::Running,
                output: VecDeque::new(),
                message: None,
                cancellation: cancellation.clone(),
            },
        );
        drop(inner);
        self.events.publish(Event::JobStarted { job_id: id, kind });
        JobHandle {
            id,
            cancellation,
            manager: self.clone(),
        }
    }

    pub fn snapshots(&self) -> Vec<JobSnapshot> {
        let inner = self.inner.lock();
        let mut jobs: Vec<_> = inner
            .jobs
            .iter()
            .map(|(id, job)| JobSnapshot {
                id: *id,
                kind: job.kind,
                status: job.status,
                output: job.output.iter().cloned().collect(),
                message: job.message.clone(),
            })
            .collect();
        jobs.sort_by_key(|job| job.id);
        jobs
    }

    pub fn cancel(&self, id: u64) -> Result<()> {
        let inner = self.inner.lock();
        let job = inner.jobs.get(&id).ok_or(CoreError::JobNotFound(id))?;
        job.cancellation.cancel();
        Ok(())
    }

    fn append(&self, id: u64, stream: OutputStream, line: String) {
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.get_mut(&id) {
            let prefix = match stream {
                OutputStream::Stdout => "",
                OutputStream::Stderr => "[stderr] ",
                OutputStream::Info => "[kiln] ",
            };
            job.output.push_back(format!("{prefix}{line}"));
            while job.output.len() > MAX_OUTPUT_LINES {
                job.output.pop_front();
            }
        }
        drop(inner);
        self.events.publish(Event::JobOutput {
            job_id: id,
            stream,
            line,
        });
    }

    fn finish(&self, id: u64, status: JobStatus, message: Option<String>) {
        let mut inner = self.inner.lock();
        if let Some(job) = inner.jobs.get_mut(&id) {
            job.status = status;
            job.message = message.clone();
        }
        drop(inner);
        self.events.publish(Event::JobFinished {
            job_id: id,
            status,
            message,
        });
    }
}

/// A small handle passed to a running operation; cloning it is inexpensive.
#[derive(Clone, Debug)]
pub struct JobHandle {
    id: u64,
    cancellation: CancellationToken,
    manager: JobManager,
}

impl JobHandle {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub fn output(&self, stream: OutputStream, line: impl Into<String>) {
        self.manager.append(self.id, stream, line.into());
    }

    pub fn finish(&self, status: JobStatus, message: Option<String>) {
        self.manager.finish(self.id, status, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_bounded_and_job_finishes() {
        let manager = JobManager::new(EventBus::default());
        let job = manager.start(JobKind::Compile);
        for index in 0..(MAX_OUTPUT_LINES + 10) {
            job.output(OutputStream::Stdout, index.to_string());
        }
        job.finish(JobStatus::Succeeded, None);
        let snapshot = manager.snapshots().remove(0);
        assert_eq!(snapshot.output.len(), MAX_OUTPUT_LINES);
        assert_eq!(snapshot.status, JobStatus::Succeeded);
    }

    #[test]
    fn cancellation_is_visible_to_the_worker() {
        let manager = JobManager::new(EventBus::default());
        let job = manager.start(JobKind::Upload);
        manager.cancel(job.id()).unwrap();
        assert!(job.is_cancelled());
    }

    #[test]
    fn job_history_retains_running_work() {
        let manager = JobManager::new(EventBus::default());
        let running = manager.start(JobKind::Compile);
        for _ in 0..50 {
            manager
                .start(JobKind::Compile)
                .finish(JobStatus::Succeeded, None);
        }
        assert_eq!(manager.snapshots().len(), 32);
        manager.cancel(running.id()).unwrap();
        assert!(running.is_cancelled());
    }
}
