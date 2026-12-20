use std::{
    collections::HashMap,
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

/// A running blocking serial worker with a small async-friendly event queue.
pub struct SerialSession {
    port_name: String,
    baud_rate: u32,
    stop: Arc<AtomicBool>,
    writes: mpsc::SyncSender<Vec<u8>>,
    events: Mutex<Receiver<SerialEvent>>,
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
            })?;
        Ok(Arc::new(Self {
            port_name,
            baud_rate,
            stop,
            writes,
            events: Mutex::new(event_receiver),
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
        match self.events.lock().ok()?.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Disconnected) => Some(SerialEvent::Closed),
            Err(TryRecvError::Empty) => None,
        }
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
    while !stop.load(Ordering::SeqCst) {
        while let Ok(bytes) = writes.try_recv() {
            if let Err(error) = port.write_all(&bytes).and_then(|_| port.flush()) {
                let _ = events.try_send(SerialEvent::Error(error.to_string()));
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
            if session.baud_rate() == baud_rate {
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
        let session = self
            .session(port)
            .ok_or_else(|| SerialError::NotOpen(port.to_string()))?;
        let deadline = tokio::time::Instant::now() + duration;
        let mut bytes = Vec::new();
        while tokio::time::Instant::now() < deadline && bytes.len() < maximum_bytes {
            while let Some(event) = session.try_recv() {
                match event {
                    SerialEvent::Data(data) => {
                        bytes.extend_from_slice(&data);
                        if bytes.len() >= maximum_bytes {
                            bytes.truncate(maximum_bytes);
                            break;
                        }
                    }
                    SerialEvent::Error(error) => return Err(SerialError::WorkerStopped(error)),
                    SerialEvent::Closed => return Ok(String::from_utf8_lossy(&bytes).into_owned()),
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[derive(Clone, Debug)]
pub struct PausedPort {
    pub name: String,
    pub baud_rate: u32,
}

/// Initial arbiter: same-port pause/resume. VID/PID re-enumeration matching is a later milestone.
#[derive(Clone, Default)]
pub struct PortArbiter {
    service: SerialService,
    paused: Arc<Mutex<HashMap<String, u32>>>,
}

impl PortArbiter {
    pub fn new(service: SerialService) -> Self {
        Self {
            service,
            paused: Arc::new(Mutex::new(HashMap::new())),
        }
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
        if let Ok(mut paused_ports) = self.paused.lock() {
            paused_ports.insert(port.to_string(), paused.baud_rate);
        }
        Some(paused)
    }

    pub fn resume(&self, paused: &PausedPort) -> Result<Arc<SerialSession>> {
        let session = self.service.open(paused.name.clone(), paused.baud_rate)?;
        if let Ok(mut paused_ports) = self.paused.lock() {
            paused_ports.remove(&paused.name);
        }
        Ok(session)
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
