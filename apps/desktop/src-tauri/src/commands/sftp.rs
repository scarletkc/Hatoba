use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use hatoba_ssh::{SftpClient, SshError, SshErrorKind, TransferProgress};
use tauri::{AppHandle, State};
use tauri_specta::Event;
use tokio_util::sync::CancellationToken;

use crate::dto::{
    DirectoryListing, FileEntry, FileStat, RemoteEditView, TransferDirection,
    TransferProgressEvent, TransferState,
};
use crate::error::{AppError, AppResult};
use crate::remote_edit;
use crate::state::{AppState, MutexExt, state as app_state};

/// Sessions stay connected behind the lock screen, but take no input until unlocked, so every SFTP
/// command fails while locked.
pub(crate) async fn client(state: &AppState, session_id: &str) -> AppResult<SftpClient> {
    drop(state.require_unlocked()?);
    let live = state.ssh.get(session_id)?;
    let client = live.sftp.get_or_try_init(|| live.session.sftp()).await?;
    Ok(client.clone())
}

fn entry(e: hatoba_ssh::FileEntry) -> FileEntry {
    FileEntry {
        name: e.name,
        path: e.path,
        is_dir: e.is_dir,
        is_symlink: e.is_symlink,
        size: e.size,
        modified: e.modified,
        permissions: e.permissions,
    }
}

fn join_remote(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn validate_name(name: &str) -> AppResult<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(AppError::invalid("name", "invalid file name"));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_home(state: State<'_, AppState>, session_id: String) -> AppResult<String> {
    Ok(client(&state, &session_id).await?.home().await?)
}

fn file_stat(s: hatoba_ssh::RemoteStat) -> FileStat {
    FileStat {
        is_dir: s.is_dir(),
        size: s.size,
        modified: s.mtime.map(|t| i64::from(t) * 1000),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_list(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> AppResult<DirectoryListing> {
    let (stat, entries) = client(&state, &session_id)
        .await?
        .list_with_stat(&path)
        .await?;
    Ok(DirectoryListing {
        entries: entries.into_iter().map(entry).collect(),
        stat: stat.map(file_stat),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_stat(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> AppResult<Option<FileStat>> {
    let stat = client(&state, &session_id).await?.stat(&path).await?;
    Ok(stat.map(file_stat))
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_rename(
    state: State<'_, AppState>,
    session_id: String,
    from: String,
    to: String,
) -> AppResult<()> {
    if let Some(name) = to.rsplit('/').next() {
        validate_name(name)?;
    }
    Ok(client(&state, &session_id)
        .await?
        .rename(&from, &to)
        .await?)
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_remove(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
    is_dir: bool,
) -> AppResult<()> {
    if path.trim_end_matches('/').is_empty() {
        return Err(AppError::invalid(
            "path",
            "refusing to delete the root directory",
        ));
    }
    let sftp = client(&state, &session_id).await?;
    if is_dir {
        sftp.remove_recursive(&path).await?
    } else {
        sftp.remove_file(&path).await?
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_mkdir(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> AppResult<()> {
    if let Some(name) = path.trim_end_matches('/').rsplit('/').next() {
        validate_name(name)?;
    }
    Ok(client(&state, &session_id).await?.mkdir(&path).await?)
}

pub(crate) struct Transfer {
    app: AppHandle,
    id: String,
    session_id: String,
    direction: TransferDirection,
    remote_path: String,
    name: String,
    last: std::sync::Mutex<TransferProgress>,
}

const NO_PROGRESS: TransferProgress = TransferProgress {
    bytes: 0,
    total: 0,
    bytes_per_sec: 0,
};

impl Transfer {
    fn begin(
        app: AppHandle,
        session_id: String,
        direction: TransferDirection,
        remote_path: String,
        name: String,
        first: TransferState,
    ) -> (std::sync::Arc<Self>, CancellationToken) {
        let id = uuid::Uuid::now_v7().to_string();
        let token = CancellationToken::new();
        app_state(&app).ssh.add_transfer(id.clone(), token.clone());
        let transfer = std::sync::Arc::new(Self {
            app,
            id,
            session_id,
            direction,
            remote_path,
            name,
            last: std::sync::Mutex::new(NO_PROGRESS),
        });
        // hatoba-ssh reports progress from the moment the transfer begins, which turns a waiting
        // one into a running one.
        transfer.emit(NO_PROGRESS, first, None);
        (transfer, token)
    }

    fn end(&self, token: &CancellationToken, result: &Result<(), hatoba_ssh::SshError>) {
        match result {
            Ok(()) => self.finish(TransferState::Done, None),
            Err(_) if token.is_cancelled() => self.finish(TransferState::Cancelled, None),
            Err(e) => self.finish(TransferState::Failed, Some(e.message.clone())),
        }
        app_state(&self.app).ssh.finish_transfer(&self.id);
    }

    fn reporter(self: &std::sync::Arc<Self>) -> impl Fn(TransferProgress) + Send + Sync + 'static {
        let t = self.clone();
        move |p: TransferProgress| t.progress(p)
    }

    fn progress(&self, p: TransferProgress) {
        *self.last.lock_unpoisoned() = p;
        self.emit(p, TransferState::Running, None);
    }

    fn finish(&self, state: TransferState, error: Option<String>) {
        let p = *self.last.lock_unpoisoned();
        self.emit(p, state, error);
    }

    fn emit(&self, p: TransferProgress, state: TransferState, error: Option<String>) {
        let _ = TransferProgressEvent {
            transfer_id: self.id.clone(),
            session_id: self.session_id.clone(),
            direction: self.direction,
            name: self.name.clone(),
            uploaded_path: (self.direction == TransferDirection::Upload
                && state == TransferState::Done)
                .then(|| self.remote_path.clone()),
            bytes: p.bytes,
            total: p.total,
            bytes_per_sec: p.bytes_per_sec,
            state,
            error,
        }
        .emit(&self.app);
    }
}

type TransferRun = Box<
    dyn FnOnce(
            Box<dyn Fn(TransferProgress) + Send + Sync>,
            CancellationToken,
        ) -> futures::future::BoxFuture<'static, Result<(), hatoba_ssh::SshError>>
        + Send,
>;

/// Progress arrives as `transfer://progress`. `run` takes the session's turn, so the transfer
/// shows as waiting until then.
fn spawn_transfer(
    app: AppHandle,
    session_id: String,
    direction: TransferDirection,
    remote_path: String,
    name: String,
    run: TransferRun,
) -> String {
    let (transfer, token) = Transfer::begin(
        app,
        session_id,
        direction,
        remote_path,
        name,
        TransferState::Waiting,
    );
    let id = transfer.id.clone();
    tauri::async_runtime::spawn(async move {
        let result = run(Box::new(transfer.reporter()), token.clone()).await;
        transfer.end(&token, &result);
    });
    id
}

/// For a transfer that `run` makes with an [`SftpClient::alongside`] client, which starts at once.
pub(crate) async fn run_transfer(
    app: AppHandle,
    session_id: String,
    direction: TransferDirection,
    remote_path: String,
    name: String,
    run: TransferRun,
) -> Result<(), hatoba_ssh::SshError> {
    let (transfer, token) = Transfer::begin(
        app,
        session_id,
        direction,
        remote_path,
        name,
        TransferState::Running,
    );
    let result = run(Box::new(transfer.reporter()), token.clone()).await;
    transfer.end(&token, &result);
    result
}

/// `local_path` comes from the native save dialog.
#[tauri::command]
#[specta::specta]
pub async fn sftp_download(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    remote_path: String,
    local_path: String,
) -> AppResult<String> {
    let sftp = client(&state, &session_id).await?;
    let name = remote_path
        .rsplit('/')
        .next()
        .unwrap_or(&remote_path)
        .to_owned();
    let local = PathBuf::from(local_path);
    Ok(spawn_transfer(
        app,
        session_id,
        TransferDirection::Download,
        remote_path.clone(),
        name,
        Box::new(move |progress, token| {
            Box::pin(async move { sftp.download(&remote_path, &local, progress, token).await })
        }),
    ))
}

/// `local_dir` comes from the native folder dialog. The file keeps its name there, or gets " (1)",
/// " (2)" and so on when the name is taken, as browsers number downloads.
#[tauri::command]
#[specta::specta]
pub async fn sftp_download_into(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    remote_path: String,
    local_dir: String,
) -> AppResult<String> {
    let sftp = client(&state, &session_id).await?;
    let name = remote_path
        .rsplit('/')
        .next()
        .unwrap_or(&remote_path)
        .to_owned();
    let local_name = local_name(&name)?;
    let dir = PathBuf::from(local_dir);
    Ok(spawn_transfer(
        app,
        session_id,
        TransferDirection::Download,
        remote_path.clone(),
        name,
        Box::new(move |progress, token| {
            Box::pin(async move {
                // The file takes its name only once it is complete, so quitting midway leaves no
                // empty or partial file under it.
                let tag = uuid::Uuid::new_v4().simple().to_string();
                let staged = dir.join(staged_name(&local_name, &tag[..8]));
                sftp.download(&remote_path, &staged, progress, token)
                    .await?;
                publish(&staged, &dir, &local_name).map_err(|e| {
                    let target = dir.join(&local_name);
                    SshError::new(SshErrorKind::Io, format!("save {}: {e}", target.display()))
                })?;
                Ok(())
            })
        }),
    ))
}

/// The server names the file, so the name must stay one entry of the chosen folder. Characters
/// that Windows refuses in a name become `_`, and a device name gets `_` in front, as browsers save
/// them.
fn local_name(name: &str) -> AppResult<String> {
    #[cfg(windows)]
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    #[cfg(windows)]
    let name = if names_a_device(&name) {
        format!("_{name}")
    } else {
        name
    };
    #[cfg(not(windows))]
    let name = name.to_owned();
    let mut parts = Path::new(&name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(part)), None) if part == name.as_str() => Ok(name),
        _ => Err(AppError::invalid(
            "name",
            "not a file name on this computer",
        )),
    }
}

/// Windows opens the device for these names, also with an extension: `nul.tar.gz` is `NUL`.
#[cfg(windows)]
fn names_a_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

const NUMBERED_NAMES: u32 = 100;

/// The most bytes a file name holds on the common file systems.
const NAME_BYTES: usize = 255;
/// hatoba-ssh downloads into `<path>.<8 characters>.part`.
const PART_SUFFIX_BYTES: usize = 14;

/// A download waits under its own name and `tag`, so a `.part` left by quitting midway shows which
/// file it was. The name is cut where the `.part` name would not fit.
fn staged_name(name: &str, tag: &str) -> String {
    let mut end = name
        .len()
        .min(NAME_BYTES - PART_SUFFIX_BYTES - 1 - tag.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}.{tag}", &name[..end])
}

/// Moves a finished download to `name` in `dir`, or to the first numbered name that no entry has.
fn publish(staged: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let result = reserve_local(dir, name).and_then(|local| match std::fs::rename(staged, &local) {
        Ok(()) => Ok(local),
        Err(e) => {
            let _ = std::fs::remove_file(&local);
            Err(e)
        }
    });
    if result.is_err() {
        let _ = std::fs::remove_file(staged);
    }
    result
}

/// Creates the file empty, so a download finishing at the same moment can't take the same name,
/// even one that differs only in case on the server but not on this computer.
fn reserve_local(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, extension) = split_extension(name);
    for n in 0..NUMBERED_NAMES {
        let path = match n {
            0 => dir.join(name),
            n => dir.join(format!("{stem} ({n}){extension}")),
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            // Windows refuses a file where a folder has the name with another error.
            Err(e) if e.kind() == ErrorKind::AlreadyExists || path.exists() => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "the name and its numbered names are taken",
    ))
}

/// A `.tar.gz` stays whole, so the number goes before it, as browsers place it.
fn split_extension(name: &str) -> (&str, &str) {
    let Some(dot) = name.rfind('.').filter(|&i| i > 0) else {
        return (name, "");
    };
    let start = name[..dot]
        .strip_suffix(".tar")
        .map(str::len)
        .filter(|&i| i > 0)
        .unwrap_or(dot);
    name.split_at(start)
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_upload(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    local_path: String,
    remote_dir: String,
) -> AppResult<String> {
    let sftp = client(&state, &session_id).await?;
    let local = PathBuf::from(&local_path);
    let name = local
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| AppError::invalid("local_path", "not a file"))?;
    validate_name(&name)?;
    let remote = join_remote(&remote_dir, &name);
    Ok(spawn_transfer(
        app,
        session_id,
        TransferDirection::Upload,
        remote.clone(),
        name,
        Box::new(move |progress, token| {
            Box::pin(async move { sftp.upload(&local, &remote, progress, token).await })
        }),
    ))
}

#[tauri::command]
#[specta::specta]
pub fn transfer_cancel(state: State<'_, AppState>, transfer_id: String) {
    state.ssh.cancel_transfer(&transfer_id);
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_edit_open(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    session_id: String,
    path: String,
) -> AppResult<RemoteEditView> {
    let editor = state.with_unlocked(|v| Ok(editor(v)))?;
    remote_edit::open(&app, tab_id, session_id, path, editor).await
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_edit_reopen(state: State<'_, AppState>, edit_id: String) -> AppResult<()> {
    let editor = state.with_unlocked(|v| Ok(editor(v)))?;
    let copy = state.edits.reopen_path(&edit_id)?;
    remote_edit::open_editor(copy, editor).await
}

/// The session the tab is connected with, or `None`; saves that waited for it upload.
#[tauri::command]
#[specta::specta]
pub fn sftp_edit_session(state: State<'_, AppState>, tab_id: String, session_id: Option<String>) {
    state.edits.set_session(&tab_id, session_id);
}

/// Uploads an edited file now, as a retry, or over a change made on the server when `overwrite`.
#[tauri::command]
#[specta::specta]
pub async fn sftp_edit_upload(
    state: State<'_, AppState>,
    edit_id: String,
    overwrite: bool,
) -> AppResult<()> {
    state.with_unlocked(|_| Ok(()))?;
    state.edits.upload(&edit_id, overwrite).await
}

#[tauri::command]
#[specta::specta]
pub async fn sftp_edit_discard(state: State<'_, AppState>, edit_id: String) -> AppResult<()> {
    state.with_unlocked(|_| Ok(()))?;
    state.edits.discard(&edit_id).await
}

/// Returns whether editing ended; a save that cannot upload yet, as behind the lock screen, keeps
/// it going until it does.
#[tauri::command]
#[specta::specta]
pub async fn sftp_edit_stop(
    state: State<'_, AppState>,
    edit_id: String,
    upload: bool,
) -> AppResult<bool> {
    state.edits.stop(&edit_id, upload).await
}

/// Whether an edited file's copy holds a save the server does not have, also one not noticed yet.
#[tauri::command]
#[specta::specta]
pub async fn sftp_edit_changed(state: State<'_, AppState>, edit_id: String) -> AppResult<bool> {
    state.edits.changed(&edit_id).await
}

#[tauri::command]
#[specta::specta]
pub fn sftp_edit_list(state: State<'_, AppState>) -> Vec<RemoteEditView> {
    state.edits.list()
}

#[tauri::command]
#[specta::specta]
pub fn sftp_edit_quit(app: AppHandle, state: State<'_, AppState>) {
    state.edits.allow_quit();
    app.exit(0);
}

fn editor(vault: &hatoba_core::vault::Vault) -> Option<String> {
    crate::prefs::read(vault).ok()?.sftp_editor
}

#[cfg(test)]
mod tests {
    use hatoba_core::{KdfParams, Vault};

    use super::{
        NAME_BYTES, PART_SUFFIX_BYTES, client, local_name, publish, reserve_local, split_extension,
        staged_name,
    };
    use crate::error::ErrorCode;
    use crate::state::AppState;

    #[test]
    fn a_server_name_stays_one_entry_of_the_folder() {
        assert_eq!(local_name("notes.txt").unwrap(), "notes.txt");
        for name in ["", ".", ".."] {
            assert!(local_name(name).is_err(), "{name:?}");
        }
        #[cfg(windows)]
        {
            assert_eq!(local_name(r"..\..\run.bat").unwrap(), ".._.._run.bat");
            assert_eq!(local_name("../run.bat").unwrap(), ".._run.bat");
            assert_eq!(local_name("C:run.bat").unwrap(), "C_run.bat");
            assert_eq!(
                local_name("backup-12:00.tar.gz").unwrap(),
                "backup-12_00.tar.gz"
            );
            assert_eq!(local_name("CON").unwrap(), "_CON");
            assert_eq!(local_name("nul.tar.gz").unwrap(), "_nul.tar.gz");
            assert_eq!(local_name("com1.log").unwrap(), "_com1.log");
            assert_eq!(local_name("console.txt").unwrap(), "console.txt");
            assert_eq!(local_name("com10").unwrap(), "com10");
        }
        #[cfg(not(windows))]
        {
            assert!(local_name("../run.sh").is_err());
            assert!(local_name("a/").is_err());
            assert_eq!(local_name(r"a\b:c").unwrap(), r"a\b:c");
        }
    }

    #[test]
    fn numbers_go_before_the_extension() {
        assert_eq!(split_extension("notes.txt"), ("notes", ".txt"));
        assert_eq!(split_extension("logs.tar.gz"), ("logs", ".tar.gz"));
        assert_eq!(split_extension(".bashrc"), (".bashrc", ""));
        assert_eq!(split_extension(".tar.gz"), (".tar", ".gz"));
        assert_eq!(split_extension("Makefile"), ("Makefile", ""));
    }

    #[test]
    fn a_taken_name_gets_the_next_number() {
        let dir = tempfile::tempdir().unwrap();
        let names = |n: usize| {
            (0..n)
                .map(|_| reserve_local(dir.path(), "notes.txt").unwrap())
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(3), ["notes.txt", "notes (1).txt", "notes (2).txt"]);

        std::fs::create_dir(dir.path().join("logs")).unwrap();
        let file = reserve_local(dir.path(), "logs").unwrap();
        assert_eq!(file.file_name().unwrap(), "logs (1)");
    }

    #[test]
    fn a_long_name_leaves_room_for_the_part_suffix() {
        assert_eq!(staged_name("notes.txt", "1a2b3c4d"), "notes.txt.1a2b3c4d");
        let long = "日".repeat(85);
        let staged = staged_name(&long, "1a2b3c4d");
        assert!(staged.len() + PART_SUFFIX_BYTES <= NAME_BYTES);
        assert_eq!(staged, format!("{}.1a2b3c4d", "日".repeat(77)));
    }

    #[test]
    fn a_finished_download_takes_the_first_free_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "old").unwrap();
        let staged = dir.path().join("notes.txt.1a2b3c4d");
        std::fs::write(&staged, "new").unwrap();

        let saved = publish(&staged, dir.path(), "notes.txt").unwrap();
        assert_eq!(saved.file_name().unwrap(), "notes (1).txt");
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "new");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("notes.txt")).unwrap(),
            "old"
        );
        assert!(!staged.exists());
    }

    #[test]
    fn a_failed_move_leaves_no_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone.1a2b3c4d");
        assert!(publish(&missing, dir.path(), "gone").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn sftp_commands_fail_behind_the_lock_screen() {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("correct horse battery staple", KdfParams::for_tests())
            .unwrap();
        let state = AppState::new(vault, false);
        let unlocked = client(&state, "s1").await.err().unwrap();
        assert_ne!(unlocked.code, ErrorCode::Locked);

        state.vault().lock();
        let locked = client(&state, "s1").await.err().unwrap();
        assert_eq!(locked.code, ErrorCode::Locked);
    }
}
