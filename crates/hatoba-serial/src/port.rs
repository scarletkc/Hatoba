use std::time::Duration;

use tokio::time::Instant;
use tokio_serial::{
    DataBits, ErrorKind, FlowControl, Parity, SerialPort as _, SerialPortType, SerialStream,
    StopBits,
};

use crate::error::SerialError;

/// A port stays busy for a moment after its session ends, so opening it again right away, as
/// reconnecting a tab does, waits for it.
const BUSY_WAIT: Duration = Duration::from_secs(1);
const BUSY_RETRY: Duration = Duration::from_millis(100);

pub type SerialPort = SerialStream;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortSettings {
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
    pub flow_control: FlowControl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    /// What [`open`] takes: `COM3`, `/dev/ttyUSB0`, `/dev/cu.usbserial-1420`.
    pub path: String,
    /// What the adapter calls itself, for a USB port.
    pub name: Option<String>,
}

/// USB adapters come first, as a port built into the computer is rarely the one wanted. A port
/// the system does not list, such as a pseudo-terminal, still opens by its path.
pub async fn list() -> Vec<PortInfo> {
    tokio::task::spawn_blocking(list_blocking)
        .await
        .unwrap_or_default()
}

fn list_blocking() -> Vec<PortInfo> {
    // Without this folder the listing panics, which ends a release build.
    #[cfg(target_os = "linux")]
    if !std::path::Path::new("/sys/class/tty").is_dir() {
        return Vec::new();
    }
    let found = tokio_serial::available_ports().unwrap_or_else(|e| {
        tracing::debug!("serial ports not listed: {e}");
        Vec::new()
    });
    let mut ports: Vec<PortInfo> = found
        .into_iter()
        .filter(|p| !is_dial_in(&p.port_name))
        .map(|p| PortInfo {
            name: match p.port_type {
                SerialPortType::UsbPort(usb) => usb
                    .product
                    .map(|name| without_path(&name, &p.port_name))
                    .filter(|name| !name.is_empty()),
                _ => None,
            },
            path: p.port_name,
        })
        .collect();
    ports.sort_by_cached_key(|p| (p.name.is_none(), natural(&p.path)));
    ports.dedup_by(|a, b| a.path == b.path);
    ports
}

/// macOS lists each port twice. Opening the `tty.` one waits for a carrier in other programs, so
/// the `cu.` one is what they use for a console cable.
fn is_dial_in(path: &str) -> bool {
    path.starts_with("/dev/tty.")
}

/// Windows ends an adapter's name with its port: `USB-SERIAL CH340 (COM3)`.
fn without_path(name: &str, path: &str) -> String {
    name.trim()
        .strip_suffix(&format!("({path})"))
        .unwrap_or(name)
        .trim()
        .to_owned()
}

/// Puts `COM10` after `COM9`.
fn natural(path: &str) -> (String, u64) {
    let stem = path.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = path[stem.len()..].parse().unwrap_or(0);
    (stem.to_owned(), number)
}

/// Opens a port for this program alone, with DTR and RTS on as terminals set them: many devices
/// send nothing until they see DTR.
pub async fn open(path: &str, settings: PortSettings) -> Result<SerialPort, SerialError> {
    let give_up = Instant::now() + BUSY_WAIT;
    loop {
        let path = path.to_owned();
        let opened = tokio::task::spawn_blocking(move || open_blocking(&path, settings))
            .await
            .unwrap_or_else(|e| Err(SerialError::Unusable(e.to_string())));
        match opened {
            Err(SerialError::Busy) if Instant::now() < give_up => {
                tokio::time::sleep(BUSY_RETRY).await;
            }
            other => return other,
        }
    }
}

fn open_blocking(path: &str, settings: PortSettings) -> Result<SerialPort, SerialError> {
    // The crate adds the prefix that ports from COM10 on need.
    let path = path.strip_prefix(r"\\.\").unwrap_or(path);
    let unusable = |what: &str| SerialError::Unusable(format!("{what} out of range"));
    let data_bits = DataBits::try_from(settings.data_bits).map_err(|()| unusable("data bits"))?;
    let stop_bits = StopBits::try_from(settings.stop_bits).map_err(|()| unusable("stop bits"))?;
    if settings.baud_rate == 0 {
        return Err(unusable("baud rate"));
    }
    let builder = tokio_serial::new(path, settings.baud_rate)
        .data_bits(data_bits)
        .parity(settings.parity)
        .stop_bits(stop_bits)
        .flow_control(settings.flow_control);
    let mut port = SerialStream::open(&builder).map_err(|e| classify(&e, path))?;
    // On Windows the crate opens the port a second time, so these are set on the open one. A
    // pseudo-terminal has no such lines.
    for set in [
        port.write_data_terminal_ready(true),
        port.write_request_to_send(true),
    ] {
        if let Err(e) = set {
            tracing::debug!("serial control line not set: {e}");
        }
    }
    // The input is not cleared: on Windows that also aborts the read the stream has begun, which
    // the session would take for an unplugged port.
    Ok(port)
}

fn classify(error: &tokio_serial::Error, path: &str) -> SerialError {
    // Only asked on Windows, which opens `com3` as `COM3`.
    let listed = || {
        list_blocking()
            .iter()
            .any(|p| p.path.eq_ignore_ascii_case(path))
    };
    kind_of(error.kind(), cfg!(windows), listed)
        .unwrap_or_else(|| SerialError::Unusable(error.to_string()))
}

/// Windows refuses a port in use as it refuses a missing permission, and its first attempt
/// reports a missing port the same way too, so there the list of ports tells them apart.
fn kind_of(kind: ErrorKind, windows: bool, listed: impl FnOnce() -> bool) -> Option<SerialError> {
    use std::io::ErrorKind as Io;
    match kind {
        ErrorKind::Io(Io::NotFound) => Some(SerialError::NotFound),
        ErrorKind::Io(Io::PermissionDenied) if windows => Some(SerialError::Busy),
        ErrorKind::Io(Io::PermissionDenied) => Some(SerialError::Denied),
        ErrorKind::NoDevice if windows && !listed() => Some(SerialError::NotFound),
        ErrorKind::NoDevice => Some(SerialError::Busy),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind as Io;

    use super::*;

    #[test]
    fn a_failed_open_says_why() {
        let unix = |kind| kind_of(kind, false, || panic!("the ports were listed"));
        assert_eq!(unix(ErrorKind::NoDevice), Some(SerialError::Busy));
        assert_eq!(
            unix(ErrorKind::Io(Io::NotFound)),
            Some(SerialError::NotFound)
        );
        assert_eq!(
            unix(ErrorKind::Io(Io::PermissionDenied)),
            Some(SerialError::Denied)
        );
        assert_eq!(unix(ErrorKind::Unknown), None);

        let windows = |kind, listed| kind_of(kind, true, || listed);
        assert_eq!(windows(ErrorKind::NoDevice, true), Some(SerialError::Busy));
        assert_eq!(
            windows(ErrorKind::NoDevice, false),
            Some(SerialError::NotFound)
        );
        assert_eq!(
            windows(ErrorKind::Io(Io::PermissionDenied), true),
            Some(SerialError::Busy)
        );
    }

    #[test]
    fn port_names_are_tidied_and_sorted() {
        assert_eq!(
            without_path("USB-SERIAL CH340 (COM3)", "COM3"),
            "USB-SERIAL CH340"
        );
        assert_eq!(
            without_path("FT232R USB UART", "/dev/ttyUSB0"),
            "FT232R USB UART"
        );
        assert!(is_dial_in("/dev/tty.usbserial-1420"));
        assert!(!is_dial_in("/dev/cu.usbserial-1420"));
        assert!(!is_dial_in("/dev/ttyUSB0"));
        assert!(natural("COM9") < natural("COM10"));
    }

    #[tokio::test]
    async fn a_port_that_does_not_exist_is_not_found() {
        let settings = PortSettings {
            baud_rate: 9600,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
        };
        let path = if cfg!(windows) {
            "COM251"
        } else {
            "/dev/ttyHatobaMissing"
        };
        assert_eq!(
            open(path, settings).await.err(),
            Some(SerialError::NotFound)
        );
        let bad = PortSettings {
            data_bits: 9,
            ..settings
        };
        assert!(matches!(
            open(path, bad).await,
            Err(SerialError::Unusable(_))
        ));
    }
}
