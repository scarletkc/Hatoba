//! Telnet and serial tabs, which reach a device's own command line and nothing else. Their ids are
//! UUIDv7 like the SSH and local sessions', so one id never names two kinds of tab.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use hatoba_serial::SerialSession;
use hatoba_telnet::TelnetSession;
use tauri::AppHandle;
use tauri::ipc::Channel;
use tokio::sync::mpsc;

use crate::dto::{SessionEnd, SessionState};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, now_ms};
use crate::terminal::{
    FRAME_CLOSED, FRAME_DATA, FRAME_ERROR, FRAME_SESSION, OutputCredits, SessionRegistry,
    TermFrame, emit_state,
};

pub trait DeviceSession: Send + Sync + 'static {
    fn manager(state: &AppState) -> &DeviceManager<Self>
    where
        Self: Sized;

    /// Runs before the registry lets the session go and before it closes.
    fn retire(&self) {}

    fn close(&self);
}

impl DeviceSession for TelnetSession {
    fn manager(state: &AppState) -> &DeviceManager<Self> {
        &state.telnet
    }

    /// The saved login stops at once, before the session's task gets to the close, so output it
    /// reads meanwhile gets nothing typed, and a lock that no longer finds the session in the
    /// registry has nothing to stop.
    fn retire(&self) {
        self.stop_login();
    }

    fn close(&self) {
        self.close();
    }
}

impl DeviceSession for SerialSession {
    fn manager(state: &AppState) -> &DeviceManager<Self> {
        &state.serial
    }

    fn close(&self) {
        self.close();
    }
}

pub enum DeviceEvent {
    Data(Bytes),
    /// Always the last event.
    Closed {
        error: Option<AppError>,
        /// What the terminal itself shows of the error.
        shown: Option<String>,
    },
}

pub struct DeviceLive<S> {
    pub session: Arc<S>,
    pub credits: OutputCredits,
    /// `None` for a quick connection.
    host_id: Option<String>,
    closed: AtomicBool,
}

impl<S: DeviceSession> DeviceLive<S> {
    fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.credits.close();
        self.session.retire();
        self.session.close();
    }
}

pub struct DeviceManager<S> {
    sessions: SessionRegistry<DeviceLive<S>>,
}

impl<S: DeviceSession> Default for DeviceManager<S> {
    fn default() -> Self {
        Self {
            sessions: SessionRegistry::new(|live| {
                live.credits.close();
                live.session.retire();
            }),
        }
    }
}

impl<S: DeviceSession> DeviceManager<S> {
    pub fn get(&self, id: &str) -> AppResult<Arc<DeviceLive<S>>> {
        self.sessions.get(id)
    }

    pub fn find(&self, id: &str) -> Option<Arc<DeviceLive<S>>> {
        self.sessions.find(id)
    }

    pub fn close(&self, id: &str) {
        if let Some(live) = self.sessions.take(id) {
            live.close();
        }
    }

    pub fn close_all(&self) {
        for (_, live) in self.sessions.take_all() {
            live.close();
        }
    }
}

impl DeviceManager<TelnetSession> {
    /// The vault locked, so no tab types its saved login any more, also one kept open.
    pub fn stop_logins(&self) {
        self.sessions.for_each(|live| live.session.stop_login());
    }
}

/// Runs the session `start` returns in a tab of the page that was loaded at `epoch`, and returns
/// the tab's session id.
pub fn run<S: DeviceSession, E: Into<DeviceEvent> + Send + 'static>(
    app: &AppHandle,
    state: &AppState,
    epoch: u64,
    host_id: Option<String>,
    channel: Channel<TermFrame>,
    start: impl FnOnce() -> (Arc<S>, mpsc::Receiver<E>),
) -> AppResult<String> {
    let session_id = uuid::Uuid::now_v7().to_string();
    let (live, events) = {
        // The vault may have locked while connecting. Under its guard, a lock either comes before
        // this check, and nothing starts or types a saved password, or after the session is
        // registered, which it then counts among the sessions it may close.
        let mut vault = state.require_unlocked()?;
        let (session, events) = start();
        let live = Arc::new(DeviceLive {
            session,
            credits: OutputCredits::new(),
            host_id,
            closed: AtomicBool::new(false),
        });
        let sessions = &S::manager(state).sessions;
        sessions.insert(session_id.clone(), live.clone());
        if let Err(err) = state.check_page_epoch(epoch) {
            sessions.remove_if_same(&session_id, &live);
            live.close();
            return Err(err);
        }
        if let Some(host_id) = &live.host_id
            && let Err(e) = vault.set_last_connected(host_id, now_ms())
        {
            tracing::debug!("last-connected time not recorded: {e}");
        }
        (live, events)
    };
    let _ = channel.send(TermFrame::new(FRAME_SESSION, session_id.as_bytes()));
    emit_state(
        app,
        &session_id,
        live.host_id.as_deref(),
        SessionState::Connected,
        |_| {},
    );
    pump(app.clone(), session_id.clone(), live, events, channel);
    Ok(session_id)
}

fn pump<S: DeviceSession, E: Into<DeviceEvent> + Send + 'static>(
    app: AppHandle,
    session_id: String,
    live: Arc<DeviceLive<S>>,
    mut events: mpsc::Receiver<E>,
    channel: Channel<TermFrame>,
) {
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            let (error, end, shown) = match event.into() {
                DeviceEvent::Data(bytes) => {
                    if live.credits.acquire(bytes.len()).await {
                        if channel.send(TermFrame::new(FRAME_DATA, &bytes)).is_ok() {
                            continue;
                        }
                        // The WebView went away (window closed): the connection goes too.
                        break;
                    }
                    (None, None, None)
                }
                // A connection Hatoba closed, on lock or quit, ended without a reason.
                DeviceEvent::Closed { .. } if live.closed.load(Ordering::Relaxed) => {
                    (None, None, None)
                }
                DeviceEvent::Closed { error, shown } => {
                    let end = error.is_none().then(|| SessionEnd::Server {
                        message: String::new(),
                    });
                    (error, end, shown)
                }
            };
            let _ = match shown {
                Some(message) => channel.send(TermFrame::new(FRAME_ERROR, message.as_bytes())),
                None => channel.send(TermFrame::new(FRAME_CLOSED, b"")),
            };
            emit_state(
                &app,
                &session_id,
                live.host_id.as_deref(),
                SessionState::Disconnected,
                |e| (e.error, e.end) = (error, end),
            );
            break;
        }
        S::manager(&crate::state::state(&app))
            .sessions
            .remove_if_same(&session_id, &live);
        live.close();
    });
}
