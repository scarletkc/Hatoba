use std::ffi::OsString;
use std::sync::Arc;

use hatoba_local::{LocalPty, LocalSession, PtyEvent, PtySize, Shell, ShellKind};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio::sync::mpsc;

use crate::dto::{LocalOpenOptions, LocalShellKind, LocalShellView, SessionEnd, SessionState};
use crate::error::{AppError, AppResult};
use crate::local::{LocalLive, shell_env, tools_env};
use crate::state::AppState;
use crate::telemetry::{self, UsedFeature};
use crate::terminal::{FRAME_CLOSED, FRAME_DATA, FRAME_SESSION, TermFrame, clamp_size, emit_state};

pub(crate) fn shell_view(shell: &Shell, default: bool) -> LocalShellView {
    LocalShellView {
        id: shell.id.clone(),
        name: shell.name.clone(),
        kind: match shell.kind {
            ShellKind::Unix => LocalShellKind::Unix,
            ShellKind::PowerShell => LocalShellKind::Powershell,
            ShellKind::Cmd => LocalShellKind::Cmd,
            ShellKind::GitBash => LocalShellKind::GitBash,
            ShellKind::Wsl { .. } => LocalShellKind::Wsl,
        },
        default,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn local_shells() -> AppResult<Vec<LocalShellView>> {
    let shells = tokio::task::spawn_blocking(hatoba_local::shells::detect)
        .await
        .map_err(|e| AppError::internal(e.to_string()))?;
    Ok(shells
        .iter()
        .enumerate()
        .map(|(i, shell)| shell_view(shell, i == 0))
        .collect())
}

#[tauri::command]
#[specta::specta]
pub async fn local_open(
    app: AppHandle,
    state: State<'_, AppState>,
    shell_id: String,
    options: LocalOpenOptions,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    state.check_unlocked()?;
    let epoch = state.page_epoch();
    let (cols, rows) = clamp_size(options.cols, options.rows);
    let size = PtySize { cols, rows };
    let version = app.package_info().version.to_string();
    let (session, events) = spawn_session(shell_id, size, version).await?;
    let session_id = uuid::Uuid::now_v7().to_string();
    let _ = channel.send(TermFrame::new(FRAME_SESSION, session_id.as_bytes()));
    let live = Arc::new(LocalLive::new(session));
    {
        // The vault may have locked while the shell started. Under its guard, a lock either comes
        // before this check, and the shell closes, or after the shell is registered, which it then
        // counts among the shells it closes.
        let _vault = match state.require_unlocked() {
            Ok(vault) => vault,
            Err(err) => {
                live.close();
                return Err(err);
            }
        };
        state.local.insert(session_id.clone(), live.clone());
    }
    if let Err(err) = state.check_page_epoch(epoch) {
        state.local.remove_if_same(&session_id, &live);
        live.close();
        return Err(err);
    }
    tracing::info!(shell = %live.session.shell.name, "local terminal started");
    telemetry::used(&state, UsedFeature::LocalTerminal);
    emit_state(&app, &session_id, None, SessionState::Connected, |_| {});
    pump(app, session_id.clone(), live, events, channel);
    Ok(session_id)
}

async fn spawn_session(
    shell_id: String,
    size: PtySize,
    version: String,
) -> AppResult<(Arc<LocalSession>, mpsc::Receiver<PtyEvent>)> {
    spawn_session_with(shell_id, size, version, tools_env).await
}

async fn spawn_session_with(
    shell_id: String,
    size: PtySize,
    version: String,
    resolve_tools_env: impl FnOnce() -> Vec<(OsString, OsString)> + Send + 'static,
) -> AppResult<(Arc<LocalSession>, mpsc::Receiver<PtyEvent>)> {
    // Shell lookup, PTY creation, and macOS login-shell PATH resolution (`tools_env`) all block,
    // so run them together off the async worker pool.
    tokio::task::spawn_blocking(move || {
        let shell = hatoba_local::shells::find(Some(&shell_id))
            .ok_or_else(|| AppError::not_found("shell"))?;
        let env = shell_env(&version);
        let home = dirs::home_dir();
        let (pty, events) =
            LocalPty::spawn(&shell, size, &env, home.as_deref()).map_err(AppError::local)?;
        let tools = hatoba_local::LocalTools::for_shell(&shell, resolve_tools_env());
        Ok((Arc::new(LocalSession::new(pty, shell, tools)), events))
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))?
}

fn pump(
    app: AppHandle,
    session_id: String,
    live: Arc<LocalLive>,
    mut events: mpsc::Receiver<PtyEvent>,
    channel: Channel<TermFrame>,
) {
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            match event {
                PtyEvent::Data(bytes) => {
                    if !live.credits.acquire(bytes.len()).await {
                        let _ = channel.send(TermFrame::new(FRAME_CLOSED, b""));
                        emit_state(&app, &session_id, None, SessionState::Disconnected, |_| {});
                        break;
                    }
                    if channel.send(TermFrame::new(FRAME_DATA, &bytes)).is_err() {
                        // The WebView went away (window closed): the shell goes too.
                        live.close();
                        break;
                    }
                }
                PtyEvent::Exited { exit_status } => {
                    // A shell Hatoba ended, on lock or quit, has no status of its own: its tab
                    // stays, to restart it, even if the shell took the hangup as a clean exit.
                    let exit_status = exit_status.filter(|_| !live.is_closed());
                    let _ = channel.send(TermFrame::new(FRAME_CLOSED, b""));
                    emit_state(&app, &session_id, None, SessionState::Disconnected, |e| {
                        e.end = exit_status.map(|status| SessionEnd::Exited { status });
                    });
                    break;
                }
            }
        }
        crate::state::state(&app)
            .local
            .remove_if_same(&session_id, &live);
        live.close();
    });
}

#[tauri::command]
#[specta::specta]
pub async fn local_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> AppResult<()> {
    write(&state, &session_id, data.into_bytes())
}

/// Writes bytes as they are, for xterm's binary mouse reports (see `ssh_write_bytes`).
#[tauri::command]
#[specta::specta]
pub async fn local_write_bytes(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> AppResult<()> {
    write(&state, &session_id, data)
}

fn write(state: &AppState, session_id: &str, data: Vec<u8>) -> AppResult<()> {
    // Like SSH sessions, local shells take no input behind the lock screen.
    state.check_unlocked()?;
    state
        .local
        .get(session_id)?
        .session
        .pty
        .write(data)
        .map_err(AppError::local)
}

#[tauri::command]
#[specta::specta]
pub async fn local_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u32,
    rows: u32,
) -> AppResult<()> {
    let live = state.local.get(&session_id)?;
    let (cols, rows) = clamp_size(cols, rows);
    live.session.pty.resize(PtySize { cols, rows });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn local_close(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    if let Some(live) = state.local.take(&session_id) {
        live.close();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc as std_mpsc;
    use std::time::Duration;

    use hatoba_local::PtySize;
    use tokio::sync::oneshot;

    use super::{spawn_session, spawn_session_with};
    use crate::error::ErrorCode;

    #[tokio::test(flavor = "current_thread")]
    async fn spawn_session_rejects_unknown_shell_ids() {
        for id in ["__missing_hatoba_shell__", "/nonexistent/hatoba-shell"] {
            let result = spawn_session(
                id.to_owned(),
                PtySize { cols: 80, rows: 24 },
                "0.0.0".to_owned(),
            )
            .await;
            let err = match result {
                Ok((live, _)) => {
                    live.close();
                    panic!("unexpected shell spawn for {id}");
                }
                Err(err) => err,
            };
            assert_eq!(err.code, ErrorCode::NotFound, "{id}: {err}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn spawn_session_runs_pty_and_tools_env_off_async_worker() {
        let shells = hatoba_local::shells::detect();
        let Some(shell) = shells
            .iter()
            .find(|s| s.id == "cmd" || s.id == "/bin/sh")
            .or_else(|| shells.first())
        else {
            return;
        };

        let worker = std::thread::current().id();
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = std_mpsc::channel::<()>();

        // If `spawn_session_with` blocked the single current-thread worker, this sibling task
        // could never run to observe `started_rx` and send `release_tx`.
        let unblocker = tokio::spawn(async move {
            let blocking_thread = tokio::time::timeout(Duration::from_secs(10), started_rx)
                .await
                .expect("tools_env should start on a blocking thread")
                .expect("blocking thread should report its id");
            assert_ne!(blocking_thread, worker);
            let _ = release_tx.send(());
        });

        let (live, _events) = spawn_session_with(
            shell.id.clone(),
            PtySize { cols: 80, rows: 24 },
            "0.0.0".to_owned(),
            move || {
                let _ = started_tx.send(std::thread::current().id());
                let _ = release_rx.recv_timeout(Duration::from_secs(10));
                Vec::new()
            },
        )
        .await
        .expect("detected shell should spawn");

        unblocker.await.unwrap();
        assert_eq!(live.shell.id, shell.id);
        live.close();
    }
}
