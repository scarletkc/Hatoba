use tauri::State;

use crate::state::AppState;

#[tauri::command]
#[specta::specta]
pub async fn terminal_ack(state: State<'_, AppState>, session_id: String, bytes: u32) {
    let bytes = bytes as usize;
    if let Some(live) = state.ssh.find(&session_id) {
        live.credits.release(bytes);
    } else if let Some(live) = state.local.find(&session_id) {
        live.credits.release(bytes);
    } else if let Some(live) = state.telnet.find(&session_id) {
        live.credits.release(bytes);
    }
}
