use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::dto::{LockReason, VaultLockedEvent};
use crate::local::LocalLive;
use crate::ssh::LiveSession;
use crate::state::{AppState, state};
use crate::{prefs, sync};

/// Copied out of the device-local prefs so that each decision reads them without the vault's mutex.
#[derive(Default)]
pub struct LockPolicy {
    auto_lock_minutes: AtomicU32,
    disconnect_on_lock: AtomicBool,
    lock_on_sleep: AtomicBool,
}

pub fn refresh_policy(state: &AppState) {
    let prefs = prefs::read(&state.vault()).ok().unwrap_or_default();
    let policy = &state.lock_policy;
    policy
        .auto_lock_minutes
        .store(prefs.auto_lock_minutes, Ordering::Relaxed);
    policy
        .disconnect_on_lock
        .store(prefs.lock_disconnects_sessions, Ordering::Relaxed);
    policy
        .lock_on_sleep
        .store(prefs.lock_on_sleep, Ordering::Relaxed);
}

/// How long the user has been away: the system's idle time where the platform reports it
/// (`platform::idle`), never more than the time since the last activity in Hatoba's window,
/// which is all there is elsewhere.
fn idle_time(state: &AppState) -> Duration {
    let window = state.idle_for();
    crate::platform::idle::system_idle().map_or(window, |system| system.min(window))
}

fn idle_lock_due(state: &AppState, idle: Duration) -> bool {
    let minutes = state.lock_policy.auto_lock_minutes.load(Ordering::Relaxed);
    minutes != 0 && state.is_unlocked() && idle >= Duration::from_secs(u64::from(minutes) * 60)
}

fn disconnects_on_lock(state: &AppState) -> bool {
    state.lock_policy.disconnect_on_lock.load(Ordering::Relaxed)
}

fn locks_on_sleep(state: &AppState) -> bool {
    state.lock_policy.lock_on_sleep.load(Ordering::Relaxed)
}

async fn close_taken_sessions(
    state: &AppState,
    sessions: Vec<(String, Arc<LiveSession>)>,
    locals: Vec<(String, Arc<LocalLive>)>,
) {
    let ssh = futures::future::join_all(sessions.into_iter().map(|(id, live)| {
        let ai = &state.ai;
        async move {
            // A file write the assistant began on it runs to its end first.
            ai.file_writes_ended(&id).await;
            live.close().await;
        }
    }));
    let local = futures::future::join_all(locals.into_iter().map(|(id, live)| {
        let ai = &state.ai;
        async move {
            ai.file_writes_ended(&id).await;
            live.close();
        }
    }));
    futures::join!(ssh, local);
}

struct TakenSessions {
    ssh: Vec<(String, Arc<LiveSession>)>,
    local: Vec<(String, Arc<LocalLive>)>,
    /// Left in the registry for the edits that upload through them.
    edited: HashSet<String>,
}

fn teardown_state_for_reload(app_state: &AppState) -> TakenSessions {
    app_state.bump_page_epoch();
    app_state.dashboard.unwatch_all();
    app_state.ssh.cancel_prompts();
    // An edit uploads through the session of its tab, found by id, so those sessions close only
    // once their edits have ended.
    let edited = app_state.edits.sessions();
    let ssh = app_state.ssh.take_all_except(&edited);
    let local = app_state.local.take_all();
    for live in app_state.telnet.take_all() {
        live.close();
    }
    TakenSessions { ssh, local, edited }
}

/// The reloaded page knows none of the terminal sessions' ids, and sending to the old page's
/// channels does not fail, so nothing else would close those sessions. Forwards and the hosts'
/// shared connections stay: the new page lists them again.
pub fn teardown_for_reload(app: &AppHandle) {
    let Some(app_state) = app.try_state::<AppState>() else {
        return;
    };
    let TakenSessions { ssh, local, edited } = teardown_state_for_reload(&app_state);
    if ssh.is_empty() && local.is_empty() && app_state.edits.is_empty() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = state(&app);
        let edits = async {
            let needed = state.edits.end_for_reload().await;
            let sessions = edited
                .difference(&needed)
                .filter_map(|id| state.ssh.take(id).map(|live| (id.clone(), live)))
                .collect();
            close_taken_sessions(&state, sessions, Vec::new()).await;
        };
        futures::join!(close_taken_sessions(&state, ssh, local), edits);
        crate::connection::changed(&app);
    });
}

/// Live SSH sessions stay connected but masked unless the user chose otherwise. Every AI turn and
/// tool stops first, so the assistant never acts behind the lock screen.
/// What needs no waiting comes first: the lock screen, sync and the deployment tokens. Stopping the
/// MCP servers can take seconds (a slow `stdio` server gets a grace period to exit), so it comes
/// after them, alongside closing the SSH sessions.
pub async fn lock_vault(app: &AppHandle, reason: LockReason) {
    let state = state(app);
    let was_unlocked = {
        let mut vault = state.vault();
        let was = vault.is_unlocked();
        // Under the same guard: calls without a result get their cancelled result while the
        // vault can still store it, and nothing writes between the stop and the lock.
        state.ai.stop_all(&mut vault);
        // The hosts' connections stay reusable after the unlock.
        if was {
            state.connections.note_current(&vault);
        }
        vault.lock();
        // Under the same guard, a Telnet tab kept open types no saved login behind the lock screen.
        // A tab that connects later fails, as `telnet_open` checks the vault where it registers the
        // session.
        state.telnet.stop_logins();
        was
    };
    if was_unlocked {
        tracing::info!("vault locked ({reason:?})");
        let _ = VaultLockedEvent { reason }.emit(app);
    }
    sync::stop(app);
    crate::app_proxy::forget(app);
    // A deployment's tokens do not outlive the unlocked vault.
    state.deploy.clear();
    // The dashboard reads nothing behind the lock screen, and its connections close. The hashes of
    // credentials it compares start over, so none outlives the unlocked vault.
    state.dashboard.stop_all();
    crate::host_chain::forget_secret_hashes();
    state.cli.lock(app);
    // Editing pauses, so nothing uploads behind the lock screen.
    state.edits.lock();
    // Files dropped before the lock cannot be read after the unlock.
    state.dropped.clear();
    let disconnect = async {
        if disconnects_on_lock(&state) {
            // The sessions open now: one opened after an unlock in the meantime stays.
            let sessions = state.ssh.take_all();
            // The hosts' connections, which close once the tabs on them did.
            let connections = state.connections.take_all();
            let locals = state.local.take_all();
            // Telnet tabs have no tool writes of the assistant to wait for.
            for live in state.telnet.take_all() {
                live.close();
            }
            close_taken_sessions(&state, sessions, locals).await;
            futures::future::join_all(connections.iter().map(|c| c.close())).await;
            crate::connection::changed(app);
        }
    };
    // Every MCP server stops, and `http` sessions close, with the vault.
    futures::join!(state.mcp.stop_all(&state.vault), disconnect);
}

pub fn spawn_watchers(app: AppHandle) {
    let idle_app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let state = state(&idle_app);
            if idle_lock_due(&state, idle_time(&state)) {
                lock_vault(&idle_app, LockReason::Idle).await;
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        let mut sleeps = crate::platform::power::watch_sleep();
        while sleeps.recv().await.is_some() {
            let state = state(&app);
            if locks_on_sleep(&state) && state.is_unlocked() {
                lock_vault(&app, LockReason::Sleep).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use hatoba_core::{KdfParams, Vault};
    use serde_json::json;

    use super::{
        disconnects_on_lock, idle_lock_due, locks_on_sleep, refresh_policy,
        teardown_state_for_reload,
    };
    use crate::error::ErrorCode;
    use crate::state::AppState;

    const PW: &str = "correct horse battery staple";
    const IDLE: Duration = Duration::from_secs(75);

    fn unlocked() -> AppState {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params(PW, KdfParams::for_tests())
            .unwrap();
        AppState::new(vault, false)
    }

    #[test]
    fn the_policy_follows_the_device_prefs() {
        let state = unlocked();
        refresh_policy(&state);
        assert!(!idle_lock_due(&state, IDLE));
        assert!(idle_lock_due(&state, Duration::from_secs(15 * 60)));
        assert!(locks_on_sleep(&state) && !disconnects_on_lock(&state));

        let prefs = json!({
            "auto_lock_minutes": 1,
            "lock_on_sleep": false,
            "lock_disconnects_sessions": true,
        });
        state.vault().set_local_prefs(&prefs.to_string()).unwrap();
        refresh_policy(&state);
        assert!(idle_lock_due(&state, IDLE));
        assert!(!idle_lock_due(&state, Duration::from_secs(30)));
        assert!(!locks_on_sleep(&state) && disconnects_on_lock(&state));

        state
            .vault()
            .set_local_prefs(r#"{"auto_lock_minutes":0}"#)
            .unwrap();
        refresh_policy(&state);
        assert!(!idle_lock_due(&state, Duration::from_secs(24 * 60 * 60)));
    }

    #[test]
    fn reload_teardown_invalidates_in_flight_open_epoch() {
        let state = unlocked();
        let epoch = state.page_epoch();
        assert!(state.check_page_epoch(epoch).is_ok());

        let _ = teardown_state_for_reload(&state);

        assert_ne!(state.page_epoch(), epoch);
        let err = state
            .check_page_epoch(epoch)
            .expect_err("stale open epoch must be rejected after reload teardown");
        assert_eq!(err.code, ErrorCode::Cancelled);
    }
}
