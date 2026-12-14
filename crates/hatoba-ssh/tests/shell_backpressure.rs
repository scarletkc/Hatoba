//! In-process russh server tests for shell output backpressure on a shared SSH connection.

mod common;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use common::Verifier;
use hatoba_ssh::{AuthMethod, ConnectConfig, ShellEvent, ShellOptions, connect};
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{Auth, ChannelOpenHandle, Config, Handler, Msg, Session};
use russh::{Channel, ChannelId, Disconnect, MethodKind, MethodSet, Pty};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const FLOOD_CHUNK: usize = 16 * 1024;
const END_MARKER: &[u8] = b"END-OF-FLOOD\n";

#[derive(Clone)]
enum FloodMode {
    Finite {
        total_bytes: usize,
        done: Arc<Notify>,
        /// Ends the connection after the output, as a server that goes away.
        disconnect: bool,
    },
    Continuous {
        stop: CancellationToken,
    },
}

struct FloodHandler {
    mode: FloodMode,
    shells_opened: AtomicUsize,
    echo_channels: HashSet<ChannelId>,
}

impl Handler for FloodHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let index = self.shells_opened.fetch_add(1, Ordering::SeqCst);
        if index > 0 {
            self.echo_channels.insert(channel);
            return Ok(());
        }

        let handle = session.handle();
        let mode = self.mode.clone();
        tokio::spawn(async move {
            let chunk = Bytes::from(vec![b'y'; FLOOD_CHUNK]);
            match mode {
                FloodMode::Finite {
                    total_bytes,
                    done,
                    disconnect,
                } => {
                    let mut sent = 0usize;
                    while sent < total_bytes {
                        let take = (total_bytes - sent).min(chunk.len());
                        if handle.data(channel, chunk.slice(..take)).await.is_err() {
                            break;
                        }
                        sent += take;
                    }
                    let _ = handle.data(channel, Bytes::from_static(END_MARKER)).await;
                    if disconnect {
                        let _ = handle
                            .disconnect(Disconnect::ByApplication, "going away".into(), "".into())
                            .await;
                    }
                    done.notify_waiters();
                }
                FloodMode::Continuous { stop } => {
                    while !stop.is_cancelled() {
                        if handle.data(channel, chunk.clone()).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let mut reply = Vec::with_capacity(5 + data.len());
        reply.extend_from_slice(b"EXEC:");
        reply.extend_from_slice(data);
        session.data(channel, reply)?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.echo_channels.contains(&channel) {
            let mut reply = Vec::with_capacity(5 + data.len());
            reply.extend_from_slice(b"ECHO:");
            reply.extend_from_slice(data);
            session.data(channel, reply)?;
        }
        Ok(())
    }
}

async fn start_server(mode: FloodMode) -> u16 {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let config = Arc::new(Config {
        keys: vec![key],
        methods: MethodSet::from(&[MethodKind::None][..]),
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Config::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let config = Arc::clone(&config);
            let mode = mode.clone();
            tokio::spawn(async move {
                let handler = FloodHandler {
                    mode,
                    shells_opened: AtomicUsize::new(0),
                    echo_channels: HashSet::new(),
                };
                if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    port
}

fn client_config(port: u16) -> ConnectConfig {
    let mut cfg = ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None);
    cfg.connect_timeout = Duration::from_secs(5);
    cfg
}

#[tokio::test]
async fn stalled_shell_keeps_backlog_bounded_without_freezing_shared_connection() {
    const TOTAL: usize = 16 * 1024 * 1024;
    let done = Arc::new(Notify::new());
    let done_wait = done.notified();
    tokio::pin!(done_wait);
    done_wait.as_mut().enable();

    let port = start_server(FloodMode::Finite {
        total_bytes: TOTAL,
        done: Arc::clone(&done),
        disconnect: false,
    })
    .await;
    let session = connect(client_config(port), Verifier::accepting())
        .await
        .expect("connect");

    let (shell1, mut rx1) = session
        .open_shell(ShellOptions::default())
        .await
        .expect("open shell 1");

    // Never read rx1: wait until the server has pushed all 16 MiB onto the stalled shell.
    tokio::time::timeout(Duration::from_secs(15), done_wait)
        .await
        .expect("stalled shell must keep draining russh instead of blocking the server");

    assert!(!rx1.is_empty(), "stalled channel should have queued data");

    // While shell 1 is completely stalled, exec and a second shell on the same SSH connection
    // must keep working without freezing.
    let (status, out) = tokio::time::timeout(Duration::from_secs(5), session.exec("ping", None))
        .await
        .expect("exec must not freeze behind a stalled shell")
        .expect("exec ok");
    assert_eq!(status, 0);
    assert_eq!(out, b"EXEC:ping");

    let open2 = session.open_shell(ShellOptions::default());
    let (shell2, mut rx2) = tokio::time::timeout(Duration::from_secs(5), open2)
        .await
        .expect("second shell must open on shared connection")
        .expect("open shell 2");
    shell2
        .write(b"hello".to_vec())
        .await
        .expect("write shell 2");
    let mut echo = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !echo.windows(10).any(|w| w == b"ECHO:hello") {
            match rx2.recv().await {
                Some(ShellEvent::Data(d)) => echo.extend_from_slice(&d),
                other => panic!("unexpected shell2 event: {other:?}"),
            }
        }
    })
    .await
    .expect("second shell must echo while first shell is stalled");
    shell2.close().await;

    // Drain the stalled shell and confirm memory stayed bounded while keeping the newest tail.
    let mut received = 0usize;
    let mut skipped = 0u64;
    let mut tail = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx1.recv().await {
                Some(ShellEvent::Data(d)) => {
                    assert!(d.len() <= 32 * 1024);
                    received += d.len();
                    tail.extend_from_slice(&d);
                    if tail.windows(END_MARKER.len()).any(|w| w == END_MARKER) {
                        break;
                    }
                    if tail.len() > 256 {
                        tail.drain(..tail.len() - 256);
                    }
                }
                Some(ShellEvent::Skipped(n)) => skipped += n,
                other => panic!("unexpected shell1 event: {other:?}"),
            }
        }
    })
    .await
    .expect("trailing marker must survive overflow");

    // 4 MiB buffer + 16 * 32 KiB event channel, well below the 16 MiB sent.
    let max_expected = 4 * 1024 * 1024 + 16 * 32 * 1024 + 64 * 1024;
    assert!(
        received <= max_expected,
        "backlog exceeded bound: received {received} > {max_expected}"
    );
    assert_eq!(
        received as u64 + skipped,
        (TOTAL + END_MARKER.len()) as u64,
        "every byte is delivered or counted as skipped"
    );

    shell1.close().await;
    session.disconnect().await;
}

#[tokio::test]
async fn active_shell_receives_multi_megabyte_output_complete() {
    const TOTAL: usize = 8 * 1024 * 1024;
    let port = start_server(FloodMode::Finite {
        total_bytes: TOTAL,
        done: Arc::new(Notify::new()),
        disconnect: false,
    })
    .await;
    let session = connect(client_config(port), Verifier::accepting())
        .await
        .expect("connect");
    let (shell, mut rx) = session
        .open_shell(ShellOptions::default())
        .await
        .expect("open shell");

    let mut received = 0usize;
    let mut tail = Vec::new();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match rx.recv().await {
                Some(ShellEvent::Data(d)) => {
                    assert!(d.len() <= 32 * 1024);
                    received += d.len();
                    tail.extend_from_slice(&d);
                    if tail.windows(END_MARKER.len()).any(|w| w == END_MARKER) {
                        break;
                    }
                    if tail.len() > 256 {
                        tail.drain(..tail.len() - 256);
                    }
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
    })
    .await
    .expect("all output should arrive");

    assert_eq!(received, TOTAL + END_MARKER.len());
    shell.close().await;
    session.disconnect().await;
}

#[tokio::test]
async fn output_retained_when_the_server_goes_away_arrives_before_the_end() {
    const TOTAL: usize = 2 * 1024 * 1024;
    let done = Arc::new(Notify::new());
    let done_wait = done.notified();
    tokio::pin!(done_wait);
    done_wait.as_mut().enable();
    let port = start_server(FloodMode::Finite {
        total_bytes: TOTAL,
        done: Arc::clone(&done),
        disconnect: true,
    })
    .await;
    let session = connect(client_config(port), Verifier::accepting())
        .await
        .expect("connect");
    let (_shell, mut rx) = session
        .open_shell(ShellOptions::default())
        .await
        .expect("open shell");

    // The consumer reads nothing until the connection is gone.
    tokio::time::timeout(Duration::from_secs(10), done_wait)
        .await
        .expect("the server sends its output");
    tokio::time::timeout(Duration::from_secs(10), session.closed())
        .await
        .expect("the connection ends");

    let mut received = 0usize;
    let end = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await {
                Some(ShellEvent::Data(d)) => received += d.len(),
                Some(other) => return other,
                None => panic!("the shell's events ended without a last event"),
            }
        }
    })
    .await
    .expect("the retained output arrives");
    assert_eq!(received, TOTAL + END_MARKER.len(), "then {end:?}");
    assert!(
        matches!(end, ShellEvent::Closed { .. } | ShellEvent::Error(_)),
        "{end:?}"
    );
    assert!(rx.recv().await.is_none());
}

#[tokio::test]
async fn each_gap_in_a_flood_is_reported_once_before_the_output_after_it() {
    let stop = CancellationToken::new();
    let port = start_server(FloodMode::Continuous { stop: stop.clone() }).await;
    let session = connect(client_config(port), Verifier::accepting())
        .await
        .expect("connect");
    let (shell, mut rx) = session
        .open_shell(ShellOptions::default())
        .await
        .expect("open shell");

    // A consumer slower than the flood, as a tab that falls behind. Every run of output between
    // two gaps is at least the half of the shell's 4 MiB buffer that is never dropped.
    const RUN: usize = 2 * 1024 * 1024;
    let mut gaps = 0;
    let mut run = 0usize;
    let mut after_gap = false;
    let started = std::time::Instant::now();
    while gaps < 3 {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "only {gaps} gaps in a minute of output"
        );
        let event = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("events keep coming")
            .expect("the shell stays open");
        match event {
            ShellEvent::Skipped(n) => {
                assert!(n > 0);
                assert!(!after_gap, "a gap reported twice, with no output between");
                assert!(run >= RUN, "only {run} bytes since the last gap");
                after_gap = true;
                gaps += 1;
                run = 0;
            }
            ShellEvent::Data(d) => {
                after_gap = false;
                run += d.len();
            }
            other => panic!("unexpected event: {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    stop.cancel();
    shell.close().await;
    session.disconnect().await;
}

#[tokio::test]
async fn closing_stalled_shell_terminates_cleanly_while_flooding() {
    let stop = CancellationToken::new();
    let port = start_server(FloodMode::Continuous { stop: stop.clone() }).await;
    let session = connect(client_config(port), Verifier::accepting())
        .await
        .expect("connect");
    let (shell, rx) = session
        .open_shell(ShellOptions::default())
        .await
        .expect("open shell");

    // Let the consumer channel fill completely while unread.
    tokio::time::timeout(Duration::from_secs(5), async {
        while rx.len() < 16 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("channel should fill");

    // Closing the stalled shell must return promptly and leave the shared session healthy.
    tokio::time::timeout(Duration::from_secs(5), shell.close())
        .await
        .expect("shell close must not hang");
    drop(rx);

    let after = session.exec("after-close", None);
    let (status, out) = tokio::time::timeout(Duration::from_secs(5), after)
        .await
        .expect("exec after closing stalled shell must succeed")
        .expect("exec ok");
    assert_eq!(status, 0);
    assert_eq!(out, b"EXEC:after-close");

    stop.cancel();
    session.disconnect().await;
}
