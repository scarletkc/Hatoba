use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hatoba_core::model::{Host, HostProxy, Item};
use hatoba_ssh::{AuthMethod, ConnectConfig, ShellEvent, ShellOptions};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::commands::hosts::host_from_input;
use crate::commands::quick;
use crate::connection;
use crate::convert::stats_view;
use crate::dto::{
    ConnectOptions, HostInput, QuickTarget, ServerSuggestionsView, SessionState, StatsEvent,
    TestResult,
};
use crate::error::{AppError, AppResult, SshErrorKind};
use crate::ssh::{LiveSession, Overrides, build_config, connect_with, resolve_proxy};
use crate::state::AppState;
use crate::terminal::{
    FRAME_CLOSED, FRAME_DATA, FRAME_ERROR, FRAME_SESSION, TermFrame, clamp_size, emit_state,
};

const STATS_INTERVAL: Duration = Duration::from_secs(2);
static NEXT_STATS_ID: AtomicU64 = AtomicU64::new(1);

fn overrides(options: &ConnectOptions) -> Overrides {
    Overrides {
        password: options
            .password
            .clone()
            .filter(|p| !p.is_empty())
            .map(Zeroizing::new),
        passphrase: options
            .passphrase
            .clone()
            .filter(|p| !p.is_empty())
            .map(Zeroizing::new),
        ask_password: false,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    options: ConnectOptions,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    let session_id = uuid::Uuid::now_v7().to_string();
    let _ = channel.send(TermFrame::new(FRAME_SESSION, session_id.as_bytes()));
    let env = state.with_unlocked(|v| {
        v.get(&host_id)
            .and_then(Item::as_host)
            .map(host_env)
            .ok_or_else(|| AppError::not_found("host"))
    })?;
    let (live, events) = open_terminal(
        &app,
        &state,
        Target::Host(&host_id, overrides(&options)),
        env,
        &session_id,
        &options,
    )
    .await?;
    connection::record_connected(&state, &host_id, &live.session);
    pump(
        app,
        session_id.clone(),
        Some(host_id),
        live,
        events,
        channel,
    );
    Ok(session_id)
}

/// Authentication is the ssh-agent, then the server's keyboard-interactive prompts or a password
/// asked once; the host key goes through the usual check and is saved like any other.
#[tauri::command]
#[specta::specta]
pub async fn ssh_connect_target(
    app: AppHandle,
    state: State<'_, AppState>,
    target: QuickTarget,
    options: ConnectOptions,
    channel: Channel<TermFrame>,
) -> AppResult<String> {
    let target = quick::validate(target)?;
    // Known hosts live in the vault. The device's default proxy applies.
    let proxy = state.with_unlocked(|v| resolve_proxy(v, &HostProxy::DeviceDefault))?;
    let session_id = uuid::Uuid::now_v7().to_string();
    let _ = channel.send(TermFrame::new(FRAME_SESSION, session_id.as_bytes()));
    let mut cfg = ConnectConfig::new(
        target.address.clone(),
        target.port,
        target.username.clone(),
        AuthMethod::AgentThenAsk,
    );
    cfg.proxy = proxy;
    let (live, events) = open_terminal(
        &app,
        &state,
        Target::Own(Box::new(cfg)),
        Vec::new(),
        &session_id,
        &options,
    )
    .await?;
    if let Err(e) = state.with_unlocked(|v| quick::remember(v, &target)) {
        tracing::debug!("recent target not recorded: {}", e.detail);
    }
    pump(app, session_id.clone(), None, live, events, channel);
    Ok(session_id)
}

/// Only the terminal's shell gets them; the commands Hatoba runs itself (resource usage, the AI's
/// `run_command`, key deployment) and SFTP run in the server's default environment.
fn host_env(host: &Host) -> Vec<(String, String)> {
    host.env
        .iter()
        .map(|v| (v.name.clone(), v.value.clone()))
        .collect()
}

enum Target<'a> {
    Own(Box<ConnectConfig>),
    /// The saved host's shared connection, which signs in with these credentials when the tab opens
    /// it.
    Host(&'a str, Overrides),
}

async fn open_terminal(
    app: &AppHandle,
    state: &AppState,
    target: Target<'_>,
    env: Vec<(String, String)>,
    session_id: &str,
    options: &ConnectOptions,
) -> AppResult<(Arc<LiveSession>, mpsc::Receiver<ShellEvent>)> {
    let host_id = match &target {
        Target::Host(id, _) => Some(*id),
        Target::Own(_) => None,
    };
    emit_state(app, session_id, host_id, SessionState::Connecting, |_| {});
    let fail = |err: AppError| {
        emit_state(app, session_id, host_id, SessionState::Failed, |e| {
            e.error = Some(err.clone())
        });
        err
    };
    let (cols, rows) = clamp_size(options.cols, options.rows);
    let shell_opts = ShellOptions {
        cols: u32::from(cols),
        rows: u32::from(rows),
        ..ShellOptions::default()
    }
    .with_env(env);
    let (live, events) = match target {
        Target::Own(cfg) => {
            let session = connect_with(app, *cfg, Some(session_id.to_owned()))
                .await
                .map_err(fail)?;
            match session.open_shell(shell_opts).await {
                Ok((shell, events)) => (LiveSession::own(session, shell), events),
                Err(e) => {
                    session.disconnect().await;
                    return Err(fail(e.into()));
                }
            }
        }
        Target::Host(host_id, overrides) => {
            let mut retried = false;
            loop {
                let (tab, joined) = connection::join_tab(app, host_id, &overrides, session_id)
                    .await
                    .map_err(fail)?;
                let conn = Arc::clone(tab.connection());
                let opening = conn.session.open_shell(shell_opts.clone());
                let opened = if joined {
                    tokio::time::timeout(connection::JOIN_TIMEOUT, opening).await
                } else {
                    Ok(opening.await)
                };
                // On a connection that was open before the tab, the tab opens another, once, when
                // that one stopped answering (unnoticed until its keepalives go unanswered), closed
                // meanwhile, or allows no more sessions (`MaxSessions`).
                match opened {
                    Ok(Ok((shell, events))) => break (LiveSession::shared(tab, shell), events),
                    Err(_) if !retried => conn.mark_stale(),
                    Err(_) => {
                        return Err(fail(AppError::ssh(
                            SshErrorKind::Timeout,
                            "the server did not open the shell in time",
                        )));
                    }
                    Ok(Err(_)) if joined && !retried && conn.session.is_closed() => {}
                    Ok(Err(e))
                        if joined && !retried && e.kind == hatoba_ssh::SshErrorKind::Channel =>
                    {
                        tab.refused();
                    }
                    Ok(Err(e)) => return Err(fail(e.into())),
                }
                retried = true;
            }
        }
    };
    let live = Arc::new(live);
    state.ssh.insert(session_id.to_owned(), live.clone());
    let latency = live.session.latency_ms();
    emit_state(app, session_id, host_id, SessionState::Connected, |e| {
        e.latency_ms = Some(latency)
    });
    Ok((live, events))
}

fn pump(
    app: AppHandle,
    session_id: String,
    host_id: Option<String>,
    live: Arc<LiveSession>,
    mut events: mpsc::Receiver<ShellEvent>,
    channel: Channel<TermFrame>,
) {
    tauri::async_runtime::spawn(async move {
        let host_id = host_id.as_deref();
        while let Some(event) = events.recv().await {
            match event {
                ShellEvent::Data(bytes) => {
                    let ok = wait_for_credits(
                        &app,
                        &session_id,
                        host_id,
                        &live,
                        bytes.len(),
                        &channel,
                    )
                    .await;
                    if !ok {
                        break;
                    }
                    if channel.send(TermFrame::new(FRAME_DATA, &bytes)).is_err() {
                        // The WebView went away (reload / window closed): don't leak the session.
                        live.close().await;
                        break;
                    }
                }
                ShellEvent::Closed {
                    reason,
                    exit_status,
                } => {
                    let _ = channel.send(TermFrame::new(FRAME_CLOSED, reason.as_bytes()));
                    emit_state(
                        &app,
                        &session_id,
                        host_id,
                        SessionState::Disconnected,
                        |e| e.exit_status = exit_status,
                    );
                    break;
                }
                ShellEvent::Error(err) => {
                    let _ = channel.send(TermFrame::new(FRAME_ERROR, err.message.as_bytes()));
                    let err: AppError = err.into();
                    emit_state(
                        &app,
                        &session_id,
                        host_id,
                        SessionState::Disconnected,
                        |e| e.error = Some(err),
                    );
                    break;
                }
            }
        }
        crate::state::state(&app)
            .ssh
            .remove_if_same(&session_id, &live);
        live.close().await;
    });
}

async fn wait_for_credits(
    app: &AppHandle,
    session_id: &str,
    host_id: Option<&str>,
    live: &LiveSession,
    bytes: usize,
    channel: &Channel<TermFrame>,
) -> bool {
    let closed_locally = || {
        let _ = channel.send(TermFrame::new(FRAME_CLOSED, b"closed by the client"));
        emit_state(app, session_id, host_id, SessionState::Disconnected, |_| {});
    };
    tokio::select! {
        biased;
        ok = live.credits.acquire(bytes) => {
            if !ok {
                closed_locally();
            }
            ok
        }
        err = live.session.closed() => {
            if live.credits.is_closed() {
                closed_locally();
            } else {
                let _ = channel.send(TermFrame::new(FRAME_ERROR, err.message.as_bytes()));
                let err: AppError = err.into();
                emit_state(app, session_id, host_id, SessionState::Disconnected, |e| {
                    e.error = Some(err)
                });
            }
            false
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> AppResult<()> {
    write_shell(&state, &session_id, data.into_bytes()).await
}

/// Writes bytes to the shell as they are. xterm sends legacy mouse reports as binary, one byte per
/// character, and their coordinates go above 0x7F, which `ssh_write`'s UTF-8 would re-encode.
#[tauri::command]
#[specta::specta]
pub async fn ssh_write_bytes(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> AppResult<()> {
    write_shell(&state, &session_id, data).await
}

async fn write_shell(state: &AppState, session_id: &str, data: Vec<u8>) -> AppResult<()> {
    // Sessions stay connected behind the lock screen, but take no input until unlocked.
    drop(state.require_unlocked()?);
    let live = state.ssh.get(session_id)?;
    live.shell.write(data).await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u32,
    rows: u32,
) -> AppResult<()> {
    let live = state.ssh.get(&session_id)?;
    let (cols, rows) = clamp_size(cols, rows);
    live.shell.resize(u32::from(cols), u32::from(rows)).await;
    Ok(())
}

/// Readings stream on `channel` until `ssh_stats_stop` with the returned id, the end of the
/// session, or the WebView dropping the channel. When starts overlap, the one that arrived last
/// keeps running.
#[tauri::command]
#[specta::specta]
pub async fn ssh_stats_start(
    state: State<'_, AppState>,
    session_id: String,
    channel: Channel<StatsEvent>,
) -> AppResult<u64> {
    // Nothing runs on the server behind the lock screen.
    drop(state.require_unlocked()?);
    // Taken before the round trip to the server, so ids follow the order the starts arrived in.
    let id = NEXT_STATS_ID.fetch_add(1, Ordering::Relaxed);
    let live = state.ssh.get(&session_id)?;
    let (handle, mut events) = live.session.open_stats(STATS_INTERVAL).await?;
    live.set_stats(id, handle);
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            let event = match event {
                hatoba_ssh::StatsEvent::Stats(stats) => StatsEvent::Stats {
                    stats: Box::new(stats_view(*stats)),
                },
                hatoba_ssh::StatsEvent::Unsupported(system) => StatsEvent::Unsupported { system },
                hatoba_ssh::StatsEvent::Ended(err) => StatsEvent::Ended { error: err.into() },
            };
            // Dropping `events` once the WebView is gone stops the sampling.
            if channel.send(event).is_err() {
                break;
            }
        }
    });
    Ok(id)
}

#[tauri::command]
#[specta::specta]
pub fn ssh_stats_stop(state: State<'_, AppState>, session_id: String, stats_id: u64) {
    if let Ok(live) = state.ssh.get(&session_id) {
        live.stop_stats(stats_id);
    }
}

/// `null` for a server whose identification string names FreeBSD, NetBSD or Windows, on which
/// nothing is run; an error for one that refuses the channel.
#[tauri::command]
#[specta::specta]
pub async fn ssh_suggestions(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<Option<ServerSuggestionsView>> {
    // Nothing runs on the server behind the lock screen.
    drop(state.require_unlocked()?);
    let live = state.ssh.get(&session_id)?;
    let found = live.session.suggestions().await?;
    Ok(found.map(|s| ServerSuggestionsView {
        history: s.history,
        commands: s.commands,
    }))
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_disconnect(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    if let Some(live) = state.ssh.take(&session_id) {
        live.close().await;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_test(
    app: AppHandle,
    state: State<'_, AppState>,
    input: HostInput,
) -> AppResult<TestResult> {
    let cfg = state.with_unlocked(|v| {
        let existing = match &input.id {
            Some(id) => v.get(id).and_then(Item::as_host).cloned(),
            None => None,
        };
        let host = host_from_input(&input, existing.as_ref(), v)?;
        build_config(v, &host, input.id.as_deref(), None)
    })?;
    Ok(match connect_with(&app, cfg, None).await {
        Ok(session) => {
            let latency = session.latency_ms();
            session.disconnect().await;
            TestResult {
                ok: true,
                latency_ms: Some(latency),
                host_key_verified: true,
                error: None,
            }
        }
        Err(e) => TestResult {
            ok: false,
            latency_ms: None,
            host_key_verified: false,
            error: Some(e),
        },
    })
}

#[tauri::command]
#[specta::specta]
pub fn hostkey_respond(state: State<'_, AppState>, request_id: String, accept: bool) {
    state.ssh.answer_hostkey(&request_id, accept);
}

#[tauri::command]
#[specta::specta]
pub fn auth_prompt_respond(
    state: State<'_, AppState>,
    request_id: String,
    answers: Option<Vec<String>>,
) {
    state.ssh.answer_auth(&request_id, answers);
}
