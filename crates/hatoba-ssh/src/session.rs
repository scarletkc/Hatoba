use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use russh::client::{self, Handle, Msg};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect, kex};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::auth::{self, AuthContext};
use crate::error::{SshError, SshErrorKind};
use crate::forward::{self, DynamicForward, ForwardHandle, LocalForward, RemoteForward, host_port};
use crate::handler::{Banners, ClientHandler, CloseReason, SessionShared};
use crate::hostkey::HostKeyVerifier;
use crate::interactive::KeyboardInteractive;
use crate::net::{ConnectClock, Phase, ceil_ms, tcp_connect};
use crate::proxy::{self, ProxyConfig};
use crate::server_os::{ServerOs, server_os};
use crate::sftp::SftpClient;
use crate::shell;
pub use crate::shell::{ShellEnd, ShellEvent, ShellHandle, ShellOptions};
use crate::stats;
pub use crate::stats::{MountStats, ServerStats, StatsEvent, StatsHandle};
use crate::suggest::{self, ServerSuggestions};

pub(crate) const MAX_EXEC_OUTPUT: usize = 64 * 1024 * 1024;
/// How long the round trip measured through a proxy may take before the proxy's own answer
/// time stands in for it.
const PROXY_PING_TIMEOUT: Duration = Duration::from_secs(2);
/// How long after one of a connection's exec channels closed a channel the server refuses is
/// still opened again ([`ExecChannels`]).
const REOPEN_GRACE: Duration = Duration::from_secs(1);
const REOPEN_PAUSE: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub enum AuthMethod {
    /// Also answers a lone password prompt of keyboard-interactive.
    Password(Zeroizing<String>),
    PrivateKey {
        openssh: Zeroizing<String>,
        passphrase: Option<Zeroizing<String>>,
    },
    Agent,
    /// What the `ssh` command does without saved credentials: the ssh-agent identities
    /// (skipped when no agent runs), then [`AuthMethod::Ask`]. When the server hangs up while
    /// the agent identities are tried (too many authentication failures), [`connect`]
    /// connects again with [`AuthMethod::Ask`].
    AgentThenAsk,
    /// The server's keyboard-interactive prompts, or else (also when they fail) the login
    /// password asked through [`ConnectConfig::keyboard_interactive`] and used once.
    Ask,
    None,
}

impl fmt::Debug for AuthMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Password(_) => "AuthMethod::Password(<redacted>)",
            Self::PrivateKey { .. } => "AuthMethod::PrivateKey { <redacted> }",
            Self::Agent => "AuthMethod::Agent",
            Self::AgentThenAsk => "AuthMethod::AgentThenAsk",
            Self::Ask => "AuthMethod::Ask",
            Self::None => "AuthMethod::None",
        })
    }
}

#[derive(Debug, Clone)]
pub struct JumpHop {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthMethod,
    /// Empty uses the platform's agent: `SSH_AUTH_SOCK`, or the OpenSSH pipe on Windows.
    pub agent_sockets: Vec<String>,
}

pub fn target_label(username: &str, host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("{username}@[{host}]:{port}")
    } else {
        format!("{username}@{host}:{port}")
    }
}

#[derive(Clone)]
pub struct ConnectConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthMethod,
    /// ProxyJump chain, outermost (first to connect) first.
    pub jump: Vec<JumpHop>,
    /// SOCKS5 or HTTP proxy for the TCP connection of the first hop: the first jump host, or
    /// the target when there is none. Later hops go through the earlier ones.
    pub proxy: Option<ProxyConfig>,
    /// Time spent waiting for the host key verifier or the user is not counted.
    pub connect_timeout: Duration,
    /// Zero disables.
    pub keepalive_interval: Duration,
    /// `0` = never.
    pub keepalive_max: u32,
    pub keyboard_interactive: Option<Arc<dyn KeyboardInteractive>>,
    pub agent_sockets: Vec<String>,
}

impl ConnectConfig {
    pub fn new(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        auth: AuthMethod,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            username: username.into(),
            auth,
            jump: Vec::new(),
            proxy: None,
            connect_timeout: Duration::from_secs(15),
            keepalive_interval: Duration::from_secs(30),
            keepalive_max: 3,
            keyboard_interactive: None,
            agent_sockets: Vec::new(),
        }
    }
}

impl fmt::Debug for ConnectConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("auth", &self.auth)
            .field("jump", &self.jump)
            .field("proxy", &self.proxy)
            .field("connect_timeout", &self.connect_timeout)
            .field("keepalive_interval", &self.keepalive_interval)
            .field("keepalive_max", &self.keepalive_max)
            .field("agent_sockets", &self.agent_sockets)
            .finish_non_exhaustive()
    }
}

/// NIST-curve ECDH exchanges, which OpenSSH offers by default but russh does not. Many
/// older network switches have nothing newer.
const ECDH_KEX: [kex::Name; 3] = [
    kex::ECDH_SHA2_NISTP256,
    kex::ECDH_SHA2_NISTP384,
    kex::ECDH_SHA2_NISTP521,
];

fn russh_config(cfg: &ConnectConfig, known_key_types: &[String]) -> Arc<client::Config> {
    let mut preferred = russh::Preferred::default();
    // Where OpenSSH lists them: after curve25519, before Diffie-Hellman.
    let exchanges = preferred.kex.to_mut();
    exchanges.retain(|name| !ECDH_KEX.contains(name));
    let at = exchanges
        .iter()
        .position(|name| *name == kex::DH_GEX_SHA256)
        .unwrap_or(exchanges.len());
    exchanges.splice(at..at, ECDH_KEX);
    preferred.key.to_mut().sort_by_key(|algorithm| {
        let key_type = if matches!(algorithm, russh::keys::Algorithm::Rsa { .. }) {
            "ssh-rsa"
        } else {
            algorithm.as_str()
        };
        !known_key_types.iter().any(|known| known == key_type)
    });
    let keepalive = (!cfg.keepalive_interval.is_zero()).then_some(cfg.keepalive_interval);
    // Backstop for writes that stall on a dead peer (keepalives cannot help
    // while the event loop is blocked in `write`), and for keepalive replies
    // that never arrive.
    let inactivity = keepalive
        .filter(|_| cfg.keepalive_max > 0)
        .map(|i| i.saturating_mul(cfg.keepalive_max.saturating_add(2)));
    Arc::new(client::Config {
        preferred,
        keepalive_interval: keepalive,
        keepalive_max: cfg.keepalive_max as usize,
        inactivity_timeout: inactivity,
        nodelay: true,
        ..client::Config::default()
    })
}

struct Hop {
    handle: Handle<ClientHandler>,
    shared: Arc<SessionShared>,
    /// TCP connect time, or the proxy's answer time (only for the hop reached over TCP).
    rtt: Option<Duration>,
}

struct HopSpec<'a> {
    host: &'a str,
    port: u16,
    username: &'a str,
    auth: &'a AuthMethod,
    agent_sockets: &'a [String],
}

async fn connect_hop(
    config: &Arc<client::Config>,
    spec: &HopSpec<'_>,
    via: Option<&Handle<ClientHandler>>,
    proxy: Option<&ProxyConfig>,
    verifier: &Arc<dyn HostKeyVerifier>,
    interactive: Option<&Arc<dyn KeyboardInteractive>>,
    budget: Duration,
) -> Result<Hop, SshError> {
    let clock = ConnectClock::new();
    let shared = SessionShared::new();
    let (banner_waits, banners) = mpsc::unbounded_channel();
    let banners = tokio::sync::Mutex::new(banners);
    let handler = ClientHandler::new(
        spec.host.to_owned(),
        spec.port,
        Arc::clone(verifier),
        Arc::clone(&shared),
        Arc::clone(&clock),
        Banners {
            username: spec.username.to_owned(),
            interactive: interactive.cloned(),
            waits: banner_waits,
        },
    );

    let work = async {
        let (mut handle, rtt) = match via {
            None => {
                let (stream, rtt) = match proxy {
                    Some(proxy) => proxy::open_tunnel(proxy, spec.host, spec.port, &clock).await?,
                    None => tcp_connect(spec.host, spec.port, &clock).await?,
                };
                clock.set_phase(Phase::Handshake);
                let handle = client::connect_stream(Arc::clone(config), stream, handler)
                    .await
                    .map_err(|e| {
                        let e = SshError::from(e);
                        // Some proxies confirm at once and only then try the server, so a
                        // server they cannot reach shows up as the tunnel closing here.
                        if proxy.is_some() && e.kind == SshErrorKind::Disconnected {
                            SshError::new(
                                SshErrorKind::Proxy,
                                format!(
                                    "the connection through the proxy closed before the SSH \
                                     handshake finished: {}",
                                    e.message
                                ),
                            )
                        } else {
                            e
                        }
                    })?;
                (handle, Some(rtt))
            }
            Some(previous) => {
                clock.set_phase(Phase::Channel);
                let channel = previous
                    .channel_open_direct_tcpip(spec.host, u32::from(spec.port), "127.0.0.1", 0)
                    .await
                    .map_err(|e| {
                        let mut e = SshError::from(e);
                        if e.kind == SshErrorKind::Channel {
                            e.kind = SshErrorKind::JumpTunnel;
                        }
                        e.with_context(&format!(
                            "jump host could not open a tunnel to {}",
                            host_port(spec.host, spec.port)
                        ))
                    })?;
                clock.set_phase(Phase::Handshake);
                let handle =
                    client::connect_stream(Arc::clone(config), channel.into_stream(), handler)
                        .await?;
                (handle, None)
            }
        };
        clock.set_phase(Phase::Auth);
        let ctx = AuthContext {
            host: spec.host,
            port: spec.port,
            username: spec.username,
            interactive,
            clock: &clock,
            shared: &shared,
            agent_sockets: spec.agent_sockets,
            banners: &banners,
        };
        auth::authenticate(&mut handle, &ctx, spec.auth).await?;
        Ok::<_, SshError>((handle, rtt))
    };

    let (handle, rtt) = clock.run(budget, work).await??;
    Ok(Hop {
        handle,
        shared: Arc::clone(&shared),
        rtt,
    })
}

/// Time spent in the `verifier` or the keyboard-interactive callback does not count, nor does the
/// server's wait after a banner the callback shows.
pub async fn connect(
    cfg: ConnectConfig,
    verifier: Arc<dyn HostKeyVerifier>,
) -> Result<SshSession, SshError> {
    let interactive = cfg.keyboard_interactive.as_ref();

    let mut specs: Vec<HopSpec<'_>> = cfg
        .jump
        .iter()
        .map(|j| HopSpec {
            host: &j.host,
            port: j.port,
            username: &j.username,
            auth: &j.auth,
            agent_sockets: &j.agent_sockets,
        })
        .collect();
    specs.push(HopSpec {
        host: &cfg.host,
        port: cfg.port,
        username: &cfg.username,
        auth: &cfg.auth,
        agent_sockets: &cfg.agent_sockets,
    });
    let total = specs.len();

    let mut jumps: Vec<JumpConn> = Vec::new();
    let mut first_rtt = None;
    let mut last: Option<Hop> = None;
    for (i, spec) in specs.iter().enumerate() {
        let known_key_types = verifier.known_key_types(spec.host, spec.port).await;
        let config = russh_config(&cfg, &known_key_types);
        let via = jumps.last().map(|j| j.handle.as_ref());
        let proxy = cfg.proxy.as_ref().filter(|_| i == 0);
        let mut hop = connect_hop(
            &config,
            spec,
            via,
            proxy,
            &verifier,
            interactive,
            cfg.connect_timeout,
        )
        .await;
        if let Err(e) = &hop
            && auth::agent_exhausted(e)
        {
            tracing::debug!("connecting again without ssh-agent: {}", e.message);
            let ask = HopSpec {
                auth: &AuthMethod::Ask,
                ..*spec
            };
            hop = connect_hop(
                &config,
                &ask,
                via,
                proxy,
                &verifier,
                interactive,
                cfg.connect_timeout,
            )
            .await;
        }
        let hop = hop.map_err(|e| {
            let e = e.at(spec.host, spec.port);
            if total > 1 {
                e.with_context(&format!(
                    "hop {}/{} ({})",
                    i + 1,
                    total,
                    host_port(spec.host, spec.port)
                ))
            } else {
                e
            }
        })?;
        if first_rtt.is_none() {
            first_rtt = hop.rtt;
        }
        if i + 1 < total {
            jumps.push(JumpConn {
                label: host_port(spec.host, spec.port),
                handle: Arc::new(hop.handle),
                shared: hop.shared,
            });
        } else {
            last = Some(hop);
        }
    }
    let hop = last.ok_or_else(|| SshError::other("no hop to connect to"))?;
    let has_proxy = cfg.proxy.is_some();
    let initial_latency = LatencyState {
        ms: first_rtt.map(ceil_ms).unwrap_or(0),
        pending: has_proxy,
    };

    let inner = Arc::new(Inner {
        handle: Arc::new(hop.handle),
        jumps,
        shared: hop.shared,
        exec: ExecChannels::default(),
        latency: watch::Sender::new(initial_latency),
        bg_cancel: CancellationToken::new(),
        host: cfg.host,
        port: cfg.port,
        username: cfg.username,
    });
    spawn_jump_monitor(&inner);
    if has_proxy {
        spawn_proxy_ping(&inner);
    }
    Ok(SshSession { inner })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LatencyState {
    ms: u32,
    pending: bool,
}

struct JumpConn {
    label: String,
    /// Must stay alive for as long as the tunnel through it is used.
    handle: Arc<Handle<ClientHandler>>,
    shared: Arc<SessionShared>,
}

/// The proxy's answer says little about the network (some answer before they connect), so the
/// first hop's round trip is measured through the tunnel in the background instead of blocking
/// `connect()`.
fn spawn_proxy_ping(inner: &Arc<Inner>) {
    let (first_handle, first_shared) = inner.jumps.first().map_or_else(
        || (Arc::clone(&inner.handle), Arc::clone(&inner.shared)),
        |j| (Arc::clone(&j.handle), Arc::clone(&j.shared)),
    );
    let session_shared = Arc::clone(&inner.shared);
    let cancel = inner.bg_cancel.clone();
    let weak = Arc::downgrade(inner);
    tokio::spawn(async move {
        let mut first_closed = first_shared.subscribe();
        let mut session_closed = session_shared.subscribe();
        let started = Instant::now();
        let measured = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            _ = first_closed.wait_for(|c| *c) => None,
            _ = session_closed.wait_for(|c| *c) => None,
            res = tokio::time::timeout(PROXY_PING_TIMEOUT, first_handle.send_ping()) => {
                // russh's `send_ping()` returns `Ok(())` even when the transport closes while
                // awaiting the pong, so confirm the hop is still open.
                match res {
                    Ok(Ok(()))
                        if !first_shared.is_closed()
                            && !first_handle.is_closed()
                            && !session_shared.is_closed() =>
                    {
                        Some(ceil_ms(started.elapsed()))
                    }
                    _ => None,
                }
            }
        };
        let Some(inner) = weak.upgrade() else {
            return;
        };
        inner.latency.send_modify(|s| {
            if let Some(ms) = measured {
                s.ms = ms;
            }
            s.pending = false;
        });
    });
}

/// Watches the jump hosts of a tunnelled connection and marks the inner session closed as soon as
/// any jump host ends, with zero polling timers. Direct connections need no monitor because
/// [`ClientHandler`]'s `Drop` marks the session closed even when russh exits before calling
/// `Handler::disconnected`.
fn spawn_jump_monitor(inner: &Arc<Inner>) {
    if inner.jumps.is_empty() {
        return;
    }
    let jumps: Vec<(String, Arc<SessionShared>)> = inner
        .jumps
        .iter()
        .map(|j| (j.label.clone(), Arc::clone(&j.shared)))
        .collect();
    let shared = Arc::clone(&inner.shared);
    let handle = Arc::clone(&inner.handle);
    let cancel = inner.bg_cancel.clone();
    tokio::spawn(async move {
        if watch_jumps(jumps, &shared, &cancel).await {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        }
    });
}

/// Waits for `cancel`, `shared` closing, or any jump host closing. When a jump host closes first,
/// marks `shared` closed with the jump's cause and returns `true`.
async fn watch_jumps(
    jumps: Vec<(String, Arc<SessionShared>)>,
    shared: &SessionShared,
    cancel: &CancellationToken,
) -> bool {
    if jumps.is_empty() {
        return false;
    }
    let mut inner_closed = shared.subscribe();
    let waiters: Vec<_> = jumps
        .into_iter()
        .map(|(label, jump_shared)| {
            Box::pin(async move {
                let mut rx = jump_shared.subscribe();
                let _ = rx.wait_for(|c| *c).await;
                (label, jump_shared)
            })
        })
        .collect();
    let any_jump_closed = futures::future::select_all(waiters);
    let (label, jump_shared) = tokio::select! {
        biased;
        () = cancel.cancelled() => return false,
        _ = inner_closed.wait_for(|c| *c) => return false,
        ((label, jump_shared), _, _) = any_jump_closed => (label, jump_shared),
    };
    let cause = match jump_shared.reason() {
        Some(CloseReason::Error(e)) => e.message,
        Some(CloseReason::Remote { detail, .. }) => detail,
        _ => "connection closed".to_owned(),
    };
    let err = SshError::disconnected(format!(
        "the connection through jump host {label} was lost: {cause}"
    ));
    shared.mark_closed(CloseReason::Error(err));
    true
}

struct Inner {
    handle: Arc<Handle<ClientHandler>>,
    jumps: Vec<JumpConn>,
    shared: Arc<SessionShared>,
    exec: ExecChannels,
    latency: watch::Sender<LatencyState>,
    bg_cancel: CancellationToken,
    host: String,
    port: u16,
    username: String,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.bg_cancel.cancel();
    }
}

/// The exec channels of a connection that [`SshSession::exec_output`] holds or is opening. A
/// server allows only so many sessions on one connection (OpenSSH's `MaxSessions`, 10 by
/// default), and the shell, the resource usage readout and SFTP may hold some. When the server
/// refuses an exec channel while another of these is open or opening, the call waits, and opens
/// its channel again once one closes, instead of failing a command that runs beside others. The
/// server frees a closed channel's session only once it has handled the close, which can come
/// after it handled the next open, so for [`REOPEN_GRACE`] after a close a refused channel is
/// opened again every [`REOPEN_PAUSE`] first.
#[derive(Default)]
struct ExecChannels {
    state: Mutex<ExecState>,
    changed: Notify,
    /// Taken by a command that opens a second channel beside its first
    /// ([`SshSession::exec_pair_turn`]).
    pairs: tokio::sync::Mutex<()>,
}

#[derive(Clone, Copy, Default)]
struct ExecState {
    open: usize,
    opening: usize,
    closes: u64,
    closed_at: Option<Instant>,
}

impl ExecChannels {
    fn state(&self) -> ExecState {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut ExecState)) {
        change(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.notify_waiters();
    }
}

struct Opening(Option<SshSession>);

impl Opening {
    fn new(session: &SshSession) -> Self {
        session.inner.exec.update(|s| s.opening += 1);
        Self(Some(session.clone()))
    }

    fn opened(mut self) -> ExecSlot {
        let session = self.0.take().expect("an opening is taken once");
        session.inner.exec.update(|s| {
            s.opening -= 1;
            s.open += 1;
        });
        ExecSlot(session)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        if let Some(session) = self.0.take() {
            session.inner.exec.update(|s| s.opening -= 1);
        }
    }
}

pub(crate) struct ExecSlot(SshSession);

impl Drop for ExecSlot {
    fn drop(&mut self) {
        self.0.inner.exec.update(|s| {
            s.open -= 1;
            s.closes += 1;
            s.closed_at = Some(Instant::now());
        });
    }
}

enum OpenFailure {
    Refused(SshError),
    Failed(SshError),
}

#[derive(Debug, Clone, Default)]
pub struct ExecOutput {
    /// `None` if the command was killed by a signal.
    pub exit_status: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub(crate) enum ExecStep {
    More,
    Ended,
}

impl ExecOutput {
    /// Takes in a message of the command's exec channel. The channel has ended at its close, or
    /// when it goes away after the server accepted the command or the command exited; before
    /// that, its going away is the connection's error.
    pub(crate) fn take_msg(
        &mut self,
        session: &SshSession,
        accepted: &mut bool,
        msg: Option<ChannelMsg>,
    ) -> Result<ExecStep, SshError> {
        match msg {
            Some(ChannelMsg::Success) => *accepted = true,
            Some(ChannelMsg::Failure) => {
                return Err(SshError::channel("the server refused to run the command"));
            }
            Some(ChannelMsg::Data { data }) => push_output(&mut self.stdout, &data)?,
            Some(ChannelMsg::ExtendedData { data, .. }) => push_output(&mut self.stderr, &data)?,
            Some(ChannelMsg::ExitStatus { exit_status }) => self.exit_status = Some(exit_status),
            Some(ChannelMsg::Close) => return Ok(ExecStep::Ended),
            Some(_) => {}
            None => {
                if self.exit_status.is_some() || *accepted {
                    return Ok(ExecStep::Ended);
                }
                return Err(session.close_error());
            }
        }
        Ok(ExecStep::More)
    }
}

/// Appends `data` to one stream of a command's output, which holds at most [`MAX_EXEC_OUTPUT`].
pub(crate) fn push_output(to: &mut Vec<u8>, data: &[u8]) -> Result<(), SshError> {
    if to.len() + data.len() > MAX_EXEC_OUTPUT {
        return Err(SshError::other("command output is too large"));
    }
    to.extend_from_slice(data);
    Ok(())
}

/// The connection closes when the last clone, shell, SFTP client and forward are gone, or on
/// [`disconnect`](Self::disconnect).
#[derive(Clone)]
pub struct SshSession {
    inner: Arc<Inner>,
}

impl fmt::Debug for SshSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshSession")
            .field("host", &self.inner.host)
            .field("port", &self.inner.port)
            .field("username", &self.inner.username)
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl SshSession {
    /// At least 1. Through a proxy, starts at the proxy handshake duration and updates once the
    /// background SSH keepalive ping to the first hop answers.
    pub fn latency_ms(&self) -> u32 {
        self.inner.latency.borrow().ms
    }

    /// Returns the measured latency once any background proxy ping has settled, or `None` while
    /// the ping is still in flight.
    pub fn settled_latency_ms(&self) -> Option<u32> {
        let state = *self.inner.latency.borrow();
        (!state.pending).then_some(state.ms)
    }

    /// Waits for any in-flight background proxy ping to finish (returning immediately for direct
    /// connections) and yields the settled latency in milliseconds.
    pub async fn wait_latency_ms(&self) -> u32 {
        let mut rx = self.inner.latency.subscribe();
        let _ = rx.wait_for(|s| !s.pending).await;
        rx.borrow().ms
    }

    pub fn host(&self) -> &str {
        &self.inner.host
    }

    pub fn port(&self) -> u16 {
        self.inner.port
    }

    pub fn username(&self) -> &str {
        &self.inner.username
    }

    /// The identification string the target server sent in the version exchange, such as
    /// `SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5`, with control characters dropped and at most
    /// 255 characters. `None` when nothing printable was sent.
    pub fn server_id(&self) -> Option<&str> {
        self.inner.shared.server_id()
    }

    pub fn server_os(&self) -> Option<ServerOs> {
        self.server_id().and_then(server_os)
    }

    pub fn is_closed(&self) -> bool {
        self.inner.shared.is_closed() || self.inner.handle.is_closed()
    }

    pub async fn closed(&self) -> SshError {
        let mut rx = self.inner.shared.subscribe();
        let _ = rx.wait_for(|closed| *closed).await;
        self.close_error()
    }

    pub(crate) fn shared(&self) -> &Arc<SessionShared> {
        &self.inner.shared
    }

    pub(crate) fn handle(&self) -> &Handle<ClientHandler> {
        &self.inner.handle
    }

    pub(crate) fn close_error(&self) -> SshError {
        match self.inner.shared.reason() {
            Some(CloseReason::Error(e)) => e,
            Some(CloseReason::Remote { detail, .. }) => SshError::disconnected(detail),
            Some(CloseReason::Local) => SshError::disconnected("disconnected by the client"),
            None => SshError::disconnected("connection closed"),
        }
    }

    pub async fn disconnect(&self) {
        self.inner.shared.mark_closed(CloseReason::Local);
        let _ = self
            .inner
            .handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
        for jump in self.inner.jumps.iter().rev() {
            let _ = jump
                .handle
                .disconnect(Disconnect::ByApplication, "", "en")
                .await;
        }
    }

    async fn open_channel(&self) -> Result<Channel<Msg>, SshError> {
        if self.is_closed() {
            return Err(self.close_error());
        }
        self.inner
            .handle
            .channel_open_session()
            .await
            .map_err(SshError::from)
    }

    /// Output arrives batched (every 8 ms or 32 KB) on the returned receiver. When the consumer
    /// falls behind, the shell task keeps draining the SSH channel into a bounded buffer, so a
    /// stalled tab cannot block other channels on the shared connection, and reports the output it
    /// drops as `ShellEvent::Skipped`.
    pub async fn open_shell(
        &self,
        opts: ShellOptions,
    ) -> Result<(ShellHandle, mpsc::Receiver<ShellEvent>), SshError> {
        let channel = self.open_channel().await?;
        shell::start(self, channel, opts).await
    }

    /// A server whose identification string names a system other than Linux gets
    /// [`StatsEvent::Unsupported`] without anything being run on it.
    pub async fn open_stats(
        &self,
        interval: Duration,
    ) -> Result<(StatsHandle, mpsc::Receiver<StatsEvent>), SshError> {
        self.sample(interval, false).await
    }

    /// Like [`open_stats`](Self::open_stats), with every mounted filesystem in
    /// [`ServerStats::mounts`] as well, read every fifth reading.
    pub async fn open_dashboard_stats(
        &self,
        interval: Duration,
    ) -> Result<(StatsHandle, mpsc::Receiver<StatsEvent>), SshError> {
        self.sample(interval, true).await
    }

    async fn sample(
        &self,
        interval: Duration,
        mounts: bool,
    ) -> Result<(StatsHandle, mpsc::Receiver<StatsEvent>), SshError> {
        match self.server_os() {
            Some(os @ (ServerOs::FreeBsd | ServerOs::NetBsd | ServerOs::Windows)) => {
                Ok(stats::unsupported(os.name()))
            }
            _ => {
                let channel = self.open_channel().await?;
                stats::start(self, channel, interval, mounts).await
            }
        }
    }

    /// Read over an exec channel that closes once it has answered. `None` for a server whose
    /// identification string names FreeBSD, NetBSD or Windows, on which nothing is run.
    pub async fn suggestions(&self) -> Result<Option<ServerSuggestions>, SshError> {
        match self.server_os() {
            Some(ServerOs::FreeBsd | ServerOs::NetBsd | ServerOs::Windows) => Ok(None),
            _ => suggest::read(self).await.map(Some),
        }
    }

    pub async fn sftp(&self) -> Result<SftpClient, SshError> {
        let mut channel = self.open_channel().await?;
        let requested = async {
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(SshError::from)?;
            wait_request_reply(&mut channel, "sftp subsystem")
                .await
                .map_err(|e| SshError::new(SshErrorKind::Sftp, e.message))
        }
        .await;
        if let Err(e) = requested {
            let _ = channel.close().await;
            return Err(e);
        }
        SftpClient::start(self.clone(), channel.into_stream()).await
    }

    pub async fn local_forward(&self, fwd: LocalForward) -> Result<ForwardHandle, SshError> {
        forward::start_local(self.clone(), fwd).await
    }

    /// Fails when the server refuses to listen there.
    pub async fn remote_forward(&self, fwd: RemoteForward) -> Result<ForwardHandle, SshError> {
        forward::start_remote(self.clone(), fwd).await
    }

    pub async fn dynamic_forward(&self, fwd: DynamicForward) -> Result<ForwardHandle, SshError> {
        forward::start_dynamic(self.clone(), fwd).await
    }

    /// Runs `command` and returns `(exit status, stdout)`. If the command is
    /// killed by a signal the status is 255. `stdin`, if given, is sent to the
    /// command; stdin is always closed afterwards. Each call opens an exec channel of its own;
    /// several can run at once, and one whose channel the server refuses while another is open
    /// waits for that one to close and opens its channel again.
    pub async fn exec(
        &self,
        command: &str,
        stdin: Option<Vec<u8>>,
    ) -> Result<(u32, Vec<u8>), SshError> {
        let out = self.exec_output(command, stdin).await?;
        Ok((out.exit_status.unwrap_or(255), out.stdout))
    }

    pub async fn exec_output(
        &self,
        command: &str,
        stdin: Option<Vec<u8>>,
    ) -> Result<ExecOutput, SshError> {
        let (mut reader, writer, _slot) = self.open_exec_channel().await?;
        writer
            .half()
            .exec(true, command.as_bytes().to_vec())
            .await
            .map_err(SshError::from)?;

        let feed = async {
            if let Some(data) = stdin {
                writer.half().data_bytes(Bytes::from(data)).await?;
            }
            writer.half().eof().await
        };
        tokio::pin!(feed);
        let mut feed_done = false;

        let mut out = ExecOutput::default();
        let mut accepted = false;
        loop {
            tokio::select! {
                result = &mut feed, if !feed_done => {
                    feed_done = true;
                    if let Err(e) = result {
                        // The command may legitimately exit without reading stdin.
                        tracing::debug!("exec: writing stdin ended early: {e}");
                    }
                }
                msg = reader.wait() => {
                    if let ExecStep::Ended = out.take_msg(self, &mut accepted, msg)? {
                        break;
                    }
                }
            }
        }
        writer.ended();
        Ok(out)
    }

    /// Opens and splits a session channel for [`exec_output`](Self::exec_output), its write half
    /// in an [`ExecWriter`], counted in the connection's [`ExecChannels`] while the slot lives. A
    /// channel the server refuses is opened again once another exec channel of the connection
    /// closes, while one is open or opening; with none, the refusal is the error.
    pub(crate) async fn open_exec_channel(
        &self,
    ) -> Result<(ChannelReadHalf, ExecWriter, ExecSlot), SshError> {
        self.open_exec_channel_beside(0).await
    }

    /// [`open_exec_channel`](Self::open_exec_channel) for a caller that holds `held` exec channels
    /// of the connection already, which it does not wait for: a refusal while it holds the only
    /// ones open is the error.
    pub(crate) async fn open_exec_channel_beside(
        &self,
        held: usize,
    ) -> Result<(ChannelReadHalf, ExecWriter, ExecSlot), SshError> {
        let channels = &self.inner.exec;
        loop {
            let closes = channels.state().closes;
            let refused = match self.try_open_exec_channel().await {
                Ok(opened) => return Ok(opened),
                Err(OpenFailure::Failed(e)) => return Err(e),
                Err(OpenFailure::Refused(e)) => e,
            };
            loop {
                let changed = channels.changed.notified();
                tokio::pin!(changed);
                // Registered before the check, so a change in between still wakes it.
                changed.as_mut().enable();
                let state = channels.state();
                if state.closes != closes {
                    break;
                }
                // The server may not have freed the session of one that just closed yet.
                if state
                    .closed_at
                    .is_some_and(|at| at.elapsed() < REOPEN_GRACE)
                {
                    tokio::time::sleep(REOPEN_PAUSE).await;
                    break;
                }
                // A channel opening may open, and then close.
                if state.open > held || state.opening > 0 {
                    changed.await;
                    continue;
                }
                return Err(refused);
            }
            tracing::debug!("exec: opening a channel the server refused again");
        }
    }

    /// Lets one command at a time hold a first exec channel while it opens a second: commands
    /// that each held one and waited for another would otherwise take every session the server
    /// allows and wait for good.
    pub(crate) async fn exec_pair_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.exec.pairs.lock().await
    }

    /// Opens and splits a session channel once. The open runs in a task of its own: a call
    /// dropped while the server has yet to confirm the channel would otherwise leave it open on
    /// both sides once the confirmation comes, with nothing holding it to close it.
    async fn try_open_exec_channel(
        &self,
    ) -> Result<(ChannelReadHalf, ExecWriter, ExecSlot), OpenFailure> {
        let (tx, rx) = oneshot::channel();
        let session = self.clone();
        let opening = Opening::new(self);
        tokio::spawn(async move {
            let opened = if session.is_closed() {
                drop(opening);
                Err(OpenFailure::Failed(session.close_error()))
            } else {
                match session.inner.handle.channel_open_session().await {
                    Ok(channel) => {
                        let (reader, writer) = channel.split();
                        Ok((reader, ExecWriter::new(writer), opening.opened()))
                    }
                    Err(e @ russh::Error::ChannelOpenFailure(_)) => {
                        drop(opening);
                        Err(OpenFailure::Refused(SshError::from(e)))
                    }
                    Err(e) => {
                        drop(opening);
                        Err(OpenFailure::Failed(SshError::from(e)))
                    }
                }
            };
            // Unsent or unreceived because the call was dropped, the writer closes the channel.
            let _ = tx.send(opened);
        });
        rx.await
            .unwrap_or_else(|_| Err(OpenFailure::Failed(self.close_error())))
    }
}

/// The write half of an exec channel. Dropped before the channel ended (a timeout or a stop drops
/// [`SshSession::exec_output`] midway, or it gave up on the command), it sends the channel's Close:
/// the halves of a split channel send nothing when dropped, so the server would keep the channel,
/// and a command still reading stdin would wait for the rest of it for good.
pub(crate) struct ExecWriter {
    half: Option<ChannelWriteHalf<Msg>>,
    ended: AtomicBool,
}

impl ExecWriter {
    fn new(half: ChannelWriteHalf<Msg>) -> Self {
        Self {
            half: Some(half),
            ended: AtomicBool::new(false),
        }
    }

    pub(crate) fn half(&self) -> &ChannelWriteHalf<Msg> {
        self.half.as_ref().expect("taken only when dropped")
    }

    pub(crate) fn ended(&self) {
        self.ended.store(true, Ordering::Relaxed);
    }
}

impl Drop for ExecWriter {
    fn drop(&mut self) {
        if self.ended.load(Ordering::Relaxed) {
            return;
        }
        if let (Some(half), Ok(runtime)) = (self.half.take(), tokio::runtime::Handle::try_current())
        {
            runtime.spawn(async move {
                let _ = half.close().await;
            });
        }
    }
}

pub(crate) async fn wait_request_reply(
    channel: &mut Channel<Msg>,
    what: &str,
) -> Result<(), SshError> {
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure) => {
                return Err(SshError::channel(format!(
                    "the server refused the {what} request"
                )));
            }
            Some(ChannelMsg::Close) | None => {
                return Err(SshError::channel(format!(
                    "the channel closed while waiting for the {what} request"
                )));
            }
            Some(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::{Algorithm, HashAlg};

    fn config() -> ConnectConfig {
        ConnectConfig::new("demo.example", 22, "demo", AuthMethod::None)
    }

    #[test]
    fn known_rsa_prefers_sha2_and_preserves_the_default_algorithms() {
        let cfg = russh_config(&config(), &["ssh-rsa".to_owned()]);
        let keys = cfg.preferred.key.as_ref();
        assert_eq!(
            keys[0],
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha512)
            }
        );
        assert_eq!(
            keys[1],
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha256)
            }
        );
        assert_eq!(keys[2], Algorithm::Rsa { hash: None });
        let defaults = russh::Preferred::default();
        let others: Vec<_> = defaults
            .key
            .iter()
            .filter(|algorithm| !matches!(algorithm, Algorithm::Rsa { .. }))
            .cloned()
            .collect();
        assert_eq!(&keys[3..], others.as_slice());
        assert_eq!(
            cfg.preferred.kex,
            russh_config(&config(), &[]).preferred.kex
        );
    }

    #[test]
    fn nist_ecdh_sits_between_curve25519_and_diffie_hellman() {
        let cfg = russh_config(&config(), &[]);
        let exchanges = &cfg.preferred.kex;
        let defaults = russh::Preferred::default().kex;
        let at = defaults
            .iter()
            .position(|name| *name == kex::DH_GEX_SHA256)
            .unwrap();
        assert_eq!(exchanges[at - 1], kex::CURVE25519_PRE_RFC_8731);
        assert_eq!(exchanges[..at], defaults[..at]);
        assert_eq!(exchanges[at..at + 3], ECDH_KEX);
        assert_eq!(exchanges[at + 3..], defaults[at..]);
    }

    #[test]
    fn unknown_or_unsupported_types_do_not_change_or_extend_the_defaults() {
        let defaults = russh::Preferred::default();
        for known in [
            Vec::new(),
            vec!["ssh-dss".to_owned(), "unsupported".to_owned()],
        ] {
            assert_eq!(russh_config(&config(), &known).preferred.key, defaults.key);
        }
    }

    /// The other tests compare with `Preferred::default()`, which loses the same algorithms when a
    /// russh feature is left out of `Cargo.toml`.
    #[test]
    fn the_feature_set_provides_the_algorithms_servers_expect() {
        let cfg = russh_config(&config(), &[]);
        let preferred = &cfg.preferred;
        let ciphers: Vec<&str> = preferred.cipher.iter().map(AsRef::as_ref).collect();
        for cipher in [
            "chacha20-poly1305@openssh.com",
            "aes256-gcm@openssh.com",
            "aes256-ctr",
        ] {
            assert!(
                ciphers.contains(&cipher),
                "{cipher} missing from {ciphers:?}"
            );
        }
        let exchanges: Vec<&str> = preferred.kex.iter().map(AsRef::as_ref).collect();
        for exchange in [
            "mlkem768x25519-sha256",
            "curve25519-sha256",
            "ecdh-sha2-nistp256",
            "diffie-hellman-group14-sha256",
        ] {
            assert!(
                exchanges.contains(&exchange),
                "{exchange} missing from {exchanges:?}"
            );
        }
        let keys: Vec<&str> = preferred.key.iter().map(Algorithm::as_str).collect();
        assert_eq!(
            keys,
            [
                "ssh-ed25519",
                "ecdsa-sha2-nistp256",
                "ecdsa-sha2-nistp384",
                "ecdsa-sha2-nistp521",
                "rsa-sha2-512",
                "rsa-sha2-256",
                "ssh-rsa",
                "ssh-mldsa44-ed25519",
                "ssh-mldsa87-p384",
            ]
        );
    }

    #[test]
    fn multiple_known_types_keep_their_relative_default_order() {
        let known = vec!["ssh-rsa".to_owned(), "ssh-ed25519".to_owned()];
        let cfg = russh_config(&config(), &known);
        assert_eq!(cfg.preferred.key[0], Algorithm::Ed25519);
        assert_eq!(
            cfg.preferred.key[1],
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha512)
            }
        );
    }

    #[tokio::test]
    async fn watch_jumps_marks_inner_closed_when_any_jump_dies() {
        let jump_a = SessionShared::new();
        let jump_b = SessionShared::new();
        let inner = SessionShared::new();
        let cancel = CancellationToken::new();

        let jumps = vec![
            ("bastion-1:22".to_owned(), Arc::clone(&jump_a)),
            ("bastion-2:2222".to_owned(), Arc::clone(&jump_b)),
        ];
        let s = Arc::clone(&inner);
        let c = cancel.clone();
        let task = tokio::spawn(async move { watch_jumps(jumps, &s, &c).await });

        jump_b.mark_closed(CloseReason::Remote {
            message: String::new(),
            detail: "jump rebooting".to_owned(),
        });

        let jump_triggered = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("watch_jumps should wake immediately")
            .unwrap();
        assert!(jump_triggered);
        assert!(inner.is_closed());
        match inner.reason() {
            Some(CloseReason::Error(err)) => {
                assert_eq!(err.kind, SshErrorKind::Disconnected);
                assert!(err.message.contains("bastion-2:2222"), "{err}");
                assert!(err.message.contains("jump rebooting"), "{err}");
            }
            other => panic!("expected jump-host disconnect error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn watch_jumps_exits_without_overwriting_when_inner_closes_or_cancelled() {
        let jump = SessionShared::new();
        let inner = SessionShared::new();
        let cancel = CancellationToken::new();

        let jumps = vec![("bastion:22".to_owned(), Arc::clone(&jump))];
        let s = Arc::clone(&inner);
        let c = cancel.clone();
        let task = tokio::spawn(async move { watch_jumps(jumps, &s, &c).await });

        inner.mark_closed(CloseReason::Local);
        assert!(!task.await.unwrap());
        assert!(matches!(inner.reason(), Some(CloseReason::Local)));

        let jump = SessionShared::new();
        let inner = SessionShared::new();
        let cancel = CancellationToken::new();
        let jumps = vec![("bastion:22".to_owned(), Arc::clone(&jump))];
        let s = Arc::clone(&inner);
        let c = cancel.clone();
        let task = tokio::spawn(async move { watch_jumps(jumps, &s, &c).await });

        cancel.cancel();
        assert!(!task.await.unwrap());
        assert!(!inner.is_closed());
    }
}
