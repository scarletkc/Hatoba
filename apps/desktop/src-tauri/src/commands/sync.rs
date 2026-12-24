use std::sync::Arc;
use std::time::Instant;

use hatoba_core::model::Item;
use hatoba_core::platform::{SecretStore, secret_keys};
use hatoba_core::sync::{
    D1Backend, SyncBackend, SyncConfig, WorkerBackend, clear_session, d1, flows, save_session,
};
use tauri::{AppHandle, State};

use tauri_specta::Event;

use crate::conflict_view::conflict_view;
use crate::dto::{
    ChangeScope, ConflictAction, ConflictView, D1Database, DeviceView, ItemType, LockReason,
    SyncConfigInput, SyncStatus, SyncTestResult, VaultLockedEvent,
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
    sync::set_up(&app);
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
    sync::items_changed(app, ChangeScope::All);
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
pub async fn sync_set_auto(app: AppHandle, enabled: bool) -> AppResult<()> {
    blocking(move || {
        crate::state::state(&app).vault().set_sync_auto(enabled)?;
        sync::emit_status(&app);
        if enabled {
            // What was edited while it was off.
            sync::trigger(&app, Trigger::Manual);
        }
        Ok(())
    })
    .await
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

#[tauri::command]
#[specta::specta]
pub async fn sync_conflicts(state: State<'_, AppState>) -> AppResult<Vec<ConflictView>> {
    state
        .with_unlocked_blocking(|v| {
            Ok(v.conflicts(true)?
                .iter()
                .map(|c| conflict_view(c, v))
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
            sync::items_changed(&app, ChangeScope::All);
            sync::trigger(&app, Trigger::LocalChange);
        } else {
            sync::emit_status(&app);
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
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
}
