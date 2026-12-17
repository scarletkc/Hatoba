//! Output is batched as SSH output is batched, every 8 ms or once 32 KB have built up, into a
//! bounded channel. When the WebView falls behind, the channel fills and the server is no longer
//! read, so about 4 MB is held at most. Writes go out on a task of their own, so a server that
//! stops reading never stalls the output; once 1 MB of the client's own protocol replies waits for
//! such a server, the connection closes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::codec::Telnet;
use crate::error::TelnetError;
use crate::line::LineDiscipline;
use crate::login::{AutoLogin, LOGIN_WINDOW, LastLine};

const FLUSH_INTERVAL: Duration = Duration::from_millis(8);
const FLUSH_BYTES: usize = 32 * 1024;
const EVENT_CAPACITY: usize = 128;
/// A server that keeps sending option offers while it reads nothing would otherwise grow them
/// without end. The user's input does not count: a large paste waits as long as it needs.
const OUT_LIMIT: usize = 1024 * 1024;
const CLOSE_DRAIN: Duration = Duration::from_millis(250);
const STALLED: &str = "The server stopped reading what Hatoba sends.";

#[derive(Debug)]
pub enum TelnetEvent {
    Data(Bytes),
    /// Always the last event.
    Closed {
        error: Option<String>,
    },
}

enum Command {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    StopLogin,
    Close,
}

pub struct TelnetSession {
    commands: mpsc::UnboundedSender<Command>,
    /// Set by [`stop_login`](Self::stop_login). The task reads it before it types, so output
    /// it reads after the stop gets nothing typed, even before the command arrives.
    login_stopped: Arc<AtomicBool>,
}

impl TelnetSession {
    pub fn start<S>(
        stream: S,
        cols: u16,
        rows: u16,
        negotiate: bool,
        login: AutoLogin,
    ) -> (Arc<Self>, mpsc::Receiver<TelnetEvent>)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (commands, commands_rx) = mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::channel(EVENT_CAPACITY);
        let login_stopped = Arc::new(AtomicBool::new(false));
        tokio::spawn(run(
            stream,
            cols,
            rows,
            negotiate,
            login,
            login_stopped.clone(),
            commands_rx,
            events_tx,
        ));
        (
            Arc::new(Self {
                commands,
                login_stopped,
            }),
            events_rx,
        )
    }

    pub fn write(&self, data: Vec<u8>) -> Result<(), TelnetError> {
        if data.is_empty() {
            return Ok(());
        }
        self.commands
            .send(Command::Input(data))
            .map_err(|_| TelnetError::Closed)
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.commands.send(Command::Resize { cols, rows });
    }

    /// Stops typing the saved login and wipes it, as when the vault locks; the connection stays.
    pub fn stop_login(&self) {
        self.login_stopped.store(true, Ordering::SeqCst);
        // The command wipes the credentials, also while the server sends nothing.
        let _ = self.commands.send(Command::StopLogin);
    }

    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }
}

impl Drop for TelnetSession {
    fn drop(&mut self) {
        self.close();
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "what `TelnetSession::start` takes, with the session's channels"
)]
async fn run<S>(
    stream: S,
    cols: u16,
    rows: u16,
    negotiate: bool,
    mut login: AutoLogin,
    login_stopped: Arc<AtomicBool>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::Sender<TelnetEvent>,
) where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut reader, writer) = tokio::io::split(stream);
    let (tx, out_rx) = mpsc::unbounded_channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let out = Outbox {
        tx,
        queued: queued.clone(),
    };
    let mut write_task = tokio::spawn(write_loop(writer, out_rx, queued));

    let mut telnet = Telnet::new(cols, rows);
    if negotiate {
        out.send(telnet.start());
    }
    let mut line = LineDiscipline::default();
    // Where the output stands, so the client's own echo never shows a password: once a line meets
    // a password prompt, even one that came after its first keys, it stays hidden until Enter,
    // whatever the server prints meanwhile.
    let mut screen = LastLine::default();
    let mut hidden = false;
    let login_until = Instant::now() + LOGIN_WINDOW;

    let mut buf = vec![0u8; 16 * 1024];
    let mut pending = BytesMut::new();
    let mut flush_at: Option<Instant> = None;
    let mut writer_done = false;
    let error = loop {
        let can_send = pending.len() >= FLUSH_BYTES || (!pending.is_empty() && flush_at.is_none());
        let wait_flush = !can_send && !pending.is_empty() && flush_at.is_some();
        // Pause socket reads once one batch waits on a full event channel, while keeping
        // `commands` live so Ctrl+C, resize, lock and close still run immediately.
        let can_read = pending.len() < FLUSH_BYTES;
        tokio::select! {
            permit = events.reserve(), if can_send => match permit {
                Ok(permit) => {
                    let n = pending.len().min(FLUSH_BYTES);
                    let chunk = pending.split_to(n).freeze();
                    permit.send(TelnetEvent::Data(chunk));
                    flush_at = Some(Instant::now() + FLUSH_INTERVAL);
                }
                Err(_) => {
                    write_task.abort();
                    return;
                }
            },
            () = sleep_until(flush_at), if wait_flush => {
                flush_at = None;
            }
            read = reader.read(&mut buf), if can_read => match read {
                Ok(0) => break None,
                Ok(n) => {
                    let received = telnet.receive(&buf[..n]);
                    if !out.reply(received.reply) {
                        break Some(STALLED.to_owned());
                    }
                    if telnet.server_echoes() || telnet.server_suppresses_go_ahead() {
                        out.send(telnet.encode(&line.flush()));
                    }
                    screen.push(&received.data);
                    if Instant::now() >= login_until || login_stopped.load(Ordering::SeqCst) {
                        login.stop();
                    }
                    if let Some(answer) = login.output(&received.data) {
                        out.send(telnet.encode(answer.as_bytes()));
                    }
                    queue_output(&mut pending, &mut flush_at, &received.data);
                }
                Err(e) => break Some(e.to_string()),
            },
            command = commands.recv() => match command {
                Some(Command::Input(data)) => {
                    login.typed(&data);
                    let echo = !telnet.server_echoes();
                    let edit = echo && !telnet.server_suppresses_go_ahead();
                    for piece in data.split_inclusive(|&b| b == b'\r' || b == b'\n') {
                        hidden |= screen.asks_password();
                        let typed = line.input(piece, echo && !hidden, edit);
                        out.send(telnet.encode(&typed.send));
                        queue_output(&mut pending, &mut flush_at, &typed.echo);
                        if piece.ends_with(b"\r") || piece.ends_with(b"\n") {
                            hidden = false;
                            screen.clear();
                        }
                    }
                }
                Some(Command::Resize { cols, rows }) => out.send(telnet.resize(cols, rows)),
                Some(Command::StopLogin) => login.stop(),
                Some(Command::Close) | None => break None,
            },
            written = &mut write_task => {
                writer_done = true;
                break match written {
                    Ok(Err(e)) => Some(e.to_string()),
                    _ => None,
                };
            }
        }
    };
    drop(out);
    if !writer_done {
        if error.is_none() {
            if tokio::time::timeout(CLOSE_DRAIN, &mut write_task)
                .await
                .is_err()
            {
                write_task.abort();
            }
        } else {
            write_task.abort();
        }
    }
    send_pending(&mut pending, &events).await;
    let _ = events.send(TelnetEvent::Closed { error }).await;
}

type Outgoing = (Vec<u8>, bool);

struct Outbox {
    tx: mpsc::UnboundedSender<Outgoing>,
    queued: Arc<AtomicUsize>,
}

impl Outbox {
    fn send(&self, data: Vec<u8>) {
        if !data.is_empty() {
            let _ = self.tx.send((data, false));
        }
    }

    fn reply(&self, data: Vec<u8>) -> bool {
        if data.is_empty() {
            return true;
        }
        if self.queued.fetch_add(data.len(), Ordering::SeqCst) + data.len() > OUT_LIMIT {
            return false;
        }
        let _ = self.tx.send((data, true));
        true
    }
}

async fn write_loop<W: AsyncWrite>(
    writer: W,
    mut out: mpsc::UnboundedReceiver<Outgoing>,
    queued: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let mut writer = std::pin::pin!(writer);
    while let Some((data, reply)) = out.recv().await {
        writer.write_all(&data).await?;
        writer.flush().await?;
        if reply {
            queued.fetch_sub(data.len(), Ordering::SeqCst);
        }
    }
    let _ = writer.shutdown().await;
    Ok(())
}

fn queue_output(pending: &mut BytesMut, flush_at: &mut Option<Instant>, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    if flush_at.is_some_and(|deadline| Instant::now() >= deadline) {
        *flush_at = None;
    }
    pending.extend_from_slice(data);
}

async fn send_pending(pending: &mut BytesMut, events: &mpsc::Sender<TelnetEvent>) -> bool {
    while !pending.is_empty() {
        let n = pending.len().min(FLUSH_BYTES);
        let chunk = pending.split_to(n).freeze();
        if events.send(TelnetEvent::Data(chunk)).await.is_err() {
            return false;
        }
    }
    true
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    use super::*;

    async fn read_some(server: &mut tokio::io::DuplexStream) -> Vec<u8> {
        let mut buf = vec![0u8; 1024];
        let n = tokio::time::timeout(Duration::from_secs(5), server.read(&mut buf))
            .await
            .expect("the client wrote nothing")
            .unwrap();
        buf.truncate(n);
        buf
    }

    async fn next_data(events: &mut mpsc::Receiver<TelnetEvent>) -> Vec<u8> {
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(TelnetEvent::Data(data))) => data.to_vec(),
            other => panic!("expected output, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn logs_in_and_passes_the_terminal_through() {
        let (client, mut server) = duplex(4096);
        let login = AutoLogin::new(Some("admin".into()), Some("pw".into()));
        let (session, mut events) = TelnetSession::start(client, 80, 24, true, login);

        assert_eq!(read_some(&mut server).await[..3], [255, 251, 31]);

        server.write_all(b"login: ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"login: ");
        assert_eq!(read_some(&mut server).await, b"admin\r\n");

        server.write_all(b"\r\nPassword: ").await.unwrap();
        assert_eq!(read_some(&mut server).await, b"pw\r\n");

        session.write(b"ls\r".to_vec()).unwrap();
        assert_eq!(read_some(&mut server).await, b"ls\r\n");

        drop(server);
        loop {
            match events.recv().await {
                Some(TelnetEvent::Data(_)) => {}
                Some(TelnetEvent::Closed { error }) => {
                    assert_eq!(error, None);
                    break;
                }
                None => panic!("the session ended without Closed"),
            }
        }
    }

    #[tokio::test]
    async fn closing_the_session_ends_it_with_closed() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, true, AutoLogin::new(None, None));
        read_some(&mut server).await;
        session.close();
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Some(TelnetEvent::Closed { error: None })) => {}
            other => panic!("expected Closed, got {other:?}"),
        }
        assert!(session.write(b"x".to_vec()).is_err());
    }

    #[tokio::test]
    async fn a_stopped_login_types_nothing_at_the_prompts() {
        let (client, mut server) = duplex(4096);
        let login = AutoLogin::new(Some("admin".into()), Some("pw".into()));
        let (session, mut events) = TelnetSession::start(client, 80, 24, true, login);
        read_some(&mut server).await;
        // The prompt comes right after the stop, before the task can have read its command.
        session.stop_login();
        server.write_all(b"login: ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"login: ");
        server.write_all(b"\r\nPassword: ").await.unwrap();
        next_data(&mut events).await;
        let mut buf = [0u8; 64];
        let typed = tokio::time::timeout(Duration::from_millis(300), server.read(&mut buf)).await;
        assert!(typed.is_err(), "the client typed {:?}", typed);
    }

    #[tokio::test]
    async fn a_server_that_stops_reading_is_disconnected() {
        let (client, mut server) = duplex(4096);
        let (_session, mut events) =
            TelnetSession::start(client, 80, 24, true, AutoLogin::new(None, None));
        tokio::spawn(async move {
            let offer = [255u8, 251, 99].repeat(4096);
            for _ in 0..200 {
                if server.write_all(&offer).await.is_err() {
                    break;
                }
            }
        });
        let error = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                match events.recv().await {
                    Some(TelnetEvent::Closed { error }) => break error,
                    Some(TelnetEvent::Data(_)) => {}
                    None => panic!("the session ended without Closed"),
                }
            }
        })
        .await
        .expect("the session stayed open");
        assert_eq!(error.as_deref(), Some(STALLED));
    }

    #[tokio::test]
    async fn a_large_paste_reaches_a_server_that_reads() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, true, AutoLogin::new(None, None));
        read_some(&mut server).await;
        server.write_all(&[255, 251, 1, 255, 251, 3]).await.unwrap();
        server.write_all(b"$ ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"$ ");
        let paste = vec![b'a'; 3 * OUT_LIMIT];
        session.write(paste.clone()).unwrap();
        let mut received = vec![0u8; paste.len()];
        tokio::time::timeout(Duration::from_secs(30), server.read_exact(&mut received))
            .await
            .expect("the paste did not arrive")
            .unwrap();
        assert_eq!(received, paste);
        assert!(events.try_recv().is_err(), "the session ended");
    }

    #[tokio::test]
    async fn on_another_port_the_server_opens_the_negotiation() {
        let (client, mut server) = duplex(4096);
        let (_session, _events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        let mut buf = [0u8; 64];
        let sent = tokio::time::timeout(Duration::from_millis(300), server.read(&mut buf)).await;
        assert!(sent.is_err(), "the client sent {sent:?}");
        server.write_all(&[255, 253, 31]).await.unwrap();
        assert_eq!(
            read_some(&mut server).await,
            [255, 251, 31, 255, 250, 31, 0, 80, 0, 24, 255, 240]
        );
    }

    #[tokio::test]
    async fn a_server_that_leaves_echo_and_editing_to_the_client_gets_lines_shown_here() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        server.write_all(b"220 mail ESMTP\r\n").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"220 mail ESMTP\r\n");
        session.write(b"EHLX\x7fO x\r".to_vec()).unwrap();
        assert_eq!(read_some(&mut server).await, b"EHLO x\r\n");
        let echo = b"EHLX\x08 \x08O x\r\n";
        let mut shown = Vec::new();
        while shown.len() < echo.len() {
            shown.extend(next_data(&mut events).await);
        }
        assert_eq!(shown, echo);
    }

    #[tokio::test]
    async fn a_password_for_a_server_that_does_not_echo_does_not_show() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        server.write_all(b"Password: ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"Password: ");
        session.write(b"hunter2\r".to_vec()).unwrap();
        assert_eq!(read_some(&mut server).await, b"hunter2\r\n");
        let shown = tokio::time::timeout(Duration::from_millis(200), events.recv()).await;
        assert!(shown.is_err(), "the client showed {shown:?}");
    }

    #[tokio::test]
    async fn a_password_stays_hidden_when_the_server_prints_meanwhile() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        server.write_all(b"Password: ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"Password: ");
        session.write(b"hun".to_vec()).unwrap();
        // The session reads its keys before the server's next line.
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        server.write_all(b"\r\nLink up\r\n").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"\r\nLink up\r\n");
        session.write(b"ter2\r".to_vec()).unwrap();
        assert_eq!(read_some(&mut server).await, b"hunter2\r\n");
        let shown = tokio::time::timeout(Duration::from_millis(200), events.recv()).await;
        assert!(shown.is_err(), "the client showed {shown:?}");
    }

    #[tokio::test]
    async fn a_password_typed_ahead_of_its_prompt_shows_only_the_keys_before_it() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        session.write(b"h".to_vec()).unwrap();
        assert_eq!(next_data(&mut events).await, b"h");
        server.write_all(b"Password: ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"Password: ");
        session.write(b"unter2\r".to_vec()).unwrap();
        assert_eq!(read_some(&mut server).await, b"hunter2\r\n");
        let shown = tokio::time::timeout(Duration::from_millis(200), events.recv()).await;
        assert!(shown.is_err(), "the client showed {shown:?}");
    }

    #[tokio::test]
    async fn a_paste_shows_the_lines_after_a_password() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        server.write_all(b"Password: ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"Password: ");
        session.write(b"hunter2\rshow version\r".to_vec()).unwrap();
        let sent = b"hunter2\r\nshow version\r\n";
        let mut received = vec![0u8; sent.len()];
        tokio::time::timeout(Duration::from_secs(5), server.read_exact(&mut received))
            .await
            .expect("the lines did not arrive")
            .unwrap();
        assert_eq!(received, sent);
        let echo = b"show version\r\n";
        let mut shown = Vec::new();
        while shown.len() < echo.len() {
            shown.extend(next_data(&mut events).await);
        }
        assert_eq!(shown, echo);
    }

    #[tokio::test]
    async fn a_server_that_echoes_gets_every_key_as_typed() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        server.write_all(&[255, 251, 1]).await.unwrap();
        server.write_all(b"> ").await.unwrap();
        assert_eq!(next_data(&mut events).await, b"> ");
        assert_eq!(read_some(&mut server).await, [255, 253, 1]);
        session.write(b"a".to_vec()).unwrap();
        assert_eq!(read_some(&mut server).await, b"a");
    }

    #[tokio::test]
    async fn resizes_reach_the_server_once_it_asks() {
        let (client, mut server) = duplex(4096);
        let (session, _events) =
            TelnetSession::start(client, 80, 24, true, AutoLogin::new(None, None));
        read_some(&mut server).await;
        server.write_all(&[255, 253, 31]).await.unwrap();
        assert_eq!(
            read_some(&mut server).await,
            [255, 250, 31, 0, 80, 0, 24, 255, 240]
        );
        session.resize(120, 40);
        assert_eq!(
            read_some(&mut server).await,
            [255, 250, 31, 0, 120, 0, 40, 255, 240]
        );
    }

    #[tokio::test]
    async fn a_stalled_consumer_pauses_reads_without_blocking_commands() {
        let (client, server) = duplex(4096);
        let (session, events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        let (mut server_read, mut server_write) = tokio::io::split(server);

        // Flood the session while nobody reads `events`; once the bounded channel fills, reads
        // stop and the server's writes stall on the duplex buffer.
        let writer = tokio::spawn(async move {
            let chunk = vec![b'x'; 16 * 1024];
            for _ in 0..400 {
                if server_write.write_all(&chunk).await.is_err() {
                    break;
                }
            }
            server_write
        });

        tokio::time::timeout(Duration::from_secs(5), async {
            while events.len() < EVENT_CAPACITY {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("event channel should fill");

        // Even while output is completely stalled, input (Ctrl+C) still reaches the server.
        session.write(vec![3]).unwrap();
        let mut received = [0u8; 16];
        let n = tokio::time::timeout(Duration::from_secs(2), server_read.read(&mut received))
            .await
            .expect("input must not block behind stalled output")
            .unwrap();
        assert_eq!(&received[..n], &[3]);

        // Dropping the consumer ends the session cleanly instead of hanging.
        drop(events);
        session.close();
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
    }

    #[tokio::test]
    async fn closing_drains_input_already_queued() {
        let (client, mut server) = duplex(4096);
        let (session, mut events) =
            TelnetSession::start(client, 80, 24, false, AutoLogin::new(None, None));
        server.write_all(&[255, 251, 1, 255, 251, 3]).await.unwrap();
        let _ = read_some(&mut server).await;

        session.write(b"exit\r".to_vec()).unwrap();
        session.close();

        let mut received = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), server.read_to_end(&mut received))
            .await
            .expect("close should flush and shut down the writer")
            .unwrap();
        assert!(
            received.ends_with(b"exit\r\n"),
            "expected queued input before EOF, got {received:?}"
        );
        loop {
            match tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .expect("expected Closed")
            {
                Some(TelnetEvent::Data(_)) => {}
                Some(TelnetEvent::Closed { error: None }) => break,
                other => panic!("unexpected event: {other:?}"),
            }
        }
    }
}
