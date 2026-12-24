use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use hatoba_core::model::{Host, HostAuth, HostProxy, Item, KnownHost};
use hatoba_core::vault::Vault;
use hatoba_ssh::{
    AuthMethod, Banner, BannerWait, ConnectConfig, HostKeyInfo, HostKeyVerifier, JumpHop,
    KeyboardInteractive, PromptRequest, ProxyConfig, SftpClient, ShellHandle, SshSession,
    StatsHandle, target_label,
};
use tauri::AppHandle;
use tauri_specta::Event;
use tokio::sync::{OnceCell, oneshot};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::dto::{
    AuthBanner, AuthPrompt, AuthPromptClosed, AuthPromptField, HostKeyPrompt, HostKeyPromptKind,
};
use crate::error::{AppError, AppResult, SshErrorKind};
use crate::host_chain::{ChainStop, first_hop, walk_jumps};
use crate::state::{AppState, MutexExt, now_ms, state};
use crate::terminal::{OutputCredits, SessionRegistry};
use crate::{connection, sync};

const PROMPT_TIMEOUT: Duration = Duration::from_secs(600);

pub struct LiveSession {
    pub session: SshSession,
    pub shell: ShellHandle,
    pub credits: Arc<OutputCredits>,
    link: Link,
    pub sftp: OnceCell<SftpClient>,
    /// Resource usage sampling while the terminal shows it, with the id of its start.
    stats: Mutex<Option<(u64, StatsHandle)>>,
}

enum Link {
    /// A quick connection's own connection, which closes with the tab.
    Own,
    /// The saved host's connection, shared with its other tabs and its forwards, until the tab
    /// leaves it.
    Shared(Mutex<Option<connection::Tab>>),
}

impl LiveSession {
    pub fn own(session: SshSession, shell: ShellHandle) -> Self {
        Self::with(session, shell, Link::Own)
    }

    pub fn shared(tab: connection::Tab, shell: ShellHandle) -> Self {
        let session = tab.connection().session.clone();
        Self::with(session, shell, Link::Shared(Mutex::new(Some(tab))))
    }

    fn with(session: SshSession, shell: ShellHandle, link: Link) -> Self {
        Self {
            session,
            shell,
            credits: Arc::new(OutputCredits::new()),
            link,
            sftp: OnceCell::new(),
            stats: Mutex::new(None),
        }
    }

    /// Keeps the sampling started as `id` in place of an earlier one, which stops. Starts can
    /// finish out of order: one that a later start already replaced is dropped, and so stops.
    pub fn set_stats(&self, id: u64, handle: StatsHandle) {
        let mut stats = self.stats.lock_unpoisoned();
        if stats.as_ref().is_none_or(|(current, _)| *current < id) {
            *stats = Some((id, handle));
        }
    }

    pub fn stop_stats(&self, id: u64) {
        let mut stats = self.stats.lock_unpoisoned();
        if stats.as_ref().is_some_and(|(current, _)| *current == id) {
            *stats = None;
        }
    }

    pub async fn close(&self) {
        self.credits.close();
        self.stats.lock_unpoisoned().take();
        if let Some(sftp) = self.sftp.get() {
            sftp.close().await;
        }
        self.shell.close().await;
        match &self.link {
            Link::Own => self.session.disconnect().await,
            Link::Shared(tab) => drop(tab.lock_unpoisoned().take()),
        }
    }
}

pub struct SshManager {
    sessions: SessionRegistry<LiveSession>,
    hostkey_waiters: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    auth_waiters: Mutex<HashMap<String, oneshot::Sender<Option<Vec<String>>>>>,
    transfers: Mutex<HashMap<String, CancellationToken>>,
}

impl Default for SshManager {
    fn default() -> Self {
        Self {
            sessions: SessionRegistry::new(|live| live.credits.close()),
            hostkey_waiters: Mutex::new(HashMap::new()),
            auth_waiters: Mutex::new(HashMap::new()),
            transfers: Mutex::new(HashMap::new()),
        }
    }
}

impl SshManager {
    pub fn insert(&self, id: String, session: Arc<LiveSession>) {
        self.sessions.insert(id, session);
    }

    pub fn get(&self, id: &str) -> AppResult<Arc<LiveSession>> {
        self.sessions.get(id)
    }

    pub fn find(&self, id: &str) -> Option<Arc<LiveSession>> {
        self.sessions.find(id)
    }

    /// Removes the session only if it is still the given instance (a reconnect may have replaced
    /// it). `false` when something else removed it first.
    pub fn remove_if_same(&self, id: &str, live: &Arc<LiveSession>) -> bool {
        self.sessions.remove_if_same(id, live)
    }

    pub fn take(&self, id: &str) -> Option<Arc<LiveSession>> {
        self.sessions.take(id)
    }

    pub fn take_all(&self) -> Vec<(String, Arc<LiveSession>)> {
        self.sessions.take_all()
    }

    pub fn take_all_except(&self, keep: &HashSet<String>) -> Vec<(String, Arc<LiveSession>)> {
        self.sessions.take_all_except(keep)
    }

    pub fn answer_hostkey(&self, request_id: &str, accept: bool) {
        if let Some(tx) = self.hostkey_waiters.lock_unpoisoned().remove(request_id) {
            let _ = tx.send(accept);
        }
    }

    pub fn answer_auth(&self, request_id: &str, answers: Option<Vec<String>>) {
        if let Some(tx) = self.auth_waiters.lock_unpoisoned().remove(request_id) {
            let _ = tx.send(answers);
        }
    }

    fn remove_hostkey_waiter(&self, request_id: &str) -> bool {
        self.hostkey_waiters
            .lock_unpoisoned()
            .remove(request_id)
            .is_some()
    }

    fn remove_auth_waiter(&self, request_id: &str) -> bool {
        self.auth_waiters
            .lock_unpoisoned()
            .remove(request_id)
            .is_some()
    }

    /// For a reload: the new page shows none of the dialogs, so the connections waiting on them
    /// fail now instead of after [`PROMPT_TIMEOUT`].
    pub fn cancel_prompts(&self) {
        self.hostkey_waiters.lock_unpoisoned().clear();
        self.auth_waiters.lock_unpoisoned().clear();
    }

    pub fn add_transfer(&self, id: String, token: CancellationToken) {
        self.transfers.lock_unpoisoned().insert(id, token);
    }

    pub fn finish_transfer(&self, id: &str) {
        self.transfers.lock_unpoisoned().remove(id);
    }

    pub fn cancel_transfer(&self, id: &str) {
        if let Some(token) = self.transfers.lock_unpoisoned().get(id) {
            token.cancel();
        }
    }
}

/// One-shot credentials for this connection only; never stored.
#[derive(Default)]
pub struct Overrides {
    pub password: Option<Zeroizing<String>>,
    pub passphrase: Option<Zeroizing<String>>,
    /// Without a password given or saved, the host signs in as quick connect does: with the
    /// server's keyboard-interactive prompts, or a password asked once (`hatoba exec`).
    pub ask_password: bool,
}

impl Overrides {
    /// What the user entered for this connection; an empty answer is none.
    pub fn entered(password: Option<String>, passphrase: Option<String>) -> Self {
        let given = |s: Option<String>| s.filter(|s| !s.is_empty()).map(Zeroizing::new);
        Self {
            password: given(password),
            passphrase: given(passphrase),
            ask_password: false,
        }
    }
}

/// What a connection asks the user in the window: to check a host key, or to answer the server's
/// prompts. `target` is `host:port`, or `user@host:port` when it is known.
pub enum Asking {
    HostKey { target: String },
    SignIn { target: String },
}

/// Called before each question a connection puts to the user, for someone who waits on it
/// elsewhere.
pub type OnAsk = Arc<dyn Fn(Asking) + Send + Sync>;

/// Shows the text of a message the server sent while signing in, where the connection's output
/// goes: the `hatoba` command prints it as `ssh` does.
pub type OnBanner = Arc<dyn Fn(&str) + Send + Sync>;

/// The settings of the saved host `host` keep Hatoba from connecting.
fn unusable(host: &Host, kind: SshErrorKind, detail: impl Into<String>) -> AppError {
    AppError {
        host: Some(host.name.clone()),
        ..AppError::ssh(kind, detail)
    }
}

fn auth_method(
    vault: &Vault,
    host: &Host,
    overrides: Option<&Overrides>,
    hop: bool,
) -> AppResult<AuthMethod> {
    Ok(match host.auth.effective() {
        HostAuth::Password { password } => AuthMethod::Password(password.clone()),
        HostAuth::Ask => match overrides.and_then(|o| o.password.clone()) {
            Some(pw) if !hop => AuthMethod::Password(pw),
            _ if hop => {
                return Err(unusable(
                    host,
                    SshErrorKind::JumpPasswordMissing,
                    format!("jump host {} needs a saved password or key", host.name),
                ));
            }
            _ if overrides.is_some_and(|o| o.ask_password) => AuthMethod::Ask,
            _ => {
                return Err(unusable(
                    host,
                    SshErrorKind::PasswordMissing,
                    "a password is required for this host",
                ));
            }
        },
        HostAuth::Key { key_id } => {
            let key = vault.get(key_id).and_then(Item::as_key).ok_or_else(|| {
                unusable(
                    host,
                    SshErrorKind::KeyMissing,
                    format!("the key used by {} no longer exists", host.name),
                )
            })?;
            let passphrase = overrides
                .and_then(|o| o.passphrase.clone())
                .filter(|_| !hop)
                .or_else(|| key.passphrase.clone());
            AuthMethod::PrivateKey {
                openssh: key.private_key.clone(),
                passphrase,
            }
        }
        HostAuth::Agent => AuthMethod::Agent,
    })
}

fn hop_target(host: &Host) -> (String, u16, String) {
    (host.address.clone(), host.port, host.username.clone())
}

/// A proxy that was deleted fails the connection instead of connecting around it.
pub fn resolve_proxy(vault: &Vault, choice: &HostProxy) -> AppResult<Option<ProxyConfig>> {
    let (id, missing) = match choice {
        HostProxy::Direct => return Ok(None),
        HostProxy::Proxy { proxy_id } => (proxy_id.clone(), "the host's proxy was deleted"),
        HostProxy::DeviceDefault => match crate::commands::proxies::device_default(vault) {
            Some(id) => (id, "this device's default proxy was deleted"),
            None => return Ok(None),
        },
    };
    let proxy = vault
        .get(&id)
        .and_then(Item::as_proxy)
        .ok_or_else(|| AppError::ssh(SshErrorKind::ProxyMissing, missing))?;
    Ok(Some(ProxyConfig {
        kind: crate::dto::ProxyKind::from(proxy.kind).into(),
        host: proxy.address.clone(),
        port: proxy.port,
        username: proxy.username.clone(),
        password: proxy.password.clone(),
    }))
}

pub fn connection_proxy(vault: &Vault, host: &Host) -> AppResult<Option<ProxyConfig>> {
    resolve_proxy(vault, &first_hop(vault, host).proxy)
}

pub fn build_config(
    vault: &Vault,
    host: &Host,
    self_id: Option<&str>,
    overrides: Option<&Overrides>,
) -> AppResult<ConnectConfig> {
    let walked = walk_jumps(vault, host, self_id);
    let mut chain = Vec::with_capacity(walked.jumps.len());
    for (_, jump) in &walked.jumps {
        let (h, p, u) = hop_target(jump);
        chain.push(JumpHop {
            host: h,
            port: p,
            username: u,
            auth: auth_method(vault, jump, None, true)?,
            agent_sockets: Vec::new(),
        });
    }
    // The first hop is the last jump host reached, or the host itself.
    let first = walked.jumps.last().map_or(host, |(_, j)| *j);
    match walked.stopped {
        Some(ChainStop::LoopOrDepth) => {
            return Err(unusable(
                host,
                SshErrorKind::JumpLoop,
                "the jump host chain loops or is too long",
            ));
        }
        Some(ChainStop::MissingJump) => {
            return Err(unusable(
                first,
                SshErrorKind::JumpMissing,
                format!("the jump host of {} no longer exists", first.name),
            ));
        }
        None => {}
    }
    chain.reverse(); // outermost hop first
    let (h, p, u) = hop_target(host);
    let mut cfg = ConnectConfig::new(h, p, u, auth_method(vault, host, overrides, false)?);
    cfg.jump = chain;
    cfg.proxy = resolve_proxy(vault, &first.proxy)?;
    Ok(cfg)
}

pub struct Verifier {
    pub app: AppHandle,
    pub session_id: Option<String>,
    pub page_epoch: Option<u64>,
    pub on_ask: Option<OnAsk>,
}

/// A tab's connect that outlived its page asks nothing: the reloaded page has no such tab.
fn page_gone(state: &AppState, page_epoch: Option<u64>) -> bool {
    page_epoch.is_some_and(|epoch| state.page_epoch() != epoch)
}

pub(crate) fn known_host_keys(vault: &Vault, host: &str, port: u16) -> Vec<(String, KnownHost)> {
    vault
        .items()
        .filter_map(|(id, item)| {
            let k = item.as_known_host()?;
            (k.port == port && k.host.eq_ignore_ascii_case(host))
                .then(|| (id.to_owned(), k.clone()))
        })
        .collect()
}

fn host_key_status<'a>(
    known: &'a [(String, KnownHost)],
    key: &HostKeyInfo,
) -> (HostKeyPromptKind, Option<&'a KnownHost>) {
    let same_type = known.iter().find(|(_, k)| k.key_type == key.key_type);
    let kind = if same_type.is_some() {
        HostKeyPromptKind::Changed
    } else {
        HostKeyPromptKind::New
    };
    let previous = same_type.or_else(|| known.first()).map(|(_, k)| k);
    (kind, previous)
}

/// The keys saved for `host:port`; `None` while the vault is locked.
fn saved_host_keys(app: &AppHandle, host: &str, port: u16) -> Option<Vec<(String, KnownHost)>> {
    let state = state(app);
    let vault = state.vault();
    vault
        .is_unlocked()
        .then(|| known_host_keys(&vault, host, port))
}

/// The types of the keys saved for `host:port`; none while the vault is locked.
fn saved_key_types(app: &AppHandle, host: &str, port: u16) -> Vec<String> {
    saved_host_keys(app, host, port)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, k)| k.key_type)
        .collect()
}

fn is_saved(known: &[(String, KnownHost)], key: &HostKeyInfo) -> bool {
    known
        .iter()
        .any(|(_, k)| k.key_type == key.key_type && k.public_key == key.public_key)
}

fn save_host_key(vault: &mut Vault, host: &str, port: u16, key: &HostKeyInfo) -> AppResult<()> {
    for (id, _) in known_host_keys(vault, host, port)
        .into_iter()
        .filter(|(_, k)| k.key_type == key.key_type)
    {
        vault.delete(&id)?;
    }
    let now = now_ms();
    let record = KnownHost {
        host: host.to_owned(),
        port,
        key_type: key.key_type.clone(),
        public_key: key.public_key.clone(),
        fingerprint: key.fingerprint.clone(),
        first_seen_at: now,
        updated_at: 0,
    };
    vault.put(None, Item::KnownHost(record))?;
    Ok(())
}

#[async_trait]
impl HostKeyVerifier for Verifier {
    async fn known_key_types(&self, host: &str, port: u16) -> Vec<String> {
        saved_key_types(&self.app, host, port)
    }

    async fn verify(&self, host: &str, port: u16, key: &HostKeyInfo) -> bool {
        let state = state(&self.app);
        let Some(known) = saved_host_keys(&self.app, host, port) else {
            return false;
        };
        if is_saved(&known, key) {
            return true;
        }
        if page_gone(&state, self.page_epoch) {
            return false;
        }
        // A known host presenting a different key of a saved type is blocked until the user
        // explicitly chooses "update fingerprint"; another type needs a new trust decision.
        let (kind, previous) = host_key_status(&known, key);
        let request_id = uuid::Uuid::now_v7().to_string();
        let (tx, rx) = oneshot::channel();
        state
            .ssh
            .hostkey_waiters
            .lock_unpoisoned()
            .insert(request_id.clone(), tx);
        let _open = OpenPrompt {
            app: self.app.clone(),
            kind: PromptKind::HostKey,
            request_id: request_id.clone(),
        };
        let prompt = HostKeyPrompt {
            request_id,
            session_id: self.session_id.clone(),
            host: host.to_owned(),
            port,
            key_type: key.key_type.clone(),
            fingerprint: key.fingerprint.clone(),
            kind,
            known_fingerprint: previous.map(|k| k.fingerprint.clone()),
            known_key_type: previous.map(|k| k.key_type.clone()),
        };
        if let Some(on_ask) = &self.on_ask {
            let target = if host.contains(':') {
                format!("[{host}]:{port}")
            } else {
                format!("{host}:{port}")
            };
            on_ask(Asking::HostKey { target });
        }
        if prompt.emit(&self.app).is_err() {
            return false;
        }
        let accepted = matches!(tokio::time::timeout(PROMPT_TIMEOUT, rx).await, Ok(Ok(true)));
        drop(_open);
        if accepted {
            let saved = state.with_unlocked(|v| save_host_key(v, host, port, key));
            match saved {
                Ok(()) => sync::local_change(&self.app),
                Err(e) => tracing::warn!("could not save the accepted host key: {}", e.detail),
            }
        }
        accepted
    }
}

pub struct Interactive {
    pub app: AppHandle,
    pub session_id: Option<String>,
    pub page_epoch: Option<u64>,
    pub on_ask: Option<OnAsk>,
    pub on_banner: Option<OnBanner>,
}

#[async_trait]
impl KeyboardInteractive for Interactive {
    async fn respond(&self, request: PromptRequest) -> Option<Vec<Zeroizing<String>>> {
        if page_gone(&state(&self.app), self.page_epoch) {
            return None;
        }
        let (open, rx) = OpenPrompt::new(&self.app);
        let event = AuthPrompt {
            request_id: open.request_id.clone(),
            session_id: self.session_id.clone(),
            name: if request.name.is_empty() {
                request.host.clone()
            } else {
                request.name.clone()
            },
            instructions: request.instructions.clone(),
            prompts: request
                .prompts
                .iter()
                .map(|p| AuthPromptField {
                    prompt: p.text.clone(),
                    echo: p.echo,
                })
                .collect(),
            password: request.password,
            sudo: false,
            wrong: false,
            target: target_label(&request.username, &request.host, request.port),
        };
        if let Some(on_ask) = &self.on_ask {
            on_ask(Asking::SignIn {
                target: event.target.clone(),
            });
        }
        if event.emit(&self.app).is_err() {
            return None;
        }
        let answers = tokio::time::timeout(PROMPT_TIMEOUT, rx)
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        let answers = answers?;
        (answers.len() == request.prompts.len())
            .then(|| answers.into_iter().map(Zeroizing::new).collect())
    }

    /// An `ssh://auth-banner` for the window, which waits until the user gives up on it, or is
    /// dropped when the server answers.
    fn banner(&self, banner: Banner) -> Option<BannerWait> {
        if let Some(on_banner) = &self.on_banner {
            on_banner(&banner.text);
            // Whoever shows it stops the connection to give up.
            return Some(Box::pin(std::future::pending()));
        }
        let (open, rx) = OpenPrompt::new(&self.app);
        let event = AuthBanner {
            request_id: open.request_id.clone(),
            session_id: self.session_id.clone(),
            target: target_label(&banner.username, &banner.host, banner.port),
            text: banner.text,
        };
        event.emit(&self.app).ok()?;
        Some(Box::pin(async move {
            let _open = open;
            let _ = rx.await;
        }))
    }
}

/// Asks in the window for the sudo password of `target` (`user@host:port`) on the saved host
/// `name`, for `hatoba exec --sudo` or `hatoba cp --sudo`; `wrong` says the last one given was
/// wrong. `None` when the user cancels, or gives no answer within [`PROMPT_TIMEOUT`].
pub async fn ask_sudo_password(
    app: &AppHandle,
    name: &str,
    target: &str,
    wrong: bool,
) -> Option<Zeroizing<String>> {
    // Dropped with this future too, when the `hatoba` request stops while it waits.
    let (open, rx) = OpenPrompt::new(app);
    let event = AuthPrompt {
        request_id: open.request_id.clone(),
        session_id: None,
        name: name.to_owned(),
        instructions: String::new(),
        prompts: vec![AuthPromptField {
            prompt: "Password:".into(),
            echo: false,
        }],
        password: false,
        sudo: true,
        wrong,
        target: target.to_owned(),
    };
    if event.emit(app).is_err() {
        return None;
    }
    let answers = tokio::time::timeout(PROMPT_TIMEOUT, rx)
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
    answers?
        .into_iter()
        .next()
        .filter(|a| !a.is_empty())
        .map(Zeroizing::new)
}

#[derive(Clone, Copy)]
enum PromptKind {
    Auth,
    HostKey,
}

/// An `ssh://auth-prompt`, `ssh://auth-banner` or `ssh://hostkey-prompt` being waited for.
/// Dropped, it stops the wait, and closes the dialog if it is still unanswered.
struct OpenPrompt {
    app: AppHandle,
    kind: PromptKind,
    request_id: String,
}

impl OpenPrompt {
    /// A new request, whose answer comes on the receiver.
    fn new(app: &AppHandle) -> (Self, oneshot::Receiver<Option<Vec<String>>>) {
        let request_id = uuid::Uuid::now_v7().to_string();
        let (tx, rx) = oneshot::channel();
        state(app)
            .ssh
            .auth_waiters
            .lock_unpoisoned()
            .insert(request_id.clone(), tx);
        (
            Self {
                app: app.clone(),
                kind: PromptKind::Auth,
                request_id,
            },
            rx,
        )
    }
}

impl Drop for OpenPrompt {
    fn drop(&mut self) {
        let ssh = &state(&self.app).ssh;
        let waiting = match self.kind {
            PromptKind::Auth => ssh.remove_auth_waiter(&self.request_id),
            PromptKind::HostKey => ssh.remove_hostkey_waiter(&self.request_id),
        };
        if waiting {
            let request_id = std::mem::take(&mut self.request_id);
            let _ = AuthPromptClosed { request_id }.emit(&self.app);
        }
    }
}

/// What stopped a connection made without the user: the host key it could not check, or a prompt
/// the server wanted answered. Nothing is ever asked.
#[derive(Default)]
pub struct Unattended {
    host_key: Mutex<Option<HostKeyPromptKind>>,
    hops: AtomicUsize,
    signing_in: AtomicBool,
    prompted: AtomicBool,
    password_prompted: AtomicBool,
    /// Whether each hop, the first one outermost, signs in with a saved password, which answers
    /// the first lone password prompt itself.
    saved_password: Vec<bool>,
}

impl Unattended {
    pub fn host_key(&self) -> Option<HostKeyPromptKind> {
        *self.host_key.lock_unpoisoned()
    }

    pub fn prompted(&self) -> bool {
        self.prompted.load(Ordering::Relaxed)
    }

    /// One of those was a lone password prompt: the saved password, which answers the first
    /// one itself, was rejected (a PAM server asks again).
    pub fn password_prompted(&self) -> bool {
        self.password_prompted.load(Ordering::Relaxed)
    }

    /// The last hop's host key checked out, so a failure after it may come from signing in to
    /// that hop. An earlier hop that signed in does not count.
    pub fn signing_in(&self) -> bool {
        self.signing_in.load(Ordering::Relaxed)
    }

    /// The hop a failure happened at, the last one the connection reached, counted from the
    /// first (outermost) one: past the jump hosts, the destination. `None` before any.
    pub fn hop(&self) -> Option<usize> {
        self.hops.load(Ordering::Relaxed).checked_sub(1)
    }

    #[cfg(test)]
    pub fn for_tests(signing_in: bool, prompted: bool, password_prompted: bool) -> Self {
        Self {
            host_key: Mutex::new(None),
            hops: AtomicUsize::new(0),
            signing_in: AtomicBool::new(signing_in),
            prompted: AtomicBool::new(prompted),
            password_prompted: AtomicBool::new(password_prompted),
            saved_password: Vec::new(),
        }
    }
}

struct UnattendedVerifier {
    app: AppHandle,
    outcome: Arc<Unattended>,
}

#[async_trait]
impl HostKeyVerifier for UnattendedVerifier {
    /// Asked as each hop's connection begins, so it also marks the hop being connected to.
    async fn known_key_types(&self, host: &str, port: u16) -> Vec<String> {
        self.outcome.hops.fetch_add(1, Ordering::Relaxed);
        self.outcome.signing_in.store(false, Ordering::Relaxed);
        saved_key_types(&self.app, host, port)
    }

    async fn verify(&self, host: &str, port: u16, key: &HostKeyInfo) -> bool {
        let Some(known) = saved_host_keys(&self.app, host, port) else {
            return false;
        };
        if is_saved(&known, key) {
            self.outcome.signing_in.store(true, Ordering::Relaxed);
            return true;
        }
        let (kind, _) = host_key_status(&known, key);
        *self.outcome.host_key.lock_unpoisoned() = Some(kind);
        false
    }
}

/// Answers no keyboard-interactive prompt, so a login that needs one fails at once, and waits
/// on no banner, which the `OnBanner` shows if there is one.
struct UnattendedPrompts(Arc<Unattended>, Option<OnBanner>);

#[async_trait]
impl KeyboardInteractive for UnattendedPrompts {
    async fn respond(&self, request: PromptRequest) -> Option<Vec<Zeroizing<String>>> {
        self.0.prompted.store(true, Ordering::Relaxed);
        let lone_password = matches!(request.prompts.as_slice(), [p]
            if !p.echo && p.text.to_ascii_lowercase().contains("password"));
        // Only a hop with a saved password had it rejected; at a hop signing in with a key or
        // the agent, a password asked after it is a second factor the user has to give.
        let hop = self.0.hops.load(Ordering::Relaxed).saturating_sub(1);
        let saved = self.0.saved_password.get(hop).copied().unwrap_or(false);
        if saved && (request.password || lone_password) {
            self.0.password_prompted.store(true, Ordering::Relaxed);
        }
        None
    }

    fn banner(&self, banner: Banner) -> Option<BannerWait> {
        if let Some(on_banner) = &self.1 {
            on_banner(&banner.text);
        }
        None
    }

    fn is_interactive(&self) -> bool {
        false
    }
}

/// A host key that is not trusted yet and a prompt from the server both fail the connection, and
/// the returned [`Unattended`] says which did. The server's banners go to `on_banner`.
pub async fn connect_unattended(
    app: &AppHandle,
    mut cfg: ConnectConfig,
    on_banner: Option<OnBanner>,
) -> (AppResult<SshSession>, Arc<Unattended>) {
    let saved_password = cfg
        .jump
        .iter()
        .map(|j| &j.auth)
        .chain(std::iter::once(&cfg.auth))
        .map(|auth| matches!(auth, AuthMethod::Password(_)))
        .collect();
    let outcome = Arc::new(Unattended {
        saved_password,
        ..Unattended::default()
    });
    crate::ssh_agent::resolve(&mut cfg).await;
    let attempt = Attempt::of(&cfg);
    attempt.log_start();
    cfg.keyboard_interactive = Some(Arc::new(UnattendedPrompts(Arc::clone(&outcome), on_banner)));
    let verifier = Arc::new(UnattendedVerifier {
        app: app.clone(),
        outcome: Arc::clone(&outcome),
    });
    let result = hatoba_ssh::connect(cfg, verifier)
        .await
        .map_err(AppError::from);
    attempt.log_end(&result);
    (result, outcome)
}

pub async fn connect_for_task(
    app: &AppHandle,
    state: &AppState,
    host_id: &str,
    overrides: Option<&Overrides>,
) -> AppResult<SshSession> {
    let cfg = state.with_unlocked(|v| {
        let host = v
            .get(host_id)
            .and_then(Item::as_host)
            .cloned()
            .ok_or_else(|| AppError::not_found("host"))?;
        build_config(v, &host, Some(host_id), overrides)
    })?;
    connect_with(app, cfg, None).await
}

pub async fn connect_with(
    app: &AppHandle,
    cfg: ConnectConfig,
    session_id: Option<String>,
) -> AppResult<SshSession> {
    connect_asking(app, cfg, session_id, None, None).await
}

pub async fn connect_asking(
    app: &AppHandle,
    mut cfg: ConnectConfig,
    session_id: Option<String>,
    on_ask: Option<OnAsk>,
    on_banner: Option<OnBanner>,
) -> AppResult<SshSession> {
    let page_epoch = session_id.is_some().then(|| state(app).page_epoch());
    crate::ssh_agent::resolve(&mut cfg).await;
    let attempt = Attempt::of(&cfg);
    attempt.log_start();
    cfg.keyboard_interactive = Some(Arc::new(Interactive {
        app: app.clone(),
        session_id: session_id.clone(),
        page_epoch,
        on_ask: on_ask.clone(),
        on_banner,
    }));
    let verifier = Arc::new(Verifier {
        app: app.clone(),
        session_id,
        page_epoch,
        on_ask,
    });
    let result = hatoba_ssh::connect(cfg, verifier)
        .await
        .map_err(AppError::from);
    attempt.log_end(&result);
    result
}

/// The target, the user name and the kind of authentication, and on failure the kind of error.
/// Never a password, key or prompt answer, and not the error's text, which can quote the server.
struct Attempt {
    host: String,
    port: u16,
    user: String,
    auth: &'static str,
    jump_hosts: usize,
    proxy: bool,
}

impl Attempt {
    fn of(cfg: &ConnectConfig) -> Self {
        Self {
            host: cfg.host.clone(),
            port: cfg.port,
            user: cfg.username.clone(),
            auth: auth_kind(&cfg.auth),
            jump_hosts: cfg.jump.len(),
            proxy: cfg.proxy.is_some(),
        }
    }

    fn log_start(&self) {
        tracing::info!(
            host = %self.host,
            port = self.port,
            user = %self.user,
            auth = self.auth,
            jump_hosts = self.jump_hosts,
            proxy = self.proxy,
            "ssh connecting"
        );
    }

    fn log_end<T>(&self, result: &AppResult<T>) {
        match result {
            Ok(_) => tracing::info!(host = %self.host, port = self.port, "ssh connected"),
            Err(e) => tracing::info!(
                host = %self.host,
                port = self.port,
                user = %self.user,
                auth = self.auth,
                code = ?e.code,
                kind = ?e.ssh_kind,
                "ssh connection failed"
            ),
        }
    }
}

fn auth_kind(auth: &AuthMethod) -> &'static str {
    match auth {
        AuthMethod::Password(_) => "password",
        AuthMethod::PrivateKey { .. } => "key",
        AuthMethod::Agent => "agent",
        AuthMethod::AgentThenAsk => "agent_then_ask",
        AuthMethod::Ask => "ask",
        AuthMethod::None => "none",
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use hatoba_core::KdfParams;
    use tracing_subscriber::{fmt, prelude::*};

    use super::*;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn attempts_are_logged_without_credentials_or_error_text() {
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::registry().with(
            fmt::layer()
                .with_ansi(false)
                .with_writer(move || writer.clone()),
        );
        let password = AuthMethod::Password(Zeroizing::new("PASSWORD-SECRET".into()));
        let cfg = ConnectConfig::new("db.internal", 2222, "deploy", password);
        tracing::subscriber::with_default(subscriber, || {
            let attempt = Attempt::of(&cfg);
            attempt.log_start();
            let failed: Result<(), _> = Err(AppError::ssh(
                SshErrorKind::AuthFailed,
                "server said SERVER-TEXT",
            ));
            attempt.log_end(&failed);
        });
        let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        for expected in [
            "ssh connecting",
            "host=db.internal",
            "port=2222",
            "user=deploy",
            "auth=\"password\"",
            "ssh connection failed",
            "code=Ssh",
            "kind=Some(AuthFailed)",
        ] {
            assert!(text.contains(expected), "{expected} missing from {text}");
        }
        assert!(!text.contains("SECRET"), "{text}");
        assert!(!text.contains("SERVER-TEXT"), "{text}");
    }

    fn key(key_type: &str, public_key: &str) -> HostKeyInfo {
        HostKeyInfo {
            key_type: key_type.to_owned(),
            public_key: public_key.to_owned(),
            fingerprint: format!("SHA256:{public_key}"),
        }
    }

    fn record(host: &str, port: u16, key: &HostKeyInfo) -> KnownHost {
        KnownHost {
            host: host.to_owned(),
            port,
            key_type: key.key_type.clone(),
            public_key: key.public_key.clone(),
            fingerprint: key.fingerprint.clone(),
            first_seen_at: 1,
            updated_at: 0,
        }
    }

    fn known(key: &HostKeyInfo) -> (String, KnownHost) {
        (hatoba_core::new_id(), record("demo.example", 22, key))
    }

    #[test]
    fn host_key_of_another_type_is_new_with_the_previous_key_as_context() {
        let rsa = key("ssh-rsa", "trusted-rsa");
        let ed25519 = key("ssh-ed25519", "received-ed25519");
        let known = vec![known(&rsa)];
        let (kind, previous) = host_key_status(&known, &ed25519);
        assert_eq!(kind, HostKeyPromptKind::New);
        assert_eq!(previous.unwrap().fingerprint, rsa.fingerprint);
    }

    #[test]
    fn changed_key_uses_the_previous_key_of_the_same_type() {
        let rsa = key("ssh-rsa", "trusted-rsa");
        let ed25519 = key("ssh-ed25519", "trusted-ed25519");
        let changed = key("ssh-ed25519", "changed-ed25519");
        let known = vec![known(&rsa), known(&ed25519)];
        let (kind, previous) = host_key_status(&known, &changed);
        assert_eq!(kind, HostKeyPromptKind::Changed);
        assert_eq!(previous.unwrap().fingerprint, ed25519.fingerprint);
    }

    #[test]
    fn unknown_host_key_is_new_without_previous_context() {
        let (kind, previous) = host_key_status(&[], &key("ssh-ed25519", "received"));
        assert_eq!(kind, HostKeyPromptKind::New);
        assert!(previous.is_none());
    }

    #[test]
    fn saving_a_key_preserves_other_types_hosts_and_ports() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        let rsa = key("ssh-rsa", "trusted-rsa");
        let ed25519 = key("ssh-ed25519", "trusted-ed25519");
        let changed = key("ssh-ed25519", "changed-ed25519");
        for (host, port, key) in [
            ("demo.example", 22, &rsa),
            ("DEMO.EXAMPLE", 22, &ed25519),
            ("demo.example", 2222, &ed25519),
            ("other.example", 22, &ed25519),
        ] {
            vault
                .put(None, Item::KnownHost(record(host, port, key)))
                .unwrap();
        }
        save_host_key(&mut vault, "demo.example", 22, &changed).unwrap();
        let records = vault.known_hosts();
        assert_eq!(records.len(), 4);
        assert!(
            records
                .iter()
                .any(|(_, k)| k.port == 22 && k.public_key == rsa.public_key)
        );
        assert!(
            !records
                .iter()
                .any(|(_, k)| k.host.eq_ignore_ascii_case("demo.example")
                    && k.port == 22
                    && k.public_key == ed25519.public_key)
        );
        assert!(
            records
                .iter()
                .any(|(_, k)| k.port == 22 && k.public_key == changed.public_key)
        );
    }

    #[test]
    fn trusting_another_type_keeps_the_original_key() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        let rsa = key("ssh-rsa", "trusted-rsa");
        let ed25519 = key("ssh-ed25519", "received-ed25519");
        vault
            .put(None, Item::KnownHost(record("demo.example", 22, &rsa)))
            .unwrap();
        save_host_key(&mut vault, "demo.example", 22, &ed25519).unwrap();
        assert_eq!(vault.known_hosts().len(), 2);
    }

    #[tokio::test]
    async fn a_password_asked_after_a_key_is_a_prompt_not_a_rejection() {
        let request = || PromptRequest {
            host: "h".to_owned(),
            port: 22,
            username: "u".to_owned(),
            password: false,
            name: String::new(),
            instructions: String::new(),
            prompts: vec![hatoba_ssh::Prompt {
                text: "Password: ".to_owned(),
                echo: false,
            }],
        };
        let outcome = |at: usize| {
            let outcome = Arc::new(Unattended {
                saved_password: vec![true, false],
                ..Unattended::default()
            });
            outcome.hops.store(at, Ordering::Relaxed);
            outcome
        };
        let at_jump = outcome(1);
        assert!(
            UnattendedPrompts(Arc::clone(&at_jump), None)
                .respond(request())
                .await
                .is_none()
        );
        assert!(at_jump.prompted() && at_jump.password_prompted());
        let at_key = outcome(2);
        UnattendedPrompts(Arc::clone(&at_key), None)
            .respond(request())
            .await;
        assert!(at_key.prompted() && !at_key.password_prompted());
    }

    fn jump_host(address: &str, jump: Option<&str>) -> Item {
        Item::Host(Host {
            name: address.to_owned(),
            address: address.to_owned(),
            port: 22,
            username: "deploy".to_owned(),
            auth: HostAuth::Password {
                password: Zeroizing::new("pw".to_owned()),
            },
            jump_host_id: jump.map(str::to_owned),
            proxy: HostProxy::Direct,
            ..Host::default()
        })
    }

    fn host_by_id(v: &Vault, id: &str) -> Host {
        v.get(id).and_then(Item::as_host).cloned().unwrap()
    }

    #[test]
    fn first_hop_stops_on_loop_missing_jump_or_depth_limit() {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();

        let a = v.put(None, jump_host("a", None)).unwrap();
        let b = v.put(None, jump_host("b", Some(&a))).unwrap();
        let mut ha = host_by_id(&v, &a);
        ha.jump_host_id = Some(b.clone());
        v.put(Some(&a), Item::Host(ha)).unwrap();
        assert_eq!(first_hop(&v, &host_by_id(&v, &b)).address, "b");

        let j1 = v.put(None, jump_host("j1", None)).unwrap();
        let j2 = v.put(None, jump_host("j2", Some(&j1))).unwrap();
        let mut hj1 = host_by_id(&v, &j1);
        hj1.jump_host_id = Some(j2.clone());
        v.put(Some(&j1), Item::Host(hj1)).unwrap();
        let h_cycle = v.put(None, jump_host("leaf", Some(&j1))).unwrap();
        assert_eq!(first_hop(&v, &host_by_id(&v, &h_cycle)).address, "j2");

        let j_ok = v
            .put(None, jump_host("j-ok", Some("missing-jump")))
            .unwrap();
        let h_miss = v.put(None, jump_host("h-miss", Some(&j_ok))).unwrap();
        assert_eq!(first_hop(&v, &host_by_id(&v, &h_miss)).address, "j-ok");
        let h_direct_miss = v
            .put(None, jump_host("h-direct-miss", Some("missing-jump")))
            .unwrap();
        assert_eq!(
            first_hop(&v, &host_by_id(&v, &h_direct_miss)).address,
            "h-direct-miss"
        );

        let mut prev: Option<String> = None;
        for i in (1..=9).rev() {
            let id = v
                .put(None, jump_host(&format!("d{i}"), prev.as_deref()))
                .unwrap();
            prev = Some(id);
        }
        let deep = v.put(None, jump_host("deep", prev.as_deref())).unwrap();
        assert_eq!(first_hop(&v, &host_by_id(&v, &deep)).address, "d8");
    }

    /// The kind of refusal and the host whose settings it is about.
    fn refusal(v: &Vault, id: &str) -> (Option<SshErrorKind>, String) {
        let err = build_config(v, &host_by_id(v, id), Some(id), None).unwrap_err();
        (err.ssh_kind, err.host.unwrap())
    }

    #[test]
    fn build_config_rejects_loop_missing_jump_or_depth_limit() {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();

        let a = v.put(None, jump_host("a", None)).unwrap();
        let b = v.put(None, jump_host("b", Some(&a))).unwrap();
        let mut ha = host_by_id(&v, &a);
        ha.jump_host_id = Some(b.clone());
        v.put(Some(&a), Item::Host(ha)).unwrap();
        assert_eq!(
            refusal(&v, &b),
            (Some(SshErrorKind::JumpLoop), "b".to_owned())
        );

        let j_ok = v
            .put(None, jump_host("j-ok", Some("missing-jump")))
            .unwrap();
        let h_miss = v.put(None, jump_host("h-miss", Some(&j_ok))).unwrap();
        assert_eq!(
            refusal(&v, &h_miss),
            (Some(SshErrorKind::JumpMissing), "j-ok".to_owned())
        );

        let mut prev: Option<String> = None;
        for i in (1..=9).rev() {
            let id = v
                .put(None, jump_host(&format!("c{i}"), prev.as_deref()))
                .unwrap();
            prev = Some(id);
            if i == 2 {
                let eight = v.put(None, jump_host("eight", prev.as_deref())).unwrap();
                let cfg = build_config(&v, &host_by_id(&v, &eight), Some(&eight), None).unwrap();
                assert_eq!(cfg.jump.len(), 8);
                assert_eq!(cfg.jump[0].host, "c9");
                assert_eq!(cfg.jump[7].host, "c2");
            }
        }
        let nine = v.put(None, jump_host("nine", prev.as_deref())).unwrap();
        assert_eq!(
            refusal(&v, &nine),
            (Some(SshErrorKind::JumpLoop), "nine".to_owned())
        );
    }

    #[test]
    fn a_blank_password_is_asked_for_and_a_jump_host_cannot_ask() {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        let with = |name: &str, auth, jump: Option<&str>| {
            let Item::Host(host) = jump_host(name, jump) else {
                unreachable!()
            };
            Item::Host(Host { auth, ..host })
        };
        let blank = v
            .put(None, with("blank", HostAuth::password(""), None))
            .unwrap();
        let view = crate::convert::host_view(&blank, &host_by_id(&v, &blank), &v);
        assert_eq!(view.auth_kind, crate::dto::AuthKind::Ask);
        assert!(!view.has_password);

        let config = |entered: &str| {
            let entered = Overrides::entered(Some(entered.to_owned()), None);
            build_config(&v, &host_by_id(&v, &blank), Some(&blank), Some(&entered))
        };
        assert_eq!(
            config("").unwrap_err().ssh_kind,
            Some(SshErrorKind::PasswordMissing)
        );
        assert!(matches!(
            config("pw").unwrap().auth,
            AuthMethod::Password(_)
        ));

        let behind = v.put(None, jump_host("behind", Some(&blank))).unwrap();
        assert_eq!(
            refusal(&v, &behind),
            (Some(SshErrorKind::JumpPasswordMissing), "blank".to_owned())
        );
        let gone = HostAuth::Key {
            key_id: "gone".to_owned(),
        };
        let keyless = v.put(None, with("keyless", gone, None)).unwrap();
        assert_eq!(
            refusal(&v, &keyless),
            (Some(SshErrorKind::KeyMissing), "keyless".to_owned())
        );
    }

    #[test]
    fn unattended_prompts_are_not_interactive() {
        let prompts = UnattendedPrompts(Arc::new(Unattended::default()), None);
        assert!(!prompts.is_interactive());
    }

    #[tokio::test]
    async fn hostkey_waiter_removal_and_cancel_prompts_wake_waiters() {
        let mgr = SshManager::default();
        let (hk_tx, hk_rx) = oneshot::channel();
        mgr.hostkey_waiters
            .lock_unpoisoned()
            .insert("hk-1".to_owned(), hk_tx);
        assert!(mgr.remove_hostkey_waiter("hk-1"));
        assert!(!mgr.remove_hostkey_waiter("hk-1"));
        assert!(hk_rx.await.is_err());

        let (hk_tx2, hk_rx2) = oneshot::channel();
        let (auth_tx, auth_rx) = oneshot::channel();
        mgr.hostkey_waiters
            .lock_unpoisoned()
            .insert("hk-2".to_owned(), hk_tx2);
        mgr.auth_waiters
            .lock_unpoisoned()
            .insert("auth-1".to_owned(), auth_tx);
        mgr.cancel_prompts();
        assert!(hk_rx2.await.is_err());
        assert!(auth_rx.await.is_err());
        assert!(!mgr.remove_hostkey_waiter("hk-2"));
        assert!(!mgr.remove_auth_waiter("auth-1"));
    }

    #[test]
    fn known_host_keys_filters_case_insensitively_by_host_and_port() {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        let k1 = key("ssh-ed25519", "k1");
        let k2 = key("ssh-rsa", "k2");
        v.put(None, Item::KnownHost(record("Demo.Example", 22, &k1)))
            .unwrap();
        v.put(None, Item::KnownHost(record("demo.example", 2222, &k2)))
            .unwrap();
        v.put(None, Item::KnownHost(record("other.example", 22, &k2)))
            .unwrap();

        let matched = known_host_keys(&v, "demo.example", 22);
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].1.public_key, "k1");
    }
}
