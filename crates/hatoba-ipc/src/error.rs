//! `detail` is short technical English and never contains secrets.

use serde::Serialize;
use specta::Type;

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Locked,
    NotInitialized,
    AlreadyInitialized,
    WrongPassword,
    WrongRecoveryCode,
    Throttled,
    /// `attempts_left` says how many more wrong PINs the PIN takes.
    WrongPin,
    /// No PIN unlock is possible now; the master password unlocks.
    PinUnavailable,
    /// Touch ID can't be used now (the lid is closed, too many failed fingers, no sensor). Only
    /// macOS produces it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    BiometricUnavailable,
    /// The saved biometric unlock no longer opens on this device (fingerprints changed, the
    /// record is damaged or came from another Mac). `vault_unlock_biometric` removes it.
    BiometricStale,
    NotFound,
    InvalidInput,
    KeyParse,
    /// The imported key is already in the vault; `detail` is the name it has there.
    KeyExists,
    Ssh,
    Sftp,
    SerialNotFound,
    /// Another program, or another tab, has the serial port open.
    SerialBusy,
    /// This user may not open the serial port.
    SerialDenied,
    /// The serial port went away during a session.
    SerialGone,
    /// Any other serial port failure, such as a setting the adapter does not take.
    Serial,
    Sync,
    /// This device is no longer signed in to sync; the master password signs it in again.
    SyncAuth,
    /// The sync server did not accept the Setup Token.
    SetupToken,
    /// This device does not hold the recovery secret that sync setup uploads; a new recovery code
    /// makes one.
    RecoveryMaterialMissing,
    SyncOffline,
    RemoteInitialized,
    RemoteNotInitialized,
    /// Another sync setup (flow A or C, §6.6) is still running.
    SyncSetupBusy,
    /// Sync is already set up on this device, so it cannot join a cloud vault (flow C).
    SyncAlreadyConfigured,
    /// Cloudflare rejected the API token.
    CloudflareToken,
    /// The API token lacks the permission in `permission`.
    CloudflarePermission,
    /// Any other Cloudflare API failure; `cf_code` has Cloudflare's code when it sent one.
    Cloudflare,
    /// A sign-in to Cloudflare did not finish.
    CloudflareSignIn,
    /// Cloudflare no longer accepts the sign-in of the deployment.
    CloudflareSignedOut,
    /// The signed-in user cannot change what `permission` names in the account.
    CloudflareAccess,
    SubdomainRequired,
    SubdomainUnavailable,
    WorkerNameTaken,
    /// An upgrade found no Hatoba Worker with a vault under the name.
    WorkerNotFound,
    /// An upgrade found a Worker newer than the one this build deploys.
    WorkerNewer,
    /// This build does not embed the Worker, so it cannot deploy it.
    NoWorkerBundle,
    /// `http_status` has the status it answered with, when it answered; `detail` is its own
    /// message.
    Ai,
    /// Asked for a Workers AI provider's models, which its base URL does not list.
    AiNoModelList,
    /// A downloaded update does not carry a valid signature from the release key.
    UpdateSignature,
    /// No editor opened the copy of a remote file.
    Editor,
    /// macOS System Settings (Login Items) blocked Hatoba's launch-at-login agent.
    LoginItemBlocked,
    Cancelled,
    Io,
    Internal,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SshErrorKind {
    Dns,
    Refused,
    Timeout,
    Unreachable,
    AuthFailed,
    HostKeyRejected,
    KeyParse,
    Disconnected,
    Protocol,
    Io,
    Channel,
    Sftp,
    Cancelled,
    ProxyUnreachable,
    /// The proxy wants a username and password, or did not accept them.
    ProxyAuth,
    /// The proxy did not open the connection to the server.
    Proxy,
    /// The host or the device default names a proxy that was deleted.
    ProxyMissing,
    /// The jump host did not open the connection to the next hop.
    JumpTunnel,
    /// `host` asks for its password, and none was given.
    PasswordMissing,
    /// The jump host `host` asks for its password, which only the host itself can do.
    JumpPasswordMissing,
    /// `host` names a jump host that was deleted.
    JumpMissing,
    /// The jump hosts of `host` loop, or are too many.
    JumpLoop,
    /// `host` names a key that was deleted.
    KeyMissing,
    /// Something on this computer already listens where a port forward should.
    PortInUse,
    /// This computer cannot listen where a port forward should.
    Listen,
    /// The server did not listen for a remote forward.
    RemoteListen,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloudflarePermission {
    WorkersScripts,
    D1,
}

impl From<hatoba_core::sync::deploy::Permission> for CloudflarePermission {
    fn from(permission: hatoba_core::sync::deploy::Permission) -> Self {
        match permission {
            hatoba_core::sync::deploy::Permission::WorkersScripts => Self::WorkersScripts,
            hatoba_core::sync::deploy::Permission::D1 => Self::D1,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KeyParseErrorKind {
    UnsupportedFormat,
    PassphraseRequired,
    WrongPassphrase,
    UnsupportedAlgorithm,
    SecurityKey,
    Invalid,
}

/// Why a request to a model provider failed, as far as its answer tells for certain.
#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiErrorCause {
    /// The API key or the ChatGPT sign-in was refused.
    Access,
    UnknownModel,
    ContextTooLong,
    /// The account's quota, credit or plan limit is used up.
    Quota,
    RateLimit,
    /// The provider failed or is overloaded.
    Provider,
    Network,
    Other,
}

impl From<hatoba_ai::chat::Cause> for AiErrorCause {
    fn from(cause: hatoba_ai::chat::Cause) -> Self {
        use hatoba_ai::chat::Cause as C;
        match cause {
            C::Access => Self::Access,
            C::UnknownModel => Self::UnknownModel,
            C::ContextTooLong => Self::ContextTooLong,
            C::Quota => Self::Quota,
            C::RateLimit => Self::RateLimit,
            C::Provider => Self::Provider,
            C::Network => Self::Network,
            C::Other => Self::Other,
        }
    }
}

/// Every command rejects with this shape. `detail` is technical English text, safe to show.
#[derive(Debug, Clone, Serialize, Type, thiserror::Error)]
#[error("{code:?}: {detail}")]
pub struct AppError {
    pub code: ErrorCode,
    pub detail: String,
    /// `throttled`: unlock is allowed again at this time.
    pub retry_at: Option<i64>,
    /// `invalid_input`: the offending field's name.
    pub field: Option<String>,
    /// `ssh`: the classified SSH failure.
    pub ssh_kind: Option<SshErrorKind>,
    /// `ssh`: what the failure is about: the address that could not be reached or signed in to,
    /// the one a port forward could not listen on, or the name of the saved host whose settings
    /// keep Hatoba from connecting.
    pub host: Option<String>,
    /// The port of an address in `host`.
    pub port: Option<u16>,
    /// `key_parse`: why the private key could not be read.
    pub key_kind: Option<KeyParseErrorKind>,
    /// `cloudflare_permission`: the permission the API token lacks. `cloudflare_access`: what the
    /// signed-in user cannot change.
    pub permission: Option<CloudflarePermission>,
    /// `cloudflare`: Cloudflare's numeric error code, when it sent one.
    pub cf_code: Option<u32>,
    /// `ai`: the HTTP status the provider answered with.
    pub http_status: Option<u16>,
    /// `ai`: why the request for a summary or a side question failed.
    pub ai_cause: Option<AiErrorCause>,
    /// `wrong_pin`: wrong PINs still allowed; at 0 only the master password unlocks.
    pub attempts_left: Option<u32>,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            retry_at: None,
            field: None,
            ssh_kind: None,
            host: None,
            port: None,
            key_kind: None,
            permission: None,
            cf_code: None,
            http_status: None,
            ai_cause: None,
            attempts_left: None,
        }
    }

    pub fn locked() -> Self {
        Self::new(ErrorCode::Locked, "vault is locked")
    }

    pub fn not_found(what: &str) -> Self {
        Self::new(ErrorCode::NotFound, format!("{what} not found"))
    }

    pub fn invalid(field: &str, detail: impl Into<String>) -> Self {
        Self {
            field: Some(field.to_owned()),
            ..Self::new(ErrorCode::InvalidInput, detail)
        }
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, detail)
    }

    pub fn io(err: impl std::fmt::Display) -> Self {
        Self::new(ErrorCode::Io, err.to_string())
    }

    pub fn ssh(kind: SshErrorKind, detail: impl Into<String>) -> Self {
        Self {
            ssh_kind: Some(kind),
            ..Self::new(ErrorCode::Ssh, detail)
        }
    }

    pub fn local(err: hatoba_local::LocalError) -> Self {
        match err {
            hatoba_local::LocalError::UnknownShell(_) => Self::not_found("shell"),
            hatoba_local::LocalError::Closed => Self::not_found("session"),
            other => Self::io(other),
        }
    }

    pub fn key(kind: KeyParseErrorKind, detail: impl Into<String>) -> Self {
        Self {
            key_kind: Some(kind),
            ..Self::new(ErrorCode::KeyParse, detail)
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::io(e)
    }
}

impl From<hatoba_core::Error> for AppError {
    fn from(e: hatoba_core::Error) -> Self {
        use hatoba_core::Error as E;
        let detail = e.to_string();
        match e {
            E::Locked => Self::locked(),
            E::VaultNotInitialized => Self::new(ErrorCode::NotInitialized, detail),
            E::VaultAlreadyInitialized => Self::new(ErrorCode::AlreadyInitialized, detail),
            E::WrongPassword => Self::new(ErrorCode::WrongPassword, detail),
            E::WrongRecoveryCode => Self::new(ErrorCode::WrongRecoveryCode, detail),
            E::Throttled { retry_at } => Self {
                retry_at: Some(retry_at),
                ..Self::new(ErrorCode::Throttled, detail)
            },
            E::WrongPin { attempts_left } => Self {
                attempts_left: Some(attempts_left),
                ..Self::new(ErrorCode::WrongPin, detail)
            },
            E::PinUnavailable => Self::new(ErrorCode::PinUnavailable, detail),
            E::ItemNotFound(_) => Self::new(ErrorCode::NotFound, detail),
            E::InvalidItem(_) => Self::new(ErrorCode::InvalidInput, detail),
            E::EmptyPassword => Self::invalid("password", detail),
            E::Io(_) => Self::new(ErrorCode::Io, detail),
            E::Offline | E::RateLimited { .. } => Self::new(ErrorCode::SyncOffline, detail),
            E::Unauthorized => Self::new(ErrorCode::SyncAuth, detail),
            E::InvalidSetupToken => Self::new(ErrorCode::SetupToken, detail),
            E::RecoveryMaterialMissing => Self::new(ErrorCode::RecoveryMaterialMissing, detail),
            E::D1Permission => Self {
                permission: Some(CloudflarePermission::D1),
                ..Self::new(ErrorCode::CloudflarePermission, detail)
            },
            E::RemoteNotInitialized => Self::new(ErrorCode::RemoteNotInitialized, detail),
            E::RemoteInitialized => Self::new(ErrorCode::RemoteInitialized, detail),
            E::SyncAlreadyConfigured => Self::new(ErrorCode::SyncAlreadyConfigured, detail),
            E::InvalidUrl(_) => Self::invalid("url", detail),
            E::InvalidIdentifier(field) => Self::invalid(field, detail),
            E::CloudflareToken => Self::new(ErrorCode::CloudflareToken, detail),
            E::CloudflarePermission(p) => Self {
                permission: Some(p.into()),
                ..Self::new(ErrorCode::CloudflarePermission, detail)
            },
            E::CloudflareAccess(p) => Self {
                permission: Some(p.into()),
                ..Self::new(ErrorCode::CloudflareAccess, detail)
            },
            E::CloudflareSignIn => Self::new(ErrorCode::CloudflareSignIn, detail),
            E::CloudflareSignedOut => Self::new(ErrorCode::CloudflareSignedOut, detail),
            E::Cloudflare { code, .. } => Self {
                cf_code: code,
                ..Self::new(ErrorCode::Cloudflare, detail)
            },
            E::SubdomainRequired => Self::new(ErrorCode::SubdomainRequired, detail),
            E::SubdomainUnavailable => Self::new(ErrorCode::SubdomainUnavailable, detail),
            E::WorkerNameTaken => Self::new(ErrorCode::WorkerNameTaken, detail),
            E::WorkerNotFound => Self::new(ErrorCode::WorkerNotFound, detail),
            E::WorkerNewer => Self::new(ErrorCode::WorkerNewer, detail),
            E::Cancelled => Self::new(ErrorCode::Cancelled, detail),
            E::SyncNotConfigured
            | E::Server(_)
            | E::Protocol(_)
            | E::Unsupported
            | E::VaultMismatch => Self::new(ErrorCode::Sync, detail),
            _ => Self::internal(detail),
        }
    }
}

/// The adapters' messages never carry a key, a URL or request content: an HTTP error keeps
/// the provider's own message in `detail`.
impl From<hatoba_ai::AiError> for AppError {
    fn from(e: hatoba_ai::AiError) -> Self {
        use hatoba_ai::AiError as E;
        match e {
            E::Cancelled => Self::new(ErrorCode::Cancelled, "cancelled"),
            E::InvalidUrl(message) => Self::invalid("base_url", message),
            E::NoModelList => Self::new(ErrorCode::AiNoModelList, e.to_string()),
            E::Http { status, message } => Self {
                http_status: Some(status),
                ..Self::new(ErrorCode::Ai, message)
            },
            E::Config(message)
            | E::SignIn(message)
            | E::Outdated(message)
            | E::Network(message)
            | E::Connect(message)
            | E::Setup(message)
            | E::Protocol(message)
            | E::Blocked(message)
            | E::UnsupportedContentType(message) => Self::new(ErrorCode::Ai, message),
        }
    }
}

impl From<hatoba_ai::chat::ChatError> for AppError {
    fn from(e: hatoba_ai::chat::ChatError) -> Self {
        Self {
            ai_cause: Some(e.cause.into()),
            ..e.error.into()
        }
    }
}

impl From<hatoba_ssh::SshError> for AppError {
    fn from(e: hatoba_ssh::SshError) -> Self {
        use hatoba_ssh::SshErrorKind as K;
        let kind = match e.kind {
            K::Dns => SshErrorKind::Dns,
            K::Refused => SshErrorKind::Refused,
            K::Timeout => SshErrorKind::Timeout,
            K::Unreachable => SshErrorKind::Unreachable,
            K::AuthFailed => SshErrorKind::AuthFailed,
            K::HostKeyRejected => SshErrorKind::HostKeyRejected,
            K::KeyParse => SshErrorKind::KeyParse,
            K::Disconnected => SshErrorKind::Disconnected,
            K::Protocol => SshErrorKind::Protocol,
            K::Io => SshErrorKind::Io,
            K::Channel => SshErrorKind::Channel,
            K::Sftp => SshErrorKind::Sftp,
            K::Cancelled => SshErrorKind::Cancelled,
            K::ProxyUnreachable => SshErrorKind::ProxyUnreachable,
            K::ProxyAuth => SshErrorKind::ProxyAuth,
            K::Proxy => SshErrorKind::Proxy,
            K::JumpTunnel => SshErrorKind::JumpTunnel,
            K::PortInUse => SshErrorKind::PortInUse,
            K::Listen => SshErrorKind::Listen,
            K::RemoteListen => SshErrorKind::RemoteListen,
            K::Other => SshErrorKind::Other,
        };
        let code = match kind {
            SshErrorKind::Sftp => ErrorCode::Sftp,
            SshErrorKind::Cancelled => ErrorCode::Cancelled,
            _ => ErrorCode::Ssh,
        };
        let (host, port) = e.at.unzip();
        Self {
            ssh_kind: Some(kind),
            host,
            port,
            ..Self::new(code, e.message)
        }
    }
}

impl From<hatoba_ssh::KeyError> for AppError {
    fn from(e: hatoba_ssh::KeyError) -> Self {
        use hatoba_ssh::KeyError as K;
        let kind = match &e {
            K::UnsupportedFormat => KeyParseErrorKind::UnsupportedFormat,
            K::PassphraseRequired => KeyParseErrorKind::PassphraseRequired,
            K::WrongPassphrase => KeyParseErrorKind::WrongPassphrase,
            K::UnsupportedAlgorithm(_) => KeyParseErrorKind::UnsupportedAlgorithm,
            K::SecurityKey => KeyParseErrorKind::SecurityKey,
            K::Invalid(_) => KeyParseErrorKind::Invalid,
        };
        Self::key(kind, e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_errors_say_what_to_do() {
        use hatoba_core::Error as E;
        let code = |e: E| AppError::from(e).code;
        assert_eq!(code(E::Unauthorized), ErrorCode::SyncAuth);
        assert_eq!(code(E::InvalidSetupToken), ErrorCode::SetupToken);
        assert_eq!(code(E::CloudflareToken), ErrorCode::CloudflareToken);
        let no_secret = code(E::RecoveryMaterialMissing);
        assert_eq!(no_secret, ErrorCode::RecoveryMaterialMissing);
        let refused = AppError::from(E::D1Permission);
        assert_eq!(refused.code, ErrorCode::CloudflarePermission);
        assert_eq!(refused.permission, Some(CloudflarePermission::D1));
    }
}
