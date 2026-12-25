pub mod autostart;
pub mod biometric;
pub mod cli;
pub mod editor;
pub mod idle;
#[cfg(target_os = "linux")]
pub mod linux_chrome;
pub mod login_shell;
#[cfg(windows)]
pub mod native_menu;
pub mod power;
pub mod secrets;
pub mod system;
pub mod window;

pub use hatoba_local::system::os_label;

pub fn platform_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub fn platform() -> crate::dto::Platform {
    match platform_name() {
        "windows" => crate::dto::Platform::Windows,
        "macos" => crate::dto::Platform::Macos,
        _ => crate::dto::Platform::Linux,
    }
}
