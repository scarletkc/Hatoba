//! The usage statistics that PRIVACY.md describes: at most one report per device and UTC day,
//! without an identifier, to the Worker in `workers/telemetry`. Nothing is recorded or sent before
//! the user has seen the notice, or while the statistics are off.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{Datelike, Days, NaiveDate, Utc};
use hatoba_core::vault::Vault;
use hatoba_ssh::ServerOs;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Runtime};

use crate::dto::{LocalPrefs, PackageManager, TelemetryLocale};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, MutexExt};
use crate::{platform, prefs, update};

const ENDPOINT: &str = "https://telemetry.hatoba.fog.moe/v1/report";
const OTHER: &str = "other";

/// `workers/telemetry/src/values.json` names each value that the Worker counts.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum UsedFeature {
    Ssh,
    Telnet,
    Serial,
    LocalTerminal,
    Sftp,
    PortForwarding,
    Snippets,
    Ai,
    Mcp,
    Sync,
    /// The `hatoba` command on a saved host.
    Command,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Used {
    features: BTreeSet<UsedFeature>,
    ai_providers: BTreeSet<String>,
    servers: BTreeSet<String>,
}

/// Kept on this device. The days are in UTC.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct Record {
    sent_on: Option<NaiveDate>,
    /// The day that `used` is of.
    day: Option<NaiveDate>,
    used: Used,
    /// What the day of use before `day` used. It is over, so the next report can take it.
    before: Option<Used>,
}

#[derive(Debug, Serialize)]
struct Report {
    version: String,
    os: &'static str,
    os_version: Option<String>,
    arch: &'static str,
    install: Option<&'static str>,
    language: String,
    system_language: String,
    first_this_week: bool,
    first_this_month: bool,
    last_day_used: Option<Used>,
}

impl Record {
    fn read(vault: &Vault) -> AppResult<Self> {
        Ok(vault
            .telemetry()?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    fn write(&self, vault: &mut Vault) -> AppResult<()> {
        let json = serde_json::to_string(self).map_err(|e| AppError::internal(e.to_string()))?;
        Ok(vault.set_telemetry(&json)?)
    }

    fn start_day(&mut self, today: NaiveDate) {
        if self.day == Some(today) {
            return;
        }
        let used = std::mem::take(&mut self.used);
        // A day whose report never went out is dropped here.
        self.before = self.day.map(|_| used);
        self.day = Some(today);
    }

    fn report(&self, today: NaiveDate, about: About) -> Report {
        let month = |d: NaiveDate| (d.year(), d.month());
        Report {
            version: about.version,
            os: platform::platform_name(),
            os_version: platform::system::os_major_version(),
            arch: std::env::consts::ARCH,
            install: about.install,
            language: about.locale.language,
            system_language: about.locale.system_language,
            first_this_week: self
                .sent_on
                .is_none_or(|d| d.iso_week() != today.iso_week()),
            first_this_month: self.sent_on.is_none_or(|d| month(d) != month(today)),
            last_day_used: self.before.clone(),
        }
    }
}

struct About {
    version: String,
    install: Option<&'static str>,
    locale: TelemetryLocale,
}

impl About {
    fn new<R: Runtime>(app: &AppHandle<R>, locale: TelemetryLocale) -> Self {
        Self {
            version: app.package_info().version.to_string(),
            install: install_channel(app),
            locale,
        }
    }
}

/// `None` for a development build, which sends nothing. winget and the Microsoft Store run the
/// NSIS installer, which leaves no trace of them.
fn install_channel<R: Runtime>(app: &AppHandle<R>) -> Option<&'static str> {
    if tauri::is_dev() {
        return None;
    }
    match update::package_manager(app) {
        Some(PackageManager::Scoop) => return Some("scoop"),
        Some(PackageManager::Aur) => return Some("aur"),
        Some(PackageManager::Other) => return Some("package_manager"),
        None => {}
    }
    match tauri::utils::platform::bundle_type()? {
        BundleType::Nsis => Some("nsis"),
        BundleType::Deb => Some("deb"),
        BundleType::AppImage => Some("appimage"),
        BundleType::App => Some("app"),
        _ => None,
    }
}

fn today() -> NaiveDate {
    Utc::now().date_naive()
}

fn on(prefs: &LocalPrefs) -> bool {
    prefs.usage_statistics && prefs.usage_notice_seen
}

pub fn used(state: &AppState, feature: UsedFeature) {
    note(state, move |used| {
        used.features.insert(feature);
    });
}

pub fn ai_used(state: &AppState, provider: String) {
    note(state, move |used| {
        used.features.insert(UsedFeature::Ai);
        used.ai_providers.insert(provider);
    });
}

/// `os` is what the server names in its SSH identification string.
pub fn ssh_used(state: &AppState, os: Option<ServerOs>) {
    note(state, move |used| {
        used.features.insert(UsedFeature::Ssh);
        used.servers
            .insert(os.map_or(OTHER, ServerOs::as_str).to_owned());
    });
}

/// In the background: the caller may hold the vault, or be about to answer the user.
fn note(state: &AppState, add: impl FnOnce(&mut Used) + Send + 'static) {
    let vault = Arc::clone(&state.vault);
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = add_to(&mut vault.lock_unpoisoned(), today(), add) {
            tracing::debug!("use not recorded for the statistics: {}", e.detail);
        }
    });
}

fn add_to(vault: &mut Vault, today: NaiveDate, add: impl FnOnce(&mut Used)) -> AppResult<()> {
    if !on(&prefs::read(vault)?) {
        return Ok(());
    }
    let stored = Record::read(vault)?;
    let mut record = stored.clone();
    record.start_day(today);
    add(&mut record.used);
    if record == stored {
        return Ok(());
    }
    record.write(vault)
}

/// Deletes what was not sent. The day of the last report stays, so that turning the statistics on
/// again doesn't send a second one that day.
pub fn forget(vault: &mut Vault) -> AppResult<()> {
    let stored = Record::read(vault)?;
    let kept = Record {
        sent_on: stored.sent_on,
        ..Record::default()
    };
    if kept == stored {
        return Ok(());
    }
    kept.write(vault)
}

/// Sends today's report unless it has gone out.
pub async fn report(app: &AppHandle, locale: TelemetryLocale) -> AppResult<()> {
    let about = About::new(app, locale);
    if about.install.is_none() {
        return Ok(());
    }
    let state = crate::state::state(app);
    let today = today();
    let due = state
        .with_unlocked_blocking(move |v| due(v, today, about))
        .await?;
    let Some(report) = due else {
        return Ok(());
    };
    send(ENDPOINT, &report, state.app_proxy.reqwest()).await?;
    state.vault_blocking(move |v| sent(v, today)).await
}

fn due(vault: &mut Vault, today: NaiveDate, about: About) -> AppResult<Option<Report>> {
    if !on(&prefs::read(vault)?) {
        return Ok(None);
    }
    let mut record = Record::read(vault)?;
    if record.sent_on == Some(today) {
        return Ok(None);
    }
    record.start_day(today);
    record.write(vault)?;
    Ok(Some(record.report(today, about)))
}

fn sent(vault: &mut Vault, today: NaiveDate) -> AppResult<()> {
    let mut record = Record::read(vault)?;
    record.sent_on = Some(today);
    record.before = None;
    record.write(vault)
}

async fn send(endpoint: &str, report: &Report, proxy: Option<reqwest::Proxy>) -> AppResult<()> {
    let body = serde_json::to_vec(report).map_err(|e| AppError::internal(e.to_string()))?;
    let status = update::client(proxy)?
        .post(endpoint)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| update::unreachable(&e))?
        .status();
    // Any other answer would be the same the next time.
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(AppError::internal(format!(
            "the usage statistics answered HTTP {status}"
        )));
    }
    Ok(())
}

/// The next report as it would go out now.
pub async fn preview(app: &AppHandle, locale: TelemetryLocale) -> AppResult<String> {
    let about = About::new(app, locale);
    crate::state::state(app)
        .vault_blocking(move |v| {
            let mut record = Record::read(v)?;
            let today = today();
            let day = if record.sent_on == Some(today) {
                today + Days::new(1)
            } else {
                today
            };
            record.start_day(day);
            serde_json::to_string_pretty(&record.report(day, about))
                .map_err(|e| AppError::internal(e.to_string()))
        })
        .await
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    /// From 2026-12-28, a Monday.
    fn day(n: u64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 28).unwrap() + Days::new(n)
    }

    fn vault(prefs: Value) -> Vault {
        let mut vault = Vault::open_in_memory().unwrap();
        vault.set_local_prefs(&prefs.to_string()).unwrap();
        vault
    }

    fn seen() -> Vault {
        vault(json!({"usage_notice_seen": true}))
    }

    fn about() -> About {
        About {
            version: "0.9.4".into(),
            install: Some("nsis"),
            locale: TelemetryLocale {
                language: "en".into(),
                system_language: "ko".into(),
            },
        }
    }

    fn use_on(vault: &mut Vault, day: NaiveDate, feature: UsedFeature) {
        add_to(vault, day, |used| {
            used.features.insert(feature);
        })
        .unwrap();
    }

    fn features(report: &Report) -> Option<Vec<UsedFeature>> {
        let used = report.last_day_used.as_ref()?;
        Some(used.features.iter().copied().collect())
    }

    #[test]
    fn nothing_is_kept_or_due_before_the_notice_or_while_off() {
        for prefs in [
            json!({}),
            json!({"usage_notice_seen": true, "usage_statistics": false}),
        ] {
            let mut vault = vault(prefs);
            use_on(&mut vault, day(0), UsedFeature::Ssh);
            assert!(due(&mut vault, day(0), about()).unwrap().is_none());
            assert_eq!(vault.telemetry().unwrap(), None);
        }
    }

    #[test]
    fn a_day_has_one_report_with_what_the_last_day_of_use_used() {
        let mut vault = seen();
        let first = due(&mut vault, day(0), about()).unwrap().unwrap();
        assert!(first.first_this_week && first.first_this_month);
        assert_eq!(features(&first), None);
        sent(&mut vault, day(0)).unwrap();
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        use_on(&mut vault, day(0), UsedFeature::Sftp);
        assert!(due(&mut vault, day(0), about()).unwrap().is_none());

        // Nobody used Hatoba on Tuesday.
        let next = due(&mut vault, day(2), about()).unwrap().unwrap();
        assert!(!next.first_this_week && !next.first_this_month);
        assert_eq!(
            features(&next),
            Some(vec![UsedFeature::Ssh, UsedFeature::Sftp])
        );
        sent(&mut vault, day(2)).unwrap();
        let last = due(&mut vault, day(7), about()).unwrap().unwrap();
        assert!(last.first_this_week && last.first_this_month);
        assert_eq!(features(&last), Some(vec![]));
    }

    #[test]
    fn a_report_that_failed_is_due_again_that_day_and_dropped_after_it() {
        let mut vault = seen();
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        for _ in 0..2 {
            let report = due(&mut vault, day(1), about()).unwrap().unwrap();
            assert_eq!(features(&report), Some(vec![UsedFeature::Ssh]));
        }
        use_on(&mut vault, day(1), UsedFeature::Ai);
        let report = due(&mut vault, day(2), about()).unwrap().unwrap();
        assert_eq!(features(&report), Some(vec![UsedFeature::Ai]));
    }

    #[test]
    fn turning_it_off_deletes_what_was_not_sent() {
        let mut vault = seen();
        sent(&mut vault, day(0)).unwrap();
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        forget(&mut vault).unwrap();
        assert!(due(&mut vault, day(0), about()).unwrap().is_none());
        let next = due(&mut vault, day(1), about()).unwrap().unwrap();
        assert_eq!(features(&next), None);
    }

    #[test]
    fn the_worker_counts_every_value_the_app_sends() {
        let values: Value = serde_json::from_str(include_str!(
            "../../../../workers/telemetry/src/values.json"
        ))
        .unwrap();
        let features: Vec<UsedFeature> =
            serde_json::from_value(values["features"].clone()).unwrap();
        assert_eq!(features.len(), UsedFeature::Command as usize + 1);
        let listed = |name: &str, value: &str| {
            let list = values[name].as_array().unwrap();
            assert!(list.iter().any(|v| v == value), "{name}: {value}");
        };
        listed("os", platform::platform_name());
        listed("arch", std::env::consts::ARCH);
        listed("servers", OTHER);
        for os in [
            ServerOs::Ubuntu,
            ServerOs::Debian,
            ServerOs::Raspbian,
            ServerOs::FreeBsd,
            ServerOs::NetBsd,
            ServerOs::Windows,
        ] {
            listed("servers", os.as_str());
        }
    }

    #[tokio::test]
    async fn a_busy_worker_gets_the_report_again_and_a_refusal_ends_it() {
        let mut vault = seen();
        add_to(&mut vault, day(0), |used| {
            used.features.insert(UsedFeature::Ai);
            used.ai_providers.insert("openai".into());
        })
        .unwrap();
        let report = due(&mut vault, day(1), about()).unwrap().unwrap();
        let body = json!({
            "version": "0.9.4",
            "os": platform::platform_name(),
            "os_version": platform::system::os_major_version(),
            "arch": std::env::consts::ARCH,
            "install": "nsis",
            "language": "en",
            "system_language": "ko",
            "first_this_week": true,
            "first_this_month": true,
            "last_day_used": {"features": ["ai"], "ai_providers": ["openai"], "servers": []},
        });
        for (status, done) in [(204, true), (400, true), (429, false), (503, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/report"))
                .and(body_json(&body))
                .respond_with(ResponseTemplate::new(status))
                .expect(1)
                .mount(&server)
                .await;
            let sent = send(&format!("{}/v1/report", server.uri()), &report, None).await;
            assert_eq!(sent.is_ok(), done, "{status}");
        }
    }
}
