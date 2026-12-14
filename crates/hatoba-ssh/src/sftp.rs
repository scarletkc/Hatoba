use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::Poll;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use russh_sftp::client::{Config as SftpConfig, SftpSession};
use russh_sftp::protocol::{OpenFlags, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::{SshError, SshErrorKind};
use crate::session::SshSession;

const CHUNK: usize = 256 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFLNK: u32 = 0o120_000;
const S_IFREG: u32 = 0o100_000;
const PART_ATTEMPTS: u32 = 16;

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
}

impl SftpClient {
    pub(crate) async fn start<S>(session: SshSession, stream: S) -> Result<Self, SshError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let config = SftpConfig {
            request_timeout_secs: 30,
            ..SftpConfig::default()
        };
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
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(SshError::new(
                SshErrorKind::Sftp,
                "refusing to delete the root directory",
            ));
        }
        let top = self
            .sftp
            .symlink_metadata(trimmed)
            .await
            .map_err(|e| self.err("stat", trimmed, e))?;
        if top.permissions.unwrap_or(0) & S_IFMT != S_IFDIR {
            return self.remove_file(trimmed).await;
        }

        // Discovery order is parents before children; delete in reverse.
        let mut dirs = vec![trimmed.to_owned()];
        let mut next = 0;
        while next < dirs.len() {
            let dir = dirs[next].clone();
            next += 1;
            let listing = self
                .sftp
                .read_dir(dir.as_str())
                .await
                .map_err(|e| self.err("list", &dir, e))?;
            for entry in listing {
                let child = entry.path();
                if entry.metadata().permissions.unwrap_or(0) & S_IFMT == S_IFDIR {
                    dirs.push(child);
                } else {
                    self.remove_file(&child).await?;
                }
            }
        }
        for dir in dirs.iter().rev() {
            self.remove_dir(dir).await?;
        }
        Ok(())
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
        let meta = self
            .sftp
            .metadata(remote)
            .await
            .map_err(|e| self.err("stat", remote, e))?;
        if meta.permissions.unwrap_or(0) & S_IFMT == S_IFDIR {
            return Err(SshError::new(
                SshErrorKind::Sftp,
                format!("download {remote}: is a directory"),
            ));
        }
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
                meta.size.unwrap_or(0),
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
        let mut tracker = Tracker::new(total);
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
        if let Some(mode) = mode
            && let Err(e) = self.restrict(&target, remote, mode).await
        {
            drop(target);
            let _ = self.sftp.remove_file(part.as_str()).await;
            return Err(e);
        }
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
        if let Some(mode) = mode
            && let Err(e) = self.restrict(&target, remote, mode).await
        {
            drop(target);
            let _ = self.sftp.remove_file(part.as_str()).await;
            return Err(e);
        }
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
            Ok(()) => self.replace(part, remote).await,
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
        mut source: impl AsyncRead + Unpin,
        source_name: &str,
        path: &str,
        total: u64,
        mode: Option<u32>,
        progress: &(impl Fn(TransferProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<(), SshError> {
        let mut tracker = Tracker::new(total);
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(SshError::cancelled()),
                read = source.read(&mut buf) => read
                    .map_err(|e| SshError::io_context(&format!("read {source_name}"), &e))?,
            };
            if n == 0 {
                break;
            }
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(SshError::cancelled()),
                written = target.write_all(&buf[..n]) => {
                    written.map_err(|e| self.io_to_sftp("write", path, e))?;
                }
            }
            tracker.advance(n as u64, progress);
        }
        if let Some(mode) = mode
            && mode & 0o6000 != 0
        {
            target
                .flush()
                .await
                .map_err(|e| self.io_to_sftp("write", path, e))?;
            let _ = target.set_metadata(permissions(Some(mode))).await;
        }
        // `shutdown` waits for every pending write to be acknowledged and closes the handle.
        target
            .shutdown()
            .await
            .map_err(|e| self.io_to_sftp("write", path, e))?;
        tracker.finish(progress);
        Ok(())
    }

    /// Moves the finished `.part` file over `remote`, keeping the old file
    /// until the new one is in place (SFTP v3 rename does not overwrite).
    async fn replace(&self, part: &str, remote: &str) -> Result<(), SshError> {
        if self.sftp.rename(part, remote).await.is_ok() {
            return Ok(());
        }
        // A unique name, so a backup left by a concurrent upload never blocks this one.
        let backup = format!("{remote}.{}.hatoba-old", part_token());
        let exists = self.sftp.try_exists(remote).await.unwrap_or(false);
        let result = if exists {
            match self.sftp.rename(remote, backup.as_str()).await {
                Ok(()) => match self.sftp.rename(part, remote).await {
                    Ok(()) => {
                        let _ = self.sftp.remove_file(backup.as_str()).await;
                        Ok(())
                    }
                    Err(e) => {
                        // Put the old file back. If another upload has already
                        // replaced it, the backup is stale and is removed.
                        if self.sftp.rename(backup.as_str(), remote).await.is_err()
                            && self.sftp.try_exists(remote).await.unwrap_or(false)
                        {
                            let _ = self.sftp.remove_file(backup.as_str()).await;
                        }
                        Err(self.err("finalize upload", remote, e))
                    }
                },
                Err(e) => Err(self.err("replace", remote, e)),
            }
        } else {
            self.sftp
                .rename(part, remote)
                .await
                .map_err(|e| self.err("finalize upload", remote, e))
        };
        if result.is_err() {
            let _ = self.sftp.remove_file(part).await;
        }
        result
    }

    fn io_to_sftp(&self, op: &str, path: &str, e: std::io::Error) -> SshError {
        if self.session.is_closed() {
            return self.session.close_error();
        }
        SshError::new(SshErrorKind::Sftp, format!("{op} {path}: {e}"))
    }

    pub async fn close(&self) {
        let _ = self.sftp.close().await;
    }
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

    let links: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.is_symlink)
        .map(|(i, _)| i)
        .collect();
    let stats = futures::future::join_all(links.iter().map(|&i| {
        let sftp = Arc::clone(sftp);
        let target = entries[i].path.clone();
        async move { sftp.metadata(target).await }
    }))
    .await;
    for (i, stat) in links.into_iter().zip(stats) {
        if let Ok(meta) = stat {
            entries[i].is_dir = meta.permissions.unwrap_or(0) & S_IFMT == S_IFDIR;
            if !entries[i].is_dir {
                entries[i].size = meta.size.unwrap_or(entries[i].size);
            }
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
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

    struct ListServer {
        ops: Arc<std::sync::Mutex<Vec<(&'static str, String)>>>,
        fail_stat: bool,
        fail_opendir: bool,
        mtime: u32,
        stat_seen: Arc<std::sync::atomic::AtomicBool>,
        release_replies: tokio::sync::watch::Sender<bool>,
        handles: std::collections::HashMap<String, bool>,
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
            self.handles.insert("d1".to_owned(), false);
            Ok(russh_sftp::protocol::Handle {
                id,
                handle: "d1".to_owned(),
            })
        }

        async fn readdir(
            &mut self,
            id: u32,
            handle: String,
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
            handle: String,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            self.handles.remove(&handle);
            Ok(russh_sftp::protocol::Status {
                id,
                status_code: StatusCode::Ok,
                error_message: String::new(),
                language_tag: String::new(),
            })
        }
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
}
