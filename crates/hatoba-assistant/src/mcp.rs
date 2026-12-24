//! The device state is stored in the vault's device-local meta, readable while locked. A
//! server with no entry is enabled iff it uses `http`, so a `stdio` server that arrives
//! from another device stays off until the user turns it on here. What this device chose
//! for a server while it used `http` does not hold once another device makes it a `stdio`
//! server; a changed command line of a `stdio` server keeps the choice.
//!
//! A conversation keeps the offer of its latest request, or of its latest `search_tools`
//! call, so a call maps back to the server and tool that request or search named.
//!
//! Locks: the vault mutex comes before the manager's own locks, never after; the servers
//! map before a server's state, and one server's state at a time. Status events read the
//! device state from the vault, so they are sent only without the vault guard.
//!
//! Logs carry server ids, states, counts and error kinds; never environment or header
//! values, tool arguments or results, a server's own messages, or its stderr.

mod device;
mod offer;
#[cfg(test)]
pub(crate) mod tests;

pub use device::{
    DeviceServer, DeviceState, config_view, core_transport, error_kind, find_server, proxy_info,
    server_exists, server_gone, set_always_allow, set_enabled, tool_info, transport_config,
    transport_view, with_default_path,
};
#[cfg(test)]
use offer::MAX_FETCH_BYTES;
use offer::{
    FETCH_TIMEOUT, ServerTools, Wanted, fits_message, list_extras, prompt_view, resource_view,
};
pub use offer::{Offer, OfferedTool, tool_view};
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use futures::future::join_all;
use hatoba_ai::entry::ToolStatus;
use hatoba_ai::mcp::{
    McpConnection, McpError, McpPrompt, McpResource, McpTransportConfig, StderrTail,
};
use hatoba_core::Vault;
use hatoba_core::model::Item;
use hatoba_core::sync::SharedVault;
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use crate::dto::{AiTurnContext, McpServerState, McpServerStatus};
use crate::http::Http;

/// Long enough for `npx -y` to download a package the first time.
const START_TIMEOUT: Duration = Duration::from_secs(60);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long stopping every server waits for the starts in flight to end (their children are
/// killed as soon as they see the stop).
const START_STOP_WAIT: Duration = Duration::from_secs(5);

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The current runtime when there is one (commands, turns, tests), the app's otherwise
/// ([`crate::runtime`]).
fn spawn(task: impl Future<Output = ()> + Send + 'static) {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn(task);
        }
        Err(_) => {
            crate::runtime::spawn(task);
        }
    }
}

/// Waits for a server's session to end and fails the server then, unless it was stopped or
/// restarted. The manager owns the connection, so a strong reference here would keep both alive.
async fn fail_once_closed(
    manager: Weak<Inner>,
    vault: SharedVault,
    id: String,
    generation: u64,
    closed: impl Future<Output = ()>,
) {
    closed.await;
    let Some(manager) = manager.upgrade().map(McpManager) else {
        return;
    };
    let Some(server) = manager.existing(&id) else {
        return;
    };
    let (current, phase) = {
        let s = guard(&server.state);
        (s.generation == generation, s.phase)
    };
    match phase {
        McpServerState::Running if current => manager.lost(&vault, &id, generation),
        // A call found it first, maybe before the last lines of stderr were read.
        McpServerState::Failed if current => manager.emit(&vault, &id),
        _ => {}
    }
}

pub trait McpEvents: Send + Sync + 'static {
    fn status(&self, status: McpServerStatus);
}

enum Unavailable {
    Stopped,
    Failed(String),
    Cancelled,
}

/// A start in flight, so that a stop can abort it: the start's task drops the connect, which
/// kills a stdio server's process tree (an `npx` download, say) instead of letting it run on
/// for up to [`START_TIMEOUT`] behind the lock screen, or past the app's exit.
struct Start {
    cancel: CancellationToken,
    /// Cancelled when the start's task has ended, its child killed (a drop guard in the task).
    ended: CancellationToken,
}

struct Begun {
    generation: u64,
    stderr: StderrTail,
    old: Option<McpConnection>,
    cancel: CancellationToken,
    ended: CancellationToken,
}

struct Halted {
    conn: Option<McpConnection>,
    start_ended: Option<CancellationToken>,
}

/// Never the same twice, also across the servers map being emptied: what a session that a lock
/// stopped still reports does not reach the server started after the unlock.
fn next_generation() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

struct ServerState {
    /// A new one for every start and stop, so that a start that was overtaken drops its result.
    generation: u64,
    phase: McpServerState,
    name: String,
    config: Option<McpTransportConfig>,
    conn: Option<McpConnection>,
    start: Option<Start>,
    /// May quote the server, so never logged.
    error: Option<String>,
    /// Kept in memory only.
    stderr: StderrTail,
    tools: ServerTools,
    prompts: Vec<McpPrompt>,
    resources: Vec<McpResource>,
    listing: bool,
}

impl Default for ServerState {
    fn default() -> Self {
        Self {
            generation: 0,
            phase: McpServerState::Stopped,
            name: String::new(),
            config: None,
            conn: None,
            start: None,
            error: None,
            stderr: StderrTail::new(),
            tools: ServerTools::default(),
            prompts: Vec::new(),
            resources: Vec::new(),
            listing: false,
        }
    }
}

impl ServerState {
    fn begin(&mut self, name: &str, config: &McpTransportConfig) -> Begun {
        self.generation = next_generation();
        self.phase = McpServerState::Starting;
        name.clone_into(&mut self.name);
        self.config = Some(config.clone());
        self.error = None;
        self.clear_lists();
        self.stderr = StderrTail::new();
        if let Some(previous) = self.start.take() {
            previous.cancel.cancel();
        }
        let start = Start {
            cancel: CancellationToken::new(),
            ended: CancellationToken::new(),
        };
        let begun = Begun {
            generation: self.generation,
            stderr: self.stderr.clone(),
            old: self.conn.take(),
            cancel: start.cancel.clone(),
            ended: start.ended.clone(),
        };
        self.start = Some(start);
        begun
    }

    fn halt(&mut self) -> Halted {
        self.generation = next_generation();
        self.phase = McpServerState::Stopped;
        self.config = None;
        self.error = None;
        self.clear_lists();
        self.stderr = StderrTail::new();
        let start_ended = self.start.take().map(|start| {
            start.cancel.cancel();
            start.ended
        });
        Halted {
            conn: self.conn.take(),
            start_ended,
        }
    }

    /// The connection closed by itself (the child exited, the transport broke): `failed`, with
    /// the stderr tail kept. Returns the dead connection, to drop outside the lock.
    fn closed(&mut self) -> Option<McpConnection> {
        self.phase = McpServerState::Failed;
        self.error = Some(McpError::Closed.to_string());
        self.clear_lists();
        self.conn.take()
    }

    fn clear_lists(&mut self) {
        self.tools.clear();
        self.prompts.clear();
        self.resources.clear();
        self.listing = false;
    }
}

struct Server {
    state: Mutex<ServerState>,
    settled: tokio::sync::Notify,
}

impl Server {
    fn halt(&self) -> Halted {
        let halted = guard(&self.state).halt();
        self.settled.notify_waiters();
        halted
    }
}

/// The default `PATH` for `stdio` servers: the login shell's on macOS, `None` where the inherited
/// one is right. It may block the first time.
pub type DefaultPath = fn() -> Option<&'static std::ffi::OsStr>;

#[derive(Clone, Default)]
pub struct McpManager(Arc<Inner>);

#[derive(Default)]
struct Inner {
    http: Http,
    events: OnceLock<Arc<dyn McpEvents>>,
    default_path: OnceLock<DefaultPath>,
    servers: Mutex<HashMap<String, Arc<Server>>>,
    offers: Mutex<HashMap<String, Arc<Offer>>>,
}

impl McpManager {
    pub fn set_events(&self, events: Arc<dyn McpEvents>) {
        let _ = self.0.events.set(events);
    }

    /// Without it, `stdio` servers inherit the app's.
    pub fn set_default_path(&self, default_path: DefaultPath) {
        let _ = self.0.default_path.set(default_path);
    }

    fn default_path(&self) -> DefaultPath {
        self.0.default_path.get().copied().unwrap_or(|| None)
    }

    fn http(&self) -> reqwest::Client {
        self.0.http.client()
    }

    pub(crate) fn set_proxy(&self, proxy: Option<reqwest::Proxy>) {
        self.0.http.set_proxy(proxy);
    }

    fn server(&self, id: &str) -> Arc<Server> {
        Arc::clone(
            guard(&self.0.servers)
                .entry(id.to_owned())
                .or_insert_with(|| {
                    Arc::new(Server {
                        state: Mutex::new(ServerState::default()),
                        settled: tokio::sync::Notify::new(),
                    })
                }),
        )
    }

    fn existing(&self, id: &str) -> Option<Arc<Server>> {
        guard(&self.0.servers).get(id).cloned()
    }

    /// The tools of every running server, named as one request offering all of them would
    /// name them (servers sorted by name, then id).
    fn current_tools(&self) -> Arc<Offer> {
        let servers: Vec<(String, Arc<Server>)> = guard(&self.0.servers)
            .iter()
            .map(|(id, s)| (id.clone(), Arc::clone(s)))
            .collect();
        let mut running: Vec<(String, String, ServerTools)> = servers
            .into_iter()
            .filter_map(|(id, server)| {
                let s = guard(&server.state);
                (s.phase == McpServerState::Running).then(|| (id, s.name.clone(), s.tools.clone()))
            })
            .collect();
        running.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        Arc::new(Offer::new(&running))
    }

    /// Never logged: `error` and `stderr` may quote the server.
    pub fn status(&self, device: &DeviceState, server_id: &str) -> McpServerStatus {
        let current = self.current_tools();
        let Some(server) = self.existing(server_id) else {
            return McpServerStatus {
                server_id: server_id.to_owned(),
                state: McpServerState::Stopped,
                error: None,
                stderr: Vec::new(),
                tools: Vec::new(),
                prompts: Vec::new(),
                resources: Vec::new(),
            };
        };
        let s = guard(&server.state);
        let tools = current
            .tools
            .iter()
            .filter(|t| t.server_id == server_id)
            .map(|t| t.view(device))
            .collect();
        let running = s.phase == McpServerState::Running;
        let prompts = if running {
            s.prompts.iter().map(prompt_view).collect()
        } else {
            Vec::new()
        };
        let resources = if running {
            s.resources.iter().map(resource_view).collect()
        } else {
            Vec::new()
        };
        McpServerStatus {
            server_id: server_id.to_owned(),
            state: s.phase,
            error: s.error.clone(),
            stderr: s.stderr.lines(),
            tools,
            prompts,
            resources,
        }
    }

    /// Reads the device state, so never call it with the vault guard held.
    pub fn emit(&self, vault: &SharedVault, server_id: &str) {
        let Some(events) = self.0.events.get() else {
            return;
        };
        let device = DeviceState::load(&guard(vault));
        events.status(self.status(&device, server_id));
    }

    /// Those of every server enabled on this device and not switched off for the conversation,
    /// with or without a terminal tab. Starts the servers that are stopped and waits for them
    /// (until `cancel`), and relists a server's tools after `tools/list_changed`. A server that
    /// cannot start offers nothing; its status says why.
    pub async fn offer(
        &self,
        vault: &SharedVault,
        context: &AiTurnContext,
        cancel: &CancellationToken,
    ) -> Arc<Offer> {
        let Wanted { wanted, live, off } = {
            let v = guard(vault);
            if !v.is_unlocked() {
                return Arc::default();
            }
            Wanted::read(&v, &context.disabled_mcp_servers)
        };
        self.prune(vault, &live);
        self.stop_off(vault, &off);
        let lists = join_all(
            wanted
                .iter()
                .map(|(id, name, config)| self.ensure_running(vault, id, name, config, cancel)),
        )
        .await;
        let servers: Vec<(String, String, ServerTools)> = wanted
            .into_iter()
            .zip(lists)
            .filter_map(|((id, name, _), tools)| tools.map(|tools| (id, name, tools)))
            .collect();
        Arc::new(Offer::new(&servers))
    }

    /// Those [`Self::offer`] would offer, but only of the servers that run now with their
    /// configuration. Starts, restarts and relists nothing, since no tool runs from a side
    /// question; a server that is not running was left out of the conversation's latest request
    /// too, or stopped since. Reads the vault `v` it is called under.
    pub fn running_offer(&self, v: &Vault, context: &AiTurnContext) -> Arc<Offer> {
        if !v.is_unlocked() {
            return Arc::default();
        }
        let servers: Vec<(String, String, ServerTools)> =
            Wanted::read(v, &context.disabled_mcp_servers)
                .wanted
                .into_iter()
                .filter_map(|(id, name, config)| {
                    let server = self.existing(&id)?;
                    let s = guard(&server.state);
                    let running = s.phase == McpServerState::Running
                        && s.config.as_ref() == Some(&config)
                        && s.conn.as_ref().is_some_and(|conn| !conn.is_closed());
                    let tools = running.then(|| s.tools.clone());
                    tools.map(|tools| (id, name, tools))
                })
                .collect();
        Arc::new(Offer::new(&servers))
    }

    fn prune(&self, vault: &SharedVault, live: &[String]) {
        let gone: Vec<(String, Arc<Server>)> = {
            let mut servers = guard(&self.0.servers);
            let ids: Vec<String> = servers
                .keys()
                .filter(|id| !live.contains(id))
                .cloned()
                .collect();
            ids.into_iter()
                .filter_map(|id| servers.remove(&id).map(|s| (id, s)))
                .collect()
        };
        for (id, server) in gone {
            let conn = server.halt().conn;
            let (manager, vault) = (self.clone(), Arc::clone(vault));
            spawn(async move {
                if let Some(conn) = conn {
                    conn.shutdown().await;
                }
                tracing::info!(server_id = %id, "MCP server stopped: it was deleted");
                manager.emit(&vault, &id);
            });
        }
    }

    /// Stops the servers that run although they are off on this device: an `http` server that
    /// became a `stdio` server on another device (the switch already stops one turned off here).
    fn stop_off(&self, vault: &SharedVault, off: &[String]) {
        for id in off {
            let Some(server) = self.existing(id) else {
                continue;
            };
            let conn = {
                let mut s = guard(&server.state);
                if s.phase == McpServerState::Stopped {
                    continue;
                }
                s.halt().conn
            };
            server.settled.notify_waiters();
            let (manager, vault, id) = (self.clone(), Arc::clone(vault), id.clone());
            spawn(async move {
                if let Some(conn) = conn {
                    conn.shutdown().await;
                }
                tracing::info!(server_id = %id, "MCP server stopped: it is off on this device");
                manager.emit(&vault, &id);
            });
        }
    }

    async fn ensure_running(
        &self,
        vault: &SharedVault,
        id: &str,
        name: &str,
        config: &McpTransportConfig,
        cancel: &CancellationToken,
    ) -> Option<ServerTools> {
        enum Next {
            Ready(ServerTools),
            Wait,
            Relist(McpConnection, u64),
            Start(Begun),
            Dead(Option<McpConnection>),
        }
        let server = self.server(id);
        // Set once this call started a start or waited for one: a server that is stopped after
        // that was stopped on purpose, so it is not started again.
        let mut waited = false;
        loop {
            if cancel.is_cancelled() {
                return None;
            }
            let settled = server.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            let next = {
                let mut s = guard(&server.state);
                let changed = s.config.as_ref() != Some(config);
                // A rename synced from another device changes only the tool names.
                if s.name != name {
                    name.clone_into(&mut s.name);
                }
                match s.phase {
                    McpServerState::Running | McpServerState::Failed if changed && !waited => {
                        Next::Start(s.begin(name, config))
                    }
                    McpServerState::Running => match s.conn.clone() {
                        Some(conn) if conn.is_closed() => Next::Dead(s.closed()),
                        Some(conn) if conn.tools_changed() => Next::Relist(conn, s.generation),
                        Some(_) => Next::Ready(s.tools.clone()),
                        None => return None,
                    },
                    McpServerState::Starting => Next::Wait,
                    McpServerState::Failed => return None,
                    McpServerState::Stopped if waited => return None,
                    McpServerState::Stopped => Next::Start(s.begin(name, config)),
                }
            };
            match next {
                Next::Ready(tools) => return Some(tools),
                Next::Relist(conn, generation) => {
                    self.relist(vault, id, &server, &conn, generation).await;
                    let s = guard(&server.state);
                    return (s.phase == McpServerState::Running).then(|| s.tools.clone());
                }
                Next::Start(begun) => {
                    // `starting` goes out before the start can end.
                    self.emit(vault, id);
                    self.spawn_start(vault, id, &server, config.clone(), begun);
                }
                Next::Dead(conn) => {
                    drop(conn);
                    tracing::warn!(server_id = id, "MCP server connection closed");
                    self.emit(vault, id);
                    server.settled.notify_waiters();
                    return None;
                }
                Next::Wait => {}
            }
            waited = true;
            tokio::select! {
                biased;
                () = cancel.cancelled() => return None,
                () = &mut settled => {}
            }
        }
    }

    /// Starts a server in a task of its own, so a turn that stops waiting does not abort it.
    /// The outcome is recorded unless a stop or a newer start came first, or the vault locked
    /// meanwhile; a stop or a newer start aborts it: dropping the connect kills a stdio
    /// server's process tree.
    fn spawn_start(
        &self,
        vault: &SharedVault,
        id: &str,
        server: &Arc<Server>,
        config: McpTransportConfig,
        begun: Begun,
    ) {
        let (manager, vault, server, id) = (
            self.clone(),
            Arc::clone(vault),
            Arc::clone(server),
            id.to_owned(),
        );
        let Begun {
            generation,
            stderr,
            old,
            cancel,
            ended,
        } = begun;
        spawn(async move {
            let ended = ended.drop_guard();
            let start = async {
                if let Some(old) = old {
                    old.shutdown().await;
                }
                tracing::info!(server_id = %id, transport = config.kind_str(), "MCP server starting");
                let http = manager.http();
                // The login shell's PATH on macOS, resolved when the first stdio server starts.
                let path = if matches!(config, McpTransportConfig::Stdio { .. }) {
                    crate::runtime::spawn_blocking(manager.default_path())
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                };
                let config = with_default_path(config.clone(), path);
                match McpConnection::connect_with_stderr(&config, &http, START_TIMEOUT, stderr)
                    .await
                {
                    Ok(conn) => match conn.list_tools().await {
                        Ok(tools) => Ok((conn, ServerTools::new(tools))),
                        Err(e) => {
                            conn.shutdown().await;
                            Err(e)
                        }
                    },
                    Err(e) => Err(e),
                }
            };
            let started = tokio::select! {
                biased;
                () = cancel.cancelled() => Err(McpError::Cancelled),
                started = start => started,
            };
            drop(config);
            let closed = started.as_ref().ok().map(|(conn, _)| conn.ended());
            let unlocked = guard(&vault).is_unlocked();
            let (current, stale) = {
                let mut s = guard(&server.state);
                let current = s.generation == generation;
                if current {
                    s.start = None;
                }
                if !current {
                    (false, started.ok().map(|(conn, _)| conn))
                } else if !unlocked {
                    s.halt();
                    (true, started.ok().map(|(conn, _)| conn))
                } else {
                    match started {
                        Ok((conn, tools)) => {
                            tracing::info!(server_id = %id, tools = tools.len(), "MCP server running");
                            s.phase = McpServerState::Running;
                            s.conn = Some(conn);
                            s.tools = tools;
                        }
                        Err(e) => {
                            tracing::warn!(server_id = %id, kind = error_kind(&e), "MCP server failed to start");
                            s.phase = McpServerState::Failed;
                            s.error = Some(e.to_string());
                        }
                    }
                    (true, None)
                }
            };
            if let Some(conn) = stale {
                conn.shutdown().await;
            }
            // The status goes out before the waiters go on, so it precedes what they do next.
            if current {
                manager.emit(&vault, &id);
            }
            server.settled.notify_waiters();
            drop(ended);
            if let Some(closed) = closed {
                spawn(fail_once_closed(
                    Arc::downgrade(&manager.0),
                    Arc::clone(&vault),
                    id.clone(),
                    generation,
                    closed,
                ));
            }
            // The prompts and resources follow: the tools, which requests wait for, do not wait for
            // them.
            if current {
                manager.list_menus(&vault, &id).await;
            }
        });
    }

    /// A failed listing keeps the old list (the flag stays set, so the next request tries
    /// again); a closed session fails the server.
    async fn relist(
        &self,
        vault: &SharedVault,
        id: &str,
        server: &Server,
        conn: &McpConnection,
        generation: u64,
    ) {
        let result = conn.list_tools().await.map(ServerTools::new);
        let dead = {
            let mut s = guard(&server.state);
            if s.generation != generation {
                return;
            }
            match result {
                Ok(tools) => {
                    tracing::info!(server_id = id, tools = tools.len(), "MCP tools relisted");
                    s.tools = tools;
                    None
                }
                Err(McpError::Closed) => s.closed(),
                Err(e) => {
                    tracing::warn!(
                        server_id = id,
                        kind = error_kind(&e),
                        "MCP tool list refresh failed"
                    );
                    return;
                }
            }
        };
        drop(dead);
        self.emit(vault, id);
        server.settled.notify_waiters();
    }

    /// Starts the servers a conversation with `disabled` switched off would offer the tools of,
    /// as its next message would ([`Self::offer`]). Returns at once; `ai://mcp-status` brings
    /// what changes.
    pub fn warm(&self, vault: &SharedVault, disabled: Vec<String>) {
        let (manager, vault) = (self.clone(), Arc::clone(vault));
        spawn(async move {
            let Wanted { wanted, live, off } = {
                let v = guard(&vault);
                if !v.is_unlocked() {
                    return;
                }
                Wanted::read(&v, &disabled)
            };
            manager.prune(&vault, &live);
            manager.stop_off(&vault, &off);
            let cancel = CancellationToken::new();
            join_all(wanted.iter().map(|(id, name, config)| async {
                if manager
                    .ensure_running(&vault, id, name, config, &cancel)
                    .await
                    .is_some()
                {
                    manager.list_menus(&vault, id).await;
                }
            }))
            .await;
        });
    }

    /// The start and a menu opening that waited for it both call this, and whichever runs first
    /// lists them. One listing runs at a time per server, so an older list never replaces a
    /// newer one; a `list_changed` that arrives during a listing leaves its flag set for the
    /// next. A start or stop meanwhile drops what it listed. Sends the status when it stored a
    /// list.
    async fn list_menus(&self, vault: &SharedVault, id: &str) {
        let Some(server) = self.existing(id) else {
            return;
        };
        let (conn, generation) = {
            let mut s = guard(&server.state);
            let conn = match &s.conn {
                Some(conn) if s.phase == McpServerState::Running && !s.listing => conn.clone(),
                _ => return,
            };
            s.listing = true;
            (conn, s.generation)
        };
        let (prompts, resources) = (conn.prompts_changed(), conn.resources_changed());
        let (prompts, resources) = if prompts || resources {
            list_extras(id, &conn, prompts, resources).await
        } else {
            (None, None)
        };
        let stored = {
            let mut s = guard(&server.state);
            // A start or stop since has cleared the flag and the lists.
            if s.generation != generation {
                return;
            }
            s.listing = false;
            if s.phase != McpServerState::Running {
                return;
            }
            if conn.is_closed() {
                None
            } else {
                let stored = prompts.is_some() || resources.is_some();
                if let Some(prompts) = prompts {
                    s.prompts = prompts;
                }
                if let Some(resources) = resources {
                    s.resources = resources;
                }
                Some(stored)
            }
        };
        let Some(stored) = stored else {
            // The session ended during the listing: the server fails, as a call that finds it
            // closed fails it, rather than showing `running` until the next request.
            self.lost(vault, id, generation);
            return;
        };
        if stored {
            tracing::info!(server_id = id, "MCP prompts and resources listed");
            self.emit(vault, id);
        }
    }

    async fn fetch_connection(
        &self,
        vault: &SharedVault,
        server_id: &str,
    ) -> Result<(McpConnection, u64, String), String> {
        let name = {
            let v = guard(vault);
            if !v.is_unlocked() {
                return Err("the vault is locked".into());
            }
            let Some(server) = v.get(server_id).and_then(Item::as_mcp_server) else {
                return Err("the MCP server was deleted".into());
            };
            if !DeviceState::load(&v).enabled(server_id, &server.transport) {
                return Err(format!(
                    "the MCP server \"{}\" is off on this device",
                    server.name
                ));
            }
            server.name.clone()
        };
        let found = self
            .connection(vault, server_id, &CancellationToken::new())
            .await;
        // Deleted, turned off or locked while it started, as `call` checks right before a call.
        {
            let v = guard(vault);
            if !v.is_unlocked() {
                return Err("the vault is locked".into());
            }
            let enabled = v
                .get(server_id)
                .and_then(Item::as_mcp_server)
                .is_some_and(|server| DeviceState::load(&v).enabled(server_id, &server.transport));
            if !enabled {
                return Err(format!(
                    "the MCP server \"{name}\" was deleted or turned off"
                ));
            }
        }
        match found {
            Ok((conn, generation)) => Ok((conn, generation, name)),
            Err(Unavailable::Failed(error)) => Err(format!(
                "the MCP server \"{name}\" is not available: {error}"
            )),
            Err(Unavailable::Stopped | Unavailable::Cancelled) => {
                Err(format!("the MCP server \"{name}\" is not running"))
            }
        }
    }

    pub async fn get_prompt(
        &self,
        vault: &SharedVault,
        server_id: &str,
        prompt: &str,
        arguments: Map<String, Value>,
    ) -> Result<String, String> {
        let (conn, generation, name) = self.fetch_connection(vault, server_id).await?;
        let result = conn.get_prompt(prompt, arguments, FETCH_TIMEOUT).await;
        tracing::info!(server_id, ok = result.is_ok(), "MCP prompt fetched");
        result
            .map_err(|e| {
                if e == McpError::Closed {
                    self.lost(vault, server_id, generation);
                }
                format!("the MCP server \"{name}\" could not get the prompt: {e}")
            })
            .and_then(|text| fits_message(text, &name, "prompt"))
    }

    pub async fn read_resource(
        &self,
        vault: &SharedVault,
        server_id: &str,
        uri: &str,
    ) -> Result<String, String> {
        let (conn, generation, name) = self.fetch_connection(vault, server_id).await?;
        let result = conn.read_resource(uri, FETCH_TIMEOUT).await;
        tracing::info!(server_id, ok = result.is_ok(), "MCP resource read");
        result
            .map_err(|e| {
                if e == McpError::Closed {
                    self.lost(vault, server_id, generation);
                }
                format!("the MCP server \"{name}\" could not read the resource: {e}")
            })
            .and_then(|text| fits_message(text, &name, "resource"))
    }

    /// Keeps the offer a conversation's calls map back to: that of its latest request, or, once
    /// its MCP tools are deferred, that of its newest message or latest `search_tools` call,
    /// whose names the model was told.
    pub fn record_offer(&self, conversation_id: &str, offer: Arc<Offer>) {
        guard(&self.0.offers).insert(conversation_id.to_owned(), offer);
    }

    pub fn forget_offer(&self, conversation_id: &str) {
        guard(&self.0.offers).remove(conversation_id);
    }

    /// None after a start of the app or the lock until its next request, message or
    /// `search_tools` call.
    pub fn has_offer(&self, conversation_id: &str) -> bool {
        guard(&self.0.offers).contains_key(conversation_id)
    }

    /// From the offer recorded last ([`Self::record_offer`]), or, when this run of the app
    /// recorded none, from the running servers. The approval card (`mcp_tool_info`) and the
    /// call (`ai_tool_run`) both resolve names here, so they always name the same server: names
    /// are per offer, since cleaned server names can collide and the tools menu changes which
    /// servers a conversation's requests offer.
    pub fn offered(&self, conversation_id: &str, name: &str) -> Option<OfferedTool> {
        self.latest(conversation_id).find(name)
    }

    pub fn latest(&self, conversation_id: &str) -> Arc<Offer> {
        let offer = guard(&self.0.offers).get(conversation_id).cloned();
        offer.unwrap_or_else(|| self.current_tools())
    }

    /// Calls an offered tool and returns the result to store: `ok`, `error` (the tool failed,
    /// the server is not running or failed, named with its error, or its item was deleted), or
    /// `cancelled`.
    pub async fn call(
        &self,
        vault: &SharedVault,
        tool: &OfferedTool,
        arguments: Map<String, Value>,
        cancel: &CancellationToken,
    ) -> (ToolStatus, String) {
        let server_name = &tool.server_name;
        let (conn, generation) = match self.connection(vault, &tool.server_id, cancel).await {
            Ok(found) => found,
            Err(Unavailable::Cancelled) => return (ToolStatus::Cancelled, String::new()),
            Err(Unavailable::Stopped) => {
                return (
                    ToolStatus::Error,
                    format!(
                        "The MCP server \"{server_name}\" is not running, so the tool did not run."
                    ),
                );
            }
            Err(Unavailable::Failed(error)) => {
                return (
                    ToolStatus::Error,
                    format!(
                        "The MCP server \"{server_name}\" is not available, so the tool did not \
                         run: {error}"
                    ),
                );
            }
        };
        // Deleted on another device while the connection still runs (the next request stops
        // it): nothing runs, whatever the call was approved as. Checked after any wait for a
        // start, right before the call.
        {
            let v = guard(vault);
            if !v.is_unlocked() {
                return (ToolStatus::Cancelled, String::new());
            }
            if !server_exists(&v, &tool.server_id) {
                return (ToolStatus::Error, server_gone(server_name));
            }
        }
        let result = conn
            .call_tool(&tool.tool.name, arguments, cancel, CALL_TIMEOUT)
            .await;
        let outcome = match result {
            Ok(result) => {
                let status = if result.is_error {
                    ToolStatus::Error
                } else {
                    ToolStatus::Ok
                };
                (status, result.content)
            }
            Err(McpError::Cancelled) => (ToolStatus::Cancelled, String::new()),
            Err(McpError::Closed) => {
                self.lost(vault, &tool.server_id, generation);
                (
                    ToolStatus::Error,
                    format!(
                        "The MCP server \"{server_name}\" stopped before the call finished: {}.",
                        McpError::Closed
                    ),
                )
            }
            Err(McpError::Timeout) => (
                ToolStatus::Error,
                format!(
                    "The MCP server \"{server_name}\" did not answer within {} seconds.",
                    CALL_TIMEOUT.as_secs()
                ),
            ),
            Err(e) => {
                tracing::warn!(server_id = %tool.server_id, kind = error_kind(&e), "MCP tool call failed");
                (
                    ToolStatus::Error,
                    format!("The MCP server \"{server_name}\" could not run the tool: {e}"),
                )
            }
        };
        tracing::info!(server_id = %tool.server_id, status = ?outcome.0, "MCP tool call finished");
        outcome
    }

    async fn connection(
        &self,
        vault: &SharedVault,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<(McpConnection, u64), Unavailable> {
        let Some(server) = self.existing(id) else {
            return Err(Unavailable::Stopped);
        };
        loop {
            if cancel.is_cancelled() {
                return Err(Unavailable::Cancelled);
            }
            let settled = server.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            let dead = {
                let mut s = guard(&server.state);
                match s.phase {
                    McpServerState::Running => match s.conn.clone() {
                        Some(conn) if !conn.is_closed() => return Ok((conn, s.generation)),
                        _ => Some(s.closed()),
                    },
                    McpServerState::Starting => None,
                    McpServerState::Failed => {
                        return Err(Unavailable::Failed(s.error.clone().unwrap_or_default()));
                    }
                    McpServerState::Stopped => return Err(Unavailable::Stopped),
                }
            };
            if let Some(dead) = dead {
                drop(dead);
                tracing::warn!(server_id = id, "MCP server connection closed");
                self.emit(vault, id);
                server.settled.notify_waiters();
                return Err(Unavailable::Failed(McpError::Closed.to_string()));
            }
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Unavailable::Cancelled),
                () = &mut settled => {}
            }
        }
    }

    /// The session was found closed: the server fails, unless it was stopped or restarted
    /// meanwhile.
    fn lost(&self, vault: &SharedVault, id: &str, generation: u64) {
        let Some(server) = self.existing(id) else {
            return;
        };
        let dead = {
            let mut s = guard(&server.state);
            if s.generation != generation || s.phase != McpServerState::Running {
                return;
            }
            s.closed()
        };
        drop(dead);
        tracing::warn!(server_id = id, "MCP server connection closed");
        self.emit(vault, id);
        server.settled.notify_waiters();
    }

    pub async fn start_now(
        &self,
        vault: &SharedVault,
        id: &str,
        name: &str,
        config: McpTransportConfig,
    ) -> McpServerStatus {
        let server = self.server(id);
        let begun = guard(&server.state).begin(name, &config);
        let generation = begun.generation;
        server.settled.notify_waiters();
        self.emit(vault, id);
        self.spawn_start(vault, id, &server, config, begun);
        loop {
            let settled = server.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            {
                let s = guard(&server.state);
                if s.generation != generation || s.phase != McpServerState::Starting {
                    break;
                }
            }
            settled.await;
        }
        let device = DeviceState::load(&guard(vault));
        self.status(&device, id)
    }

    /// The configuration of a server was saved: one that is starting, running or failed starts
    /// again with it when it is enabled on this device, and stops otherwise.
    pub async fn restart_if_active(
        &self,
        vault: &SharedVault,
        id: &str,
        name: &str,
        config: McpTransportConfig,
        enabled: bool,
    ) {
        let Some(server) = self.existing(id) else {
            return;
        };
        let begun = {
            let mut s = guard(&server.state);
            if s.phase == McpServerState::Stopped {
                return;
            }
            if enabled {
                Ok(s.begin(name, &config))
            } else {
                Err(s.halt())
            }
        };
        server.settled.notify_waiters();
        match begun {
            Ok(begun) => {
                tracing::info!(
                    server_id = id,
                    "MCP server restarting with its new configuration"
                );
                self.emit(vault, id);
                self.spawn_start(vault, id, &server, config, begun);
            }
            Err(halted) => {
                if let Some(conn) = halted.conn {
                    conn.shutdown().await;
                }
                self.emit(vault, id);
            }
        }
    }

    pub async fn stop(&self, vault: &SharedVault, id: &str) {
        if let Some(conn) = self.existing(id).and_then(|server| server.halt().conn) {
            conn.shutdown().await;
            tracing::info!(server_id = id, "MCP server stopped");
        }
        self.emit(vault, id);
    }

    pub async fn forget(&self, vault: &SharedVault, id: &str) {
        let server = guard(&self.0.servers).remove(id);
        if let Some(conn) = server.and_then(|s| s.halt().conn) {
            conn.shutdown().await;
            tracing::info!(server_id = id, "MCP server stopped: it was deleted");
        }
        self.emit(vault, id);
    }

    /// The vault locked: stops every server (closing `http` sessions too) and forgets their
    /// state, stderr and the offers of every conversation.
    pub async fn stop_all(&self, vault: &SharedVault) {
        for id in self.stop_everything().await {
            self.emit(vault, &id);
        }
    }

    pub async fn shutdown(&self) {
        self.stop_everything().await;
    }

    /// Stops every server and aborts every start in flight, and waits until the aborted starts
    /// have killed their children (at most [`START_STOP_WAIT`]).
    async fn stop_everything(&self) -> Vec<String> {
        let servers: Vec<(String, Arc<Server>)> = guard(&self.0.servers).drain().collect();
        guard(&self.0.offers).clear();
        let mut conns = Vec::new();
        let mut starts = Vec::new();
        for (_, server) in &servers {
            let halted = server.halt();
            conns.extend(halted.conn);
            starts.extend(halted.start_ended);
        }
        if !conns.is_empty() || !starts.is_empty() {
            tracing::info!(
                count = conns.len(),
                starting = starts.len(),
                "MCP servers stopping"
            );
        }
        let starts_ended = join_all(
            starts
                .iter()
                .map(|ended| tokio::time::timeout(START_STOP_WAIT, ended.cancelled())),
        );
        futures::join!(
            join_all(conns.iter().map(McpConnection::shutdown)),
            starts_ended
        );
        servers.into_iter().map(|(id, _)| id).collect()
    }
}
