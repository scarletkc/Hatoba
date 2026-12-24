use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use russh::client::{self, ChannelOpenHandle, DisconnectReason, Msg};
use russh::keys::PublicKeyOrCertificate;
use russh::{Channel, Names};
use tokio::sync::{mpsc, watch};

use crate::error::{SshError, SshErrorKind};
use crate::hostkey::{HostKeyInfo, HostKeyVerifier};
use crate::interactive::{Banner, BannerWait, KeyboardInteractive};
use crate::net::ConnectClock;

const CMD_PROBE_0: u8 = 0;
const CMD_PROBE_1: u8 = 1;
const CMD_PLAIN: u8 = 2;
const CMD_WRAPPED: u8 = 3;

#[derive(Debug)]
pub(crate) enum HandlerError {
    Russh(russh::Error),
    HostKeyRejected,
}

impl From<russh::Error> for HandlerError {
    fn from(e: russh::Error) -> Self {
        Self::Russh(e)
    }
}

impl From<HandlerError> for SshError {
    fn from(e: HandlerError) -> Self {
        match e {
            HandlerError::Russh(e) => e.into(),
            HandlerError::HostKeyRejected => SshError::new(
                SshErrorKind::HostKeyRejected,
                "server host key was not accepted",
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CloseReason {
    Local,
    Remote {
        /// The server's own text, often empty.
        message: String,
        /// The same as a technical sentence.
        detail: String,
    },
    Error(SshError),
}

/// State shared between the handler (running inside russh's event loop) and
/// the session / shell / forward tasks.
pub(crate) struct SessionShared {
    closed_tx: watch::Sender<bool>,
    reason: Mutex<Option<CloseReason>>,
    server_id: OnceLock<String>,
    /// Whether commands run under `remote_command`'s `sh` script or as they are. Plain mode latches
    /// at the second early close before the script was ever ready on this connection. Once it was
    /// ready, the host stays on the script, and a script that gets ready also takes the connection
    /// out of plain mode.
    command_mode: AtomicU8,
    remote: Mutex<RemoteRoutes>,
}

/// A connection the server accepted on a remote forward's port, not yet confirmed: the forward
/// confirms it once its destination answers, as `ssh -R` does.
pub(crate) struct Forwarded {
    pub(crate) channel: Channel<Msg>,
    pub(crate) reply: ChannelOpenHandle,
}

#[derive(Default)]
struct RemoteRoutes {
    next_id: u64,
    routes: Vec<RemoteRoute>,
}

struct RemoteRoute {
    id: u64,
    /// The address as the `tcpip-forward` request named it, which the server sends back.
    address: String,
    /// The port the server listens on; 0 until the server names the one it picked.
    port: u32,
    tx: mpsc::UnboundedSender<Forwarded>,
}

impl SessionShared {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            closed_tx: watch::Sender::new(false),
            reason: Mutex::new(None),
            server_id: OnceLock::new(),
            command_mode: AtomicU8::new(CMD_PROBE_0),
            remote: Mutex::new(RemoteRoutes::default()),
        })
    }

    fn routes(&self) -> std::sync::MutexGuard<'_, RemoteRoutes> {
        self.remote.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends the connections the server accepts on `address:port` to `tx` from now on, before
    /// the server is asked to listen there, so that none arrives unrouted. Returns the route's id.
    pub(crate) fn add_remote_route(
        &self,
        address: &str,
        port: u32,
        tx: mpsc::UnboundedSender<Forwarded>,
    ) -> u64 {
        let mut routes = self.routes();
        routes.next_id += 1;
        let id = routes.next_id;
        routes.routes.push(RemoteRoute {
            id,
            address: address.to_owned(),
            port,
            tx,
        });
        id
    }

    pub(crate) fn set_remote_port(&self, id: u64, port: u32) {
        if let Some(route) = self.routes().routes.iter_mut().find(|r| r.id == id) {
            route.port = port;
        }
    }

    pub(crate) fn remove_remote_route(&self, id: u64) {
        self.routes().routes.retain(|r| r.id != id);
    }

    /// Hands a connection the server accepted on `address:port` to its forward. The address the
    /// request named comes back, but not from every server, so the port alone decides when it
    /// does not match; a route still waiting for the port the server picks comes last. A
    /// connection no forward takes is dropped, which refuses it, and `false` returned.
    fn route_forwarded(&self, address: &str, port: u32, forwarded: Forwarded) -> bool {
        let routes = self.routes();
        let route = routes
            .routes
            .iter()
            .find(|r| r.port == port && r.address == address)
            .or_else(|| routes.routes.iter().find(|r| r.port == port))
            .or_else(|| {
                routes
                    .routes
                    .iter()
                    .find(|r| r.port == 0 && r.address == address)
            });
        route.is_some_and(|route| route.tx.send(forwarded).is_ok())
    }

    /// Records the server's identification string. It never changes, so the first one stays.
    pub(crate) fn set_server_id(&self, raw: &[u8]) {
        let id = clean_server_id(raw);
        if !id.is_empty() {
            let _ = self.server_id.set(id);
        }
    }

    pub(crate) fn server_id(&self) -> Option<&str> {
        self.server_id.get().map(String::as_str)
    }

    pub(crate) fn plain_commands(&self) -> bool {
        self.command_mode.load(Ordering::Relaxed) == CMD_PLAIN
    }

    pub(crate) fn note_wrapped_ok(&self) {
        self.command_mode.store(CMD_WRAPPED, Ordering::Relaxed);
    }

    /// Notes a channel that ended before the script was ready. `true` when this latches plain mode:
    /// the second such end before the script was ever ready on this connection.
    pub(crate) fn note_wrapped_failed(&self) -> bool {
        let mut current = self.command_mode.load(Ordering::Relaxed);
        loop {
            let next = match current {
                CMD_PROBE_0 => CMD_PROBE_1,
                CMD_PROBE_1 => CMD_PLAIN,
                _ => return false,
            };
            match self.command_mode.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return current == CMD_PROBE_1,
                Err(actual) => current = actual,
            }
        }
    }

    /// Records why the connection ended (first reason wins) and wakes watchers.
    pub(crate) fn mark_closed(&self, reason: CloseReason) {
        let mut slot = self.reason.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        *slot = Some(reason);
        self.closed_tx.send_replace(true);
    }

    pub(crate) fn is_closed(&self) -> bool {
        *self.closed_tx.borrow()
    }

    pub(crate) fn reason(&self) -> Option<CloseReason> {
        self.reason
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<bool> {
        self.closed_tx.subscribe()
    }
}

pub(crate) fn sanitize(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Longest identification string kept: RFC 4253 §4.2 allows 255 characters with the CR LF.
pub(crate) const MAX_SERVER_ID_CHARS: usize = 255;

fn clean_server_id(raw: &[u8]) -> String {
    let id: String = String::from_utf8_lossy(raw)
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SERVER_ID_CHARS)
        .collect();
    id.trim().to_owned()
}

const MAX_BANNER_CHARS: usize = 16 * 1024;
const MAX_BANNERS: usize = 16;

/// A banner as text to show: CR LF and a lone CR end a line with `\n`, other control characters
/// but tab are dropped, as OpenSSH does, at most [`MAX_BANNER_CHARS`] characters are kept, and
/// leading blank lines and trailing white space are trimmed.
fn clean_banner(raw: &str) -> String {
    let text: String = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .take(MAX_BANNER_CHARS)
        .collect();
    text.trim_start_matches('\n').trim_end().to_owned()
}

pub(crate) struct Banners {
    pub(crate) username: String,
    pub(crate) interactive: Option<Arc<dyn KeyboardInteractive>>,
    pub(crate) waits: mpsc::UnboundedSender<BannerWait>,
}

pub(crate) struct ClientHandler {
    host: String,
    port: u16,
    verifier: Arc<dyn HostKeyVerifier>,
    shared: Arc<SessionShared>,
    clock: Arc<ConnectClock>,
    banners: Banners,
    banners_shown: usize,
}

impl ClientHandler {
    pub(crate) fn new(
        host: String,
        port: u16,
        verifier: Arc<dyn HostKeyVerifier>,
        shared: Arc<SessionShared>,
        clock: Arc<ConnectClock>,
        banners: Banners,
    ) -> Self {
        Self {
            host,
            port,
            verifier,
            shared,
            clock,
            banners,
            banners_shown: 0,
        }
    }
}

impl Drop for ClientHandler {
    fn drop(&mut self) {
        // russh returns before calling `disconnected` if shutting down the transport fails,
        // so dropping the handler guarantees watchers wake even on an abrupt exit.
        let err = SshError::disconnected("connection closed");
        self.shared.mark_closed(CloseReason::Error(err));
    }
}

impl client::Handler for ClientHandler {
    type Error = HandlerError;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let info = HostKeyInfo::from_public_key(&server_public_key.public_key());
        // The user may take as long as they like to confirm a fingerprint.
        let _pause = self.clock.pause();
        if self.verifier.verify(&self.host, self.port, &info).await {
            Ok(true)
        } else {
            Err(HandlerError::HostKeyRejected)
        }
    }

    /// Runs after every key exchange, the first one right after the version exchange, so the
    /// session knows the server's identification string before authentication starts.
    async fn kex_done(
        &mut self,
        _shared_secret: Option<&[u8]>,
        _names: &Names,
        session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        self.shared.set_server_id(session.remote_sshid());
        Ok(())
    }

    async fn auth_banner(
        &mut self,
        banner: &str,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let text = clean_banner(banner);
        let Some(interactive) = &self.banners.interactive else {
            return Ok(());
        };
        if text.is_empty() {
            return Ok(());
        }
        if self.banners_shown == MAX_BANNERS {
            tracing::debug!(
                "ignored a banner from {}:{}: too many",
                self.host,
                self.port
            );
            return Ok(());
        }
        self.banners_shown += 1;
        let shown = interactive.banner(Banner {
            host: self.host.clone(),
            port: self.port,
            username: self.banners.username.clone(),
            text,
        });
        if let Some(wait) = shown {
            // Authentication has ended when nothing receives it any more.
            let _ = self.banners.waits.send(wait);
        }
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let forwarded = Forwarded { channel, reply };
        if !self
            .shared
            .route_forwarded(connected_address, connected_port, forwarded)
        {
            tracing::debug!(
                "refused a connection to {connected_address}:{connected_port}: no forward there"
            );
        }
        Ok(())
    }

    async fn disconnected(
        &mut self,
        reason: DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        match reason {
            DisconnectReason::ReceivedDisconnect(info) => {
                let message = sanitize(&info.message);
                let detail = if message.is_empty() {
                    format!("server closed the connection ({:?})", info.reason_code)
                } else {
                    format!("server closed the connection: {message}")
                };
                self.shared
                    .mark_closed(CloseReason::Remote { message, detail });
                Ok(())
            }
            DisconnectReason::Error(e) => {
                let err = match &e {
                    HandlerError::Russh(r) => SshError::from(r),
                    HandlerError::HostKeyRejected => SshError::new(
                        SshErrorKind::HostKeyRejected,
                        "server host key was not accepted",
                    ),
                };
                let err = err.at(&self.host, self.port);
                self.shared.mark_closed(CloseReason::Error(err));
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_ids_are_cleaned_and_capped() {
        assert_eq!(
            clean_server_id(b"SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5"),
            "SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5"
        );
        assert_eq!(clean_server_id(b" SSH-2.0-x\r\n"), "SSH-2.0-x");
        assert_eq!(
            clean_server_id(b"SSH-2.0-\x1b[31mred\xff"),
            "SSH-2.0-[31mred\u{fffd}"
        );
        let long = format!("SSH-2.0-{}", "a".repeat(400));
        assert_eq!(
            clean_server_id(long.as_bytes()).chars().count(),
            MAX_SERVER_ID_CHARS
        );

        let shared = SessionShared::new();
        assert_eq!(shared.server_id(), None);
        shared.set_server_id(b"\r\n");
        assert_eq!(shared.server_id(), None, "nothing printable is no id");
        shared.set_server_id(b"SSH-2.0-first");
        shared.set_server_id(b"SSH-2.0-second");
        assert_eq!(shared.server_id(), Some("SSH-2.0-first"));
    }

    #[test]
    fn banners_are_cleaned_and_capped() {
        assert_eq!(
            clean_banner(
                "# Tailscale SSH requires an additional check.\n# To authenticate, visit: \
                 https://login.tailscale.com/a/1234\n"
            ),
            "# Tailscale SSH requires an additional check.\n# To authenticate, visit: \
             https://login.tailscale.com/a/1234"
        );
        assert_eq!(
            clean_banner("\r\n\r\nAuthorized use only.\r\n\tMonitored.\r\n\r\n"),
            "Authorized use only.\n\tMonitored."
        );
        // No escape sequence reaches a terminal, and a lone CR cannot hide what came before it.
        assert_eq!(
            clean_banner("\x1b]52;c;ZXZpbA==\x07red\x1b[31m\u{9b}2Jtext\rover\x08"),
            "]52;c;ZXZpbA==red[31m2Jtext\nover"
        );
        assert_eq!(clean_banner("\r\n \t\r\n"), "");
        let long = "a".repeat(MAX_BANNER_CHARS + 10);
        assert_eq!(clean_banner(&long).chars().count(), MAX_BANNER_CHARS);
    }

    struct NoopVerifier;

    #[async_trait::async_trait]
    impl HostKeyVerifier for NoopVerifier {
        async fn verify(&self, _host: &str, _port: u16, _key: &HostKeyInfo) -> bool {
            true
        }
    }

    fn test_handler(shared: &Arc<SessionShared>) -> ClientHandler {
        let (waits, _rx) = mpsc::unbounded_channel();
        ClientHandler::new(
            "example.test".to_owned(),
            22,
            Arc::new(NoopVerifier),
            Arc::clone(shared),
            ConnectClock::new(),
            Banners {
                username: "alice".to_owned(),
                interactive: None,
                waits,
            },
        )
    }

    #[test]
    fn dropping_handler_marks_session_closed_without_disconnected() {
        let shared = SessionShared::new();
        let mut rx = shared.subscribe();
        let handler = test_handler(&shared);
        assert!(!shared.is_closed());

        drop(handler);

        assert!(shared.is_closed());
        assert!(*rx.borrow_and_update());
        match shared.reason() {
            Some(CloseReason::Error(err)) => {
                assert_eq!(err.kind, SshErrorKind::Disconnected);
                assert_eq!(err.message, "connection closed");
            }
            other => panic!("expected disconnected error on handler drop, got {other:?}"),
        }
    }

    #[test]
    fn dropping_handler_preserves_prior_close_reason() {
        let shared = SessionShared::new();
        let handler = test_handler(&shared);
        shared.mark_closed(CloseReason::Remote {
            message: "maintenance".to_owned(),
            detail: String::new(),
        });
        drop(handler);
        let Some(CloseReason::Remote { message, .. }) = shared.reason() else {
            panic!("expected remote disconnect reason");
        };
        assert_eq!(message, "maintenance");

        let local = SessionShared::new();
        let handler = test_handler(&local);
        local.mark_closed(CloseReason::Local);
        drop(handler);
        assert!(matches!(local.reason(), Some(CloseReason::Local)));
    }

    #[test]
    fn plain_commands_latches_only_after_two_early_closes_before_success() {
        let shared = SessionShared::new();
        assert!(!shared.plain_commands());
        assert!(!shared.note_wrapped_failed());
        assert!(!shared.plain_commands());
        assert!(shared.note_wrapped_failed());
        assert!(shared.plain_commands());
        assert!(!shared.note_wrapped_failed());
        assert!(shared.plain_commands());

        let healthy = SessionShared::new();
        assert!(!healthy.note_wrapped_failed());
        healthy.note_wrapped_ok();
        assert!(!healthy.note_wrapped_failed());
        assert!(!healthy.note_wrapped_failed());
        assert!(!healthy.plain_commands());
    }
}
