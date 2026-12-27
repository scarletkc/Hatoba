//! The usage statistics that PRIVACY.md describes: at most one report per device and UTC day,
//! without an identifier, to the Worker in `workers/telemetry`. Nothing is recorded or sent before
//! the user has seen the notice, or while the statistics are off.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use hatoba_core::vault::Vault;
use hatoba_ssh::ServerOs;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Runtime};

use crate::commands::settings::load_star_prompt;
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
    /// On Linux.
    distribution: Option<&'static str>,
    os_version: Option<String>,
    arch: &'static str,
    install: Option<&'static str>,
    language: String,
    system_language: String,
    in_use_for: &'static str,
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

    fn report(&self, today: NaiveDate, first_used: NaiveDate, about: About) -> Report {
        let month = |d: NaiveDate| (d.year(), d.month());
        let system = platform::system::os_version();
        Report {
            version: about.version,
            os: platform::platform_name(),
            distribution: system.distribution,
            os_version: system.number,
            arch: std::env::consts::ARCH,
            install: about.install,
            language: about.locale.language,
            system_language: about.locale.system_language,
            in_use_for: in_use_for(first_used, today),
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

/// The day from which the star prompt waits. Every release so far has kept it, so a device that had
/// Hatoba before the statistics doesn't count as new. It is not synced: each device has its own.
fn first_used(vault: &mut Vault) -> AppResult<NaiveDate> {
    let at = load_star_prompt(vault)?.first_seen_at;
    Ok(DateTime::from_timestamp_millis(at).map_or_else(today, |at| at.date_naive()))
}

/// Coarse, so that it says whether new users stay and not when someone started.
fn in_use_for(first_used: NaiveDate, today: NaiveDate) -> &'static str {
    match (today - first_used).num_days() {
        ..7 => "under_a_week",
        7..30 => "under_a_month",
        30..180 => "under_6_months",
        180.. => "over_6_months",
    }
}

fn today() -> NaiveDate {
    Utc::now().date_naive()
}

fn on(prefs: &LocalPrefs) -> bool {
    prefs.usage_statistics && prefs.usage_notice_seen
}

pub fn used(state: &AppState, feature: UsedFeature) {
    note(state, By::User, move |used| {
        used.features.insert(feature);
    });
}

/// Sync also runs by itself while nobody is at the window.
pub fn synced(state: &AppState) {
    note(state, By::Itself, |used| {
        used.features.insert(UsedFeature::Sync);
    });
}

pub fn ai_used(state: &AppState, provider: String) {
    note(state, By::User, move |used| {
        used.features.insert(UsedFeature::Ai);
        used.ai_providers.insert(provider);
    });
}

/// `os` is what the server names in its SSH identification string.
pub fn ssh_used(state: &AppState, os: Option<ServerOs>) {
    note(state, By::User, move |used| {
        used.features.insert(UsedFeature::Ssh);
        used.servers
            .insert(os.map_or(OTHER, ServerOs::as_str).to_owned());
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    User,
    /// Counts on a day the user uses Hatoba, but makes no day one: it would take the place of the
    /// last day of use before that was sent.
    Itself,
}

/// In the background: the caller may hold the vault, or be about to answer the user.
fn note(state: &AppState, by: By, add: impl FnOnce(&mut Used) + Send + 'static) {
    let vault = Arc::clone(&state.vault);
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = add_to(&mut vault.lock_unpoisoned(), today(), by, add) {
            tracing::debug!("use not recorded for the statistics: {}", e.detail);
        }
    });
}

fn add_to(
    vault: &mut Vault,
    today: NaiveDate,
    by: By,
    add: impl FnOnce(&mut Used),
) -> AppResult<()> {
    if !on(&prefs::read(vault)?) {
        return Ok(());
    }
    let stored = Record::read(vault)?;
    let mut record = stored.clone();
    if by == By::User {
        record.start_day(today);
    } else if record.day != Some(today) {
        return Ok(());
    }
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
    let taken = state
        .with_unlocked_blocking(move |v| take(v, today, about))
        .await?;
    let Some(taken) = taken else {
        return Ok(());
    };
    let sent = send(ENDPOINT, &taken.report, state.app_proxy.reqwest()).await;
    if sent.is_err() {
        state
            .vault_blocking(move |v| put_back(v, today, taken))
            .await?;
    }
    sent
}

struct Taken {
    report: Report,
    sent_before: Option<NaiveDate>,
}

/// Counts the report as sent before it is, so that neither a second call meanwhile nor the next
/// launch after a crash sends it again.
fn take(vault: &mut Vault, today: NaiveDate, about: About) -> AppResult<Option<Taken>> {
    if !on(&prefs::read(vault)?) {
        return Ok(None);
    }
    let mut record = Record::read(vault)?;
    if record.sent_on == Some(today) {
        return Ok(None);
    }
    record.start_day(today);
    let report = record.report(today, first_used(vault)?, about);
    let sent_before = record.sent_on.replace(today);
    record.before = None;
    record.write(vault)?;
    Ok(Some(Taken {
        report,
        sent_before,
    }))
}

/// For a report that the Worker did not count.
fn put_back(vault: &mut Vault, today: NaiveDate, taken: Taken) -> AppResult<()> {
    let mut record = Record::read(vault)?;
    if record.sent_on != Some(today) {
        return Ok(());
    }
    record.sent_on = taken.sent_before;
    // Another day has begun, or the statistics were turned off: what it held is dropped.
    if record.day == Some(today) {
        record.before = taken.report.last_day_used;
    }
    record.write(vault)
}

/// Fails only when the Worker did not count the report. One whose answer got lost may have been
/// counted, and with no ID in it, the Worker could not tell a second one apart.
async fn send(endpoint: &str, report: &Report, proxy: Option<reqwest::Proxy>) -> AppResult<()> {
    let body = serde_json::to_vec(report).map_err(|e| AppError::internal(e.to_string()))?;
    let answer = update::client(proxy)?
        .post(endpoint)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await;
    let failure = match answer {
        Ok(answer) => {
            let status = answer.status();
            // Any other answer would be the same the next time.
            let again = status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS;
            again.then(|| format!("answered HTTP {status}"))
        }
        Err(e) => e.is_connect().then(|| "could not be reached".to_owned()),
    };
    match failure {
        Some(failure) => Err(AppError::internal(format!(
            "the usage statistics' server {failure}"
        ))),
        None => Ok(()),
    }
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
            serde_json::to_string_pretty(&record.report(day, first_used(v)?, about))
                .map_err(|e| AppError::internal(e.to_string()))
        })
        .await
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::io::AsyncReadExt;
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
        let mut vault = vault(json!({"usage_notice_seen": true}));
        let first_seen_at = day(0).and_time(chrono::NaiveTime::MIN).and_utc();
        let prompt = json!({"first_seen_at": first_seen_at.timestamp_millis(), "done": false});
        vault.set_star_prompt(&prompt.to_string()).unwrap();
        vault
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
        add_to(vault, day, By::User, |used| {
            used.features.insert(feature);
        })
        .unwrap();
    }

    fn taken(vault: &mut Vault, day: NaiveDate) -> Option<Taken> {
        take(vault, day, about()).unwrap()
    }

    fn report_on(vault: &mut Vault, day: NaiveDate) -> Report {
        taken(vault, day).unwrap().report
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
            assert!(taken(&mut vault, day(0)).is_none());
            assert_eq!(vault.telemetry().unwrap(), None);
        }
    }

    #[test]
    fn a_day_has_one_report_with_what_the_last_day_of_use_used() {
        let mut vault = seen();
        let first = report_on(&mut vault, day(0));
        assert!(first.first_this_week && first.first_this_month);
        assert_eq!(features(&first), None);
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        use_on(&mut vault, day(0), UsedFeature::Sftp);
        assert!(taken(&mut vault, day(0)).is_none());

        // Nobody used Hatoba on Tuesday.
        let next = report_on(&mut vault, day(2));
        assert!(!next.first_this_week && !next.first_this_month);
        assert_eq!(
            features(&next),
            Some(vec![UsedFeature::Ssh, UsedFeature::Sftp])
        );
        let last = report_on(&mut vault, day(7));
        assert!(last.first_this_week && last.first_this_month);
        assert_eq!(features(&last), Some(vec![]));
    }

    #[test]
    fn a_report_that_failed_is_due_again_that_day_and_dropped_after_it() {
        let mut vault = seen();
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        for _ in 0..2 {
            let failed = taken(&mut vault, day(1)).unwrap();
            assert!(failed.report.first_this_week);
            assert_eq!(features(&failed.report), Some(vec![UsedFeature::Ssh]));
            // Not while it is on its way.
            assert!(taken(&mut vault, day(1)).is_none());
            put_back(&mut vault, day(1), failed).unwrap();
        }
        use_on(&mut vault, day(1), UsedFeature::Ai);
        let report = report_on(&mut vault, day(2));
        assert_eq!(features(&report), Some(vec![UsedFeature::Ai]));
    }

    #[test]
    fn turning_it_off_deletes_what_was_not_sent() {
        let mut vault = seen();
        report_on(&mut vault, day(0));
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        forget(&mut vault).unwrap();
        assert!(taken(&mut vault, day(0)).is_none());
        let next = report_on(&mut vault, day(1));
        assert_eq!(features(&next), None);
    }

    #[test]
    fn a_report_that_fails_too_late_brings_nothing_back() {
        let mut vault = seen();
        use_on(&mut vault, day(0), UsedFeature::Ssh);
        let failed = taken(&mut vault, day(1)).unwrap();
        use_on(&mut vault, day(1), UsedFeature::Ai);
        use_on(&mut vault, day(2), UsedFeature::Sftp);
        put_back(&mut vault, day(1), failed).unwrap();
        let next = taken(&mut vault, day(2)).unwrap();
        assert_eq!(features(&next.report), Some(vec![UsedFeature::Ai]));

        forget(&mut vault).unwrap();
        put_back(&mut vault, day(2), next).unwrap();
        assert_eq!(features(&report_on(&mut vault, day(2))), None);
    }

    #[test]
    fn a_day_with_only_sync_is_no_day_of_use() {
        let mut vault = seen();
        let sync_on = |vault: &mut Vault, day| {
            add_to(vault, day, By::Itself, |used| {
                used.features.insert(UsedFeature::Sync);
            })
            .unwrap();
        };
        use_on(&mut vault, day(0), UsedFeature::Sftp);
        sync_on(&mut vault, day(0));
        sync_on(&mut vault, day(1));
        assert_eq!(
            features(&report_on(&mut vault, day(2))),
            Some(vec![UsedFeature::Sftp, UsedFeature::Sync])
        );
    }

    #[test]
    fn a_device_in_use_before_the_statistics_is_not_new() {
        let mut vault = seen();
        for (n, range) in [
            (0, "under_a_week"),
            (6, "under_a_week"),
            (7, "under_a_month"),
            (29, "under_a_month"),
            (30, "under_6_months"),
            (179, "under_6_months"),
            (180, "over_6_months"),
        ] {
            assert_eq!(report_on(&mut vault, day(n)).in_use_for, range, "{n}");
        }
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
        for distribution in platform::system::DISTRIBUTIONS {
            listed("distributions", distribution);
        }
        listed("distributions", OTHER);
        listed("arch", std::env::consts::ARCH);
        for days in [0, 7, 30, 180] {
            listed("in_use_for", in_use_for(day(0), day(days)));
        }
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
        add_to(&mut vault, day(0), By::User, |used| {
            used.features.insert(UsedFeature::Ai);
            used.ai_providers.insert("openai".into());
        })
        .unwrap();
        let report = report_on(&mut vault, day(1));
        let system = platform::system::os_version();
        let body = json!({
            "version": "0.9.4",
            "os": platform::platform_name(),
            "distribution": system.distribution,
            "os_version": system.number,
            "arch": std::env::consts::ARCH,
            "install": "nsis",
            "language": "en",
            "system_language": "ko",
            "in_use_for": "under_a_week",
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

    #[tokio::test]
    async fn only_a_report_that_never_arrived_goes_again() {
        let mut vault = seen();
        let report = report_on(&mut vault, day(0));
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1/report", server.local_addr().unwrap());
        let (sent, ()) = tokio::join!(send(&endpoint, &report, None), async {
            let (mut connection, _) = server.accept().await.unwrap();
            let read = connection.read(&mut [0; 1024]).await.unwrap();
            assert!(read > 0);
        });
        sent.unwrap();
        // Bound without listening: a closed port could go to another test's server, which answers.
        let refusing = tokio::net::TcpSocket::new_v4().unwrap();
        refusing.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let endpoint = format!("http://{}/v1/report", refusing.local_addr().unwrap());
        send(&endpoint, &report, None).await.unwrap_err();
    }
}
