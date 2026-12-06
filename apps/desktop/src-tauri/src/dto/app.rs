use serde::{Deserialize, Serialize};
use specta::Type;

use super::McpServerStatus;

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
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Scoop,
    Aur,
    Other,
}

/// Off while maximized, fullscreen or tiled, and off without a compositor. The WebView mirrors it
/// to `:root[data-floating]`; `window_floating` reports the same value.
#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "window://chrome")]
pub struct WindowChromeEvent {
    pub floating: bool,
}

#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "window://close-prompt")]
pub struct ClosePromptEvent;

#[derive(Debug, Clone, Serialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "tray://update")]
pub struct TrayUpdateEvent;

#[derive(Debug, Clone, Deserialize, Type)]
// macOS has no tray, so nothing reads them there.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct TrayMenuInput {
    pub open: String,
    pub lock: String,
    pub quit: String,
    pub can_lock: bool,
    pub update: Option<String>,
    pub can_update: bool,
    pub forwards: String,
    pub copy_address: String,
    pub stop_forward: String,
    pub on_server: String,
    pub socks_proxy: String,
}

/// The WebView sends one only while the window is not focused.
#[derive(Debug, Clone, Deserialize, Type)]
pub struct NotificationInput {
    pub title: String,
    pub body: String,
    pub target: NotificationTarget,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type, tauri_specta::Event)]
#[tauri_specta(event_name = "app://notification-click")]
pub struct NotificationTarget {
    pub tab: Option<String>,
    pub conversation_id: Option<String>,
    pub host_id: Option<String>,
}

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
}

/// Kept in memory until the vault locks.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct CliActivity {
    pub id: String,
    pub kind: CliActivityKind,
    pub host_id: String,
    pub host_name: String,
    pub detail: String,
    pub started_at: i64,
    pub state: CliActivityState,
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
    pub notes: Option<String>,
    /// Unix ms.
    pub published_at: Option<i64>,
    pub release_url: String,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpdateProgress {
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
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

impl Type for McpStatusEvent {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        McpServerStatus::definition(types)
    }
}
