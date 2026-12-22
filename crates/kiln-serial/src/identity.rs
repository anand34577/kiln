//! USB identity used by the desktop, tool registry and upload backends.
use crate::{available_ports, Result, SerialError, SerialPortInfo};

pub fn identity(p: &SerialPortInfo) -> Option<String> {
    let serial = p.serial_number.as_deref()?.trim();
    if serial.is_empty() {
        return None;
    }
    Some(format!("{:04x}:{:04x}:{serial}", p.vid?, p.pid?))
}

pub fn unique<'a>(ports: &'a [SerialPortInfo], key: &str) -> Option<&'a SerialPortInfo> {
    let mut hits = ports.iter().filter(|p| identity(p).as_deref() == Some(key));
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

pub fn check(ports: &[SerialPortInfo], port: &str, expected: &str) -> Result<()> {
    if unique(ports, expected).is_some_and(|p| p.name == port) {
        return Ok(());
    }
    Err(SerialError::InvalidRequest(format!("USB device {expected} is missing, ambiguous or no longer on {port}. Refresh ports and confirm the device.")))
}

pub fn confirm(port: &str, expected: Option<&str>) -> Result<()> {
    if let Some(key) = expected {
        check(&available_ports()?, port, key)?;
    }
    Ok(())
}

#[test]
fn never_redirect_a_bound_upload() {
    let p = SerialPortInfo {
        name: "COM5".into(),
        vid: Some(1),
        pid: Some(2),
        serial_number: Some(" A ".into()),
        description: None,
    };
    let key = identity(&p).unwrap();
    assert_eq!(key, "0001:0002:A");
    assert!(check(std::slice::from_ref(&p), "COM5", &key).is_ok());
    assert!(check(std::slice::from_ref(&p), "COM7", &key).is_err());
    assert!(check(&[], "COM5", &key).is_err());
    let mut other = p.clone();
    other.name = "COM6".into();
    assert!(check(&[p.clone(), other], "COM5", &key).is_err());
    assert!(identity(&SerialPortInfo {
        serial_number: None,
        ..p
    })
    .is_none());
}

/// Hold this file until the worker or external uploader has released the port.
/// Keep lock files in place so all processes open the same underlying file.
pub fn reserve(port: &str) -> Result<std::fs::File> {
    let settings = kiln_core::SettingsStore::platform_default()
        .map_err(|e| SerialError::InvalidRequest(e.to_string()))?;
    reserve_at(&settings.path().with_file_name("ports"), port)
}

fn reserve_at(dir: &std::path::Path, port: &str) -> Result<std::fs::File> {
    use std::hash::{Hash, Hasher};
    let port = port.trim();
    if port.is_empty() {
        return Err(SerialError::InvalidRequest("Choose a port first".into()));
    }
    #[cfg(windows)]
    let key = port.trim_start_matches(r"\\.\").to_ascii_uppercase();
    #[cfg(not(windows))]
    let key = std::fs::canonicalize(port).unwrap_or_else(|_| port.into());
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hash);
    std::fs::create_dir_all(dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(format!("{:016x}.lock", hash.finish())))?;
    file.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => SerialError::InvalidRequest(format!(
            "{port} is in use by Kiln. Close its monitor or wait for the upload to finish."
        )),
        std::fs::TryLockError::Error(e) => SerialError::Io(e),
    })?;
    Ok(file)
}

#[test]
fn reservation_follows_the_worker_lifetime() {
    let dir = tempfile::tempdir().unwrap();
    let acquire = |p| reserve_at(dir.path(), p);
    let lease = acquire("COM8").unwrap();
    assert!(acquire("COM8").is_err());
    #[cfg(windows)]
    assert!(acquire(r"\\.\com8").is_err());
    assert!(acquire("COM9").is_ok());
    drop(lease);
    assert!(acquire("COM8").is_ok());
}
