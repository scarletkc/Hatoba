use std::sync::Arc;
use std::time::Instant;

use hatoba_core::model::{EnvVar, HostAuth, HostProxy, Item};
use hatoba_core::platform::{SecretStore, secret_keys};
use hatoba_core::sync::{
    ConflictEntry, D1Backend, Resolution, SyncBackend, SyncConfig, WorkerBackend, clear_session,
    d1, flows, save_session,
};
use tauri::{AppHandle, State};

use tauri_specta::Event;

use crate::dto::{
    ChangeScope, ConflictAction, ConflictField, ConflictResolution, ConflictView, D1Database,
    DeviceView, ItemType, LockReason, SyncConfigInput, SyncStatus, SyncTestResult,
    VaultLockedEvent,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::state::{AppState, blocking};
use crate::sync::{self, Trigger, device_info};

/// The D1 API token goes to the credential store only once the setup succeeds.
pub(crate) fn backend_from_input(
    input: &SyncConfigInput,
) -> AppResult<(SyncConfig, Arc<dyn SyncBackend>)> {
    Ok(match input {
        SyncConfigInput::Worker { url, .. } => {
            let backend = WorkerBackend::new(url)?;
            (
                SyncConfig::Worker {
                    url: backend.base_url().to_owned(),
                    deployment: None,
                },
                Arc::new(backend),
            )
        }
        SyncConfigInput::D1 {
            account_id,
            database_id,
            api_token,
        } => {
            if database_id.trim().is_empty() {
                return Err(AppError::invalid("database_id", "choose a database"));
            }
            let backend = D1Backend::new(account_id.trim(), database_id.trim(), api_token.trim())?;
            (
                SyncConfig::D1 {
                    account_id: account_id.trim().to_owned(),
                    database_id: database_id.trim().to_owned(),
                },
                Arc::new(backend),
            )
        }
    })
}

pub(crate) fn persist(
    state: &AppState,
    config: &SyncConfig,
    input: &SyncConfigInput,
    session: &hatoba_core::sync::Session,
) -> AppResult<()> {
    save_session(state.secrets.as_ref(), session)?;
    if let SyncConfigInput::D1 { api_token, .. } = input {
        state
            .secrets
            .set(secret_keys::D1_API_TOKEN, api_token.trim())?;
    }
    state.vault().set_sync_config(Some(config))?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn sync_status(app: AppHandle) -> SyncStatus {
    tauri::async_runtime::spawn_blocking(move || sync::status(&app))
        .await
        .expect("sync_status task panicked")
}

#[tauri::command]
#[specta::specta]
pub async fn sync_test(config: SyncConfigInput) -> AppResult<SyncTestResult> {
    let started = Instant::now();
    let result = match &config {
        SyncConfigInput::Worker { url, .. } => match WorkerBackend::new(url) {
            Ok(backend) => backend
                .health()
                .await
                .map(|info| (info.initialized, Some(info.version), None)),
            Err(e) => Err(e),
        },
        SyncConfigInput::D1 {
            account_id,
            database_id,
            api_token,
        } => {
            async {
                let databases = d1::list_databases(account_id.trim(), api_token.trim()).await?;
                let initialized = if database_id.trim().is_empty() {
                    false
                } else {
                    D1Backend::new(account_id.trim(), database_id.trim(), api_token.trim())?
                        .health()
                        .await?
                        .initialized
                };
                let list = databases
                    .into_iter()
                    .map(|d| D1Database {
                        id: d.id,
                        name: d.name,
                        region: d.region,
                    })
                    .collect();
                Ok((initialized, None, Some(list)))
            }
            .await
        }
    };
    Ok(match result {
        Ok((initialized, version, databases)) => SyncTestResult {
            ok: true,
            initialized,
            version,
            latency_ms: Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
            databases,
            error: None,
        },
        Err(e) => SyncTestResult {
            ok: false,
            initialized: false,
            version: None,
            latency_ms: None,
            databases: None,
            error: Some(e.into()),
        },
    })
}

#[tauri::command]
#[specta::specta]
pub async fn sync_configure(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SyncConfigInput,
    password: String,
) -> AppResult<()> {
    let _setup = state.sync.begin_setup()?;
    let (cfg, backend) = backend_from_input(&config)?;
    let setup_token = match &config {
        SyncConfigInput::Worker { setup_token, .. } => setup_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty()),
        SyncConfigInput::D1 { .. } => None,
    };
    let session = flows::enable_sync(
        &state.vault,
        backend.as_ref(),
        &password,
        setup_token,
        device_info(),
    )
    .await?;
    persist(&state, &cfg, &config, &session)?;
    state.sync.set_backend(Some(backend));
    // Enabling ran a first round, which may have pulled.
    sync::data_changed(&app, ChangeScope::All);
    sync::emit_status(&app);
    sync::trigger(&app, Trigger::Manual);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn sync_join(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SyncConfigInput,
    password: String,
) -> AppResult<()> {
    let _setup = state.sync.begin_setup()?;
    // A lock or a disconnect while this waits for the server ends it: nothing is saved and the
    // vault stays as it was (§6.3), even if it was unlocked again meanwhile.
    let generation = state.sync.generation();
    let (cfg, backend) = backend_from_input(&config)?;
    let secrets = state.secrets.as_ref();
    let joined = flows::join_remote_vault(
        &state.vault,
        backend.as_ref(),
        &password,
        device_info(),
        &cfg,
        |session| {
            if state.sync.generation() != generation {
                return Err(hatoba_core::Error::Cancelled);
            }
            save_session(secrets, session)?;
            match &config {
                SyncConfigInput::D1 { api_token, .. } => {
                    secrets.set(secret_keys::D1_API_TOKEN, api_token.trim())
                }
                SyncConfigInput::Worker { .. } => Ok(()),
            }
        },
    )
    .await?;
    joined_remote(&app, &state, backend, joined.rekeyed, generation).await;
    Ok(())
}

/// After flow C: drops the biometric unlock and the PIN's copy in the OS credential store, which
/// wrap the old vault key (the join turned the PIN off), installs the backend
/// and runs the first round. A failed round shows in the sync status and is retried like any
/// other, so the join itself has succeeded. A vault the join left locked (it could not reload)
/// goes to the lock screen instead, and unlocking with the remote's password starts sync.
///
/// The backend is installed only while the connection is still `generation`: a lock or a
/// disconnect after the join committed keeps sync stopped (§6.3), and the next unlock or setup
/// starts it from the recorded configuration.
pub(crate) async fn joined_remote(
    app: &AppHandle,
    state: &AppState,
    backend: Arc<dyn SyncBackend>,
    rekeyed: bool,
    generation: u64,
) {
    if rekeyed && let Err(e) = crate::platform::biometric::remove(app, state.secrets.as_ref()) {
        tracing::warn!("could not remove the biometric unlock: {}", e.detail);
    }
    if rekeyed {
        crate::commands::vault::forget_stored_pin(state);
    }
    if !state.is_unlocked() {
        crate::lock::lock_vault(app, LockReason::Manual).await;
        let _ = VaultLockedEvent {
            reason: LockReason::Manual,
        }
        .emit(app);
        return;
    }
    // The vault now holds the remote's items.
    sync::data_changed(app, ChangeScope::All);
    if !state.sync.set_backend_if(generation, backend) {
        tracing::info!("sync ended while joining; the joined vault stays configured");
        return;
    }
    sync::emit_status(app);
    let _ = sync::run_round(app).await;
}

#[tauri::command]
#[specta::specta]
pub async fn sync_now(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    // The credential store gave no API token at the unlock, but it may by now.
    if state.is_unlocked() && state.sync.lacks_token() {
        sync::on_unlock(&app);
    }
    sync::run_round(&app).await
}

#[tauri::command]
#[specta::specta]
pub async fn sync_login(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> AppResult<()> {
    // A disconnect, a lock or another sign-in while this one waits for the server ends the
    // connection it started from, and this sign-in then saves and installs nothing (§6.3).
    let generation = state.sync.generation();
    let config = state
        .vault()
        .sync_config()?
        .ok_or_else(|| AppError::new(ErrorCode::Sync, "sync is not configured"))?;
    let backend = match state.sync.backend() {
        Some(b) => b,
        None => sync::backend_for(&config, state.secrets.as_ref())?,
    };
    let session = flows::sign_in(&state.vault, backend.as_ref(), &password, device_info()).await?;
    let ended = || AppError::new(ErrorCode::Sync, "sync was disconnected while signing in");
    {
        let _rounds = state.sync.lock_rounds().await;
        if state.sync.generation() != generation {
            return Err(ended());
        }
        save_session(state.secrets.as_ref(), &session)?;
        backend.set_session(Some(session));
        // A disconnect that starts now still waits for `_rounds`, and clears this session.
        if !state.sync.set_backend_if(generation, backend) {
            return Err(ended());
        }
    }
    sync::emit_status(&app);
    sync::trigger(&app, Trigger::Manual);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn sync_check_worker(app: AppHandle) {
    sync::recheck_worker(&app).await;
}

#[tauri::command]
#[specta::specta]
pub async fn sync_dismiss_worker_update(app: AppHandle) -> AppResult<()> {
    blocking(move || {
        if let Some(bundled) = sync::bundled_version() {
            crate::state::state(&app)
                .vault()
                .set_worker_update_dismissed(&bundled)?;
        }
        sync::emit_status(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn sync_set_auto(app: AppHandle, enabled: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        crate::state::state(&app).sync.set_auto(enabled);
        sync::emit_status(&app);
        if enabled {
            sync::trigger(&app, Trigger::Manual);
        }
    })
    .await;
}

/// The connection ends first, and its running round stops before the saved settings are cleared, so
/// no round writes sync state after this returns or into a connection set up later (spec §6.3).
/// Each setting is cleared even if clearing another fails, so a failed credential store cannot keep
/// the sync configuration that would reconnect at the next unlock; the first error is returned.
#[tauri::command]
#[specta::specta]
pub async fn sync_disconnect(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let round = state.sync.end_connection().await;
    let cleared = [
        clear_session(state.secrets.as_ref()),
        state.secrets.delete(secret_keys::D1_API_TOKEN),
        state.vault().set_sync_config(None),
    ];
    drop(round);
    sync::emit_status(&app);
    cleared
        .into_iter()
        .collect::<hatoba_core::Result<()>>()
        .map_err(AppError::from)
}

#[tauri::command]
#[specta::specta]
pub async fn sync_devices(state: State<'_, AppState>) -> AppResult<Vec<DeviceView>> {
    let backend = state.sync.require_backend()?;
    let devices = flows::devices(&state.vault, backend.as_ref()).await?;
    Ok(devices
        .into_iter()
        .map(|d| DeviceView {
            name: d
                .name
                .unwrap_or_else(|| d.device_id.chars().take(8).collect()),
            platform: d.platform.unwrap_or_default(),
            device_id: d.device_id,
            created_at: d.created_at,
            last_seen: d.last_seen,
            current: d.current,
        })
        .collect())
}

#[tauri::command]
#[specta::specta]
pub async fn sync_revoke_device(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
) -> AppResult<()> {
    let backend = state.sync.require_backend()?;
    let current = state.vault().device_id()? == device_id;
    flows::revoke_device(backend.as_ref(), &device_id).await?;
    if current {
        clear_session(state.secrets.as_ref())?;
        backend.set_session(None);
        sync::emit_status(&app);
    }
    Ok(())
}

pub(crate) fn item_type(item: Option<&Item>) -> ItemType {
    match item {
        Some(Item::Host(_)) | None => ItemType::Host,
        Some(Item::TelnetHost(_)) => ItemType::TelnetHost,
        Some(Item::SerialHost(_)) => ItemType::SerialHost,
        Some(Item::Group(_)) => ItemType::Group,
        Some(Item::Key(_)) => ItemType::Key,
        Some(Item::KnownHost(_)) => ItemType::KnownHost,
        Some(Item::Forward(_)) => ItemType::Forward,
        Some(Item::Snippet(_)) => ItemType::Snippet,
        Some(Item::Proxy(_)) => ItemType::Proxy,
        Some(Item::AiProvider(_)) => ItemType::AiProvider,
        Some(Item::SearchProvider(_)) => ItemType::SearchProvider,
        Some(Item::AiConversation(_)) => ItemType::AiConversation,
        Some(Item::AiMessage(_)) => ItemType::AiMessage,
        Some(Item::Skill(_)) => ItemType::Skill,
        Some(Item::SkillFile(_)) => ItemType::SkillFile,
        Some(Item::McpServer(_)) => ItemType::McpServer,
        Some(Item::AiMemory(_)) => ItemType::AiMemory,
        Some(Item::Settings(_)) => ItemType::Settings,
    }
}

fn summary(item: &Item, hosts: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    match item {
        Item::Host(h) => {
            let mut rows = place_rows(&h.name, &h.address, h.port, &h.username);
            rows.extend([
                (
                    "auth",
                    match &h.auth {
                        HostAuth::Password { .. } => "password",
                        HostAuth::Key { .. } => "key",
                        HostAuth::Agent => "agent",
                        HostAuth::Ask => "ask",
                    }
                    .to_owned(),
                ),
                // Names are prefixed, so one that reads like another value still reads as a name.
                (
                    "jump_host",
                    h.jump_host_id.as_deref().map_or_else(String::new, |id| {
                        hosts(id)
                            .map_or_else(|| "deleted".to_owned(), |name| format!("host:{name}"))
                    }),
                ),
                ("proxy", proxy_summary(&h.proxy, hosts)),
                ("tags", h.tags.join(", ")),
                ("note", h.note.clone()),
                ("ai_notes", h.ai_notes.clone()),
                ("env", env_summary(&h.env)),
            ]);
            rows
        }
        // Never the password.
        Item::TelnetHost(h) => {
            let mut rows = place_rows(&h.name, &h.address, h.port, &h.username);
            rows.extend([
                ("proxy", proxy_summary(&h.proxy, hosts)),
                ("tags", h.tags.join(", ")),
                ("note", h.note.clone()),
                ("ai_notes", h.ai_notes.clone()),
            ]);
            rows
        }
        Item::SerialHost(h) => vec![
            ("name", h.name.clone()),
            ("baud_rate", h.baud_rate.to_string()),
            ("data_bits", h.data_bits.to_string()),
            ("parity", h.parity.as_str().to_owned()),
            ("stop_bits", h.stop_bits.to_string()),
            ("flow_control", h.flow_control.as_str().to_owned()),
            ("tags", h.tags.join(", ")),
            ("note", h.note.clone()),
            ("ai_notes", h.ai_notes.clone()),
        ],
        Item::Group(g) => vec![("name", g.name.clone())],
        Item::Key(k) => vec![
            ("name", k.name.clone()),
            ("fingerprint", k.fingerprint.clone()),
        ],
        Item::KnownHost(k) => vec![("fingerprint", k.fingerprint.clone())],
        Item::Forward(f) => vec![
            ("name", f.name.clone()),
            ("bind_port", f.bind_port.to_string()),
        ],
        Item::Snippet(s) => vec![
            ("name", s.name.clone()),
            ("command", s.command.clone()),
            ("tags", s.tags.join(", ")),
        ],
        // Never the password.
        Item::Proxy(p) => vec![
            ("name", p.name.clone()),
            ("kind", p.kind.as_str().to_owned()),
            ("address", p.address.clone()),
            ("port", p.port.to_string()),
            ("username", p.username.clone()),
        ],
        // Never the API key, env or header values, or message data.
        Item::AiProvider(p) => vec![
            ("name", p.name.clone()),
            ("base_url", p.base_url.clone()),
            ("protocol", p.protocol.as_str().to_owned()),
        ],
        Item::SearchProvider(s) => vec![("kind", s.kind.as_str().to_owned())],
        Item::AiConversation(c) => {
            vec![("title", c.title.clone()), ("pinned", c.pinned.to_string())]
        }
        Item::AiMessage(_) => vec![],
        Item::Skill(s) => vec![("name", s.name.clone()), ("enabled", s.enabled.to_string())],
        Item::SkillFile(f) => vec![("path", f.path.clone())],
        Item::McpServer(m) => vec![
            ("name", m.name.clone()),
            ("transport", m.transport.kind_str().to_owned()),
            ("always_ask", m.always_ask.to_string()),
        ],
        Item::AiMemory(m) => vec![
            ("name", m.name.clone()),
            ("description", m.description.clone().unwrap_or_default()),
            ("content", m.content.clone()),
        ],
        Item::Settings(_) => vec![],
    }
}

/// What a row points at, for rows whose shown value can read the same for different choices:
/// host and proxy names repeat, and every deleted one reads alike.
fn targets(item: &Item) -> Vec<(&'static str, String)> {
    match item {
        Item::Host(h) => vec![
            ("jump_host", h.jump_host_id.clone().unwrap_or_default()),
            ("proxy", proxy_target(&h.proxy)),
        ],
        Item::TelnetHost(h) => vec![("proxy", proxy_target(&h.proxy))],
        _ => Vec::new(),
    }
}

/// The rows an SSH and a Telnet host both begin with.
fn place_rows(name: &str, address: &str, port: u16, username: &str) -> Vec<(&'static str, String)> {
    vec![
        ("name", name.to_owned()),
        ("address", address.to_owned()),
        ("port", port.to_string()),
        ("username", username.to_owned()),
    ]
}

fn proxy_summary(proxy: &HostProxy, hosts: &dyn Fn(&str) -> Option<String>) -> String {
    match proxy {
        HostProxy::DeviceDefault => "device_default".to_owned(),
        HostProxy::Direct => "direct".to_owned(),
        HostProxy::Proxy { proxy_id } => {
            hosts(proxy_id).map_or_else(|| "deleted".to_owned(), |name| format!("proxy:{name}"))
        }
    }
}

fn proxy_target(proxy: &HostProxy) -> String {
    match proxy {
        HostProxy::DeviceDefault => "device_default".to_owned(),
        HostProxy::Direct => "direct".to_owned(),
        HostProxy::Proxy { proxy_id } => format!("proxy:{proxy_id}"),
    }
}

/// Each value quoted and escaped, so two different lists never read the same.
fn env_summary(env: &[EnvVar]) -> String {
    env.iter()
        .map(|v| format!("{}={:?}", v.name, v.value))
        .collect::<Vec<_>>()
        .join(", ")
}

fn conflict_view(c: &ConflictEntry, hosts: &dyn Fn(&str) -> Option<String>) -> ConflictView {
    let local = c
        .local
        .as_ref()
        .map(|i| summary(i, hosts))
        .unwrap_or_default();
    let remote = c
        .remote
        .as_ref()
        .map(|i| summary(i, hosts))
        .unwrap_or_default();
    let local_targets = c.local.as_ref().map(targets).unwrap_or_default();
    let remote_targets = c.remote.as_ref().map(targets).unwrap_or_default();
    let mut fields: Vec<ConflictField> = Vec::new();
    if c.local_deleted != c.remote_deleted {
        let state = |deleted: bool| Some(if deleted { "deleted" } else { "modified" }.to_owned());
        fields.push(ConflictField {
            field: "state".into(),
            local: state(c.local_deleted),
            remote: state(c.remote_deleted),
        });
    }
    let pick = |rows: &[(&str, String)], key: &str| {
        rows.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    };
    let keys: Vec<&str> = local.iter().chain(remote.iter()).map(|(k, _)| *k).collect();
    let mut seen = std::collections::HashSet::new();
    for key in keys.into_iter().filter(|k| seen.insert(*k)) {
        let l = pick(&local, key);
        let r = pick(&remote, key);
        let differs = pick(&local_targets, key).or_else(|| l.clone())
            != pick(&remote_targets, key).or_else(|| r.clone());
        if differs {
            fields.push(ConflictField {
                field: key.to_owned(),
                local: l,
                remote: r,
            });
        }
    }
    let name = c
        .local
        .as_ref()
        .or(c.remote.as_ref())
        .map(Item::display_name)
        .unwrap_or_else(|| c.item_id.clone());
    ConflictView {
        id: c.id,
        item_id: c.item_id.clone(),
        item_type: item_type(c.local.as_ref().or(c.remote.as_ref())),
        item_name: name,
        resolution: match c.resolution {
            Resolution::LocalWins if c.remote_deleted => ConflictResolution::ModifiedWon,
            Resolution::RemoteWins if c.local_deleted => ConflictResolution::ModifiedWon,
            Resolution::LocalWins => ConflictResolution::LocalWon,
            Resolution::RemoteWins => ConflictResolution::RemoteWon,
            Resolution::LocalWinsRemoteCopied | Resolution::RemoteWinsLocalCopied => {
                ConflictResolution::KeptBoth
            }
        },
        local_updated_at: c.local_updated_at,
        remote_updated_at: c.remote_updated_at,
        local_deleted: c.local_deleted,
        remote_deleted: c.remote_deleted,
        fields,
        created_at: c.created_at,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn sync_conflicts(state: State<'_, AppState>) -> AppResult<Vec<ConflictView>> {
    state
        .with_unlocked_blocking(|v| {
            let names: std::collections::HashMap<String, String> = v
                .host_names()
                .into_iter()
                .chain(v.proxies().into_iter().map(|(id, p)| (id, p.name)))
                .collect();
            let lookup = |id: &str| names.get(id).cloned();
            Ok(v.conflicts(true)?
                .iter()
                .map(|c| conflict_view(c, &lookup))
                .collect())
        })
        .await
}

/// `keep`: accept the automatic resolution. `restore`: re-apply the losing version as a new edit.
#[tauri::command]
#[specta::specta]
pub async fn sync_conflict_resolve(
    app: AppHandle,
    id: i64,
    action: ConflictAction,
) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).with_unlocked(|v| {
            if action == ConflictAction::Restore {
                v.restore_conflict_loser(id)?;
            }
            v.mark_conflict_reviewed(id)?;
            Ok(())
        })?;
        if action == ConflictAction::Restore {
            sync::local_change(&app);
            // A restored forward rule renames, or stops, where it runs.
            crate::connection::rules_changed(&app);
        } else {
            sync::emit_status(&app);
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use hatoba_core::model::Host;

    use super::*;

    #[tokio::test]
    async fn a_malformed_cloudflare_id_is_refused_by_the_field_that_holds_it() {
        let d1 = |account_id: &str, database_id: &str| SyncConfigInput::D1 {
            account_id: account_id.into(),
            database_id: database_id.into(),
            api_token: "token".into(),
        };
        let account = sync_test(d1("dash.cloudflare.com/abc", "")).await.unwrap();
        assert_eq!(account.error.unwrap().field.as_deref(), Some("account_id"));
        let database = backend_from_input(&d1("abc", "my database")).err().unwrap();
        assert_eq!(database.field.as_deref(), Some("database_id"));
    }

    fn host_with(env: Vec<EnvVar>) -> Option<Item> {
        Some(Item::Host(Host {
            name: "app".into(),
            env,
            ..Host::default()
        }))
    }

    fn host_via(proxy: HostProxy) -> Option<Item> {
        Some(Item::Host(Host {
            name: "app".into(),
            proxy,
            ..Host::default()
        }))
    }

    fn host_behind(jump: Option<&str>) -> Option<Item> {
        Some(Item::Host(Host {
            name: "app".into(),
            jump_host_id: jump.map(str::to_owned),
            ..Host::default()
        }))
    }

    fn row(
        field: &str,
        local: Option<Item>,
        remote: Option<Item>,
        names: &dyn Fn(&str) -> Option<String>,
    ) -> Option<(Option<String>, Option<String>)> {
        conflict_view(&conflict(local, remote), names)
            .fields
            .into_iter()
            .find(|f| f.field == field)
            .map(|f| (f.local, f.remote))
    }

    fn shown(v: &str) -> Option<String> {
        Some(v.to_owned())
    }

    fn conflict(local: Option<Item>, remote: Option<Item>) -> ConflictEntry {
        ConflictEntry {
            id: 1,
            item_id: "h".into(),
            resolution: Resolution::RemoteWins,
            local,
            remote,
            local_deleted: false,
            remote_deleted: false,
            local_updated_at: Some(1),
            remote_updated_at: Some(2),
            created_at: 3,
            reviewed: false,
        }
    }

    #[test]
    fn env_conflicts_show_even_when_the_values_look_alike() {
        // One variable whose value holds ", B=" is not the same as two variables.
        let entry = conflict(
            host_with(vec![EnvVar::new("A", "x, B=y")]),
            host_with(vec![EnvVar::new("A", "x"), EnvVar::new("B", "y")]),
        );
        let view = conflict_view(&entry, &|_| None);
        let env = view
            .fields
            .iter()
            .find(|f| f.field == "env")
            .expect("the env row is shown");
        assert_eq!(env.local.as_deref(), Some(r#"A="x, B=y""#));
        assert_eq!(env.remote.as_deref(), Some(r#"A="x", B="y""#));
    }

    #[test]
    fn proxy_conflicts_compare_the_chosen_proxy_not_its_name() {
        // Two proxies may share a name, and every deleted proxy reads alike.
        let via = |id: &str| {
            host_via(HostProxy::Proxy {
                proxy_id: id.into(),
            })
        };
        let clash = |id: &str| ["a", "b"].contains(&id).then(|| "Clash".to_owned());
        let row = |local, remote| row("proxy", local, remote, &clash);

        assert_eq!(
            row(via("a"), via("b")),
            Some((shown("proxy:Clash"), shown("proxy:Clash")))
        );
        assert_eq!(
            row(via("gone"), via("also-gone")),
            Some((shown("deleted"), shown("deleted")))
        );
        assert_eq!(
            row(via("a"), host_via(HostProxy::DeviceDefault)),
            Some((shown("proxy:Clash"), shown("device_default")))
        );
        assert_eq!(row(via("a"), via("a")), None);
        assert_eq!(row(via("gone"), via("gone")), None);
    }

    #[test]
    fn jump_host_conflicts_compare_the_chosen_host_not_its_name() {
        // Two hosts may share a name, and every deleted jump host reads alike.
        let bastion = |id: &str| ["a", "b"].contains(&id).then(|| "bastion".to_owned());
        let row = |local, remote| row("jump_host", local, remote, &bastion);
        let behind = |id| host_behind(Some(id));

        assert_eq!(
            row(behind("a"), behind("b")),
            Some((shown("host:bastion"), shown("host:bastion")))
        );
        assert_eq!(
            row(behind("gone"), behind("also-gone")),
            Some((shown("deleted"), shown("deleted")))
        );
        assert_eq!(
            row(behind("gone"), host_behind(None)),
            Some((shown("deleted"), None))
        );
        assert_eq!(row(behind("a"), behind("a")), None);
        assert_eq!(row(host_behind(None), host_behind(None)), None);
    }
}
