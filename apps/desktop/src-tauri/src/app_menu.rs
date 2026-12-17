//! The menu bar on macOS: the standard items, which macOS carries out itself, and Hatoba's own, which
//! the title row's menu shows on Windows and Linux. The frontend sends it in the interface's language.

use tauri::menu::{
    HELP_SUBMENU_ID, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID,
};
use tauri::{AppHandle, Wry};
use tauri_specta::Event;

use crate::dto::{
    AppMenuAction, AppMenuEntry, AppMenuEvent, AppMenuInput, AppSubmenuRole, StandardMenuItem,
};
use crate::platform;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ACTIONS: [(AppMenuAction, &str); 8] = [
    (AppMenuAction::About, "app-menu:about"),
    (AppMenuAction::CheckUpdates, "app-menu:check-updates"),
    (AppMenuAction::Update, "app-menu:update"),
    (AppMenuAction::Settings, "app-menu:settings"),
    (AppMenuAction::Lock, "app-menu:lock"),
    (AppMenuAction::Sidebar, "app-menu:sidebar"),
    (AppMenuAction::AiPanel, "app-menu:ai-panel"),
    (AppMenuAction::Report, "app-menu:report"),
];

/// Windows would show a menu bar above the title row, so only macOS gets one.
pub fn set(app: &AppHandle, input: &AppMenuInput) {
    #[cfg(target_os = "macos")]
    if let Err(e) = build(app, input).and_then(|menu| app.set_menu(menu).map(|_| ())) {
        tracing::warn!("could not set the menu bar: {e}");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, input);
}

/// Built on every platform, so that a check on any of them compiles it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn build(app: &AppHandle, input: &AppMenuInput) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for sub in &input.submenus {
        // Tauri tells macOS which submenus these are by their ids.
        let submenu = match sub.role {
            Some(AppSubmenuRole::Window) => {
                Submenu::with_id(app, WINDOW_SUBMENU_ID, &sub.title, true)?
            }
            Some(AppSubmenuRole::Help) => Submenu::with_id(app, HELP_SUBMENU_ID, &sub.title, true)?,
            None => Submenu::new(app, &sub.title, true)?,
        };
        for entry in &sub.entries {
            match entry {
                AppMenuEntry::Action {
                    action,
                    label,
                    enabled,
                } => {
                    // No shortcut of its own: the page already takes Hatoba's shortcuts, and a
                    // second taker could run a toggle twice.
                    submenu.append(&MenuItem::with_id(
                        app,
                        id(*action),
                        label,
                        *enabled,
                        None::<&str>,
                    )?)?
                }
                AppMenuEntry::Standard { item, label } => {
                    submenu.append(&standard(app, *item, label)?)?
                }
                AppMenuEntry::Separator => submenu.append(&PredefinedMenuItem::separator(app)?)?,
            }
        }
        menu.append(&submenu)?;
    }
    Ok(menu)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn standard(
    app: &AppHandle,
    item: StandardMenuItem,
    label: &str,
) -> tauri::Result<PredefinedMenuItem<Wry>> {
    let text = Some(label);
    match item {
        StandardMenuItem::Services => PredefinedMenuItem::services(app, text),
        StandardMenuItem::Hide => PredefinedMenuItem::hide(app, text),
        StandardMenuItem::HideOthers => PredefinedMenuItem::hide_others(app, text),
        StandardMenuItem::ShowAll => PredefinedMenuItem::show_all(app, text),
        StandardMenuItem::Quit => PredefinedMenuItem::quit(app, text),
        StandardMenuItem::CloseWindow => PredefinedMenuItem::close_window(app, text),
        StandardMenuItem::Undo => PredefinedMenuItem::undo(app, text),
        StandardMenuItem::Redo => PredefinedMenuItem::redo(app, text),
        StandardMenuItem::Cut => PredefinedMenuItem::cut(app, text),
        StandardMenuItem::Copy => PredefinedMenuItem::copy(app, text),
        StandardMenuItem::Paste => PredefinedMenuItem::paste(app, text),
        StandardMenuItem::SelectAll => PredefinedMenuItem::select_all(app, text),
        StandardMenuItem::Fullscreen => PredefinedMenuItem::fullscreen(app, text),
        StandardMenuItem::Minimize => PredefinedMenuItem::minimize(app, text),
        StandardMenuItem::Maximize => PredefinedMenuItem::maximize(app, text),
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn id(action: AppMenuAction) -> &'static str {
    ACTIONS
        .iter()
        .find(|(a, _)| *a == action)
        .map_or("", |(_, id)| id)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn on_event(app: &AppHandle, event: MenuEvent) {
    let Some(&(action, _)) = ACTIONS.iter().find(|(_, id)| event.id().as_ref() == *id) else {
        return;
    };
    // The rest act in the window, which may have been closed. Report a Problem opens the browser.
    if !matches!(action, AppMenuAction::Lock | AppMenuAction::Report) {
        platform::window::reopen_main(app);
    }
    let _ = AppMenuEvent { action }.emit(app);
}
