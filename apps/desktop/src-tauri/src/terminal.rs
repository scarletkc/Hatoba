use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use tauri::AppHandle;
use tauri::ipc::{InvokeResponseBody, IpcResponse};
use tauri_specta::Event;
use tokio::sync::Notify;

use crate::dto::{SessionState, SessionStateEvent};
use crate::error::{AppError, AppResult};
use crate::state::MutexExt;

pub(crate) const FRAME_DATA: u8 = 0;
pub(crate) const FRAME_CLOSED: u8 = 1;
pub(crate) const FRAME_ERROR: u8 = 2;
/// The session id, sent before connecting: the tab can then answer the session's host-key and
/// login prompts for itself if it closes while they are open.
pub(crate) const FRAME_SESSION: u8 = 3;
/// Output an SSH shell dropped because the tab fell behind: the number of bytes, in decimal.
pub(crate) const FRAME_SKIPPED: u8 = 4;
/// Maximum unacknowledged bytes in flight from Rust to xterm per session.
/// Kept well below xterm's 50 MB WriteBuffer discard limit.
pub(crate) const OUTPUT_WINDOW_BYTES: usize = 2 * 1024 * 1024;

struct CreditState {
    available: usize,
    closed: bool,
}

/// Byte-credit gate bounding terminal output in flight between Rust and the WebView.
pub struct OutputCredits {
    window: usize,
    state: Mutex<CreditState>,
    notify: Notify,
}

impl Default for OutputCredits {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputCredits {
    pub fn new() -> Self {
        Self::with_window(OUTPUT_WINDOW_BYTES)
    }

    pub fn with_window(window: usize) -> Self {
        let window = window.max(1);
        Self {
            window,
            state: Mutex::new(CreditState {
                available: window,
                closed: false,
            }),
            notify: Notify::new(),
        }
    }

    /// Waits until `bytes` of credit are available and reserves them, or returns `false` once the
    /// session is closed.
    pub async fn acquire(&self, bytes: usize) -> bool {
        let cost = bytes.min(self.window);
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            {
                let mut state = self.state.lock_unpoisoned();
                if state.closed {
                    return false;
                }
                if cost == 0 || state.available >= cost {
                    state.available -= cost;
                    return true;
                }
                // Register before dropping the lock so a concurrent `release` or `close` cannot
                // fire between the check and `.await`.
                notified.as_mut().enable();
            }
            notified.await;
        }
    }

    /// Returns `bytes` of credit after the frontend finishes or drops a frame.
    pub fn release(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let wake = {
            let mut state = self.state.lock_unpoisoned();
            if state.closed {
                return;
            }
            let before = state.available;
            state.available = state.available.saturating_add(bytes).min(self.window);
            state.available > before
        };
        if wake {
            self.notify.notify_waiters();
        }
    }

    /// Wakes any blocked pump so tab close, disconnect, and vault lock terminate immediately.
    pub fn close(&self) {
        {
            let mut state = self.state.lock_unpoisoned();
            if state.closed {
                return;
            }
            state.closed = true;
        }
        self.notify.notify_waiters();
    }

    #[cfg(test)]
    pub fn is_closed(&self) -> bool {
        self.state.lock_unpoisoned().closed
    }

    #[cfg(test)]
    pub fn available(&self) -> usize {
        self.state.lock_unpoisoned().available
    }
}

/// One terminal frame on the per-session channel: tag byte + payload. Sent through Tauri's raw
/// binary IPC path (an `ArrayBuffer` in the WebView), never as a JSON number array.
#[derive(specta::Type)]
pub struct TermFrame(#[specta(type = Vec<u8>)] Vec<u8>);

impl TermFrame {
    pub(crate) fn new(tag: u8, payload: &[u8]) -> Self {
        let mut buf = Vec::with_capacity(payload.len() + 1);
        buf.push(tag);
        buf.extend_from_slice(payload);
        Self(buf)
    }
}

impl IpcResponse for TermFrame {
    fn body(self) -> tauri::Result<InvokeResponseBody> {
        Ok(InvokeResponseBody::Raw(self.0))
    }
}

pub(crate) fn emit_state(
    app: &AppHandle,
    session_id: &str,
    host_id: Option<&str>,
    state: SessionState,
    extra: impl FnOnce(&mut SessionStateEvent),
) {
    let mut event = SessionStateEvent {
        session_id: session_id.to_owned(),
        host_id: host_id.map(str::to_owned),
        state,
        latency_ms: None,
        error: None,
        exit_status: None,
    };
    extra(&mut event);
    let _ = event.emit(app);
}

pub(crate) fn clamp_size(cols: u32, rows: u32) -> (u16, u16) {
    (
        u16::try_from(cols.clamp(10, 1000)).unwrap_or(80),
        u16::try_from(rows.clamp(2, 500)).unwrap_or(24),
    )
}

pub struct SessionRegistry<T> {
    sessions: Mutex<HashMap<String, Arc<T>>>,
    on_remove: fn(&T),
}

impl<T> Default for SessionRegistry<T> {
    fn default() -> Self {
        Self::new(|_| {})
    }
}

impl<T> SessionRegistry<T> {
    /// Runs `on_remove` under the registry lock whenever a session is removed.
    pub(crate) fn new(on_remove: fn(&T)) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            on_remove,
        }
    }

    pub(crate) fn insert(&self, id: String, session: Arc<T>) {
        self.sessions.lock_unpoisoned().insert(id, session);
    }

    pub(crate) fn get(&self, id: &str) -> AppResult<Arc<T>> {
        self.sessions
            .lock_unpoisoned()
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::not_found("session"))
    }

    pub(crate) fn find(&self, id: &str) -> Option<Arc<T>> {
        self.sessions.lock_unpoisoned().get(id).cloned()
    }

    pub(crate) fn remove_if_same(&self, id: &str, live: &Arc<T>) -> bool {
        let mut sessions = self.sessions.lock_unpoisoned();
        if sessions.get(id).is_some_and(|s| Arc::ptr_eq(s, live)) {
            sessions.remove(id);
            (self.on_remove)(live);
            true
        } else {
            false
        }
    }

    pub(crate) fn take(&self, id: &str) -> Option<Arc<T>> {
        let mut sessions = self.sessions.lock_unpoisoned();
        let live = sessions.remove(id)?;
        (self.on_remove)(&live);
        Some(live)
    }

    /// Holds the registry lock across all calls to `f`.
    pub(crate) fn for_each(&self, mut f: impl FnMut(&T)) {
        for live in self.sessions.lock_unpoisoned().values() {
            f(live);
        }
    }

    pub(crate) fn take_all(&self) -> Vec<(String, Arc<T>)> {
        self.sessions
            .lock_unpoisoned()
            .drain()
            .map(|(id, live)| {
                (self.on_remove)(&live);
                (id, live)
            })
            .collect()
    }

    pub(crate) fn take_all_except(&self, keep: &HashSet<String>) -> Vec<(String, Arc<T>)> {
        let mut taken = Vec::new();
        self.sessions.lock_unpoisoned().retain(|id, live| {
            if keep.contains(id) {
                return true;
            }
            (self.on_remove)(live);
            taken.push((id.clone(), Arc::clone(live)));
            false
        });
        taken
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Dummy(AtomicUsize);

    #[test]
    fn clamp_size_bounds_cols_and_rows() {
        assert_eq!(clamp_size(0, 0), (10, 2));
        assert_eq!(clamp_size(9, 1), (10, 2));
        assert_eq!(clamp_size(10, 2), (10, 2));
        assert_eq!(clamp_size(80, 24), (80, 24));
        assert_eq!(clamp_size(1000, 500), (1000, 500));
        assert_eq!(clamp_size(1001, 501), (1000, 500));
        assert_eq!(clamp_size(u32::MAX, u32::MAX), (1000, 500));
    }

    #[test]
    fn remove_if_same_checks_identity_and_runs_hook() {
        let reg = SessionRegistry::new(|d: &Dummy| {
            d.0.fetch_add(1, Ordering::Relaxed);
        });
        let first = Arc::new(Dummy(AtomicUsize::new(0)));
        let second = Arc::new(Dummy(AtomicUsize::new(0)));

        reg.insert("s1".into(), Arc::clone(&first));
        assert!(!reg.remove_if_same("missing", &first));
        assert_eq!(first.0.load(Ordering::Relaxed), 0);

        // Replacing the slot means the stale session cannot remove the newer one.
        reg.insert("s1".into(), Arc::clone(&second));
        assert!(!reg.remove_if_same("s1", &first));
        assert_eq!(first.0.load(Ordering::Relaxed), 0);
        assert_eq!(second.0.load(Ordering::Relaxed), 0);
        assert!(Arc::ptr_eq(&reg.get("s1").unwrap(), &second));

        assert!(reg.remove_if_same("s1", &second));
        assert_eq!(second.0.load(Ordering::Relaxed), 1);
        assert!(reg.find("s1").is_none());
        assert!(!reg.remove_if_same("s1", &second));
        assert_eq!(second.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn take_and_take_all_run_on_remove_hook() {
        let reg = SessionRegistry::new(|d: &Dummy| {
            d.0.fetch_add(1, Ordering::Relaxed);
        });
        let a = Arc::new(Dummy(AtomicUsize::new(0)));
        let b = Arc::new(Dummy(AtomicUsize::new(0)));
        let c = Arc::new(Dummy(AtomicUsize::new(0)));

        reg.insert("a".into(), Arc::clone(&a));
        reg.insert("b".into(), Arc::clone(&b));
        reg.insert("c".into(), Arc::clone(&c));

        assert!(reg.take("missing").is_none());
        let taken = reg.take("a").unwrap();
        assert!(Arc::ptr_eq(&taken, &a));
        assert_eq!(a.0.load(Ordering::Relaxed), 1);

        let all = reg.take_all();
        assert_eq!(all.len(), 2);
        assert_eq!(b.0.load(Ordering::Relaxed), 1);
        assert_eq!(c.0.load(Ordering::Relaxed), 1);
        assert!(reg.take_all().is_empty());
    }

    #[test]
    fn take_all_except_leaves_the_kept_sessions_untouched() {
        let reg = SessionRegistry::new(|d: &Dummy| {
            d.0.fetch_add(1, Ordering::Relaxed);
        });
        let a = Arc::new(Dummy(AtomicUsize::new(0)));
        let b = Arc::new(Dummy(AtomicUsize::new(0)));
        reg.insert("a".into(), Arc::clone(&a));
        reg.insert("b".into(), Arc::clone(&b));

        let keep = HashSet::from(["b".to_owned(), "gone".to_owned()]);
        let taken = reg.take_all_except(&keep);
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, "a");
        assert_eq!(a.0.load(Ordering::Relaxed), 1);
        assert_eq!(b.0.load(Ordering::Relaxed), 0);
        assert!(Arc::ptr_eq(&reg.get("b").unwrap(), &b));
        assert!(reg.take_all_except(&keep).is_empty());
    }

    #[tokio::test]
    async fn output_credits_bound_in_flight_bytes_and_wake_on_release() {
        use std::time::Duration;

        let credits = Arc::new(OutputCredits::with_window(1024));
        assert!(credits.acquire(600).await);
        assert!(credits.acquire(424).await);
        assert_eq!(credits.available(), 0);

        // Exhausted credits must block the pump until the frontend acknowledges bytes.
        let waiter = {
            let credits = Arc::clone(&credits);
            tokio::spawn(async move { credits.acquire(512).await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiter.is_finished(), "pump should wait for credits");

        // Partial release below the needed chunk keeps waiting; crossing it wakes immediately.
        credits.release(256);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished());

        credits.release(256);
        let ok = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("release must wake the waiting pump")
            .unwrap();
        assert!(ok);
        assert_eq!(credits.available(), 0);
    }

    #[tokio::test]
    async fn output_credits_clamp_over_acks_and_oversized_chunks() {
        let credits = OutputCredits::with_window(100);
        assert!(credits.acquire(100).await);
        // Oversized or duplicate ACKs cannot grow the window past its bound.
        credits.release(usize::MAX);
        assert_eq!(credits.available(), 100);

        // A chunk larger than the window clamps to the window instead of deadlocking.
        assert!(credits.acquire(250).await);
        assert_eq!(credits.available(), 0);
    }

    #[tokio::test]
    async fn output_credits_close_wakes_waiting_pump_immediately() {
        use std::time::Duration;

        let credits = Arc::new(OutputCredits::with_window(512));
        assert!(credits.acquire(512).await);

        let waiter = {
            let credits = Arc::clone(&credits);
            tokio::spawn(async move { credits.acquire(128).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished());

        credits.close();
        let ok = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("close must wake a blocked pump")
            .unwrap();
        assert!(!ok);
        assert!(credits.is_closed());
        assert!(!credits.acquire(1).await);
        // Late ACKs after close are ignored.
        credits.release(512);
        assert!(!credits.acquire(1).await);
    }

    #[tokio::test]
    async fn output_credits_bound_concurrent_producer_and_consumer() {
        use std::time::Duration;

        const WINDOW: usize = 64 * 1024;
        const CHUNK: usize = 8 * 1024;
        const TOTAL_CHUNKS: usize = 256;

        let credits = Arc::new(OutputCredits::with_window(WINDOW));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<usize>();

        let prod_credits = Arc::clone(&credits);
        let prod_in_flight = Arc::clone(&in_flight);
        let prod_peak = Arc::clone(&peak);
        let producer = tokio::spawn(async move {
            for _ in 0..TOTAL_CHUNKS {
                assert!(prod_credits.acquire(CHUNK).await);
                let now = prod_in_flight.fetch_add(CHUNK, Ordering::SeqCst) + CHUNK;
                prod_peak.fetch_max(now, Ordering::SeqCst);
                tx.send(CHUNK).unwrap();
            }
        });

        let mut received = 0usize;
        let mut unacked = 0usize;
        while let Some(n) = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("stream must not stall")
        {
            received += n;
            in_flight.fetch_sub(n, Ordering::SeqCst);
            unacked += n;
            // Batch ACKs every quarter window, matching frontend behavior.
            if unacked >= WINDOW / 4 {
                credits.release(unacked);
                unacked = 0;
            }
        }
        producer.await.unwrap();
        assert_eq!(received, TOTAL_CHUNKS * CHUNK);
        assert!(peak.load(Ordering::SeqCst) <= WINDOW);
    }
}
