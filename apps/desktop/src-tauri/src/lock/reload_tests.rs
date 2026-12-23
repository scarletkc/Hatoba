//! Files still edited when the window reloads, against a real `sshd`. Like the tests of
//! `hatoba-ssh`, they run only with `HATOBA_SSH_IT=1`.

use std::fs;
use std::net::TcpListener;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicUsize;

use hatoba_core::{KdfParams, Vault};
use hatoba_ssh::{AuthMethod, ConnectConfig, GenerateKind, HostKeyInfo, HostKeyVerifier};
use tauri::test::MockRuntime;
use tauri_specta::collect_events;
use tempfile::TempDir;

use super::*;
use crate::dto::{RemoteEditEvent, RemoteEditSession, RemoteEditState, RemoteEditView};
use crate::remote_edit::{Tab, open};

const PW: &str = "correct horse battery staple";

struct AnyHostKey;

#[async_trait::async_trait]
impl HostKeyVerifier for AnyHostKey {
    async fn verify(&self, _: &str, _: u16, _: &HostKeyInfo) -> bool {
        true
    }
}

/// The app with an unlocked vault, and a server whose files the test reads and writes directly.
struct Setup {
    app: tauri::App<MockRuntime>,
    dir: TempDir,
    config: ConnectConfig,
    /// How often the teardown reported a changed connection.
    changes: Arc<AtomicUsize>,
}

impl Setup {
    fn new() -> Option<Self> {
        if std::env::var("HATOBA_SSH_IT").as_deref() != Ok("1") {
            eprintln!("HATOBA_SSH_IT=1 not set: skipping sshd integration test");
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        tauri_specta::Builder::<MockRuntime>::new()
            .events(collect_events![
                RemoteEditEvent,
                crate::dto::TransferProgressEvent
            ])
            .mount_events(&app);
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params(PW, KdfParams::for_tests())
            .unwrap();
        let state = AppState::new(vault, false);
        state.edits.init(dir.path());
        app.manage(state);
        Some(Self {
            app,
            config: serve(&dir),
            dir,
            changes: Arc::default(),
        })
    }

    fn state(&self) -> tauri::State<'_, AppState> {
        state(self.app.handle())
    }

    fn remote(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn on_server(&self, name: &str) -> String {
        fs::read_to_string(self.remote(name)).unwrap()
    }

    /// Connects a tab, whose session is named after it.
    async fn connect(&self, tab: &str) -> Arc<LiveSession> {
        let session = hatoba_ssh::connect(self.config.clone(), Arc::new(AnyHostKey))
            .await
            .unwrap();
        let (shell, _) = session.open_shell(Default::default()).await.unwrap();
        let live = Arc::new(LiveSession::own(session, shell));
        self.state().ssh.insert(session_id(tab), live.clone());
        live
    }

    /// Opens a new file of the server in an editor that leaves it alone.
    async fn edit(&self, tab: &str, name: &str) -> String {
        fs::write(self.remote(name), "opened").unwrap();
        let from = Tab {
            id: tab.to_owned(),
            session_id: session_id(tab),
            host_id: "h1".to_owned(),
            host: "web-01".to_owned(),
        };
        let path = self.remote(name).to_str().unwrap().to_owned();
        open(self.app.handle(), from, path, Some("true".into()))
            .await
            .unwrap()
            .edit_id
    }

    fn save(&self, edit: &str, content: &str) {
        fs::write(self.state().edits.reopen_path(edit).unwrap(), content).unwrap();
    }

    fn view(&self, edit: &str) -> Option<RemoteEditView> {
        let edits = self.state().edits.list();
        edits.into_iter().find(|e| e.edit_id == edit)
    }

    async fn until_shown(&self, edit: &str, shown: impl Fn(&RemoteEditView) -> bool) {
        until(|| self.view(edit).is_some_and(|view| shown(&view))).await;
    }

    /// Edits `name` so that its save finds the file changed on the server.
    async fn conflict(&self, tab: &str, name: &str) -> String {
        let edit = self.edit(tab, name).await;
        fs::write(self.remote(name), "changed on the server").unwrap();
        self.save(&edit, "mine");
        self.until_shown(&edit, |e| e.state == RemoteEditState::Conflict)
            .await;
        edit
    }

    fn lock(&self) {
        self.state().vault().lock();
        self.state().edits.lock();
    }

    fn unlock(&self) {
        self.state().vault().unlock(PW).unwrap();
        self.state().edits.unlock();
    }

    fn reload(&self) {
        let changes = self.changes.clone();
        close_for_reload(self.app.handle(), move |_| {
            changes.fetch_add(1, Ordering::Relaxed);
        });
    }

    async fn until_closed(&self, tab: &str, live: &LiveSession, changes: usize) {
        until(|| {
            live.session.is_closed()
                && self.state().ssh.find(&session_id(tab)).is_none()
                && self.changes.load(Ordering::Relaxed) == changes
        })
        .await;
    }
}

fn session_id(tab: &str) -> String {
    format!("session of {tab}")
}

async fn until(done: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("it did not happen in time");
}

/// Longer than a save takes to upload, to see that one does not.
async fn an_upload_would_be_done() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

/// Starts an `sshd` for each connection, as inetd does, so that no port has to be free.
fn serve(dir: &TempDir) -> ConnectConfig {
    let file = |name: &str| dir.path().join(name).display().to_string();
    let key = || hatoba_ssh::generate_key(GenerateKind::Ed25519, "test", None).unwrap();
    let (host, user) = (key(), key());
    fs::write(file("host_key"), host.openssh_private.as_bytes()).unwrap();
    fs::set_permissions(file("host_key"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(file("authorized_keys"), user.public_openssh).unwrap();
    let config = format!(
        "HostKey {}\nAuthorizedKeysFile {}\nStrictModes no\nPermitRootLogin yes\n\
         Subsystem sftp internal-sftp\n",
        file("host_key"),
        file("authorized_keys")
    );
    fs::write(file("sshd_config"), config).unwrap();
    // Privilege separation directory, normally created by the service unit.
    fs::create_dir_all("/run/sshd").expect("cannot create /run/sshd (run as root)");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = file("sshd_config");
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let connection = connection.unwrap();
            let mut sshd = Command::new("/usr/sbin/sshd");
            sshd.args(["-i", "-f", &config])
                .stdin(OwnedFd::from(connection.try_clone().unwrap()))
                .stdout(OwnedFd::from(connection))
                .stderr(Stdio::null());
            std::thread::spawn(move || sshd.status().expect("sshd did not start"));
        }
    });
    let login = Command::new("id").arg("-un").output().unwrap().stdout;
    ConnectConfig::new(
        "127.0.0.1",
        port,
        String::from_utf8(login).unwrap().trim(),
        AuthMethod::PrivateKey {
            openssh: user.openssh_private,
            passphrase: None,
        },
    )
}

#[tokio::test]
async fn a_reload_uploads_the_last_saves_and_closes_every_session() {
    let Some(page) = Setup::new() else { return };
    let (one, two, none) = (
        page.connect("tab-1").await,
        page.connect("tab-2").await,
        page.connect("tab-3").await,
    );
    page.edit("tab-1", "untouched").await;
    let saved = page.edit("tab-2", "saved").await;
    page.save(&saved, "mine");

    page.reload();

    until(|| page.state().edits.is_empty()).await;
    assert_eq!(page.on_server("untouched"), "opened");
    assert_eq!(page.on_server("saved"), "mine");
    // A file that ends at once leaves its session to the ones closed together, so how many reports
    // there are varies.
    until(|| {
        [&one, &two, &none].iter().all(|s| s.session.is_closed())
            && page.changes.load(Ordering::Relaxed) > 0
    })
    .await;
}

#[tokio::test]
async fn a_conflict_keeps_its_session_open_until_it_is_answered() {
    let Some(page) = Setup::new() else { return };
    let live = page.connect("tab-1").await;
    let edit = page.conflict("tab-1", "nginx.conf").await;

    page.reload();
    page.until_shown(&edit, |e| {
        e.session == RemoteEditSession::Kept && e.state == RemoteEditState::Conflict
    })
    .await;
    assert_eq!(page.view(&edit).unwrap().host, "web-01");

    // A tab of the reloaded page, which the next reload closes.
    let next = page.connect("tab-2").await;
    page.reload();
    until(|| next.session.is_closed()).await;
    an_upload_would_be_done().await;
    assert!(!live.session.is_closed());
    assert_eq!(page.on_server("nginx.conf"), "changed on the server");

    page.state().edits.upload(&edit, true).await.unwrap();
    until(|| page.state().edits.is_empty()).await;
    assert_eq!(page.on_server("nginx.conf"), "mine");
    page.until_closed("tab-1", &live, 2).await;
}

#[tokio::test]
async fn a_session_closes_after_the_last_edit_of_its_tab() {
    let Some(page) = Setup::new() else { return };
    let live = page.connect("tab-1").await;
    let first = page.conflict("tab-1", "first").await;
    let last = page.conflict("tab-1", "last").await;
    page.reload();

    assert!(page.state().edits.stop(&first, false).await.unwrap());
    until(|| page.view(&first).is_none()).await;
    page.state().edits.upload(&last, true).await.unwrap();

    assert_eq!(page.on_server("first"), "changed on the server");
    assert_eq!(page.on_server("last"), "mine");
    page.until_closed("tab-1", &live, 1).await;
}

#[tokio::test]
async fn a_save_made_behind_the_lock_screen_waits_for_the_answer_across_reloads() {
    let Some(page) = Setup::new() else { return };
    let live = page.connect("tab-1").await;
    let edit = page.edit("tab-1", "nginx.conf").await;
    page.lock();
    page.save(&edit, "mine");
    page.unlock();
    page.until_shown(&edit, |e| e.held).await;

    page.reload();
    page.until_shown(&edit, |e| e.session == RemoteEditSession::Kept)
        .await;
    // Also one that comes back to the lock screen.
    page.lock();
    page.reload();
    page.unlock();
    an_upload_would_be_done().await;
    assert!(page.view(&edit).unwrap().held);
    assert_eq!(page.on_server("nginx.conf"), "opened");

    page.state().edits.upload(&edit, false).await.unwrap();
    until(|| page.state().edits.is_empty()).await;
    assert_eq!(page.on_server("nginx.conf"), "mine");
    page.until_closed("tab-1", &live, 1).await;
}

#[tokio::test]
async fn an_edit_says_when_the_session_kept_for_it_has_closed() {
    let Some(page) = Setup::new() else { return };
    let live = page.connect("tab-1").await;
    let edit = page.conflict("tab-1", "nginx.conf").await;
    page.reload();
    page.until_shown(&edit, |e| e.session == RemoteEditSession::Kept)
        .await;

    live.session.disconnect().await;
    page.until_shown(&edit, |e| e.session == RemoteEditSession::Lost)
        .await;
    page.until_closed("tab-1", &live, 1).await;

    // The copy stays, to be saved elsewhere, until the user discards it.
    let copy = page.state().edits.reopen_path(&edit).unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "mine");
    assert!(page.state().edits.stop(&edit, false).await.unwrap());
    until(|| page.state().edits.is_empty() && !copy.exists()).await;
}

#[tokio::test]
async fn an_upload_running_across_the_reload_is_not_shown_as_the_tabs() {
    let Some(page) = Setup::new() else { return };
    let live = page.connect("tab-1").await;
    let edit = page.edit("tab-1", "nginx.conf").await;
    let mine = "mine\n".repeat(4 << 20);
    page.save(&edit, &mine);
    page.until_shown(&edit, |e| e.state == RemoteEditState::Uploading)
        .await;

    page.reload();
    let mut shown = 0;
    while let Some(view) = page.view(&edit) {
        assert_eq!(view.session, RemoteEditSession::Kept);
        shown += 1;
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(shown > 0);
    assert!(page.on_server("nginx.conf") == mine);
    page.until_closed("tab-1", &live, 1).await;
}

#[tokio::test]
async fn an_upload_that_stops_partway_leaves_the_copy_as_the_only_whole_one() {
    let Some(page) = Setup::new() else { return };
    // Refused a new file beside it or, as root, the owner for that one, a save is written into the
    // file itself; emptying that first is refused too.
    let config = page.on_server("sshd_config");
    let refuses = config.replace("internal-sftp", "internal-sftp -P fsetstat");
    fs::write(page.remote("sshd_config"), refuses).unwrap();
    page.connect("tab-1").await;
    let folder = page.remote("etc");
    fs::create_dir(&folder).unwrap();
    let edit = page.edit("tab-1", "etc/nginx.conf").await;
    assert!(!page.view(&edit).unwrap().partial);
    let _ = std::os::unix::fs::chown(page.remote("etc/nginx.conf"), Some(1), Some(1));
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

    page.save(&edit, "mine");
    page.until_shown(&edit, |e| e.state == RemoteEditState::Failed)
        .await;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(page.view(&edit).unwrap().partial);
    assert!(page.state().edits.discard(&edit).await.is_err());
    let copy = page.state().edits.reopen_path(&edit).unwrap();
    assert_eq!(fs::read_to_string(copy).unwrap(), "mine");
}
