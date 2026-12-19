//! [`SerialSession`] runs a terminal on a port that [`open`] opened. The crate is independent of
//! Tauri, like `hatoba-telnet`.

pub mod error;
pub mod port;
pub mod session;

pub use error::SerialError;
pub use port::{PortInfo, PortSettings, SerialPort, list, open};
pub use session::{Line, SerialEvent, SerialSession};
pub use tokio_serial::{FlowControl, Parity};
