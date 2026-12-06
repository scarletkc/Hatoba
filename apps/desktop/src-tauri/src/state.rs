//! Process-wide state managed by Tauri. Secrets only ever live here, in Rust (spec §3.2).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use std::time::Instant;

use hatoba_assistant::ai::AiManager;
use hatoba_assistant::dropped::DroppedPaths;
use hatoba_assistant::mcp::McpManager;
use hatoba_core::vault::Vault;
use tauri::{AppHandle, Manager};

use crate::app_proxy::AppProxy;
use crate::cli_access::CliAccess;
use crate::connection::Connections;
use crate::dashboard::Dashboard;
use crate::deploy::Deployments;
use crate::error::{AppError, AppResult};
use crate::local::LocalManager;
use crate::lock::LockPolicy;
use crate::platform::secrets::KeyringStore;
use crate::remote_edit::RemoteEdits;
use crate::ssh::SshManager;
use crate::sync::SyncController;
use crate::telnet::TelnetManager;
use crate::update::Updates;

pub use hatoba_core::sync::SharedVault;

pub struct AppState {
    pub vault: SharedVault,
    pub secrets: Arc<KeyringStore>,
    pub ssh: SshManager,
    pub connections: Connections,
    pub local: LocalManager,
    pub telnet: TelnetManager,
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
    pub mica: bool,
    pub lock_policy: LockPolicy,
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
        let vault = Arc::new(Mutex::new(vault));
        hatoba_assistant::ai::chatgpt::install(&vault);
        Self {
            vault,
            secrets: Arc::new(KeyringStore),
            ssh: SshManager::default(),
            connections: Connections::default(),
            local: LocalManager::default(),
            telnet: TelnetManager::default(),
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
            mica,
            lock_policy: LockPolicy::default(),
            last_activity: Mutex::new(Instant::now()),
        }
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

pub fn state(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

pub async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> AppResult<R> + Send + 'static,
) -> AppResult<R> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal(format!("background task failed: {e}")))?
}
