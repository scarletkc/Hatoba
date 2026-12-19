use tauri::AppHandle;

use crate::state::state;

#[tauri::command]
#[specta::specta]
pub async fn terminal_ack(app: AppHandle, session_id: String, bytes: u32) {
    let state = state(&app);
    let bytes = bytes as usize;
    if let Some(live) = state.ssh.find(&session_id) {
        live.credits.release(bytes);
    } else if let Some(live) = state.local.find(&session_id) {
        live.credits.release(bytes);
    } else if let Some(live) = state.telnet.find(&session_id) {
        live.credits.release(bytes);
    } else if let Some(live) = state.serial.find(&session_id) {
        live.credits.release(bytes);
    }
}
