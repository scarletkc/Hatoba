//! Launch at login via the platform's own mechanism, so the OS remains the source of truth:
//!
//! - macOS: a LaunchAgent plist in `~/Library/LaunchAgents/<identifier>.plist`.
//! - Windows: an `<identifier>` value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
//!   accounting for Task Manager's `StartupApproved\Run` disable flag. Tauri's uninstaller deletes
//!   the value named after the product also when an upgrade by hand runs it, so this one is named
//!   after the identifier and `windows/installer-hooks.nsh` deletes it on an uninstall.
//! - Linux: an XDG desktop entry in `$XDG_CONFIG_HOME/autostart/<identifier>.desktop` (using
//!   `APPIMAGE` when running from an AppImage).

use std::path::Path;

use crate::error::{AppError, AppResult, ErrorCode};

/// Reports whether Hatoba is configured to launch at login. Debug builds return `false` so
/// development runs never read or overwrite the installed app's shared identifier entry.
pub fn is_enabled() -> AppResult<bool> {
    if cfg!(debug_assertions) {
        return Ok(false);
    }
    imp::is_enabled()
}

/// Enables or disables launch at login. Debug builds no-op so development runs never point the
/// installed app's startup entry at `target/debug`.
pub fn set_enabled(enabled: bool) -> AppResult<()> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    imp::set_enabled(enabled)
}

/// Rewrites the startup entry on launch when enabled so a moved AppImage or relocated binary keeps
/// working. Skipped in debug builds so development runs never overwrite the installed app's entry.
pub fn restore() {
    if cfg!(debug_assertions) {
        return;
    }
    std::thread::spawn(|| {
        if imp::is_enabled().unwrap_or(false)
            && let Err(e) = imp::set_enabled(true)
        {
            tracing::warn!("refreshing launch at login failed: {e}");
        }
    });
}

const IDENTIFIER: &str = env!("HATOBA_IDENTIFIER");

#[cfg_attr(windows, allow(dead_code))]
fn write_if_changed(path: &Path, contents: &str) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == contents.as_bytes()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, contents)
}

#[cfg_attr(windows, allow(dead_code))]
fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// LaunchAgent plist for macOS. `LimitLoadToSessionType = Aqua` restricts it to GUI login sessions.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn macos_plist(label: &str, exe: &Path) -> AppResult<String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| AppError::internal("executable path is not valid UTF-8"))?;
    let label = xml_escape(label);
    let exe = xml_escape(exe);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{exe}</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>LimitLoadToSessionType</key>\n\
         \t<string>Aqua</string>\n\
         </dict>\n\
         </plist>\n"
    ))
}

/// Parses `launchctl print-disabled gui/<uid>` output to detect whether macOS disabled `label`.
/// Ventura+ prints `disabled`/`enabled`; older macOS releases print `true`/`false`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn launchctl_service_disabled(output: &str, label: &str) -> bool {
    for line in output.lines() {
        let Some((raw_key, raw_val)) = line.split_once("=>") else {
            continue;
        };
        let key = raw_key
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or_else(|| raw_key.trim());
        if key == label {
            return matches!(raw_val.trim(), "disabled" | "true");
        }
    }
    false
}

/// Writes the macOS LaunchAgent plist and clears any prior `launchd` disabled state. If macOS
/// keeps the agent disabled (for example via System Settings Login Items), removes the unusable
/// plist and returns an error so the UI reports the failure instead of snapping back silently.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn enable_macos_plist(
    path: &Path,
    contents: &str,
    mut enable_service: impl FnMut(),
    mut is_disabled: impl FnMut() -> bool,
) -> AppResult<()> {
    if is_disabled() {
        enable_service();
        if is_disabled() {
            let _ = remove_if_exists(path);
            return Err(AppError::new(
                ErrorCode::LoginItemBlocked,
                "launch at login is disabled in macOS Login Items",
            ));
        }
    }
    write_if_changed(path, contents)?;
    if is_disabled() {
        let _ = remove_if_exists(path);
        return Err(AppError::new(
            ErrorCode::LoginItemBlocked,
            "launch at login is disabled in macOS Login Items",
        ));
    }
    Ok(())
}

/// Quotes an executable path for a Freedesktop `.desktop` `Exec=` key. General string unescaping
/// runs before `Exec=` quote unescaping (e.g. GLib `GKeyFile`), so `\` becomes `\\\\` and `"`,
/// `` ` ``, `$` become `\\"`, `` \\` ``, `\\$`. `%` is rejected because GLib rejects `%%` in the
/// executable token.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_exec_quote(exe: &Path) -> AppResult<String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| AppError::internal("executable path is not valid UTF-8"))?;
    if exe.contains(['\r', '\n', '\0', '%']) {
        return Err(AppError::internal(
            "executable path contains an unsupported character",
        ));
    }
    let mut out = String::with_capacity(exe.len() + 2);
    out.push('"');
    for ch in exe.chars() {
        match ch {
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    Ok(out)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_desktop_entry(exe: &Path) -> AppResult<String> {
    let exec = desktop_exec_quote(exe)?;
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=Hatoba\n\
         Exec={exec}\n\
         X-GNOME-Autostart-enabled=true\n"
    ))
}

/// Linux desktop startup managers disable an autostart entry without deleting the file by setting
/// `Hidden=true` or `X-GNOME-Autostart-enabled=false` inside `[Desktop Entry]`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_entry_enabled(contents: &str) -> bool {
    let mut in_desktop_entry = false;
    let mut hidden = false;
    let mut gnome_enabled = true;
    for raw in contents.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Hidden" => hidden = val.trim().eq_ignore_ascii_case("true"),
            "X-GNOME-Autostart-enabled" => {
                gnome_enabled = !val.trim().eq_ignore_ascii_case("false");
            }
            _ => {}
        }
    }
    !hidden && gnome_enabled
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_run_command(exe: &Path) -> AppResult<String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| AppError::internal("executable path is not valid UTF-8"))?;
    if exe.contains(['"', '\r', '\n', '\0']) {
        return Err(AppError::internal(
            "executable path contains an unsupported character",
        ));
    }
    Ok(format!("\"{exe}\""))
}

/// Windows Task Manager disables a `Run` entry by writing a binary value under
/// `Explorer\StartupApproved\Run` whose first byte is odd (`0x03`, `0x07`, ...). Even bytes
/// (`0x02`, `0x06`, ...) or an absent value mean enabled.
#[cfg_attr(not(windows), allow(dead_code))]
fn startup_approved_enabled(bytes: Option<&[u8]>) -> bool {
    match bytes.and_then(|b| b.first()) {
        Some(&first) => first % 2 == 0,
        None => true,
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::PathBuf;
    use std::process::Command;

    use super::{
        IDENTIFIER, enable_macos_plist, launchctl_service_disabled, macos_plist, remove_if_exists,
    };
    use crate::error::{AppError, AppResult};

    fn plist_path() -> AppResult<PathBuf> {
        let home = dirs::home_dir().ok_or_else(|| AppError::internal("no home folder"))?;
        Ok(home
            .join("Library/LaunchAgents")
            .join(format!("{IDENTIFIER}.plist")))
    }

    fn gui_domain() -> String {
        // SAFETY: `getuid` has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        format!("gui/{uid}")
    }

    fn is_launchd_disabled() -> bool {
        let output = match Command::new("/bin/launchctl")
            .args(["print-disabled", &gui_domain()])
            .output()
        {
            Ok(out) if out.status.success() => out,
            _ => return false,
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        launchctl_service_disabled(&stdout, IDENTIFIER)
    }

    pub fn is_enabled() -> AppResult<bool> {
        if !plist_path()?.is_file() {
            return Ok(false);
        }
        Ok(!is_launchd_disabled())
    }

    pub fn set_enabled(enabled: bool) -> AppResult<()> {
        let path = plist_path()?;
        if enabled {
            let exe = std::env::current_exe()?;
            let contents = macos_plist(IDENTIFIER, &exe)?;
            let target = format!("{}/{IDENTIFIER}", gui_domain());
            enable_macos_plist(
                &path,
                &contents,
                || {
                    let _ = Command::new("/bin/launchctl")
                        .args(["enable", &target])
                        .status();
                },
                is_launchd_disabled,
            )?;
        } else {
            remove_if_exists(&path)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::PathBuf;

    use super::{
        IDENTIFIER, desktop_entry_enabled, linux_desktop_entry, remove_if_exists, write_if_changed,
    };
    use crate::error::{AppError, AppResult};

    fn desktop_path() -> AppResult<PathBuf> {
        let config = dirs::config_dir().ok_or_else(|| AppError::internal("no config folder"))?;
        Ok(config
            .join("autostart")
            .join(format!("{IDENTIFIER}.desktop")))
    }

    fn current_exe() -> std::io::Result<PathBuf> {
        // An AppImage runs from a temporary mount that disappears on exit; `APPIMAGE` names the
        // actual file.
        match std::env::var_os("APPIMAGE") {
            Some(appimage) if !appimage.is_empty() => Ok(PathBuf::from(appimage)),
            _ => std::env::current_exe(),
        }
    }

    pub fn is_enabled() -> AppResult<bool> {
        let path = desktop_path()?;
        match std::fs::read_to_string(&path) {
            Ok(contents) => Ok(desktop_entry_enabled(&contents)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub fn set_enabled(enabled: bool) -> AppResult<()> {
        let path = desktop_path()?;
        if enabled {
            let exe = current_exe()?;
            let contents = linux_desktop_entry(&exe)?;
            write_if_changed(&path, &contents)?;
        } else {
            remove_if_exists(&path)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

    use super::{IDENTIFIER, startup_approved_enabled, windows_run_command};
    use crate::error::AppResult;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const STARTUP_APPROVED_KEY: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    pub fn is_enabled() -> AppResult<bool> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let run = match hkcu.open_subkey_with_flags(RUN_KEY, KEY_READ) {
            Ok(key) => key,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        let has_entry = match run.get_value::<String, _>(IDENTIFIER) {
            Ok(val) => !val.trim().is_empty(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        if !has_entry {
            return Ok(false);
        }
        let approved = hkcu
            .open_subkey_with_flags(STARTUP_APPROVED_KEY, KEY_READ)
            .ok()
            .and_then(|key| key.get_raw_value(IDENTIFIER).ok());
        Ok(startup_approved_enabled(
            approved.as_ref().map(|v| &v.bytes[..]),
        ))
    }

    pub fn set_enabled(enabled: bool) -> AppResult<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if enabled {
            let exe = std::env::current_exe()?;
            let command = windows_run_command(&exe)?;
            let (run, _) = hkcu.create_subkey(RUN_KEY)?;
            run.set_value(IDENTIFIER, &command)?;
            // Clear any prior Task Manager disable override so the entry actually runs.
            delete_value_if_exists(&hkcu, STARTUP_APPROVED_KEY, IDENTIFIER)?;
        } else {
            delete_value_if_exists(&hkcu, RUN_KEY, IDENTIFIER)?;
            delete_value_if_exists(&hkcu, STARTUP_APPROVED_KEY, IDENTIFIER)?;
        }
        Ok(())
    }

    fn delete_value_if_exists(root: &RegKey, subkey: &str, name: &str) -> std::io::Result<()> {
        let key = match root.open_subkey_with_flags(subkey, KEY_SET_VALUE) {
            Ok(key) => key,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        match key.delete_value(name) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn macos_plist_escapes_xml_and_sets_aqua_session() {
        let plist = macos_plist(
            "app.hatoba.desktop",
            Path::new("/Applications/Hatoba & Co's <App>/Contents/MacOS/Hatoba"),
        )
        .unwrap();
        assert!(plist.contains("<string>app.hatoba.desktop</string>"));
        assert!(plist.contains(
            "<string>/Applications/Hatoba &amp; Co&apos;s &lt;App&gt;/Contents/MacOS/Hatoba</string>"
        ));
        assert!(plist.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(plist.contains("<key>LimitLoadToSessionType</key>\n\t<string>Aqua</string>"));
    }

    #[test]
    fn macos_launchctl_disabled_parser_handles_modern_and_legacy_output() {
        let modern = "\tdisabled services = {\n\
                      \t\t\"app.hatoba.desktop\" => disabled\n\
                      \t\t\"com.example.other\" => enabled\n\
                      \t}\n";
        assert!(launchctl_service_disabled(modern, "app.hatoba.desktop"));
        assert!(!launchctl_service_disabled(modern, "com.example.other"));
        assert!(!launchctl_service_disabled(modern, "com.example.missing"));

        let legacy = "\t\"app.hatoba.desktop\" => true\n\
                      \t\"com.example.other\" => false\n";
        assert!(launchctl_service_disabled(legacy, "app.hatoba.desktop"));
        assert!(!launchctl_service_disabled(legacy, "com.example.other"));
    }

    #[test]
    fn macos_enable_errors_and_removes_plist_when_launchd_stays_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.hatoba.desktop.plist");
        let contents = macos_plist(
            "app.hatoba.desktop",
            Path::new("/Applications/Hatoba.app/Contents/MacOS/Hatoba"),
        )
        .unwrap();

        let err = enable_macos_plist(&path, &contents, || {}, || true).unwrap_err();
        assert_eq!(err.code, ErrorCode::LoginItemBlocked);
        assert!(!path.exists());

        // An existing unusable plist is also cleaned up when enabling stays blocked.
        std::fs::write(&path, &contents).unwrap();
        let err = enable_macos_plist(&path, &contents, || {}, || true).unwrap_err();
        assert_eq!(err.code, ErrorCode::LoginItemBlocked);
        assert!(!path.exists());
    }

    #[test]
    fn macos_enable_clears_disabled_state_and_writes_plist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.hatoba.desktop.plist");
        let contents = macos_plist(
            "app.hatoba.desktop",
            Path::new("/Applications/Hatoba.app/Contents/MacOS/Hatoba"),
        )
        .unwrap();

        let disabled = std::cell::Cell::new(true);
        enable_macos_plist(&path, &contents, || disabled.set(false), || disabled.get()).unwrap();
        assert!(!disabled.get());
        assert!(path.is_file());
    }

    #[test]
    fn linux_desktop_entry_quotes_and_escapes_exec_path() {
        let entry =
            linux_desktop_entry(Path::new(r#"/opt/My Apps/Hatoba $100 "dev" `x`\hatoba"#)).unwrap();
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains(r#"Exec="/opt/My Apps/Hatoba \\$100 \\"dev\\" \\`x\\`\\\\hatoba""#));
        assert!(entry.contains("X-GNOME-Autostart-enabled=true\n"));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_builds_do_not_touch_installed_autostart() {
        assert!(!is_enabled().unwrap());
        set_enabled(true).unwrap();
        assert!(!is_enabled().unwrap());
    }

    #[test]
    fn linux_desktop_entry_rejects_newlines() {
        assert!(linux_desktop_entry(Path::new("/opt/hatoba\nExec=evil")).is_err());
    }

    #[test]
    fn linux_desktop_entry_rejects_percent_in_path() {
        assert!(linux_desktop_entry(Path::new("/tmp/x/pct%100/Hatoba")).is_err());
    }

    #[test]
    fn linux_desktop_entry_enabled_respects_hidden_and_gnome_flag() {
        let enabled = linux_desktop_entry(Path::new("/usr/bin/hatoba")).unwrap();
        assert!(desktop_entry_enabled(&enabled));

        let hidden = format!("{enabled}Hidden=true\n");
        assert!(!desktop_entry_enabled(&hidden));

        let gnome_disabled = "[Desktop Entry]\n\
                              Type=Application\n\
                              Name=Hatoba\n\
                              Exec=\"/usr/bin/hatoba\"\n\
                              X-GNOME-Autostart-enabled=false\n";
        assert!(!desktop_entry_enabled(gnome_disabled));

        // Keys under another section do not disable `[Desktop Entry]`.
        let other_section = format!("{enabled}\n[Desktop Action Extra]\nHidden=true\n");
        assert!(desktop_entry_enabled(&other_section));
    }

    #[test]
    fn windows_run_command_quotes_executable() {
        assert_eq!(
            windows_run_command(Path::new(r"C:\Program Files\Hatoba\Hatoba.exe")).unwrap(),
            r#""C:\Program Files\Hatoba\Hatoba.exe""#
        );
        assert!(windows_run_command(Path::new("C:\\bad\"path\\Hatoba.exe")).is_err());
    }

    #[test]
    fn windows_startup_approved_flags_distinguish_enabled_and_disabled() {
        assert!(startup_approved_enabled(None));
        assert!(startup_approved_enabled(Some(&[2, 0, 0, 0])));
        assert!(startup_approved_enabled(Some(&[6, 0, 0, 0])));
        assert!(!startup_approved_enabled(Some(&[3, 0, 0, 0])));
        assert!(!startup_approved_enabled(Some(&[7, 0, 0, 0])));
    }

    #[test]
    fn file_write_and_remove_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir
            .path()
            .join("LaunchAgents")
            .join("app.hatoba.desktop.plist");

        assert!(!file.is_file());
        // Removing a missing file succeeds.
        remove_if_exists(&file).unwrap();

        let content = macos_plist(
            "app.hatoba.desktop",
            Path::new("/Applications/Hatoba.app/Contents/MacOS/Hatoba"),
        )
        .unwrap();
        write_if_changed(&file, &content).unwrap();
        assert!(file.is_file());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), content);

        // Writing identical content is idempotent.
        write_if_changed(&file, &content).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), content);

        remove_if_exists(&file).unwrap();
        assert!(!file.is_file());
        remove_if_exists(&file).unwrap();
    }
}
