use hatoba_assistant::ai::memory;
use hatoba_core::model::{AiMemory, Item};
use tauri::{AppHandle, State};

use crate::dto::{AiMemoryInput, AiMemoryView};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::sync;

fn view(id: String, m: AiMemory) -> AiMemoryView {
    AiMemoryView {
        id,
        name: m.name,
        description: m.description,
        content: m.content,
        host_id: m.host_id,
        local: m.local,
        updated_at: m.updated_at,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn ai_memories_list(state: State<'_, AppState>) -> AppResult<Vec<AiMemoryView>> {
    state
        .with_unlocked_blocking(|v| {
            Ok(v.ai_memories()
                .into_iter()
                .map(|(id, m)| view(id, m))
                .collect())
        })
        .await
}

/// Saves a memory in the scope the input names, a saved host's that exists (or the deleted host
/// the edited memory already belongs to) or a computer's: `id` replaces that one, which moves it
/// there when it was elsewhere, together with the others of its name there when the edit keeps
/// both ([`memory::edited`]); none adds one.
#[tauri::command]
#[specta::specta]
pub async fn ai_memory_save(
    app: AppHandle,
    state: State<'_, AppState>,
    input: AiMemoryInput,
) -> AppResult<AiMemoryView> {
    let saved = state
        .with_unlocked_blocking(move |v| {
            let kept = |host_id: &str| {
                input
                    .id
                    .as_deref()
                    .and_then(|id| v.get(id))
                    .and_then(Item::as_ai_memory)
                    .is_some_and(|m| m.host_id.as_deref() == Some(host_id))
            };
            // A Telnet host takes host memories too.
            let saved = |host_id: &str| {
                v.get(host_id)
                    .is_some_and(|i| i.as_host().is_some() || i.as_telnet_host().is_some())
            };
            if let Some(host_id) = &input.host_id
                && !saved(host_id)
                && !kept(host_id)
            {
                return Err(AppError::not_found("host"));
            }
            let local = input.local.as_deref().filter(|d| !d.trim().is_empty());
            let scope = memory::Scope::new(input.host_id.as_deref(), local);
            let ids = match &input.id {
                Some(id) if v.get(id).and_then(Item::as_ai_memory).is_none() => {
                    return Err(AppError::not_found("memory"));
                }
                Some(id) => memory::edited(v, id, &scope, &input.name),
                None => Vec::new(),
            };
            let description = input.description.as_deref().unwrap_or_default();
            memory::save(v, &ids, &scope, &input.name, description, &input.content)?
                .map(|(id, m)| view(id, m))
                .map_err(|refusal| AppError::invalid("memory", refusal.message()))
        })
        .await?;
    sync::local_change(&app);
    Ok(saved)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_memory_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state
        .with_unlocked_blocking(move |v| {
            if v.get(&id).and_then(Item::as_ai_memory).is_none() {
                return Err(AppError::not_found("memory"));
            }
            Ok(v.delete(&id)?)
        })
        .await?;
    sync::local_change(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_memories_delete_all(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let deleted = state
        .with_unlocked_blocking(|v| Ok(v.ai_memories_delete_all()?))
        .await?;
    tracing::info!(deleted, "AI memories deleted");
    sync::local_change(&app);
    Ok(())
}
