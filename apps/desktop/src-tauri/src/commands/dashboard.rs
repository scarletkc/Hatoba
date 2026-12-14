use std::sync::Arc;

use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::dto::DashboardEvent;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// In place of the page's earlier watch. Hosts both watches read keep their connections.
#[tauri::command]
#[specta::specta]
pub fn dashboard_watch(
    app: AppHandle,
    state: State<'_, AppState>,
    host_ids: Vec<String>,
    interval_secs: u32,
    channel: Channel<DashboardEvent>,
) -> AppResult<u64> {
    // Sync and lock-free, so watches replace each other in the order the page asked for them.
    // Waiting on the vault mutex could let an older watch finish last and outlive the unwatch.
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    let sink = Arc::new(move |event| channel.send(event).is_ok());
    Ok(state.dashboard.watch(&app, &host_ids, interval_secs, sink))
}

/// The connections close a minute later unless the page watches their hosts again.
#[tauri::command]
#[specta::specta]
pub fn dashboard_unwatch(state: State<'_, AppState>, watch_id: u64) {
    state.dashboard.unwatch(watch_id);
}

#[tauri::command]
#[specta::specta]
pub fn dashboard_retry(state: State<'_, AppState>, host_id: String) {
    state.dashboard.retry(&host_id);
}
