//! One per saved host, kept between commands so that a program running many of them signs in once.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hatoba_ssh::SshSession;
use tokio_util::sync::CancellationToken;

use crate::error::{AppError, AppResult};
use crate::state::MutexExt;

pub const IDLE: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Pool {
    /// A connection is made under its slot's lock, so commands that come together for one host
    /// share it.
    slots: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<Pooled>>>>>,
}

struct Pooled {
    session: SshSession,
    config: String,
    use_: Arc<Use>,
}

#[derive(Default)]
struct Use {
    state: Mutex<UseState>,
}

#[derive(Default)]
struct UseState {
    leases: usize,
    last: Option<Instant>,
    retired: bool,
}

pub struct Lease {
    pub session: SshSession,
    use_: Option<Arc<Use>>,
}

impl Lease {
    pub fn borrowed(session: SshSession) -> Self {
        Self {
            session,
            use_: None,
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(use_) = &self.use_ {
            let mut state = use_.state.lock_unpoisoned();
            state.last = Some(Instant::now());
            state.leases -= 1;
            if state.retired && state.leases == 0 {
                close(self.session.clone());
            }
        }
    }
}

impl Pooled {
    fn lease(&self) -> Lease {
        self.use_.state.lock_unpoisoned().leases += 1;
        Lease {
            session: self.session.clone(),
            use_: Some(Arc::clone(&self.use_)),
        }
    }

    fn idle_for(&self) -> Duration {
        let state = self.use_.state.lock_unpoisoned();
        if state.leases > 0 {
            return Duration::ZERO;
        }
        state.last.map_or(Duration::ZERO, |last| last.elapsed())
    }

    fn retire(self) {
        let mut state = self.use_.state.lock_unpoisoned();
        if state.leases == 0 {
            close(self.session);
        } else {
            state.retired = true;
        }
    }
}

fn close(session: SshSession) {
    tauri::async_runtime::spawn(async move { session.disconnect().await });
}

impl Pool {
    /// One made after `epoch` ended, which the lock ends, is closed again.
    pub async fn lease<F, Fut>(
        &self,
        host_id: &str,
        config: &str,
        epoch: &CancellationToken,
        connect: F,
    ) -> AppResult<Lease>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = AppResult<SshSession>>,
    {
        let slot = Arc::clone(
            self.slots
                .lock_unpoisoned()
                .entry(host_id.to_owned())
                .or_default(),
        );
        let mut slot = slot.lock().await;
        if let Some(pooled) = slot
            .as_ref()
            .filter(|p| p.config == config && !p.session.is_closed())
        {
            return Ok(pooled.lease());
        }
        if let Some(old) = slot.take() {
            old.retire();
        }
        let session = connect().await?;
        if epoch.is_cancelled() {
            close(session);
            return Err(AppError::locked());
        }
        let pooled = Pooled {
            session,
            config: config.to_owned(),
            use_: Arc::default(),
        };
        let lease = pooled.lease();
        *slot = Some(pooled);
        Ok(lease)
    }

    pub fn release(&self, host_id: &str) {
        let slots = self.slots.lock_unpoisoned();
        let Some(slot) = slots.get(host_id) else {
            return;
        };
        // A slot in use is making its connection, which the next lease replaces.
        if let Ok(mut slot) = slot.try_lock()
            && let Some(pooled) = slot.take()
        {
            pooled.retire();
        }
    }

    pub fn close_idle(&self, idle: Duration) {
        let mut slots = self.slots.lock_unpoisoned();
        slots.retain(|_, slot| {
            // A slot in use is making its connection.
            let Ok(mut slot) = slot.try_lock() else {
                return true;
            };
            if slot
                .as_ref()
                .is_some_and(|p| p.session.is_closed() || p.idle_for() >= idle)
                && let Some(pooled) = slot.take()
            {
                close(pooled.session);
            }
            slot.is_some()
        });
    }

    /// One being made now is closed once it is, by its epoch.
    pub fn close_all(&self) {
        let slots: Vec<_> = self
            .slots
            .lock_unpoisoned()
            .drain()
            .map(|(_, slot)| slot)
            .collect();
        for slot in slots {
            if let Ok(mut slot) = slot.try_lock()
                && let Some(pooled) = slot.take()
            {
                close(pooled.session);
            }
        }
    }
}
