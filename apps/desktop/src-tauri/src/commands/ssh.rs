use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hatoba_core::model::{Host, HostProxy, Item};
use hatoba_ssh::{AuthMethod, ConnectConfig, ShellEvent, ShellOptions, SshError};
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
    FRAME_CLOSED, FRAME_DATA, FRAME_ERROR, FRAME_SESSION, FRAME_SKIPPED, OutputCredits, TermFrame,
    clamp_size, emit_state,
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
    let epoch = state.page_epoch();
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
        epoch,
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
    let epoch = state.page_epoch();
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
        epoch,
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
    epoch: u64,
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
                let (tab, joined) =
                    connection::join_tab(app, host_id, &overrides, session_id, epoch)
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
    if let Err(err) = state.check_page_epoch(epoch) {
        if state.ssh.remove_if_same(session_id, &live) {
            live.close().await;
            crate::connection::changed(app);
        }
        return Err(err);
    }
    let settled = live.session.settled_latency_ms();
    emit_state(app, session_id, host_id, SessionState::Connected, |e| {
        e.latency_ms = settled;
    });
    if settled.is_none() {
        publish_latency(
            app.clone(),
            session_id.to_owned(),
            host_id.map(str::to_owned),
            &live,
        );
    }
    Ok((live, events))
}

/// Publishes the latency of a proxied session once its background keepalive ping answers, without
/// holding a strong reference to `LiveSession` (which owns the tab's connection lease).
fn publish_latency(
    app: AppHandle,
    session_id: String,
    host_id: Option<String>,
    live: &Arc<LiveSession>,
) {
    let weak = Arc::downgrade(live);
    let session = live.session.clone();
    tauri::async_runtime::spawn(async move {
        let latency = tokio::select! {
            latency = session.wait_latency_ms() => latency,
            _ = session.closed() => return,
        };
        let Some(live) = weak.upgrade() else {
            return;
        };
        if live.session.is_closed()
            || !crate::state::state(&app)
                .ssh
                .get(&session_id)
                .is_ok_and(|cur| Arc::ptr_eq(&cur, &live))
        {
            return;
        }
        emit_state(
            &app,
            &session_id,
            host_id.as_deref(),
            SessionState::Connected,
            |e| e.latency_ms = Some(latency),
        );
    });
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
        let state = crate::state::state(&app);
        let report = |end| {
            match end {
                End::Closed { exit_status } => {
                    emit_state(
                        &app,
                        &session_id,
                        host_id,
                        SessionState::Disconnected,
                        |e| e.exit_status = exit_status,
                    );
                }
                End::Error(err) => {
                    let err: AppError = err.into();
                    emit_state(
                        &app,
                        &session_id,
                        host_id,
                        SessionState::Disconnected,
                        |e| e.error = Some(err),
                    );
                }
                End::ClosedLocally => {
                    emit_state(
                        &app,
                        &session_id,
                        host_id,
                        SessionState::Disconnected,
                        |_| {},
                    );
                }
                End::Stopped => {}
            }
            if state.ssh.remove_if_same(&session_id, &live) {
                state.edits.session_closed(&session_id);
            }
        };
        run(
            &mut events,
            &live.credits,
            |tag, payload| channel.send(TermFrame::new(tag, payload)).is_ok(),
            report,
            state.ai.file_writes_ended(&session_id),
            live.close(),
        )
        .await;
    });
}

/// Delivers the output, reports how it ended, then closes the session once the assistant's file
/// writes on it have ended. A vault lock takes the session out of the registry, which ends the
/// delivery at once, and closes the session only after those writes itself: closing it here first
/// would cut a quick connection's upload off, as would the last tab leaving a saved host's
/// connection.
async fn run(
    events: &mut mpsc::Receiver<ShellEvent>,
    credits: &OutputCredits,
    send: impl FnMut(u8, &[u8]) -> bool,
    report: impl FnOnce(End),
    writes_ended: impl Future<Output = ()>,
    close: impl Future<Output = ()>,
) {
    report(deliver(events, credits, send).await);
    writes_ended.await;
    close.await;
}

/// How a tab's output ended.
#[derive(Debug)]
enum End {
    Closed {
        exit_status: Option<u32>,
    },
    Error(SshError),
    /// A tab close, a vault lock or a reload took the session out of the registry, which closes its
    /// credits.
    ClosedLocally,
    /// The WebView dropped the channel (window closed).
    Stopped,
}

/// Sends the shell's output to the tab as its credits allow, then how the shell ended. A closed
/// transport does not cut this short: the shell reports it after the output that arrived before.
async fn deliver(
    events: &mut mpsc::Receiver<ShellEvent>,
    credits: &OutputCredits,
    mut send: impl FnMut(u8, &[u8]) -> bool,
) -> End {
    while let Some(event) = events.recv().await {
        match event {
            ShellEvent::Data(bytes) => {
                if !credits.acquire(bytes.len()).await {
                    send(FRAME_CLOSED, b"closed by the client");
                    return End::ClosedLocally;
                }
                if !send(FRAME_DATA, &bytes) {
                    return End::Stopped;
                }
            }
            ShellEvent::Skipped(bytes) => {
                if !send(FRAME_SKIPPED, bytes.to_string().as_bytes()) {
                    return End::Stopped;
                }
            }
            ShellEvent::Closed {
                reason,
                exit_status,
            } => {
                send(FRAME_CLOSED, reason.as_bytes());
                return End::Closed { exit_status };
            }
            ShellEvent::Error(err) => {
                send(FRAME_ERROR, err.message.as_bytes());
                return End::Error(err);
            }
        }
    }
    End::Stopped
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
    state.check_unlocked()?;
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
    state.check_unlocked()?;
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
    state.check_unlocked()?;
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
            let latency = session.wait_latency_ms().await;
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use bytes::Bytes;

    use super::*;

    type Frames = Arc<Mutex<Vec<(u8, Vec<u8>)>>>;

    fn spawn_deliver(
        mut events: mpsc::Receiver<ShellEvent>,
        credits: Arc<OutputCredits>,
    ) -> (Frames, tokio::task::JoinHandle<End>) {
        let frames = Frames::default();
        let sink = Arc::clone(&frames);
        let task = tokio::spawn(async move {
            deliver(&mut events, &credits, |tag, payload| {
                sink.lock().unwrap().push((tag, payload.to_vec()));
                true
            })
            .await
        });
        (frames, task)
    }

    fn data(s: &'static str) -> ShellEvent {
        ShellEvent::Data(Bytes::from_static(s.as_bytes()))
    }

    fn frame(tag: u8, payload: &str) -> (u8, Vec<u8>) {
        (tag, payload.as_bytes().to_vec())
    }

    #[tokio::test]
    async fn retained_output_arrives_before_a_closed_transport_is_reported() {
        let credits = Arc::new(OutputCredits::with_window(8));
        let (tx, rx) = mpsc::channel(16);
        // The shell reports a closed transport after the output that arrived before it.
        for event in [
            data("aaaa"),
            data("bbbb"),
            data("cccc"),
            ShellEvent::Error(SshError::new(
                hatoba_ssh::SshErrorKind::Disconnected,
                "connection lost",
            )),
        ] {
            tx.send(event).await.unwrap();
        }
        drop(tx);
        let (frames, task) = spawn_deliver(rx, Arc::clone(&credits));

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!task.is_finished(), "waits for credits");
        assert_eq!(
            *frames.lock().unwrap(),
            [frame(FRAME_DATA, "aaaa"), frame(FRAME_DATA, "bbbb")]
        );

        credits.release(8);
        let end = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(end, End::Error(_)), "{end:?}");
        assert_eq!(
            *frames.lock().unwrap(),
            [
                frame(FRAME_DATA, "aaaa"),
                frame(FRAME_DATA, "bbbb"),
                frame(FRAME_DATA, "cccc"),
                frame(FRAME_ERROR, "connection lost"),
            ]
        );
    }

    #[tokio::test]
    async fn closed_credits_stop_delivery_at_once() {
        let credits = Arc::new(OutputCredits::with_window(4));
        let (tx, rx) = mpsc::channel(16);
        tx.send(data("aaaa")).await.unwrap();
        tx.send(data("bbbb")).await.unwrap();
        let (frames, task) = spawn_deliver(rx, Arc::clone(&credits));
        tokio::time::sleep(Duration::from_millis(50)).await;

        // What removing the session from the registry does, on a tab close or a vault lock.
        credits.close();
        let end = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(end, End::ClosedLocally), "{end:?}");
        assert_eq!(
            *frames.lock().unwrap(),
            [
                frame(FRAME_DATA, "aaaa"),
                frame(FRAME_CLOSED, "closed by the client"),
            ]
        );
    }

    #[tokio::test]
    async fn a_lock_during_stalled_output_closes_the_session_after_file_writes() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let credits = Arc::new(OutputCredits::with_window(4));
        let (tx, mut rx) = mpsc::channel(16);
        tx.send(data("aaaa")).await.unwrap();
        tx.send(data("bbbb")).await.unwrap();
        let (write_done, write_ended) = tokio::sync::oneshot::channel::<()>();
        let reported = Arc::new(Mutex::new(None));
        let closed = Arc::new(AtomicBool::new(false));
        let task = {
            let (credits, reported, closed) = (
                Arc::clone(&credits),
                Arc::clone(&reported),
                Arc::clone(&closed),
            );
            tokio::spawn(async move {
                run(
                    &mut rx,
                    &credits,
                    |_, _| true,
                    |end| *reported.lock().unwrap() = Some(format!("{end:?}")),
                    async {
                        let _ = write_ended.await;
                    },
                    async { closed.store(true, Ordering::SeqCst) },
                )
                .await;
            })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;

        // The lock takes the session out of the registry, whose hook closes the credits, while an
        // upload of the assistant is still running on the session.
        credits.close();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(reported.lock().unwrap().as_deref(), Some("ClosedLocally"));
        assert!(!closed.load(Ordering::SeqCst), "closed during a file write");

        write_done.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(closed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn skipped_output_is_reported_in_order_without_credits() {
        let credits = Arc::new(OutputCredits::with_window(4));
        let (tx, rx) = mpsc::channel(16);
        tx.send(data("aaaa")).await.unwrap();
        tx.send(ShellEvent::Skipped(4_404_019)).await.unwrap();
        tx.send(data("bb")).await.unwrap();
        let (frames, _task) = spawn_deliver(rx, Arc::clone(&credits));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            *frames.lock().unwrap(),
            [frame(FRAME_DATA, "aaaa"), frame(FRAME_SKIPPED, "4404019")]
        );
    }
}
