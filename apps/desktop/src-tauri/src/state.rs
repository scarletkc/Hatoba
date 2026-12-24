//! Process-wide state managed by Tauri. Secrets only ever live here, in Rust (spec §3.2).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use std::time::Instant;

use hatoba_assistant::ai::AiManager;
use hatoba_assistant::dropped::DroppedPaths;
use hatoba_assistant::mcp::McpManager;
use hatoba_core::vault::{Clock, SystemClock, Vault};
use hatoba_serial::SerialSession;
use hatoba_telnet::TelnetSession;
use tauri::{AppHandle, Manager, Runtime};

use crate::app_proxy::AppProxy;
use crate::cli_access::CliAccess;
use crate::connection::Connections;
use crate::dashboard::Dashboard;
use crate::deploy::Deployments;
use crate::device::DeviceManager;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::local::LocalManager;
use crate::lock::LockPolicy;
use crate::platform::secrets::KeyringStore;
use crate::remote_edit::RemoteEdits;
use crate::ssh::SshManager;
use crate::sync::SyncController;
use crate::update::Updates;

pub use hatoba_core::sync::SharedVault;

pub struct AppState {
    pub vault: SharedVault,
    pub secrets: Arc<KeyringStore>,
    pub ssh: SshManager,
    pub connections: Connections,
    pub local: LocalManager,
    pub telnet: DeviceManager<TelnetSession>,
    pub serial: DeviceManager<SerialSession>,
    pub dashboard: Dashboard,
    pub sync: SyncController,
    pub deploy: Deployments,
    pub ai: AiManager,
    pub mcp: McpManager,
    pub dropped: DroppedPaths,
    pub cli: CliAccess,
    pub updates: Updates,
    pub app_proxy: AppProxy,
    pub edits: RemoteEdits,
    /// The user agreed to what quitting ends, so the exit goes through without asking again.
    pub quit_confirmed: AtomicBool,
    pub mica: bool,
    pub lock_policy: LockPolicy,
    unlocked: Arc<AtomicBool>,
    ui_zoom: AtomicU32,
    page_epoch: AtomicU64,
    last_activity: Mutex<Instant>,
}

impl AppState {
    pub fn new(vault: Vault, mica: bool) -> Self {
        // The assistant's background work runs on Tauri's runtime, as the app's own does.
        hatoba_assistant::runtime::set(tauri::async_runtime::handle().inner().clone());
        let mcp = McpManager::default();
        // On macOS, MCP stdio servers get the login shell's PATH, which an app started from the
        // Dock lacks.
        mcp.set_default_path(crate::platform::login_shell::default_path);
        let unlocked = vault.unlocked_flag();
        let ui_zoom = crate::prefs::read(&vault).ok().map_or(100, |p| p.ui_zoom);
        let vault = Arc::new(Mutex::new(vault));
        hatoba_assistant::ai::chatgpt::install(&vault);
        Self {
            vault,
            secrets: Arc::new(KeyringStore),
            ssh: SshManager::default(),
            connections: Connections::default(),
            local: LocalManager::default(),
            telnet: DeviceManager::default(),
            serial: DeviceManager::default(),
            dashboard: Dashboard::default(),
            sync: SyncController::default(),
            deploy: Deployments::default(),
            ai: AiManager::with_mcp(mcp.clone()),
            mcp,
            dropped: DroppedPaths::default(),
            cli: CliAccess::default(),
            updates: Updates::default(),
            app_proxy: AppProxy::default(),
            edits: RemoteEdits::default(),
            quit_confirmed: AtomicBool::new(false),
            mica,
            lock_policy: LockPolicy::default(),
            unlocked,
            ui_zoom: AtomicU32::new(ui_zoom),
            page_epoch: AtomicU64::new(0),
            last_activity: Mutex::new(Instant::now()),
        }
    }

    pub fn close_device_tabs(&self) {
        self.telnet.close_all();
        self.serial.close_all();
    }

    /// Locks the vault mutex. Poisoning only happens after a panic while holding it; the vault's
    /// own invariants are transactional, so recovering the guard is safe.
    pub fn vault(&self) -> MutexGuard<'_, Vault> {
        self.vault.lock_unpoisoned()
    }

    pub(crate) fn require_unlocked(&self) -> AppResult<MutexGuard<'_, Vault>> {
        let vault = self.vault();
        if !vault.is_unlocked() {
            return Err(AppError::locked());
        }
        Ok(vault)
    }

    pub fn with_unlocked<R>(&self, f: impl FnOnce(&mut Vault) -> AppResult<R>) -> AppResult<R> {
        let mut vault = self.require_unlocked()?;
        f(&mut vault)
    }

    pub async fn vault_blocking<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Vault) -> AppResult<R> + Send + 'static,
    ) -> AppResult<R> {
        let vault = Arc::clone(&self.vault);
        blocking(move || {
            let mut guard = vault.lock_unpoisoned();
            f(&mut guard)
        })
        .await
    }

    pub async fn with_unlocked_blocking<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Vault) -> AppResult<R> + Send + 'static,
    ) -> AppResult<R> {
        self.vault_blocking(move |v| {
            if !v.is_unlocked() {
                return Err(AppError::locked());
            }
            f(v)
        })
        .await
    }

    /// Lock-free check for window events on the main thread.
    pub fn is_unlocked(&self) -> bool {
        self.unlocked.load(Ordering::Acquire)
    }

    /// Without the vault's mutex, which a slow vault operation can hold: what does not read the
    /// vault, such as keystrokes, does not wait behind it.
    pub(crate) fn check_unlocked(&self) -> AppResult<()> {
        if self.is_unlocked() {
            Ok(())
        } else {
            Err(AppError::locked())
        }
    }

    /// Bumped at each reload, for what a page started to tell that the page is gone: an open in
    /// flight during the reload registers its session after the teardown took the others.
    pub(crate) fn page_epoch(&self) -> u64 {
        self.page_epoch.load(Ordering::SeqCst)
    }

    pub(crate) fn bump_page_epoch(&self) {
        self.page_epoch.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn check_page_epoch(&self, epoch: u64) -> AppResult<()> {
        if self.page_epoch() == epoch {
            Ok(())
        } else {
            Err(AppError::new(
                ErrorCode::Cancelled,
                "window reloaded before the session finished opening",
            ))
        }
    }

    /// Cached device-local zoom preference so window events never lock the vault mutex.
    /// `prefs_save` writes both; every other writer of the local prefs keeps the stored `ui_zoom`.
    pub fn ui_zoom(&self) -> u32 {
        self.ui_zoom.load(Ordering::Relaxed)
    }

    pub fn set_ui_zoom(&self, percent: u32) {
        self.ui_zoom.store(percent, Ordering::Relaxed);
    }

    pub fn touch_activity(&self) {
        *self.last_activity.lock_unpoisoned() = Instant::now();
    }

    pub fn idle_for(&self) -> std::time::Duration {
        self.last_activity.lock_unpoisoned().elapsed()
    }
}

pub(crate) trait MutexExt<T: ?Sized> {
    fn lock_unpoisoned(&self) -> MutexGuard<'_, T>;
}

impl<T: ?Sized> MutexExt<T> for Mutex<T> {
    fn lock_unpoisoned(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn state<R: Runtime>(app: &AppHandle<R>) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

pub fn now_ms() -> i64 {
    SystemClock.now_ms()
}

pub async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> AppResult<R> + Send + 'static,
) -> AppResult<R> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal(format!("background task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use hatoba_core::{KdfParams, Vault};

    use super::*;
    use crate::error::ErrorCode;

    const PW: &str = "correct horse battery staple";

    #[test]
    fn atomics_read_without_waiting_for_the_vault_mutex() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault.set_local_prefs(r#"{"ui_zoom":125}"#).unwrap();
        let state = AppState::new(vault, false);

        // Hold the vault mutex on the current thread while reading both atomics.
        {
            let mut guard = state.vault();
            assert!(!state.is_unlocked());
            assert_eq!(state.ui_zoom(), 125);

            guard
                .create_with_params(PW, KdfParams::for_tests())
                .unwrap();
            assert!(state.is_unlocked());

            state.set_ui_zoom(150);
            assert_eq!(state.ui_zoom(), 150);

            guard.lock();
            assert!(!state.is_unlocked());
        }
    }

    #[tokio::test]
    async fn blocking_helpers_run_off_the_caller_thread_and_check_lock_state() {
        let vault = Vault::open_in_memory().unwrap();
        let state = AppState::new(vault, false);

        let err = state.with_unlocked_blocking(|_| Ok(())).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Locked);

        let caller = std::thread::current().id();
        let worker = state
            .vault_blocking(|v| {
                v.create_with_params(PW, KdfParams::for_tests())?;
                Ok(std::thread::current().id())
            })
            .await
            .unwrap();
        assert_ne!(worker, caller);
        assert!(state.is_unlocked());

        let unlocked_worker = state
            .with_unlocked_blocking(|v| {
                assert!(v.is_unlocked());
                Ok(std::thread::current().id())
            })
            .await
            .unwrap();
        assert_ne!(unlocked_worker, caller);
    }
}
