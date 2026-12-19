use std::sync::atomic::Ordering;

use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use crate::dto::{
    AppInfo, AppMenuInput, NotificationInput, TrayMenuInput, UpdateCheck, UpdateProgress,
    UpgradeNotice, ZoomView,
};
use crate::error::{AppError, AppResult};
use crate::platform;
use crate::state::{AppState, blocking};
use crate::{app_menu, notification, tray, update};

#[tauri::command]
#[specta::specta]
pub async fn app_info(app: AppHandle) -> AppInfo {
    tauri::async_runtime::spawn_blocking(move || {
        let state = crate::state::state(&app);
        AppInfo {
            version: app.package_info().version.to_string(),
            platform: platform::platform(),
            mica: state.mica,
            local_user: platform::system::default_user(),
            device_name: platform::system::device_name(),
            package_manager: update::package_manager(&app),
            installs_on_quit: update::installs_on_quit(&app),
            zoom: platform::window::current_zoom(),
        }
    })
    .await
    .expect("app_info task panicked")
}

#[tauri::command]
#[specta::specta]
pub async fn update_check(app: AppHandle, state: State<'_, AppState>) -> AppResult<UpdateCheck> {
    update::check(&app, &state.updates).await
}

/// Keeps the download for `update_install`, and for when the user quits, which installs it while
/// `auto_update_install` is on. Returns at once when the update is downloaded already. Refused when
/// a package manager installed Hatoba.
#[tauri::command]
#[specta::specta]
pub async fn update_download(app: AppHandle, progress: Channel<UpdateProgress>) -> AppResult<()> {
    update::download_ahead(&app, &progress).await
}

/// Hatoba closes, which ends every SSH session, and the installer starts the new version. Refused
/// when a package manager installed Hatoba.
#[tauri::command]
#[specta::specta]
pub async fn update_install(app: AppHandle, progress: Channel<UpdateProgress>) -> AppResult<()> {
    update::install(&app, &progress).await
}

/// The version this launch upgraded to, once: later calls, and later launches of the same version,
/// get `None`. A fresh install or a downgrade gets `None` too.
#[tauri::command]
#[specta::specta]
pub async fn update_take_upgrade(app: AppHandle) -> AppResult<Option<UpgradeNotice>> {
    update::take_upgrade(&app).await
}

/// The version that was to install after Hatoba last closed, while an older one still runs. Once
/// per try: later calls get `None` until Hatoba tries again.
#[tauri::command]
#[specta::specta]
pub async fn update_take_failed(app: AppHandle) -> AppResult<Option<String>> {
    update::take_failed(&app).await
}

#[tauri::command]
#[specta::specta]
pub fn window_snap_overlay() {
    platform::window::snap_overlay();
}

/// No more than the screen the window is on allows. The device-local preference is saved by
/// `prefs_save`.
#[tauri::command]
#[specta::specta]
pub fn window_zoom(app: AppHandle, percent: u32) -> AppResult<ZoomView> {
    let window = app
        .get_webview_window(platform::window::MAIN)
        .ok_or_else(|| AppError::internal("the main window is gone"))?;
    platform::window::apply_zoom(&window, percent).map_err(|e| AppError::internal(e.to_string()))
}

#[tauri::command]
#[specta::specta]
pub fn window_floating() -> bool {
    platform::window::floating()
}

#[tauri::command]
#[specta::specta]
pub fn window_hide_to_tray(app: AppHandle) {
    tray::hide_to_tray(&app);
}

#[tauri::command]
#[specta::specta]
pub fn app_quit(app: AppHandle) {
    app.exit(0);
}

/// The user has answered what a `QuitEvent` asks about.
#[tauri::command]
#[specta::specta]
pub fn app_quit_confirmed(app: AppHandle, state: State<'_, AppState>) {
    state.quit_confirmed.store(true, Ordering::Relaxed);
    app.exit(0);
}

#[tauri::command]
#[specta::specta]
pub fn app_menu_set(app: AppHandle, menu: AppMenuInput) {
    app_menu::set(&app, &menu);
}

#[tauri::command]
#[specta::specta]
pub fn tray_set_menu(app: AppHandle, menu: TrayMenuInput) {
    tray::set_menu(&app, &menu);
}

/// The WebView sends one only while the window is not focused.
#[tauri::command]
#[specta::specta]
pub fn notification_show(app: AppHandle, notification: NotificationInput) {
    notification::show(&app, notification);
}

const TEXT_EXTENSIONS: [&str; 4] = ["txt", "log", "md", "json"];

#[tauri::command]
#[specta::specta]
pub async fn save_text_file(path: String, contents: String) -> AppResult<()> {
    blocking(move || {
        let path = std::path::PathBuf::from(path);
        // Only plain-text files at an absolute, user-chosen location: this command is not a
        // general file-write primitive for the WebView.
        if !path.is_absolute() || path.is_dir() || !is_text_file(&path) {
            return Err(AppError::invalid(
                "path",
                "choose a .txt, .log, .md or .json file location",
            ));
        }
        std::fs::write(&path, contents)?;
        Ok(())
    })
    .await
}

fn is_text_file(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|e| TEXT_EXTENSIONS.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

#[tauri::command]
#[specta::specta]
pub fn activity_ping(state: State<'_, AppState>) {
    state.touch_activity();
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn saves_only_the_text_files_the_app_exports() {
        for name in ["code.txt", "web-01.log", "Chat.MD", "mcp-servers.json"] {
            assert!(is_text_file(Path::new(name)), "{name}");
        }
        for name in ["run.exe", "notes", "config.json.bat", ".md"] {
            assert!(!is_text_file(Path::new(name)), "{name}");
        }
    }
}
