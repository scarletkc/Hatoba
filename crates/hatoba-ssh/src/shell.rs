use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use russh::client::Msg;
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Pty};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::SshError;
use crate::handler::CloseReason;
use crate::session::{SshSession, wait_request_reply};

const FLUSH_INTERVAL: Duration = Duration::from_millis(8);
const FLUSH_BYTES: usize = 32 * 1024;
/// Bounded per-shell ring buffer kept while a tab's consumer falls behind. Draining the channel
/// continuously prevents a stalled tab from blocking russh's shared connection event loop.
const MAX_BACKLOG_BYTES: usize = 4 * 1024 * 1024;
/// 16 chunks of up to 32 KB between the shell task and its consumer.
const EVENT_CAPACITY: usize = 16;

#[derive(Debug, Clone)]
pub struct ShellOptions {
    pub term: String,
    pub cols: u32,
    pub rows: u32,
    /// Servers accept only variables listed in their `AcceptEnv`; refusals are ignored. Defaults to
    /// `LANG=C.UTF-8` so UTF-8 input works on servers that default to the POSIX locale.
    pub env: Vec<(String, String)>,
}

impl Default for ShellOptions {
    fn default() -> Self {
        Self {
            term: "xterm-256color".to_owned(),
            cols: 80,
            rows: 24,
            env: vec![("LANG".to_owned(), "C.UTF-8".to_owned())],
        }
    }
}

impl ShellOptions {
    /// Adds a host's variables after the ones already set, like OpenSSH's `SetEnv`. A variable with
    /// the name of one already set replaces its value, so a host's `LANG` replaces the default. As
    /// with OpenSSH, `TERM` sets the terminal type instead of being requested (an empty one keeps
    /// the type).
    #[must_use]
    pub fn with_env(mut self, vars: impl IntoIterator<Item = (String, String)>) -> Self {
        for (name, value) in vars {
            if name == "TERM" {
                if !value.is_empty() {
                    self.term = value;
                }
            } else if let Some(slot) = self.env.iter_mut().find(|(n, _)| *n == name) {
                slot.1 = value;
            } else {
                self.env.push((name, value));
            }
        }
        self
    }
}

#[derive(Debug, Clone)]
pub enum ShellEvent {
    Data(Bytes),
    /// Sent exactly once, last.
    Closed {
        reason: String,
        exit_status: Option<u32>,
    },
    /// Sent exactly once, last, instead of `Closed`.
    Error(SshError),
}

struct ShellInner {
    writer: ChannelWriteHalf<Msg>,
    cancel: CancellationToken,
    closed: AtomicBool,
    /// Keeps keystrokes ordered when several tasks call `write`.
    write_lock: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct ShellHandle {
    inner: Arc<ShellInner>,
}

impl ShellHandle {
    pub async fn write(&self, data: Vec<u8>) -> Result<(), SshError> {
        if self.inner.closed.load(Ordering::Acquire) || self.inner.cancel.is_cancelled() {
            return Err(SshError::channel("the shell is closed"));
        }
        let _order = self.inner.write_lock.lock().await;
        self.inner
            .writer
            .data_bytes(Bytes::from(data))
            .await
            .map_err(SshError::from)
    }

    /// Failures are ignored (the shell ending is reported through the event channel).
    pub async fn resize(&self, cols: u32, rows: u32) {
        if let Err(e) = self
            .inner
            .writer
            .window_change(cols.max(1), rows.max(1), 0, 0)
            .await
        {
            tracing::debug!("window change failed: {e}");
        }
    }

    pub async fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        if self.inner.cancel.is_cancelled() {
            return;
        }
        self.inner.cancel.cancel();
        let _ = self.inner.writer.eof().await;
        let _ = self.inner.writer.close().await;
    }
}

fn terminal_modes() -> Vec<(Pty, u32)> {
    vec![
        (Pty::VINTR, 3),
        (Pty::VQUIT, 28),
        (Pty::VERASE, 127),
        (Pty::VKILL, 21),
        (Pty::VEOF, 4),
        (Pty::VSTART, 17),
        (Pty::VSTOP, 19),
        (Pty::VSUSP, 26),
        (Pty::VREPRINT, 18),
        (Pty::VWERASE, 23),
        (Pty::VLNEXT, 22),
        (Pty::VDISCARD, 15),
        (Pty::ICRNL, 1),
        (Pty::IXON, 1),
        (Pty::IXANY, 1),
        (Pty::IMAXBEL, 1),
        (Pty::IUTF8, 1),
        (Pty::ISIG, 1),
        (Pty::ICANON, 1),
        (Pty::ECHO, 1),
        (Pty::ECHOE, 1),
        (Pty::ECHOK, 1),
        (Pty::ECHOCTL, 1),
        (Pty::ECHOKE, 1),
        (Pty::IEXTEN, 1),
        (Pty::OPOST, 1),
        (Pty::ONLCR, 1),
        (Pty::CS8, 1),
        (Pty::TTY_OP_ISPEED, 38400),
        (Pty::TTY_OP_OSPEED, 38400),
    ]
}

pub(crate) async fn start(
    session: &SshSession,
    mut channel: Channel<Msg>,
    opts: ShellOptions,
) -> Result<(ShellHandle, mpsc::Receiver<ShellEvent>), SshError> {
    channel
        .request_pty(
            true,
            &opts.term,
            opts.cols.max(1),
            opts.rows.max(1),
            0,
            0,
            &terminal_modes(),
        )
        .await
        .map_err(SshError::from)?;
    wait_request_reply(&mut channel, "pty").await?;

    for (name, value) in &opts.env {
        // No reply requested: a refusal is not an error.
        if let Err(e) = channel.set_env(false, name.as_str(), value.as_str()).await {
            tracing::debug!("env request failed: {e}");
        }
    }

    channel.request_shell(true).await.map_err(SshError::from)?;
    wait_request_reply(&mut channel, "shell").await?;

    let (reader, writer) = channel.split();
    let (tx, rx) = mpsc::channel(EVENT_CAPACITY);
    let inner = Arc::new(ShellInner {
        writer,
        cancel: CancellationToken::new(),
        closed: AtomicBool::new(false),
        write_lock: tokio::sync::Mutex::new(()),
    });
    tokio::spawn(pump(reader, tx, Arc::clone(&inner), session.clone()));
    Ok((ShellHandle { inner }, rx))
}

struct OutputBuffer {
    ready: VecDeque<Bytes>,
    tail: BytesMut,
    ready_bytes: usize,
    flush_bytes: usize,
    max_bytes: usize,
    dropped: bool,
}

impl OutputBuffer {
    fn new(flush_bytes: usize, max_bytes: usize) -> Self {
        let flush_bytes = flush_bytes.max(1);
        let max_bytes = max_bytes.max(flush_bytes);
        Self {
            ready: VecDeque::new(),
            tail: BytesMut::with_capacity(flush_bytes),
            ready_bytes: 0,
            flush_bytes,
            max_bytes,
            dropped: false,
        }
    }

    fn len(&self) -> usize {
        self.ready_bytes + self.tail.len()
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn has_full_chunk(&self) -> bool {
        !self.ready.is_empty()
    }

    fn push(&mut self, mut data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if data.len() > self.max_bytes {
            self.ready.clear();
            self.ready_bytes = 0;
            self.tail.clear();
            self.dropped = true;
            data = &data[data.len() - self.max_bytes..];
        } else if !self.is_empty() && data.len() == self.max_bytes {
            self.ready.clear();
            self.ready_bytes = 0;
            self.tail.clear();
            self.dropped = true;
        }
        self.tail.extend_from_slice(data);
        while self.tail.len() >= self.flush_bytes {
            let chunk = self.tail.split_to(self.flush_bytes).freeze();
            self.ready_bytes += chunk.len();
            self.ready.push_back(chunk);
        }
        while self.len() > self.max_bytes {
            if let Some(front) = self.ready.pop_front() {
                self.ready_bytes -= front.len();
                self.dropped = true;
            } else {
                let excess = self.tail.len() - self.max_bytes;
                let _ = self.tail.split_to(excess);
                self.dropped = true;
            }
        }
    }

    fn pop_chunk(&mut self) -> Option<Bytes> {
        loop {
            let mut chunk = if let Some(front) = self.ready.pop_front() {
                self.ready_bytes -= front.len();
                front
            } else if !self.tail.is_empty() {
                let take = self.tail.len().min(self.flush_bytes);
                self.tail.split_to(take).freeze()
            } else {
                return None;
            };
            if self.dropped {
                self.dropped = false;
                // Skip leading UTF-8 continuation bytes left behind by an evicted prefix.
                let mut skipped = 0usize;
                while skipped < 3 && chunk.first().is_some_and(|&b| b & 0xC0 == 0x80) {
                    chunk.advance(1);
                    skipped += 1;
                }
                if chunk.is_empty() {
                    continue;
                }
            }
            return Some(chunk);
        }
    }
}

async fn pump(
    mut reader: ChannelReadHalf,
    tx: mpsc::Sender<ShellEvent>,
    inner: Arc<ShellInner>,
    session: SshSession,
) {
    let mut backlog = OutputBuffer::new(FLUSH_BYTES, MAX_BACKLOG_BYTES);
    // Armed after a send: None when idle, so the first output after a quiet spell goes at once.
    let mut flush_at: Option<Instant> = None;
    let mut exit_status: Option<u32> = None;
    let mut exit_signal: Option<String> = None;
    let mut channel_closed = false;
    let mut local_close = false;
    let mut receiver_gone = false;

    loop {
        let can_send = backlog.has_full_chunk() || (!backlog.is_empty() && flush_at.is_none());
        let wait_flush = !can_send && !backlog.is_empty() && flush_at.is_some();
        tokio::select! {
            biased;
            () = inner.cancel.cancelled() => {
                local_close = true;
                break;
            }
            () = tx.closed() => {
                receiver_gone = true;
                break;
            }
            permit = tx.reserve(), if can_send => match permit {
                Ok(permit) => {
                    if let Some(chunk) = backlog.pop_chunk() {
                        permit.send(ShellEvent::Data(chunk));
                        flush_at = Some(Instant::now() + FLUSH_INTERVAL);
                    }
                }
                Err(_) => {
                    receiver_gone = true;
                    break;
                }
            },
            () = sleep_until(flush_at), if wait_flush => {
                flush_at = None;
            }
            msg = reader.wait() => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if flush_at.is_some_and(|deadline| Instant::now() >= deadline) {
                        flush_at = None;
                    }
                    backlog.push(&data);
                }
                Some(ChannelMsg::ExitStatus { exit_status: s }) => exit_status = Some(s),
                Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                    exit_signal = Some(format!("terminated by signal {signal_name:?}"));
                }
                Some(ChannelMsg::Close) => {
                    channel_closed = true;
                    break;
                }
                Some(_) => {}
                None => break,
            },
        }
    }

    // Drop the channel receiver before any post-loop send so russh never blocks on it.
    drop(reader);

    if receiver_gone {
        // Nobody is listening any more; make sure the remote shell goes away.
        inner.closed.store(true, Ordering::Release);
        inner.cancel.cancel();
        let _ = inner.writer.eof().await;
        let _ = inner.writer.close().await;
        return;
    }
    // Further writes should fail fast with "shell is closed".
    inner.closed.store(true, Ordering::Release);
    if !local_close {
        while let Some(chunk) = backlog.pop_chunk() {
            tokio::select! {
                biased;
                () = inner.cancel.cancelled() => {
                    local_close = true;
                    break;
                }
                res = tx.send(ShellEvent::Data(chunk)) => {
                    if res.is_err() {
                        return;
                    }
                }
            }
        }
    }

    let event = if local_close {
        ShellEvent::Closed {
            reason: "closed by the client".to_owned(),
            exit_status,
        }
    } else if channel_closed || exit_status.is_some() || exit_signal.is_some() {
        let reason = match (&exit_signal, exit_status) {
            (Some(s), _) => s.clone(),
            (None, Some(code)) => format!("the shell exited with status {code}"),
            (None, None) => "the server closed the channel".to_owned(),
        };
        ShellEvent::Closed {
            reason,
            exit_status,
        }
    } else {
        // The channel vanished without a close: the transport is gone.
        match session.shared().reason() {
            Some(CloseReason::Local) => ShellEvent::Closed {
                reason: "disconnected by the client".to_owned(),
                exit_status: None,
            },
            Some(CloseReason::Remote(reason)) => ShellEvent::Closed {
                reason,
                exit_status: None,
            },
            Some(CloseReason::Error(e)) => ShellEvent::Error(e),
            None => ShellEvent::Error(SshError::disconnected("connection lost")),
        }
    };
    let _ = tx.send(event).await;
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn host_env_follows_the_default_lang() {
        let opts = ShellOptions::default().with_env(pairs(&[("TZ", "Asia/Tokyo"), ("A", "")]));
        assert_eq!(
            opts.env,
            pairs(&[("LANG", "C.UTF-8"), ("TZ", "Asia/Tokyo"), ("A", "")])
        );
        assert_eq!(opts.term, "xterm-256color");
    }

    #[test]
    fn host_lang_replaces_the_default() {
        let opts =
            ShellOptions::default().with_env(pairs(&[("LC_ALL", "C"), ("LANG", "ja_JP.UTF-8")]));
        assert_eq!(opts.env, pairs(&[("LANG", "ja_JP.UTF-8"), ("LC_ALL", "C")]));
        // Names are case-sensitive, as on the server.
        let opts = ShellOptions::default().with_env(pairs(&[("lang", "x")]));
        assert_eq!(opts.env, pairs(&[("LANG", "C.UTF-8"), ("lang", "x")]));
    }

    #[test]
    fn host_term_sets_the_terminal_type() {
        let opts = ShellOptions::default().with_env(pairs(&[("TERM", "vt100"), ("TZ", "UTC")]));
        assert_eq!(opts.term, "vt100");
        assert_eq!(opts.env, pairs(&[("LANG", "C.UTF-8"), ("TZ", "UTC")]));
        let opts = ShellOptions::default().with_env(pairs(&[("TERM", "")]));
        assert_eq!(opts.term, "xterm-256color");
        assert_eq!(opts.env, pairs(&[("LANG", "C.UTF-8")]));
    }

    #[test]
    fn output_buffer_preserves_order_and_chunks_below_limit() {
        let mut buf = OutputBuffer::new(8, 32);
        buf.push(b"hello");
        assert!(!buf.has_full_chunk());
        buf.push(b" world!!");
        assert!(buf.has_full_chunk());
        assert_eq!(buf.pop_chunk().as_deref(), Some(&b"hello wo"[..]));
        assert_eq!(buf.pop_chunk().as_deref(), Some(&b"rld!!"[..]));
        assert_eq!(buf.pop_chunk(), None);
    }

    #[test]
    fn output_buffer_bounds_memory_and_keeps_newest_tail() {
        let mut buf = OutputBuffer::new(8, 16);
        buf.push(b"01234567");
        buf.push(b"89abcdef");
        buf.push(b"GHIJKLMN");
        buf.push(b"OPQRSTUV");
        assert!(buf.len() <= 16);
        let mut out = Vec::new();
        while let Some(chunk) = buf.pop_chunk() {
            assert!(chunk.len() <= 8);
            out.extend_from_slice(&chunk);
        }
        assert_eq!(out, b"GHIJKLMNOPQRSTUV");
    }

    #[test]
    fn output_buffer_skips_orphaned_utf8_continuation_bytes_after_drop() {
        // "日" is 3 UTF-8 bytes (E6 97 A5). Evicting a prefix that splits it leaves continuation
        // bytes at the front, which pop_chunk skips so the stream resumes on a clean boundary.
        let mut buf = OutputBuffer::new(4, 8);
        buf.push("aa日bb".as_bytes());
        buf.push(b"cccc");
        let mut out = Vec::new();
        while let Some(chunk) = buf.pop_chunk() {
            out.extend_from_slice(&chunk);
        }
        assert_eq!(out, b"bbcccc");
    }
}
