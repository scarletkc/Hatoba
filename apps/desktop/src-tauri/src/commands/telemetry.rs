use tauri::{AppHandle, State};

use crate::dto::TelemetryLocale;
use crate::error::AppResult;
use crate::state::AppState;
use crate::telemetry::{self, UsedFeature};

/// For what only the page knows was used.
#[tauri::command]
#[specta::specta]
pub fn telemetry_used(state: State<'_, AppState>, feature: UsedFeature) {
    telemetry::used(&state, feature);
}

/// `provider` is a template's brand, or `other`.
#[tauri::command]
#[specta::specta]
pub fn telemetry_ai_used(state: State<'_, AppState>, provider: String) {
    telemetry::ai_used(&state, provider);
}

/// Sends today's usage statistics, unless they are off or have gone out.
#[tauri::command]
#[specta::specta]
pub async fn telemetry_report(app: AppHandle, locale: TelemetryLocale) -> AppResult<()> {
    telemetry::report(&app, locale).await
}

/// The next report as JSON.
#[tauri::command]
#[specta::specta]
pub async fn telemetry_preview(app: AppHandle, locale: TelemetryLocale) -> AppResult<String> {
    telemetry::preview(&app, locale).await
}
