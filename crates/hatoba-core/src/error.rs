//! Error messages never contain secrets, item contents, envelopes or tokens: at most an item id or
//! a short, server-supplied error code.

use crate::sync::deploy::Permission;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the vault is locked")]
    Locked,
    #[error("the vault has not been created yet")]
    VaultNotInitialized,
    #[error("the vault has already been created")]
    VaultAlreadyInitialized,
    #[error("wrong master password")]
    WrongPassword,
    #[error("wrong recovery code")]
    WrongRecoveryCode,
    #[error("too many failed attempts, retry at {retry_at}")]
    Throttled {
        /// Unix epoch milliseconds after which another attempt is allowed.
        retry_at: i64,
    },
    #[error("item not found: {0}")]
    ItemNotFound(String),
    #[error("invalid item: {0}")]
    InvalidItem(String),
    #[error("the password must not be empty")]
    EmptyPassword,
    #[error("the supplied vault key does not match this vault")]
    WrongVaultKey,
    /// At 0 attempts left, the PIN works again only after an unlock with the master password.
    #[error("wrong PIN, {attempts_left} attempts left")]
    WrongPin { attempts_left: u32 },
    /// No PIN unlock is possible now: none is set, it ran out of attempts, or the app restarted
    /// while it lives only in memory. The master password unlocks.
    #[error("PIN unlock is not available; use the master password")]
    PinUnavailable,
    #[error("the remote vault is not the vault stored on this device")]
    VaultMismatch,
    /// The local vault has no recovery material to upload (it was restored from the cloud).
    #[error("recovery material is not available on this device")]
    RecoveryMaterialMissing,

    #[error("decryption failed")]
    Decrypt,
    #[error("invalid data: {0}")]
    Format(String),
    #[error("unsupported version: {0}")]
    UnsupportedVersion(String),
    #[error("unacceptable KDF parameters: {0}")]
    WeakKdfParams(String),
    #[error("random number generator failure")]
    Random,

    #[error("database error: {0}")]
    Store(#[from] rusqlite::Error),
    /// JSON (de)serialisation error. Never includes the offending value.
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("internal state poisoned")]
    Poisoned,

    #[error("offline: the sync server could not be reached")]
    Offline,
    #[error("sync authentication expired")]
    Unauthorized,
    #[error("invalid setup token")]
    InvalidSetupToken,
    /// The remote has no vault yet (`/v1/prelogin` answered 404).
    #[error("the remote has not been initialised")]
    RemoteNotInitialized,
    /// The remote already holds a vault (health says so, or setup answered 409). Joining it is
    /// flow C (`sync::join_remote_vault`).
    #[error("the remote already holds a vault")]
    RemoteInitialized,
    #[error("rate limited by the sync server")]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("sync is not configured")]
    SyncNotConfigured,
    #[error("sync is already set up on this device")]
    SyncAlreadyConfigured,
    /// Any other server-side failure; the string is a short code, never user data.
    #[error("sync server error: {0}")]
    Server(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("invalid URL or identifier: {0}")]
    InvalidUrl(String),
    /// Names the setup form's field that holds the malformed ID.
    #[error("malformed {0}")]
    InvalidIdentifier(&'static str),
    #[error("the Cloudflare API token lacks D1 permissions")]
    D1Permission,
    #[error("not supported by this sync backend")]
    Unsupported,
    /// The sync round stopped because the shell disconnected or replaced its connection. Nothing
    /// failed: the vault holds what the round's last completed step wrote.
    #[error("sync round cancelled")]
    Cancelled,

    #[error("Cloudflare rejected the API token")]
    CloudflareToken,
    #[error("the Cloudflare API token lacks the {0} permission")]
    CloudflarePermission(Permission),
    #[error("Cloudflare API error: HTTP {status}{}", code.map(|c| format!(", code {c}")).unwrap_or_default())]
    Cloudflare { status: u16, code: Option<u32> },
    /// A sign-in to Cloudflare did not finish: the browser never came back, or its answer could
    /// not be used.
    #[error("the Cloudflare sign-in did not finish")]
    CloudflareSignIn,
    /// Cloudflare no longer accepts the access token of a sign-in: it expired or was revoked.
    #[error("the Cloudflare sign-in has expired")]
    CloudflareSignedOut,
    /// The signed-in user cannot do this in the account.
    #[error("the Cloudflare sign-in lacks {0} in this account")]
    CloudflareAccess(Permission),
    #[error("the account has no workers.dev subdomain")]
    SubdomainRequired,
    #[error("the workers.dev subdomain is not available")]
    SubdomainUnavailable,
    #[error("another Worker already has this name")]
    WorkerNameTaken,
    #[error("no Hatoba Worker with a vault has this name")]
    WorkerNotFound,
    /// An upgrade found a Worker newer than the bundled one, which it never replaces.
    #[error("the Worker is newer than the one this app deploys")]
    WorkerNewer,
}

impl Error {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::VaultNotInitialized => "vault_not_initialized",
            Self::VaultAlreadyInitialized => "vault_already_initialized",
            Self::WrongPassword => "wrong_password",
            Self::WrongRecoveryCode => "wrong_recovery_code",
            Self::Throttled { .. } => "throttled",
            Self::ItemNotFound(_) => "item_not_found",
            Self::InvalidItem(_) => "invalid_item",
            Self::EmptyPassword => "empty_password",
            Self::WrongVaultKey => "wrong_vault_key",
            Self::WrongPin { .. } => "wrong_pin",
            Self::PinUnavailable => "pin_unavailable",
            Self::VaultMismatch => "vault_mismatch",
            Self::RecoveryMaterialMissing => "recovery_material_missing",
            Self::Decrypt => "decrypt_failed",
            Self::Format(_) => "invalid_format",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::WeakKdfParams(_) => "weak_kdf_params",
            Self::Random => "random_failure",
            Self::Store(_) => "store",
            Self::Json(_) => "json",
            Self::Io(_) => "io",
            Self::Poisoned => "poisoned",
            Self::Offline => "offline",
            Self::Unauthorized => "unauthorized",
            Self::InvalidSetupToken => "invalid_setup_token",
            Self::RemoteNotInitialized => "remote_not_initialized",
            Self::RemoteInitialized => "remote_initialized",
            Self::RateLimited { .. } => "rate_limited",
            Self::SyncNotConfigured => "sync_not_configured",
            Self::SyncAlreadyConfigured => "sync_already_configured",
            Self::Server(_) => "server",
            Self::Protocol(_) => "protocol",
            Self::InvalidUrl(_) => "invalid_url",
            Self::InvalidIdentifier(_) => "invalid_identifier",
            Self::D1Permission => "d1_permission",
            Self::Unsupported => "unsupported",
            Self::Cancelled => "cancelled",
            Self::CloudflareToken => "cloudflare_token",
            Self::CloudflarePermission(_) => "cloudflare_permission",
            Self::Cloudflare { .. } => "cloudflare",
            Self::CloudflareSignIn => "cloudflare_sign_in",
            Self::CloudflareSignedOut => "cloudflare_signed_out",
            Self::CloudflareAccess(_) => "cloudflare_access",
            Self::SubdomainRequired => "subdomain_required",
            Self::SubdomainUnavailable => "subdomain_unavailable",
            Self::WorkerNameTaken => "worker_name_taken",
            Self::WorkerNotFound => "worker_not_found",
            Self::WorkerNewer => "worker_newer",
        }
    }

    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Offline | Self::RateLimited { .. } | Self::Server(_)
        )
    }
}
