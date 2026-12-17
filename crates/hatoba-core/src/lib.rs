//! Holds everything security-critical and has no dependency on Tauri or any desktop-only crate, so
//! it can be reused on mobile. OS-specific capabilities (keychain, biometrics) are injected through
//! the traits in [`platform`].

#![forbid(unsafe_code)]

pub mod backup;
pub mod crypto;
pub mod error;
pub mod loopback;
pub mod model;
pub mod platform;
pub mod recovery;
pub mod store;
pub mod sync;
#[cfg(test)]
mod test_support;
pub mod vault;
mod vault_ai;
mod vault_cascade;
mod vault_conflicts;
mod vault_history;
mod vault_items;
mod vault_keys;
mod vault_local;
pub mod vault_order;
mod vault_pin;
mod vault_snapshots;
mod vault_sync;
pub mod version;

pub use crypto::{Envelope, KdfParams, Key32};
pub use error::{Error, Result};
pub use model::{Item, new_id};
pub use platform::{DeviceInfo, SecretStore};
pub use recovery::RecoveryCode;
pub use store::SnapshotState;
pub use vault::{PasswordChange, RecoveryChange, Vault, VaultStatusInfo};
pub use vault_ai::{AI_PART_MAX_BYTES, AiEntriesStamp, StoredEntry};
pub use vault_history::{COMMAND_HISTORY_MAX, COMMAND_MAX_CHARS, LOCAL_SHELL_OWNER_PREFIX};
pub use vault_pin::{MAX_PIN_ATTEMPTS, PinStatus};
pub use vault_snapshots::{AI_SNAPSHOTS_MAX_BYTES, FileSnapshot, SnapshotKey, StoredSnapshot};
