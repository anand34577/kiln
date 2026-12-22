use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serialport::{SerialPort, SerialPortType};
use tokio::sync::mpsc::{channel, error::TryRecvError, error::TrySendError, Receiver, Sender};

use crate::{Result, SerialError};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SerialPortInfo {
    pub name: String,
    pub description: Option<String>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub serial_number: Option<String>,
}

pub fn available_ports() -> Result<Vec<SerialPortInfo>> {
    let mut ports = serialport::available_ports()?
        .into_iter()
        .map(|port| {
            let (vid, pid, serial_number, usb_description) = match port.port_type {
                SerialPortType::UsbPort(info) => (
                    Some(info.vid),
                    Some(info.pid),
                    info.serial_number,
                    info.product,
                ),
                _ => (None, None, None, None),
            };
            SerialPortInfo {
                name: port.port_name,
                description: usb_description,
                vid,
                pid,
                serial_number,
            }
        })
        .collect::<Vec<_>>();
    ports.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(ports)
}

#[derive(Clone, Debug)]
pub enum SerialEvent {
    Data(Vec<u8>),
    Error(String),
    Closed,
}

struct Inbox {
    receiver: Receiver<SerialEvent>,
    pending: VecDeque<u8>,
}

impl Inbox {
    fn new(receiver: Receiver<SerialEvent>) -> Self {
        Self {
            receiver,
            pending: VecDeque::new(),
        }
    }

    // Keep the unused part of a USB packet ahead of subsequent events, even
    // when the next reader is the desktop monitor.
    fn take(
        &mut self,
        limit: usize,
        previous: &[u8],
        expect: Option<&[u8]>,
    ) -> Option<SerialEvent> {
        if self.pending.is_empty() {
            match self.receiver.try_recv() {
                Ok(SerialEvent::Data(data)) => self.pending = data.into(),
                Ok(event) => return Some(event),
                Err(TryRecvError::Disconnected) => return Some(SerialEvent::Closed),
                Err(TryRecvError::Empty) => return None,
            }
        }
        let mut count = limit.min(self.pending.len());
        if let Some(pattern) = expect {
            let prefix = &previous[previous.len().saturating_sub(pattern.len() - 1)..];
            let mut window = prefix.to_vec();
            window.extend(self.pending.iter().take(count));
            if let Some(index) = window
                .windows(pattern.len())
                .position(|part| part == pattern)
            {
                count = index + pattern.len() - prefix.len();
            }
        }
        Some(SerialEvent::Data(self.pending.drain(..count).collect()))
    }
}

pub struct Capture {
    pub completed: usize,
    pub bytes: Vec<u8>,
    pub reason: &'static str,
}

/// A running blocking serial worker with a small async-friendly event queue.
pub struct SerialSession {
    port_name: String,
    baud_rate: u32,
    stop: Arc<AtomicBool>,
    writes: mpsc::SyncSender<Vec<u8>>,
    // A timed read owns the stream until it completes or is cancelled.
    reader: tokio::sync::Mutex<()>,
    events: Mutex<Inbox>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for SerialSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SerialSession")
            .field("port_name", &self.port_name)
            .field("baud_rate", &self.baud_rate)
            .finish_non_exhaustive()
    }
}

impl SerialSession {
    pub fn open(port_name: impl Into<String>, baud_rate: u32) -> Result<Arc<Self>> {
        let port_name = port_name.into();
        if baud_rate == 0 {
            return Err(SerialError::InvalidRequest(
                "baud rate must be positive".into(),
            ));
        }
        let lease = crate::identity::reserve(&port_name)?;
        let mut port = serialport::new(&port_name, baud_rate)
            .timeout(Duration::from_millis(100))
            .open()?;
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let (writes, write_receiver) = mpsc::sync_channel::<Vec<u8>>(64);
        let (event_sender, event_receiver) = channel(256);
        let worker_port_name = port_name.clone();
        let worker = std::thread::Builder::new()
            .name(format!("kiln-serial-{port_name}"))
            .spawn(move || {
                run_port(
                    port.as_mut(),
                    worker_stop,
                    write_receiver,
                    event_sender,
                    worker_port_name,
                );
                drop(port);
                drop(lease);
            })?;
        Ok(Arc::new(Self {
            port_name,
            baud_rate,
            stop,
            writes,
            reader: Default::default(),
            events: Mutex::new(Inbox::new(event_receiver)),
            worker: Mutex::new(Some(worker)),
        }))
    }

    pub fn port_name(&self) -> &str {
        &self.port_name
    }

    pub fn baud_rate(&self) -> u32 {
        self.baud_rate
    }

    pub fn write(&self, bytes: Vec<u8>) -> Result<()> {
        self.writes.try_send(bytes).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => SerialError::InvalidRequest(
                "Serial write queue full. Retry after the device catches up.".into(),
            ),
            mpsc::TrySendError::Disconnected(_) => {
                SerialError::WorkerStopped(self.port_name.clone())
            }
        })
    }

    pub fn try_recv(&self) -> Option<SerialEvent> {
        let _reader = self.reader.try_lock().ok()?;
        self.events.lock().ok()?.take(usize::MAX, &[], None)
    }

    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut worker) = self.worker.lock() {
            if let Some(worker) = worker.take() {
                let _ = worker.join();
            }
        }
    }
}

impl Drop for SerialSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

// Reserve space for an explicit overrun error. Never block shutdown on a full queue.
fn enqueue_data(events: &Sender<SerialEvent>, data: &[u8]) -> bool {
    if events.capacity() <= 1 {
        let _ = events.try_send(SerialEvent::Error(
            "Serial input overrun. Reopen the monitor at a lower data rate.".into(),
        ));
        return false;
    }
    match events.try_send(SerialEvent::Data(data.to_vec())) {
        Ok(()) => true,
        Err(TrySendError::Full(_) | TrySendError::Closed(_)) => false,
    }
}

fn run_port(
    port: &mut dyn SerialPort,
    stop: Arc<AtomicBool>,
    writes: mpsc::Receiver<Vec<u8>>,
    events: Sender<SerialEvent>,
    port_name: String,
) {
    let mut buffer = [0_u8; 4096];
    'port: while !stop.load(Ordering::SeqCst) {
        while let Ok(bytes) = writes.try_recv() {
            if let Err(error) = port.write_all(&bytes).and_then(|_| port.flush()) {
                let _ = events.try_send(SerialEvent::Error(error.to_string()));
                break 'port;
            }
        }
        match port.read(&mut buffer) {
            Ok(count) if count > 0 => {
                if !enqueue_data(&events, &buffer[..count]) {
                    break;
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {}
            Err(error) => {
                let _ = events.try_send(SerialEvent::Error(error.to_string()));
                break;
            }
        }
    }
    let _ = events.try_send(SerialEvent::Closed);
    tracing::debug!(port = %port_name, "serial worker stopped");
}

/// Owns all open monitors so upload operations can explicitly release a port.
#[derive(Clone, Default)]
pub struct SerialService {
    sessions: Arc<Mutex<HashMap<String, Arc<SerialSession>>>>,
}

impl SerialService {
    pub fn open(&self, port: impl Into<String>, baud_rate: u32) -> Result<Arc<SerialSession>> {
        let port = port.into();
        if let Some(session) = self.session(&port) {
            if session.baud_rate() == baud_rate
                && session
                    .worker
                    .lock()
                    .is_ok_and(|worker| worker.as_ref().is_some_and(|w| !w.is_finished()))
            {
                return Ok(session);
            }
            self.close(&port);
        }
        let session = SerialSession::open(port.clone(), baud_rate)?;
        self.sessions
            .lock()
            .map_err(|_| SerialError::WorkerStopped("session registry".into()))?
            .insert(port, session.clone());
        Ok(session)
    }

    pub fn session(&self, port: &str) -> Option<Arc<SerialSession>> {
        self.sessions.lock().ok()?.get(port).cloned()
    }

    pub fn close(&self, port: &str) {
        let session = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut sessions| sessions.remove(port));
        if let Some(session) = session {
            session.close();
        }
    }

    pub fn close_all(&self) {
        let sessions = self
            .sessions
            .lock()
            .map(|mut sessions| {
                sessions
                    .drain()
                    .map(|(_, session)| session)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for session in sessions {
            session.close();
        }
    }

    pub async fn read_for(
        &self,
        port: &str,
        duration: Duration,
        maximum_bytes: usize,
    ) -> Result<String> {
        let result = self.capture(port, duration, maximum_bytes, None).await?;
        Ok(String::from_utf8_lossy(&result.bytes).into_owned())
    }

    pub async fn capture(
        &self,
        port: &str,
        duration: Duration,
        maximum_bytes: usize,
        expect: Option<&str>,
    ) -> Result<Capture> {
        self.sequence(port, duration, maximum_bytes, expect.as_slice())
            .await
    }

    /// Consume each literal in order with one deadline and one exclusive reader.
    pub async fn sequence(
        &self,
        port: &str,
        duration: Duration,
        maximum_bytes: usize,
        patterns: &[&str],
    ) -> Result<Capture> {
        if patterns.len() > 32 || patterns.iter().any(|s| s.is_empty() || s.len() > 256) {
            return Err(SerialError::InvalidRequest(
                "Use up to 32 nonempty patterns of at most 256 bytes each".into(),
            ));
        }
        let session = self
            .session(port)
            .ok_or_else(|| SerialError::NotOpen(port.to_string()))?;
        let _reader = session.reader.try_lock().map_err(|_| {
            SerialError::InvalidRequest(format!("A serial read is already running on {port}"))
        })?;
        let mut completed = 0;
        let mut start = 0;
        let deadline = tokio::time::Instant::now() + duration;
        let mut bytes = Vec::new();
        let reason = loop {
            if bytes.len() >= maximum_bytes {
                break "limit";
            }
            if tokio::time::Instant::now() >= deadline {
                break "timeout";
            }
            let expect = patterns.get(completed).map(|s| s.as_bytes());
            let event = session
                .events
                .lock()
                .map_err(|_| SerialError::WorkerStopped(port.into()))?
                .take(maximum_bytes - bytes.len(), &bytes[start..], expect);
            match event {
                Some(SerialEvent::Data(data)) => {
                    bytes.extend(data);
                    if expect.is_some_and(|s| bytes[start..].ends_with(s)) {
                        completed += 1;
                        start = bytes.len();
                        if completed == patterns.len() {
                            break "matched";
                        }
                    }
                }
                Some(SerialEvent::Error(error)) => return Err(SerialError::WorkerStopped(error)),
                Some(SerialEvent::Closed) => break "closed",
                None => {
                    tokio::time::sleep_until(
                        deadline.min(tokio::time::Instant::now() + Duration::from_millis(10)),
                    )
                    .await
                }
            }
        };
        Ok(Capture {
            bytes,
            reason,
            completed,
        })
    }
}

#[derive(Clone, Debug)]
pub struct PausedPort {
    pub name: String,
    pub baud_rate: u32,
}

/// Resume the same port only if the approved USB device is still there.
#[derive(Clone, Default)]
pub struct PortArbiter {
    service: SerialService,
}

impl PortArbiter {
    pub fn new(service: SerialService) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &SerialService {
        &self.service
    }

    pub fn pause(&self, port: &str) -> Option<PausedPort> {
        let session = self.service.session(port)?;
        let paused = PausedPort {
            name: port.to_string(),
            baud_rate: session.baud_rate(),
        };
        self.service.close(port);
        Some(paused)
    }

    pub fn resume(&self, paused: &PausedPort) -> Result<Arc<SerialSession>> {
        self.resume_checked(paused, None)
    }

    pub fn resume_checked(
        &self,
        paused: &PausedPort,
        usb_id: Option<&str>,
    ) -> Result<Arc<SerialSession>> {
        crate::identity::confirm(&paused.name, usb_id)?;
        self.service.open(paused.name.clone(), paused.baud_rate)
    }
}

#[test]
fn overrun_is_reported_without_blocking_the_worker() {
    let (tx, mut rx) = channel(2);
    assert!(enqueue_data(&tx, b"one"));
    assert!(!enqueue_data(&tx, b"two"));
    assert!(matches!(rx.try_recv(), Ok(SerialEvent::Data(_))));
    assert!(matches!(rx.try_recv(), Ok(SerialEvent::Error(_))));
}

#[test]
fn bounded_reads_and_split_matches_preserve_the_next_message() {
    let (tx, rx) = channel(4);
    assert!(enqueue_data(&tx, b"123RE"));
    assert!(enqueue_data(&tx, b"ADYnext"));
    drop(tx);
    let mut inbox = Inbox::new(rx);
    let mut read = |limit, previous: &[u8]| match inbox.take(limit, previous, Some(b"READY")) {
        Some(SerialEvent::Data(data)) => data,
        _ => panic!("expected serial data"),
    };
    assert_eq!(read(3, b""), b"123");
    assert_eq!(read(32, b""), b"RE");
    assert_eq!(read(32, b"RE"), b"ADY");
    assert_eq!(read(32, b""), b"next");
    assert!(matches!(
        inbox.take(1, &[], None),
        Some(SerialEvent::Closed)
    ));
}

#[tokio::test]
async fn capture_reports_match_limit_and_disconnect_without_losing_data() {
    let service = SerialService::default();
    let (tx, rx) = channel(4);
    let session = Arc::new(SerialSession {
        port_name: "bench".into(),
        baud_rate: 115200,
        stop: Default::default(),
        writes: mpsc::sync_channel(1).0,
        events: Mutex::new(Inbox::new(rx)),
        worker: Default::default(),
        reader: Default::default(),
    });
    service
        .sessions
        .lock()
        .unwrap()
        .insert("bench".into(), session.clone());
    let capture = |limit, expect| service.capture("bench", Duration::from_secs(1), limit, expect);
    assert!(enqueue_data(&tx, b"ok:"));
    assert!(enqueue_data(&tx, b"1\nnext"));
    drop(tx);
    {
        let _active = session.reader.lock().await;
        assert!(session.try_recv().is_none());
        assert!(capture(10, None).await.is_err());
    }
    let first = service
        .sequence("bench", Duration::from_secs(1), 32, &["ok", ":1"])
        .await
        .unwrap();
    assert_eq!(first.completed, 2);
    assert_eq!(first.reason, "matched");
    assert_eq!(first.bytes, b"ok:1");
    let second = capture(1, None).await.unwrap();
    assert_eq!(second.reason, "limit");
    assert_eq!(second.bytes, b"\n");
    let last = capture(32, Some("missing")).await.unwrap();
    assert_eq!(last.reason, "closed");
    assert_eq!(last.bytes, b"next");
}
