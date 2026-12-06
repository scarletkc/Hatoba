//! That work may start outside any runtime, in a command that runs on the main thread.

use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

static APP: OnceLock<Handle> = OnceLock::new();

/// The app calls it once at startup, before anything here spawns.
pub fn set(handle: Handle) {
    let _ = APP.set(handle);
}

fn app() -> Handle {
    APP.get().cloned().unwrap_or_else(Handle::current)
}

pub(crate) fn spawn<F>(task: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    app().spawn(task)
}

pub(crate) fn spawn_blocking<F, R>(work: F) -> JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    app().spawn_blocking(work)
}
