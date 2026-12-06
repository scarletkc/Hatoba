//! The crate is independent of Tauri, like `hatoba-ssh`, whose result types the assistant's
//! tools share so the same code formats their results for both kinds of tab.

pub mod error;
pub mod pty;
pub mod session;
pub mod shells;
pub mod system;
pub mod tools;

pub use error::LocalError;
pub use pty::{LocalPty, PtyEvent, PtySize};
pub use session::LocalSession;
pub use shells::{Shell, ShellKind};
pub use tools::LocalTools;
