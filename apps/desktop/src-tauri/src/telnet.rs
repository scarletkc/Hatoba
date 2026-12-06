//! Their ids are UUIDv7 like the SSH and local sessions', so one id never names two kinds of tab.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hatoba_telnet::TelnetSession;

use crate::error::AppResult;
use crate::terminal::SessionRegistry;

pub struct TelnetLive {
    pub session: Arc<TelnetSession>,
    /// `None` for a quick connection.
    pub host_id: Option<String>,
    closed: AtomicBool,
}

impl TelnetLive {
    pub fn new(session: Arc<TelnetSession>, host_id: Option<String>) -> Self {
        Self {
            session,
            host_id,
            closed: AtomicBool::new(false),
        }
    }

    /// Closes the connection. The saved login stops at once, before the session's task gets to
    /// the close, so output it reads meanwhile gets nothing typed.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.session.stop_login();
        self.session.close();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

pub struct TelnetManager {
    sessions: SessionRegistry<TelnetLive>,
}

impl Default for TelnetManager {
    fn default() -> Self {
        Self {
            sessions: SessionRegistry::new(|live| live.session.stop_login()),
        }
    }
}

impl TelnetManager {
    pub fn insert(&self, id: String, live: Arc<TelnetLive>) {
        self.sessions.insert(id, live);
    }

    pub fn get(&self, id: &str) -> AppResult<Arc<TelnetLive>> {
        self.sessions.get(id)
    }

    pub fn remove_if_same(&self, id: &str, live: &Arc<TelnetLive>) {
        self.sessions.remove_if_same(id, live);
    }

    /// Takes a session out. Its saved login stops before the registry is let go, so a lock that
    /// no longer finds it here has nothing to stop.
    pub fn take(&self, id: &str) -> Option<Arc<TelnetLive>> {
        self.sessions.take(id)
    }

    /// The vault locked, so no tab types its saved login any more, also one kept open.
    pub fn stop_logins(&self) {
        self.sessions.for_each(|live| live.session.stop_login());
    }

    pub fn take_all(&self) -> Vec<Arc<TelnetLive>> {
        self.sessions
            .take_all()
            .into_iter()
            .map(|(_, live)| live)
            .collect()
    }
}
