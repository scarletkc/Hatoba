//! Closing a tab closes only its shell: the connection closes once no tab and no forward is left on
//! it. Hidden to the tray, Hatoba keeps it running.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::stream::{self, StreamExt};
use hatoba_core::model::{ForwardKind, Item, PortForward};
use hatoba_core::vault::Vault;
use hatoba_ssh::{
    ConnectConfig, DynamicForward, ForwardHandle, LocalForward, RemoteForward, SshSession,
};
use tauri::AppHandle;
use tauri_specta::Event;

use crate::dto::{
    ConnectionsEvent, FailedForwardView, ForwardsLostEvent, HostConnectionView, RunningForwardView,
};
use crate::error::{AppError, AppResult, ErrorCode, SshErrorKind};
use crate::ssh::{Overrides, build_config, connect_with};
use crate::state::{AppState, MutexExt, now_ms, state};

/// OpenSSH allows 10 sessions on a connection by default (`MaxSessions`), and each tab may also
/// hold one for SFTP, besides the resource usage readouts of the tab in front and of the dashboard.
pub const TABS_PER_CONNECTION: usize = 4;

/// A channel opens in one round trip, and a connection the network dropped is otherwise noticed
/// only once its keepalives go unanswered, after a minute or more.
pub const JOIN_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Connection {
    pub session: SshSession,
    pub host_id: String,
    /// Tabs and forwards join it only while the host connects that way. The lock starts the
    /// version's hashes over, so the unlock stamps it again ([`Connections::restamp`]).
    config: Mutex<String>,
    current_at_lock: AtomicBool,
    pub host_name: String,
    users: Mutex<Users>,
}

#[derive(Default)]
struct Users {
    tabs: usize,
    starting: usize,
    forwards: HashMap<String, RunningForward>,
    failed: HashMap<String, AppError>,
    full: bool,
    stale: bool,
    closing: bool,
}

impl Users {
    fn unused(&self) -> bool {
        self.tabs == 0 && self.starting == 0 && self.forwards.is_empty()
    }
}

struct RunningForward {
    handle: ForwardHandle,
    name: String,
    kind: crate::dto::ForwardKind,
    address: String,
    dest: String,
}

pub struct Tab {
    conn: Arc<Connection>,
    refused: bool,
}

impl Tab {
    pub fn connection(&self) -> &Arc<Connection> {
        &self.conn
    }

    pub fn refused(mut self) {
        self.refused = true;
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        // In the one lock, so that no other tab leaving meanwhile undoes the mark.
        let refused = self.refused;
        self.conn.leave(|u| {
            u.tabs -= 1;
            u.full = refused;
        });
    }
}

struct Starting(Arc<Connection>);

impl Drop for Starting {
    fn drop(&mut self) {
        self.0.leave(|u| u.starting -= 1);
    }
}

impl Connection {
    fn users(&self) -> MutexGuard<'_, Users> {
        self.users.lock_unpoisoned()
    }

    fn open(&self) -> bool {
        !self.session.is_closed() && !self.users().closing
    }

    fn join_tab(self: &Arc<Self>) -> Option<Tab> {
        let mut users = self.users();
        if users.closing
            || users.full
            || users.stale
            || users.tabs >= TABS_PER_CONNECTION
            || self.session.is_closed()
        {
            return None;
        }
        users.tabs += 1;
        Some(Tab {
            conn: Arc::clone(self),
            refused: false,
        })
    }

    fn hold(self: &Arc<Self>) -> Option<Starting> {
        let mut users = self.users();
        if users.closing || users.stale || self.session.is_closed() {
            return None;
        }
        users.starting += 1;
        Some(Starting(Arc::clone(self)))
    }

    pub fn mark_stale(&self) {
        self.users().stale = true;
    }

    fn leave(&self, change: impl FnOnce(&mut Users)) {
        let close = {
            let mut users = self.users();
            change(&mut users);
            let close = users.unused() && !users.closing;
            users.closing |= close;
            close
        };
        if close {
            let session = self.session.clone();
            tauri::async_runtime::spawn(async move { session.disconnect().await });
        }
    }

    fn forward_port(&self, id: &str) -> Option<u16> {
        self.users()
            .forwards
            .get(id)
            .filter(|f| f.handle.is_running())
            .map(|f| f.handle.port())
    }

    /// Keeps the forward unless its rule went while it started: a delete removes the rule, then
    /// stops the forward under the same lock, so it either finds the forward or the forward finds
    /// no rule. It takes the rule's name as it is now, which a rename while it started changed.
    fn add_forward(
        &self,
        state: &AppState,
        id: &str,
        mut running: RunningForward,
    ) -> AppResult<()> {
        let mut users = self.users();
        match saved_forward(state, &self.host_id, id) {
            Ok(rule) => running.name = rule.name,
            Err(e) => {
                running.handle.stop();
                return Err(e);
            }
        }
        users.failed.remove(id);
        if let Some(old) = users.forwards.insert(id.to_owned(), running) {
            old.handle.stop();
        }
        Ok(())
    }

    fn add_failure(&self, id: &str, error: AppError) {
        self.users().failed.insert(id.to_owned(), error);
    }

    fn forward_failure(&self, id: &str) -> Option<AppError> {
        self.users().failed.get(id).cloned()
    }

    fn stop_forward(&self, id: &str) -> bool {
        let mut found = false;
        self.leave(|users| {
            if let Some(running) = users.forwards.remove(id) {
                running.handle.stop();
                found = true;
            }
            found |= users.failed.remove(id).is_some();
        });
        found
    }

    fn rename_forward(&self, id: &str, name: String) -> bool {
        match self.users().forwards.get_mut(id) {
            Some(running) if running.name != name => {
                running.name = name;
                true
            }
            _ => false,
        }
    }

    fn stop_forwards(&self) -> usize {
        let mut count = 0;
        self.leave(|users| {
            count = users.forwards.len();
            for (_, running) in users.forwards.drain() {
                running.handle.stop();
            }
            users.failed.clear();
        });
        count
    }

    pub async fn close(&self) {
        self.stop_forwards();
        self.session.disconnect().await;
    }
}

#[derive(Default)]
pub struct Connections {
    list: Mutex<Vec<Arc<Connection>>>,
    /// One sign-in at a time per host, so that tabs and forwards that start together share one
    /// connection, and one forward start at a time.
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The list's version, held while the list is read and sent, so that a version names one list.
    version: Mutex<u64>,
}

impl Connections {
    fn gate(&self, host_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(
            self.gates
                .lock_unpoisoned()
                .entry(host_id.to_owned())
                .or_default(),
        )
    }

    /// Copied out, so that the list's lock is never held while another is taken.
    fn all(&self) -> Vec<Arc<Connection>> {
        self.list.lock_unpoisoned().clone()
    }

    fn of_host(&self, host_id: &str, config: Option<&str>) -> Vec<Arc<Connection>> {
        self.all()
            .into_iter()
            .filter(|c| {
                c.host_id == host_id
                    && config.is_none_or(|v| *c.config.lock_unpoisoned() == v)
                    && c.open()
            })
            .collect()
    }

    /// As the vault locks, with the connections kept open behind the lock screen, notes which are
    /// made the way their host connects then.
    pub fn note_current(&self, vault: &Vault) {
        for conn in self.all() {
            let current = vault
                .get(&conn.host_id)
                .and_then(Item::as_host)
                .is_some_and(|h| {
                    crate::host_chain::config_version(vault, h) == *conn.config.lock_unpoisoned()
                });
            conn.current_at_lock.store(current, Ordering::Relaxed);
        }
    }

    /// After the unlock: a version's hashes start over at the lock, so each connection noted then
    /// takes its host's version made now, and tabs and forwards join it again. Nothing changes a
    /// host while the vault is locked.
    pub fn restamp(&self, vault: &Vault) {
        for conn in self.all() {
            if !conn.current_at_lock.swap(false, Ordering::Relaxed) {
                continue;
            }
            if let Some(host) = vault.get(&conn.host_id).and_then(Item::as_host) {
                *conn.config.lock_unpoisoned() = crate::host_chain::config_version(vault, host);
            }
        }
    }

    /// The dashboard and the `hatoba` command read over it. The newest, when there are several.
    pub fn session_for(&self, host_id: &str, config: &str) -> Option<SshSession> {
        self.of_host(host_id, Some(config))
            .pop()
            .map(|c| c.session.clone())
    }

    fn remove(&self, conn: &Arc<Connection>) -> bool {
        let mut list = self.list.lock_unpoisoned();
        let before = list.len();
        list.retain(|c| !Arc::ptr_eq(c, conn));
        list.len() < before
    }

    /// Takes every connection out, for the lock to close once the tabs on them closed.
    pub fn take_all(&self) -> Vec<Arc<Connection>> {
        std::mem::take(&mut *self.list.lock_unpoisoned())
    }
}

fn saved_forward(state: &AppState, host_id: &str, forward_id: &str) -> AppResult<PortForward> {
    state.with_unlocked(|v| {
        v.get(forward_id)
            .and_then(Item::as_forward)
            .filter(|f| f.host_id == host_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("forward"))
    })
}

fn config_of(state: &AppState, host_id: &str) -> AppResult<String> {
    state.with_unlocked(|v| {
        let host = v
            .get(host_id)
            .and_then(Item::as_host)
            .ok_or_else(|| AppError::not_found("host"))?;
        Ok(crate::host_chain::config_version(v, host))
    })
}

/// Device-local, never synced.
pub fn record_connected(state: &AppState, host_id: &str, session: &SshSession) {
    let os = session.server_os().map(hatoba_ssh::ServerOs::as_str);
    if let Err(e) = state.with_unlocked(|v| {
        v.set_last_connected(host_id, now_ms())?;
        Ok(v.set_host_os(host_id, os)?)
    }) {
        tracing::debug!(
            "last-connected time and server OS not recorded: {}",
            e.detail
        );
    }
}

/// `session_id` is the tab's, which answers the questions signing in asks.
pub async fn join_tab(
    app: &AppHandle,
    host_id: &str,
    overrides: &Overrides,
    session_id: &str,
) -> AppResult<(Tab, bool)> {
    let state = state(app);
    let gate = state.connections.gate(host_id);
    let _held = gate.lock().await;
    // Read behind the gate: the host may have changed while a sign-in held it.
    let config = config_of(&state, host_id)?;
    if let Some(tab) = state
        .connections
        .of_host(host_id, Some(&config))
        .iter()
        .find_map(Connection::join_tab)
    {
        return Ok((tab, true));
    }
    let starting = open(app, &state, host_id, overrides, Some(session_id)).await?;
    let tab = starting.0.join_tab().ok_or_else(|| {
        AppError::ssh(
            SshErrorKind::Disconnected,
            "the connection closed as it opened",
        )
    })?;
    Ok((tab, false))
}

/// A forward already running returns its port.
pub async fn start(
    app: &AppHandle,
    host_id: &str,
    forward_id: &str,
    overrides: &Overrides,
) -> AppResult<u16> {
    let state = state(app);
    let gate = state.connections.gate(host_id);
    let _held = gate.lock().await;
    saved_forward(&state, host_id, forward_id)?;
    if let Some(port) = running_port(&state, host_id, forward_id) {
        return Ok(port);
    }
    let config = config_of(&state, host_id)?;
    if let Some(starting) = state
        .connections
        .of_host(host_id, Some(&config))
        .iter()
        .find_map(Connection::hold)
    {
        let conn = Arc::clone(&starting.0);
        // In a task of its own: a server that takes the request late listens until it is told to
        // stop, which the task does once it is answered.
        let mut opening = tauri::async_runtime::spawn({
            let (app, conn, id) = (app.clone(), Arc::clone(&conn), forward_id.to_owned());
            async move { open_forward(&crate::state::state(&app), &conn, &id).await }
        });
        match tokio::time::timeout(JOIN_TIMEOUT, &mut opening).await {
            // One that closed meanwhile, or stopped answering, makes way for another.
            Ok(started) => {
                let started = started.unwrap_or_else(|e| Err(AppError::internal(e.to_string())));
                if started.is_ok() || !conn.session.is_closed() {
                    drop(starting);
                    changed(app);
                    return started;
                }
            }
            Err(_) => {
                conn.mark_stale();
                let (app, id) = (app.clone(), forward_id.to_owned());
                tauri::async_runtime::spawn(async move {
                    let _ = opening.await;
                    // The start went on elsewhere: the forward or failure it left here goes.
                    if conn.stop_forward(&id) {
                        changed(&app);
                    }
                    drop(starting);
                });
            }
        }
    }
    let starting = open(app, &state, host_id, overrides, None).await?;
    record_connected(&state, host_id, &starting.0.session);
    let conn = &starting.0;
    // The host's auto-start forwards started with a connection opened for this one. If `start_auto`
    // already tried this rule and recorded a failure or timeout, return it rather than sending a
    // competing request (e.g. a second fixed-port remote listen while the first is still pending).
    let started = match conn.forward_port(forward_id) {
        Some(port) => Ok(port),
        None => match conn.forward_failure(forward_id) {
            Some(err) => Err(err),
            None => open_forward(&state, conn, forward_id).await,
        },
    };
    drop(starting);
    changed(app);
    started
}

async fn open_forward(state: &AppState, conn: &Connection, forward_id: &str) -> AppResult<u16> {
    // Read again: signing in may have waited on the user while the rule changed or went.
    let opened = async {
        let f = saved_forward(state, &conn.host_id, forward_id)?;
        let running = open_kind(&conn.session, &f).await?;
        let port = running.handle.port();
        conn.add_forward(state, forward_id, running)?;
        Ok::<_, AppError>(port)
    }
    .await;
    if let Err(e) = &opened
        && e.code != ErrorCode::NotFound
    {
        conn.add_failure(forward_id, e.clone());
    }
    opened
}

async fn open_kind(session: &SshSession, f: &PortForward) -> AppResult<RunningForward> {
    let bind_address = f.bind_address.clone();
    let dest_host = f.dest_host.clone().unwrap_or_default();
    let dest_port = f.dest_port.unwrap_or_default();
    let dest = host_port(&dest_host, dest_port);
    let (handle, address, dest) = match f.kind {
        ForwardKind::Local => {
            let spec = LocalForward {
                bind_address,
                bind_port: f.bind_port,
                dest_host,
                dest_port,
            };
            let handle = session.local_forward(spec).await?;
            let address = handle.local_addr().map(reachable).unwrap_or_default();
            (handle, address, dest)
        }
        ForwardKind::Remote => {
            let spec = RemoteForward {
                bind_address,
                bind_port: f.bind_port,
                dest_host,
                dest_port,
            };
            let handle = session.remote_forward(spec).await?;
            let address = host_port(&f.bind_address, handle.port());
            (handle, address, dest)
        }
        ForwardKind::Dynamic => {
            let spec = DynamicForward {
                bind_address,
                bind_port: f.bind_port,
            };
            let handle = session.dynamic_forward(spec).await?;
            let address = handle.local_addr().map(reachable).unwrap_or_default();
            (handle, address, String::new())
        }
    };
    Ok(RunningForward {
        handle,
        name: f.name.clone(),
        kind: f.kind.into(),
        address,
        dest,
    })
}

/// Caps in-flight auto-start forwards per newly opened connection.
const AUTO_START_CONCURRENCY: usize = 16;

fn pending_auto_forwards(state: &AppState, host_id: &str) -> Vec<String> {
    let auto: Vec<String> = state
        .with_unlocked(|v| {
            Ok(v.forwards()
                .into_iter()
                .filter(|(_, f)| f.host_id == host_id && f.auto_start)
                .map(|(id, _)| id)
                .collect())
        })
        .unwrap_or_default();
    let conns = state.connections.of_host(host_id, None);
    auto.into_iter()
        .filter(|id| !conns.iter().any(|c| c.forward_port(id).is_some()))
        .collect()
}

async fn run_bounded<F, Fut>(ids: Vec<String>, limit: usize, start: F)
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    stream::iter(ids).for_each_concurrent(limit, start).await;
}

/// Starts the host's auto-start forwards concurrently before the shell opens, while still behind
/// the host's gate so a manual start cannot race them. One already running on another of the
/// host's connections stays there.
async fn start_auto(state: &AppState, conn: &Connection) {
    let pending = pending_auto_forwards(state, &conn.host_id);
    run_bounded(pending, AUTO_START_CONCURRENCY, |id| async move {
        let f = match saved_forward(state, &conn.host_id, &id) {
            Ok(f) => f,
            Err(e) => {
                if e.code != ErrorCode::NotFound {
                    tracing::warn!(forward_id = %id, "auto-start forward failed: {}", e.detail);
                    conn.add_failure(&id, e);
                }
                return;
            }
        };
        let session = conn.session.clone();
        let mut opening = tauri::async_runtime::spawn(async move { open_kind(&session, &f).await });
        match tokio::time::timeout(JOIN_TIMEOUT, &mut opening).await {
            Ok(Ok(Ok(running))) => {
                if let Err(e) = conn.add_forward(state, &id, running)
                    && e.code != ErrorCode::NotFound
                {
                    tracing::warn!(forward_id = %id, "auto-start forward failed: {}", e.detail);
                    conn.add_failure(&id, e);
                }
            }
            Ok(Ok(Err(e))) => {
                tracing::warn!(forward_id = %id, "auto-start forward failed: {}", e.detail);
                conn.add_failure(&id, e);
            }
            Ok(Err(e)) => {
                tracing::warn!(forward_id = %id, "auto-start forward failed: {e}");
                conn.add_failure(&id, AppError::internal(e.to_string()));
            }
            Err(_) => {
                tracing::warn!(forward_id = %id, "auto-start forward timed out");
                conn.add_failure(
                    &id,
                    AppError::ssh(
                        SshErrorKind::Timeout,
                        "timed out waiting for the server to start the port forward",
                    ),
                );
                // Stop a forward whose server reply arrives after we gave up waiting.
                tauri::async_runtime::spawn(async move {
                    if let Ok(Ok(running)) = opening.await {
                        running.handle.stop();
                    }
                });
            }
        }
    })
    .await;
}

pub fn stop(app: &AppHandle, host_id: &str, forward_id: &str) {
    let state = state(app);
    let mut found = false;
    for conn in state.connections.of_host(host_id, None) {
        found |= conn.stop_forward(forward_id);
    }
    if found {
        changed(app);
    }
}

pub fn rules_changed(app: &AppHandle) {
    let state = state(app);
    let running: Vec<(Arc<Connection>, String)> = state
        .connections
        .all()
        .into_iter()
        .flat_map(|conn| {
            let users = conn.users();
            let ids: Vec<String> = users
                .forwards
                .keys()
                .chain(users.failed.keys())
                .cloned()
                .collect();
            drop(users);
            ids.into_iter().map(move |id| (Arc::clone(&conn), id))
        })
        .collect();
    // Read with no connection's lock held, which a start takes before the vault's. Each rule's
    // name, or `None` when it or its host is gone.
    let Ok(rules) = state.with_unlocked(|v| {
        Ok(running
            .into_iter()
            .map(|(conn, id)| {
                let name = v
                    .get(&id)
                    .and_then(Item::as_forward)
                    .filter(|f| f.host_id == conn.host_id)
                    .filter(|_| v.get(&conn.host_id).and_then(Item::as_host).is_some())
                    .map(|f| f.name.clone());
                (conn, id, name)
            })
            .collect::<Vec<_>>())
    }) else {
        return;
    };
    let mut found = false;
    for (conn, id, name) in rules {
        found |= match name {
            Some(name) => conn.rename_forward(&id, name),
            None => conn.stop_forward(&id),
        };
    }
    if found {
        changed(app);
    }
}

/// Stops the forwards of deleted hosts, with one update of the connection list for them all.
pub fn forget_hosts(app: &AppHandle, host_ids: &[String]) {
    let state = state(app);
    for host_id in host_ids {
        for conn in state.connections.of_host(host_id, None) {
            conn.stop_forwards();
        }
    }
    changed(app);
}

fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Where this computer reaches a forward listening on `addr`: `localhost` for the address it
/// names or a wildcard one, else that address, as one on `127.0.1.1` takes nothing on `127.0.0.1`.
fn reachable(addr: SocketAddr) -> String {
    let ip = addr.ip().to_canonical();
    if ip == Ipv4Addr::LOCALHOST || ip == Ipv6Addr::LOCALHOST || ip.is_unspecified() {
        format!("localhost:{}", addr.port())
    } else {
        addr.to_string()
    }
}

fn running_port(state: &AppState, host_id: &str, forward_id: &str) -> Option<u16> {
    state
        .connections
        .of_host(host_id, None)
        .iter()
        .find_map(|c| c.forward_port(forward_id))
}

pub fn list(state: &AppState) -> ConnectionsEvent {
    let version = state.connections.version.lock_unpoisoned();
    snapshot(state, *version)
}

fn snapshot(state: &AppState, version: u64) -> ConnectionsEvent {
    let mut connections: Vec<HostConnectionView> = Vec::new();
    for conn in state.connections.all().iter().filter(|c| c.open()) {
        let at = match connections.iter().position(|v| v.host_id == conn.host_id) {
            Some(at) => at,
            None => {
                connections.push(HostConnectionView {
                    host_id: conn.host_id.clone(),
                    host_name: conn.host_name.clone(),
                    forwards: Vec::new(),
                    failed: Vec::new(),
                });
                connections.len() - 1
            }
        };
        let view = &mut connections[at];
        let users = conn.users();
        view.forwards.extend(
            users
                .forwards
                .iter()
                .filter(|(_, f)| f.handle.is_running())
                .map(|(forward_id, f)| RunningForwardView {
                    forward_id: forward_id.clone(),
                    name: f.name.clone(),
                    kind: f.kind,
                    port: f.handle.port(),
                    address: f.address.clone(),
                    dest: f.dest.clone(),
                }),
        );
        view.failed.extend(
            users
                .failed
                .iter()
                .map(|(forward_id, error)| FailedForwardView {
                    forward_id: forward_id.clone(),
                    error: error.clone(),
                }),
        );
    }
    for view in &mut connections {
        view.forwards.sort_by_key(|f| f.port);
    }
    ConnectionsEvent {
        version,
        connections,
    }
}

/// In the order the changes happened.
pub fn changed(app: &AppHandle) {
    let state = state(app);
    let mut version = state.connections.version.lock_unpoisoned();
    *version += 1;
    let event = snapshot(&state, *version);
    crate::tray::set_forwards(app, event.version, &event.connections);
    let _ = event.emit(app);
}

enum Via {
    Dashboard(SshSession),
    Connect(Box<ConnectConfig>),
}

/// Called behind the host's gate.
async fn open(
    app: &AppHandle,
    state: &AppState,
    host_id: &str,
    overrides: &Overrides,
    session_id: Option<&str>,
) -> AppResult<Starting> {
    let (via, config, name) = state.with_unlocked(|v| {
        let host = v
            .get(host_id)
            .and_then(Item::as_host)
            .cloned()
            .ok_or_else(|| AppError::not_found("host"))?;
        let config = crate::host_chain::config_version(v, &host);
        let via = match state.dashboard.take_connection(host_id, &config) {
            Some(session) => Via::Dashboard(session),
            None => Via::Connect(Box::new(build_config(
                v,
                &host,
                Some(host_id),
                Some(overrides),
            )?)),
        };
        Ok((via, config, host.name.clone()))
    })?;
    let session = match via {
        Via::Dashboard(session) => session,
        Via::Connect(cfg) => connect_with(app, *cfg, session_id.map(str::to_owned)).await?,
    };
    let conn = Arc::new(Connection {
        session,
        host_id: host_id.to_owned(),
        config: Mutex::new(config),
        current_at_lock: AtomicBool::new(false),
        host_name: name,
        users: Mutex::new(Users {
            starting: 1,
            ..Users::default()
        }),
    });
    let starting = Starting(Arc::clone(&conn));
    state
        .connections
        .list
        .lock_unpoisoned()
        .push(Arc::clone(&conn));
    state.dashboard.wake(host_id);
    watch(app.clone(), Arc::clone(&conn));
    start_auto(state, &conn).await;
    changed(app);
    Ok(starting)
}

/// One that ends while still registered ended on its own or closed with nothing left on it; the
/// lock and quitting take it out first.
fn watch(app: AppHandle, conn: Arc<Connection>) {
    tauri::async_runtime::spawn(async move {
        let err = conn.session.closed().await;
        let state = state(&app);
        let removed = state.connections.remove(&conn);
        if removed && conn.stop_forwards() > 0 {
            let error = AppError::from(err);
            tracing::info!(kind = ?error.ssh_kind, "connection with port forwards lost");
            let _ = ForwardsLostEvent {
                host_id: conn.host_id.clone(),
                host_name: conn.host_name.clone(),
                error,
            }
            .emit(&app);
        }
        changed(&app);
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use hatoba_core::crypto::KdfParams;
    use tokio::sync::{Barrier, watch};

    use super::*;

    #[test]
    fn a_forward_is_reached_where_it_listens() {
        let at = |s: &str| reachable(s.parse().unwrap());
        assert_eq!(at("127.0.0.1:5433"), "localhost:5433");
        assert_eq!(at("0.0.0.0:5433"), "localhost:5433");
        assert_eq!(at("[::1]:5433"), "localhost:5433");
        assert_eq!(at("[::]:5433"), "localhost:5433");
        assert_eq!(at("127.0.1.1:5433"), "127.0.1.1:5433");
        assert_eq!(at("192.168.1.10:5433"), "192.168.1.10:5433");
        assert_eq!(at("[fd00::5]:5433"), "[fd00::5]:5433");
    }

    #[tokio::test]
    async fn auto_start_forwards_run_concurrently() {
        let ids: Vec<String> = (0..4).map(|i| format!("fwd-{i}")).collect();
        let barrier = Arc::new(Barrier::new(ids.len()));
        let finished = Arc::new(Mutex::new(Vec::new()));

        // A sequential loop would deadlock on the 4-party barrier.
        tokio::time::timeout(
            Duration::from_secs(2),
            run_bounded(ids.clone(), AUTO_START_CONCURRENCY, |id| {
                let barrier = Arc::clone(&barrier);
                let finished = Arc::clone(&finished);
                async move {
                    barrier.wait().await;
                    finished.lock_unpoisoned().push(id);
                }
            }),
        )
        .await
        .expect("all auto-start forwards must make progress concurrently");

        let mut got = finished.lock_unpoisoned().clone();
        got.sort();
        assert_eq!(got, ids);
    }

    #[tokio::test]
    async fn auto_start_respects_concurrency_limit_and_waits_for_all() {
        let ids: Vec<String> = (0..6).map(|i| format!("fwd-{i}")).collect();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let first_pair = Arc::new(Barrier::new(2));
        let done = Arc::new(AtomicUsize::new(0));

        run_bounded(ids.clone(), 2, |id| {
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            let first_pair = Arc::clone(&first_pair);
            let done = Arc::clone(&done);
            async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                if id == "fwd-0" || id == "fwd-1" {
                    first_pair.wait().await;
                } else {
                    tokio::task::yield_now().await;
                }
                active.fetch_sub(1, Ordering::SeqCst);
                done.fetch_add(1, Ordering::SeqCst);
            }
        })
        .await;

        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert_eq!(done.load(Ordering::SeqCst), ids.len());
    }

    #[tokio::test]
    async fn host_gate_holds_manual_start_until_auto_forwards_finish() {
        let connections = Arc::new(Connections::default());
        let gate = connections.gate("host-1");
        let held = gate.lock().await;

        let all_started = Arc::new(Barrier::new(4));
        let (release_tx, release_rx) = watch::channel(false);
        let auto_done = Arc::new(AtomicBool::new(false));
        let manual_entered_before_done = Arc::new(AtomicBool::new(false));

        let connections_manual = Arc::clone(&connections);
        let auto_done_manual = Arc::clone(&auto_done);
        let raced = Arc::clone(&manual_entered_before_done);
        let manual = tokio::spawn(async move {
            let gate = connections_manual.gate("host-1");
            let _held = gate.lock().await;
            if !auto_done_manual.load(Ordering::SeqCst) {
                raced.store(true, Ordering::SeqCst);
            }
        });

        let ids: Vec<String> = (0..3).map(|i| format!("auto-{i}")).collect();
        let releaser_barrier = Arc::clone(&all_started);
        let releaser = tokio::spawn(async move {
            releaser_barrier.wait().await;
            let _ = release_tx.send(true);
        });

        run_bounded(ids, AUTO_START_CONCURRENCY, |_id| {
            let barrier = Arc::clone(&all_started);
            let mut release_rx = release_rx.clone();
            async move {
                barrier.wait().await;
                let _ = release_rx.wait_for(|&go| go).await;
            }
        })
        .await;
        auto_done.store(true, Ordering::SeqCst);
        drop(held);

        releaser.await.unwrap();
        manual.await.unwrap();
        assert!(
            !manual_entered_before_done.load(Ordering::SeqCst),
            "manual start must wait for the host gate until auto-start forwards finish"
        );
    }

    #[test]
    fn pending_auto_forwards_filters_by_host_and_auto_start() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("correct horse battery staple", KdfParams::for_tests())
            .unwrap();
        let rule = |host_id: &str, name: &str, auto_start: bool| PortForward {
            host_id: host_id.to_owned(),
            name: name.to_owned(),
            kind: ForwardKind::Local,
            bind_address: "127.0.0.1".to_owned(),
            bind_port: 0,
            dest_host: Some("127.0.0.1".to_owned()),
            dest_port: Some(80),
            auto_start,
            updated_at: 0,
        };
        let a1 = vault
            .put(None, Item::Forward(rule("host-1", "a1", true)))
            .unwrap();
        let a2 = vault
            .put(None, Item::Forward(rule("host-1", "a2", true)))
            .unwrap();
        let _manual = vault
            .put(None, Item::Forward(rule("host-1", "m1", false)))
            .unwrap();
        let _other = vault
            .put(None, Item::Forward(rule("host-2", "o1", true)))
            .unwrap();

        let state = AppState::new(vault, false);
        let mut got = pending_auto_forwards(&state, "host-1");
        got.sort();
        let mut want = vec![a1, a2];
        want.sort();
        assert_eq!(got, want);

        state.vault().lock();
        assert!(pending_auto_forwards(&state, "host-1").is_empty());
    }
}
