use serde::{Deserialize, Serialize};
use specta::Type;

use super::SyncKind;
use crate::error::KeyParseErrorKind;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VaultState {
    Uninitialized,
    Locked,
    Unlocked,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct VaultStatus {
    pub state: VaultState,
    /// Consecutive failed unlock attempts.
    pub failed_attempts: u32,
    /// While throttled, the next attempt is allowed at this time.
    pub retry_at: Option<i64>,
    pub sync_kind: SyncKind,
    pub biometric_available: bool,
    pub biometric_enabled: bool,
    pub pin_enabled: bool,
    /// The PIN also works after the app restarts.
    pub pin_persist: bool,
    /// The PIN can unlock now (the lock screen asks for it instead of the master password).
    pub pin_unlock: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    Password,
    Key,
    Agent,
    Ask,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    /// This device's default proxy, if it has one.
    DeviceDefault,
    Direct,
    /// The saved proxy in `proxy_id`.
    Proxy,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct HostView {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    /// It can be replaced but never read back.
    pub has_password: bool,
    pub key_id: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// Shared by the hosts of every kind: lower comes first, and 0 (no place yet) after every
    /// place.
    pub sort: i64,
    pub jump_host_id: Option<String>,
    /// With a jump host, the jump host's choice applies instead.
    pub proxy_mode: ProxyMode,
    /// The saved proxy, when `proxy_mode` is `proxy`.
    pub proxy_id: Option<String>,
    pub note: String,
    /// What the AI assistant is told about the host.
    pub ai_notes: String,
    pub updated_at: i64,
    /// Device-local, never synced.
    pub last_connected_at: Option<i64>,
    /// The server's operating system from its SSH identification string on the last connection from
    /// this device, such as `ubuntu`. Device-local, like `last_connected_at`.
    pub os: Option<String>,
    /// The host's terminals show the server's resource usage on this device.
    /// Device-local, like `last_connected_at`, and off until turned on.
    pub show_stats: bool,
    /// Device-local, like `last_connected_at`, and on until turned off.
    pub dashboard: bool,
    /// Environment variables the terminal asks the server to set.
    pub env: Vec<HostEnvVar>,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct HostInput {
    /// `None` creates a new host.
    pub id: Option<String>,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_kind: AuthKind,
    /// `None` keeps the saved password.
    pub password: Option<String>,
    pub key_id: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub jump_host_id: Option<String>,
    pub proxy_mode: ProxyMode,
    /// Required when `proxy_mode` is `proxy`, ignored otherwise.
    pub proxy_id: Option<String>,
    pub note: String,
    /// At most 16 KB of UTF-8.
    pub ai_notes: String,
    /// Names are trimmed; see `hatoba_core::model::check_host_env` for the rules.
    pub env: Vec<HostEnvVar>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
pub struct HostEnvVar {
    pub name: String,
    pub value: String,
}

/// Its password never leaves Rust: only whether one is saved.
#[derive(Debug, Clone, Serialize, Type)]
pub struct TelnetHostView {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    /// Empty to type it by hand.
    pub username: String,
    pub has_password: bool,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// The place in the hosts page's custom order, as for SSH hosts.
    pub sort: i64,
    pub proxy_mode: ProxyMode,
    pub proxy_id: Option<String>,
    pub note: String,
    pub ai_notes: String,
    pub updated_at: i64,
    /// Device-local, as for SSH hosts.
    pub last_connected_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct TelnetHostInput {
    pub id: Option<String>,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    /// `None` keeps the saved password; empty removes it.
    pub password: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub proxy_mode: ProxyMode,
    /// Required when `proxy_mode` is `proxy`, ignored otherwise.
    pub proxy_id: Option<String>,
    pub note: String,
    /// At most 16 KB of UTF-8.
    pub ai_notes: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SerialParity {
    None,
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SerialFlowControl {
    None,
    /// RTS/CTS.
    Hardware,
    /// XON/XOFF.
    Software,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct SerialHostView {
    pub id: String,
    pub name: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: SerialParity,
    pub stop_bits: u8,
    pub flow_control: SerialFlowControl,
    /// The port it is on at this device, such as `COM3`, or `None` until one is chosen here.
    /// Device-local, like `last_connected_at`.
    pub serial_port: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// The place in the hosts page's custom order, as for SSH hosts.
    pub sort: i64,
    pub note: String,
    pub ai_notes: String,
    pub updated_at: i64,
    /// Device-local, as for SSH hosts.
    pub last_connected_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct SerialHostInput {
    pub id: Option<String>,
    /// Empty to name the host after its port.
    pub name: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: SerialParity,
    pub stop_bits: u8,
    pub flow_control: SerialFlowControl,
    /// Kept on this device only.
    pub serial_port: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub note: String,
    /// At most 16 KB of UTF-8.
    pub ai_notes: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct SerialPortView {
    pub path: String,
    /// What the adapter calls itself, for a USB port.
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GroupView {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub sort: i32,
    /// Device-local, and on until turned off.
    pub dashboard: bool,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct GroupInput {
    pub id: Option<String>,
    pub name: String,
    pub parent_id: Option<String>,
    pub sort: i32,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TagCount {
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImportSource {
    SshConfig,
    Xshell,
    Finalshell,
    Mobaxterm,
    Putty,
    Securecrt,
    Tabby,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ImportPreview {
    /// The file, folder or registry key the hosts were read from; `None` when nothing was found
    /// where the client keeps its sessions.
    pub location: Option<String>,
    /// The client encrypted the file, so nothing could be read from it.
    pub encrypted: bool,
    pub candidates: Vec<ImportCandidate>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ImportCandidate {
    /// Identifies it within the source, for `hosts_import`.
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    /// The folder it is in, its names joined by ` / `.
    pub folder: Option<String>,
    /// The private key file an import with keys reads: the first one that exists, otherwise the
    /// first one listed.
    pub identity_file: Option<String>,
    /// Whether `identity_file` exists, so that importing keys would read it.
    pub identity_file_found: bool,
    /// The client keeps the private key itself, so it is not imported; the key's name there, or
    /// empty when the session does not name it.
    pub kept_key: Option<String>,
    /// The jump host: a `ProxyJump` value, another session's name, or gateways.
    pub jump: Option<String>,
    /// The proxy it imports, such as `SOCKS5 127.0.0.1:1080`.
    pub proxy: Option<String>,
    /// A proxy setting that is not imported, such as `ProxyCommand …`: the host connects
    /// without it.
    pub skipped_proxy: Option<String>,
    /// A host with the same name exists.
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ImportResult {
    pub hosts_created: u32,
    pub keys_imported: u32,
    pub warnings: Vec<ImportWarning>,
}

/// What an import left out of one host, or why it left out the host itself.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct ImportWarning {
    /// Its [`ImportCandidate::id`], because two hosts can have the same name.
    pub id: String,
    pub problems: Vec<ImportProblem>,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportProblem {
    /// Not one of the files the user agreed to have read, as when it appeared after the preview.
    KeyUnlisted {
        path: String,
    },
    KeyUnreadable {
        path: String,
    },
    KeyPassphrase {
        path: String,
    },
    /// The host signs in with the SSH agent, which has to hold the key.
    KeyOnSecurityKey {
        path: String,
    },
    KeyRejected {
        path: String,
        reason: KeyParseErrorKind,
    },
    /// See [`ImportCandidate::kept_key`].
    KeyKept {
        key: String,
    },
    /// See [`ImportCandidate::skipped_proxy`].
    ProxySkipped {
        proxy: String,
    },
    ProxyRejected {
        proxy: String,
        reason: ImportProxyReason,
    },
    JumpMissing {
        jump: String,
    },
    /// Never holds the value, which can be a secret.
    EnvRejected {
        name: String,
        reason: ImportEnvReason,
    },
    NoteTooLong,
    /// The host was not imported.
    HostTooLarge,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImportProxyReason {
    Address,
    Username,
    UsernameColon,
    TooLong,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImportEnvReason {
    Name,
    NameTooLong,
    Value,
    ValueTooLong,
    TooMany,
    TooLarge,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProbeResult {
    pub id: String,
    pub online: bool,
    pub latency_ms: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyKind {
    Socks5,
    Http,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProxyView {
    pub id: String,
    pub name: String,
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    /// Empty when the proxy needs no sign-in.
    pub username: String,
    /// It can be replaced but never read back.
    pub has_password: bool,
    /// Hosts that name this proxy (not those that use it as the device default).
    pub host_ids: Vec<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct ProxyInput {
    /// `None` creates a new proxy.
    pub id: Option<String>,
    pub name: String,
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    pub username: String,
    /// `None` keeps the saved password, an empty string removes it.
    pub password: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KeyAlgorithm {
    Ed25519,
    Ecdsa,
    Rsa,
    Mldsa44Ed25519,
    Mldsa87P384,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct KeyView {
    pub id: String,
    pub name: String,
    pub algorithm: KeyAlgorithm,
    pub bits: u32,
    pub public_key: String,
    pub fingerprint: String,
    pub comment: String,
    pub has_passphrase: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// IDs of the hosts that use this key.
    pub used_by: Vec<String>,
}

/// The host keys trusted for one address and port.
#[derive(Debug, Clone, Serialize, Type)]
pub struct KnownHostView {
    /// The address as typed, never the resolved IP, as the host key check looks it up.
    pub host: String,
    pub port: u16,
    /// One per key type, the first trusted first.
    pub keys: Vec<KnownHostKeyView>,
    /// IDs of the saved SSH hosts at this address and port.
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct KnownHostKeyView {
    pub key_type: String,
    /// The OpenSSH public key line.
    pub public_key: String,
    pub fingerprint: String,
    pub trusted_at: i64,
}

/// A host key found in an OpenSSH `known_hosts` file.
#[derive(Debug, Clone, Serialize, Type)]
pub struct KnownHostCandidate {
    pub id: String,
    /// As the file names it, or as the saved host does when the file hashes the name or matches
    /// it with a pattern.
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint: String,
    pub status: KnownHostImportStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum KnownHostImportStatus {
    New,
    /// This key is already trusted for the address and port.
    Trusted,
    /// Another key of the type is trusted for the address and port, and the import keeps it.
    Differs,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct KnownHostsImportPreview {
    /// The file read.
    pub location: String,
    pub candidates: Vec<KnownHostCandidate>,
    /// Hashed names that match no saved host.
    pub hashed: u32,
    /// Other names and lines left out: patterns that match no saved host, certificate
    /// authorities, revoked keys, key types Hatoba never checks, and lines that don't parse.
    pub skipped: u32,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct KeyImportInput {
    pub name: String,
    /// Pasted private key text; ignored when `path` is set.
    pub private_key: Option<String>,
    /// A file chosen in the native dialog, which Rust reads.
    pub path: Option<String>,
    pub passphrase: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GenerateAlgorithm {
    Ed25519,
    Rsa,
    Mldsa44Ed25519,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct KeyGenerateInput {
    pub name: String,
    pub algorithm: GenerateAlgorithm,
    pub comment: String,
    pub passphrase: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct SnippetView {
    pub id: String,
    pub name: String,
    /// It can have several lines.
    pub command: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct SnippetInput {
    /// `None` creates a new snippet.
    pub id: Option<String>,
    pub name: String,
    pub command: String,
    pub tags: Vec<String>,
}

/// Every list the workspace holds in memory, read in one pass under a single vault lock.
#[derive(Debug, Clone, Serialize, Type)]
pub struct WorkspaceSnapshot {
    pub hosts: Vec<HostView>,
    pub telnet_hosts: Vec<TelnetHostView>,
    pub serial_hosts: Vec<SerialHostView>,
    pub groups: Vec<GroupView>,
    pub tags: Vec<TagCount>,
    pub keys: Vec<KeyView>,
    pub proxies: Vec<ProxyView>,
    pub snippets: Vec<SnippetView>,
}
