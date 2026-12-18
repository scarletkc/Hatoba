//! Skill text reaches the model as instructions, so it is never logged.

use std::path::Path;

use hatoba_ai::skills::{self, SkillError};
use hatoba_assistant::skills::{
    builtin_view, import_skill, package_of, preview, read_source, save_skill, set_skill_enabled,
    skill_detail, skill_view,
};
use tauri::{AppHandle, State};

use crate::dto::{BuiltinSkillView, SkillDetail, SkillImportPreview, SkillInput, SkillView};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, blocking};
use crate::sync;

#[tauri::command]
#[specta::specta]
pub async fn skills_list(state: State<'_, AppState>) -> AppResult<Vec<SkillView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut list: Vec<SkillView> = v
                .skills()
                .iter()
                .map(|(id, s)| skill_view(v, id, s))
                .collect();
            list.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            Ok(list)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn skill_get(state: State<'_, AppState>, id: String) -> AppResult<SkillDetail> {
    state
        .with_unlocked_blocking(move |v| skill_detail(v, &id))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn skill_builtin_get(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<BuiltinSkillView> {
    let version = app.package_info().version.to_string();
    state
        .with_unlocked_blocking(move |v| Ok(builtin_view(v, &version)))
        .await
}

/// Rejects with `invalid_input` naming the field.
#[tauri::command]
#[specta::specta]
pub async fn skill_save(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SkillInput,
) -> AppResult<SkillView> {
    let view = state
        .with_unlocked_blocking(move |v| save_skill(v, &input))
        .await?;
    tracing::info!(skill_id = %view.id, files = view.files.len(), "skill saved");
    sync::local_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn skill_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> AppResult<()> {
    let delete_id = id.clone();
    state
        .with_unlocked_blocking(move |v| Ok(v.skill_delete(&delete_id)?))
        .await?;
    tracing::info!(skill_id = %id, "skill deleted");
    sync::local_change(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn skill_set_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> AppResult<()> {
    state
        .with_unlocked_blocking(move |v| set_skill_enabled(v, &id, enabled))
        .await?;
    sync::local_change(&app);
    Ok(())
}

/// Nothing is saved.
#[tauri::command]
#[specta::specta]
pub async fn skill_import_preview(
    state: State<'_, AppState>,
    path: String,
) -> AppResult<SkillImportPreview> {
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    let import = blocking(move || read_source(Path::new(&path))).await?;
    state
        .with_unlocked_blocking(move |v| Ok(preview(v, &import)))
        .await
}

/// `replace_id` replaces that skill; `rename` saves it under a new name.
#[tauri::command]
#[specta::specta]
pub async fn skill_import(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    replace_id: Option<String>,
    rename: Option<String>,
) -> AppResult<SkillView> {
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    let import = blocking(move || read_source(Path::new(&path))).await?;
    let view = state
        .with_unlocked_blocking(move |v| {
            import_skill(v, import, replace_id.as_deref(), rename.as_deref())
        })
        .await?;
    tracing::info!(skill_id = %view.id, files = view.files.len(), "skill imported");
    sync::local_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn skill_export(state: State<'_, AppState>, id: String, path: String) -> AppResult<()> {
    let export_id = id.clone();
    let pkg = state
        .with_unlocked_blocking(move |v| package_of(v, &export_id))
        .await?;
    blocking(move || {
        skills::write_zip(&pkg, Path::new(&path)).map_err(|e| match e {
            SkillError::Io(_) => AppError::io("the .zip file could not be written"),
            SkillError::Zip(detail) => AppError::invalid("id", detail),
        })
    })
    .await?;
    tracing::info!(skill_id = %id, "skill exported");
    Ok(())
}
