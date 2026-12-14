use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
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
/// Output kept per shell while a tab's consumer falls behind. Draining the channel continuously
/// prevents a stalled tab from blocking russh's shared connection event loop.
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
    /// This many bytes of output were dropped here because the consumer fell behind. The `Data`
    /// after it starts where a terminal's parser is back in its ground state.
    Skipped(u64),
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
    if let Err(e) = send_and_confirm(&mut channel, &opts).await {
        // Close the channel on failure: if pty was refused after shell was already pipelined,
        // leaving the channel open could keep a server-side shell running.
        let _ = channel.close().await;
        return Err(e);
    }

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

async fn send_and_confirm(channel: &mut Channel<Msg>, opts: &ShellOptions) -> Result<(), SshError> {
    // Pipeline pty, env, and shell without waiting for the pty reply in between, matching OpenSSH.
    // RFC 4254 §5.4 guarantees replies arrive in request order (`env` asks for none).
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

    for (name, value) in &opts.env {
        // No reply requested: a refusal is not an error.
        if let Err(e) = channel.set_env(false, name.as_str(), value.as_str()).await {
            tracing::debug!("env request failed: {e}");
        }
    }

    channel.request_shell(true).await.map_err(SshError::from)?;

    wait_request_reply(channel, "pty").await?;
    wait_request_reply(channel, "shell").await?;
    Ok(())
}

/// How a terminal's parser reads the next byte, as far as it decides whether that byte prints as
/// text. Output that resumes after a drop must not start with the rest of a cut escape sequence,
/// string or character, which the terminal would print.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Parser {
    #[default]
    Ground,
    /// Inside a UTF-8 character, with this many continuation bytes to come.
    Utf8(u8),
    Escape,
    Csi,
    /// BEL or ST ends an OSC string.
    Osc,
    /// Only ST ends a DCS, SOS, PM or APC string.
    Str,
}

impl Parser {
    fn step(self, b: u8) -> Self {
        match (self, b) {
            // CAN and SUB abort any sequence; ESC starts one anywhere, also ST inside a string.
            (_, 0x18 | 0x1a) => Self::Ground,
            (_, 0x1b) => Self::Escape,
            (Self::Utf8(n), 0x80..=0xbf) => {
                if n > 1 {
                    Self::Utf8(n - 1)
                } else {
                    Self::Ground
                }
            }
            (Self::Ground | Self::Utf8(_), _) => match b {
                0xc0..=0xdf => Self::Utf8(1),
                0xe0..=0xef => Self::Utf8(2),
                0xf0..=0xf7 => Self::Utf8(3),
                _ => Self::Ground,
            },
            (Self::Escape, b'[') => Self::Csi,
            (Self::Escape, b']') => Self::Osc,
            (Self::Escape, b'P' | b'X' | b'^' | b'_') => Self::Str,
            // C0 controls run without ending the sequence, and intermediates continue it.
            (Self::Escape, 0x00..=0x2f) => Self::Escape,
            (Self::Escape, _) | (Self::Csi, 0x40..=0x7e) | (Self::Osc, 0x07) => Self::Ground,
            (Self::Csi | Self::Osc | Self::Str, _) => self,
        }
    }

    fn read(self, bytes: &[u8]) -> Self {
        bytes.iter().fold(self, |p, &b| p.step(b))
    }
}

/// Output in order, in chunks of up to the flush size.
#[derive(Default)]
struct Segment {
    chunks: VecDeque<Bytes>,
    open: BytesMut,
    len: usize,
}

impl Segment {
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn push(&mut self, data: &[u8], chunk: usize) {
        self.open.extend_from_slice(data);
        self.len += data.len();
        while self.open.len() >= chunk {
            self.chunks.push_back(self.open.split_to(chunk).freeze());
        }
    }

    /// Takes up to `n` bytes from the front, at most one chunk.
    fn take(&mut self, n: usize) -> Bytes {
        let out = match self.chunks.front_mut() {
            Some(front) if front.len() <= n => self.chunks.pop_front().unwrap_or_default(),
            Some(front) => front.split_to(n),
            None => {
                let n = n.min(self.open.len());
                self.open.split_to(n).freeze()
            }
        };
        self.len -= out.len();
        out
    }

    fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        let chunks = self.chunks.iter().map(|c| &c[..]);
        chunks
            .chain(std::iter::once(&self.open[..]))
            .flat_map(|part| part.iter().copied())
    }
}

/// What a shell's consumer has not taken yet, within `max_bytes`. The front half is contiguous
/// with what was delivered and is never dropped; the back half holds the newest output and drops
/// its own oldest bytes when full. So a consumer that falls behind gets long runs of output with
/// one gap between them, instead of a gap after every chunk it takes, and still gets the output
/// that came last (a prompt after a flood).
struct OutputBuffer {
    front: Segment,
    back: Segment,
    flush_bytes: usize,
    front_max: usize,
    back_max: usize,
    /// The parser's state at the front of `front`, after every byte delivered.
    parser: Parser,
    /// The parser's state after the last byte the back dropped.
    gap_parser: Parser,
    /// Bytes dropped between the front and the back.
    skipped: u64,
}

impl OutputBuffer {
    fn new(flush_bytes: usize, max_bytes: usize) -> Self {
        let flush_bytes = flush_bytes.max(1);
        let max_bytes = max_bytes.max(2 * flush_bytes);
        Self {
            front: Segment::default(),
            back: Segment::default(),
            flush_bytes,
            front_max: max_bytes / 2,
            back_max: max_bytes - max_bytes / 2,
            parser: Parser::Ground,
            gap_parser: Parser::Ground,
            skipped: 0,
        }
    }

    fn len(&self) -> usize {
        self.front.len + self.back.len
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The gap is reported, with the output after it, once the front has been delivered.
    fn gap_is_next(&self) -> bool {
        self.skipped > 0 && self.front.is_empty() && !self.back.is_empty()
    }

    fn has_full_chunk(&self) -> bool {
        let next = if self.front.is_empty() {
            &self.back
        } else {
            &self.front
        };
        next.len >= self.flush_bytes || self.gap_is_next()
    }

    fn push(&mut self, mut data: &[u8]) {
        if self.back.is_empty() && self.skipped == 0 {
            let room = self
                .front_max
                .saturating_sub(self.front.len)
                .min(data.len());
            self.front.push(&data[..room], self.flush_bytes);
            data = &data[room..];
        }
        if data.is_empty() {
            return;
        }
        self.back.push(data, self.flush_bytes);
        let mut excess = self.back.len.saturating_sub(self.back_max);
        if excess > 0 && self.skipped == 0 {
            self.gap_parser = self.front.bytes().fold(self.parser, Parser::step);
        }
        while excess > 0 {
            let dropped = self.back.take(excess);
            self.gap_parser = self.gap_parser.read(&dropped);
            self.skipped += dropped.len() as u64;
            excess -= dropped.len();
        }
    }

    /// The front's output; then, after a drop, a `Skipped` with every byte dropped since, once
    /// the parser is back in its ground state, and the output of what was the back.
    fn next_event(&mut self) -> Option<ShellEvent> {
        if self.front.is_empty() {
            if self.back.is_empty() {
                return None;
            }
            self.front = std::mem::take(&mut self.back);
            if self.skipped > 0 {
                self.parser = self.gap_parser;
                self.resync();
                if self.parser != Parser::Ground {
                    // The front is gone too: the gap goes on into what comes next.
                    self.gap_parser = self.parser;
                    return None;
                }
                return Some(ShellEvent::Skipped(std::mem::take(&mut self.skipped)));
            }
        }
        let chunk = self.front.take(self.flush_bytes);
        self.parser = self.parser.read(&chunk);
        Some(ShellEvent::Data(chunk))
    }

    /// A drop not reported yet when the stream ends inside a string that a drop cut.
    fn unreported_skip(&mut self) -> Option<ShellEvent> {
        (self.skipped > 0).then(|| ShellEvent::Skipped(std::mem::take(&mut self.skipped)))
    }

    /// Drops the rest of the sequence or character that a drop cut from the front, up to where
    /// the parser is back in its ground state, and counts it as skipped.
    fn resync(&mut self) {
        let mut parser = self.parser;
        let mut n = 0usize;
        for b in self.front.bytes() {
            if parser == Parser::Ground {
                break;
            }
            // A character cut short ends at the next byte that is not a continuation.
            if matches!(parser, Parser::Utf8(_)) && b & 0xc0 != 0x80 {
                parser = Parser::Ground;
                break;
            }
            parser = parser.step(b);
            n += 1;
        }
        self.parser = parser;
        self.skipped += n as u64;
        while n > 0 {
            n -= self.front.take(n).len();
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
        // A gap goes with the output that resumes after it: a drop between the two would report
        // another gap at the same place.
        let events = if backlog.gap_is_next() { 2 } else { 1 };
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
            permits = tx.reserve_many(events), if can_send => match permits {
                Ok(permits) => {
                    for permit in permits {
                        let Some(event) = backlog.next_event() else {
                            break;
                        };
                        permit.send(event);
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
        while let Some(event) = backlog.next_event().or_else(|| backlog.unreported_skip()) {
            tokio::select! {
                biased;
                () = inner.cancel.cancelled() => {
                    local_close = true;
                    break;
                }
                res = tx.send(event) => {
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

    /// The events the buffer gives until it is empty: data as one string, with `[n]` where `n`
    /// bytes were skipped.
    fn drain(buf: &mut OutputBuffer) -> String {
        let mut out = String::new();
        while let Some(event) = buf.next_event() {
            match event {
                ShellEvent::Data(d) => out.push_str(&String::from_utf8_lossy(&d)),
                ShellEvent::Skipped(n) => out.push_str(&format!("[{n}]")),
                other => panic!("unexpected {other:?}"),
            }
        }
        out
    }

    #[test]
    fn output_buffer_preserves_order_and_chunks_below_limit() {
        let mut buf = OutputBuffer::new(8, 32);
        buf.push(b"hello");
        assert!(!buf.has_full_chunk());
        buf.push(b" world!!");
        assert!(buf.has_full_chunk());
        assert!(matches!(buf.next_event(), Some(ShellEvent::Data(d)) if d == "hello wo"));
        assert!(matches!(buf.next_event(), Some(ShellEvent::Data(d)) if d == "rld!!"));
        assert!(buf.next_event().is_none());
    }

    #[test]
    fn a_burst_up_to_the_limit_loses_nothing() {
        let mut buf = OutputBuffer::new(4, 16);
        for piece in [&b"0123456"[..], b"789abc", b"def"] {
            buf.push(piece);
        }
        assert_eq!(buf.len(), 16);
        assert_eq!(drain(&mut buf), "0123456789abcdef");
    }

    #[test]
    fn output_buffer_keeps_the_next_and_the_newest_output() {
        let mut buf = OutputBuffer::new(8, 16);
        buf.push(b"01234567");
        buf.push(b"89abcdef");
        buf.push(b"GHIJKLMN");
        buf.push(b"OPQRSTUV");
        assert!(buf.len() <= 16);
        assert_eq!(drain(&mut buf), "01234567[16]OPQRSTUV");
    }

    #[test]
    fn drops_add_up_until_output_resumes() {
        let mut buf = OutputBuffer::new(4, 8);
        buf.push(b"aaaaaaaa");
        buf.push(b"bbbb");
        buf.push(b"cccc");
        buf.push(b"dd");
        buf.push(b"dd");
        assert_eq!(drain(&mut buf), "aaaa[12]dddd");
        // A drop after the output resumed counts from zero.
        buf.push(b"eeeeeeee");
        buf.push(b"ffff");
        assert_eq!(drain(&mut buf), "eeee[4]ffff");
    }

    #[test]
    fn a_flood_gives_long_runs_between_gaps_and_ends_with_its_last_output() {
        const FRONT: usize = 64;
        let mut buf = OutputBuffer::new(4, 2 * FRONT);
        let (mut produced, mut delivered, mut skipped) = (0u64, 0u64, 0u64);
        let mut runs = Vec::new();
        let mut run = 0usize;
        let mut take = |buf: &mut OutputBuffer, runs: &mut Vec<usize>| {
            match buf.next_event() {
                Some(ShellEvent::Data(d)) => {
                    delivered += d.len() as u64;
                    run += d.len();
                }
                Some(ShellEvent::Skipped(n)) => {
                    skipped += n;
                    runs.push(std::mem::take(&mut run));
                }
                Some(other) => panic!("unexpected {other:?}"),
                None => return false,
            }
            true
        };
        // The consumer takes one chunk for every five that come.
        for i in 0..5_000usize {
            buf.push(format!("{:03}\n", i % 1000).as_bytes());
            produced += 4;
            if i % 5 == 0 {
                take(&mut buf, &mut runs);
            }
        }
        buf.push(b"$ ");
        produced += 2;
        let mut last = Vec::new();
        while let Some(event) = buf.next_event() {
            match event {
                ShellEvent::Data(d) => {
                    delivered += d.len() as u64;
                    last.extend_from_slice(&d);
                }
                ShellEvent::Skipped(n) => {
                    skipped += n;
                    last.clear();
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(runs.len() > 10, "the consumer fell behind: {runs:?}");
        assert!(runs.iter().all(|&r| r >= FRONT), "{runs:?}");
        assert_eq!(delivered + skipped, produced);
        assert!(
            last.ends_with(b"\n$ "),
            "{:?}",
            String::from_utf8_lossy(&last)
        );
    }

    /// The output that resumes when a front ending in `front_end` was delivered and then the
    /// first `cut` bytes of `stream` were dropped, with the bytes skipped. The frontend's parser
    /// tests (`skipped.test.ts`) feed xterm the same streams.
    fn resume_after_gap(front_end: &[u8], stream: &[u8], cut: usize) -> (u64, Vec<u8>) {
        let back = stream.len() - cut;
        let mut front = vec![b'.'; back - front_end.len()];
        front.extend_from_slice(front_end);
        let mut buf = OutputBuffer::new(1, 2 * back);
        buf.push(&front);
        buf.push(stream);
        let mut delivered = Vec::new();
        let skipped = loop {
            match buf.next_event() {
                Some(ShellEvent::Data(d)) => delivered.extend_from_slice(&d),
                Some(ShellEvent::Skipped(n)) => break n,
                other => panic!("the drop is reported after the front: {other:?}"),
            }
        };
        assert_eq!(delivered, front);
        let mut out = Vec::new();
        while let Some(event) = buf.next_event() {
            let ShellEvent::Data(d) = event else {
                panic!("unexpected {event:?}");
            };
            out.extend_from_slice(&d);
        }
        (skipped, out)
    }

    #[test]
    fn output_resumes_after_a_cut_escape_sequence() {
        let resume = |stream: &[u8], cut| resume_after_gap(b"", stream, cut);
        assert_eq!(resume(b"\x1b[?1049hline\r\n", 5), (8, b"line\r\n".to_vec()));
        assert_eq!(
            resume(b"\x1b]0;my title\x07line\r\n", 6),
            (13, b"line\r\n".to_vec())
        );
        assert_eq!(resume(b"\x1b]0;t\x1b\\line", 3), (7, b"line".to_vec()));
        assert_eq!(
            resume(b"\x1bP1;2|data\x07more\x1b\\line", 4),
            (17, b"line".to_vec())
        );
    }

    #[test]
    fn output_resumes_after_a_sequence_the_front_began() {
        assert_eq!(
            resume_after_gap(b"\x1b[?10", b"49hline\r\n", 1),
            (3, b"line\r\n".to_vec())
        );
        assert_eq!(
            resume_after_gap(b"\x1b]0;my", b" title\x07line\r\n", 2),
            (7, b"line\r\n".to_vec())
        );
        // 日 is E6 97 A5.
        assert_eq!(
            resume_after_gap(b"\xe6", b"\x97\xa5\xe6\x9c\xac\r\n", 1),
            (2, "本\r\n".as_bytes().to_vec())
        );
    }

    #[test]
    fn output_resumes_after_a_cut_character() {
        // 日 is E6 97 A5.
        assert_eq!(
            resume_after_gap(b"", "日本\r\n".as_bytes(), 1),
            (3, "本\r\n".as_bytes().to_vec())
        );
        assert_eq!(resume_after_gap(b"", b"abcdef", 2), (2, b"cdef".to_vec()));
    }

    #[test]
    fn output_resumes_where_a_cut_string_ends_in_later_output() {
        let mut buf = OutputBuffer::new(1, 8);
        buf.push(b"xxxx");
        buf.push(b"\x1b]0;aaaa");
        assert_eq!(drain(&mut buf), "xxxx");
        assert!(buf.is_empty());
        buf.push(b"\x07ok");
        assert_eq!(drain(&mut buf), "[9]ok");
        // A stream that ends inside the string still reports what it skipped.
        buf.push(b"\x1b]0;bbbbb");
        assert_eq!(drain(&mut buf), "\x1b]0;");
        assert!(matches!(
            buf.unreported_skip(),
            Some(ShellEvent::Skipped(5))
        ));
        assert!(buf.unreported_skip().is_none());
    }
}
