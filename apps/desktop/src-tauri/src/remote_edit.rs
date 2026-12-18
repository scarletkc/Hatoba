//! Before each upload it compares the remote file's size and modification time with what it last
//! downloaded or uploaded, so a change made on the server meanwhile is never overwritten without
//! asking. The lock only pauses editing; the copy is deleted when editing ends, and the copies a
//! crash leaves at the next start.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use hatoba_ssh::{RemoteStat, SftpClient};
use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tauri_specta::Event;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};

use crate::commands::sftp::{client, run_transfer};
use crate::dto::{RemoteEditEvent, RemoteEditState, RemoteEditView, TransferDirection};
use crate::error::{AppError, AppResult, ErrorCode, SshErrorKind};
use crate::state::{MutexExt, state as app_state};

const POLL: Duration = Duration::from_millis(250);
/// How long a save must stay unchanged before it uploads, since editors write in steps.
const SETTLE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct RemoteEdits {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    root: Option<PathBuf>,
    edits: HashMap<String, Arc<Edit>>,
    sessions: HashMap<String, String>,
    quit: bool,
}

struct Edit {
    id: String,
    tab_id: String,
    remote: String,
    /// The path it was opened with, which the SFTP panel lists. Behind a symlink it differs from
    /// `remote`, so an upload reports this one for the panel to refresh.
    opened: String,
    dir: PathBuf,
    copy: PathBuf,
    commands: mpsc::UnboundedSender<Command>,
    view: Mutex<RemoteEditView>,
}

enum Command {
    Connected,
    Upload {
        overwrite: bool,
        reply: oneshot::Sender<AppResult<()>>,
    },
    Discard {
        reply: oneshot::Sender<AppResult<()>>,
    },
    /// Ends editing, after uploading the copy if `upload` and it changed. Replies whether editing
    /// ended: a save that cannot upload yet keeps it going until it does or the user discards it.
    Stop {
        upload: bool,
        reply: oneshot::Sender<bool>,
    },
    Changed {
        reply: oneshot::Sender<bool>,
    },
    Lock,
    Unlock,
}

impl Edit {
    fn view(&self) -> RemoteEditView {
        self.view.lock_unpoisoned().clone()
    }
}

impl RemoteEdits {
    pub fn init(&self, data_dir: &Path) {
        let root = data_dir.join("edits");
        if let Err(e) = std::fs::remove_dir_all(&root)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("could not delete the copies of edited files: {e}");
        }
        self.inner.lock_unpoisoned().root = Some(root);
    }

    pub fn shutdown(&self) {
        let root = {
            let mut inner = self.inner.lock_unpoisoned();
            inner.edits.clear();
            inner.root.clone()
        };
        if let Some(root) = root {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    pub fn list(&self) -> Vec<RemoteEditView> {
        let inner = self.inner.lock_unpoisoned();
        let mut views: Vec<_> = inner.edits.values().map(|e| e.view()).collect();
        views.sort_by(|a, b| a.edit_id.cmp(&b.edit_id));
        views
    }

    pub fn set_session(&self, tab_id: &str, session_id: Option<String>) {
        let mut inner = self.inner.lock_unpoisoned();
        match session_id {
            Some(id) => inner.sessions.insert(tab_id.to_owned(), id),
            None => inner.sessions.remove(tab_id),
        };
        for edit in inner.edits.values().filter(|e| e.tab_id == tab_id) {
            let _ = edit.commands.send(Command::Connected);
        }
    }

    pub fn lock(&self) {
        for edit in self.inner.lock_unpoisoned().edits.values() {
            let _ = edit.commands.send(Command::Lock);
        }
    }

    pub fn unlock(&self) {
        for edit in self.inner.lock_unpoisoned().edits.values() {
            let _ = edit.commands.send(Command::Unlock);
        }
    }

    pub fn holds_quit(&self) -> bool {
        let inner = self.inner.lock_unpoisoned();
        !inner.quit && !inner.edits.is_empty()
    }

    pub fn allow_quit(&self) {
        self.inner.lock_unpoisoned().quit = true;
    }

    fn get(&self, edit_id: &str) -> AppResult<Arc<Edit>> {
        self.inner
            .lock_unpoisoned()
            .edits
            .get(edit_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("edit"))
    }

    async fn ask<T>(
        &self,
        edit_id: &str,
        command: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> AppResult<T> {
        let (tx, rx) = oneshot::channel();
        self.get(edit_id)?
            .commands
            .send(command(tx))
            .map_err(|_| AppError::not_found("edit"))?;
        rx.await.map_err(|_| AppError::not_found("edit"))
    }

    pub async fn upload(&self, edit_id: &str, overwrite: bool) -> AppResult<()> {
        self.ask(edit_id, |reply| Command::Upload { overwrite, reply })
            .await?
    }

    pub async fn discard(&self, edit_id: &str) -> AppResult<()> {
        self.ask(edit_id, |reply| Command::Discard { reply })
            .await?
    }

    pub async fn stop(&self, edit_id: &str, upload: bool) -> AppResult<bool> {
        match self
            .ask(edit_id, |reply| Command::Stop { upload, reply })
            .await
        {
            Err(e) if e.code == ErrorCode::NotFound => Ok(true),
            other => other,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock_unpoisoned().edits.is_empty()
    }

    /// The sessions that the edits upload through.
    pub fn sessions(&self) -> HashSet<String> {
        self.sessions_except(&HashSet::new())
    }

    /// `ended` names edits whose workers may not have removed them yet.
    fn sessions_except(&self, ended: &HashSet<&str>) -> HashSet<String> {
        let inner = self.inner.lock_unpoisoned();
        inner
            .edits
            .values()
            .filter(|e| !ended.contains(e.id.as_str()))
            .filter_map(|e| inner.sessions.get(&e.tab_id).cloned())
            .collect()
    }

    /// An edit whose save waits for the answer asked after the unlock is not among them: stopping
    /// it would upload that save.
    fn ending_at_reload(&self) -> Vec<Arc<Edit>> {
        let inner = self.inner.lock_unpoisoned();
        let ending = inner.edits.values().filter(|e| !e.view().held);
        ending.cloned().collect()
    }

    /// A reload closes every tab, so each edit uploads its save and ends as it does when its tab
    /// closes. Returns the sessions of the edits that go on: the reloaded page asks again about a
    /// conflict or a save that waits for an answer, and that answer uploads through them.
    pub async fn end_for_reload(&self) -> HashSet<String> {
        let ending = self.ending_at_reload();
        let stopped =
            futures::future::join_all(ending.iter().map(|e| self.stop(&e.id, true))).await;
        let ended = ending
            .iter()
            .zip(&stopped)
            .filter(|(_, stopped)| matches!(stopped, Ok(true)))
            .map(|(e, _)| e.id.as_str())
            .collect();
        self.sessions_except(&ended)
    }

    /// Whether the copy holds a save the server does not have, also one the worker has not
    /// noticed yet.
    pub async fn changed(&self, edit_id: &str) -> AppResult<bool> {
        match self.ask(edit_id, |reply| Command::Changed { reply }).await {
            Err(e) if e.code == ErrorCode::NotFound => Ok(false),
            other => other,
        }
    }

    pub fn reopen_path(&self, edit_id: &str) -> AppResult<PathBuf> {
        Ok(self.get(edit_id)?.copy.clone())
    }

    fn session_of(&self, tab_id: &str) -> Option<String> {
        self.inner.lock_unpoisoned().sessions.get(tab_id).cloned()
    }

    fn find(&self, tab_id: &str, remote: &str) -> Option<Arc<Edit>> {
        self.inner
            .lock_unpoisoned()
            .edits
            .values()
            .find(|e| e.tab_id == tab_id && e.remote == remote)
            .cloned()
    }

    fn root(&self) -> AppResult<PathBuf> {
        self.inner
            .lock_unpoisoned()
            .root
            .clone()
            .ok_or_else(|| AppError::internal("the folder for edited files is not set"))
    }

    fn remove(&self, edit: &Edit) {
        let mut inner = self.inner.lock_unpoisoned();
        inner.edits.remove(&edit.id);
        if !inner.edits.values().any(|e| e.tab_id == edit.tab_id) {
            inner.sessions.remove(&edit.tab_id);
        }
    }
}

/// Opens `path` of the tab's session in the editor, downloading it first unless the tab already
/// edits it. A symlink is resolved, so the file it points to is written back.
pub async fn open(
    app: &AppHandle,
    tab_id: String,
    session_id: String,
    path: String,
    editor: Option<String>,
) -> AppResult<RemoteEditView> {
    let state = app_state(app);
    let edits = &state.edits;
    let sftp = client(&state, &session_id).await?;
    edits.set_session(&tab_id, Some(session_id.clone()));
    let remote = sftp.resolve(&path).await?;
    if let Some(edit) = edits.find(&tab_id, &remote) {
        open_editor(edit.copy.clone(), editor).await?;
        return Ok(edit.view());
    }
    let stat = sftp
        .stat(&remote)
        .await?
        .ok_or_else(|| AppError::not_found("file"))?;
    if stat.is_dir() {
        return Err(AppError::invalid("path", "a folder cannot be edited"));
    }
    if stat.is_special() {
        return Err(AppError::invalid(
            "path",
            "only regular files can be edited",
        ));
    }
    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("file")
        .to_owned();
    let id = uuid::Uuid::now_v7().simple().to_string();
    let root = edits.root()?;
    let dir = root.join(folder_name(&tab_id)).join(&id[id.len() - 12..]);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(AppError::io)?;
    restrict(&root);
    let copy = dir.join(local_name(&name));
    let downloaded = run_transfer(
        app.clone(),
        session_id.clone(),
        TransferDirection::Download,
        remote.clone(),
        name.clone(),
        Box::new({
            let (sftp, remote, copy) = (sftp.alongside(), remote.clone(), copy.clone());
            move |progress, token| {
                Box::pin(async move { sftp.download(&remote, &copy, progress, token).await })
            }
        }),
    )
    .await;
    let content = match downloaded {
        Ok(()) => tokio::fs::read(&copy).await.map_err(AppError::io),
        Err(e) => Err(e.into()),
    };
    let content = match content {
        Ok(content) if state.vault().is_unlocked() => content,
        Ok(_) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(AppError::locked());
        }
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(e);
        }
    };

    let (commands, rx) = mpsc::unbounded_channel();
    let view = RemoteEditView {
        edit_id: id.clone(),
        tab_id: tab_id.clone(),
        name,
        remote_path: remote.clone(),
        state: RemoteEditState::Saved,
        error: None,
        held: false,
    };
    let edit = Arc::new(Edit {
        id: id.clone(),
        tab_id,
        remote,
        opened: path,
        dir,
        copy: copy.clone(),
        commands,
        view: Mutex::new(view.clone()),
    });
    let opened = {
        let mut inner = edits.inner.lock_unpoisoned();
        // Ending the tab's other edits during the download forgot its session.
        inner
            .sessions
            .entry(edit.tab_id.clone())
            .or_insert(session_id);
        // Opened twice at once: the edit that finished first is the one.
        let opened = inner
            .edits
            .values()
            .find(|e| e.tab_id == edit.tab_id && e.remote == edit.remote)
            .cloned();
        if opened.is_none() {
            inner.edits.insert(id, edit.clone());
        }
        opened
    };
    if let Some(opened) = opened {
        let _ = tokio::fs::remove_dir_all(&edit.dir).await;
        open_editor(opened.copy.clone(), editor).await?;
        return Ok(opened.view());
    }
    let worker = Worker {
        app: app.clone(),
        seen: seen(&copy).await,
        edit: edit.clone(),
        stat,
        synced: digest(&content),
        changed_at: None,
        state: RemoteEditState::Saved,
        error: None,
        finishing: false,
        locked: false,
        held: false,
        partial: false,
    };
    tauri::async_runtime::spawn(worker.run(rx));
    if let Err(e) = open_editor(copy, editor).await {
        // An edit with no editor showing it would only wait.
        let _ = edits.stop(&edit.id, false).await;
        return Err(e);
    }
    Ok(view)
}

pub async fn open_editor(copy: PathBuf, editor: Option<String>) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::platform::editor::open(&copy, editor.as_deref())
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))?
    .map_err(|e| {
        tracing::warn!("no editor opened an edited file: {e}");
        AppError::new(ErrorCode::Editor, e.to_string())
    })
}

fn restrict(root: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = root;
}

fn folder_name(tab_id: &str) -> String {
    let name: String = tab_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(64)
        .collect();
    if name.is_empty() { "tab".into() } else { name }
}

/// The remote file's name as a local file name on every platform, so the editor still picks the
/// syntax by its extension: characters Windows refuses become `_`, trailing dots and spaces go,
/// and a device name such as `con` gets a `_` in front.
fn local_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    while out.ends_with(['.', ' ']) {
        out.pop();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
    if out.is_empty() {
        "file".into()
    } else if reserved {
        format!("_{out}")
    } else {
        out
    }
}

fn digest(content: &[u8]) -> [u8; 32] {
    Sha256::digest(content).into()
}

type Seen = Option<(u64, Option<SystemTime>)>;

async fn seen(copy: &Path) -> Seen {
    let meta = tokio::fs::metadata(copy).await.ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn unchanged(now: &RemoteStat, then: &RemoteStat) -> bool {
    now.size == then.size && now.mtime == then.mtime
}

enum Flow {
    Go,
    End,
}

struct Worker {
    app: AppHandle,
    edit: Arc<Edit>,
    stat: RemoteStat,
    synced: [u8; 32],
    seen: Seen,
    changed_at: Option<Instant>,
    state: RemoteEditState,
    error: Option<String>,
    finishing: bool,
    locked: bool,
    held: bool,
    /// A failed upload left the server's file partly written in place: the next one writes it
    /// again without asking about the change.
    partial: bool,
}

impl Worker {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        self.publish();
        let mut tick = tokio::time::interval(POLL);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let flow = tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.handle(command).await,
                    None => Flow::End,
                },
                _ = tick.tick(), if !self.locked && !self.held => self.poll().await,
            };
            if let Flow::End = flow {
                break;
            }
        }
        // Commands sent meanwhile find the edit gone.
        app_state(&self.app).edits.remove(&self.edit);
        drop(commands);
        if let Err(e) = tokio::fs::remove_dir_all(&self.edit.dir).await {
            tracing::debug!("the copy of an edited file stays until the next start: {e}");
        }
        let _ = RemoteEditEvent {
            edit_id: self.edit.id.clone(),
            edit: None,
        }
        .emit(&self.app);
    }

    async fn handle(&mut self, command: Command) -> Flow {
        match command {
            Command::Connected => {
                // A save that failed while the connection was dying uploads too.
                if !self.locked
                    && !self.held
                    && matches!(
                        self.state,
                        RemoteEditState::Pending | RemoteEditState::Failed
                    )
                    && self.changed_at.is_none()
                {
                    return self.upload(false).await.0;
                }
                Flow::Go
            }
            Command::Upload { overwrite, reply } => {
                self.held = false;
                let (flow, result) = self.upload(overwrite).await;
                let _ = reply.send(result);
                flow
            }
            Command::Discard { reply } => {
                let result = self.discard().await;
                let ended = result.is_ok() && self.finishing;
                let _ = reply.send(result);
                if ended { Flow::End } else { Flow::Go }
            }
            Command::Stop {
                upload: false,
                reply,
            } => {
                let _ = reply.send(true);
                Flow::End
            }
            Command::Stop {
                upload: true,
                reply,
            } => {
                self.finishing = true;
                self.held = false;
                // A copy that cannot be read now (an editor replacing it) is kept, as changed.
                let flow = match self.changed().await {
                    Some(false) => Flow::End,
                    _ => self.upload(false).await.0,
                };
                let _ = reply.send(matches!(flow, Flow::End));
                if matches!(flow, Flow::Go) {
                    self.publish();
                }
                flow
            }
            Command::Changed { reply } => {
                let _ = reply.send(self.changed().await != Some(false));
                Flow::Go
            }
            Command::Lock => {
                self.locked = true;
                Flow::Go
            }
            Command::Unlock => {
                self.locked = false;
                // Also a save made while locked, which nothing checked: the user may not have
                // made it.
                if self.changed().await != Some(false) {
                    self.held = true;
                    self.publish();
                }
                Flow::Go
            }
        }
    }

    async fn poll(&mut self) -> Flow {
        let now = seen(&self.edit.copy).await;
        if now.is_none() {
            return Flow::Go;
        }
        if now != self.seen {
            self.seen = now;
            self.changed_at = Some(Instant::now());
            return Flow::Go;
        }
        if self.changed_at.is_none_or(|at| at.elapsed() < SETTLE) {
            return Flow::Go;
        }
        self.changed_at = None;
        match self.changed().await {
            Some(true) => self.upload(false).await.0,
            Some(false) => {
                if matches!(
                    self.state,
                    RemoteEditState::Pending | RemoteEditState::Failed
                ) {
                    self.set(RemoteEditState::Saved, None);
                }
                Flow::Go
            }
            None => Flow::Go,
        }
    }

    /// Whether the copy's content differs from the server's, as it does while the server holds a
    /// partly written file; `None` when the copy cannot be read.
    async fn changed(&self) -> Option<bool> {
        let content = tokio::fs::read(&self.edit.copy).await.ok()?;
        Some(self.partial || digest(&content) != self.synced)
    }

    async fn client(&self) -> Option<(String, SftpClient)> {
        let state = app_state(&self.app);
        let session_id = state.edits.session_of(&self.edit.tab_id)?;
        let sftp = client(&state, &session_id).await.ok()?;
        Some((session_id, sftp))
    }

    fn disconnected(&self, session_id: &str) -> bool {
        match app_state(&self.app).ssh.get(session_id) {
            Ok(live) => live.session.is_closed(),
            Err(_) => true,
        }
    }

    /// Writes the copy back through a temporary file, with the mode the file had, unless the
    /// server's file changed since it was last downloaded or uploaded and `overwrite` is false.
    async fn upload(&mut self, overwrite: bool) -> (Flow, AppResult<()>) {
        // Nothing uploads behind the lock screen, also before the lock's command arrives: a save
        // made there asks after the unlock.
        if let Err(err) = app_state(&self.app).require_unlocked().map(drop) {
            self.locked = true;
            return (Flow::Go, Err(err));
        }
        let Some((session_id, sftp)) = self.client().await else {
            self.set(RemoteEditState::Pending, None);
            return (Flow::Go, Err(not_connected()));
        };
        // These bytes are what uploads and what is recorded as synced; a save after they were read
        // changes `seen`, and uploads next.
        self.seen = seen(&self.edit.copy).await;
        let content = match tokio::fs::read(&self.edit.copy).await {
            Ok(content) => content,
            Err(e) => {
                self.set(RemoteEditState::Failed, Some(e.to_string()));
                return (Flow::Go, Err(AppError::io(e)));
            }
        };
        self.set(RemoteEditState::Uploading, None);
        let remote = self.edit.remote.clone();
        // The file as it is now, whose mode, owner and group the upload keeps: a chmod made on the
        // server since it opened stays.
        let now = match sftp.stat(&remote).await {
            Ok(now) => now,
            Err(e) => return self.failed(&session_id, e.into()),
        };
        let ours = self.partial && now.is_some();
        if !overwrite && !ours && !now.is_some_and(|now| unchanged(&now, &self.stat)) {
            self.set(RemoteEditState::Conflict, None);
            return (Flow::Go, Err(conflict()));
        }
        // A file deleted on the server is made again with the mode it had, owned by the login user.
        let old = now.or(Some(RemoteStat {
            uid: None,
            gid: None,
            ..self.stat
        }));
        let sent = digest(&content);
        let in_place = Arc::new(AtomicBool::new(false));
        let written = run_transfer(
            self.app.clone(),
            session_id.clone(),
            TransferDirection::Upload,
            self.edit.opened.clone(),
            self.view_name(),
            Box::new({
                let (sftp, remote, in_place) = (sftp.alongside(), remote.clone(), in_place.clone());
                move |progress, token| {
                    Box::pin(async move {
                        sftp.write_back(content, &remote, old, &in_place, progress, token)
                            .await
                    })
                }
            }),
        )
        .await;
        self.partial = written.is_err() && (self.partial || in_place.load(Ordering::Relaxed));
        match written {
            Ok(()) => {}
            Err(e) if e.kind == hatoba_ssh::SshErrorKind::Cancelled => {
                self.set(RemoteEditState::Failed, None);
                return (
                    Flow::Go,
                    Err(AppError::new(ErrorCode::Cancelled, "cancelled")),
                );
            }
            Err(e) => return self.failed(&session_id, e.into()),
        }
        self.synced = sent;
        match sftp.stat(&remote).await {
            Ok(Some(now)) => self.stat = now,
            // Read again before the next upload, which then asks.
            _ => self.stat.mtime = None,
        }
        self.set(RemoteEditState::Saved, None);
        if !self.finishing {
            return (Flow::Go, Ok(()));
        }
        // A save made while this upload ran goes up too, before the copy is deleted.
        match self.changed().await {
            Some(false) => (Flow::End, Ok(())),
            _ => Box::pin(self.upload(false)).await,
        }
    }

    fn failed(&mut self, session_id: &str, e: AppError) -> (Flow, AppResult<()>) {
        if self.disconnected(session_id) {
            self.set(RemoteEditState::Pending, None);
        } else {
            self.set(RemoteEditState::Failed, Some(e.detail.clone()));
        }
        (Flow::Go, Err(e))
    }

    /// Downloads the server's file into the copy again, which an editor that watches its files
    /// reloads.
    async fn discard(&mut self) -> AppResult<()> {
        // The server's file is partly written, so the copy is the only whole one.
        if self.partial {
            return Err(AppError::new(
                ErrorCode::Sftp,
                "the server's file is partly written; upload the copy to repair it",
            ));
        }
        let Some((session_id, sftp)) = self.client().await else {
            return Err(not_connected());
        };
        let remote = self.edit.remote.clone();
        let stat = match sftp.stat(&remote).await {
            Ok(Some(stat)) => stat,
            Ok(None) => return Err(AppError::not_found("file")),
            Err(e) => return Err(e.into()),
        };
        // Downloaded beside the copy and read before it replaces it, so a save the editor makes
        // right after is never taken for the server's content. A copy that cannot be replaced
        // fails the transfer.
        let fresh = self.edit.dir.with_extension("download");
        let got = Arc::new(Mutex::new(None));
        run_transfer(
            self.app.clone(),
            session_id,
            TransferDirection::Download,
            remote.clone(),
            self.view_name(),
            Box::new({
                let (sftp, copy, got) = (sftp.alongside(), self.edit.copy.clone(), got.clone());
                move |progress, token| {
                    Box::pin(async move {
                        sftp.download(&remote, &fresh, progress, token).await?;
                        let replaced = match tokio::fs::read(&fresh).await {
                            Ok(content) => tokio::fs::rename(&fresh, &copy).await.map(|()| content),
                            Err(e) => Err(e),
                        };
                        match replaced {
                            Ok(content) => {
                                *got.lock_unpoisoned() = Some(digest(&content));
                                Ok(())
                            }
                            Err(e) => {
                                let _ = tokio::fs::remove_file(&fresh).await;
                                Err(hatoba_ssh::SshError::new(
                                    hatoba_ssh::SshErrorKind::Io,
                                    format!("replace {}: {e}", copy.display()),
                                ))
                            }
                        }
                    })
                }
            }),
        )
        .await?;
        let synced = got
            .lock_unpoisoned()
            .take()
            .ok_or_else(|| AppError::internal("the discarded copy was not read"))?;
        self.synced = synced;
        self.stat = stat;
        self.seen = seen(&self.edit.copy).await;
        self.changed_at = None;
        self.held = false;
        self.partial = false;
        self.set(RemoteEditState::Saved, None);
        Ok(())
    }

    fn view_name(&self) -> String {
        self.edit.view.lock_unpoisoned().name.clone()
    }

    fn set(&mut self, state: RemoteEditState, error: Option<String>) {
        self.state = state;
        self.error = error;
        self.publish();
    }

    fn publish(&self) {
        let view = {
            let mut view = self.edit.view.lock_unpoisoned();
            view.state = self.state;
            view.error = self.error.clone();
            view.held = self.held;
            view.clone()
        };
        let _ = RemoteEditEvent {
            edit_id: self.edit.id.clone(),
            edit: Some(view),
        }
        .emit(&self.app);
    }
}

fn not_connected() -> AppError {
    AppError::ssh(SshErrorKind::Disconnected, "the tab is not connected")
}

fn conflict() -> AppError {
    AppError::new(ErrorCode::Sftp, "the file changed on the server")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(id: &str, tab_id: &str) -> Arc<Edit> {
        let (commands, _) = mpsc::unbounded_channel();
        Arc::new(Edit {
            id: id.to_owned(),
            tab_id: tab_id.to_owned(),
            remote: format!("/srv/{id}"),
            opened: format!("/srv/{id}"),
            dir: PathBuf::new(),
            copy: PathBuf::new(),
            commands,
            view: Mutex::new(RemoteEditView {
                edit_id: id.to_owned(),
                tab_id: tab_id.to_owned(),
                name: id.to_owned(),
                remote_path: format!("/srv/{id}"),
                state: RemoteEditState::Saved,
                error: None,
                held: false,
            }),
        })
    }

    fn open_edits() -> RemoteEdits {
        let edits = RemoteEdits::default();
        {
            let mut inner = edits.inner.lock_unpoisoned();
            for (id, tab) in [("e1", "t1"), ("e2", "t1"), ("e3", "t3"), ("held", "t4")] {
                inner.edits.insert(id.to_owned(), edit(id, tab));
            }
            inner.edits["held"].view.lock_unpoisoned().held = true;
            for (tab, session) in [("t1", "s1"), ("t2", "s2"), ("t4", "s4")] {
                inner.sessions.insert(tab.to_owned(), session.to_owned());
            }
        }
        edits
    }

    fn sessions(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|&id| id.to_owned()).collect()
    }

    #[test]
    fn a_reload_does_not_end_an_edit_whose_save_waits_for_an_answer() {
        let mut ending: Vec<String> = open_edits()
            .ending_at_reload()
            .iter()
            .map(|e| e.id.clone())
            .collect();
        ending.sort();
        assert_eq!(ending, ["e1", "e2", "e3"]);
    }

    #[test]
    fn a_session_is_needed_until_every_edit_of_its_tab_has_ended() {
        let edits = open_edits();
        assert_eq!(edits.sessions(), sessions(&["s1", "s4"]));
        assert_eq!(
            edits.sessions_except(&HashSet::from(["e1"])),
            sessions(&["s1", "s4"])
        );
        assert_eq!(
            edits.sessions_except(&HashSet::from(["e1", "e2", "e3"])),
            sessions(&["s4"])
        );
    }

    #[test]
    fn copies_keep_the_name_where_the_platform_allows_it() {
        assert_eq!(local_name("nginx.conf"), "nginx.conf");
        assert_eq!(local_name(".bashrc"), ".bashrc");
        assert_eq!(local_name("a:b*c?.txt"), "a_b_c_.txt");
        assert_eq!(local_name("notes. "), "notes");
        assert_eq!(local_name("con.txt"), "_con.txt");
        assert_eq!(local_name("COM1"), "_COM1");
        assert_eq!(local_name("compose.yml"), "compose.yml");
        assert_eq!(local_name("..."), "file");
    }

    #[test]
    fn tab_folders_hold_only_safe_characters() {
        assert_eq!(folder_name("tab-3"), "tab-3");
        assert_eq!(folder_name("../x"), "x");
        assert_eq!(folder_name("//"), "tab");
    }
}
