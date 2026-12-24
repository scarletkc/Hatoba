use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::Poll;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::stream::{FuturesUnordered, StreamExt};
use russh_sftp::client::{Config as SftpConfig, SftpSession};
use russh_sftp::protocol::{OpenFlags, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::{SshError, SshErrorKind};
use crate::session::SshSession;

const CHUNK: usize = 256 * 1024;
const SFTP_CONCURRENT_WRITES: usize = 64;
const SFTP_WRITE_PACKET_LEN: u32 = 32 * 1024;
const _: () = assert!(CHUNK >= SFTP_WRITE_PACKET_LEN as usize);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFLNK: u32 = 0o120_000;
const S_IFREG: u32 = 0o100_000;
const PART_ATTEMPTS: u32 = 16;
/// The bytes a transfer kept queued ahead of the reply it waited for before the write window grew
/// to 64 x 32 KiB: 16 writes of 32 KiB. A link that crossed them within the request timeout worked.
const OLD_WINDOW: u64 = 16 * 32 * 1024;
/// Upload progress trails the bytes handed to russh-sftp by the write window, the bytes not yet
/// acknowledged.
const WRITE_WINDOW: u64 = SFTP_CONCURRENT_WRITES as u64 * SFTP_WRITE_PACKET_LEN as u64;
const DELETE_LIST_CONCURRENCY: usize = 16;
const DELETE_CONCURRENCY: usize = 32;
const STAT_CONCURRENCY: usize = 32;

type SftpError = russh_sftp::client::error::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<i64>,
    pub permissions: String,
    pub mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TransferProgress {
    pub bytes: u64,
    pub total: u64,
    pub bytes_per_sec: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteStat {
    pub size: u64,
    pub mtime: Option<u32>,
    pub mode: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
}

impl RemoteStat {
    pub fn is_dir(&self) -> bool {
        self.mode.is_some_and(|m| m & S_IFMT == S_IFDIR)
    }

    /// The entry is something other than a regular file or a directory: a FIFO, a socket or a
    /// device, which never ends or cannot be read as a file.
    pub fn is_special(&self) -> bool {
        self.mode
            .is_some_and(|m| !matches!(m & S_IFMT, 0 | S_IFREG | S_IFDIR | S_IFLNK))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Clone)]
pub struct SftpClient {
    sftp: Arc<SftpSession>,
    /// Keeps the underlying connection alive.
    session: SshSession,
    transfers: Arc<Transfers>,
    /// Whether this client's transfers wait for the session's turn.
    queued: bool,
}

fn sftp_config() -> SftpConfig {
    // Match OpenSSH's sftp write window (64 x 32 KiB = 2 MiB in flight). Keep 32 KiB write
    // packets because without `limits@openssh.com`, russh-sftp bounds writes only by this
    // setting. Leave `max_concurrent_reads` at the default (16) because reads probe up to
    // `max_packet_len` (256 KiB), where 64 requests would queue 16 MiB, and the timeout a transfer
    // gets grows with its window (`transfer_timeout_secs`).
    SftpConfig {
        max_concurrent_writes: SFTP_CONCURRENT_WRITES,
        max_write_packet_len: SFTP_WRITE_PACKET_LEN,
        request_timeout_secs: 30,
        ..SftpConfig::default()
    }
}

/// russh-sftp starts a request's timeout when the SSH channel takes the request, and the channel
/// takes a whole window before any of it is sent. So the last request of a full window fails unless
/// the whole window crosses the link within the timeout. While a transfer runs, the timeout grows
/// with the larger of its windows, so the slowest link a transfer works on is no faster than it was
/// with [`OLD_WINDOW`].
fn transfer_timeout_secs(config: &SftpConfig) -> u64 {
    let writes = config.max_concurrent_writes as u64 * u64::from(config.max_write_packet_len);
    // Reads ask for up to `max_packet_len` each.
    let reads = config.max_concurrent_reads as u64 * u64::from(config.max_packet_len);
    config.request_timeout_secs * writes.max(reads).div_ceil(OLD_WINDOW).max(1)
}

/// The transfers of one SFTP session run one at a time, in the order they started, as OpenSSH's
/// sftp runs them: a window sized for one transfer is too much for several sharing the link. Those
/// of an [`SftpClient::alongside`] client run at once instead.
struct Transfers {
    turn: tokio::sync::Mutex<()>,
    closed: CancellationToken,
    request_timeout: u64,
    transfer_timeout: u64,
    /// The transfers running now, counted under the lock that also sets the timeout, so one that
    /// ends cannot put the short timeout back after another one raised it.
    running: std::sync::Mutex<usize>,
}

enum Waited {
    Cancelled,
    Closed,
}

impl Transfers {
    fn new(config: &SftpConfig) -> Self {
        Self {
            turn: tokio::sync::Mutex::new(()),
            closed: CancellationToken::new(),
            request_timeout: config.request_timeout_secs,
            transfer_timeout: transfer_timeout_secs(config),
            running: std::sync::Mutex::new(0),
        }
    }

    /// Waits for the session's turn, which ends when the returned [`Turn`] is dropped.
    async fn turn<'a>(
        &'a self,
        sftp: &'a SftpSession,
        cancel: &CancellationToken,
    ) -> Result<Turn<'a>, Waited> {
        let turn = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Waited::Cancelled),
            () = self.closed.cancelled() => return Err(Waited::Closed),
            turn = self.turn.lock() => turn,
        };
        Ok(Turn {
            _running: self.running(sftp),
            _turn: Some(turn),
        })
    }

    /// A transfer that runs at once, beside the turns.
    fn alongside<'a>(&'a self, sftp: &'a SftpSession) -> Turn<'a> {
        Turn {
            _running: self.running(sftp),
            _turn: None,
        }
    }

    fn running<'a>(&'a self, sftp: &'a SftpSession) -> Running<'a> {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if *running == 0 {
            // Every request the session sends meanwhile, also a folder listing or a stat, queues
            // behind the transfer's window, so it gets the longer timeout too.
            sftp.set_timeout(self.transfer_timeout);
        }
        *running += 1;
        Running {
            transfers: self,
            sftp,
        }
    }

    /// Ends the transfers still waiting for their turn.
    fn close(&self) {
        self.closed.cancel();
    }
}

struct Turn<'a> {
    _running: Running<'a>,
    _turn: Option<tokio::sync::MutexGuard<'a, ()>>,
}

/// Keeps the longer request timeout until the last running transfer drops it.
struct Running<'a> {
    transfers: &'a Transfers,
    sftp: &'a SftpSession,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut running = self
            .transfers
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *running -= 1;
        if *running == 0 {
            self.sftp.set_timeout(self.transfers.request_timeout);
        }
    }
}

impl SftpClient {
    pub(crate) async fn start<S>(session: SshSession, stream: S) -> Result<Self, SshError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let config = sftp_config();
        let transfers = Arc::new(Transfers::new(&config));
        let sftp = SftpSession::new_with_config(stream, config)
            .await
            .map_err(|e| {
                if session.is_closed() {
                    session.close_error()
                } else {
                    SshError::new(
                        SshErrorKind::Sftp,
                        format!("SFTP initialization failed: {e}"),
                    )
                }
            })?;
        Ok(Self {
            sftp: Arc::new(sftp),
            session,
            transfers,
            queued: true,
        })
    }

    /// The same session, whose transfers run at once beside the queued ones: a file opened or
    /// saved in an editor is small, and the user waits on it.
    pub fn alongside(&self) -> Self {
        Self {
            queued: false,
            ..self.clone()
        }
    }

    async fn turn(&self, cancel: &CancellationToken) -> Result<Turn<'_>, SshError> {
        if !self.queued {
            return Ok(self.transfers.alongside(&self.sftp));
        }
        self.transfers
            .turn(&self.sftp, cancel)
            .await
            .map_err(|waited| match waited {
                Waited::Cancelled => SshError::cancelled(),
                Waited::Closed => self.session.close_error(),
            })
    }

    /// Converts a library error, preferring the connection error if the
    /// connection is gone.
    fn err(&self, op: &str, path: &str, e: SftpError) -> SshError {
        if self.session.is_closed() {
            return self.session.close_error();
        }
        let mut err = SshError::from(e);
        err.message = format!("{op} {path}: {}", err.message);
        err
    }

    pub async fn home(&self) -> Result<String, SshError> {
        self.sftp
            .canonicalize(".")
            .await
            .map_err(|e| self.err("resolve", ".", e))
    }

    pub async fn stat(&self, path: &str) -> Result<Option<RemoteStat>, SshError> {
        match self.sftp.metadata(path).await {
            Ok(meta) => Ok(Some(remote_stat(meta))),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
                Ok(None)
            }
            Err(e) => Err(self.err("stat", path, e)),
        }
    }

    pub async fn resolve(&self, path: &str) -> Result<String, SshError> {
        self.sftp
            .canonicalize(path)
            .await
            .map_err(|e| self.err("resolve", path, e))
    }

    pub async fn is_dir(&self, path: &str) -> Option<bool> {
        let meta = self.sftp.metadata(path).await.ok()?;
        Some(meta.permissions.unwrap_or(0) & S_IFMT == S_IFDIR)
    }

    pub async fn list(&self, path: &str) -> Result<Vec<FileEntry>, SshError> {
        list_on(&self.sftp, path, |op, p, e| self.err(op, p, e)).await
    }

    /// Sends the folder `stat` strictly before `opendir` on the same SFTP channel so the baseline
    /// mtime is never newer than the snapshot without paying an extra round trip between them.
    /// A failed `stat` yields `None` when the listing succeeds.
    pub async fn list_with_stat(
        &self,
        path: &str,
    ) -> Result<(Option<RemoteStat>, Vec<FileEntry>), SshError> {
        list_with_stat_on(&self.sftp, path, |op, p, e| self.err(op, p, e)).await
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), SshError> {
        self.sftp
            .create_dir(path)
            .await
            .map_err(|e| self.err("create directory", path, e))
    }

    /// Renames or moves a file or directory. SFTP v3 refuses to overwrite an existing target.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SshError> {
        self.sftp
            .rename(from, to)
            .await
            .map_err(|e| self.err("rename", from, e))
    }

    pub async fn remove_file(&self, path: &str) -> Result<(), SshError> {
        self.sftp
            .remove_file(path)
            .await
            .map_err(|e| self.err("delete", path, e))
    }

    pub async fn remove_dir(&self, path: &str) -> Result<(), SshError> {
        self.sftp
            .remove_dir(path)
            .await
            .map_err(|e| self.err("delete directory", path, e))
    }

    /// Symlinks are removed, never followed.
    pub async fn remove_recursive(&self, path: &str) -> Result<(), SshError> {
        remove_recursive_on(
            &self.sftp,
            path,
            || self.session.is_closed(),
            |op, p, e| self.err(op, p, e),
        )
        .await
    }

    /// Data is written to a new `<local>.<token>.part` file and renamed on success; the partial
    /// file is deleted on failure or cancellation. The temporary file is created exclusively, so an
    /// existing file is never overwritten or deleted in its place.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        progress: impl Fn(TransferProgress) + Send + Sync + 'static,
        cancel: CancellationToken,
    ) -> Result<(), SshError> {
        let _turn = self.turn(&cancel).await?;
        let meta = self
            .sftp
            .metadata(remote)
            .await
            .map_err(|e| self.err("stat", remote, e))?;
        let stat = remote_stat(meta);
        check_downloadable(remote, stat)?;
        if cancel.is_cancelled() {
            return Err(SshError::cancelled());
        }
        let mut source = self
            .sftp
            .open(remote)
            .await
            .map_err(|e| self.err("open", remote, e))?;
        let (part, target) = match create_local_part(local, false).await {
            Ok(created) => created,
            Err(e) => {
                let _ = source.close().await;
                return Err(e);
            }
        };
        let result = self
            .download_to(
                remote,
                &mut source,
                &part,
                target,
                stat.size,
                &progress,
                &cancel,
            )
            .await;
        let _ = source.close().await;
        match result {
            Ok(()) => tokio::fs::rename(&part, local).await.map_err(|e| {
                let _ = std::fs::remove_file(&part);
                SshError::io_context(&format!("finalize {}", local.display()), &e)
            }),
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                Err(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_to(
        &self,
        remote: &str,
        source: &mut russh_sftp::client::fs::File,
        part: &Path,
        mut target: tokio::fs::File,
        total: u64,
        progress: &(impl Fn(TransferProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<(), SshError> {
        let mut tracker = Tracker::started(total, progress);
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(SshError::cancelled()),
                read = source.read(&mut buf) => read.map_err(|e| self.io_to_sftp("read", remote, e))?,
            };
            if n == 0 {
                break;
            }
            target
                .write_all(&buf[..n])
                .await
                .map_err(|e| SshError::io_context(&format!("write {}", part.display()), &e))?;
            tracker.advance(n as u64, progress);
        }
        target
            .flush()
            .await
            .map_err(|e| SshError::io_context(&format!("write {}", part.display()), &e))?;
        drop(target);
        tracker.finish(progress);
        Ok(())
    }

    /// Data is written to a new `<remote>.<token>.part` file and renamed on success so an
    /// interrupted upload never clobbers an existing file; the partial file is deleted on failure
    /// or cancellation. The temporary file is created exclusively, so an existing file is never
    /// overwritten or deleted in its place.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        progress: impl Fn(TransferProgress) + Send + Sync + 'static,
        cancel: CancellationToken,
    ) -> Result<(), SshError> {
        self.upload_with_mode(local, remote, None, progress, cancel)
            .await
    }

    /// [`upload`](Self::upload), which gives the file the permission bits `mode` before any
    /// content goes in, as [`write_back`](Self::write_back) does; `None` leaves the server's.
    pub async fn upload_with_mode(
        &self,
        local: &Path,
        remote: &str,
        mode: Option<u32>,
        progress: impl Fn(TransferProgress) + Send + Sync + 'static,
        cancel: CancellationToken,
    ) -> Result<(), SshError> {
        let _turn = self.turn(&cancel).await?;
        let meta = tokio::fs::metadata(local)
            .await
            .map_err(|e| SshError::io_context(&format!("stat {}", local.display()), &e))?;
        if !meta.is_file() {
            return Err(SshError::new(
                SshErrorKind::Io,
                format!("{} is not a regular file", local.display()),
            ));
        }
        let source = tokio::fs::File::open(local)
            .await
            .map_err(|e| SshError::io_context(&format!("open {}", local.display()), &e))?;
        let (part, target) = self
            .create_remote_part(remote, mode)
            .await
            .map_err(|(e, _)| e)?;
        let target = self.restrict_part(target, &part, remote, mode).await?;
        let name = local.display().to_string();
        let result = self
            .write_file(
                target,
                source,
                &name,
                &part,
                meta.len(),
                mode,
                &progress,
                &cancel,
            )
            .await;
        self.finish_part(&part, remote, result).await
    }

    /// Like [`upload`](Self::upload) it writes a `.part` file and renames it over `remote`, so a
    /// dropped connection leaves the old file whole. The `.part` file gets the owner, group and
    /// permission bits before any content goes in, so it is never readable by more users than the
    /// file was; a server that refuses the permission bits keeps the mode it gave the `.part` file
    /// only when that grants nothing more, and fails the upload otherwise. When the `.part` file
    /// cannot be created (a folder the login user cannot write) or cannot get the file's owner and
    /// group, the content goes into `remote` itself, which keeps them, and `in_place` is set just
    /// before the file is emptied: a failure after that leaves it partly written, for the next
    /// upload to complete.
    #[allow(clippy::too_many_arguments)]
    pub async fn write_back(
        &self,
        content: Vec<u8>,
        remote: &str,
        old: Option<RemoteStat>,
        in_place: &AtomicBool,
        progress: impl Fn(TransferProgress) + Send + Sync + 'static,
        cancel: CancellationToken,
    ) -> Result<(), SshError> {
        let _turn = self.turn(&cancel).await?;
        let total = content.len() as u64;
        let source = std::io::Cursor::new(content);
        let mode = old.and_then(|old| old.mode).map(|mode| mode & 0o7777);
        let created = self.create_remote_part(remote, mode).await;
        let (part, target) = match (created, &old) {
            (Ok(created), _) => created,
            (Err((_, true)), Some(old)) => {
                return self
                    .write_in_place(source, total, remote, old, in_place, &progress, &cancel)
                    .await;
            }
            (Err((e, _)), _) => return Err(e),
        };
        if let Some(old) = &old
            && !self.keep_owner(&target, old).await
        {
            drop(target);
            let _ = self.sftp.remove_file(part.as_str()).await;
            return self
                .write_in_place(source, total, remote, old, in_place, &progress, &cancel)
                .await;
        }
        let target = self.restrict_part(target, &part, remote, mode).await?;
        let result = self
            .write_file(
                target,
                source,
                "the content",
                &part,
                total,
                mode,
                &progress,
                &cancel,
            )
            .await;
        self.finish_part(&part, remote, result).await
    }

    /// Gives the new `target` file the owner and group of `old`; false when the server refuses,
    /// as it does unless the login user is root or only the group changes to one of theirs.
    async fn keep_owner(&self, target: &russh_sftp::client::fs::File, old: &RemoteStat) -> bool {
        let (uid, gid) = match (old.uid, old.gid) {
            (Some(uid), Some(gid)) => (uid, gid),
            (None, None) => return true,
            // SFTP reports both or neither; an owner known by halves cannot be kept.
            _ => return false,
        };
        let now = target.metadata().await.ok();
        if now.is_some_and(|now| now.uid == Some(uid) && now.gid == Some(gid)) {
            return true;
        }
        let owner = russh_sftp::protocol::FileAttributes {
            uid: Some(uid),
            gid: Some(gid),
            ..Default::default()
        };
        target.set_metadata(owner).await.is_ok()
    }

    /// Sets the permission bits `wanted` on the empty `target` file, through its handle, so a
    /// symlink put in its place meanwhile cannot redirect them. When the server refuses, the file
    /// keeps the mode the server gave it, unless that grants more than `wanted`: a private file
    /// never becomes readable by others.
    async fn restrict(
        &self,
        target: &russh_sftp::client::fs::File,
        remote: &str,
        wanted: u32,
    ) -> Result<(), SshError> {
        let Err(e) = target.set_metadata(permissions(Some(wanted))).await else {
            return Ok(());
        };
        let given = target.metadata().await.ok().and_then(|m| m.permissions);
        if given.is_none_or(|given| given & 0o7777 & !wanted != 0) {
            return Err(self.err("set permissions of", remote, e));
        }
        Ok(())
    }

    /// [`restrict`](Self::restrict) for the new `.part` file `target` when there is a `mode`; when
    /// that fails, the `.part` file is closed and removed.
    async fn restrict_part(
        &self,
        target: russh_sftp::client::fs::File,
        part: &str,
        remote: &str,
        mode: Option<u32>,
    ) -> Result<russh_sftp::client::fs::File, SshError> {
        if let Some(mode) = mode
            && let Err(e) = self.restrict(&target, remote, mode).await
        {
            drop(target);
            let _ = self.sftp.remove_file(part).await;
            return Err(e);
        }
        Ok(target)
    }

    /// Writes `source` into `remote` itself, which keeps its owner, group and mode. The open file
    /// is compared with `old` through its handle before it is emptied, so a symlink put in its
    /// place meanwhile cannot send the write to another file.
    #[allow(clippy::too_many_arguments)]
    async fn write_in_place(
        &self,
        source: impl AsyncRead + Unpin,
        total: u64,
        remote: &str,
        old: &RemoteStat,
        in_place: &AtomicBool,
        progress: &(impl Fn(TransferProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<(), SshError> {
        // Without CREATE, so a file deleted meanwhile is not made again.
        let target = self
            .sftp
            .open_with_flags(remote, OpenFlags::WRITE)
            .await
            .map_err(|e| self.err("open", remote, e))?;
        let now = target
            .metadata()
            .await
            .map_err(|e| self.err("stat", remote, e))?;
        if now.size != Some(old.size)
            || now.mtime != old.mtime
            || now.uid != old.uid
            || now.gid != old.gid
        {
            return Err(SshError::new(
                SshErrorKind::Sftp,
                format!("{remote} changed on the server while it was being saved"),
            ));
        }
        in_place.store(true, Ordering::Relaxed);
        let empty = russh_sftp::protocol::FileAttributes {
            size: Some(0),
            ..Default::default()
        };
        target
            .set_metadata(empty)
            .await
            .map_err(|e| self.err("write", remote, e))?;
        let mode = old.mode.map(|mode| mode & 0o7777);
        self.write_file(
            target,
            source,
            "the content",
            remote,
            total,
            mode,
            progress,
            cancel,
        )
        .await
    }

    async fn finish_part(
        &self,
        part: &str,
        remote: &str,
        result: Result<(), SshError>,
    ) -> Result<(), SshError> {
        match result {
            Ok(()) => replace_on(&self.sftp, part, remote, |op, p, e| self.err(op, p, e)).await,
            Err(e) => {
                let _ = self.sftp.remove_file(part).await;
                Err(e)
            }
        }
    }

    async fn create_remote_part(
        &self,
        remote: &str,
        mode: Option<u32>,
    ) -> Result<(String, russh_sftp::client::fs::File), (SshError, bool)> {
        let attrs = permissions(mode);
        let mut last = None;
        for _ in 0..PART_ATTEMPTS {
            let part = format!("{remote}.{}.part", part_token());
            // EXCLUDE (O_EXCL) fails on any existing entry, including a symlink.
            match self
                .sftp
                .open_with_flags_and_attributes(
                    part.as_str(),
                    OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    attrs.clone(),
                )
                .await
            {
                Ok(file) => return Ok((part, file)),
                // SFTP v3 has no "already exists" status, so look for the entry.
                Err(e) if self.sftp.symlink_metadata(part.as_str()).await.is_ok() => {
                    last = Some(self.err("create", &part, e));
                }
                Err(e) => {
                    let denied = matches!(
                        &e,
                        SftpError::Status(status)
                            if status.status_code == StatusCode::PermissionDenied
                    );
                    return Err((self.err("create", &part, e), denied));
                }
            }
        }
        Err((last.expect("at least one attempt"), false))
    }

    /// Writes `source` into the open `target` and closes it. Writing clears setuid and setgid on
    /// Unix, so a `mode` with them is set again before the close; a server that refuses leaves the
    /// file without them, which grants less.
    #[allow(clippy::too_many_arguments)]
    async fn write_file(
        &self,
        mut target: russh_sftp::client::fs::File,
        source: impl AsyncRead + Unpin,
        source_name: &str,
        path: &str,
        total: u64,
        mode: Option<u32>,
        progress: &(impl Fn(TransferProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<(), SshError> {
        let mut tracker = Tracker::started(total, progress);
        let failed = |e| match e {
            CopyError::Cancelled => SshError::cancelled(),
            CopyError::Read(e) => SshError::io_context(&format!("read {source_name}"), &e),
            CopyError::Write(e) => self.io_to_sftp("write", path, e),
        };
        let sent = write_chunks(&mut target, source, &mut tracker, progress, cancel)
            .await
            .map_err(failed)?;
        if let Some(mode) = mode
            && mode & 0o6000 != 0
        {
            unless_cancelled(cancel, target.flush())
                .await
                .map_err(failed)?;
            let _ = target.set_metadata(permissions(Some(mode))).await;
        }
        // `shutdown` waits for every pending write to be acknowledged and closes the handle.
        unless_cancelled(cancel, target.shutdown())
            .await
            .map_err(failed)?;
        tracker.bytes = sent;
        tracker.finish(progress);
        Ok(())
    }

    fn io_to_sftp(&self, op: &str, path: &str, e: std::io::Error) -> SshError {
        if self.session.is_closed() {
            return self.session.close_error();
        }
        SshError::new(SshErrorKind::Sftp, format!("{op} {path}: {e}"))
    }

    pub async fn close(&self) {
        self.transfers.close();
        let _ = self.sftp.close().await;
    }
}

#[derive(Debug)]
enum CopyError {
    Cancelled,
    Read(std::io::Error),
    Write(std::io::Error),
}

/// `wait` is for the server to acknowledge the writes in flight, up to the whole window: on a slow
/// link that is most of a small upload, so a cancel ends it like the copy before it.
async fn unless_cancelled(
    cancel: &CancellationToken,
    wait: impl Future<Output = std::io::Result<()>>,
) -> Result<(), CopyError> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(CopyError::Cancelled),
        done = wait => done.map_err(CopyError::Write),
    }
}

/// Streams `source` into `target` in full `SFTP_WRITE_PACKET_LEN` writes. `write_all` on a
/// 256 KiB read leaves a ~232-byte tail after eight 32 KiB packets because the packet header comes
/// out of `SFTP_WRITE_PACKET_LEN`; refilling before the unread tail drops below one packet keeps
/// every pipeline slot full until EOF. Returns the bytes written, which the server has all
/// acknowledged only once `target` is flushed.
async fn write_chunks(
    target: &mut russh_sftp::client::fs::File,
    mut source: impl AsyncRead + Unpin,
    tracker: &mut Tracker,
    progress: &(impl Fn(TransferProgress) + Send + Sync),
    cancel: &CancellationToken,
) -> Result<u64, CopyError> {
    let mut buf = vec![0u8; CHUNK];
    let mut pos = 0;
    let mut filled = 0;
    let mut eof = false;
    let mut sent = 0u64;
    loop {
        while !eof && filled - pos < SFTP_WRITE_PACKET_LEN as usize {
            if pos > 0 {
                buf.copy_within(pos..filled, 0);
                filled -= pos;
                pos = 0;
            }
            let n = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CopyError::Cancelled),
                read = source.read(&mut buf[filled..]) => read.map_err(CopyError::Read)?,
            };
            if n == 0 {
                eof = true;
            } else {
                filled += n;
            }
        }
        if pos == filled {
            return Ok(sent);
        }
        let written = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(CopyError::Cancelled),
            written = target.write(&buf[pos..filled]) => written.map_err(CopyError::Write)?,
        };
        if written == 0 {
            return Err(CopyError::Write(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole buffer",
            )));
        }
        pos += written;
        sent += written as u64;
        // With the window full, `write` returns only once the oldest write is acknowledged.
        let acknowledged = sent.saturating_sub(WRITE_WINDOW);
        tracker.advance(acknowledged.saturating_sub(tracker.bytes()), progress);
    }
}

/// Moves the finished `.part` file over `remote`: in one step on a server that can, as OpenSSH's
/// does, and otherwise by moving the old file away first.
async fn replace_on(
    sftp: &SftpSession,
    part: &str,
    remote: &str,
    map_err: impl Fn(&str, &str, SftpError) -> SshError,
) -> Result<(), SshError> {
    let result = match sftp.posix_rename(part, remote).await {
        Ok(true) => return Ok(()),
        Ok(false) | Err(SftpError::Status(_)) => {
            replace_in_steps(sftp, part, remote, &map_err).await
        }
        // No answer came. If the connection is going, the old file would be moved away and never
        // come back.
        Err(e) => Err(map_err("finalize upload", remote, e)),
    };
    if result.is_err() {
        let _ = sftp.remove_file(part).await;
    }
    result
}

/// Keeps the old file until the new one is in place (SFTP v3 rename does not overwrite).
async fn replace_in_steps(
    sftp: &SftpSession,
    part: &str,
    remote: &str,
    map_err: impl Fn(&str, &str, SftpError) -> SshError,
) -> Result<(), SshError> {
    if sftp.rename(part, remote).await.is_ok() {
        return Ok(());
    }
    // The entry itself, as a rename replaces a symlink rather than what it points to.
    match sftp.symlink_metadata(remote).await {
        Ok(meta) if meta.permissions.unwrap_or(0) & S_IFMT == S_IFDIR => {
            return Err(SshError::new(
                SshErrorKind::Sftp,
                format!("upload {remote}: is a directory"),
            ));
        }
        Ok(_) => {}
        Err(_) => {
            return sftp
                .rename(part, remote)
                .await
                .map_err(|e| map_err("finalize upload", remote, e));
        }
    }
    // A unique name, so a backup left by a concurrent upload never blocks this one.
    let backup = format!("{remote}.{}.hatoba-old", part_token());
    sftp.rename(remote, backup.as_str())
        .await
        .map_err(|e| map_err("replace", remote, e))?;
    match sftp.rename(part, remote).await {
        Ok(()) => {
            let _ = sftp.remove_file(backup.as_str()).await;
            Ok(())
        }
        Err(e) => {
            // Put the old file back. If another upload has already replaced it, the backup is stale
            // and is removed.
            if sftp.rename(backup.as_str(), remote).await.is_err()
                && sftp.try_exists(remote).await.unwrap_or(false)
            {
                let _ = sftp.remove_file(backup.as_str()).await;
            }
            Err(map_err("finalize upload", remote, e))
        }
    }
}

async fn remove_recursive_on(
    sftp: &SftpSession,
    path: &str,
    is_closed: impl Fn() -> bool,
    map_err: impl Fn(&str, &str, SftpError) -> SshError,
) -> Result<(), SshError> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(SshError::new(
            SshErrorKind::Sftp,
            "refusing to delete the root directory",
        ));
    }
    let top = sftp
        .symlink_metadata(trimmed)
        .await
        .map_err(|e| map_err("stat", trimmed, e))?;
    if top.permissions.unwrap_or(0) & S_IFMT != S_IFDIR {
        return sftp
            .remove_file(trimmed)
            .await
            .map_err(|e| map_err("delete", trimmed, e));
    }

    // Group directories by depth: siblings at the same depth have no parent-child dependency, so
    // each level can be listed top-down and removed bottom-up concurrently once all files are gone.
    let mut levels = Vec::new();
    let mut current = vec![trimmed.to_owned()];
    let mut files = Vec::new();
    while !current.is_empty() {
        let (next_dirs, level_files) =
            list_level(sftp, &current, &is_closed, |dir, e| map_err("list", dir, e)).await?;
        files.extend(level_files);
        levels.push(current);
        current = next_dirs;
    }

    let map_err = &map_err;
    remove_paths(&files, DELETE_CONCURRENCY, |child| async move {
        sftp.remove_file(child)
            .await
            .map_err(|e| map_err("delete", child, e))
    })
    .await?;

    for level in levels.into_iter().rev() {
        remove_paths(&level, DELETE_CONCURRENCY, |dir| async move {
            sftp.remove_dir(dir)
                .await
                .map_err(|e| map_err("delete directory", dir, e))
        })
        .await?;
    }
    Ok(())
}

async fn list_level<'a, E>(
    sftp: &'a SftpSession,
    dirs: &'a [String],
    is_closed: &impl Fn() -> bool,
    map_err: impl Fn(&str, SftpError) -> E,
) -> Result<(Vec<String>, Vec<String>), E> {
    let mut pending = FuturesUnordered::new();
    let mut iter = dirs.iter();
    let mut next_dirs = Vec::new();
    let mut files = Vec::new();
    let mut first_err: Option<E> = None;
    let start = |dir: &'a str| async move { (dir, sftp.read_dir(dir).await) };

    for dir in iter.by_ref().take(DELETE_LIST_CONCURRENCY) {
        pending.push(start(dir.as_str()));
    }

    while let Some((dir, result)) = pending.next().await {
        match result {
            Ok(listing) if first_err.is_none() => {
                for entry in listing {
                    let child = entry.path();
                    if entry.metadata().permissions.unwrap_or(0) & S_IFMT == S_IFDIR {
                        next_dirs.push(child);
                    } else {
                        files.push(child);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(map_err(dir, e));
                }
                if is_closed() {
                    return Err(first_err.expect("set above"));
                }
            }
        }
        // On error, stop opening new directories while letting already-started `read_dir` calls
        // finish so russh-sftp closes their server handles.
        if first_err.is_none()
            && let Some(dir) = iter.next()
        {
            pending.push(start(dir.as_str()));
        }
    }

    if let Some(err) = first_err {
        return Err(err);
    }
    Ok((next_dirs, files))
}

async fn remove_paths<'a, Fut, F, E>(
    paths: &'a [String],
    concurrency: usize,
    op: F,
) -> Result<(), E>
where
    F: Fn(&'a str) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let mut pending = FuturesUnordered::new();
    let mut iter = paths.iter();
    for path in iter.by_ref().take(concurrency) {
        pending.push(op(path.as_str()));
    }
    // A request already sent still takes effect on the server, so the first error is returned only
    // once the others are answered: nothing is deleted behind the error the caller shows.
    let mut failed = None;
    while let Some(result) = pending.next().await {
        match result {
            Ok(()) if failed.is_none() => {
                if let Some(path) = iter.next() {
                    pending.push(op(path.as_str()));
                }
            }
            Ok(()) => {}
            Err(e) => {
                failed.get_or_insert(e);
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

fn remote_stat(meta: russh_sftp::protocol::FileAttributes) -> RemoteStat {
    RemoteStat {
        size: meta.size.unwrap_or(0),
        mtime: meta.mtime,
        mode: meta.permissions,
        uid: meta.uid,
        gid: meta.gid,
    }
}

fn check_downloadable(remote: &str, stat: RemoteStat) -> Result<(), SshError> {
    if stat.is_dir() {
        return Err(SshError::new(
            SshErrorKind::Sftp,
            format!("download {remote}: is a directory"),
        ));
    }
    if stat.is_special() {
        return Err(SshError::new(
            SshErrorKind::Sftp,
            format!("download {remote}: not a regular file"),
        ));
    }
    Ok(())
}

async fn list_on(
    sftp: &Arc<SftpSession>,
    path: &str,
    map_err: impl Fn(&str, &str, SftpError) -> SshError,
) -> Result<Vec<FileEntry>, SshError> {
    let dir = sftp
        .read_dir(path)
        .await
        .map_err(|e| map_err("list", path, e))?;

    let mut entries: Vec<FileEntry> = dir
        .map(|entry| {
            let name = entry.file_name();
            let meta = entry.metadata();
            let mode = meta.permissions.unwrap_or(0);
            let kind = mode & S_IFMT;
            FileEntry {
                path: join_remote(path, &name),
                name,
                is_dir: kind == S_IFDIR,
                is_symlink: kind == S_IFLNK,
                size: meta.size.unwrap_or(0),
                modified: meta.mtime.map(|t| i64::from(t) * 1000),
                permissions: permissions_string(mode),
                mode,
            }
        })
        .collect();

    let links: Vec<(usize, String)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.is_symlink)
        .map(|(i, e)| (i, e.path.clone()))
        .collect();
    let mut stats = futures::stream::iter(links.into_iter().map(|(i, target)| {
        let sftp = Arc::clone(sftp);
        async move { (i, sftp.metadata(target).await) }
    }))
    .buffer_unordered(STAT_CONCURRENCY);
    while let Some((i, stat)) = stats.next().await {
        if let Ok(meta) = stat {
            entries[i].is_dir = meta.permissions.unwrap_or(0) & S_IFMT == S_IFDIR;
            if !entries[i].is_dir {
                entries[i].size = meta.size.unwrap_or(entries[i].size);
            }
        }
    }

    let mut keyed: Vec<(String, FileEntry)> = entries
        .into_iter()
        .map(|e| (e.name.to_lowercase(), e))
        .collect();
    keyed.sort_by(|(a_low, a), (b_low, b)| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a_low.cmp(b_low))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(keyed.into_iter().map(|(_, e)| e).collect())
}

async fn list_with_stat_on(
    sftp: &Arc<SftpSession>,
    path: &str,
    map_err: impl Fn(&str, &str, SftpError) -> SshError,
) -> Result<(Option<RemoteStat>, Vec<FileEntry>), SshError> {
    let stat_fut = sftp.metadata(path);
    let list_fut = list_on(sftp, path, map_err);
    tokio::pin!(stat_fut);
    tokio::pin!(list_fut);

    let mut stat_done: Option<Option<RemoteStat>> = None;
    let mut list_done: Option<Vec<FileEntry>> = None;

    std::future::poll_fn(|cx| {
        // Poll `stat` first so `SSH_FXP_STAT` enters russh-sftp's FIFO send queue strictly before
        // `SSH_FXP_OPENDIR`, keeping both in the first round trip while guaranteeing the server
        // runs `stat` before `opendir`.
        if stat_done.is_none()
            && let Poll::Ready(res) = stat_fut.as_mut().poll(cx)
        {
            stat_done = Some(res.ok().map(remote_stat));
        }
        if list_done.is_none()
            && let Poll::Ready(res) = list_fut.as_mut().poll(cx)
        {
            match res {
                Ok(entries) => list_done = Some(entries),
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
        if stat_done.is_some() && list_done.is_some() {
            Poll::Ready(Ok((
                stat_done.take().expect("checked"),
                list_done.take().expect("checked"),
            )))
        } else {
            Poll::Pending
        }
    })
    .await
}

pub(crate) struct Tracker {
    started: Instant,
    total: u64,
    bytes: u64,
    last_report: Instant,
    last_bytes: u64,
    rate: f64,
}

impl Tracker {
    pub(crate) fn new(total: u64) -> Self {
        let now = Instant::now();
        Self {
            started: now,
            total,
            bytes: 0,
            last_report: now,
            last_bytes: 0,
            rate: 0.0,
        }
    }

    /// Reports the total at once, which also tells that the transfer has begun.
    fn started(total: u64, progress: &impl Fn(TransferProgress)) -> Self {
        progress(TransferProgress {
            bytes: 0,
            total,
            bytes_per_sec: 0,
        });
        Self::new(total)
    }

    pub(crate) fn advance(&mut self, n: u64, progress: &impl Fn(TransferProgress)) {
        self.bytes += n;
        let dt = self.last_report.elapsed();
        if dt < PROGRESS_INTERVAL {
            return;
        }
        let instant = (self.bytes - self.last_bytes) as f64 / dt.as_secs_f64();
        self.rate = if self.rate == 0.0 {
            instant
        } else {
            0.3 * instant + 0.7 * self.rate
        };
        self.last_report = Instant::now();
        self.last_bytes = self.bytes;
        progress(TransferProgress {
            bytes: self.bytes,
            total: self.total.max(self.bytes),
            bytes_per_sec: self.rate as u64,
        });
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn finish(&mut self, progress: &impl Fn(TransferProgress)) {
        let secs = self.started.elapsed().as_secs_f64().max(0.001);
        progress(TransferProgress {
            bytes: self.bytes,
            total: self.total.max(self.bytes),
            bytes_per_sec: (self.bytes as f64 / secs) as u64,
        });
    }
}

/// A `private` one is one only this user can open, from the start.
pub(crate) async fn create_local_part(
    local: &Path,
    private: bool,
) -> Result<(PathBuf, tokio::fs::File), SshError> {
    let mut options = tokio::fs::OpenOptions::new();
    // `create_new` (O_EXCL) fails on any existing entry, including a symlink.
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut last = None;
    for _ in 0..PART_ATTEMPTS {
        let part = part_path(local, &part_token());
        match options.open(&part).await {
            Ok(file) => return Ok((part, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some((part, e)),
            Err(e) => {
                return Err(SshError::io_context(
                    &format!("create {}", part.display()),
                    &e,
                ));
            }
        }
    }
    let (part, e) = last.expect("at least one attempt");
    Err(SshError::io_context(
        &format!("create {}", part.display()),
        &e,
    ))
}

fn part_path(local: &Path, token: &str) -> PathBuf {
    let mut name = local.as_os_str().to_owned();
    name.push(format!(".{token}.part"));
    PathBuf::from(name)
}

fn permissions(bits: Option<u32>) -> russh_sftp::protocol::FileAttributes {
    russh_sftp::protocol::FileAttributes {
        permissions: bits,
        ..Default::default()
    }
}

/// A short token that differs between transfers, so that transfers to the same
/// destination use different temporary files. Exclusive creation, not this
/// token, is what keeps existing files safe.
fn part_token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x =
        nanos ^ (u64::from(std::process::id()) << 32) ^ count.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    format!("{:08x}", x as u32)
}

fn join_remote(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn permissions_string(mode: u32) -> String {
    let kind = match mode & S_IFMT {
        S_IFDIR => 'd',
        S_IFLNK => 'l',
        S_IFREG => '-',
        0o020_000 => 'c',
        0o060_000 => 'b',
        0o010_000 => 'p',
        0o140_000 => 's',
        _ => '?',
    };
    let bit = |mask: u32, ch: char| if mode & mask != 0 { ch } else { '-' };
    let exec =
        |x: u32, special: u32, lower: char, upper: char| match (mode & x != 0, mode & special != 0)
        {
            (true, true) => lower,
            (false, true) => upper,
            (true, false) => 'x',
            (false, false) => '-',
        };
    let mut s = String::with_capacity(10);
    s.push(kind);
    s.push(bit(0o400, 'r'));
    s.push(bit(0o200, 'w'));
    s.push(exec(0o100, 0o4000, 's', 'S'));
    s.push(bit(0o040, 'r'));
    s.push(bit(0o020, 'w'));
    s.push(exec(0o010, 0o2000, 's', 'S'));
    s.push(bit(0o004, 'r'));
    s.push(bit(0o002, 'w'));
    s.push(exec(0o001, 0o1000, 't', 'T'));
    s
}

#[cfg(test)]
mod tests {
    use russh_sftp::protocol::SftpHandle;

    use super::*;

    #[test]
    fn permission_strings() {
        assert_eq!(permissions_string(0o040_755), "drwxr-xr-x");
        assert_eq!(permissions_string(0o100_644), "-rw-r--r--");
        assert_eq!(permissions_string(0o120_777), "lrwxrwxrwx");
        assert_eq!(permissions_string(0o104_755), "-rwsr-xr-x");
        assert_eq!(permissions_string(0o041_777), "drwxrwxrwt");
        assert_eq!(permissions_string(0o102_745), "-rwxr-Sr-x");
        assert_eq!(permissions_string(0), "?---------");
    }

    #[test]
    fn remote_paths_join_with_single_slash() {
        assert_eq!(join_remote("/", "a"), "/a");
        assert_eq!(join_remote("/home/u", "a"), "/home/u/a");
        assert_eq!(join_remote("/home/u/", "a"), "/home/u/a");
        assert_eq!(join_remote("", "a"), "a");
    }

    #[test]
    fn part_file_name_appends_suffix() {
        assert_eq!(
            part_path(Path::new("/tmp/file.txt"), "0123abcd"),
            PathBuf::from("/tmp/file.txt.0123abcd.part")
        );
    }

    #[test]
    fn part_tokens_differ() {
        let tokens: std::collections::HashSet<_> = (0..1000).map(|_| part_token()).collect();
        assert_eq!(tokens.len(), 1000);
        assert!(tokens.iter().all(|t| t.len() == 8));
    }

    #[tokio::test]
    async fn local_part_never_reuses_an_existing_path() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("report.txt");
        let (a, _fa) = create_local_part(&local, false).await.unwrap();
        let (b, _fb) = create_local_part(&local, false).await.unwrap();
        assert_ne!(a, b);
        assert!(a.exists() && b.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_private_local_part_is_created_for_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (part, _file) = create_local_part(&dir.path().join("key"), true)
            .await
            .unwrap();
        let mode = std::fs::metadata(&part).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn sftp_config_keeps_64_writes_of_32_kib_in_flight() {
        let cfg = sftp_config();
        assert_eq!(cfg.max_concurrent_writes, 64);
        assert_eq!(cfg.max_write_packet_len, 32 * 1024);
        assert_eq!(cfg.max_concurrent_reads, 16);
        assert_eq!(cfg.request_timeout_secs, 30);
        // 16 reads of 256 KiB, against 16 x 32 KiB in 30 s before.
        assert_eq!(transfer_timeout_secs(&cfg), 240);
    }

    struct WriteRecorder {
        received: Arc<std::sync::Mutex<Vec<u8>>>,
        packet_sizes: Arc<std::sync::Mutex<Vec<usize>>>,
        writes_seen: Arc<std::sync::atomic::AtomicUsize>,
        release_replies: tokio::sync::watch::Sender<bool>,
        release_at: usize,
    }

    impl russh_sftp::server::Handler for WriteRecorder {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn open(
            &mut self,
            id: u32,
            _filename: String,
            _pflags: OpenFlags,
            _attrs: russh_sftp::protocol::FileAttributes,
        ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
            Ok(russh_sftp::protocol::Handle {
                id,
                handle: "h001".into(),
            })
        }

        async fn write(
            &mut self,
            id: u32,
            _handle: SftpHandle,
            offset: u64,
            data: Vec<u8>,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            let seen = self.writes_seen.fetch_add(1, Ordering::AcqRel) + 1;
            if seen >= self.release_at {
                let _ = self.release_replies.send(true);
            }
            self.packet_sizes.lock().unwrap().push(data.len());
            let mut buf = self.received.lock().unwrap();
            let end = offset as usize + data.len();
            if buf.len() < end {
                buf.resize(end, 0);
            }
            buf[offset as usize..end].copy_from_slice(&data);
            Ok(ok_status(id))
        }

        async fn close(
            &mut self,
            id: u32,
            _handle: SftpHandle,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            Ok(ok_status(id))
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum MockNode {
        File,
        Dir,
        Symlink,
    }

    impl MockNode {
        fn mode(self) -> u32 {
            match self {
                Self::File => S_IFREG | 0o644,
                Self::Dir => S_IFDIR | 0o755,
                Self::Symlink => S_IFLNK | 0o777,
            }
        }
    }

    #[derive(Default)]
    struct MockFsState {
        nodes: std::collections::BTreeMap<String, MockNode>,
        deny_list: std::collections::HashSet<String>,
        deny_remove: std::collections::HashSet<String>,
        deny_rmdir: std::collections::HashSet<String>,
        open_handles: usize,
        peak_open_handles: usize,
        list_calls: usize,
        remove_calls: usize,
        rmdir_calls: usize,
    }

    impl MockFsState {
        fn add_dir(&mut self, path: &str) {
            self.nodes.insert(path.to_owned(), MockNode::Dir);
        }

        fn add_file(&mut self, path: &str) {
            self.nodes.insert(path.to_owned(), MockNode::File);
        }

        fn add_symlink(&mut self, path: &str) {
            self.nodes.insert(path.to_owned(), MockNode::Symlink);
        }

        fn children_of(&self, dir: &str) -> Vec<(String, MockNode)> {
            let prefix = if dir == "/" {
                "/".to_owned()
            } else {
                format!("{dir}/")
            };
            self.nodes
                .iter()
                .filter_map(|(p, &node)| {
                    let rest = p.strip_prefix(&prefix)?;
                    if rest.is_empty() || rest.contains('/') {
                        return None;
                    }
                    Some((rest.to_owned(), node))
                })
                .collect()
        }
    }

    struct MockFsServer {
        state: Arc<std::sync::Mutex<MockFsState>>,
        handles: std::collections::HashMap<SftpHandle, Option<Vec<(String, MockNode)>>>,
        next_handle: u64,
        remove_gate: Option<(
            Arc<std::sync::atomic::AtomicUsize>,
            tokio::sync::watch::Sender<bool>,
            usize,
        )>,
        rmdir_gate: Option<(
            Arc<std::sync::atomic::AtomicUsize>,
            tokio::sync::watch::Sender<bool>,
            usize,
        )>,
    }

    impl MockFsServer {
        fn new(state: Arc<std::sync::Mutex<MockFsState>>) -> Self {
            Self {
                state,
                handles: std::collections::HashMap::new(),
                next_handle: 1,
                remove_gate: None,
                rmdir_gate: None,
            }
        }
    }

    fn attrs_for(mode: u32) -> russh_sftp::protocol::FileAttributes {
        russh_sftp::protocol::FileAttributes {
            permissions: Some(mode),
            ..Default::default()
        }
    }

    fn ok_status(id: u32) -> russh_sftp::protocol::Status {
        russh_sftp::protocol::Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        }
    }

    impl russh_sftp::server::Handler for MockFsServer {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn lstat(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
            let st = self.state.lock().unwrap();
            let node = st.nodes.get(&path).copied().ok_or(StatusCode::NoSuchFile)?;
            Ok(russh_sftp::protocol::Attrs {
                id,
                attrs: attrs_for(node.mode()),
            })
        }

        async fn opendir(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
            let mut st = self.state.lock().unwrap();
            st.list_calls += 1;
            if st.deny_list.contains(&path) {
                return Err(StatusCode::PermissionDenied);
            }
            match st.nodes.get(&path).copied() {
                Some(MockNode::Dir) => {}
                Some(_) => return Err(StatusCode::Failure),
                None => return Err(StatusCode::NoSuchFile),
            }
            let children = st.children_of(&path);
            st.open_handles += 1;
            st.peak_open_handles = st.peak_open_handles.max(st.open_handles);
            let handle = SftpHandle::from(format!("d{}", self.next_handle));
            self.next_handle += 1;
            self.handles.insert(handle.clone(), Some(children));
            Ok(russh_sftp::protocol::Handle { id, handle })
        }

        async fn readdir(
            &mut self,
            id: u32,
            handle: SftpHandle,
        ) -> Result<russh_sftp::protocol::Name, Self::Error> {
            let slot = self.handles.get_mut(&handle).ok_or(StatusCode::Failure)?;
            let Some(children) = slot.take() else {
                return Err(StatusCode::Eof);
            };
            let mut files = vec![
                russh_sftp::protocol::File::new(".", attrs_for(MockNode::Dir.mode())),
                russh_sftp::protocol::File::new("..", attrs_for(MockNode::Dir.mode())),
            ];
            for (name, node) in children {
                files.push(russh_sftp::protocol::File::new(
                    name,
                    attrs_for(node.mode()),
                ));
            }
            Ok(russh_sftp::protocol::Name { id, files })
        }

        async fn close(
            &mut self,
            id: u32,
            handle: SftpHandle,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            if self.handles.remove(&handle).is_some() {
                let mut st = self.state.lock().unwrap();
                st.open_handles = st.open_handles.saturating_sub(1);
            }
            Ok(ok_status(id))
        }

        async fn remove(
            &mut self,
            id: u32,
            filename: String,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            if let Some((seen, tx, threshold)) = &self.remove_gate {
                let count = seen.fetch_add(1, Ordering::AcqRel) + 1;
                if count >= *threshold {
                    let _ = tx.send(true);
                }
            }
            let mut st = self.state.lock().unwrap();
            st.remove_calls += 1;
            if st.deny_remove.contains(&filename) {
                return Err(StatusCode::PermissionDenied);
            }
            match st.nodes.get(&filename).copied() {
                Some(MockNode::Dir) => return Err(StatusCode::Failure),
                None => return Err(StatusCode::NoSuchFile),
                Some(_) => {
                    st.nodes.remove(&filename);
                }
            }
            Ok(ok_status(id))
        }

        async fn rmdir(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            if let Some((seen, tx, threshold)) = &self.rmdir_gate {
                let count = seen.fetch_add(1, Ordering::AcqRel) + 1;
                if count >= *threshold {
                    let _ = tx.send(true);
                }
            }
            let mut st = self.state.lock().unwrap();
            st.rmdir_calls += 1;
            if st.deny_rmdir.contains(&path) {
                return Err(StatusCode::PermissionDenied);
            }
            match st.nodes.get(&path).copied() {
                Some(MockNode::Dir) => {}
                Some(_) => return Err(StatusCode::Failure),
                None => return Err(StatusCode::NoSuchFile),
            }
            if !st.children_of(&path).is_empty() {
                return Err(StatusCode::Failure);
            }
            st.nodes.remove(&path);
            Ok(ok_status(id))
        }
    }

    struct ListServer {
        ops: Arc<std::sync::Mutex<Vec<(&'static str, String)>>>,
        fail_stat: bool,
        fail_opendir: bool,
        mtime: u32,
        stat_seen: Arc<std::sync::atomic::AtomicBool>,
        release_replies: tokio::sync::watch::Sender<bool>,
        handles: std::collections::HashMap<SftpHandle, bool>,
    }

    impl russh_sftp::server::Handler for ListServer {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn stat(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
            self.ops.lock().unwrap().push(("stat", path.clone()));
            self.stat_seen.store(true, Ordering::Release);
            if path == "/dir" {
                if self.fail_stat {
                    return Err(StatusCode::PermissionDenied);
                }
                return Ok(russh_sftp::protocol::Attrs {
                    id,
                    attrs: russh_sftp::protocol::FileAttributes {
                        size: Some(4096),
                        mtime: Some(self.mtime),
                        permissions: Some(S_IFDIR | 0o755),
                        ..Default::default()
                    },
                });
            }
            if path == "/dir/link_to_dir" {
                return Ok(russh_sftp::protocol::Attrs {
                    id,
                    attrs: russh_sftp::protocol::FileAttributes {
                        size: Some(4096),
                        mtime: Some(1234),
                        permissions: Some(S_IFDIR | 0o755),
                        ..Default::default()
                    },
                });
            }
            Err(StatusCode::NoSuchFile)
        }

        async fn opendir(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
            self.ops.lock().unwrap().push(("opendir", path.clone()));
            let _ = self.release_replies.send(true);
            if self.fail_opendir || path != "/dir" {
                return Err(StatusCode::NoSuchFile);
            }
            self.handles.insert("d1".into(), false);
            Ok(russh_sftp::protocol::Handle {
                id,
                handle: "d1".into(),
            })
        }

        async fn readdir(
            &mut self,
            id: u32,
            handle: SftpHandle,
        ) -> Result<russh_sftp::protocol::Name, Self::Error> {
            let done = self.handles.get_mut(&handle).ok_or(StatusCode::Failure)?;
            if *done {
                return Err(StatusCode::Eof);
            }
            *done = true;
            Ok(russh_sftp::protocol::Name {
                id,
                files: vec![
                    russh_sftp::protocol::File::new(
                        "b.txt",
                        russh_sftp::protocol::FileAttributes {
                            size: Some(12),
                            mtime: Some(100),
                            permissions: Some(S_IFREG | 0o644),
                            ..Default::default()
                        },
                    ),
                    russh_sftp::protocol::File::new(
                        "link_to_dir",
                        russh_sftp::protocol::FileAttributes {
                            size: Some(5),
                            mtime: Some(100),
                            permissions: Some(S_IFLNK | 0o777),
                            ..Default::default()
                        },
                    ),
                ],
            })
        }

        async fn close(
            &mut self,
            id: u32,
            handle: SftpHandle,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            self.handles.remove(&handle);
            Ok(ok_status(id))
        }
    }

    fn test_err(closed: &AtomicBool, op: &str, path: &str, e: SftpError) -> SshError {
        if closed.load(Ordering::Relaxed) {
            return SshError::new(SshErrorKind::Disconnected, "connection closed");
        }
        let mut err = SshError::from(e);
        err.message = format!("{op} {path}: {}", err.message);
        err
    }

    /// Connects two duplex endpoints and holds server-to-client replies once `seen > 0` until
    /// `release_rx` becomes `true`, proving the client filled its in-flight window without
    /// waiting for an acknowledgement.
    fn gated_pipe(
        seen: Arc<std::sync::atomic::AtomicUsize>,
        mut release_rx: tokio::sync::watch::Receiver<bool>,
    ) -> (tokio::io::DuplexStream, tokio::io::DuplexStream) {
        let cap = 4 * 1024 * 1024;
        let (client, client_peer) = tokio::io::duplex(cap);
        let (server, server_peer) = tokio::io::duplex(cap);
        let (mut c_rd, mut c_wr) = tokio::io::split(client_peer);
        let (mut s_rd, mut s_wr) = tokio::io::split(server_peer);
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut c_rd, &mut s_wr).await;
            let _ = s_wr.shutdown().await;
        });
        tokio::spawn(async move {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match s_rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if seen.load(Ordering::Acquire) > 0 && !*release_rx.borrow() {
                            let _ = release_rx.wait_for(|&open| open).await;
                        }
                        if c_wr.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = c_wr.shutdown().await;
        });
        (client, server)
    }

    fn stat_gated_pipe(
        stat_seen: Arc<AtomicBool>,
        mut release_rx: tokio::sync::watch::Receiver<bool>,
    ) -> (tokio::io::DuplexStream, tokio::io::DuplexStream) {
        let (client, client_peer) = tokio::io::duplex(256 * 1024);
        let (server, server_peer) = tokio::io::duplex(256 * 1024);
        let (mut c_rd, mut c_wr) = tokio::io::split(client_peer);
        let (mut s_rd, mut s_wr) = tokio::io::split(server_peer);
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut c_rd, &mut s_wr).await;
            let _ = s_wr.shutdown().await;
        });
        tokio::spawn(async move {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match s_rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if stat_seen.load(Ordering::Acquire) && !*release_rx.borrow() {
                            let _ = release_rx.wait_for(|&open| open).await;
                        }
                        if c_wr.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = c_wr.shutdown().await;
        });
        (client, server)
    }

    #[tokio::test]
    async fn uploads_pipeline_64_writes_of_32_kib_without_limits_extension() {
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let packet_sizes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let writes_seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (client_stream, server_stream) = gated_pipe(Arc::clone(&writes_seen), release_rx);

        russh_sftp::server::run_with_config(
            server_stream,
            WriteRecorder {
                received: Arc::clone(&received),
                packet_sizes: Arc::clone(&packet_sizes),
                writes_seen: Arc::clone(&writes_seen),
                release_replies: release_tx,
                release_at: 64,
            },
            // Strict 32 KiB limit with no `limits@openssh.com` extension.
            russh_sftp::server::Config {
                max_client_packet_len: 32 * 1024,
            },
        )
        .await;

        let sftp = SftpSession::new_with_config(client_stream, sftp_config())
            .await
            .unwrap();
        let payload: Vec<u8> = (0..(4 * 1024 * 1024 + 123))
            .map(|i| ((i * 31 + 7) & 0xff) as u8)
            .collect();
        let mut target = sftp
            .open_with_flags("upload.bin", OpenFlags::CREATE | OpenFlags::WRITE)
            .await
            .unwrap();
        let mut tracker = Tracker::new(payload.len() as u64);
        tokio::time::timeout(Duration::from_secs(5), async {
            write_chunks(
                &mut target,
                std::io::Cursor::new(payload.clone()),
                &mut tracker,
                &|_| {},
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            target.shutdown().await.unwrap();
        })
        .await
        .expect("upload should reach 64 in-flight writes without waiting for an ack");

        assert_eq!(*received.lock().unwrap(), payload);

        let sizes = packet_sizes.lock().unwrap().clone();
        assert!(!sizes.is_empty());
        // Handle "h001" is 4 bytes + 25 bytes framing overhead = 29 bytes out of 32 KiB.
        let full_payload = 32 * 1024 - 29;
        assert!(
            sizes[..sizes.len() - 1].iter().all(|&s| s == full_payload),
            "every packet before the final tail should be full-sized ({full_payload}), got {sizes:?}"
        );
        assert!(*sizes.last().unwrap() <= full_payload);

        // Empty and sub-packet uploads also complete cleanly.
        for small in [Vec::new(), b"short payload".to_vec()] {
            received.lock().unwrap().clear();
            let mut target = sftp
                .open_with_flags("small.bin", OpenFlags::CREATE | OpenFlags::WRITE)
                .await
                .unwrap();
            let mut tracker = Tracker::new(small.len() as u64);
            write_chunks(
                &mut target,
                std::io::Cursor::new(small.clone()),
                &mut tracker,
                &|_| {},
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            target.shutdown().await.unwrap();
            assert_eq!(*received.lock().unwrap(), small);
        }
    }

    #[tokio::test]
    async fn write_chunks_stops_when_cancelled() {
        let (client_stream, server_stream) = tokio::io::duplex(256 * 1024);
        let (release_tx, _) = tokio::sync::watch::channel(true);
        russh_sftp::server::run(
            server_stream,
            WriteRecorder {
                received: Arc::new(std::sync::Mutex::new(Vec::new())),
                packet_sizes: Arc::new(std::sync::Mutex::new(Vec::new())),
                writes_seen: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                release_replies: release_tx,
                release_at: 0,
            },
        )
        .await;
        let sftp = SftpSession::new_with_config(client_stream, sftp_config())
            .await
            .unwrap();
        let mut target = sftp
            .open_with_flags("cancel.bin", OpenFlags::CREATE | OpenFlags::WRITE)
            .await
            .unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let mut tracker = Tracker::new(1024);
        let result = write_chunks(
            &mut target,
            std::io::Cursor::new(vec![1u8; 1024]),
            &mut tracker,
            &|_| {},
            &cancel,
        )
        .await;
        assert!(matches!(result, Err(CopyError::Cancelled)));
    }

    #[tokio::test]
    async fn remove_recursive_deletes_nested_trees_and_never_follows_symlinks() {
        let state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = state.lock().unwrap();
            fs.add_dir("/outside");
            fs.add_file("/outside/keep.txt");
            fs.add_dir("/tree");
            fs.add_dir("/tree/a");
            fs.add_dir("/tree/a/b");
            fs.add_dir("/tree/a/b/c");
            fs.add_file("/tree/a/b/c/deep.txt");
            fs.add_file("/tree/a/b/f.txt");
            fs.add_file("/tree/a/g.txt");
            fs.add_symlink("/tree/a/link_to_outside");
            fs.add_file("/tree/top.txt");
            fs.add_symlink("/tree/file_link");
            fs.add_dir("/tree/empty");
            fs.add_file("/single");
            fs.add_symlink("/top_link");
            fs.add_dir("/slash");
            fs.add_dir("/slash/inner");
        }

        let (client_stream, server_stream) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(server_stream, MockFsServer::new(Arc::clone(&state))).await;
        let sftp = SftpSession::new(client_stream).await.unwrap();
        let closed = AtomicBool::new(false);

        remove_recursive_on(
            &sftp,
            "/tree",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap();
        {
            let fs = state.lock().unwrap();
            assert!(
                !fs.nodes
                    .keys()
                    .any(|k| k == "/tree" || k.starts_with("/tree/"))
            );
            assert!(fs.nodes.contains_key("/outside/keep.txt"));
            assert_eq!(fs.open_handles, 0);
        }

        // Single file, top-level symlink, and trailing slash directory.
        remove_recursive_on(
            &sftp,
            "/single",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap();
        remove_recursive_on(
            &sftp,
            "/top_link",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap();
        remove_recursive_on(
            &sftp,
            "/slash/",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap();
        {
            let fs = state.lock().unwrap();
            assert!(!fs.nodes.contains_key("/single"));
            assert!(!fs.nodes.contains_key("/top_link"));
            assert!(!fs.nodes.contains_key("/slash"));
            assert!(fs.nodes.contains_key("/outside/keep.txt"));
        }

        // Root refusal and missing path.
        for bad in ["/", "", "/gone"] {
            let err =
                remove_recursive_on(&sftp, bad, || false, |op, p, e| test_err(&closed, op, p, e))
                    .await
                    .unwrap_err();
            assert_eq!(err.kind, SshErrorKind::Sftp, "{bad}: {err}");
        }
    }

    #[tokio::test]
    async fn remove_recursive_pipelines_file_and_sibling_dir_deletes() {
        // 1) File deletion pipelines DELETE_CONCURRENCY requests before any reply returns.
        let file_state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = file_state.lock().unwrap();
            fs.add_dir("/many_files");
            for i in 0..80 {
                fs.add_file(&format!("/many_files/f{i:03}"));
            }
        }
        let removes_seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, rx) = tokio::sync::watch::channel(false);
        let (c, s) = gated_pipe(Arc::clone(&removes_seen), rx);
        let mut server = MockFsServer::new(Arc::clone(&file_state));
        server.remove_gate = Some((Arc::clone(&removes_seen), tx, DELETE_CONCURRENCY));
        russh_sftp::server::run(s, server).await;
        let sftp = SftpSession::new(c).await.unwrap();
        let closed = AtomicBool::new(false);
        tokio::time::timeout(
            Duration::from_secs(5),
            remove_recursive_on(
                &sftp,
                "/many_files",
                || false,
                |op, p, e| test_err(&closed, op, p, e),
            ),
        )
        .await
        .expect("file deletions should fill DELETE_CONCURRENCY without waiting for an ack")
        .unwrap();
        assert!(file_state.lock().unwrap().nodes.is_empty());

        // 2) Sibling directory deletion pipelines DELETE_CONCURRENCY rmdirs and keeps parents last.
        let dir_state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = dir_state.lock().unwrap();
            fs.add_dir("/many_dirs");
            for i in 0..60 {
                fs.add_dir(&format!("/many_dirs/d{i:03}"));
                fs.add_dir(&format!("/many_dirs/d{i:03}/leaf"));
            }
        }
        let rmdirs_seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, rx) = tokio::sync::watch::channel(false);
        let (c, s) = gated_pipe(Arc::clone(&rmdirs_seen), rx);
        let mut server = MockFsServer::new(Arc::clone(&dir_state));
        server.rmdir_gate = Some((Arc::clone(&rmdirs_seen), tx, DELETE_CONCURRENCY));
        russh_sftp::server::run(s, server).await;
        let sftp = SftpSession::new(c).await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            remove_recursive_on(
                &sftp,
                "/many_dirs",
                || false,
                |op, p, e| test_err(&closed, op, p, e),
            ),
        )
        .await
        .expect("sibling rmdirs should fill DELETE_CONCURRENCY without waiting for an ack")
        .unwrap();
        let fs = dir_state.lock().unwrap();
        assert!(fs.nodes.is_empty());
        assert!(fs.peak_open_handles <= DELETE_LIST_CONCURRENCY);
        assert_eq!(fs.open_handles, 0);
    }

    #[tokio::test]
    async fn remove_recursive_bounds_list_handles_and_propagates_errors() {
        // 1) Listing error drains already-started directory listings and deletes nothing.
        let state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = state.lock().unwrap();
            fs.add_dir("/root");
            for i in 0..40 {
                let d = format!("/root/d{i:02}");
                fs.add_dir(&d);
                fs.add_file(&format!("{d}/file.txt"));
            }
            fs.deny_list.insert("/root/d05".to_owned());
        }
        let (c, s) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(s, MockFsServer::new(Arc::clone(&state))).await;
        let sftp = SftpSession::new(c).await.unwrap();
        let closed = AtomicBool::new(false);
        let err = remove_recursive_on(
            &sftp,
            "/root",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Sftp, "{err}");
        assert!(err.message.contains("list /root/d05"), "{err}");
        {
            let fs = state.lock().unwrap();
            assert!(fs.peak_open_handles <= DELETE_LIST_CONCURRENCY);
            assert_eq!(fs.open_handles, 0, "all open directory handles closed");
            assert_eq!(fs.remove_calls, 0, "no files deleted on discovery failure");
        }

        // 2) File deletion error stops before removing parent directories.
        let state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = state.lock().unwrap();
            fs.add_dir("/f_err");
            fs.add_dir("/f_err/sub");
            for i in 0..50 {
                fs.add_file(&format!("/f_err/sub/f{i:02}"));
            }
            fs.deny_remove.insert("/f_err/sub/f03".to_owned());
        }
        let (c, s) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(s, MockFsServer::new(Arc::clone(&state))).await;
        let sftp = SftpSession::new(c).await.unwrap();
        let err = remove_recursive_on(
            &sftp,
            "/f_err",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Sftp, "{err}");
        assert!(err.message.contains("delete /f_err/sub/f03"), "{err}");
        {
            let fs = state.lock().unwrap();
            assert_eq!(fs.rmdir_calls, 0);
            assert!(fs.nodes.contains_key("/f_err/sub/f03"));
        }

        // 3) Directory removal error reports "delete directory <path>".
        let state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = state.lock().unwrap();
            fs.add_dir("/d_err");
            fs.add_dir("/d_err/locked");
            fs.deny_rmdir.insert("/d_err/locked".to_owned());
        }
        let (c, s) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(s, MockFsServer::new(Arc::clone(&state))).await;
        let sftp = SftpSession::new(c).await.unwrap();
        let err = remove_recursive_on(
            &sftp,
            "/d_err",
            || false,
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Sftp, "{err}");
        assert!(
            err.message.contains("delete directory /d_err/locked"),
            "{err}"
        );

        // 4) Closed session maps errors through the connection-closed path.
        closed.store(true, Ordering::Relaxed);
        let err = remove_recursive_on(
            &sftp,
            "/d_err",
            || closed.load(Ordering::Relaxed),
            |op, p, e| test_err(&closed, op, p, e),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Disconnected, "{err}");
    }

    #[tokio::test]
    async fn remove_recursive_cancels_cleanly_when_dropped() {
        let state = Arc::new(std::sync::Mutex::new(MockFsState::default()));
        {
            let mut fs = state.lock().unwrap();
            fs.add_dir("/cancel");
            for i in 0..100 {
                fs.add_file(&format!("/cancel/f{i:03}"));
            }
        }
        let removes_seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        // Keep replies gated separately from `reached_rx` so we can drop the future once the
        // first DELETE_CONCURRENCY requests have reached the server.
        let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
        let (reached_tx, mut reached_rx) = tokio::sync::watch::channel(false);
        let (c, s) = gated_pipe(Arc::clone(&removes_seen), gate_rx);
        let mut server = MockFsServer::new(Arc::clone(&state));
        server.remove_gate = Some((Arc::clone(&removes_seen), reached_tx, DELETE_CONCURRENCY));
        russh_sftp::server::run(s, server).await;
        let sftp = SftpSession::new(c).await.unwrap();
        let closed = AtomicBool::new(false);

        {
            let fut = remove_recursive_on(
                &sftp,
                "/cancel",
                || false,
                |op, p, e| test_err(&closed, op, p, e),
            );
            tokio::pin!(fut);
            tokio::time::timeout(Duration::from_secs(5), async {
                tokio::select! {
                    _ = &mut fut => panic!("should stay pending while replies are gated"),
                    res = reached_rx.wait_for(|&reached| reached) => {
                        res.unwrap();
                    }
                }
            })
            .await
            .expect("server should receive DELETE_CONCURRENCY remove requests");
        }
        let _ = gate_tx.send(true);

        // The SFTP session remains usable after cancellation, and no extra removes were sent.
        assert!(sftp.symlink_metadata("/cancel").await.is_ok());
        assert_eq!(
            removes_seen.load(Ordering::Acquire),
            DELETE_CONCURRENCY,
            "dropping the future must not issue requests past the bounded window"
        );
    }

    fn map_sftp_err(op: &str, path: &str, e: SftpError) -> SshError {
        let mut err = SshError::from(e);
        err.message = format!("{op} {path}: {}", err.message);
        err
    }

    #[tokio::test]
    async fn list_with_stat_sends_stat_before_opendir_in_one_round_trip() {
        let ops = Arc::new(std::sync::Mutex::new(Vec::new()));
        let stat_seen = Arc::new(AtomicBool::new(false));
        let (release_tx, release_rx) = tokio::sync::watch::channel(false);
        let (client, server) = stat_gated_pipe(Arc::clone(&stat_seen), release_rx);
        russh_sftp::server::run(
            server,
            ListServer {
                ops: Arc::clone(&ops),
                fail_stat: false,
                fail_opendir: false,
                mtime: 1_700_000_000,
                stat_seen: Arc::clone(&stat_seen),
                release_replies: release_tx,
                handles: std::collections::HashMap::new(),
            },
        )
        .await;
        let sftp = Arc::new(SftpSession::new(client).await.unwrap());

        // The gate holds the `stat` reply until `opendir` also arrives, proving both requests go
        // out together in the same round trip with `stat` strictly first.
        let (stat, entries) = tokio::time::timeout(
            Duration::from_secs(5),
            list_with_stat_on(&sftp, "/dir", map_sftp_err),
        )
        .await
        .expect("opendir should be pipelined without waiting for stat reply")
        .unwrap();

        let recorded = ops.lock().unwrap().clone();
        assert_eq!(recorded[0], ("stat", "/dir".to_owned()));
        assert_eq!(recorded[1], ("opendir", "/dir".to_owned()));

        let stat = stat.expect("folder stat");
        assert!(stat.is_dir());
        assert_eq!(stat.mtime, Some(1_700_000_000));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "link_to_dir");
        assert!(entries[0].is_dir && entries[0].is_symlink);
        assert_eq!(entries[1].name, "b.txt");
    }

    #[tokio::test]
    async fn list_with_stat_handles_stat_and_list_errors() {
        // Failed stat still returns the listing with `stat: None`.
        let (release_tx, _) = tokio::sync::watch::channel(true);
        let (client, server) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(
            server,
            ListServer {
                ops: Arc::new(std::sync::Mutex::new(Vec::new())),
                fail_stat: true,
                fail_opendir: false,
                mtime: 0,
                stat_seen: Arc::new(AtomicBool::new(false)),
                release_replies: release_tx,
                handles: std::collections::HashMap::new(),
            },
        )
        .await;
        let sftp = Arc::new(SftpSession::new(client).await.unwrap());
        let (stat, entries) = list_with_stat_on(&sftp, "/dir", map_sftp_err)
            .await
            .unwrap();
        assert_eq!(stat, None);
        assert_eq!(entries.len(), 2);

        // Failed listing returns the listing error.
        let (release_tx, _) = tokio::sync::watch::channel(true);
        let (client, server) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(
            server,
            ListServer {
                ops: Arc::new(std::sync::Mutex::new(Vec::new())),
                fail_stat: false,
                fail_opendir: true,
                mtime: 100,
                stat_seen: Arc::new(AtomicBool::new(false)),
                release_replies: release_tx,
                handles: std::collections::HashMap::new(),
            },
        )
        .await;
        let sftp = Arc::new(SftpSession::new(client).await.unwrap());
        let err = list_with_stat_on(&sftp, "/dir", map_sftp_err)
            .await
            .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Sftp);
        assert!(err.message.contains("list /dir"), "{err}");
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PosixRename {
        Missing,
        Works,
        Refused,
        /// Answered after the request has timed out.
        Late,
    }

    /// Renames as SFTP v3 does, never over an existing file.
    #[derive(Clone)]
    struct RenameServer {
        posix_rename: PosixRename,
        files: Arc<std::sync::Mutex<std::collections::BTreeMap<String, &'static str>>>,
        requests: Arc<std::sync::Mutex<Vec<&'static str>>>,
    }

    impl RenameServer {
        fn new(posix_rename: PosixRename) -> Self {
            let files = [("/doc", "old"), ("/doc.part", "new")];
            Self {
                posix_rename,
                files: Arc::new(std::sync::Mutex::new(
                    files.map(|(name, text)| (name.to_owned(), text)).into(),
                )),
                requests: Arc::default(),
            }
        }

        /// Puts `/doc.part` over `/doc` and returns what the server has then.
        async fn replace(&self) -> (Result<(), SshError>, Vec<(String, &'static str)>) {
            let (client, server) = tokio::io::duplex(64 * 1024);
            russh_sftp::server::run(server, self.clone()).await;
            let sftp = SftpSession::new(client).await.unwrap();
            let result = replace_on(&sftp, "/doc.part", "/doc", map_sftp_err).await;
            let files = self.files.lock().unwrap();
            (
                result,
                files.iter().map(|(n, text)| (n.clone(), *text)).collect(),
            )
        }

        fn requests(&self) -> Vec<&'static str> {
            self.requests.lock().unwrap().clone()
        }

        fn note(&self, request: &'static str) {
            self.requests.lock().unwrap().push(request);
        }
    }

    impl russh_sftp::server::Handler for RenameServer {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn init(
            &mut self,
            _version: u32,
            _extensions: std::collections::HashMap<String, String>,
        ) -> Result<russh_sftp::protocol::Version, Self::Error> {
            let mut version = russh_sftp::protocol::Version::new();
            if self.posix_rename != PosixRename::Missing {
                version.extensions.insert(
                    russh_sftp::extensions::POSIX_RENAME.to_owned(),
                    "1".to_owned(),
                );
            }
            Ok(version)
        }

        async fn extended(
            &mut self,
            id: u32,
            request: String,
            data: Vec<u8>,
        ) -> Result<russh_sftp::protocol::Packet, Self::Error> {
            assert_eq!(request, russh_sftp::extensions::POSIX_RENAME);
            self.note("posix-rename");
            match self.posix_rename {
                PosixRename::Missing => unreachable!("the server does not offer it"),
                PosixRename::Refused => return Err(StatusCode::Failure),
                PosixRename::Late => tokio::time::sleep(Duration::from_secs(15)).await,
                PosixRename::Works => {}
            }
            let paths: russh_sftp::extensions::PosixRenameExtension =
                russh_sftp::de::from_bytes(&mut data.into()).unwrap();
            let mut files = self.files.lock().unwrap();
            let moved = files.remove(&paths.oldpath).ok_or(StatusCode::NoSuchFile)?;
            files.insert(paths.newpath, moved);
            Ok(russh_sftp::protocol::Packet::Status(ok_status(id)))
        }

        async fn rename(
            &mut self,
            id: u32,
            oldpath: String,
            newpath: String,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            self.note("rename");
            let mut files = self.files.lock().unwrap();
            if files.contains_key(&newpath) {
                return Err(StatusCode::Failure);
            }
            let moved = files.remove(&oldpath).ok_or(StatusCode::NoSuchFile)?;
            files.insert(newpath, moved);
            Ok(ok_status(id))
        }

        async fn lstat(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
            let files = self.files.lock().unwrap();
            files.get(&path).ok_or(StatusCode::NoSuchFile)?;
            Ok(russh_sftp::protocol::Attrs {
                id,
                attrs: attrs_for(S_IFREG | 0o644),
            })
        }

        async fn remove(
            &mut self,
            id: u32,
            filename: String,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            let mut files = self.files.lock().unwrap();
            files.remove(&filename).ok_or(StatusCode::NoSuchFile)?;
            Ok(ok_status(id))
        }
    }

    #[tokio::test]
    async fn a_file_is_replaced_in_one_step_where_the_server_can() {
        let server = RenameServer::new(PosixRename::Works);
        let (result, files) = server.replace().await;
        result.unwrap();
        assert_eq!(files, [("/doc".to_owned(), "new")]);
        assert_eq!(server.requests(), ["posix-rename"]);
    }

    #[tokio::test]
    async fn a_file_is_replaced_in_steps_without_posix_rename_or_when_it_is_refused() {
        for posix_rename in [PosixRename::Missing, PosixRename::Refused] {
            let server = RenameServer::new(posix_rename);
            let (result, files) = server.replace().await;
            result.unwrap();
            assert_eq!(files, [("/doc".to_owned(), "new")]);
            // Refused over the old file, then the old file moves away and the new one into place.
            assert!(server.requests().ends_with(&["rename"; 3]));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_file_is_moved_away_while_a_posix_rename_has_no_answer() {
        let server = RenameServer::new(PosixRename::Late);
        let (result, files) = server.replace().await;
        let err = result.unwrap_err();
        assert!(err.message.contains("timed out"), "{err}");
        assert_eq!(files, [("/doc".to_owned(), "new")]);
        assert_eq!(server.requests(), ["posix-rename"]);
    }

    /// Carries client-to-server bytes at `bytes_per_sec` and replies at full speed, like a slow
    /// uplink. The client's side takes a whole window at once, as an SSH channel does, and
    /// russh-sftp's request timeout runs from then on.
    fn limited_pipe(bytes_per_sec: u64) -> (tokio::io::DuplexStream, tokio::io::DuplexStream) {
        let (client, client_peer) = tokio::io::duplex(WRITE_WINDOW as usize);
        let (server, server_peer) = tokio::io::duplex(16 * 1024);
        let (mut c_rd, mut c_wr) = tokio::io::split(client_peer);
        let (mut s_rd, mut s_wr) = tokio::io::split(server_peer);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 8 * 1024];
            let mut next = Instant::now();
            loop {
                let n = match c_rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                // A sleep overshoots by up to a timer tick (15.6 ms on Windows), which the next
                // chunks make up, but an idle link saves up no more than that.
                let now = Instant::now();
                let catch_up = now.checked_sub(Duration::from_millis(50)).unwrap_or(now);
                next =
                    next.max(catch_up) + Duration::from_secs_f64(n as f64 / bytes_per_sec as f64);
                tokio::time::sleep_until(next).await;
                if s_wr.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
            let _ = s_wr.shutdown().await;
        });
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut s_rd, &mut c_wr).await;
            let _ = c_wr.shutdown().await;
        });
        (client, server)
    }

    /// Keeps every uploaded file by name and the order of the opens, writes and closes it saw.
    #[derive(Clone, Default)]
    struct UploadServer {
        files: Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>,
        events: Arc<std::sync::Mutex<Vec<(&'static str, String)>>>,
        handles: std::collections::HashMap<SftpHandle, String>,
    }

    impl UploadServer {
        fn file(&self, name: &str) -> Vec<u8> {
            self.files
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .unwrap_or_default()
        }

        /// The files in the order they were opened, and whether each was closed before the next
        /// one was opened or written.
        fn one_at_a_time(&self) -> (Vec<String>, bool) {
            let events = self.events.lock().unwrap();
            let opened: Vec<String> = events
                .iter()
                .filter(|(op, _)| *op == "open")
                .map(|(_, name)| name.clone())
                .collect();
            let mut current: Option<&str> = None;
            let mut alone = true;
            for (op, name) in events.iter() {
                match *op {
                    "open" => {
                        alone &= current.is_none();
                        current = Some(name);
                    }
                    "write" => alone &= current == Some(name.as_str()),
                    _ => current = None,
                }
            }
            (opened, alone)
        }
    }

    impl russh_sftp::server::Handler for UploadServer {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn open(
            &mut self,
            id: u32,
            filename: String,
            _pflags: OpenFlags,
            _attrs: russh_sftp::protocol::FileAttributes,
        ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
            let handle = SftpHandle::from(format!("h{id:03}"));
            self.events.lock().unwrap().push(("open", filename.clone()));
            self.files
                .lock()
                .unwrap()
                .insert(filename.clone(), Vec::new());
            self.handles.insert(handle.clone(), filename);
            Ok(russh_sftp::protocol::Handle { id, handle })
        }

        async fn write(
            &mut self,
            id: u32,
            handle: SftpHandle,
            offset: u64,
            data: Vec<u8>,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            let name = self.handles.get(&handle).ok_or(StatusCode::Failure)?;
            self.events.lock().unwrap().push(("write", name.clone()));
            let mut files = self.files.lock().unwrap();
            let buf = files.get_mut(name).ok_or(StatusCode::Failure)?;
            let end = offset as usize + data.len();
            if buf.len() < end {
                buf.resize(end, 0);
            }
            buf[offset as usize..end].copy_from_slice(&data);
            Ok(ok_status(id))
        }

        async fn close(
            &mut self,
            id: u32,
            handle: SftpHandle,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            let name = self.handles.remove(&handle).ok_or(StatusCode::Failure)?;
            self.events.lock().unwrap().push(("close", name));
            Ok(ok_status(id))
        }

        /// Answers after 1.2 s, past a 1 s request timeout.
        async fn stat(
            &mut self,
            id: u32,
            _path: String,
        ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            Ok(russh_sftp::protocol::Attrs {
                id,
                attrs: attrs_for(S_IFREG | 0o644),
            })
        }
    }

    /// The production settings scaled down to a 1 s request timeout over an uplink of
    /// `bytes_per_sec`, on which a full window of 64 writes of 32 KiB takes over 1 s to cross.
    async fn slow_session(bytes_per_sec: u64) -> (Arc<SftpSession>, UploadServer, Arc<Transfers>) {
        let config = SftpConfig {
            request_timeout_secs: 1,
            ..sftp_config()
        };
        let (client, server_stream) = limited_pipe(bytes_per_sec);
        let server = UploadServer::default();
        russh_sftp::server::run(server_stream, server.clone()).await;
        let transfers = Arc::new(Transfers::new(&config));
        let sftp = SftpSession::new_with_config(client, config).await.unwrap();
        (Arc::new(sftp), server, transfers)
    }

    fn payload(len: usize, seed: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 31 + seed) & 0xff) as u8).collect()
    }

    /// What [`SftpClient::upload`] does around the copy: it waits for its turn, then writes.
    async fn upload_on(
        sftp: &SftpSession,
        transfers: &Transfers,
        name: &str,
        content: Vec<u8>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        upload_reporting(sftp, transfers, name, content, cancel, &|_| {}).await
    }

    async fn upload_reporting(
        sftp: &SftpSession,
        transfers: &Transfers,
        name: &str,
        content: Vec<u8>,
        cancel: CancellationToken,
        progress: &(impl Fn(TransferProgress) + Send + Sync),
    ) -> Result<(), String> {
        let _turn = transfers.turn(sftp, &cancel).await.map_err(|w| match w {
            Waited::Cancelled => "cancelled".to_owned(),
            Waited::Closed => "closed".to_owned(),
        })?;
        write_upload(sftp, name, content, cancel, progress).await
    }

    async fn write_upload(
        sftp: &SftpSession,
        name: &str,
        content: Vec<u8>,
        cancel: CancellationToken,
        progress: &(impl Fn(TransferProgress) + Send + Sync),
    ) -> Result<(), String> {
        let mut target = sftp
            .open_with_flags(name, OpenFlags::CREATE | OpenFlags::WRITE)
            .await
            .map_err(|e| e.to_string())?;
        let mut tracker = Tracker::started(content.len() as u64, progress);
        let sent = write_chunks(
            &mut target,
            std::io::Cursor::new(content),
            &mut tracker,
            progress,
            &cancel,
        )
        .await
        .map_err(|e| format!("{e:?}"))?;
        unless_cancelled(&cancel, target.shutdown())
            .await
            .map_err(|e| format!("{e:?}"))?;
        tracker.bytes = sent;
        tracker.finish(progress);
        Ok(())
    }

    #[tokio::test]
    async fn an_upload_smaller_than_the_window_ends_when_cancelled() {
        // All of it is in flight at once and takes 4 s to cross, so only the cancel ends it early.
        let (sftp, server, transfers) = slow_session(256 * 1024).await;
        let content = payload(1024 * 1024, 7);
        let cancel = CancellationToken::new();
        let upload = {
            let (sftp, transfers, cancel) =
                (Arc::clone(&sftp), Arc::clone(&transfers), cancel.clone());
            let content = content.clone();
            tokio::spawn(
                async move { upload_on(&sftp, &transfers, "small.bin", content, cancel).await },
            )
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!upload.is_finished());
        cancel.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(1), upload)
            .await
            .expect("the cancel ends the wait for the acknowledgements");
        assert_eq!(ended.unwrap(), Err("Cancelled".to_owned()));
        assert!(server.file("small.bin").len() < content.len());
    }

    #[tokio::test]
    async fn a_failed_delete_waits_for_the_deletes_already_sent() {
        let paths = ["a", "b", "c", "d"].map(String::from);
        let started = std::sync::Mutex::new(Vec::new());
        let answered = std::sync::Mutex::new(Vec::new());
        let result = remove_paths(&paths, 3, |path| {
            started.lock().unwrap().push(path);
            let answered = &answered;
            async move {
                if path == "a" {
                    return Err(path);
                }
                tokio::task::yield_now().await;
                answered.lock().unwrap().push(path);
                Ok(())
            }
        })
        .await;
        assert_eq!(result, Err("a"));
        assert_eq!(*started.lock().unwrap(), ["a", "b", "c"], "d is never sent");
        let mut answered = answered.into_inner().unwrap();
        answered.sort_unstable();
        assert_eq!(answered, ["b", "c"]);
    }

    #[tokio::test]
    async fn an_upload_completes_on_a_link_slower_than_its_window_per_request_timeout() {
        // The 2 MiB window takes 1.33 s; the rest of the file shows progress as it is acknowledged.
        let (sftp, server, transfers) = slow_session(3 * 512 * 1024).await;
        let content = payload(5 * 512 * 1024, 1);
        let reported = std::sync::Mutex::new(Vec::new());
        let progress = |p: TransferProgress| {
            let received = server.file("one.bin").len() as u64;
            assert!(p.bytes <= received, "{p:?} with {received} bytes received");
            reported.lock().unwrap().push(p.bytes);
        };
        upload_reporting(
            &sftp,
            &transfers,
            "one.bin",
            content.clone(),
            CancellationToken::new(),
            &progress,
        )
        .await
        .unwrap();
        assert_eq!(server.file("one.bin"), content);
        let reported = reported.into_inner().unwrap();
        assert_eq!(reported.first(), Some(&0));
        assert_eq!(reported.last(), Some(&(content.len() as u64)));
        assert!(reported.len() > 2, "{reported:?}");
    }

    #[tokio::test]
    async fn uploads_started_together_on_one_session_run_one_at_a_time() {
        let (sftp, server, transfers) = slow_session(1024 * 1024).await;
        let contents: Vec<Vec<u8>> = (0..3).map(|i| payload(512 * 1024, i)).collect();
        let names = ["a.bin", "b.bin", "c.bin"];
        let results =
            futures::future::join_all(names.iter().zip(&contents).map(|(name, content)| {
                upload_on(
                    &sftp,
                    &transfers,
                    name,
                    content.clone(),
                    CancellationToken::new(),
                )
            }))
            .await;
        for result in results {
            result.unwrap();
        }
        for (name, content) in names.iter().zip(&contents) {
            assert_eq!(&server.file(name), content, "{name}");
        }
        assert_eq!(
            server.one_at_a_time(),
            (names.map(String::from).to_vec(), true)
        );
    }

    #[tokio::test]
    async fn a_waiting_transfer_ends_at_once_when_cancelled_or_closed() {
        let (sftp, server, transfers) = slow_session(1024 * 1024).await;
        let upload = |name: &'static str, cancel: CancellationToken| {
            let (sftp, transfers) = (Arc::clone(&sftp), Arc::clone(&transfers));
            tokio::spawn(async move {
                upload_on(&sftp, &transfers, name, payload(512 * 1024, 0), cancel).await
            })
        };
        let first = upload("first.bin", CancellationToken::new());
        tokio::task::yield_now().await;
        let cancel = CancellationToken::new();
        let waiting = upload("waiting.bin", cancel.clone());
        let next = upload("next.bin", CancellationToken::new());
        tokio::task::yield_now().await;

        cancel.cancel();
        assert_eq!(waiting.await.unwrap(), Err("cancelled".to_owned()));
        assert!(
            !first.is_finished(),
            "the cancelled one stopped waiting at once"
        );
        first.await.unwrap().unwrap();
        next.await.unwrap().unwrap();
        assert_eq!(
            server.one_at_a_time(),
            (vec!["first.bin".to_owned(), "next.bin".to_owned()], true)
        );

        let held = transfers.turn(&sftp, &CancellationToken::new()).await;
        let waiting = upload("closed.bin", CancellationToken::new());
        tokio::task::yield_now().await;
        transfers.close();
        // The turn is still held, so only the close can end the wait.
        let ended = tokio::time::timeout(Duration::from_secs(10), waiting)
            .await
            .expect("closing the session ends a waiting transfer");
        assert_eq!(ended.unwrap(), Err("closed".to_owned()));
        drop(held);
        assert_eq!(server.file("closed.bin"), Vec::<u8>::new());
        assert_eq!(server.one_at_a_time().0.len(), 2);
    }

    #[tokio::test]
    async fn a_transfer_alongside_runs_while_a_queued_one_holds_the_turn() {
        let (sftp, server, transfers) = slow_session(1024 * 1024).await;
        let held = transfers.turn(&sftp, &CancellationToken::new()).await;
        let queued = {
            let (sftp, transfers) = (Arc::clone(&sftp), Arc::clone(&transfers));
            tokio::spawn(async move {
                upload_on(
                    &sftp,
                    &transfers,
                    "queued.bin",
                    payload(1024, 0),
                    CancellationToken::new(),
                )
                .await
            })
        };
        tokio::task::yield_now().await;

        let _alongside = transfers.alongside(&sftp);
        let content = payload(64 * 1024, 1);
        write_upload(
            &sftp,
            "edited.txt",
            content.clone(),
            CancellationToken::new(),
            &|_| {},
        )
        .await
        .unwrap();
        assert_eq!(server.file("edited.txt"), content);
        assert!(!queued.is_finished());
        assert_eq!(server.one_at_a_time().0, ["edited.txt"]);

        drop(held);
        queued.await.unwrap().unwrap();
        assert_eq!(
            server.one_at_a_time(),
            (vec!["edited.txt".to_owned(), "queued.bin".to_owned()], true)
        );
    }

    #[tokio::test]
    async fn the_timeout_stays_raised_until_the_last_transfer_ends() {
        // A stat answered in 1.2 s fails with the 1 s request timeout, and not with the longer one.
        let (sftp, _server, transfers) = slow_session(1024 * 1024).await;
        let queued = transfers.turn(&sftp, &CancellationToken::new()).await;
        let alongside = transfers.alongside(&sftp);
        drop(queued);
        sftp.metadata("file").await.unwrap();
        drop(alongside);
        assert!(matches!(
            sftp.metadata("file").await,
            Err(SftpError::Timeout)
        ));
    }

    #[test]
    fn check_downloadable_refuses_directories_and_special_files() {
        let stat = |mode: Option<u32>| RemoteStat {
            size: 0,
            mtime: None,
            mode,
            uid: None,
            gid: None,
        };
        assert!(check_downloadable("/etc/hosts", stat(Some(S_IFREG | 0o644))).is_ok());
        assert!(check_downloadable("/etc/hosts", stat(None)).is_ok());
        assert!(check_downloadable("/etc/hosts", stat(Some(0o644))).is_ok());

        let dir_err = check_downloadable("/etc", stat(Some(S_IFDIR | 0o755))).unwrap_err();
        assert!(dir_err.message.contains("is a directory"), "{dir_err}");

        // FIFO, char device, block device, Unix socket.
        for mode in [0o010_600, 0o020_666, 0o060_660, 0o140_755] {
            let err = check_downloadable("/dev/zero", stat(Some(mode))).unwrap_err();
            assert_eq!(err.kind, SshErrorKind::Sftp);
            assert!(err.message.contains("not a regular file"), "{err}");
        }
    }

    #[tokio::test]
    async fn list_on_resolves_many_symlinks_and_preserves_sort_order() {
        struct ManyLinksServer {
            count: usize,
            read: bool,
        }

        impl russh_sftp::server::Handler for ManyLinksServer {
            type Error = StatusCode;

            fn unimplemented(&self) -> Self::Error {
                StatusCode::OpUnsupported
            }

            async fn opendir(
                &mut self,
                id: u32,
                _path: String,
            ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
                self.read = false;
                Ok(russh_sftp::protocol::Handle {
                    id,
                    handle: "h".into(),
                })
            }

            async fn readdir(
                &mut self,
                id: u32,
                _handle: SftpHandle,
            ) -> Result<russh_sftp::protocol::Name, Self::Error> {
                if self.read {
                    return Err(StatusCode::Eof);
                }
                self.read = true;
                let mut files = vec![
                    russh_sftp::protocol::File::new("b.txt", attrs_for(S_IFREG | 0o644)),
                    russh_sftp::protocol::File::new("a.TXT", attrs_for(S_IFREG | 0o644)),
                    russh_sftp::protocol::File::new("A.txt", attrs_for(S_IFREG | 0o644)),
                ];
                for i in 0..self.count {
                    files.push(russh_sftp::protocol::File::new(
                        format!("link_{i:02}"),
                        attrs_for(S_IFLNK | 0o777),
                    ));
                }
                Ok(russh_sftp::protocol::Name { id, files })
            }

            async fn stat(
                &mut self,
                id: u32,
                path: String,
            ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
                if path.ends_with("00") {
                    Ok(russh_sftp::protocol::Attrs {
                        id,
                        attrs: attrs_for(S_IFDIR | 0o755),
                    })
                } else if path.ends_with("01") {
                    Err(StatusCode::NoSuchFile)
                } else {
                    let mut attrs = attrs_for(S_IFREG | 0o644);
                    attrs.size = Some(42);
                    Ok(russh_sftp::protocol::Attrs { id, attrs })
                }
            }

            async fn close(
                &mut self,
                id: u32,
                _handle: SftpHandle,
            ) -> Result<russh_sftp::protocol::Status, Self::Error> {
                Ok(ok_status(id))
            }
        }

        let total_links = STAT_CONCURRENCY * 2 + 5;
        let (client, server) = tokio::io::duplex(512 * 1024);
        russh_sftp::server::run(
            server,
            ManyLinksServer {
                count: total_links,
                read: false,
            },
        )
        .await;
        let sftp = Arc::new(SftpSession::new(client).await.unwrap());
        let entries = list_on(&sftp, "/dir", map_sftp_err).await.unwrap();
        assert_eq!(entries.len(), total_links + 3);
        // Directory symlink sorts first; mixed-case files keep exact tie-break order.
        assert_eq!(entries[0].name, "link_00");
        assert!(entries[0].is_dir && entries[0].is_symlink);
        assert_eq!(entries[1].name, "A.txt");
        assert_eq!(entries[2].name, "a.TXT");
        assert_eq!(entries[3].name, "b.txt");
        let broken = entries.iter().find(|e| e.name == "link_01").unwrap();
        assert!(!broken.is_dir && broken.is_symlink);
        let target_file = entries.iter().find(|e| e.name == "link_02").unwrap();
        assert!(!target_file.is_dir && target_file.is_symlink && target_file.size == 42);
    }
}
