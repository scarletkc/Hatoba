use serde::{Deserialize, Serialize};
use specta::Type;

use super::{Appearance, McpServerStatus, ZoomView};

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Windows,
    Macos,
    Linux,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AppInfo {
    pub version: String,
    pub platform: Platform,
    pub mica: bool,
    /// Quick connect uses it when the target names no user; empty when unknown.
    pub local_user: String,
    pub device_name: String,
    /// Its presence turns the in-app update off; `None` for the installers from the GitHub release.
    pub package_manager: Option<PackageManager>,
    /// Whether an update can install when the user quits. Not a deb package, which asks for an
    /// administrator's password.
    pub installs_on_quit: bool,
    /// The zoom already applied to the main window, so startup does not apply it a second time.
    pub zoom: Option<ZoomView>,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Scoop,
    /// The `hatoba-bin` package in the Arch User Repository.
    Aur,
    /// One that Hatoba has no instructions for.
    Other,
}

/// Off while maximized, fullscreen or tiled, and off without a compositor. The WebView mirrors it
/// to `:root[data-floating]`; `window_floating` reports the same value.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "window://chrome")]
pub struct WindowChromeEvent {
    pub floating: bool,
}

/// The close button asks whether to hide the window to the tray or quit.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "window://close-prompt")]
pub struct ClosePromptEvent {
    /// The conversations with unfinished work, which quitting would interrupt.
    pub conversations: Vec<String>,
}

/// Hatoba was asked to quit and stays open: the WebView asks about the assistant's unfinished work
/// and about edited files whose saves did not upload, then quits with `app_quit_confirmed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "app://quit")]
pub struct QuitEvent {
    /// The conversations with unfinished work. Empty when only edited files keep Hatoba open.
    pub conversations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "tray://update")]
pub struct TrayUpdateEvent;

/// The menu bar on macOS, in the interface's language. Windows and Linux show Hatoba's own items in
/// the title row's menu instead, so nothing reads it there.
#[derive(Debug, Clone, Deserialize, Type)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct AppMenuInput {
    pub submenus: Vec<AppSubmenu>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct AppSubmenu {
    pub title: String,
    /// macOS adds its own items to these two, such as the open windows and the search field.
    pub role: Option<AppSubmenuRole>,
    pub entries: Vec<AppMenuEntry>,
}

#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum AppSubmenuRole {
    Window,
    Help,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum AppMenuEntry {
    /// One of Hatoba's own. The frontend carries out most of them, on an [`AppMenuEvent`].
    Action {
        action: AppMenuAction,
        label: String,
        enabled: bool,
    },
    /// One that macOS carries out itself, with its own shortcut.
    Standard {
        item: StandardMenuItem,
        label: String,
    },
    Separator,
}

#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum StandardMenuItem {
    Services,
    Hide,
    HideOthers,
    ShowAll,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Fullscreen,
    Minimize,
    Maximize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppMenuAction {
    About,
    CheckUpdates,
    Update,
    Settings,
    Lock,
    NewTab,
    NewLocal,
    CloseTab,
    CloseWindow,
    Sidebar,
    AiPanel,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Back,
    Forward,
    NextTab,
    PrevTab,
    Report,
    Quit,
}

/// An item of Hatoba's own was chosen from the menu bar.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "app-menu://action")]
pub struct AppMenuEvent {
    pub action: AppMenuAction,
}

#[derive(Debug, Clone, Deserialize, Type)]
// macOS has no tray, so nothing reads them there.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct TrayMenuInput {
    pub open: String,
    pub lock: String,
    pub quit: String,
    pub can_lock: bool,
    /// Installs the newer release that a check found; without a label the menu has no such item.
    pub update: Option<String>,
    pub can_update: bool,
    pub forwards: String,
    pub copy_address: String,
    pub stop_forward: String,
    /// Where a remote forward listens, with `{addr}` for its address on the server.
    pub on_server: String,
    pub socks_proxy: String,
    /// The menu's theme on Windows. Elsewhere the desktop draws the menu in its own.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub appearance: Appearance,
}

/// The WebView sends one only while the window is not focused.
#[derive(Debug, Clone, Deserialize, Type)]
pub struct NotificationInput {
    pub title: String,
    pub body: String,
    pub target: NotificationTarget,
}

/// What a notification is about, which a click on it shows: a tab, and in it a conversation, or
/// a saved host whose forwards stopped. The click brings the window back and sends this to the
/// WebView.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "app://notification-click")]
pub struct NotificationTarget {
    pub tab: Option<String>,
    pub conversation_id: Option<String>,
    pub host_id: Option<String>,
}

/// A second launch handed its arguments to this window; `launch_take` returns them.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "app://launch")]
pub struct LaunchEvent;

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct CliCommandView {
    pub enabled: bool,
    /// The folder added to the user's `PATH` on Windows, the launcher itself on Linux and macOS.
    pub location: String,
    /// Whether that folder is on the `PATH` Hatoba started with. Only Linux reports false: a new
    /// `~/.local/bin` joins the `PATH` at the next sign-in.
    pub on_path: bool,
    /// Other programs may use the saved hosts through the command. Only counts while the command is
    /// on.
    pub access: bool,
    /// An installed copy of `hatoba-cli` under `~/.agents/skills/hatoba-cli` or Claude Code's
    /// global skills directory (`$CLAUDE_CONFIG_DIR/skills/hatoba-cli`, defaulting to
    /// `~/.claude/skills/hatoba-cli`) is older than this version's.
    pub skill_outdated: bool,
}

/// What a program did through the `hatoba` command, newest first in Settings → General.
/// Kept in memory until the vault locks.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct CliActivity {
    pub id: String,
    pub kind: CliActivityKind,
    pub host_id: String,
    pub host_name: String,
    /// The command, or the file's source and target.
    pub detail: String,
    pub started_at: i64,
    pub state: CliActivityState,
    /// The exit status of a command that ended.
    pub status: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CliActivityKind {
    Exec,
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CliActivityState {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "cli://activity")]
pub struct CliActivityEvent {
    pub entries: Vec<CliActivity>,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct UpdateCheck {
    pub current_version: String,
    pub update: Option<AvailableUpdate>,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    /// The release notes in Markdown.
    pub notes: Option<String>,
    /// Unix ms.
    pub published_at: Option<i64>,
    pub release_url: String,
}

/// The version this launch upgraded to, the first time it runs.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct UpgradeNotice {
    pub version: String,
    /// The GitHub release of `version`, even when a newer one is out.
    pub release_url: String,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpdateProgress {
    /// Bytes downloaded so far, and the installer's size when the server sent it.
    Downloading { downloaded: u64, total: Option<u64> },
    /// The download passed the signature check. Hatoba closes, and the installer starts it again.
    Installing,
}

#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "vault://locked")]
pub struct VaultLockedEvent {
    pub reason: LockReason,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LockReason {
    Manual,
    Idle,
    Sleep,
}

/// [`McpServerStatus`] as the `ai://mcp-status` event, which the assistant's crate cannot derive
/// without Tauri.
#[derive(Clone, Serialize, tauri_specta::Event)]
#[serde(transparent)]
#[tauri_specta(event_name = "ai://mcp-status")]
pub struct McpStatusEvent(pub McpServerStatus);

/// The event's type in TypeScript is `McpServerStatus` itself.
impl Type for McpStatusEvent {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        McpServerStatus::definition(types)
    }
}

/// What the browser shows when a sign-in in it comes back to Hatoba, in the app's language. In
/// each text, a zero-width space marks where a line may break inside CJK text.
#[derive(Debug, Clone, Deserialize, Type)]
pub struct SignInPageInput {
    /// The app's language, as `<html lang>` takes it.
    pub lang: String,
    pub dark: bool,
    /// Shown as the code arrives, before Hatoba exchanges it, so it holds however that ends.
    pub finishing: SignInPageText,
    pub cancelled: SignInPageText,
    pub out_of_date: SignInPageText,
    /// The service came back without a code.
    pub failed: SignInPageText,
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct SignInPageText {
    pub title: String,
    pub text: String,
}

/// Sent once a sign-in's page is ready, so the user can open it in another browser.
#[derive(Debug, Clone, Serialize, Type)]
pub struct SignInLink {
    pub url: String,
    /// Whether the default browser opened it.
    pub browser_opened: bool,
}
