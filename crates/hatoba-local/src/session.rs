use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{LocalPty, LocalTools, Shell};

pub struct LocalSession {
    pub pty: Arc<LocalPty>,
    pub shell: Shell,
    pub tools: LocalTools,
    closed: AtomicBool,
}

impl LocalSession {
    pub fn new(pty: Arc<LocalPty>, shell: Shell, tools: LocalTools) -> Self {
        Self {
            pty,
            shell,
            tools,
            closed: AtomicBool::new(false),
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.pty.close();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}
