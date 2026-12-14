use std::sync::Arc;

use hatoba_core::platform::{SecretStore, secret_keys};
use hatoba_core::sync::{SyncConfig, flows, save_session};
use hatoba_core::vault::Vault;
use hatoba_core::{PinStatus, VaultStatusInfo};
use tauri::{AppHandle, State};
use zeroize::Zeroizing;

use crate::commands::settings::adopt_legacy_prefs_after_unlock;
use crate::commands::sync::{backend_from_input, persist};
use crate::dto::{LockReason, SyncConfigInput, SyncKind, VaultState, VaultStatus};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::platform::biometric;
use crate::state::{AppState, blocking};
use crate::{lock, sync};

/// The one requirement a new master password has; a weak one only gets a warning.
const MIN_PASSWORD_CHARS: usize = 8;

const MIN_PIN_CHARS: usize = 4;

fn check_new_password(field: &str, password: &str) -> AppResult<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(AppError::invalid(
            field,
            format!("the master password must have at least {MIN_PASSWORD_CHARS} characters"),
        ));
    }
    Ok(())
}

fn check_new_pin(pin: &str) -> AppResult<()> {
    if pin.chars().count() < MIN_PIN_CHARS {
        return Err(AppError::invalid(
            "pin",
            format!("the PIN must have at least {MIN_PIN_CHARS} characters"),
        ));
    }
    Ok(())
}

/// Serializes writes and deletes of `PIN_VAULT_KEY` so a background refresh from `after_unlock`
/// cannot restore a copy that was removed meanwhile. Always acquired before the vault lock.
static PIN_STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A PIN that works after a restart keeps the vault key it wraps in the OS credential store.
/// Written again after every unlock, since the last wrong PIN removes it there.
fn keep_pin_for_restart(state: &AppState) {
    {
        let vault = state.vault();
        if !vault.pin_status().persist || vault.pin_wrapped_key().is_none() {
            return;
        }
    }
    let vault = Arc::clone(&state.vault);
    let secrets = Arc::clone(&state.secrets);
    // Writing to the OS credential store does not affect this session's unlock, so keep it off
    // the unlock command's critical path. Re-read under `PIN_STORE_LOCK` so a concurrent
    // `forget_stored_pin` or lock cannot be undone by a late write.
    tokio::task::spawn_blocking(move || {
        let _guard = PIN_STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let wrapped = {
            let v = vault.lock().unwrap_or_else(|e| e.into_inner());
            if !v.is_unlocked() || !v.pin_status().persist {
                return;
            }
            v.pin_wrapped_key()
        };
        if let Some(wrapped) = wrapped
            && let Err(e) = secrets.set(secret_keys::PIN_VAULT_KEY, &wrapped)
        {
            tracing::warn!("could not keep the PIN for after a restart: {e}");
        }
    });
}

/// Removes the PIN's copy in the OS credential store. A copy left behind is harmless: it is read
/// only while the PIN is kept for after a restart, and setting that writes it again.
pub(crate) fn forget_stored_pin(state: &AppState) {
    let _guard = PIN_STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = state.secrets.delete(secret_keys::PIN_VAULT_KEY) {
        tracing::warn!("could not remove the PIN kept for after a restart: {e}");
    }
}

fn after_unlock(app: &AppHandle, state: &AppState) {
    // Only when sync is off; otherwise `sync::run_round` does it after pulling.
    if let Err(e) = state.with_unlocked(adopt_legacy_prefs_after_unlock) {
        tracing::warn!(
            "could not move the terminal prefs into the synced settings: {}",
            e.detail
        );
    }
    keep_pin_for_restart(state);
    lock::refresh_policy(state);
    state.touch_activity();
    // Before a sync pull can change a host.
    if let Err(e) = state.with_unlocked(|v| {
        state.connections.restamp(v);
        Ok(())
    }) {
        tracing::debug!("connections not stamped again: {}", e.detail);
    }
    // Editing goes on, after asking about saves that did not upload.
    state.edits.unlock();
    // Before sync connects.
    crate::app_proxy::refresh(app);
    sync::on_unlock(app);
    // Message parts of conversations deleted while this device added to them (§13.7), and orphaned
    // file snapshots; housekeeping runs in the background so unlocking does not wait on it.
    let sweep_app = app.clone();
    tokio::task::spawn_blocking(move || {
        let st = crate::state::state(&sweep_app);
        match st.with_unlocked(|v| Ok(v.ai_sweep_orphaned_parts()?)) {
            Ok(0) => {}
            Ok(parts) => tracing::info!(parts, "deleted message parts of deleted conversations"),
            Err(e) if e.code == ErrorCode::Locked => {}
            Err(e) => tracing::warn!("could not delete orphaned message parts: {}", e.detail),
        }
    });
}

// Runs off the main thread: probing biometrics waits on the platform (Windows Hello answers
// asynchronously), and a PIN kept for after a restart is looked up in the OS credential store.
#[tauri::command]
#[specta::specta]
pub async fn vault_status(app: AppHandle) -> VaultStatus {
    tokio::task::spawn_blocking(move || read_status(&app))
        .await
        .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
}

/// What the status takes from the vault, read under its lock in one go.
struct LocalStatus {
    info: VaultStatusInfo,
    pin: PinStatus,
    sync_kind: SyncKind,
}

impl LocalStatus {
    fn read(vault: &Vault) -> Self {
        let sync_kind = match vault.sync_config().ok().flatten() {
            None => SyncKind::None,
            Some(SyncConfig::Worker { .. }) => SyncKind::Worker,
            Some(SyncConfig::D1 { .. }) => SyncKind::D1,
        };
        Self {
            info: vault.status(),
            pin: vault.pin_status(),
            sync_kind,
        }
    }
}

fn read_status(app: &AppHandle) -> VaultStatus {
    let state = crate::state::state(app);
    // The vault lock is released before the platform is asked anything. The OS credential store
    // and the biometric enrolment are written outside that lock anyway.
    let local = LocalStatus::read(&state.vault());
    status_from(
        local,
        biometric::available(),
        || biometric::enrolled(app, state.secrets.as_ref()),
        || {
            state
                .secrets
                .get(secret_keys::PIN_VAULT_KEY)
                .ok()
                .flatten()
                .is_some()
        },
    )
}

/// `enrolled` and `pin_stored` are asked at most once, and only when the vault's own state leaves
/// the answer open.
fn status_from(
    local: LocalStatus,
    biometric_available: bool,
    enrolled: impl FnOnce() -> bool,
    pin_stored: impl FnOnce() -> bool,
) -> VaultStatus {
    let LocalStatus {
        info,
        pin,
        sync_kind,
    } = local;
    // After a restart, a PIN kept for that unlocks with its copy in the OS credential store. A PIN
    // out of attempts does not, even when that copy is still there.
    let pin_unlock = info.initialized
        && pin.enabled
        && !pin.exhausted
        && (pin.armed || (pin.persist && pin_stored()));
    VaultStatus {
        state: if !info.initialized {
            VaultState::Uninitialized
        } else if info.unlocked {
            VaultState::Unlocked
        } else {
            VaultState::Locked
        },
        failed_attempts: info.failed_attempts,
        retry_at: info.retry_at,
        sync_kind,
        biometric_available,
        biometric_enabled: info.initialized && biometric_available && enrolled(),
        pin_enabled: pin.enabled,
        pin_persist: pin.persist,
        pin_unlock,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn vault_create(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> AppResult<String> {
    check_new_password("password", &password)?;
    let password = Zeroizing::new(password);
    let vault = state.vault.clone();
    let code = blocking(move || {
        Ok(vault
            .lock()
            .map_err(|_| AppError::internal("vault poisoned"))?
            .create(&password)?)
    })
    .await?;
    after_unlock(&app, &state);
    Ok(code.to_string())
}

/// Wrong passwords are throttled with increasing delays (persisted).
#[tauri::command]
#[specta::specta]
pub async fn vault_unlock(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> AppResult<()> {
    let password = Zeroizing::new(password);
    let vault = state.vault.clone();
    blocking(move || {
        Ok(vault
            .lock()
            .map_err(|_| AppError::internal("vault poisoned"))?
            .unlock(&password)?)
    })
    .await?;
    after_unlock(&app, &state);
    Ok(())
}

/// An enrolment that no longer opens, or that holds another vault's key, is removed, so the switch
/// reads off and the lock screen stops offering it.
#[tauri::command]
#[specta::specta]
pub async fn vault_unlock_biometric(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let unlocked = match biometric::unlock(&app, state.secrets.as_ref()).await {
        Ok(key) => {
            let vault = state.vault.clone();
            blocking(move || {
                vault
                    .lock()
                    .map_err(|_| AppError::internal("vault poisoned"))?
                    .unlock_with_vault_key(key)
                    .map_err(|e| match e {
                        hatoba_core::Error::WrongVaultKey => AppError::new(
                            ErrorCode::BiometricStale,
                            "biometric unlock holds another vault's key",
                        ),
                        e => e.into(),
                    })
            })
            .await
        }
        Err(e) => Err(e),
    };
    if let Err(e) = &unlocked
        && e.code == ErrorCode::BiometricStale
        && let Err(r) = biometric::remove(&app, state.secrets.as_ref())
    {
        tracing::warn!("could not remove the stale biometric unlock: {}", r.detail);
    }
    unlocked?;
    after_unlock(&app, &state);
    Ok(())
}

/// After a restart, a PIN kept for that unwraps its copy in the OS credential store, which the last
/// wrong PIN removes.
#[tauri::command]
#[specta::specta]
pub async fn vault_unlock_pin(
    app: AppHandle,
    state: State<'_, AppState>,
    pin: String,
) -> AppResult<()> {
    let pin = Zeroizing::new(pin);
    let stored = if state.vault().pin_status().persist {
        state.secrets.get(secret_keys::PIN_VAULT_KEY)?
    } else {
        None
    };
    let vault = state.vault.clone();
    let result = blocking(move || {
        Ok(vault
            .lock()
            .map_err(|_| AppError::internal("vault poisoned"))?
            .unlock_with_pin(&pin, stored.as_deref().map(String::as_str))?)
    })
    .await;
    // The copy goes with the last wrong PIN, or later if removing it failed then.
    if let Err(e) = &result
        && (e.code == ErrorCode::PinUnavailable
            || (e.code == ErrorCode::WrongPin && e.attempts_left == Some(0)))
    {
        forget_stored_pin(&state);
    }
    result?;
    after_unlock(&app, &state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn vault_lock(app: AppHandle) {
    lock::lock_vault(&app, LockReason::Manual).await;
}

#[tauri::command]
#[specta::specta]
pub async fn vault_verify_password(
    state: State<'_, AppState>,
    password: String,
) -> AppResult<bool> {
    let password = Zeroizing::new(password);
    let vault = state.vault.clone();
    blocking(move || {
        Ok(vault
            .lock()
            .map_err(|_| AppError::internal("vault poisoned"))?
            .verify_password(&password)?)
    })
    .await
}

/// Re-wraps only the vault key (no item is re-encrypted); with sync, the server copy is updated
/// atomically and other devices' sessions are revoked.
#[tauri::command]
#[specta::specta]
pub async fn vault_change_password(
    app: AppHandle,
    state: State<'_, AppState>,
    current: String,
    next: String,
) -> AppResult<()> {
    check_new_password("next", &next)?;
    match state.sync.backend() {
        Some(backend) => {
            flows::change_password_remote(&state.vault, backend.as_ref(), &current, &next).await?
        }
        None if state.sync_configured() => {
            return Err(AppError::new(
                ErrorCode::SyncOffline,
                "sync must be reachable to change the master password",
            ));
        }
        None => {
            let (cur, new) = (Zeroizing::new(current), Zeroizing::new(next));
            let vault = state.vault.clone();
            blocking(move || {
                vault
                    .lock()
                    .map_err(|_| AppError::internal("vault poisoned"))?
                    .change_password(&cur, &new)?;
                Ok(())
            })
            .await?;
        }
    }
    // Biometric and PIN unlock wrap the vault key, which did not change, so they stay valid.
    sync::emit_status(&app);
    Ok(())
}

/// Works offline when sync is off.
#[tauri::command]
#[specta::specta]
pub async fn vault_recover(
    app: AppHandle,
    state: State<'_, AppState>,
    recovery_code: String,
    new_password: String,
) -> AppResult<()> {
    check_new_password("new_password", &new_password)?;
    let config = state.vault().sync_config()?;
    match config {
        Some(cfg) => {
            let backend = sync::backend_for(&cfg, state.secrets.as_ref())?;
            let session = flows::recover_remote(
                &state.vault,
                backend.as_ref(),
                &recovery_code,
                &new_password,
                sync::device_info(),
            )
            .await?;
            save_session(state.secrets.as_ref(), &session)?;
        }
        None => {
            let (code, pw) = (Zeroizing::new(recovery_code), Zeroizing::new(new_password));
            let vault = state.vault.clone();
            blocking(move || {
                vault
                    .lock()
                    .map_err(|_| AppError::internal("vault poisoned"))?
                    .recover(&code, &pw)?;
                Ok(())
            })
            .await?;
        }
    }
    after_unlock(&app, &state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn vault_restore_from_cloud(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SyncConfigInput,
    password: String,
) -> AppResult<()> {
    let (cfg, backend) = backend_from_input(&config)?;
    let session = flows::restore_from_cloud(
        &state.vault,
        backend.as_ref(),
        &password,
        sync::device_info(),
        &cfg,
    )
    .await?;
    persist(&state, &cfg, &config, &session)?;
    state.sync.set_backend(Some(Arc::clone(&backend)));
    // The first pull is an ordinary round: if it fails, the sync status shows why and the
    // scheduler resumes from the saved cursor, so the restore itself has succeeded.
    let _ = sync::run_round(&app).await;
    after_unlock(&app, &state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn vault_export_backup(state: State<'_, AppState>, path: String) -> AppResult<()> {
    state
        .with_unlocked_blocking(move |v| Ok(v.export_backup(std::path::Path::new(&path))?))
        .await
}

/// The old one stops working everywhere once synced.
#[tauri::command]
#[specta::specta]
pub async fn vault_rotate_recovery(
    state: State<'_, AppState>,
    password: String,
) -> AppResult<String> {
    let code = match state.sync.backend() {
        Some(backend) => {
            flows::rotate_recovery_remote(&state.vault, backend.as_ref(), &password).await?
        }
        None if state.sync_configured() => {
            return Err(AppError::new(
                ErrorCode::SyncOffline,
                "sync must be reachable to create a new recovery code",
            ));
        }
        None => {
            let pw = Zeroizing::new(password);
            let vault = state.vault.clone();
            blocking(move || {
                Ok(vault
                    .lock()
                    .map_err(|_| AppError::internal("vault poisoned"))?
                    .rotate_recovery(&pw)?
                    .0)
            })
            .await?
        }
    };
    Ok(code.to_string())
}

/// Requires the master password as a fresh confirmation.
#[tauri::command]
#[specta::specta]
pub async fn biometric_enable(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> AppResult<()> {
    if !vault_verify_password(state.clone(), password).await? {
        return Err(AppError::new(
            ErrorCode::WrongPassword,
            "wrong master password",
        ));
    }
    let key = state.with_unlocked(|v| Ok(v.vault_key_copy()?))?;
    biometric::enroll(&app, state.secrets.as_ref(), &key).await
}

#[tauri::command]
#[specta::specta]
pub async fn biometric_disable(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let secrets = Arc::clone(&state.secrets);
    blocking(move || biometric::remove(&app, secrets.as_ref())).await
}

/// Requires the master password as a fresh confirmation, like Windows Hello. A new PIN needs the
/// master password after a restart until [`pin_set_persist`] says otherwise, so setting it needs
/// nothing from the OS credential store.
#[tauri::command]
#[specta::specta]
pub async fn pin_enable(
    state: State<'_, AppState>,
    password: String,
    pin: String,
) -> AppResult<()> {
    check_new_pin(&pin)?;
    if !vault_verify_password(state.clone(), password).await? {
        return Err(AppError::new(
            ErrorCode::WrongPassword,
            "wrong master password",
        ));
    }
    let pin = Zeroizing::new(pin);
    let vault = state.vault.clone();
    blocking(move || {
        vault
            .lock()
            .map_err(|_| AppError::internal("vault poisoned"))?
            .set_pin(&pin, false)?;
        Ok(())
    })
    .await?;
    // A copy kept for an earlier PIN no longer opens.
    forget_stored_pin(&state);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn pin_disable(app: AppHandle) -> AppResult<()> {
    blocking(move || {
        let state = crate::state::state(&app);
        state.vault().clear_pin()?;
        forget_stored_pin(&state);
        Ok(())
    })
    .await
}

/// On, the vault key it wraps goes to the OS credential store; off, it is removed there.
#[tauri::command]
#[specta::specta]
pub async fn pin_set_persist(app: AppHandle, persist: bool) -> AppResult<()> {
    blocking(move || {
        let state = crate::state::state(&app);
        let wrapped = state.vault().set_pin_persist(persist)?;
        match wrapped {
            Some(wrapped) => {
                let _guard = PIN_STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                if let Err(e) = state.secrets.set(secret_keys::PIN_VAULT_KEY, &wrapped) {
                    drop(_guard);
                    if let Err(undo) = state.vault().set_pin_persist(false) {
                        tracing::warn!(
                            "could not record that the PIN needs the master password after a restart: {undo}"
                        );
                    }
                    return Err(e.into());
                }
            }
            None => forget_stored_pin(&state),
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_master_password_needs_eight_characters() {
        let err = check_new_password("next", &"x".repeat(MIN_PASSWORD_CHARS - 1)).unwrap_err();
        assert_eq!(
            (err.code, err.field.as_deref()),
            (ErrorCode::InvalidInput, Some("next"))
        );
        assert!(check_new_password("next", &"x".repeat(MIN_PASSWORD_CHARS)).is_ok());
        assert!(check_new_password("password", &"日".repeat(MIN_PASSWORD_CHARS)).is_ok());
        assert!(check_new_password("password", &"日".repeat(MIN_PASSWORD_CHARS - 1)).is_err());
    }

    #[test]
    fn a_pin_needs_four_characters_of_any_kind() {
        let err = check_new_pin("123").unwrap_err();
        assert_eq!(
            (err.code, err.field.as_deref()),
            (ErrorCode::InvalidInput, Some("pin"))
        );
        assert!(check_new_pin("1234").is_ok());
        assert!(check_new_pin("a$c9").is_ok());
        assert!(check_new_pin("日本語ん").is_ok());
    }

    fn locked(pin: PinStatus) -> LocalStatus {
        LocalStatus {
            info: VaultStatusInfo {
                initialized: true,
                unlocked: false,
                failed_attempts: 0,
                retry_at: None,
            },
            pin,
            sync_kind: SyncKind::None,
        }
    }

    fn not_asked() -> bool {
        panic!("the platform was asked although the vault state settles the answer")
    }

    /// A probe that records being asked, for the cases where it has to be.
    fn probe(answer: bool, asked: &std::cell::Cell<u32>) -> impl FnOnce() -> bool + '_ {
        move || {
            asked.set(asked.get() + 1);
            answer
        }
    }

    #[test]
    fn a_vault_not_created_yet_asks_only_whether_biometrics_exist() {
        let local = LocalStatus {
            info: VaultStatusInfo {
                initialized: false,
                unlocked: false,
                failed_attempts: 0,
                retry_at: None,
            },
            pin: PinStatus::default(),
            sync_kind: SyncKind::None,
        };
        let status = status_from(local, true, not_asked, not_asked);
        assert_eq!(status.state, VaultState::Uninitialized);
        assert!(status.biometric_available);
        assert!(!status.biometric_enabled);
        assert!(!status.pin_unlock);
    }

    #[test]
    fn without_windows_hello_or_touch_id_the_enrolment_is_not_read() {
        // Also what a cancelled or failed Windows Hello support check gives.
        let status = status_from(locked(PinStatus::default()), false, not_asked, not_asked);
        assert!(!status.biometric_available);
        assert!(!status.biometric_enabled);
    }

    #[test]
    fn biometrics_count_as_enabled_only_with_an_enrolment() {
        let asked = std::cell::Cell::new(0);
        let status = status_from(
            locked(PinStatus::default()),
            true,
            probe(true, &asked),
            not_asked,
        );
        assert!(status.biometric_available && status.biometric_enabled);
        let status = status_from(
            locked(PinStatus::default()),
            true,
            probe(false, &asked),
            not_asked,
        );
        assert!(status.biometric_available && !status.biometric_enabled);
        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn a_pin_kept_for_a_restart_unlocks_only_with_its_stored_copy() {
        let pin = PinStatus {
            enabled: true,
            persist: true,
            armed: false,
            exhausted: false,
        };
        let asked = std::cell::Cell::new(0);
        let status = status_from(locked(pin), false, not_asked, probe(true, &asked));
        assert!(status.pin_enabled && status.pin_persist && status.pin_unlock);
        let status = status_from(locked(pin), false, not_asked, probe(false, &asked));
        assert!(status.pin_enabled && !status.pin_unlock);
        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn an_armed_pin_unlocks_without_reading_the_credential_store() {
        for persist in [false, true] {
            let pin = PinStatus {
                enabled: true,
                persist,
                armed: true,
                exhausted: false,
            };
            assert!(status_from(locked(pin), false, not_asked, not_asked).pin_unlock);
        }
    }

    #[test]
    fn a_pin_out_of_attempts_does_not_unlock_even_with_a_stored_copy() {
        let pin = PinStatus {
            enabled: true,
            persist: true,
            armed: true,
            exhausted: true,
        };
        let status = status_from(locked(pin), false, not_asked, not_asked);
        assert!(status.pin_enabled && !status.pin_unlock);
    }

    #[test]
    fn a_pin_not_kept_for_a_restart_needs_the_master_password_first() {
        let pin = PinStatus {
            enabled: true,
            persist: false,
            armed: false,
            exhausted: false,
        };
        assert!(!status_from(locked(pin), false, not_asked, not_asked).pin_unlock);
    }

    #[test]
    fn the_vault_state_and_throttle_pass_through() {
        let mut local = locked(PinStatus::default());
        local.info.failed_attempts = 3;
        local.info.retry_at = Some(1_700_000_000_000);
        local.sync_kind = SyncKind::D1;
        let status = status_from(local, false, not_asked, not_asked);
        assert_eq!(status.state, VaultState::Locked);
        assert_eq!(
            (status.failed_attempts, status.retry_at, status.sync_kind),
            (3, Some(1_700_000_000_000), SyncKind::D1)
        );
        let mut local = locked(PinStatus::default());
        local.info.unlocked = true;
        assert_eq!(
            status_from(local, false, not_asked, not_asked).state,
            VaultState::Unlocked
        );
    }
}
