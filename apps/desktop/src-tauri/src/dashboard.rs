//! Readers open connections without ever asking the user anything ([`connect_unattended`]). A host
//! that needs a password, a passphrase, a verification code or a host key decision is held until
//! the user retries, changes the host or opens a tab on it, and so is one whose sign-in failed, so
//! that tools like fail2ban never see repeated failures from this machine. A host whose first hop
//! does not answer the probe is not signed in to. When the page goes away the readers stop, and
//! their connections close a minute later unless a terminal tab took one over in the meantime
//! ([`Dashboard::take_connection`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hatoba_core::model::{Host, HostAuth, Item};
use hatoba_core::vault::Vault;
use hatoba_ssh::{ConnectConfig, ProxyConfig, SshSession};
use tauri::AppHandle;
use tokio::sync::{Notify, OnceCell, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::convert::stats_view;
use crate::dto::{DashboardEvent, DashboardHold, HostKeyPromptKind};
use crate::error::{AppError, KeyParseErrorKind, SshErrorKind};
use crate::host_chain::{JumpVersion, Versions, config_version, hops};
use crate::ssh::{Unattended, build_config, connect_unattended};
use crate::state::{MutexExt, state};

/// OpenSSH's default `MaxStartups` starts dropping unauthenticated connections past 10, which
/// matters when many hosts sit behind one jump host.
pub const MAX_SETUPS: usize = 8;
const LINGER: Duration = Duration::from_secs(60);
const RECHECK: Duration = Duration::from_secs(60);
const CONFIG_CHECK: Duration = Duration::from_secs(10);
/// Shared by every host with the same first hop, so 30 hosts behind one jump host probe it once.
const PROBE_FRESH: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

pub type Sink = Arc<dyn Fn(DashboardEvent) -> bool + Send + Sync>;

pub struct Dashboard {
    inner: Arc<Mutex<Inner>>,
    setups: Arc<Semaphore>,
}

impl Default for Dashboard {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            setups: Arc::new(Semaphore::new(MAX_SETUPS)),
        }
    }
}

#[derive(Default)]
struct Inner {
    next_watch: u64,
    next_reader: u64,
    /// Numbers every release, so a linger that a later one replaced leaves the connection.
    next_release: u64,
    watch: Option<Watch>,
    hosts: HashMap<String, HostEntry>,
    probes: HashMap<String, Arc<Probe>>,
    /// Jump hosts that failed to sign in (or need the user) for one host, by item id: every
    /// host behind one waits with it, so its rejected credentials are not tried again for each.
    hop_holds: HashMap<String, Held>,
    hop_gates: HashMap<String, HopGate>,
}

struct HopGate {
    passed: Option<String>,
    gate: Arc<Semaphore>,
}

struct Watch {
    id: u64,
    interval: Duration,
    sink: Sink,
}

#[derive(Default)]
struct HostEntry {
    reader: Option<Reader>,
    own: Option<Own>,
    hold: Option<Held>,
    unsupported: Option<(String, String)>,
    released: u64,
    reprobe: bool,
    blocked_by: Option<String>,
    read_with: Option<String>,
}

struct Reader {
    id: u64,
    cancel: CancellationToken,
    retry: Arc<Notify>,
}

struct Own {
    session: SshSession,
    config: String,
}

struct Held {
    hold: DashboardHold,
    error: Option<AppError>,
    version: String,
    hop: Option<JumpVersion>,
    /// For a jump host's hold: the host whose **Retry** tries the jump host again. The other
    /// hosts behind it keep waiting until that one gets past it.
    retry_by: Option<String>,
}

impl HopGate {
    fn new() -> Self {
        Self {
            passed: None,
            gate: Arc::new(Semaphore::new(1)),
        }
    }
}

struct Probe {
    at: Instant,
    online: OnceCell<bool>,
}

fn close(session: SshSession) {
    tauri::async_runtime::spawn(async move { session.disconnect().await });
}

impl Dashboard {
    /// Hosts both watches read keep their readers and connections, unless the interval changed; the
    /// others stop.
    pub fn watch(
        &self,
        app: &AppHandle,
        host_ids: &[String],
        interval_secs: u32,
        sink: Sink,
    ) -> u64 {
        let interval = Duration::from_secs(u64::from(interval_secs.clamp(1, 60)));
        let wanted: HashSet<&str> = host_ids.iter().map(String::as_str).collect();
        let mut inner = self.inner.lock_unpoisoned();
        inner.next_watch += 1;
        let id = inner.next_watch;
        let restart = inner.watch.as_ref().is_some_and(|w| w.interval != interval);
        inner.watch = Some(Watch { id, interval, sink });
        for (host_id, entry) in &mut inner.hosts {
            if (restart || !wanted.contains(host_id.as_str()))
                && let Some(reader) = entry.reader.take()
            {
                reader.cancel.cancel();
            }
        }
        for host_id in wanted {
            inner.next_reader += 1;
            let reader_id = inner.next_reader;
            let entry = inner.hosts.entry(host_id.to_owned()).or_default();
            if entry.reader.is_none() {
                let reader = Reader {
                    id: reader_id,
                    cancel: CancellationToken::new(),
                    retry: Arc::new(Notify::new()),
                };
                tauri::async_runtime::spawn(read_host(
                    app.clone(),
                    host_id.to_owned(),
                    reader_id,
                    interval,
                    reader.cancel.clone(),
                    Arc::clone(&reader.retry),
                ));
                entry.reader = Some(reader);
            }
        }
        // What is neither read, connected nor held is forgotten. The settings the page's readings
        // came from, and a server found to run neither Linux nor macOS, stay until the lock: a
        // host read again later drops readings made with other settings, and is not signed in to
        // again to learn that it cannot be read.
        inner.hosts.retain(|_, e| {
            e.reader.is_some()
                || e.own.is_some()
                || e.hold.is_some()
                || e.read_with.is_some()
                || e.unsupported.is_some()
        });
        id
    }

    pub fn unwatch(&self, id: u64) {
        let mut inner = self.inner.lock_unpoisoned();
        if inner.watch.as_ref().is_none_or(|w| w.id != id) {
            return;
        }
        inner.watch = None;
        for entry in inner.hosts.values_mut() {
            if let Some(reader) = entry.reader.take() {
                reader.cancel.cancel();
            }
        }
    }

    /// Stops active dashboard watches and readers (e.g. on WebView reload) while keeping
    /// credential holds and host capability cache intact until the vault locks.
    pub fn unwatch_all(&self) {
        let mut inner = self.inner.lock_unpoisoned();
        inner.watch = None;
        for entry in inner.hosts.values_mut() {
            if let Some(reader) = entry.reader.take() {
                reader.cancel.cancel();
            }
        }
    }

    pub fn wake(&self, host_id: &str) {
        if let Some(reader) = self
            .inner
            .lock_unpoisoned()
            .hosts
            .get(host_id)
            .and_then(|e| e.reader.as_ref())
        {
            reader.retry.notify_one();
        }
    }

    pub fn retry(&self, host_id: &str) {
        let mut inner = self.inner.lock_unpoisoned();
        let Some(entry) = inner.hosts.get_mut(host_id) else {
            return;
        };
        let hops: Vec<String> = entry
            .hold
            .take()
            .and_then(|h| h.hop)
            .map(|jump| jump.id)
            .into_iter()
            .chain(entry.blocked_by.take())
            .collect();
        entry.reprobe = true;
        if let Some(reader) = &entry.reader {
            reader.retry.notify_one();
        }
        for hop in hops {
            if let Some(held) = inner.hop_holds.get_mut(&hop) {
                held.retry_by = Some(host_id.to_owned());
            }
        }
    }

    /// The holds go too: they were made with hashes of the credentials, which start over at the
    /// lock ([`crate::host_chain::forget_secret_hashes`]), so a held host is tried once more after
    /// the unlock.
    pub fn stop_all(&self) {
        let sessions: Vec<SshSession> = {
            let mut inner = self.inner.lock_unpoisoned();
            inner.watch = None;
            inner.probes.clear();
            inner.hop_gates.clear();
            inner.hop_holds.clear();
            inner
                .hosts
                .values_mut()
                .filter_map(|entry| {
                    if let Some(reader) = entry.reader.take() {
                        reader.cancel.cancel();
                    }
                    entry.unsupported = None;
                    entry.read_with = None;
                    entry.hold = None;
                    entry.blocked_by = None;
                    entry.own.take().map(|own| own.session)
                })
                .collect()
        };
        sessions.into_iter().for_each(close);
    }

    pub fn take_connection(&self, host_id: &str, config: &str) -> Option<SshSession> {
        let mut inner = self.inner.lock_unpoisoned();
        let entry = inner.hosts.get_mut(host_id)?;
        let own = entry.own.take()?;
        if own.config == config && !own.session.is_closed() {
            Some(own.session)
        } else {
            close(own.session);
            None
        }
    }

    fn emit(&self, event: DashboardEvent) {
        let Some((id, sink)) = self
            .inner
            .lock_unpoisoned()
            .watch
            .as_ref()
            .map(|w| (w.id, Arc::clone(&w.sink)))
        else {
            return;
        };
        if !sink(event) {
            // The page is gone (a reload, say) without unwatching.
            self.unwatch(id);
        }
    }

    fn own(&self, host_id: &str, config: &str) -> Option<SshSession> {
        let mut inner = self.inner.lock_unpoisoned();
        let entry = inner.hosts.get_mut(host_id)?;
        let fresh = entry
            .own
            .as_ref()
            .is_some_and(|o| o.config == config && !o.session.is_closed());
        if fresh {
            return entry.own.as_ref().map(|o| o.session.clone());
        }
        if let Some(own) = entry.own.take() {
            close(own.session);
        }
        None
    }

    fn keep(
        &self,
        host_id: &str,
        session: SshSession,
        config: String,
        cancel: &CancellationToken,
    ) -> bool {
        let mut inner = self.inner.lock_unpoisoned();
        // Checked under the lock that `unwatch` and `stop_all` cancel under.
        if cancel.is_cancelled() {
            close(session);
            return false;
        }
        let entry = inner.hosts.entry(host_id.to_owned()).or_default();
        if let Some(old) = entry.own.replace(Own { session, config }) {
            close(old.session);
        }
        true
    }

    fn owns(&self, host_id: &str) -> bool {
        self.inner
            .lock_unpoisoned()
            .hosts
            .get(host_id)
            .is_some_and(|e| e.own.is_some())
    }

    fn settings_changed(&self, host_id: &str, config: &str) -> bool {
        let mut inner = self.inner.lock_unpoisoned();
        let Some(entry) = inner.hosts.get_mut(host_id) else {
            return false;
        };
        let changed = entry.read_with.as_deref().is_some_and(|c| c != config);
        if changed {
            entry.read_with = None;
        }
        changed
    }

    fn reading_with(&self, host_id: &str, config: &str) {
        let mut inner = self.inner.lock_unpoisoned();
        let entry = inner.hosts.entry(host_id.to_owned()).or_default();
        entry.read_with = Some(config.to_owned());
    }

    fn drop_own(&self, host_id: &str) {
        let own = self
            .inner
            .lock_unpoisoned()
            .hosts
            .get_mut(host_id)
            .and_then(|e| e.own.take());
        if let Some(own) = own {
            close(own.session);
        }
    }

    fn reader_ended(&self, host_id: &str, reader_id: u64) {
        if let Some(entry) = self.inner.lock_unpoisoned().hosts.get_mut(host_id)
            && entry.reader.as_ref().is_some_and(|r| r.id == reader_id)
        {
            entry.reader = None;
        }
        self.release(host_id);
    }

    fn release(&self, host_id: &str) {
        let generation = {
            let mut inner = self.inner.lock_unpoisoned();
            inner.next_release += 1;
            let generation = inner.next_release;
            let Some(entry) = inner.hosts.get_mut(host_id) else {
                return;
            };
            entry.released = generation;
            if entry.own.is_none() {
                return;
            }
            generation
        };
        let inner = Arc::clone(&self.inner);
        let host_id = host_id.to_owned();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(LINGER).await;
            let own = {
                let mut inner = inner.lock_unpoisoned();
                inner.hosts.get_mut(&host_id).and_then(|entry| {
                    (entry.reader.is_none() && entry.released == generation)
                        .then(|| entry.own.take())
                        .flatten()
                })
            };
            if let Some(own) = own {
                own.session.disconnect().await;
            }
        });
    }

    fn held(&self, host_id: &str, version: &str) -> Option<(DashboardHold, Option<AppError>)> {
        let mut inner = self.inner.lock_unpoisoned();
        let entry = inner.hosts.get_mut(host_id)?;
        if entry.hold.as_ref().is_some_and(|h| h.version != version) {
            entry.hold = None;
        }
        entry.hold.as_ref().map(|h| (h.hold, h.error.clone()))
    }

    fn hold(
        &self,
        host_id: &str,
        hold: DashboardHold,
        error: Option<AppError>,
        version: String,
        hop: Option<&JumpVersion>,
    ) {
        let mut inner = self.inner.lock_unpoisoned();
        if let Some(jump) = hop {
            if let Some(gate) = inner.hop_gates.get_mut(&jump.id) {
                gate.passed = None;
            }
            inner.hop_holds.insert(
                jump.id.clone(),
                Held {
                    hold,
                    error: error.clone(),
                    version: jump.version.clone(),
                    hop: None,
                    retry_by: None,
                },
            );
        }
        inner.hosts.entry(host_id.to_owned()).or_default().hold = Some(Held {
            hold,
            error,
            version,
            hop: hop.cloned(),
            retry_by: None,
        });
    }

    fn passed(&self, jumps: &[JumpVersion]) {
        let mut inner = self.inner.lock_unpoisoned();
        for jump in jumps {
            inner
                .hop_gates
                .entry(jump.id.clone())
                .or_insert_with(HopGate::new)
                .passed = Some(jump.version.clone());
            if inner
                .hop_holds
                .get(&jump.id)
                .is_some_and(|h| h.version == jump.version)
            {
                inner.hop_holds.remove(&jump.id);
            }
            // A host held at the jump host as it connects now follows as well; one turned away
            // after the jump host changed stays held.
            for entry in inner.hosts.values_mut() {
                if entry
                    .hold
                    .as_ref()
                    .is_some_and(|h| h.hop.as_ref() == Some(jump))
                {
                    entry.hold = None;
                }
            }
        }
    }

    /// Waits until the host may try its jump hosts: through one that has not let a connection
    /// through as it connects now, one connection at a time goes, so its rejected password is
    /// not sent once per host behind it before the first rejection is known. The permits are
    /// held until the attempt's outcome is recorded.
    async fn through(&self, jumps: &[JumpVersion]) -> Option<Vec<OwnedSemaphorePermit>> {
        let mut permits = Vec::new();
        // In one order for every host, so two hosts whose chains were edited in between never
        // wait on each other's gates.
        let mut order: Vec<&JumpVersion> = jumps.iter().collect();
        order.sort_by(|a, b| a.id.cmp(&b.id));
        order.dedup_by(|a, b| a.id == b.id);
        for jump in order {
            let gate = {
                let mut inner = self.inner.lock_unpoisoned();
                let entry = inner
                    .hop_gates
                    .entry(jump.id.clone())
                    .or_insert_with(HopGate::new);
                if entry.passed.as_deref() == Some(jump.version.as_str()) {
                    continue;
                }
                Arc::clone(&entry.gate)
            };
            let permit = gate.acquire_owned().await.ok()?;
            let passed = self
                .inner
                .lock_unpoisoned()
                .hop_gates
                .get(&jump.id)
                .and_then(|g| g.passed.as_deref())
                == Some(jump.version.as_str());
            if !passed {
                permits.push(permit);
            }
        }
        Some(permits)
    }

    fn jump_held(
        &self,
        host_id: &str,
        jumps: &[JumpVersion],
    ) -> Option<(DashboardHold, Option<AppError>)> {
        let mut inner = self.inner.lock_unpoisoned();
        let mut found = None;
        for jump in jumps {
            match inner.hop_holds.get(&jump.id) {
                Some(h) if h.version == jump.version => {
                    if h.retry_by.as_deref() == Some(host_id) {
                        continue;
                    }
                    found = Some((jump.id.clone(), h.hold, h.error.clone()));
                    break;
                }
                Some(_) => {
                    inner.hop_holds.remove(&jump.id);
                }
                None => {}
            }
        }
        let entry = inner.hosts.entry(host_id.to_owned()).or_default();
        entry.blocked_by = found.as_ref().map(|(id, ..)| id.clone());
        found.map(|(_, hold, error)| (hold, error))
    }

    fn unsupported(&self, host_id: &str, config: &str) -> Option<String> {
        let inner = self.inner.lock_unpoisoned();
        let (version, system) = inner.hosts.get(host_id)?.unsupported.as_ref()?;
        (version == config).then(|| system.clone())
    }

    fn set_unsupported(&self, host_id: &str, config: String, system: String) {
        let own = {
            let mut inner = self.inner.lock_unpoisoned();
            let entry = inner.hosts.entry(host_id.to_owned()).or_default();
            entry.unsupported = Some((config, system));
            entry.own.take()
        };
        if let Some(own) = own {
            close(own.session);
        }
    }

    async fn probe(&self, host_id: &str, target: &ProbeTarget) -> bool {
        let probe = {
            let mut inner = self.inner.lock_unpoisoned();
            let reprobe = inner
                .hosts
                .get_mut(host_id)
                .is_some_and(|e| std::mem::take(&mut e.reprobe));
            let key = target.key();
            match inner.probes.get(&key) {
                Some(p) if !reprobe && p.at.elapsed() < PROBE_FRESH => Arc::clone(p),
                _ => {
                    let p = Arc::new(Probe {
                        at: Instant::now(),
                        online: OnceCell::new(),
                    });
                    inner.probes.insert(key, Arc::clone(&p));
                    p
                }
            }
        };
        *probe
            .online
            .get_or_init(|| async {
                hatoba_ssh::tcp_probe_via(
                    target.proxy.as_ref(),
                    &target.host,
                    target.port,
                    PROBE_TIMEOUT,
                )
                .await
                .is_some()
            })
            .await
    }
}

fn asks_password(host: &Host) -> bool {
    match &host.auth {
        HostAuth::Ask => true,
        HostAuth::Password { password } => password.is_empty(),
        HostAuth::Key { .. } | HostAuth::Agent => false,
    }
}

#[derive(Debug, Clone)]
struct ProbeTarget {
    host: String,
    port: u16,
    proxy: Option<ProxyConfig>,
}

impl ProbeTarget {
    /// The proxy's endpoint counts, not its credentials: two saved proxies on one endpoint with
    /// different credentials practically never happen.
    fn key(&self) -> String {
        let via = self.proxy.as_ref().map_or_else(String::new, |p| {
            format!(" via {:?} {}:{}", p.kind, p.host, p.port)
        });
        format!("{}:{}{via}", self.host, self.port)
    }
}

#[derive(Debug)]
enum Stop {
    Hold(DashboardHold),
    Failed(AppError),
}

struct Plan {
    versions: Versions,
    connect: Result<ConnectConfig, Stop>,
    probe: Result<ProbeTarget, AppError>,
}

fn plan(vault: &Vault, host_id: &str) -> Option<Plan> {
    let host = vault.get(host_id).and_then(Item::as_host)?;
    let versions = Versions::of(vault, host);
    let hops = hops(vault, host);
    let connect = if hops.iter().any(|h| asks_password(h)) {
        Err(Stop::Hold(DashboardHold::Password))
    } else {
        build_config(vault, host, Some(host_id), None).map_err(Stop::Failed)
    };
    let first = hops.last().copied().unwrap_or(host);
    let probe = crate::ssh::resolve_proxy(vault, &first.proxy).map(|proxy| ProbeTarget {
        host: first.address.clone(),
        port: first.port,
        proxy,
    });
    Some(Plan {
        versions,
        connect,
        probe,
    })
}

fn passed(hops: &[JumpVersion], hop: Option<usize>) -> &[JumpVersion] {
    match hop {
        Some(at) => &hops[hops.len() - at.min(hops.len())..],
        None => &[],
    }
}

fn jump_at(hops: &[JumpVersion], hop: Option<usize>) -> Option<&JumpVersion> {
    let at = hop?;
    (at < hops.len()).then(|| &hops[hops.len() - 1 - at])
}

fn hold_for(err: &AppError, outcome: &Unattended) -> Option<DashboardHold> {
    if let Some(kind) = outcome.host_key() {
        return Some(match kind {
            HostKeyPromptKind::New => DashboardHold::HostKeyNew,
            HostKeyPromptKind::Changed => DashboardHold::HostKeyChanged,
        });
    }
    if outcome.prompted() {
        // The saved password answers the first lone password prompt itself, so another one
        // means it was rejected.
        return Some(if outcome.password_prompted() {
            DashboardHold::SignInFailed
        } else {
            DashboardHold::Prompt
        });
    }
    if err.ssh_kind == Some(SshErrorKind::KeyParse)
        || matches!(
            err.key_kind,
            Some(KeyParseErrorKind::PassphraseRequired | KeyParseErrorKind::WrongPassphrase)
        )
    {
        return Some(DashboardHold::Passphrase);
    }
    match err.ssh_kind {
        Some(SshErrorKind::AuthFailed) => Some(DashboardHold::SignInFailed),
        // A server that hangs up once sign-in began (too many keys from the agent, or one
        // rejected password on a device that allows one) failed the sign-in as much as one
        // that says no, and tools like fail2ban count it the same.
        Some(SshErrorKind::Disconnected | SshErrorKind::Protocol | SshErrorKind::Other)
            if outcome.signing_in() =>
        {
            Some(DashboardHold::SignInFailed)
        }
        _ => None,
    }
}

enum Next {
    Read { session: SshSession, tab: bool },
    Wait(Option<Duration>),
}

async fn read_host(
    app: AppHandle,
    host_id: String,
    reader_id: u64,
    interval: Duration,
    cancel: CancellationToken,
    retry: Arc<Notify>,
) {
    let state = state(&app);
    loop {
        let id = host_id.clone();
        let Ok(Some(plan)) = state
            .with_unlocked_blocking(move |v| Ok(plan(v, &id)))
            .await
        else {
            break;
        };
        let config = plan.versions.config.clone();
        let next = tokio::select! {
            biased;
            () = cancel.cancelled() => break,
            next = connect_step(&app, &host_id, plan, &cancel) => next,
        };
        let wait = match next {
            Next::Wait(wait) => wait,
            Next::Read { session, tab } => tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                wait = read_step(&app, &host_id, &session, tab, interval, config) => wait,
            },
        };
        if let Some(wait) = wait.filter(|w| !w.is_zero()) {
            tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                () = tokio::time::sleep(wait) => {}
                () = retry.notified() => {}
            }
        }
    }
    state.dashboard.reader_ended(&host_id, reader_id);
}

async fn connect_step(
    app: &AppHandle,
    host_id: &str,
    plan: Plan,
    cancel: &CancellationToken,
) -> Next {
    let state = state(app);
    let dash = &state.dashboard;
    let host = host_id.to_owned();
    if dash.settings_changed(host_id, &plan.versions.config) {
        dash.emit(DashboardEvent::Reset {
            host_id: host.clone(),
        });
    }
    let tab = state
        .connections
        .session_for(host_id, &plan.versions.config);
    // Known only from a connection made for the host as it is now: the recorded system may be that
    // of a server the host no longer names, or one since replaced.
    if let Some(system) = dash.unsupported(host_id, &plan.versions.config) {
        let online = match (&tab, &plan.probe) {
            (Some(_), _) => true,
            (None, Ok(target)) => dash.probe(host_id, target).await,
            (None, Err(_)) => false,
        };
        dash.emit(DashboardEvent::Probe {
            host_id: host.clone(),
            online,
        });
        if online {
            dash.emit(DashboardEvent::Unsupported {
                host_id: host,
                system,
            });
        }
        return Next::Wait(Some(RECHECK));
    }
    if let Some(session) = tab {
        dash.drop_own(host_id);
        return Next::Read { session, tab: true };
    }
    if let Some(session) = dash.own(host_id, &plan.versions.config) {
        return Next::Read {
            session,
            tab: false,
        };
    }
    let probe = match plan.probe {
        Ok(target) => target,
        Err(error) => {
            dash.emit(DashboardEvent::Failed {
                host_id: host,
                error,
            });
            return Next::Wait(Some(RECHECK));
        }
    };
    // An offline host shows as offline, whatever else would keep it from signing in. A dead
    // host would also hold a slot until its connection timed out.
    let online = dash.probe(host_id, &probe).await;
    dash.emit(DashboardEvent::Probe {
        host_id: host.clone(),
        online,
    });
    if !online {
        return Next::Wait(Some(RECHECK));
    }
    let version = plan.versions.all();
    if let Some((hold, error)) = dash.held(host_id, &version) {
        dash.emit(DashboardEvent::Held {
            host_id: host,
            hold,
            error,
        });
        // Never signs in on its own, but finds a tab opened on the host.
        return Next::Wait(Some(RECHECK));
    }
    // The host's hops: the host itself, which other hosts may be reached through, then its jump
    // hosts outwards. Its version as a jump host is that of its own chain.
    let hops: Vec<JumpVersion> = std::iter::once(JumpVersion {
        id: host_id.to_owned(),
        version: version.clone(),
    })
    .chain(plan.versions.jumps.iter().cloned())
    .collect();
    if let Some((hold, error)) = dash.jump_held(host_id, &hops) {
        dash.emit(DashboardEvent::Held {
            host_id: host,
            hold,
            error,
        });
        return Next::Wait(Some(RECHECK));
    }
    let cfg = match plan.connect {
        Ok(cfg) => cfg,
        Err(Stop::Hold(hold)) => {
            dash.emit(DashboardEvent::Held {
                host_id: host,
                hold,
                error: None,
            });
            return Next::Wait(Some(RECHECK));
        }
        Err(Stop::Failed(error)) => {
            dash.emit(DashboardEvent::Failed {
                host_id: host,
                error,
            });
            return Next::Wait(Some(RECHECK));
        }
    };
    dash.emit(DashboardEvent::Connecting {
        host_id: host.clone(),
    });
    let Some(gates) = dash.through(&hops).await else {
        return Next::Wait(None);
    };
    let Ok(permit) = Arc::clone(&dash.setups).acquire_owned().await else {
        return Next::Wait(None);
    };
    // Another host behind the same jump host may have been turned away while this one waited.
    if let Some((hold, error)) = dash.jump_held(host_id, &hops) {
        drop(permit);
        dash.emit(DashboardEvent::Held {
            host_id: host,
            hold,
            error,
        });
        return Next::Wait(Some(RECHECK));
    }
    // The connection's hops are those of the plan's chain, unless the vault changed in between.
    let same_chain = cfg.jump.len() + 1 == hops.len();
    let (result, outcome) = connect_unattended(app, cfg, None).await;
    let hop = outcome.hop().filter(|_| same_chain);
    drop(permit);
    let session = match result {
        Ok(session) => {
            dash.passed(&hops);
            session
        }
        Err(error) => {
            dash.passed(passed(&hops, hop));
            match hold_for(&error, &outcome) {
                Some(hold) => {
                    let jump = jump_at(&hops, hop);
                    dash.hold(host_id, hold, Some(error.clone()), version, jump);
                    dash.emit(DashboardEvent::Held {
                        host_id: host,
                        hold,
                        error: Some(error),
                    });
                }
                None => dash.emit(DashboardEvent::Failed {
                    host_id: host,
                    error,
                }),
            }
            return Next::Wait(Some(RECHECK));
        }
    };
    drop(gates);
    // A tab may have connected while this one did.
    if let Some(tab) = state
        .connections
        .session_for(host_id, &plan.versions.config)
    {
        close(session);
        return Next::Read {
            session: tab,
            tab: true,
        };
    }
    if !dash.keep(host_id, session.clone(), plan.versions.config, cancel) {
        return Next::Wait(None);
    }
    let os = session.server_os().map(hatoba_ssh::ServerOs::as_str);
    let id = host_id.to_owned();
    if let Err(e) = state
        .with_unlocked_blocking(move |v| Ok(v.set_host_os(&id, os)?))
        .await
    {
        tracing::debug!("server OS not recorded: {}", e.detail);
    }
    Next::Read {
        session,
        tab: false,
    }
}

async fn read_step(
    app: &AppHandle,
    host_id: &str,
    session: &SshSession,
    mut tab: bool,
    interval: Duration,
    config: String,
) -> Option<Duration> {
    let state = state(app);
    let dash = &state.dashboard;
    let host = host_id.to_owned();
    let (handle, mut events) = match session.open_dashboard_stats(interval).await {
        Ok(started) => started,
        Err(error) => {
            if session.is_closed() {
                return Some(Duration::ZERO);
            }
            dash.emit(DashboardEvent::Failed {
                host_id: host,
                error: error.into(),
            });
            return Some(RECHECK);
        }
    };
    dash.reading_with(host_id, &config);
    dash.emit(DashboardEvent::Reading {
        host_id: host.clone(),
        os: session
            .server_os()
            .map(|os| hatoba_ssh::ServerOs::as_str(os).to_owned()),
        tab,
    });
    let mut checked = tokio::time::Instant::now();
    let wait = loop {
        match events.recv().await {
            Some(hatoba_ssh::StatsEvent::Stats(stats)) => {
                dash.emit(DashboardEvent::Stats {
                    host_id: host.clone(),
                    stats: Box::new(stats_view(*stats)),
                });
                // A tab took the connection over: it is the tab's from now on.
                if !tab && !dash.owns(host_id) {
                    tab = true;
                    dash.emit(DashboardEvent::Reading {
                        host_id: host.clone(),
                        os: session
                            .server_os()
                            .map(|os| hatoba_ssh::ServerOs::as_str(os).to_owned()),
                        tab,
                    });
                }
                // A connection serves the host as it was when it connected: after an edit or a
                // sync pull, the reader connects again (a tab keeps its connection).
                if checked.elapsed() >= CONFIG_CHECK {
                    checked = tokio::time::Instant::now();
                    let id = host.clone();
                    let current = state
                        .with_unlocked_blocking(move |v| {
                            Ok(v.get(&id)
                                .and_then(Item::as_host)
                                .map(|h| config_version(v, h)))
                        })
                        .await;
                    if !matches!(current, Ok(Some(c)) if c == config) {
                        break Some(Duration::ZERO);
                    }
                }
            }
            Some(hatoba_ssh::StatsEvent::Unsupported(system)) => {
                dash.set_unsupported(host_id, config, system);
                break Some(Duration::ZERO);
            }
            Some(hatoba_ssh::StatsEvent::Ended(error)) => {
                if session.is_closed() {
                    break Some(Duration::ZERO);
                }
                dash.emit(DashboardEvent::Failed {
                    host_id: host,
                    error: error.into(),
                });
                break Some(RECHECK);
            }
            None => break Some(RECHECK),
        }
    };
    drop(handle);
    wait
}

#[cfg(test)]
mod tests {
    use hatoba_core::KdfParams;
    use hatoba_core::model::HostProxy;

    use super::*;

    fn vault() -> Vault {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        vault
    }

    fn host(address: &str, auth: HostAuth, jump: Option<&str>) -> Item {
        Item::Host(Host {
            name: address.to_owned(),
            address: address.to_owned(),
            port: 22,
            username: "deploy".to_owned(),
            auth,
            jump_host_id: jump.map(str::to_owned),
            proxy: HostProxy::Direct,
            ..Host::default()
        })
    }

    fn password(p: &str) -> HostAuth {
        HostAuth::Password {
            password: zeroize::Zeroizing::new(p.to_owned()),
        }
    }

    fn get(v: &Vault, id: &str) -> Host {
        v.get(id).and_then(Item::as_host).cloned().unwrap()
    }

    #[test]
    fn a_password_asked_on_any_hop_holds_the_host_before_connecting() {
        let mut v = vault();
        let saved = v.put(None, host("db", password("pw"), None)).unwrap();
        let plan = plan(&v, &saved).unwrap();
        assert!(plan.connect.is_ok());
        assert_eq!(plan.probe.unwrap().host, "db");

        let ask = v.put(None, host("ask", HostAuth::Ask, None)).unwrap();
        assert!(matches!(
            plan_of(&v, &ask).connect,
            Err(Stop::Hold(DashboardHold::Password))
        ));
        let empty = v.put(None, host("empty", password(""), None)).unwrap();
        assert!(matches!(
            plan_of(&v, &empty).connect,
            Err(Stop::Hold(DashboardHold::Password))
        ));

        let bastion = v.put(None, host("bastion", HostAuth::Ask, None)).unwrap();
        let behind = v
            .put(None, host("app", password("pw"), Some(&bastion)))
            .unwrap();
        let plan = plan_of(&v, &behind);
        assert!(matches!(
            plan.connect,
            Err(Stop::Hold(DashboardHold::Password))
        ));
        assert_eq!(plan.probe.unwrap().host, "bastion");
        assert!(super::plan(&v, "missing").is_none());
    }

    fn plan_of(v: &Vault, id: &str) -> Plan {
        plan(v, id).unwrap()
    }

    #[test]
    fn a_server_without_proc_is_known_for_the_settings_it_was_seen_with() {
        let mut v = vault();
        let id = v.put(None, host("bsd", password("pw"), None)).unwrap();
        let dash = Dashboard::default();
        let before = plan_of(&v, &id).versions.config;
        dash.set_unsupported(&id, before.clone(), "FreeBSD".into());
        assert_eq!(dash.unsupported(&id, &before).as_deref(), Some("FreeBSD"));
        v.set_host_os(&id, Some("freebsd")).unwrap();
        assert_eq!(plan_of(&v, &id).versions.config, before);
        let mut edited = get(&v, &id);
        edited.address = "linux.example".to_owned();
        v.put(Some(&id), Item::Host(edited)).unwrap();
        let after = plan_of(&v, &id).versions.config;
        assert_eq!(dash.unsupported(&id, &after), None);
        dash.set_unsupported(&id, after.clone(), "FreeBSD".into());
        dash.stop_all();
        assert_eq!(dash.unsupported(&id, &after), None);
    }

    #[test]
    fn the_lock_ends_the_holds() {
        let dash = Dashboard::default();
        let bastion = JumpVersion {
            id: "bastion".to_owned(),
            version: "v".to_owned(),
        };
        dash.hold(
            "app",
            DashboardHold::SignInFailed,
            None,
            "app v".to_owned(),
            Some(&bastion),
        );
        dash.stop_all();
        assert!(dash.held("app", "app v").is_none());
        assert!(
            dash.jump_held("other", std::slice::from_ref(&bastion))
                .is_none()
        );
    }

    #[test]
    fn readings_made_with_other_settings_are_dropped_once() {
        let dash = Dashboard::default();
        assert!(!dash.settings_changed("h", "a"));
        dash.reading_with("h", "a");
        assert!(!dash.settings_changed("h", "a"));
        assert!(dash.settings_changed("h", "b"));
        assert!(!dash.settings_changed("h", "b"));
        assert!(!dash.settings_changed("h", "c"));
        dash.reading_with("h", "b");
        dash.stop_all();
        assert!(!dash.settings_changed("h", "c"));
    }

    #[test]
    fn a_looping_chain_ends() {
        let mut v = vault();
        let a = v.put(None, host("a", password("pw"), None)).unwrap();
        let b = v.put(None, host("b", password("pw"), Some(&a))).unwrap();
        let mut first = get(&v, &a);
        first.jump_host_id = Some(b.clone());
        v.put(Some(&a), Item::Host(first)).unwrap();
        let host = get(&v, &b);
        assert!(hops(&v, &host).len() <= 9);
        assert!(matches!(plan_of(&v, &b).connect, Err(Stop::Failed(_))));
    }

    #[test]
    fn failures_that_need_the_user_hold_the_host() {
        let quiet = Unattended::default();
        let ssh = |kind| AppError::ssh(kind, "detail");
        assert_eq!(
            hold_for(&ssh(SshErrorKind::AuthFailed), &quiet),
            Some(DashboardHold::SignInFailed)
        );
        assert_eq!(hold_for(&ssh(SshErrorKind::Timeout), &quiet), None);
        assert_eq!(
            hold_for(&ssh(SshErrorKind::KeyParse), &quiet),
            Some(DashboardHold::Passphrase)
        );
        let mut passphrase = AppError::new(crate::error::ErrorCode::KeyParse, "encrypted");
        passphrase.key_kind = Some(KeyParseErrorKind::PassphraseRequired);
        assert_eq!(
            hold_for(&passphrase, &quiet),
            Some(DashboardHold::Passphrase)
        );
    }

    #[test]
    fn a_server_that_hangs_up_during_sign_in_failed_it() {
        let lost = AppError::ssh(SshErrorKind::Disconnected, "connection lost");
        // Before any host key checked out, a lost connection is the network's.
        assert_eq!(hold_for(&lost, &Unattended::default()), None);
        let signing_in = Unattended::for_tests(true, false, false);
        assert_eq!(
            hold_for(&lost, &signing_in),
            Some(DashboardHold::SignInFailed)
        );
        let timeout = AppError::ssh(SshErrorKind::Timeout, "timed out");
        assert_eq!(hold_for(&timeout, &signing_in), None);
        let cancelled = AppError::ssh(SshErrorKind::Cancelled, "cancelled");
        assert_eq!(
            hold_for(&cancelled, &Unattended::for_tests(true, true, false)),
            Some(DashboardHold::Prompt)
        );
        assert_eq!(
            hold_for(&cancelled, &Unattended::for_tests(true, true, true)),
            Some(DashboardHold::SignInFailed)
        );
    }

    #[test]
    fn probes_of_one_first_hop_share_a_key() {
        let target = |host: &str, proxy: Option<ProxyConfig>| ProbeTarget {
            host: host.to_owned(),
            port: 22,
            proxy,
        };
        assert_eq!(target("bastion", None).key(), target("bastion", None).key());
        assert_ne!(target("bastion", None).key(), target("other", None).key());
        let proxy = ProxyConfig {
            kind: hatoba_ssh::ProxyKind::Socks5,
            host: "127.0.0.1".to_owned(),
            port: 1080,
            username: String::new(),
            password: zeroize::Zeroizing::new("secret".to_owned()),
        };
        let via = target("bastion", Some(proxy.clone())).key();
        assert_ne!(via, target("bastion", None).key());
        assert!(!via.contains("secret"));
    }

    #[test]
    fn a_jump_host_that_turned_one_host_away_holds_every_host_behind_it() {
        let dash = Dashboard::default();
        let bastion = JumpVersion {
            id: "bastion".to_owned(),
            version: "v1".to_owned(),
        };
        let rejected = AppError::ssh(SshErrorKind::AuthFailed, "denied");
        dash.hold(
            "app-1",
            DashboardHold::SignInFailed,
            Some(rejected),
            "app-1 v".to_owned(),
            Some(&bastion),
        );
        let held = dash.jump_held("app-2", std::slice::from_ref(&bastion));
        assert_eq!(held.map(|(h, _)| h), Some(DashboardHold::SignInFailed));
        let other = JumpVersion {
            id: "other".to_owned(),
            ..bastion.clone()
        };
        assert!(
            dash.jump_held("app-3", std::slice::from_ref(&other))
                .is_none()
        );

        dash.jump_held("app-2", std::slice::from_ref(&bastion));
        dash.retry("app-2");
        assert!(
            dash.jump_held("app-2", std::slice::from_ref(&bastion))
                .is_none()
        );
        assert!(
            dash.jump_held("app-4", std::slice::from_ref(&bastion))
                .is_some()
        );
        assert!(dash.held("app-1", "app-1 v").is_some());
        dash.passed(std::slice::from_ref(&bastion));
        assert!(
            dash.jump_held("app-4", std::slice::from_ref(&bastion))
                .is_none()
        );
        assert!(dash.held("app-1", "app-1 v").is_none());
        let changed = JumpVersion {
            version: "v-new".to_owned(),
            ..bastion.clone()
        };
        dash.hold(
            "app-5",
            DashboardHold::SignInFailed,
            None,
            "app-5 v".to_owned(),
            Some(&changed),
        );
        dash.passed(std::slice::from_ref(&bastion));
        assert!(dash.held("app-5", "app-5 v").is_some());

        dash.hold(
            "app-1",
            DashboardHold::SignInFailed,
            None,
            "app-1 v".to_owned(),
            Some(&bastion),
        );
        let edited = JumpVersion {
            version: "v2".to_owned(),
            ..bastion.clone()
        };
        assert!(dash.jump_held("app-2", &[edited]).is_none());
        assert!(dash.jump_held("app-2", &[bastion]).is_none());
    }

    #[tokio::test]
    async fn hosts_behind_a_jump_host_try_it_one_at_a_time_until_one_got_through() {
        let dash = Dashboard::default();
        let bastion = JumpVersion {
            id: "bastion".to_owned(),
            version: "v1".to_owned(),
        };
        let jumps = std::slice::from_ref(&bastion);
        let first = dash.through(jumps).await.unwrap();
        assert_eq!(first.len(), 1);
        let second = dash.through(jumps);
        tokio::pin!(second);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut second)
                .await
                .is_err()
        );
        dash.passed(jumps);
        drop(first);
        assert!(second.await.unwrap().is_empty());
        assert!(dash.through(jumps).await.unwrap().is_empty());
        dash.hold(
            "app",
            DashboardHold::SignInFailed,
            None,
            "app v".to_owned(),
            Some(&bastion),
        );
        assert_eq!(dash.through(jumps).await.unwrap().len(), 1);
        dash.passed(jumps);
        let edited = JumpVersion {
            version: "v2".to_owned(),
            ..bastion.clone()
        };
        assert_eq!(dash.through(&[edited]).await.unwrap().len(), 1);
    }

    #[test]
    fn a_connection_that_failed_further_in_got_past_the_jump_hosts_outwards() {
        let jump = |id: &str| JumpVersion {
            id: id.to_owned(),
            version: "v".to_owned(),
        };
        // Outwards: the host, the inner jump host, then the outer one, which is connected to
        // first.
        let hops = [jump("app"), jump("inner"), jump("outer")];
        let ids = |hop: Option<usize>| -> Vec<String> {
            passed(&hops, hop).iter().map(|j| j.id.clone()).collect()
        };
        assert!(ids(None).is_empty());
        assert!(ids(Some(0)).is_empty());
        assert_eq!(ids(Some(1)), ["outer"]);
        assert_eq!(ids(Some(2)), ["inner", "outer"]);
        // Hops are told apart by place, so two on one address and port are not confused.
        let at = |hop: Option<usize>| jump_at(&hops, hop).map(|j| j.id.as_str());
        assert_eq!(at(Some(0)), Some("outer"));
        assert_eq!(at(Some(1)), Some("inner"));
        assert_eq!(at(Some(2)), Some("app"));
        assert_eq!(at(None), None);
    }

    #[tokio::test]
    async fn no_more_than_eight_connections_are_set_up_at_once() {
        let dash = Dashboard::default();
        let running = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let most = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tasks = (0..30).map(|_| {
            let setups = Arc::clone(&dash.setups);
            let (running, most) = (Arc::clone(&running), Arc::clone(&most));
            tokio::spawn(async move {
                let _permit = setups.acquire_owned().await.unwrap();
                let now = running.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                most.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            })
        });
        futures::future::join_all(tasks).await;
        assert_eq!(most.load(std::sync::atomic::Ordering::SeqCst), MAX_SETUPS);
    }

    #[test]
    fn unwatch_all_cancels_readers_without_clearing_holds() {
        let dash = Dashboard::default();
        let bastion = JumpVersion {
            id: "bastion".to_owned(),
            version: "v1".to_owned(),
        };
        dash.hold(
            "app",
            DashboardHold::SignInFailed,
            None,
            "app v".to_owned(),
            Some(&bastion),
        );
        let cancel = CancellationToken::new();
        {
            let mut inner = dash.inner.lock_unpoisoned();
            inner.hosts.entry("app".to_owned()).or_default().reader = Some(Reader {
                id: 1,
                cancel: cancel.clone(),
                retry: Arc::new(Notify::new()),
            });
        }

        dash.unwatch_all();

        assert!(cancel.is_cancelled());
        let inner = dash.inner.lock_unpoisoned();
        assert!(inner.watch.is_none());
        assert!(inner.hosts["app"].reader.is_none());
        assert!(inner.hosts["app"].hold.is_some());
        assert!(inner.hop_holds.contains_key("bastion"));
    }
}
