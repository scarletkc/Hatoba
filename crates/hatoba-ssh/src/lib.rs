//! Secrets (passwords, private keys, passphrases) are wrapped in [`zeroize::Zeroizing`] and are
//! never logged; neither is terminal content.

mod agent;
mod auth;
pub mod config;
pub mod error;
pub mod exec;
pub mod forward;
mod handler;
pub mod hostkey;
pub mod interactive;
pub mod keys;
pub mod known_hosts;
pub mod local_sh;
mod net;
mod ppk;
pub mod probe;
pub mod proxy;
pub mod remote_command;
pub mod remote_file;
pub mod remote_search;
mod script;
mod server_os;
pub mod session;
pub mod sftp;
pub mod shell;
mod socks;
pub mod stats;
pub mod sudo;
pub mod suggest;
#[cfg(all(test, unix))]
mod test_sh;

pub use config::{SshConfigHost, parse_ssh_config, parse_ssh_config_with_home};
pub use error::{SshError, SshErrorKind};
pub use forward::{DynamicForward, ForwardHandle, LocalForward, RemoteForward};
pub use hostkey::{HostKeyInfo, HostKeyVerifier};
pub use interactive::{Banner, BannerWait, KeyboardInteractive, Prompt, PromptRequest};
pub use keys::{
    GenerateKind, KeyAlgorithm, KeyError, ParsedKey, fingerprint_sha256, generate_key,
    parse_private_key, try_fingerprint_sha256,
};
pub use known_hosts::{KnownHostEntry, KnownHosts, parse_known_hosts};
pub use net::dial;
pub use probe::{tcp_probe, tcp_probe_via};
pub use proxy::{ProxyConfig, ProxyKind};
pub use server_os::{ServerOs, server_os};
pub use session::{
    AuthMethod, ConnectConfig, ExecOutput, JumpHop, MountStats, ServerStats, ShellEnd, ShellEvent,
    ShellHandle, ShellOptions, SshSession, StatsEvent, StatsHandle, connect, target_label,
};
pub use sftp::{FileEntry, RemoteStat, SftpClient, TransferDirection, TransferProgress};
pub use suggest::ServerSuggestions;

/// Waits until `deadline`, or forever without one: a `select!` branch for a deadline that may not
/// be set.
pub async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
