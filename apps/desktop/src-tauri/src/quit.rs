//! What every way to quit asks first. macOS's Dock menu, a log-off and a shutdown end Hatoba
//! without an exit request, so nothing can be asked there.

use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::dto::QuitEvent;
use crate::platform;
use crate::state::AppState;

/// Whether Hatoba stays open because quitting would lose something. The window then asks, and quits
/// with `app_quit_confirmed`. Runs on the main thread, so it never waits for the vault's mutex.
pub fn asks(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    let confirmed = state.quit_confirmed.load(Ordering::Relaxed);
    let Some(event) = held(confirmed, !state.edits.is_empty(), state.ai.unfinished()) else {
        return false;
    };
    // The window may be in the tray or minimized.
    platform::window::reopen_main(app);
    let _ = event.emit(app);
    true
}

fn held(confirmed: bool, editing: bool, conversations: Vec<String>) -> Option<QuitEvent> {
    (!confirmed && (editing || !conversations.is_empty())).then_some(QuitEvent { conversations })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitting_asks_only_when_it_would_lose_something_and_only_once() {
        let working = || vec!["c1".to_owned()];
        assert_eq!(held(false, false, vec![]), None);
        for (editing, conversations) in [(true, vec![]), (false, working()), (true, working())] {
            assert_eq!(
                held(false, editing, conversations.clone()),
                Some(QuitEvent {
                    conversations: conversations.clone()
                })
            );
            assert_eq!(held(true, editing, conversations), None);
        }
    }
}
