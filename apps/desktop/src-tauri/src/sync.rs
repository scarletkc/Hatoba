//! Failures never affect local use; transient ones retry with exponential backoff.
//!
//! Every backend the controller installs starts a new *connection* with its own generation and
//! [`CancelToken`]. Installing another backend, or none, ends the previous connection: its rounds
//! stop at their next step without touching the vault, its status updates are ignored, and a
//! replaced backend forgets its credentials. Disconnecting also waits for the running round to
//! stop before the saved settings are cleared.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hatoba_core::platform::{SecretStore, secret_keys};
use hatoba_core::sync::{
    Backoff, CancelToken, D1Backend, SyncBackend, SyncConfig, SyncEngine, SyncReport,
    WorkerBackend, WorkerCompat, flows, load_session, worker_compat,
};
use hatoba_core::vault::Vault;
use tauri::AppHandle;
use tauri_specta::Event;
use tokio::sync::Notify;

use crate::dto::{
    ChangeScope, SyncCounts, SyncKind, SyncState, SyncStatus, TooLargeItem, VaultChangedEvent,
    WorkerStatus, WorkerUpdate, WorkerUpdateKind,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::state::{AppState, MutexExt, state};
use crate::telemetry::{self, UsedFeature};

const INTERVAL: Duration = Duration::from_secs(60);
const DEBOUNCE: Duration = Duration::from_secs(2);
const STATUS_DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Unlock,
    LocalChange,
    Focus,
    Manual,
}

fn merge_trigger(pending: Option<Trigger>, incoming: Trigger) -> Trigger {
    match (pending, incoming) {
        (Some(Trigger::Manual), _) | (_, Trigger::Manual) => Trigger::Manual,
        (Some(existing), Trigger::LocalChange) => existing,
        (_, next) => next,
    }
}

fn after_debounce(initial: Trigger, arrived: Option<Trigger>) -> Trigger {
    match arrived {
        Some(next) if next != Trigger::LocalChange => next,
        _ => initial,
    }
}

struct WorkerCheck {
    compat: WorkerCompat,
    version: String,
}

struct Inner {
    backend: Option<Arc<dyn SyncBackend>>,
    generation: u64,
    cancel: CancelToken,
    state: SyncState,
    message: Option<String>,
    pending_trigger: Option<Trigger>,
    worker: Option<WorkerCheck>,
    /// The vault has been given the chance to learn which remote this connection syncs with
    /// (`identify_remote`).
    remote_identified: bool,
    too_large: Vec<String>,
}

#[derive(Clone)]
pub struct Connection {
    pub backend: Arc<dyn SyncBackend>,
    generation: u64,
    cancel: CancelToken,
}

pub struct SyncController {
    inner: Mutex<Inner>,
    wake: Notify,
    /// Coalesces rapid `LocalChange` status broadcasts off tokio workers.
    status_emit_scheduled: AtomicBool,
    /// Serialises sync rounds (scheduler vs. "Sync now").
    round: tokio::sync::Mutex<()>,
    setup: tokio::sync::Mutex<()>,
}

impl Default for SyncController {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                backend: None,
                generation: 0,
                cancel: CancelToken::new(),
                state: SyncState::Off,
                message: None,
                pending_trigger: None,
                worker: None,
                remote_identified: false,
                too_large: Vec::new(),
            }),
            wake: Notify::new(),
            status_emit_scheduled: AtomicBool::new(false),
            round: tokio::sync::Mutex::new(()),
            setup: tokio::sync::Mutex::new(()),
        }
    }
}

impl SyncController {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock_unpoisoned()
    }

    pub fn backend(&self) -> Option<Arc<dyn SyncBackend>> {
        self.inner().backend.clone()
    }

    pub fn require_backend(&self) -> AppResult<Arc<dyn SyncBackend>> {
        self.backend()
            .ok_or_else(|| AppError::new(ErrorCode::Sync, "sync is not configured"))
    }

    pub fn connection(&self) -> Option<Connection> {
        let inner = self.inner();
        inner.backend.as_ref().map(|backend| Connection {
            backend: Arc::clone(backend),
            generation: inner.generation,
            cancel: inner.cancel.clone(),
        })
    }

    /// Starts a new connection with `backend`, or none, and ends the previous one. A backend
    /// that is replaced rather than installed again (as signing in again does) forgets its
    /// credentials, so a round still holding it cannot authenticate.
    pub fn set_backend(&self, backend: Option<Arc<dyn SyncBackend>>) {
        self.install(None, backend);
    }

    /// The current connection's generation, for a command that may install a backend only if
    /// the connection it started from is still current ([`set_backend_if`](Self::set_backend_if)).
    pub fn generation(&self) -> u64 {
        self.inner().generation
    }

    /// As `set_backend(Some(backend))`, but only while the connection is still `generation`: a
    /// disconnect, a lock or another sign-in in between keeps it ended. A refused backend
    /// forgets its credentials, unless it is the one installed. Returns whether it installed.
    pub fn set_backend_if(&self, generation: u64, backend: Arc<dyn SyncBackend>) -> bool {
        self.install(Some(generation), Some(backend))
    }

    /// Reserves sync setup for a command that sets up sync on the existing vault (flows A and C,
    /// §6.6) until the guard drops. While one runs, another is refused: two that interleave could
    /// leave the vault sealed under one cloud vault's key while syncing with the other.
    pub fn begin_setup(&self) -> AppResult<tokio::sync::MutexGuard<'_, ()>> {
        self.setup.try_lock().map_err(|_| {
            AppError::new(
                ErrorCode::SyncSetupBusy,
                "another sync setup is still running",
            )
        })
    }

    /// Keeps sync rounds from running while a command saves credentials for the connection, so
    /// that a disconnect, which clears them only after its own wait for this lock, comes after.
    pub async fn lock_rounds(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.round.lock().await
    }

    fn install(&self, expected: Option<u64>, backend: Option<Arc<dyn SyncBackend>>) -> bool {
        let (installed, forget) = {
            let mut inner = self.inner();
            if expected.is_some_and(|generation| generation != inner.generation) {
                let current = match (&inner.backend, &backend) {
                    (Some(current), Some(refused)) => Arc::ptr_eq(current, refused),
                    _ => false,
                };
                (false, backend.filter(|_| !current))
            } else {
                inner.cancel.cancel();
                inner.cancel = CancelToken::new();
                inner.generation += 1;
                inner.state = if backend.is_some() {
                    SyncState::Idle
                } else {
                    SyncState::Off
                };
                inner.message = None;
                inner.worker = None;
                inner.remote_identified = false;
                inner.too_large.clear();
                let old = std::mem::replace(&mut inner.backend, backend);
                let replaced = old.filter(|old| {
                    !inner
                        .backend
                        .as_ref()
                        .is_some_and(|new| Arc::ptr_eq(old, new))
                });
                (true, replaced)
            }
        };
        if let Some(backend) = forget {
            backend.forget_credentials();
        }
        installed
    }

    /// Ends the connection, as `set_backend(None)`, and waits until its round, if one is
    /// running, has stopped. The guard keeps the next round from starting while the caller
    /// clears the saved sync settings.
    pub async fn end_connection(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.set_backend(None);
        self.round.lock().await
    }

    fn is_current(&self, conn: &Connection) -> bool {
        self.inner().generation == conn.generation
    }

    /// Runs `f` on the controller state if `conn` is still the current connection. Returns
    /// whether it ran: an ended connection's rounds never change the status of the next one.
    fn update_for(&self, conn: &Connection, f: impl FnOnce(&mut Inner)) -> bool {
        let mut inner = self.inner();
        let current = inner.generation == conn.generation;
        if current {
            f(&mut inner);
        }
        current
    }

    fn set_state_for(&self, conn: &Connection, state: SyncState, message: Option<String>) -> bool {
        self.update_for(conn, |inner| {
            inner.state = state;
            inner.message = message;
        })
    }

    /// Takes over what a password or recovery change outside a round learned about the sign-in, so
    /// that the page its error names already asks for the password. Returns whether the change
    /// went through although the sign-in or the API token had failed, which a new round clears.
    fn note_key_change<T>(&self, conn: &Connection, result: &AppResult<T>) -> bool {
        match result {
            Ok(_) => {
                let inner = self.inner();
                inner.generation == conn.generation
                    && matches!(inner.state, SyncState::AuthFailed | SyncState::TokenFailed)
            }
            Err(e) => {
                if e.code == ErrorCode::SyncAuth {
                    self.set_state_for(conn, SyncState::AuthFailed, Some(e.detail.clone()));
                }
                false
            }
        }
    }

    pub fn lacks_token(&self) -> bool {
        let inner = self.inner();
        inner.backend.is_none() && inner.state == SyncState::TokenFailed
    }

    fn paused(&self) -> bool {
        self.inner()
            .worker
            .as_ref()
            .is_some_and(|w| w.compat.pauses_sync())
    }
}

pub fn bundled_version() -> Option<String> {
    crate::deploy::bundle().ok().map(|b| b.version.clone())
}

fn worker_mode(st: &AppState) -> bool {
    matches!(
        st.vault().sync_config(),
        Ok(Some(SyncConfig::Worker { .. }))
    )
}

/// Reads the Worker's `/v1/health` and records how it compares with this build, unless the
/// connection ended meanwhile. A Worker that does not answer keeps the last reading; the sync
/// round reports the failure.
async fn read_worker_health(st: &AppState, conn: &Connection) {
    match conn.cancel.guard(conn.backend.health()).await {
        Ok(info) => {
            let compat = worker_compat(&info, bundled_version().as_deref());
            tracing::info!(version = %info.version, api = info.api, ?compat, "worker health");
            let current = st.sync.update_for(conn, |inner| {
                inner.worker = Some(WorkerCheck {
                    compat,
                    version: info.version,
                });
            });
            let mut vault = st.vault();
            if current
                && vault.sync_self_hosted() != info.self_hosted
                && let Err(e) = vault.set_sync_self_hosted(info.self_hosted)
            {
                tracing::warn!(
                    "could not save whether the sync server is self-hosted: {}",
                    e.code()
                );
            }
        }
        Err(e) => tracing::info!("worker health check failed: {}", e.code()),
    }
}

/// Lets a vault that set up sync before Hatoba kept which remote it syncs with learn it, once per
/// connection: a Worker too old to say is not asked again every round. A remote that does not
/// answer is asked by the next round.
async fn identify_remote(st: &AppState, conn: &Connection) {
    if st.sync.inner().remote_identified {
        return;
    }
    let asked = flows::identify_remote(&st.vault, conn.backend.as_ref());
    match conn.cancel.guard(asked).await {
        Ok(()) => {
            st.sync
                .update_for(conn, |inner| inner.remote_identified = true);
        }
        Err(e) => tracing::info!("could not ask which remote this is: {}", e.code()),
    }
}

pub async fn recheck_worker(app: &AppHandle) {
    let st = state(app);
    let Some(conn) = st.sync.connection() else {
        return;
    };
    if !worker_mode(&st) {
        return;
    }
    let resumed = {
        let _guard = st.sync.round.lock().await;
        let was_paused = st.sync.paused();
        read_worker_health(&st, &conn).await;
        match (was_paused, st.sync.paused()) {
            (false, true) => {
                st.sync.set_state_for(&conn, SyncState::Paused, None);
                false
            }
            (true, false) => st.sync.set_state_for(&conn, SyncState::Idle, None),
            _ => false,
        }
    };
    emit_status(app);
    if resumed {
        // Pushes what was edited while sync was paused.
        trigger(app, Trigger::Manual);
    }
}

pub fn backend_for(
    config: &SyncConfig,
    secrets: &dyn SecretStore,
) -> AppResult<Arc<dyn SyncBackend>> {
    Ok(match config {
        SyncConfig::Worker { url, .. } => {
            let backend = WorkerBackend::new(url)?;
            backend.set_session(load_session(secrets)?);
            Arc::new(backend)
        }
        SyncConfig::D1 {
            account_id,
            database_id,
        } => {
            let token = secrets.get(secret_keys::D1_API_TOKEN)?.ok_or_else(|| {
                AppError::new(
                    ErrorCode::CloudflareToken,
                    "the Cloudflare API token is missing",
                )
            })?;
            Arc::new(D1Backend::new(account_id, database_id, &token)?)
        }
    })
}

pub fn on_unlock(app: &AppHandle) {
    let st = state(app);
    let config = st.vault().sync_config().ok().flatten();
    let backend = config
        .as_ref()
        .and_then(|c| match backend_for(c, st.secrets.as_ref()) {
            Ok(b) => Some(b),
            Err(e) => {
                tracing::warn!("sync backend unavailable: {}", e.detail);
                None
            }
        });
    st.sync.set_backend(backend);
    if let Some(config) = config
        && st.sync.backend().is_none()
    {
        st.sync.inner().state = match config {
            SyncConfig::Worker { .. } => SyncState::AuthFailed,
            SyncConfig::D1 { .. } => SyncState::TokenFailed,
        };
    }
    emit_status(app);
    trigger(app, Trigger::Unlock);
}

/// Builds the backend again from the saved config and syncs, so that sync goes through the proxy
/// set since (`app_proxy`). Does nothing while sync has no backend.
pub fn reconnect(app: &AppHandle) {
    if state(app).sync.backend().is_some() {
        on_unlock(app);
    }
}

/// Stops syncing (on lock), and the backend forgets its credentials. It is rebuilt from the
/// credential store on the next unlock.
pub fn stop(app: &AppHandle) {
    state(app).sync.set_backend(None);
    emit_status(app);
}

/// A write here: the UI reads the vault again, and the next round sends the write.
pub fn local_change(app: &AppHandle) {
    data_changed(app, ChangeScope::All);
    trigger(app, Trigger::LocalChange);
}

/// A write to the assistant's own items, by the assistant or by the user. The UI reads only those
/// again, so a turn that stores each entry as it comes does not make every list read the vault
/// again.
pub fn local_ai_change(app: &AppHandle) {
    data_changed(app, ChangeScope::Ai);
    trigger(app, Trigger::LocalChange);
}

/// For a change to the vault's items that no edit command made, such as a pull, a restored conflict
/// or a sync setup. The UI reads the items again, and what runs from one or holds a copy of one
/// follows; nothing does for the assistant's own items.
pub fn items_changed(app: &AppHandle, scope: ChangeScope) {
    data_changed(app, scope);
    if scope == ChangeScope::Ai {
        return;
    }
    // The session of a ChatGPT provider that is gone ends.
    hatoba_assistant::ai::chatgpt::end_orphaned(&state(app).vault);
    // A running rule that is gone stops, and a renamed one is renamed in the tray.
    crate::connection::rules_changed(app);
    // The proxy of this device's own connections.
    crate::app_proxy::refresh(app);
}

/// Sync was just set up on this vault. The setup ran a first round, which may have pulled.
pub fn set_up(app: &AppHandle) {
    items_changed(app, ChangeScope::All);
    emit_status(app);
    trigger(app, Trigger::Manual);
}

/// Tells the UI that the vault's items changed. The status alone says nothing about them, so a
/// round that brings nothing new makes the UI read nothing again.
fn data_changed(app: &AppHandle, scope: ChangeScope) {
    let _ = VaultChangedEvent { scope }.emit(app);
}

pub fn key_change_finished<T>(app: &AppHandle, conn: &Connection, result: &AppResult<T>) {
    if state(app).sync.note_key_change(conn, result) {
        trigger(app, Trigger::Manual);
    }
    emit_status(app);
}

pub fn trigger(app: &AppHandle, trigger: Trigger) {
    let st = state(app);
    {
        let mut inner = st.sync.inner();
        inner.pending_trigger = Some(merge_trigger(inner.pending_trigger, trigger));
    }
    st.sync.wake.notify_one();
    if trigger == Trigger::LocalChange {
        schedule_status_emit(app);
    }
}

/// Coalesces bursts of local edits (such as assistant entries) into one status read off the
/// tokio workers.
fn schedule_status_emit(app: &AppHandle) {
    let st = state(app);
    if st.sync.status_emit_scheduled.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STATUS_DEBOUNCE).await;
        state(&app)
            .sync
            .status_emit_scheduled
            .store(false, Ordering::Release);
        let emit_app = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || emit_status(&emit_app)).await;
    });
}

pub fn status(app: &AppHandle) -> SyncStatus {
    let st = state(app);
    let vault = st.vault();
    let config = vault.sync_config().ok().flatten();
    let (state, message, worker, too_large) = {
        let inner = st.sync.inner();
        (
            inner.state,
            inner.message.clone(),
            inner.worker.as_ref().map(|w| (w.compat, w.version.clone())),
            inner.too_large.clone(),
        )
    };
    let worker = worker.map(|(compat, version)| {
        let kind = match compat {
            WorkerCompat::Current => None,
            WorkerCompat::UpdateAvailable => Some(WorkerUpdateKind::Available),
            WorkerCompat::UpdateRequired => Some(WorkerUpdateKind::Required),
            WorkerCompat::AppUpdateRequired => Some(WorkerUpdateKind::AppRequired),
        };
        let update = kind.map(|kind| {
            let bundled = bundled_version();
            WorkerUpdate {
                kind,
                dismissed: kind == WorkerUpdateKind::Available
                    && vault.worker_update_dismissed() == bundled,
                bundled,
            }
        });
        WorkerStatus { version, update }
    });
    let (kind, endpoint, database) = match &config {
        None => (SyncKind::None, None, None),
        Some(SyncConfig::Worker { url, .. }) => {
            let host = url
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_owned();
            (SyncKind::Worker, Some(host), None)
        }
        Some(SyncConfig::D1 { database_id, .. }) => (
            SyncKind::D1,
            Some("api.cloudflare.com".to_owned()),
            Some(database_id.clone()),
        ),
    };
    let unlocked = vault.is_unlocked();
    let counts = vault.item_counts().map(|(hosts, keys, groups)| SyncCounts {
        hosts: hosts.min(u32::MAX as usize) as u32,
        keys: keys.min(u32::MAX as usize) as u32,
        groups: groups.min(u32::MAX as usize) as u32,
    });
    let too_large = if unlocked {
        too_large_items(&vault, too_large)
    } else {
        Vec::new()
    };
    SyncStatus {
        kind,
        endpoint,
        database,
        state: if config.is_none() {
            SyncState::Off
        } else {
            state
        },
        last_synced_at: vault.sync_last_at(),
        pending: vault.pending_count().min(u64::from(u32::MAX)) as u32,
        conflicts: if unlocked {
            vault.unreviewed_conflict_count().min(u64::from(u32::MAX)) as u32
        } else {
            0
        },
        auto_sync: vault.sync_auto(),
        message,
        counts,
        worker,
        self_hosted: kind == SyncKind::Worker && vault.sync_self_hosted(),
        too_large,
    }
}

/// Names the items the last round could not upload. An item deleted since then has nothing left
/// to upload and is left out.
fn too_large_items(vault: &Vault, ids: Vec<String>) -> Vec<TooLargeItem> {
    ids.into_iter()
        .filter_map(|id| {
            let item = vault.get(&id)?;
            Some(TooLargeItem {
                item_type: crate::commands::sync::item_type(Some(item)),
                item_name: item.display_name(),
                item_id: id,
            })
        })
        .collect()
}

pub fn emit_status(app: &AppHandle) {
    let _ = status(app).emit(app);
}

fn conflict_suffix(app: &AppHandle) -> &'static str {
    use crate::dto::Language;
    let lang = match crate::prefs::read(&state(app).vault()).map(|p| p.language) {
        Ok(Language::ZhCn) => "zh-cn".to_owned(),
        Ok(Language::ZhTw) => "zh-tw".to_owned(),
        Ok(Language::Ja) => "ja".to_owned(),
        Ok(Language::En) => "en".to_owned(),
        _ => crate::platform::system::locale(),
    };
    if lang.starts_with("zh") {
        // Traditional Chinese for Taiwan, Hong Kong and Macau, and wherever the script is named, as
        // `detectLocale` in the frontend picks it.
        let traditional = matches!(
            lang.split(['-', '_', '.']).nth(1),
            Some("hant" | "tw" | "hk" | "mo")
        );
        if traditional {
            "（衝突副本）"
        } else {
            "（冲突副本）"
        }
    } else if lang.starts_with("ja") {
        "（競合コピー）"
    } else {
        " (conflict copy)"
    }
}

fn pull_change_scope(report: &SyncReport) -> Option<ChangeScope> {
    if !report.changed_items() {
        None
    } else if report.changed_ai_only() {
        Some(ChangeScope::Ai)
    } else {
        Some(ChangeScope::All)
    }
}

/// Runs one sync round now. Errors are reflected in the status and returned. A round whose
/// connection ends before or while it runs stops and returns `Ok`, leaving the status alone.
pub async fn run_round(app: &AppHandle) -> AppResult<()> {
    let st = state(app);
    let Some(conn) = st.sync.connection() else {
        return Ok(());
    };
    if !st.is_unlocked() {
        return Ok(());
    }
    let _guard = st.sync.round.lock().await;
    // The connection may have ended while this round waited for the previous one.
    if !st.sync.set_state_for(&conn, SyncState::Syncing, None) {
        return Ok(());
    }
    emit_status(app);
    if worker_mode(&st) {
        // The first round after unlock reads /v1/health, and so does every round while the
        // Worker's version pauses sync, so an upgrade from another device resumes it.
        let unread = st.sync.inner().worker.is_none();
        if unread || st.sync.paused() {
            read_worker_health(&st, &conn).await;
        }
        if st.sync.paused() {
            st.sync.set_state_for(&conn, SyncState::Paused, None);
            emit_status(app);
            return Ok(());
        }
    }
    identify_remote(&st, &conn).await;
    let engine = SyncEngine::new(st.vault.clone(), Arc::clone(&conn.backend))
        .with_conflict_suffix(conflict_suffix(app))
        .with_cancel(conn.cancel.clone());
    let mut report = SyncReport::default();
    let result = engine.sync_into(&mut report).await;
    // Pages pulled before a failure stay in the vault, so they count either way.
    if let Some(scope) = pull_change_scope(&report)
        && st.sync.is_current(&conn)
    {
        items_changed(app, scope);
    }
    let outcome = match result {
        Ok(()) => {
            tracing::info!(
                pulled = report.pulled,
                pushed = report.pushed,
                conflicts = report.conflicts_resolved,
                failed = report.failed,
                "sync round done"
            );
            let current = st.sync.update_for(&conn, |inner| {
                inner.state = SyncState::Idle;
                inner.message = None;
                inner.too_large = report.too_large;
            });
            if current {
                telemetry::used(&st, UsedFeature::Sync);
                adopt_legacy_prefs(app);
            }
            Ok(())
        }
        // Whatever stopped the round belongs to the connection that ended, not to the next one.
        Err(e) if !st.sync.is_current(&conn) => {
            tracing::info!("sync round stopped, its connection ended: {}", e.code());
            Ok(())
        }
        Err(e) => {
            let err: AppError = e.into();
            tracing::warn!("sync round failed: {}", err.detail);
            st.sync
                .set_state_for(&conn, state_after(err.code), Some(err.detail.clone()));
            Err(err)
        }
    };
    emit_status(app);
    outcome
}

fn state_after(failure: ErrorCode) -> SyncState {
    match failure {
        ErrorCode::SyncOffline => SyncState::Offline,
        ErrorCode::SyncAuth => SyncState::AuthFailed,
        ErrorCode::CloudflareToken | ErrorCode::CloudflarePermission => SyncState::TokenFailed,
        ErrorCode::Locked => SyncState::Idle,
        _ => SyncState::Error,
    }
}

/// The prefs move that waits for sync (`settings::adopt_legacy_prefs`). The round has just
/// pulled, so this device holds the latest settings and the move cannot outdate newer edits
/// from other devices. A write goes out with the next round.
fn adopt_legacy_prefs(app: &AppHandle) {
    match state(app).with_unlocked(crate::commands::settings::adopt_legacy_prefs) {
        Ok(true) => local_change(app),
        Ok(false) => {}
        Err(e) => tracing::warn!(
            "could not move the terminal prefs into the synced settings: {}",
            e.detail
        ),
    }
}

async fn debounce_local_change(sync: &SyncController, duration: Duration) -> Trigger {
    let mut trigger = Trigger::LocalChange;
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        tokio::select! {
            biased;
            () = sync.wake.notified() => {
                let arrived = sync.inner().pending_trigger.take();
                trigger = after_debounce(trigger, arrived);
                if trigger != Trigger::LocalChange {
                    return trigger;
                }
            }
            () = tokio::time::sleep_until(deadline) => {
                let arrived = sync.inner().pending_trigger.take();
                return after_debounce(trigger, arrived);
            }
        }
    }
}

pub fn spawn_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut backoff = Backoff::default();
        let mut retry_at: Option<tokio::time::Instant> = None;
        loop {
            let st = state(&app);
            let wait = retry_at.map_or(INTERVAL, |at| {
                at.saturating_duration_since(tokio::time::Instant::now())
                    .min(INTERVAL)
            });
            let woke = tokio::time::timeout(wait, st.sync.wake.notified())
                .await
                .is_ok();
            let mut trigger = st.sync.inner().pending_trigger.take();
            if woke && trigger == Some(Trigger::LocalChange) {
                trigger = Some(debounce_local_change(&st.sync, DEBOUNCE).await);
            }
            let due = trigger.is_some() || !woke;
            let manual = trigger == Some(Trigger::Manual);
            if !due {
                continue;
            }
            // Only a round that runs sets the next retry: one that is skipped below would leave a
            // time in the past, and this loop without a wait.
            retry_at = None;
            if st.sync.backend().is_none() || !(manual || st.vault().sync_auto()) {
                continue;
            }
            let state = st.sync.inner().state;
            if matches!(state, SyncState::AuthFailed | SyncState::TokenFailed) && !manual {
                continue; // needs the user first
            }
            match run_round(&app).await {
                Ok(()) => backoff.reset(),
                Err(e) if matches!(e.code, ErrorCode::SyncOffline | ErrorCode::Sync) => {
                    retry_at = Some(tokio::time::Instant::now() + backoff.next_delay());
                }
                Err(_) => {}
            }
        }
    });
}

/// Device name and platform shown in the device list (stored encrypted on the server).
pub fn device_info() -> hatoba_core::platform::DeviceInfo {
    hatoba_core::platform::DeviceInfo {
        name: crate::platform::system::device_name(),
        platform: crate::platform::os_label(),
    }
}

impl AppState {
    pub fn sync_configured(&self) -> bool {
        self.vault().sync_config().ok().flatten().is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use hatoba_core::KdfParams;
    use hatoba_core::model::{Host, Item, SETTINGS_ID};
    use hatoba_core::sync::{Session, SyncBackend, SyncReport, WorkerBackend};
    use hatoba_core::vault::Vault;
    use tokio::sync::Notify;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    use zeroize::Zeroizing;

    use super::{
        SyncController, Trigger, debounce_local_change, merge_trigger, pull_change_scope,
        state_after, too_large_items,
    };
    use crate::dto::{ChangeScope, ItemType, SyncState};
    use crate::error::{AppError, ErrorCode};

    async fn worker() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/devices"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "devices": [] })),
            )
            .mount(&server)
            .await;
        server
    }

    fn signed_in(server: &MockServer) -> Arc<dyn SyncBackend> {
        let backend = WorkerBackend::new(&server.uri()).unwrap();
        backend.set_session(Some(Session {
            token: Zeroizing::new("session-token-for-tests".into()),
            expires_at: i64::MAX,
        }));
        Arc::new(backend)
    }

    #[test]
    fn one_sync_setup_runs_at_a_time() {
        let sync = SyncController::default();
        let first = sync.begin_setup().unwrap();
        let refused = sync.begin_setup().unwrap_err();
        assert_eq!(refused.code, ErrorCode::SyncSetupBusy);
        drop(first);
        assert!(sync.begin_setup().is_ok());
    }

    #[tokio::test]
    async fn a_new_connection_ends_the_previous_one() {
        let server = worker().await;
        let sync = SyncController::default();
        let first = signed_in(&server);
        sync.set_backend(Some(Arc::clone(&first)));
        let old = sync.connection().unwrap();

        sync.set_backend(Some(Arc::clone(&first)));
        assert!(old.cancel.is_cancelled());
        assert!(!sync.is_current(&old));
        first.devices().await.unwrap();

        let current = sync.connection().unwrap();
        sync.set_backend(Some(signed_in(&server)));
        assert!(current.cancel.is_cancelled());
        assert!(matches!(
            first.devices().await,
            Err(hatoba_core::Error::Unauthorized)
        ));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_ended_connection_cannot_change_the_status() {
        let server = worker().await;
        let sync = SyncController::default();
        sync.set_backend(Some(signed_in(&server)));
        let old = sync.connection().unwrap();

        sync.set_backend(None);
        assert!(!sync.set_state_for(&old, SyncState::AuthFailed, Some("expired".into())));
        assert_eq!(sync.inner().state, SyncState::Off);

        sync.set_backend(Some(signed_in(&server)));
        assert!(!sync.set_state_for(&old, SyncState::Error, Some("old round".into())));
        assert_eq!(sync.inner().state, SyncState::Idle);
        assert!(sync.inner().message.is_none());
        let current = sync.connection().unwrap();
        assert!(sync.set_state_for(&current, SyncState::Syncing, None));
        assert_eq!(sync.inner().state, SyncState::Syncing);
    }

    #[tokio::test]
    async fn a_refused_password_change_shows_as_signed_out_until_one_goes_through() {
        let server = worker().await;
        let sync = SyncController::default();
        sync.set_backend(Some(signed_in(&server)));
        let conn = sync.connection().unwrap();
        let offline = AppError::new(ErrorCode::SyncOffline, "offline");
        assert!(!sync.note_key_change::<()>(&conn, &Err(offline)));
        assert!(!sync.note_key_change(&conn, &Ok(())));
        assert_eq!(sync.inner().state, SyncState::Idle);

        let refused = || Err(hatoba_core::Error::Unauthorized.into());
        assert!(!sync.note_key_change::<()>(&conn, &refused()));
        assert_eq!(sync.inner().state, SyncState::AuthFailed);
        assert!(sync.note_key_change(&conn, &Ok(())));
        assert!(sync.set_state_for(&conn, SyncState::TokenFailed, None));
        assert!(sync.note_key_change(&conn, &Ok(())));

        sync.set_backend(Some(signed_in(&server)));
        assert!(!sync.note_key_change::<()>(&conn, &refused()));
        assert_eq!(sync.inner().state, SyncState::Idle);
    }

    #[test]
    fn a_failed_api_token_does_not_ask_for_the_master_password() {
        let after = |e: hatoba_core::Error| state_after(AppError::from(e).code);
        assert_eq!(
            after(hatoba_core::Error::Unauthorized),
            SyncState::AuthFailed
        );
        assert_eq!(
            after(hatoba_core::Error::CloudflareToken),
            SyncState::TokenFailed
        );
        assert_eq!(
            after(hatoba_core::Error::D1Permission),
            SyncState::TokenFailed
        );
    }

    #[tokio::test]
    async fn a_new_connection_forgets_the_items_too_large_to_sync() {
        let server = worker().await;
        let sync = SyncController::default();
        sync.set_backend(Some(signed_in(&server)));
        let old = sync.connection().unwrap();
        assert!(sync.update_for(&old, |inner| inner.too_large = vec!["big".into()]));

        sync.set_backend(Some(signed_in(&server)));
        assert!(sync.inner().too_large.is_empty());
        assert!(!sync.update_for(&old, |inner| inner.too_large = vec!["big".into()]));
        assert!(sync.inner().too_large.is_empty());
    }

    #[test]
    fn items_too_large_to_sync_are_named_unless_deleted_since() {
        let mut v = Vault::open_in_memory().unwrap();
        v.create_with_params(&hatoba_core::new_id(), KdfParams::for_tests())
            .unwrap();
        let host = v
            .put(
                None,
                Item::Host(Host {
                    name: "big".into(),
                    address: "big.example.org".into(),
                    ..Host::default()
                }),
            )
            .unwrap();
        let ids = vec![host.clone(), SETTINGS_ID.to_owned(), "deleted".to_owned()];
        let items = too_large_items(&v, ids);
        let shown: Vec<_> = items
            .iter()
            .map(|i| (i.item_id.as_str(), i.item_type, i.item_name.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (host.as_str(), ItemType::Host, "big"),
                (SETTINGS_ID, ItemType::Settings, "settings"),
            ]
        );
    }

    #[tokio::test]
    async fn a_sign_in_cannot_revive_an_ended_connection() {
        let server = worker().await;
        let sync = SyncController::default();
        sync.set_backend(Some(signed_in(&server)));
        let generation = sync.generation();
        let signing_in = signed_in(&server);

        drop(sync.end_connection().await);
        assert!(!sync.set_backend_if(generation, Arc::clone(&signing_in)));
        assert!(sync.connection().is_none());
        assert_eq!(sync.inner().state, SyncState::Off);
        assert!(matches!(
            signing_in.devices().await,
            Err(hatoba_core::Error::Unauthorized)
        ));

        let generation = sync.generation();
        let current = signed_in(&server);
        assert!(sync.set_backend_if(generation, Arc::clone(&current)));
        assert!(sync.connection().is_some());
        assert!(!sync.set_backend_if(generation, Arc::clone(&current)));
        current.devices().await.unwrap();
    }

    #[tokio::test]
    async fn ending_the_connection_waits_for_its_round_to_stop() {
        let server = worker().await;
        let sync = Arc::new(SyncController::default());
        let backend = signed_in(&server);
        sync.set_backend(Some(Arc::clone(&backend)));
        let conn = sync.connection().unwrap();
        let (running, stopped) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));

        let round = tokio::spawn({
            let (sync, running, stopped) = (
                Arc::clone(&sync),
                Arc::clone(&running),
                Arc::clone(&stopped),
            );
            async move {
                let _guard = sync.round.lock().await;
                running.notify_one();
                conn.cancel.cancelled().await;
                tokio::task::yield_now().await;
                stopped.store(true, Ordering::SeqCst);
            }
        });
        running.notified().await;

        let guard = sync.end_connection().await;
        assert!(stopped.load(Ordering::SeqCst), "the round stopped first");
        assert!(sync.connection().is_none());
        assert_eq!(sync.inner().state, SyncState::Off);
        assert!(matches!(
            backend.devices().await,
            Err(hatoba_core::Error::Unauthorized)
        ));
        drop(guard);
        round.await.unwrap();
    }

    #[test]
    fn pull_change_scope_narrows_ai_only_rounds() {
        assert_eq!(pull_change_scope(&SyncReport::default()), None);

        let ai_only = SyncReport {
            pulled: 2,
            ..SyncReport::default()
        };
        assert_eq!(pull_change_scope(&ai_only), Some(ChangeScope::Ai));

        let mixed = SyncReport {
            pulled: 2,
            touched_non_ai: true,
            ..SyncReport::default()
        };
        assert_eq!(pull_change_scope(&mixed), Some(ChangeScope::All));

        let host_conflict = SyncReport {
            conflicts_resolved: 1,
            touched_non_ai: true,
            ..SyncReport::default()
        };
        assert_eq!(pull_change_scope(&host_conflict), Some(ChangeScope::All));
    }

    #[test]
    fn merge_trigger_never_downgrades_manual_or_immediate_triggers() {
        assert_eq!(
            merge_trigger(None, Trigger::LocalChange),
            Trigger::LocalChange
        );
        assert_eq!(
            merge_trigger(Some(Trigger::LocalChange), Trigger::Manual),
            Trigger::Manual
        );
        assert_eq!(
            merge_trigger(Some(Trigger::Manual), Trigger::LocalChange),
            Trigger::Manual
        );
        assert_eq!(
            merge_trigger(Some(Trigger::Manual), Trigger::Focus),
            Trigger::Manual
        );
        assert_eq!(
            merge_trigger(Some(Trigger::Manual), Trigger::Unlock),
            Trigger::Manual
        );
        assert_eq!(
            merge_trigger(Some(Trigger::Focus), Trigger::LocalChange),
            Trigger::Focus
        );
        assert_eq!(
            merge_trigger(Some(Trigger::Focus), Trigger::Manual),
            Trigger::Manual
        );
    }

    #[tokio::test(start_paused = true)]
    async fn debounce_preserves_manual_trigger_arriving_during_wait() {
        let sync = Arc::new(SyncController::default());
        let waker = Arc::clone(&sync);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            {
                let mut inner = waker.inner();
                inner.pending_trigger = Some(merge_trigger(inner.pending_trigger, Trigger::Manual));
            }
            waker.wake.notify_one();
        });
        let started = tokio::time::Instant::now();
        let resolved = debounce_local_change(&sync, Duration::from_secs(5)).await;
        assert_eq!(resolved, Trigger::Manual);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "Manual trigger woke debounce immediately"
        );
        assert_eq!(sync.inner().pending_trigger, None);
    }

    #[tokio::test(start_paused = true)]
    async fn debounce_ends_as_local_change_unless_manual_is_queued_at_deadline() {
        let sync = SyncController::default();
        // With nothing arriving during the wait, the debounce ends as a local change.
        let resolved = debounce_local_change(&sync, Duration::from_millis(15)).await;
        assert_eq!(resolved, Trigger::LocalChange);

        // A Manual trigger queued right at the deadline is kept rather than discarded.
        sync.inner().pending_trigger = Some(Trigger::Manual);
        let resolved = debounce_local_change(&sync, Duration::ZERO).await;
        assert_eq!(resolved, Trigger::Manual);
    }
}
