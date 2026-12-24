//! The sync engine only ever sees this trait. Everything that crosses it is already encrypted
//! except the handful of fields documented as metadata.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::Key32;
use crate::error::Result;

pub const MAX_CHANGES_PER_PUSH: usize = 100;
/// The longest envelope the Worker and D1 accept, in bytes (§6.2). A full push of envelopes this
/// long stays within the Worker's 8 MiB request body.
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub service: String,
    pub version: String,
    pub api: u32,
    pub initialized: bool,
    /// The sync server runs on the user's own machine rather than on Cloudflare, so the app
    /// cannot deploy an update to it.
    pub self_hosted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdfInfo {
    pub kdf_salt: String,
    pub kdf_params: String,
}

/// Everything the server stores at setup. The raw `auth_key` / `recovery_auth` are sent; the
/// server keeps only their SHA-256.
pub struct VaultInit {
    pub schema_version: u32,
    pub kdf_salt: String,
    pub kdf_params: String,
    pub auth_key: Key32,
    pub protected_vault_key: String,
    pub recovery_vault_key: String,
    pub recovery_auth: Key32,
    /// Worker mode: the deployment's `SETUP_TOKEN`. Ignored by direct D1 mode.
    pub setup_token: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for VaultInit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultInit(<redacted>)")
    }
}

/// A sync session. In Worker mode this is the bearer token; keep it in the OS credential store.
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub token: Zeroizing<String>,
    pub expires_at: i64,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// The device identity presented at login. `sealed_name` is an envelope JSON string sealed with
/// the vault key under AAD `hatoba/device/v1/{device_id}`; the server cannot read it.
#[derive(Clone, Debug)]
pub struct DeviceLogin {
    pub device_id: String,
    pub sealed_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultMeta {
    pub schema_version: u32,
    pub kdf_salt: String,
    pub kdf_params: String,
    pub protected_vault_key: String,
    pub recovery_vault_key: String,
    pub seq: u64,
    /// When the remote was set up, in Unix milliseconds. It tells this remote from another one
    /// that holds the same vault, such as a server that was set up again. `None` from a Worker
    /// older than 0.1.7, which does not send it.
    pub created_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteItem {
    pub id: String,
    pub envelope: Option<String>,
    pub revision: u64,
    pub seq: u64,
    pub deleted: bool,
    /// Plaintext `updated_at` as supplied by the pushing client.
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullPage {
    pub items: Vec<RemoteItem>,
    pub next_since: u64,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub id: String,
    /// The server revision this edit is based on; 0 for an item the server has never seen.
    pub base_revision: u64,
    pub deleted: bool,
    pub envelope: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushResult {
    Ok { id: String, revision: u64, seq: u64 },
    Conflict { id: String, server: RemoteItem },
    Error { id: String, error: String },
}

impl PushResult {
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Ok { id, .. } | Self::Conflict { id, .. } | Self::Error { id, .. } => id,
        }
    }
}

pub struct RecoveryUpdate {
    pub recovery_vault_key: String,
    pub recovery_auth: Key32,
}

/// The credential that entitles the caller to replace the metadata. A Worker goes by the session
/// instead, which it revoked if another device replaced the metadata first. Direct D1 mode has no
/// sessions, so there the write applies only while the remote still holds this credential's hash.
pub enum MetaProof {
    /// The password stays the same when another device replaces the recovery code, so the wrapped
    /// key that this device has for that code must also be the remote's.
    Password {
        auth_key: Key32,
        recovery_vault_key: String,
    },
    Recovery(Key32),
}

/// `PUT /v1/vault/password`: atomically replaces the password-derived metadata (and optionally
/// the recovery material); the server revokes all other sessions.
pub struct VaultMetaUpdate {
    pub proof: MetaProof,
    pub kdf_salt: String,
    pub kdf_params: String,
    pub auth_key: Key32,
    pub protected_vault_key: String,
    /// Rotated recovery material, sent as a pair or not at all.
    pub recovery: Option<RecoveryUpdate>,
}

impl std::fmt::Debug for VaultMetaUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultMetaUpdate(<redacted>)")
    }
}

pub struct Recovered {
    pub recovery_vault_key: String,
    pub kdf: KdfInfo,
    /// A restricted session that may only call the password-change endpoint.
    pub session: Session,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDevice {
    pub device_id: String,
    pub device_name: String,
    pub created_at: i64,
    pub last_seen: i64,
    pub expires_at: i64,
    pub current: bool,
}

/// All methods are cancel-safe and never log request or response bodies.
///
/// Implementations keep the current [`Session`] internally: [`login`](Self::login) and
/// [`recover`](Self::recover) install the session they obtain.
#[async_trait]
pub trait SyncBackend: Send + Sync {
    async fn health(&self) -> Result<ServerInfo>;
    async fn prelogin(&self) -> Result<KdfInfo>;
    async fn setup(&self, init: VaultInit) -> Result<()>;
    async fn login(&self, auth_key: &[u8; 32], device: &DeviceLogin) -> Result<Session>;
    /// `POST /v1/recover`: proves possession of the recovery code; installs the restricted session.
    async fn recover(&self, recovery_auth: &[u8; 32], device: &DeviceLogin) -> Result<Recovered>;
    async fn fetch_vault(&self) -> Result<VaultMeta>;
    async fn pull(&self, since_seq: u64, limit: u32) -> Result<PullPage>;
    /// `POST /v1/items`. Results are in request order. Implementations split requests larger
    /// than [`MAX_CHANGES_PER_PUSH`].
    async fn push(&self, changes: Vec<Change>) -> Result<Vec<PushResult>>;
    /// Preferred `(max_items, max_envelope_bytes)` per [`push`](Self::push) call so each call fits
    /// in one backend request and commits locally before the next chunk runs.
    fn max_push_chunk(&self) -> (usize, usize) {
        (MAX_CHANGES_PER_PUSH, usize::MAX)
    }
    /// [`Error::Unauthorized`](crate::Error::Unauthorized) when another device replaced the
    /// password first: nothing changed, and this device has to sign in again.
    async fn update_vault_meta(&self, update: VaultMetaUpdate) -> Result<()>;
    /// Whether the server ends the other devices' sessions when the password or the recovery code
    /// changes. Without that, each round compares the remote's metadata with the local copy.
    fn revokes_sessions(&self) -> bool {
        true
    }
    async fn devices(&self) -> Result<Vec<RemoteDevice>>;
    async fn revoke_device(&self, device_id: &str) -> Result<()>;
    fn set_session(&self, session: Option<Session>);
    /// Forgets every credential held in memory: the session and, in direct D1 mode, the
    /// Cloudflare API token. Later authenticated calls fail with
    /// [`Error::Unauthorized`](crate::Error::Unauthorized) without sending a request. The shell
    /// calls this when it disconnects sync, replaces the backend or locks the vault, so that a
    /// round still holding the backend cannot authenticate.
    fn forget_credentials(&self) {
        self.set_session(None);
    }
}
