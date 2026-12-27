//! Every GitHub release carries a `latest.json`, from which the Tauri updater installs the
//! installer it names, and only when the installer's signature matches the public key in
//! tauri.conf.json. A stable version reads `latest.json` from the endpoint there, which is the
//! latest stable release; a prerelease version reads it from the newest release, prereleases
//! included. A copy that a package manager installed leaves updates to it.
//!
//! The update a check found can also wait on disk and install when the user quits. Nothing protects
//! those files, so what they hold installs only after the same signature check, against the key in
//! tauri.conf.json, that a download passes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use hatoba_core::version::Version;
use serde::Deserialize;
use tauri::ipc::Channel;
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Manager, Runtime, Url};
use tauri_plugin_updater::{Error as UpdaterError, Update, Updater, UpdaterExt};

use crate::dto::{AvailableUpdate, PackageManager, UpdateCheck, UpdateProgress, UpgradeNotice};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::state::{AppState, MutexExt, blocking};

const RELEASE_PAGE: &str = "https://github.com/scarletkc/Hatoba/releases/tag/v";
const GITHUB: Releases<'static> = Releases {
    api: "https://api.github.com/repos/scarletkc/Hatoba/releases?per_page=20",
    downloads: "https://github.com/scarletkc/Hatoba/releases/download/",
};
/// A page of releases with their notes stays far below this.
const MAX_RELEASES_BYTES: usize = 4 * 1024 * 1024;
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The installer download has no overall time limit; it fails when no data arrives for this long.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// A package manager that installs Hatoba writes its name to a file with this name in the
/// resource folder: beside `Hatoba.exe` on Windows, `/usr/lib/Hatoba` on Linux. Scoop's manifest
/// writes `scoop`, as it does for other Tauri apps, and the AUR package `aur`.
const PACKAGE_MANAGER_MARKER: &str = "managed-by-package-manager";
/// The update that waits for the user to quit, in the app's cache folder.
const WAITING_DIR: &str = "update";
/// The release's `latest.json`.
const WAITING_MANIFEST: &str = "latest.json";
const WAITING_PACKAGE: &str = "package";
/// The newest version that has run, in the app's data folder, so the first launch after an
/// upgrade can say so. It is no secret, and a fresh install writes it before its vault exists, so
/// the vault doesn't hold it.
const SEEN_VERSION: &str = "seen-version";
/// The version whose install was started last, beside the seen version. Once an installer runs,
/// Hatoba has exited and can't learn how it ended, and the installer shows no window that could
/// say so. The next launch compares this with its own version. The folder of the waiting update
/// can't hold it: a check may empty that first.
const INSTALLING_VERSION: &str = "installing-version";

#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    busy: AtomicBool,
    exit: Mutex<ExitRequest>,
}

impl Updates {
    fn found(&self) -> MutexGuard<'_, Option<Update>> {
        self.found.lock_unpoisoned()
    }

    fn to_install(&self) -> AppResult<Update> {
        self.found()
            .clone()
            .ok_or_else(|| AppError::not_found("update"))
    }

    /// `code` is the one of the `ExitRequested` event that was let through.
    pub fn exit_requested(&self, code: Option<i32>) {
        *self.exit.lock_unpoisoned() = if code == Some(tauri::RESTART_EXIT_CODE) {
            ExitRequest::Restart
        } else {
            ExitRequest::Quit
        };
    }
}

/// What asked the app to exit. Tauri sends no request when the system ends the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ExitRequest {
    #[default]
    None,
    Quit,
    Restart,
}

impl ExitRequest {
    /// Windows shutting down or logging off would end the installer halfway, and another installer
    /// that closes Hatoba is installing already. Neither asks first. On macOS the Dock's Quit
    /// doesn't ask either, so a log-off there looks the same; the updater puts the new app in place
    /// in one last step, which a log-off can't split.
    fn installs(self, macos: bool) -> bool {
        match self {
            Self::Quit => true,
            Self::Restart => false,
            Self::None => macos,
        }
    }
}

struct Releases<'a> {
    /// GitHub's list of releases. Drafts are not listed without a token.
    api: &'a str,
    /// Release assets download from here; a `latest.json` anywhere else is ignored.
    downloads: &'a str,
}

pub async fn check(app: &AppHandle, updates: &Updates) -> AppResult<UpdateCheck> {
    let check = check_with(app, updates, &GITHUB, before_exit(app)).await?;
    // Only the newest release installs on quit: not one that was withdrawn or has a successor.
    let found = updates.found().as_ref().map(|u| u.raw_json.clone());
    let dir = waiting_dir(app)?;
    blocking(move || {
        if waiting_manifest(&dir) != found {
            forget(&dir);
        }
        Ok(())
    })
    .await?;
    Ok(check)
}

/// Runs when the installer is about to start and Hatoba to exit: on Windows, after the download
/// passed its signature check and was unpacked, so a failed install leaves the MCP servers
/// running. The exit skips RunEvent::Exit, which otherwise stops their child processes.
fn before_exit<R: Runtime>(app: &AppHandle<R>) -> impl Fn() + Send + Sync + 'static {
    let app = app.clone();
    move || {
        if let Some(state) = app.try_state::<AppState>() {
            // Each stop is reported, in case the installer then fails to start.
            tauri::async_runtime::block_on(state.mcp.stop_all(&state.vault));
        }
        app.cleanup_before_exit();
    }
}

async fn check_with<R: Runtime>(
    app: &AppHandle<R>,
    updates: &Updates,
    releases: &Releases<'_>,
    before_exit: impl Fn() + Send + Sync + 'static,
) -> AppResult<UpdateCheck> {
    let current = &app.package_info().version;
    let proxy = app_proxy(app);
    let endpoint = if current.pre.is_empty() {
        Some(configured_endpoint(app)?)
    } else {
        newest_manifest(releases, proxy.clone()).await?
    };
    let found = match endpoint {
        None => None,
        Some(endpoint) => match updater(app, endpoint.clone(), before_exit)?.check().await {
            Ok(found) => found,
            Err(UpdaterError::ReleaseNotFound) => {
                no_release(endpoint, proxy).await?;
                None
            }
            Err(err) => return Err(classify(err)),
        },
    };
    let check = UpdateCheck {
        current_version: current.to_string(),
        update: found.as_ref().map(describe),
    };
    *updates.found() = found;
    Ok(check)
}

/// The update a check found, for a download or an install. Only one of them runs at a time, until
/// the guard drops.
fn claim<'a>(app: &AppHandle, updates: &'a Updates) -> AppResult<(Update, Busy<'a>)> {
    if package_manager(app).is_some() {
        // The installer would put a second copy beside the package manager's, or overwrite its
        // files.
        return Err(AppError::internal(
            "a package manager installed Hatoba and updates it",
        ));
    }
    Ok((updates.to_install()?, Busy::start(&updates.busy)?))
}

pub async fn install(app: &AppHandle, progress: &Channel<UpdateProgress>) -> AppResult<()> {
    let state = app.state::<AppState>();
    let (update, _busy) = claim(app, &state.updates)?;
    let bytes = match waiting_package(waiting_dir(app)?, update.clone()).await? {
        Some(bytes) => bytes,
        None => {
            download(&update, |p| {
                let _ = progress.send(p);
            })
            .await?
        }
    };
    let _ = progress.send(UpdateProgress::Installing);
    tracing::info!("installing Hatoba {}", update.version);
    let data_dir = data_dir(app)?;
    note_install(&data_dir, &update.version);
    crate::launch::mark_restart(&data_dir, true);
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|e| AppError::internal(format!("the installer task failed: {e}")))
        .and_then(|done| done.map_err(classify));
    if installed.is_err() {
        // The window is still open and says so.
        forget_install(&data_dir);
        crate::launch::mark_restart(&data_dir, false);
    }
    installed?;
    // Windows never gets here: the updater exits once the installer starts. Elsewhere the new
    // version is in place and runs after a restart.
    app.restart()
}

/// Whether this copy can install an update without asking for anything. A deb package needs an
/// administrator's password, as does an app in a folder the user can't change. A build that no
/// bundler packaged is a development one.
pub fn installs_on_quit<R: Runtime>(app: &AppHandle<R>) -> bool {
    if tauri::is_dev() || package_manager(app).is_some() {
        return false;
    }
    match tauri::utils::platform::bundle_type() {
        Some(BundleType::Nsis) => true,
        #[cfg(target_os = "linux")]
        Some(BundleType::AppImage) => app
            .env()
            .appimage
            .is_some_and(|image| Path::new(&image).parent().is_some_and(writable)),
        #[cfg(target_os = "macos")]
        Some(BundleType::App) => std::env::current_exe().is_ok_and(|exe| {
            // Hatoba.app/Contents/MacOS/Hatoba
            exe.ancestors().nth(3).is_some_and(|bundle| {
                bundle.extension().is_some_and(|ext| ext == "app")
                    && writable(bundle)
                    && bundle.parent().is_some_and(writable)
            })
        }),
        _ => false,
    }
}

#[cfg(unix)]
fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the path is a NUL-terminated string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// Downloads the update a check found and keeps it, to install it when the user asks or quits.
pub async fn download_ahead(app: &AppHandle, progress: &Channel<UpdateProgress>) -> AppResult<()> {
    let state = app.state::<AppState>();
    let (update, _busy) = claim(app, &state.updates)?;
    let dir = waiting_dir(app)?;
    if waiting_package(dir.clone(), update.clone())
        .await?
        .is_some()
    {
        return Ok(());
    }
    let bytes = download(&update, |p| {
        let _ = progress.send(p);
    })
    .await
    .inspect_err(|e| tracing::warn!("Hatoba {} not downloaded: {}", update.version, e.detail))?;
    blocking(move || Ok(keep(&dir, &update.raw_json, &bytes)?)).await
}

/// Installs the update that waits for it, at the end of `RunEvent::Exit`. Hatoba does not open
/// again, and on Windows this doesn't return.
pub fn install_on_quit(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let exit = *state.updates.exit.lock_unpoisoned();
    if !exit.installs(cfg!(target_os = "macos")) || !installs_on_quit(app) {
        return;
    }
    // Quitting doesn't wait for an install the user started.
    let Ok(_busy) = Busy::start(&state.updates.busy) else {
        return;
    };
    let wanted = crate::prefs::read(&state.vault())
        .is_ok_and(|prefs| prefs.auto_update_check && prefs.auto_update_install);
    if !wanted {
        return;
    }
    let Ok(dir) = waiting_dir(app) else {
        return;
    };
    if let Err(e) = install_waiting(app, &dir) {
        tracing::warn!("update not installed on quit: {}", e.detail);
    }
}

fn install_waiting(app: &AppHandle, dir: &Path) -> AppResult<()> {
    let Some(manifest) = waiting_manifest(dir) else {
        return Ok(());
    };
    let Some(update) = quit_updater(app)?
        .restore_update(manifest)
        .map_err(classify)?
    else {
        // This launch is the version that was waiting, or a later one.
        forget(dir);
        return Ok(());
    };
    note_install(&data_dir(app)?, &update.version);
    let bytes = std::fs::read(dir.join(WAITING_PACKAGE))?;
    tracing::info!("installing Hatoba {} on quit", update.version);
    // Unpacking takes a moment, in which a window would only hang.
    if let Some(window) = app.get_webview_window(crate::platform::window::MAIN) {
        let _ = window.hide();
    }
    update.install(bytes).map_err(classify)
}

fn quit_updater<R: Runtime>(app: &AppHandle<R>) -> AppResult<Updater> {
    let handle = app.clone();
    app.updater_builder()
        .on_before_exit(move || handle.cleanup_before_exit())
        .restart_after_install(false)
        .build()
        .map_err(classify)
}

fn waiting_dir<R: Runtime>(app: &AppHandle<R>) -> AppResult<PathBuf> {
    app.path()
        .app_cache_dir()
        .map(|dir| dir.join(WAITING_DIR))
        .map_err(|e| AppError::internal(e.to_string()))
}

fn data_dir<R: Runtime>(app: &AppHandle<R>) -> AppResult<PathBuf> {
    app.path()
        .app_local_data_dir()
        .map_err(|e| AppError::internal(e.to_string()))
}

fn keep(dir: &Path, manifest: &serde_json::Value, package: &[u8]) -> std::io::Result<()> {
    forget(dir);
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(WAITING_PACKAGE), package)?;
    // Last, since a package without it doesn't count.
    std::fs::write(dir.join(WAITING_MANIFEST), manifest.to_string())
}

fn forget(dir: &Path) {
    if let Err(e) = std::fs::remove_dir_all(dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("a downloaded update was not deleted: {e}");
    }
}

fn waiting_manifest(dir: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(dir.join(WAITING_MANIFEST)).ok()?).ok()
}

/// The package that waits, if it is this update's.
async fn waiting_package(dir: PathBuf, update: Update) -> AppResult<Option<Vec<u8>>> {
    blocking(move || {
        if waiting_manifest(&dir).as_ref() != Some(&update.raw_json) {
            return Ok(None);
        }
        let package = std::fs::read(dir.join(WAITING_PACKAGE)).ok();
        Ok(package.filter(|bytes| update.verify(bytes).is_ok()))
    })
    .await
}

/// Before the vault is first created: a fresh install has nothing to announce, now or later.
pub fn note_fresh_install(data_dir: &Path, current: &str) {
    let _ = take_upgrade_in(data_dir, current);
}

pub async fn take_upgrade<R: Runtime>(app: &AppHandle<R>) -> AppResult<Option<UpgradeNotice>> {
    let data_dir = data_dir(app)?;
    let current = app.package_info().version.to_string();
    blocking(move || {
        Ok(
            take_upgrade_in(&data_dir, &current).map(|version| UpgradeNotice {
                release_url: format!("{RELEASE_PAGE}{version}"),
                version,
            }),
        )
    })
    .await
}

/// Raises the seen version to `current`, and returns `current` when that was an upgrade. An install
/// from before the seen version was kept has none, and counts as an upgrade: a fresh one wrote it.
/// It never goes down, so a downgrade and the upgrade back announce nothing.
fn take_upgrade_in(dir: &Path, current: &str) -> Option<String> {
    let running = Version::parse(current)?;
    let seen = std::fs::read_to_string(dir.join(SEEN_VERSION))
        .ok()
        .and_then(|text| Version::parse(text.trim()));
    if seen.is_some_and(|seen| seen >= running) {
        return None;
    }
    if let Err(e) = std::fs::write(dir.join(SEEN_VERSION), current) {
        // Announcing it on every launch would be worse than not at all.
        tracing::warn!("the running version was not recorded: {e}");
        return None;
    }
    Some(current.to_owned())
}

pub async fn take_failed<R: Runtime>(app: &AppHandle<R>) -> AppResult<Option<String>> {
    let data_dir = data_dir(app)?;
    let current = app.package_info().version.to_string();
    blocking(move || Ok(take_failed_in(&data_dir, &current))).await
}

fn note_install(dir: &Path, version: &str) {
    if let Err(e) = std::fs::write(dir.join(INSTALLING_VERSION), version) {
        tracing::warn!("the version to install was not recorded: {e}");
    }
}

fn forget_install(dir: &Path) {
    if let Err(e) = std::fs::remove_file(dir.join(INSTALLING_VERSION)) {
        tracing::warn!("the version that was to install was not cleared: {e}");
    }
}

/// The version that was to install, when `current` is still older. The record goes either way, and
/// the next try writes it again.
fn take_failed_in(dir: &Path, current: &str) -> Option<String> {
    let target = std::fs::read_to_string(dir.join(INSTALLING_VERSION)).ok()?;
    forget_install(dir);
    (Version::parse(&target)? > Version::parse(current)?).then_some(target)
}

pub fn package_manager<R: Runtime>(app: &AppHandle<R>) -> Option<PackageManager> {
    package_manager_in(&app.path().resource_dir().ok()?)
}

fn package_manager_in(dir: &Path) -> Option<PackageManager> {
    let marker = dir.join(PACKAGE_MANAGER_MARKER);
    if !marker.exists() {
        return None;
    }
    // Whatever the marker holds, it turns the in-app update off.
    let name = std::fs::read_to_string(marker).unwrap_or_default();
    let name = name.trim_start_matches('\u{feff}').trim();
    Some(match name.to_ascii_lowercase().as_str() {
        "scoop" => PackageManager::Scoop,
        "aur" => PackageManager::Aur,
        _ => PackageManager::Other,
    })
}

/// The proxy of this device's own connections, while the vault is unlocked.
fn app_proxy<R: Runtime>(app: &AppHandle<R>) -> Option<reqwest::Proxy> {
    app.try_state::<AppState>()
        .and_then(|st| st.app_proxy.reqwest())
}

fn updater<R: Runtime>(
    app: &AppHandle<R>,
    endpoint: Url,
    before_exit: impl Fn() + Send + Sync + 'static,
) -> AppResult<Updater> {
    // The update a check finds keeps this client setup until it installs, so it holds no proxy,
    // whose password must not outlive the unlocked vault.
    let handle = app.clone();
    app.updater_builder()
        .endpoints(vec![endpoint])
        .map_err(classify)?
        .on_before_exit(before_exit)
        .timeout(CHECK_TIMEOUT)
        // Not the builder's `proxy`, which logs the proxy's URL with its password.
        .configure_client(move |client| {
            let client = client
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(READ_TIMEOUT);
            match app_proxy(&handle) {
                Some(proxy) => client.proxy(proxy),
                None => client,
            }
        })
        .build()
        .map_err(classify)
}

fn describe(update: &Update) -> AvailableUpdate {
    AvailableUpdate {
        version: update.version.clone(),
        notes: update.body.clone().filter(|notes| !notes.trim().is_empty()),
        published_at: update
            .date
            .map(|date| (date.unix_timestamp_nanos() / 1_000_000) as i64),
        release_url: format!("{RELEASE_PAGE}{}", update.version),
    }
}

async fn download(update: &Update, report: impl Fn(UpdateProgress)) -> AppResult<Vec<u8>> {
    let mut downloaded = 0u64;
    let mut reported: Option<Instant> = None;
    update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                let now = Instant::now();
                let due = reported.is_none_or(|at| now - at >= PROGRESS_INTERVAL);
                if due || total == Some(downloaded) {
                    reported = Some(now);
                    report(UpdateProgress::Downloading { downloaded, total });
                }
            },
            || {},
        )
        .await
        .map_err(classify)
}

struct Busy<'a>(&'a AtomicBool);

impl<'a> Busy<'a> {
    fn start(flag: &'a AtomicBool) -> AppResult<Self> {
        if flag.swap(true, Ordering::AcqRel) {
            return Err(AppError::internal(
                "an update is already being downloaded or installed",
            ));
        }
        Ok(Self(flag))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The updater reports every answer without a release the same way, so this asks the endpoint
/// again for its status. GitHub answers 404 until a stable release with `latest.json` exists,
/// which means there is nothing newer; any other status is an error.
async fn no_release(endpoint: Url, proxy: Option<reqwest::Proxy>) -> AppResult<()> {
    let resp = client(proxy)?
        .get(endpoint)
        .send()
        .await
        .map_err(|e| unreachable(&e))?;
    match resp.status().as_u16() {
        404 => Ok(()),
        status => Err(AppError::internal(format!(
            "the update endpoint answered HTTP {status}"
        ))),
    }
}

fn configured_endpoint<R: Runtime>(app: &AppHandle<R>) -> AppResult<Url> {
    let endpoint = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("endpoints")?.get(0)?.as_str())
        .ok_or_else(|| AppError::internal("no update endpoint is configured"))?;
    endpoint
        .parse()
        .map_err(|_| AppError::internal(format!("'{endpoint}' is not an update endpoint")))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

async fn newest_manifest(
    releases: &Releases<'_>,
    proxy: Option<reqwest::Proxy>,
) -> AppResult<Option<Url>> {
    let mut resp = client(proxy)?
        .get(releases.api)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| unreachable(&e))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(AppError::internal(format!("GitHub answered HTTP {status}")));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| unreachable(&e))? {
        if body.len() + chunk.len() > MAX_RELEASES_BYTES {
            return Err(AppError::internal("GitHub's list of releases is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    let list: Vec<Release> = serde_json::from_slice(&body)
        .map_err(|_| AppError::internal("GitHub's list of releases could not be read"))?;
    Ok(pick_manifest(&list, releases.downloads))
}

fn pick_manifest(list: &[Release], downloads: &str) -> Option<Url> {
    list.iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let tag = &release.tag_name;
            let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))?;
            let manifest = release.assets.iter().find(|asset| {
                asset.name == "latest.json" && asset.browser_download_url.starts_with(downloads)
            })?;
            Some((version, &manifest.browser_download_url))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .and_then(|(_, url)| url.parse().ok())
}

pub(crate) fn client(proxy: Option<reqwest::Proxy>) -> AppResult<reqwest::Client> {
    // reqwest is built without a bundled crypto provider; this installs the ring provider that
    // hatoba-core's sync transport and the updater also use. Whichever installs it first wins,
    // and all agree.
    static INSTALL_PROVIDER: Once = Once::new();
    INSTALL_PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let builder = reqwest::Client::builder()
        .timeout(CHECK_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(concat!("Hatoba/", env!("CARGO_PKG_VERSION")));
    match proxy {
        Some(proxy) => builder.proxy(proxy),
        None => builder,
    }
    .build()
    .map_err(|_| AppError::internal("could not build the HTTP client"))
}

/// No HTTP answer at all (DNS, connection, TLS, timeout, a dropped download): the "offline"
/// code that the sync transport also reports.
pub(crate) fn unreachable(err: &reqwest::Error) -> AppError {
    tracing::info!("update: GitHub unreachable: {err}");
    let detail = if err.is_timeout() {
        "GitHub did not answer in time"
    } else {
        "GitHub could not be reached"
    };
    AppError::new(ErrorCode::SyncOffline, detail)
}

fn classify(err: UpdaterError) -> AppError {
    match err {
        UpdaterError::Reqwest(e) if !e.is_decode() => unreachable(&e),
        UpdaterError::Minisign(_)
        | UpdaterError::Base64(_)
        | UpdaterError::SignatureUtf8(_)
        | UpdaterError::SignedVersionMismatch { .. }
        | UpdaterError::MissingSignedVersion => {
            tracing::warn!("update refused: {err}");
            AppError::new(ErrorCode::UpdateSignature, err.to_string())
        }
        UpdaterError::Io(e) => AppError::io(e),
        other => AppError::internal(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::{Value, json};
    use tauri::test::MockRuntime;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    // A throwaway minisign key pair, made with `tauri signer generate`; its private half was
    // deleted after signing INSTALLER for version 0.2.0.
    const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZBOTg3OEJBMDI2RjkxODEKUldTQmtXOEN1bmlZYWxXbEhiTXYrT0VCVmR2U2RCUHpMWEltV3RkOEJxRlZScDBOTytPc2xkcGMK";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTQmtXOEN1bmlZYXZDMTNSbGdqcU5sWjRFSUVZY0twQTI2NThPRmYxR2FuaGhRRDJOemVET0Y0TDR3ejlEQ0ZqTlpBLzFzcGRWSjEwT2s2WWVhMHI4Mi9oTnIySTNZTFFNPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzkxNTM2Nzc5CWZpbGU6aW5zdGFsbGVyLmV4ZQl2ZXJzaW9uOjAuMi4wCm1IdlhLdVlYMFFHMzIwSFdpU0VIVDMvUzZkNUtEdHg5QkRveitqbFFtWGtuUkl1VGM5QnZYejVtU25hUThsTXI5alFnU1ROdTg4RXJRbFgxZ0g0REJ3PT0K";
    const INSTALLER: &[u8] = b"Hatoba 0.2.0 installer stand-in\n";

    fn app(endpoint: &str) -> tauri::App<MockRuntime> {
        app_at("0.1.0", endpoint)
    }

    fn app_at(version: &str, endpoint: &str) -> tauri::App<MockRuntime> {
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context.package_info_mut().version = version.parse().unwrap();
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({
                "pubkey": PUBKEY,
                "endpoints": [endpoint],
                "requireSignedVersion": true,
                "dangerousInsecureTransportProtocol": true,
                "windows": { "installMode": "quiet" },
            }),
        );
        tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .expect("build the mock app")
    }

    fn manifest(server: &MockServer, version: &str) -> Value {
        let platform =
            json!({ "signature": SIGNATURE, "url": format!("{}/installer.exe", server.uri()) });
        let platforms: serde_json::Map<String, Value> = ["windows", "linux", "darwin"]
            .iter()
            .flat_map(|os| {
                ["x86_64", "aarch64"].map(|arch| (format!("{os}-{arch}"), platform.clone()))
            })
            .collect();
        json!({
            "version": version,
            "notes": "## Faster sync\n\nSync sends only what changed.",
            "pub_date": "2026-10-01T12:00:00Z",
            "platforms": platforms,
        })
    }

    async fn serve(server: &MockServer, latest: ResponseTemplate, installer: &[u8]) {
        Mock::given(method("GET"))
            .and(path("/latest.json"))
            .respond_with(latest)
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/installer.exe"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(installer.to_vec()))
            .mount(server)
            .await;
    }

    async fn check_at(server: &MockServer, updates: &Updates) -> AppResult<UpdateCheck> {
        check_endpoint(&format!("{}/latest.json", server.uri()), updates).await
    }

    async fn check_endpoint(endpoint: &str, updates: &Updates) -> AppResult<UpdateCheck> {
        check_with(app(endpoint).handle(), updates, &GITHUB, || {}).await
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_download_that_cannot_be_unpacked_leaves_the_app_running() {
        use std::sync::Arc;

        let server = MockServer::start().await;
        let latest = manifest(&server, "0.2.0");
        serve(
            &server,
            ResponseTemplate::new(200).set_body_json(latest),
            INSTALLER,
        )
        .await;
        let app = app(&format!("{}/latest.json", server.uri()));
        let exited = Arc::new(AtomicBool::new(false));
        let hook = Arc::clone(&exited);
        let updates = Updates::default();
        check_with(app.handle(), &updates, &GITHUB, move || {
            hook.store(true, Ordering::SeqCst)
        })
        .await
        .unwrap();

        // Not an installer, so unpacking fails before the hook, and before the updater would
        // start the installer and exit this process.
        let update = updates.found().clone().unwrap();
        let err = update.install(INSTALLER).map_err(classify).unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert!(!exited.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_newer_signed_release_is_offered_and_downloads() {
        let server = MockServer::start().await;
        let latest = manifest(&server, "0.2.0");
        serve(
            &server,
            ResponseTemplate::new(200).set_body_json(latest),
            INSTALLER,
        )
        .await;
        let updates = Updates::default();

        let found = check_at(&server, &updates).await.unwrap();
        assert_eq!(
            found,
            UpdateCheck {
                current_version: "0.1.0".into(),
                update: Some(AvailableUpdate {
                    version: "0.2.0".into(),
                    notes: Some("## Faster sync\n\nSync sends only what changed.".into()),
                    published_at: Some(1_790_856_000_000),
                    release_url: "https://github.com/scarletkc/Hatoba/releases/tag/v0.2.0".into(),
                }),
            }
        );

        let update = updates.found().clone().expect("the check keeps the update");
        let progress = Mutex::new(Vec::new());
        let bytes = download(&update, |p| progress.lock().unwrap().push(p))
            .await
            .unwrap();
        assert_eq!(bytes, INSTALLER);
        let size = INSTALLER.len() as u64;
        assert_eq!(
            progress.into_inner().unwrap().last(),
            Some(&UpdateProgress::Downloading {
                downloaded: size,
                total: Some(size)
            })
        );
    }

    #[tokio::test]
    async fn an_installer_that_does_not_match_its_signature_is_refused() {
        let server = MockServer::start().await;
        let latest = manifest(&server, "0.2.0");
        serve(
            &server,
            ResponseTemplate::new(200).set_body_json(latest),
            b"tampered installer",
        )
        .await;
        let updates = Updates::default();
        check_at(&server, &updates).await.unwrap();

        let update = updates.found().clone().unwrap();
        let err = download(&update, |_| {}).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::UpdateSignature);
    }

    #[tokio::test]
    async fn a_manifest_announcing_another_version_than_the_signed_one_is_refused() {
        // A tampered manifest pairs a higher version with an older release's installer.
        let server = MockServer::start().await;
        let latest = manifest(&server, "0.3.0");
        serve(
            &server,
            ResponseTemplate::new(200).set_body_json(latest),
            INSTALLER,
        )
        .await;
        let updates = Updates::default();
        check_at(&server, &updates).await.unwrap();

        let update = updates.found().clone().unwrap();
        let err = download(&update, |_| {}).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::UpdateSignature);
        assert!(err.detail.contains("0.3.0"), "{}", err.detail);
    }

    #[tokio::test]
    async fn the_same_or_an_older_release_is_not_an_update() {
        for version in ["0.1.0", "0.1.0-rc.1", "0.0.9"] {
            let server = MockServer::start().await;
            let latest = manifest(&server, version);
            serve(
                &server,
                ResponseTemplate::new(200).set_body_json(latest),
                INSTALLER,
            )
            .await;
            let updates = Updates::default();
            let found = check_at(&server, &updates).await.unwrap();
            assert_eq!(found.update, None, "{version}");
            assert!(updates.found().is_none());
        }
    }

    #[tokio::test]
    async fn no_release_yet_is_up_to_date_and_forgets_an_earlier_update() {
        let server = MockServer::start().await;
        let latest = manifest(&server, "0.2.0");
        serve(
            &server,
            ResponseTemplate::new(200).set_body_json(latest),
            INSTALLER,
        )
        .await;
        let updates = Updates::default();
        check_at(&server, &updates).await.unwrap();
        assert!(updates.found().is_some());

        server.reset().await;
        serve(&server, ResponseTemplate::new(404), INSTALLER).await;
        let found = check_at(&server, &updates).await.unwrap();
        assert_eq!(
            found,
            UpdateCheck {
                current_version: "0.1.0".into(),
                update: None
            }
        );
        assert!(updates.found().is_none());
    }

    #[tokio::test]
    async fn unexpected_answers_are_errors() {
        for status in [403, 500, 502] {
            let server = MockServer::start().await;
            serve(&server, ResponseTemplate::new(status), INSTALLER).await;
            let err = check_at(&server, &Updates::default()).await.unwrap_err();
            assert_eq!(err.code, ErrorCode::Internal, "{status}");
            assert!(err.detail.contains(&status.to_string()), "{}", err.detail);
        }
        for body in ["<html>", r#"{"version":"0.2.0"}"#, ""] {
            let server = MockServer::start().await;
            serve(
                &server,
                ResponseTemplate::new(200).set_body_string(body),
                INSTALLER,
            )
            .await;
            let err = check_at(&server, &Updates::default()).await.unwrap_err();
            assert_eq!(err.code, ErrorCode::Internal, "{body}");
        }
    }

    #[tokio::test]
    async fn an_unreachable_endpoint_is_offline() {
        // A port that nothing listens on (wiremock keeps a dropped server listening for reuse).
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let endpoint = format!("http://127.0.0.1:{port}/latest.json");
        let err = check_endpoint(&endpoint, &Updates::default())
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::SyncOffline);
    }

    #[test]
    fn the_exit_hook_can_wait_for_async_work() {
        // `install` runs the updater on a blocking thread of Tauri's runtime, and the hook blocks
        // there until the MCP servers have stopped.
        let stopped = tauri::async_runtime::block_on(async {
            tauri::async_runtime::spawn_blocking(|| tauri::async_runtime::block_on(async { true }))
                .await
                .unwrap()
        });
        assert!(stopped);
    }

    #[test]
    fn a_package_manager_marker_names_the_package_manager() {
        let dir = std::env::temp_dir().join(format!(
            "hatoba-update-marker-{}-{}",
            std::process::id(),
            uuid::Uuid::now_v7()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let marked = |content: &[u8]| {
            std::fs::write(dir.join(PACKAGE_MANAGER_MARKER), content).unwrap();
            package_manager_in(&dir)
        };

        assert_eq!(package_manager_in(&dir), None);
        // PowerShell's Set-Content ends the line with CRLF, and its UTF-8 may start with a BOM.
        assert_eq!(marked(b"scoop\r\n"), Some(PackageManager::Scoop));
        assert_eq!(
            marked(b"\xef\xbb\xbfScoop\r\n"),
            Some(PackageManager::Scoop)
        );
        assert_eq!(marked(b"aur\n"), Some(PackageManager::Aur));
        assert_eq!(marked(b"chocolatey"), Some(PackageManager::Other));
        assert_eq!(marked(b""), Some(PackageManager::Other));
        assert_eq!(marked(b"\xff\xfes\x00"), Some(PackageManager::Other));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_download_or_install_at_a_time() {
        let flag = AtomicBool::new(false);
        let first = Busy::start(&flag).unwrap();
        assert!(Busy::start(&flag).is_err());
        drop(first);
        assert!(Busy::start(&flag).is_ok());
    }

    #[test]
    fn only_quitting_installs_the_update_that_waits() {
        let installs = |codes: &[Option<i32>], macos| {
            let updates = Updates::default();
            for code in codes {
                updates.exit_requested(*code);
            }
            let exit = *updates.exit.lock().unwrap();
            exit.installs(macos)
        };
        for macos in [false, true] {
            // Quit in the tray or in the macOS menu bar, and the last window closing.
            assert!(installs(&[Some(0)], macos));
            assert!(installs(&[None], macos));
            // The restart into an update that is installed already.
            assert!(!installs(&[Some(tauri::RESTART_EXIT_CODE)], macos));
        }
        // Windows shutting down, or an installer closing Hatoba.
        assert!(!installs(&[], false));
        // Quit in the macOS Dock, or a log-off there.
        assert!(installs(&[], true));
    }

    #[tokio::test]
    async fn the_package_that_waits_is_checked_again() {
        let server = MockServer::start().await;
        let latest = manifest(&server, "0.2.0");
        serve(
            &server,
            ResponseTemplate::new(200).set_body_json(latest.clone()),
            INSTALLER,
        )
        .await;
        let updates = Updates::default();
        check_at(&server, &updates).await.unwrap();
        let update = updates.to_install().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join(WAITING_DIR);
        let waiting = || waiting_package(dir.clone(), update.clone());

        assert_eq!(waiting().await.unwrap(), None);
        keep(&dir, &update.raw_json, INSTALLER).unwrap();
        assert_eq!(waiting().await.unwrap().as_deref(), Some(INSTALLER));

        // Another program changed it, or the disk did.
        std::fs::write(dir.join(WAITING_PACKAGE), b"tampered installer").unwrap();
        assert_eq!(waiting().await.unwrap(), None);

        // Another release's package, or one not written to the end.
        let other = manifest(&server, "0.3.0");
        keep(&dir, &other, INSTALLER).unwrap();
        assert_eq!(waiting().await.unwrap(), None);
        keep(&dir, &update.raw_json, INSTALLER).unwrap();
        std::fs::remove_file(dir.join(WAITING_MANIFEST)).unwrap();
        assert_eq!(waiting().await.unwrap(), None);

        forget(&dir);
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn what_is_read_back_on_quit_installs_only_as_the_signed_newer_version() {
        let server = MockServer::start().await;
        let restore = |version: &str, manifest: Value| {
            quit_updater(app_at(version, &format!("{}/latest.json", server.uri())).handle())
                .unwrap()
                .restore_update(manifest)
                .unwrap()
        };
        let update = restore("0.1.0", manifest(&server, "0.2.0")).unwrap();
        assert!(update.verify(INSTALLER).is_ok());

        // The next launch is that version.
        assert!(restore("0.2.0", manifest(&server, "0.2.0")).is_none());

        // A changed manifest can't pass an older package off as a newer one, nor another program.
        let update = restore("0.2.0", manifest(&server, "0.3.0")).unwrap();
        for package in [INSTALLER, b"tampered installer"] {
            let err = update.install(package).map_err(classify).unwrap_err();
            assert_eq!(err.code, ErrorCode::UpdateSignature);
        }
    }

    async fn list_releases(server: &MockServer, releases: Value) {
        Mock::given(method("GET"))
            .and(path("/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases))
            .mount(server)
            .await;
    }

    fn release(server: &MockServer, tag: &str, manifest: Option<&str>) -> Value {
        let assets: Vec<Value> = manifest
            .map(|name| json!({ "name": "latest.json", "browser_download_url": format!("{}/{name}", server.uri()) }))
            .into_iter()
            .collect();
        json!({ "tag_name": tag, "draft": false, "prerelease": tag.contains('-'), "assets": assets })
    }

    async fn serve_manifest(server: &MockServer, name: &str, version: &str) {
        Mock::given(method("GET"))
            .and(path(format!("/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(manifest(server, version)))
            .mount(server)
            .await;
    }

    async fn check_prerelease(server: &MockServer, version: &str) -> AppResult<UpdateCheck> {
        // The configured endpoint answers 404, so a result can only come from the list.
        let app = app_at(version, &format!("{}/configured/latest.json", server.uri()));
        let api = format!("{}/releases", server.uri());
        let downloads = format!("{}/", server.uri());
        let releases = Releases {
            api: &api,
            downloads: &downloads,
        };
        check_with(app.handle(), &Updates::default(), &releases, || {}).await
    }

    #[tokio::test]
    async fn a_prerelease_follows_the_newest_release_with_an_update_manifest() {
        let server = MockServer::start().await;
        let mut draft = release(&server, "v0.4.0", Some("draft.json"));
        draft["draft"] = json!(true);
        list_releases(
            &server,
            json!([
                draft,
                release(&server, "v0.3.0-alpha.1", None),
                release(&server, "v0.1.0", Some("stable.json")),
                release(&server, "v0.2.0-beta.1", Some("beta.json")),
                release(&server, "nightly", Some("nightly.json")),
            ]),
        )
        .await;
        serve_manifest(&server, "beta.json", "0.2.0-beta.1").await;

        let found = check_prerelease(&server, "0.2.0-alpha.1").await.unwrap();
        assert_eq!(found.current_version, "0.2.0-alpha.1");
        assert_eq!(found.update.unwrap().version, "0.2.0-beta.1");
    }

    #[tokio::test]
    async fn a_prerelease_moves_to_the_final_release() {
        let server = MockServer::start().await;
        list_releases(
            &server,
            json!([
                release(&server, "v0.2.0-rc.2", Some("rc.json")),
                release(&server, "v0.2.0", Some("final.json")),
            ]),
        )
        .await;
        serve_manifest(&server, "final.json", "0.2.0").await;

        let found = check_prerelease(&server, "0.2.0-rc.1").await.unwrap();
        assert_eq!(found.update.unwrap().version, "0.2.0");
    }

    #[tokio::test]
    async fn a_prerelease_is_up_to_date_without_a_release_manifest_from_the_repository() {
        let server = MockServer::start().await;
        let mut elsewhere = release(&server, "v0.3.0", None);
        elsewhere["assets"] = json!([
            { "name": "latest.json", "browser_download_url": "https://example.com/latest.json" }
        ]);
        list_releases(
            &server,
            json!([release(&server, "v0.1.0-alpha.1", None), elsewhere]),
        )
        .await;

        let found = check_prerelease(&server, "0.1.0-alpha.1").await.unwrap();
        assert_eq!(found.update, None);
    }

    #[tokio::test]
    async fn a_stable_version_never_asks_for_prereleases() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/configured/latest.json"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let found = check_prerelease(&server, "0.1.0").await.unwrap();
        assert_eq!(found.update, None);
    }

    #[tokio::test]
    async fn a_failed_list_of_releases_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/releases"))
            .respond_with(ResponseTemplate::new(403).set_body_string("rate limited"))
            .mount(&server)
            .await;
        let err = check_prerelease(&server, "0.2.0-alpha.1")
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert!(err.detail.contains("403"), "{}", err.detail);

        server.reset().await;
        list_releases(&server, json!({ "message": "Not Found" })).await;
        let err = check_prerelease(&server, "0.2.0-alpha.1")
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
    }

    #[test]
    fn announces_each_upgraded_version_once() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let take = |version: &str| take_upgrade_in(dir, version);

        // An install from before the seen version was kept.
        assert_eq!(take("0.9.1").as_deref(), Some("0.9.1"));
        assert_eq!(take("0.9.1"), None);
        // Several versions skipped: one notice, for the one that runs.
        assert_eq!(take("0.12.0").as_deref(), Some("0.12.0"));
        assert_eq!(take("0.12.0"), None);
        // A downgrade, and the upgrade back to what was announced.
        assert_eq!(take("0.11.0"), None);
        assert_eq!(take("0.12.0"), None);
        assert_eq!(take("0.13.0-beta.1").as_deref(), Some("0.13.0-beta.1"));
        assert_eq!(take("0.13.0").as_deref(), Some("0.13.0"));
    }

    #[test]
    fn a_fresh_install_announces_nothing() {
        let temp = tempfile::tempdir().unwrap();
        note_fresh_install(temp.path(), "0.10.0");
        assert_eq!(take_upgrade_in(temp.path(), "0.10.0"), None);
        assert_eq!(
            take_upgrade_in(temp.path(), "0.10.1").as_deref(),
            Some("0.10.1")
        );
    }

    #[test]
    fn reports_an_install_that_left_an_older_version() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let take = |target: &str, current: &str| {
            note_install(dir, target);
            take_failed_in(dir, current)
        };

        assert_eq!(take_failed_in(dir, "0.9.1"), None);
        assert_eq!(take("0.10.0", "0.9.1").as_deref(), Some("0.10.0"));
        // Once per try.
        assert_eq!(take_failed_in(dir, "0.9.1"), None);
        assert_eq!(take("0.10.0", "0.9.1").as_deref(), Some("0.10.0"));
        assert_eq!(take("0.10.0", "0.10.0-rc.1").as_deref(), Some("0.10.0"));

        assert_eq!(take("0.10.0", "0.10.0"), None);
        // Cleared by the version that was installed, so a later downgrade is no failure.
        assert_eq!(take_failed_in(dir, "0.9.1"), None);
        assert_eq!(take("0.10.0", "0.11.0"), None);
        assert_eq!(take("", "0.9.1"), None);

        // Failed while Hatoba was still open, which said so.
        note_install(dir, "0.10.0");
        forget_install(dir);
        assert_eq!(take_failed_in(dir, "0.9.1"), None);
    }
}
