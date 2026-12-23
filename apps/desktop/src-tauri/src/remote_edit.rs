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
use tauri::{AppHandle, Runtime};
use tauri_specta::Event;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};

use crate::commands::sftp::{client, run_transfer};
use crate::dto::{
    RemoteEditEvent, RemoteEditSession, RemoteEditState, RemoteEditView, TransferDirection,
};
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
    /// The sessions of the tabs that a reload closed while an edit still needed them, by tab.
    kept: HashMap<String, Kept>,
}

struct Kept {
    session_id: String,
    /// Dropped with the last edit of the tab, which ends the wait of whoever closes the session.
    _needed: oneshot::Sender<()>,
}

/// A session that a reload keeps open for the edits that upload through it.
pub struct KeptSession {
    pub id: String,
    /// Resolves, with an error, once no edit needs the session.
    pub unneeded: oneshot::Receiver<()>,
}

/// The connected tab a file is opened from.
pub struct Tab {
    pub id: String,
    pub session_id: String,
    pub host_id: String,
    pub host: String,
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
    /// The window reloaded, which closed the tab. Editing ends as with `Stop`, except that a save
    /// waiting for the answer asked after an unlock goes on waiting.
    Reload,
    /// The session kept for the edit since a reload closed on its own.
    SessionClosed,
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

    /// A reload closes every tab, so each edit uploads its save and ends as it does when its tab
    /// closes. One that cannot goes on: the reloaded page asks about it, and the answer uploads
    /// through the session returned here.
    pub fn reload(&self) -> Vec<KeptSession> {
        let mut inner = self.inner.lock_unpoisoned();
        let Inner {
            edits,
            sessions,
            kept,
            ..
        } = &mut *inner;
        let mut newly = Vec::new();
        for (tab_id, session_id) in sessions.drain() {
            if edits.values().any(|e| e.tab_id == tab_id) {
                let (needed, unneeded) = oneshot::channel();
                newly.push(KeptSession {
                    id: session_id.clone(),
                    unneeded,
                });
                kept.insert(
                    tab_id,
                    Kept {
                        session_id,
                        _needed: needed,
                    },
                );
            }
        }
        for edit in edits.values() {
            // Before the command, which waits for an upload that is running: the reloaded page
            // lists the edits first, and shows none as a tab's.
            let mut view = edit.view.lock_unpoisoned();
            if view.session == RemoteEditSession::Tab {
                view.session = RemoteEditSession::Kept;
            }
            drop(view);
            let _ = edit.commands.send(Command::Reload);
        }
        newly
    }

    /// Those of earlier reloads too.
    pub fn kept_sessions(&self) -> HashSet<String> {
        let inner = self.inner.lock_unpoisoned();
        inner.kept.values().map(|k| k.session_id.clone()).collect()
    }

    /// Tells the edits it was kept for, whose question then no longer offers to upload.
    pub fn session_closed(&self, session_id: &str) {
        let inner = self.inner.lock_unpoisoned();
        for edit in inner.edits.values() {
            if inner
                .kept
                .get(&edit.tab_id)
                .is_some_and(|k| k.session_id == session_id)
            {
                let _ = edit.commands.send(Command::SessionClosed);
            }
        }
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
        let inner = self.inner.lock_unpoisoned();
        let kept = inner.kept.get(tab_id).map(|k| &k.session_id);
        kept.or_else(|| inner.sessions.get(tab_id)).cloned()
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

    /// Returns the edit that holds the file: opened twice at once, the one that finished first.
    fn add(
        &self,
        edit: Arc<Edit>,
        session_id: String,
        page_open: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<Arc<Edit>> {
        let mut inner = self.inner.lock_unpoisoned();
        // Under the lock that `reload` takes once the page is gone, so an edit it does not see is
        // refused here instead of belonging to a tab that no page shows.
        page_open()?;
        // Ending the tab's other edits during the download forgot its session.
        inner
            .sessions
            .entry(edit.tab_id.clone())
            .or_insert(session_id);
        let opened = inner
            .edits
            .values()
            .find(|e| e.tab_id == edit.tab_id && e.remote == edit.remote)
            .cloned();
        Ok(opened.unwrap_or_else(|| {
            inner.edits.insert(edit.id.clone(), edit.clone());
            edit
        }))
    }

    fn remove(&self, edit: &Edit) {
        let mut inner = self.inner.lock_unpoisoned();
        inner.edits.remove(&edit.id);
        if !inner.edits.values().any(|e| e.tab_id == edit.tab_id) {
            inner.sessions.remove(&edit.tab_id);
            inner.kept.remove(&edit.tab_id);
        }
    }
}

/// Opens `path` of the tab's session in the editor, downloading it first unless the tab already
/// edits it. A symlink is resolved, so the file it points to is written back.
pub async fn open<R: Runtime>(
    app: &AppHandle<R>,
    tab: Tab,
    path: String,
    editor: Option<String>,
) -> AppResult<RemoteEditView> {
    let state = app_state(app);
    let epoch = state.page_epoch();
    let edits = &state.edits;
    let Tab {
        id: tab_id,
        session_id,
        host_id,
        host,
    } = tab;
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
        Ok(content) if state.is_unlocked() => content,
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
        host_id,
        host,
        session: RemoteEditSession::Tab,
        name,
        remote_path: remote.clone(),
        state: RemoteEditState::Saved,
        error: None,
        held: false,
        partial: false,
    };
    let edit = Arc::new(Edit {
        id,
        tab_id,
        remote,
        opened: path,
        dir,
        copy: copy.clone(),
        commands,
        view: Mutex::new(view.clone()),
    });
    let opened = edits.add(edit.clone(), session_id, || state.check_page_epoch(epoch));
    if !matches!(&opened, Ok(opened) if Arc::ptr_eq(opened, &edit)) {
        let _ = tokio::fs::remove_dir_all(&edit.dir).await;
        let opened = opened?;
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

struct Worker<R: Runtime> {
    app: AppHandle<R>,
    edit: Arc<Edit>,
    stat: RemoteStat,
    synced: [u8; 32],
    seen: Seen,
    changed_at: Option<Instant>,
    state: RemoteEditState,
    error: Option<String>,
    /// Editing ends once the server has the last save.
    finishing: bool,
    locked: bool,
    held: bool,
    /// A failed upload left the server's file partly written in place: the next one writes it
    /// again without asking about the change.
    partial: bool,
}

impl<R: Runtime> Worker<R> {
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
                self.held = false;
                let flow = self.finish().await;
                let _ = reply.send(matches!(flow, Flow::End));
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
                if self.changed().await == Some(false) {
                    return self.settled();
                }
                // Also a save made while locked, which nothing checked: the user may not have
                // made it.
                self.held = true;
                self.publish();
                Flow::Go
            }
            Command::Reload => self.finish().await,
            Command::SessionClosed => {
                self.publish();
                Flow::Go
            }
        }
    }

    async fn finish(&mut self) -> Flow {
        self.finishing = true;
        // A copy that cannot be read now (an editor replacing it) is kept, as changed.
        let flow = match self.changed().await {
            Some(false) => Flow::End,
            // Held, its save waits for the answer; locked, the unlock's command asks first.
            _ if self.held || self.locked => Flow::Go,
            _ => self.upload(false).await.0,
        };
        if matches!(flow, Flow::Go) {
            self.publish();
        }
        flow
    }

    /// What follows when the server has the copy's content without an upload.
    fn settled(&self) -> Flow {
        if self.finishing { Flow::End } else { Flow::Go }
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
                self.settled()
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
        if let Err(err) = app_state(&self.app).check_unlocked() {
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

    /// The session once a reload has closed the tab.
    fn session_left(&self) -> RemoteEditSession {
        match app_state(&self.app).edits.session_of(&self.edit.tab_id) {
            Some(id) if !self.disconnected(&id) => RemoteEditSession::Kept,
            _ => RemoteEditSession::Lost,
        }
    }

    fn publish(&self) {
        let left = self.session_left();
        let view = {
            let mut view = self.edit.view.lock_unpoisoned();
            view.state = self.state;
            view.error = self.error.clone();
            view.held = self.held;
            view.partial = self.partial;
            // `reload` marks the view, whatever this worker is busy with.
            if view.session != RemoteEditSession::Tab {
                view.session = left;
            }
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
                host_id: "h1".to_owned(),
                host: "web-01".to_owned(),
                session: RemoteEditSession::Tab,
                name: id.to_owned(),
                remote_path: format!("/srv/{id}"),
                state: RemoteEditState::Saved,
                error: None,
                held: false,
                partial: false,
            }),
        })
    }

    #[test]
    fn a_file_that_finishes_opening_after_the_reload_is_not_edited() {
        let edits = RemoteEdits::default();
        let gone = || Err(AppError::new(ErrorCode::Cancelled, "window reloaded"));
        assert!(edits.add(edit("e1", "t1"), "s1".into(), gone).is_err());
        assert!(edits.is_empty() && edits.reload().is_empty());
    }

    #[test]
    fn a_file_opened_twice_at_once_is_edited_once() {
        let edits = RemoteEdits::default();
        let first = edit("e1", "t1");
        let mut again = edit("e2", "t1");
        Arc::get_mut(&mut again).unwrap().remote = first.remote.clone();
        for opened in [first.clone(), again] {
            let held = edits.add(opened, "s1".into(), || Ok(())).unwrap();
            assert!(Arc::ptr_eq(&held, &first));
        }
        assert_eq!(edits.list().len(), 1);
    }

    #[test]
    fn a_reload_keeps_the_sessions_of_tabs_with_edits_until_the_last_one_ends() {
        let edits = RemoteEdits::default();
        for (id, tab, session) in [("e1", "t1", "s1"), ("e2", "t1", "s1"), ("e3", "t2", "s2")] {
            edits.add(edit(id, tab), session.into(), || Ok(())).unwrap();
        }
        edits.set_session("without edits", Some("s3".into()));

        let mut kept = edits.reload();
        kept.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(kept.len(), 2);
        assert_eq!(
            edits.kept_sessions(),
            HashSet::from(["s1".into(), "s2".into()])
        );
        // The first reload already waits for them.
        assert!(edits.reload().is_empty());

        let needed = |kept: &mut KeptSession| {
            kept.unneeded.try_recv() == Err(oneshot::error::TryRecvError::Empty)
        };
        edits.remove(&edit("e1", "t1"));
        assert!(needed(&mut kept[0]) && needed(&mut kept[1]));
        edits.remove(&edit("e2", "t1"));
        assert!(!needed(&mut kept[0]) && needed(&mut kept[1]));
        assert_eq!(edits.kept_sessions(), HashSet::from(["s2".into()]));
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
