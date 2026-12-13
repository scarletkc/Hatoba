use std::path::{Path, PathBuf};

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
    let claude_config_dir = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    skill_outdated_in(
        dirs::home_dir().as_deref(),
        claude_config_dir.as_deref(),
        BUNDLED_CLI_SKILL,
    )
}

fn skill_outdated_in(home: Option<&Path>, claude_config_dir: Option<&Path>, bundled: &str) -> bool {
    let Some(bundled_version) = skill_version(bundled) else {
        return false;
    };
    let mut paths = Vec::with_capacity(2);
    if let Some(home) = home {
        paths.push(
            home.join(".agents")
                .join("skills")
                .join("hatoba-cli")
                .join("SKILL.md"),
        );
    }
    // `skills` CLI writes the canonical global copy to `~/.agents/skills`, except copy-mode
    // installs targeting only Claude Code (`-a claude-code`) which write only under
    // `$CLAUDE_CONFIG_DIR` (or `~/.claude` when unset/empty).
    if let Some(claude) = claude_config_dir
        .map(Path::to_path_buf)
        .or_else(|| home.map(|h| h.join(".claude")))
    {
        paths.push(claude.join("skills").join("hatoba-cli").join("SKILL.md"));
    }
    // Installed copies come from main, so a newer copy is not out of date; a copy from before
    // version metadata existed has no version and is treated as out of date.
    paths.into_iter().any(|path| {
        let Ok(installed) = std::fs::read_to_string(path) else {
            return false;
        };
        match skill_version(&installed) {
            Some(installed_version) => installed_version < bundled_version,
            None => true,
        }
    })
}

/// Matches `VERSION` in `scripts/release/version.mjs`: `MAJOR.MINOR.PATCH` with an optional
/// `-alpha.N`, `-beta.N`, or `-rc.N` prerelease suffix. Field order defines `Ord`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ReleaseVersion {
    major: u64,
    minor: u64,
    patch: u64,
    stage: u8,
    number: u64,
}

fn skill_version(text: &str) -> Option<ReleaseVersion> {
    let (fields, _) = hatoba_ai::skills::parse_skill_md(text).ok()?;
    let version = fields
        .get("metadata")?
        .as_object()?
        .get("hatoba-version")?
        .as_str()?;
    parse_release_version(version.trim())
}

fn parse_release_version(version: &str) -> Option<ReleaseVersion> {
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let mut parts = core.split('.');
    let major = parse_nonneg(parts.next()?)?;
    let minor = parse_nonneg(parts.next()?)?;
    let patch = parse_nonneg(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let (stage, number) = match pre {
        None => (3, 0),
        Some(pre) => {
            let (label, num) = pre.split_once('.')?;
            let stage = match label {
                "alpha" => 0,
                "beta" => 1,
                "rc" => 2,
                _ => return None,
            };
            (stage, parse_nonneg(num)?)
        }
    };
    Some(ReleaseVersion {
        major,
        minor,
        patch,
        stage,
        number,
    })
}

fn parse_nonneg(s: &str) -> Option<u64> {
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    s.parse().ok()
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
    fn skill_outdated_compares_version_metadata() {
        let dir = std::env::temp_dir().join(format!("hatoba-skill-check-{}", uuid::Uuid::new_v4()));
        let skill_dir = dir.join(".agents").join("skills").join("hatoba-cli");
        let skill_file = skill_dir.join("SKILL.md");
        let bundled = "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.8.5\"\n---\nbody\n";

        // Not installed: nothing changes.
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

        std::fs::create_dir_all(&skill_dir).unwrap();
        // Matching copy: up to date.
        std::fs::write(&skill_file, bundled).unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

        // Windows CRLF line endings with the same version: up to date.
        std::fs::write(&skill_file, bundled.replace('\n', "\r\n")).unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

        // UTF-8 BOM prefix with the same version: up to date (not falsely treated as unversioned).
        std::fs::write(&skill_file, format!("\u{feff}{bundled}")).unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

        // Same version with edited body (e.g. main updated before next release): not outdated.
        std::fs::write(
            &skill_file,
            "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.8.5\"\n---\nnewer body on main\n",
        )
        .unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

        // Newer version installed from main before upgrading the app: not outdated.
        std::fs::write(
            &skill_file,
            "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.9.0\"\n---\nnewer release\n",
        )
        .unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

        // Older version or prerelease of the bundled version: outdated.
        std::fs::write(
            &skill_file,
            "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.8.4\"\n---\nold\n",
        )
        .unwrap();
        assert!(skill_outdated_in(Some(&dir), None, bundled));
        std::fs::write(
            &skill_file,
            "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.8.5-rc.1\"\n---\nrc\n",
        )
        .unwrap();
        assert!(skill_outdated_in(Some(&dir), None, bundled));

        // Legacy copy without version metadata: outdated.
        std::fs::write(&skill_file, "---\nname: hatoba-cli\n---\nold\n").unwrap();
        assert!(skill_outdated_in(Some(&dir), None, bundled));
        // Even against the real bundled skill shipped with this repo.
        assert!(skill_outdated_in(Some(&dir), None, BUNDLED_CLI_SKILL));
        std::fs::write(&skill_file, BUNDLED_CLI_SKILL).unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, BUNDLED_CLI_SKILL));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skill_outdated_checks_claude_code_dir() {
        let dir =
            std::env::temp_dir().join(format!("hatoba-claude-skill-{}", uuid::Uuid::new_v4()));
        let agents_skill = dir
            .join(".agents")
            .join("skills")
            .join("hatoba-cli")
            .join("SKILL.md");
        let claude_skill = dir
            .join(".claude")
            .join("skills")
            .join("hatoba-cli")
            .join("SKILL.md");
        let custom_claude_dir = dir.join("custom-claude");
        let custom_claude_skill = custom_claude_dir
            .join("skills")
            .join("hatoba-cli")
            .join("SKILL.md");
        let bundled = "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.8.5\"\n---\nbody\n";
        let old = "---\nname: hatoba-cli\nmetadata:\n  hatoba-version: \"0.8.4\"\n---\nold\n";

        // Copy-mode install into ~/.claude when ~/.agents has nothing.
        std::fs::create_dir_all(claude_skill.parent().unwrap()).unwrap();
        std::fs::write(&claude_skill, old).unwrap();
        assert!(skill_outdated_in(Some(&dir), None, bundled));

        // Current ~/.agents copy does not hide an outdated ~/.claude copy.
        std::fs::create_dir_all(agents_skill.parent().unwrap()).unwrap();
        std::fs::write(&agents_skill, bundled).unwrap();
        assert!(skill_outdated_in(Some(&dir), None, bundled));

        // When CLAUDE_CONFIG_DIR is set, that directory is checked instead of ~/.claude.
        std::fs::create_dir_all(custom_claude_skill.parent().unwrap()).unwrap();
        std::fs::write(&custom_claude_skill, bundled).unwrap();
        assert!(!skill_outdated_in(
            Some(&dir),
            Some(&custom_claude_dir),
            bundled
        ));
        std::fs::write(&custom_claude_skill, old).unwrap();
        assert!(skill_outdated_in(
            Some(&dir),
            Some(&custom_claude_dir),
            bundled
        ));

        // Both default locations up to date: not outdated.
        std::fs::write(&claude_skill, bundled).unwrap();
        assert!(!skill_outdated_in(Some(&dir), None, bundled));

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
