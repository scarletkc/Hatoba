use std::borrow::Cow;
use std::path::Path;

use hatoba_core::Vault;
use serde_json::Value;
use tauri::{AppHandle, State};

use crate::commands::settings::stored_prefs;
use crate::dto::{CliActivity, CliCommandView};
use crate::error::{AppError, AppResult};
use crate::launch;
use crate::platform;
use crate::state::AppState;

/// Kept in the local prefs beside the `LocalPrefs` fields, which leave it alone (`merge_prefs`), so
/// only `cli_command_set` writes it.
const PREF: &str = "cli_command";
/// Kept the same way and written only by `cli_access_set`.
const ACCESS_PREF: &str = "cli_access";

/// Each is taken once, and only while the vault is unlocked: a launch during a lock waits for the
/// unlock.
#[tauri::command]
#[specta::specta]
pub fn launch_take(state: State<'_, AppState>) -> AppResult<Vec<Vec<String>>> {
    state.with_unlocked(|_| Ok(launch::QUEUE.take()))
}

#[tauri::command]
#[specta::specta]
pub fn cli_command_get(state: State<'_, AppState>) -> AppResult<CliCommandView> {
    view(&state.vault())
}

/// On macOS this may wait for an administrator's password.
#[tauri::command]
#[specta::specta]
pub async fn cli_command_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<CliCommandView> {
    blocking(move || {
        if enabled {
            platform::cli::install()
        } else {
            platform::cli::uninstall()
        }
    })
    .await?;
    set_flag(&mut state.vault(), PREF, enabled)?;
    crate::cli_access::sync(&app);
    view(&state.vault())
}

/// Turning it on puts the launcher in place again, so one from before it existed runs the command's
/// own commands; on macOS that may wait for an administrator's password.
#[tauri::command]
#[specta::specta]
pub async fn cli_access_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<CliCommandView> {
    if enabled && flag(&state.vault(), PREF)? {
        blocking(platform::cli::install).await?;
    }
    set_flag(&mut state.vault(), ACCESS_PREF, enabled)?;
    crate::cli_access::sync(&app);
    view(&state.vault())
}

#[tauri::command]
#[specta::specta]
pub fn cli_activity_list(state: State<'_, AppState>) -> AppResult<Vec<CliActivity>> {
    state.with_unlocked(|_| Ok(state.cli.activity()))
}

async fn blocking(f: impl FnOnce() -> AppResult<()> + Send + 'static) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal(e.to_string()))?
}

/// The `hatoba-cli` skill shipped with this version of Hatoba.
const BUNDLED_CLI_SKILL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../skills/hatoba-cli/SKILL.md"
));

fn view(vault: &Vault) -> AppResult<CliCommandView> {
    let location = platform::cli::location()?;
    Ok(CliCommandView {
        enabled: flag(vault, PREF)?,
        on_path: platform::cli::on_path(&location),
        location: location.display().to_string(),
        access: flag(vault, ACCESS_PREF)?,
        skill_outdated: skill_outdated(),
    })
}

fn skill_outdated() -> bool {
    dirs::home_dir().is_some_and(|home| skill_outdated_in(&home, BUNDLED_CLI_SKILL))
}

fn skill_outdated_in(home: &Path, bundled: &str) -> bool {
    let path = home
        .join(".agents")
        .join("skills")
        .join("hatoba-cli")
        .join("SKILL.md");
    let Ok(installed) = std::fs::read_to_string(path) else {
        return false;
    };
    normalize_newlines(&installed) != normalize_newlines(bundled)
}

fn normalize_newlines(s: &str) -> Cow<'_, str> {
    if s.contains("\r\n") {
        Cow::Owned(s.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(s)
    }
}

/// Readable while the vault is locked.
pub fn access_on(vault: &Vault) -> bool {
    flag(vault, PREF).unwrap_or(false) && flag(vault, ACCESS_PREF).unwrap_or(false)
}

fn enabled(vault: &Vault) -> AppResult<bool> {
    flag(vault, PREF)
}

fn flag(vault: &Vault, key: &str) -> AppResult<bool> {
    Ok(stored_prefs(vault.local_prefs()?.as_deref())
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

fn set_flag(vault: &mut Vault, key: &str, on: bool) -> AppResult<()> {
    let mut prefs = stored_prefs(vault.local_prefs()?.as_deref());
    prefs.insert(key.to_owned(), Value::Bool(on));
    let json = serde_json::to_string(&prefs).map_err(|e| AppError::internal(e.to_string()))?;
    Ok(vault.set_local_prefs(&json)?)
}

/// An uninstall before a reinstall took it off the `PATH`, or the AppImage moved. Only release
/// builds on Windows and Linux do this; macOS would ask for an administrator's password at launch,
/// and its launcher needs no rewrite when an update adds an own command (`platform::cli`).
pub fn restore(state: &AppState) {
    if cfg!(debug_assertions) || cfg!(target_os = "macos") {
        return;
    }
    if !enabled(&state.vault()).unwrap_or(false) {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = platform::cli::install() {
            tracing::warn!("restoring the hatoba command failed: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use hatoba_core::Vault;

    use super::{
        ACCESS_PREF, BUNDLED_CLI_SKILL, PREF, access_on, enabled, set_flag, skill_outdated_in,
    };
    use crate::commands::settings::merge_prefs;
    use crate::dto::LocalPrefs;

    #[test]
    fn skill_outdated_checks_installed_copy_against_bundled() {
        let dir = std::env::temp_dir().join(format!("hatoba-skill-check-{}", uuid::Uuid::new_v4()));
        let skill_dir = dir.join(".agents").join("skills").join("hatoba-cli");
        let skill_file = skill_dir.join("SKILL.md");

        // Not installed: nothing changes.
        assert!(!skill_outdated_in(&dir, BUNDLED_CLI_SKILL));

        std::fs::create_dir_all(&skill_dir).unwrap();
        // Matching copy: up to date.
        std::fs::write(&skill_file, BUNDLED_CLI_SKILL).unwrap();
        assert!(!skill_outdated_in(&dir, BUNDLED_CLI_SKILL));

        // Windows CRLF line endings with the same text: still up to date.
        let crlf = BUNDLED_CLI_SKILL.replace('\n', "\r\n");
        std::fs::write(&skill_file, crlf).unwrap();
        assert!(!skill_outdated_in(&dir, BUNDLED_CLI_SKILL));

        // Outdated copy: detected.
        std::fs::write(&skill_file, "---\nname: hatoba-cli\n---\nold\n").unwrap();
        assert!(skill_outdated_in(&dir, BUNDLED_CLI_SKILL));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Startup reads the setting before any unlock, so the vault here is never unlocked.
    #[test]
    fn the_setting_needs_no_unlock_and_survives_saving_the_other_prefs() {
        let mut vault = Vault::open_in_memory().unwrap();
        assert!(!enabled(&vault).unwrap());

        set_flag(&mut vault, PREF, true).unwrap();
        let json = merge_prefs(
            vault.local_prefs().unwrap().as_deref(),
            &LocalPrefs::default(),
        );
        vault.set_local_prefs(&json.unwrap()).unwrap();
        assert!(enabled(&vault).unwrap());

        set_flag(&mut vault, PREF, false).unwrap();
        assert!(!enabled(&vault).unwrap());
    }

    #[test]
    fn access_needs_the_command_and_the_setting() {
        let mut vault = Vault::open_in_memory().unwrap();
        assert!(!access_on(&vault));
        set_flag(&mut vault, ACCESS_PREF, true).unwrap();
        assert!(!access_on(&vault));
        set_flag(&mut vault, PREF, true).unwrap();
        assert!(access_on(&vault));
        set_flag(&mut vault, PREF, false).unwrap();
        assert!(!access_on(&vault));
    }
}
