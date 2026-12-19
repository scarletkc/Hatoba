//! One task reads and writes the port, so a port that takes no more input, as under flow control,
//! stalls neither the output nor the close. Output goes to the terminal at most every 8 ms, and
//! while the terminal falls behind the port is not read: the system then buffers, and without flow
//! control drops, what the device goes on sending.

use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tokio_serial::{ClearBuffer, SerialPort as _, SerialStream};

use crate::error::SerialError;

const BATCH_INTERVAL: Duration = Duration::from_millis(8);
const BATCH_BYTES: usize = 32 * 1024;
const READ_BYTES: usize = 4 * 1024;
/// One write is at most this much, about a second at 9600 baud, so a break cuts in soon.
const WRITE_BYTES: usize = 1024;
const EVENT_CAPACITY: usize = 128;
/// As long as PuTTY's, and longer than a character at the slowest common speed, which a device
/// could otherwise read as one.
const BREAK: Duration = Duration::from_millis(400);

#[derive(Debug)]
pub enum SerialEvent {
    Data(Bytes),
    /// Always the last event.
    Closed {
        error: Option<SerialError>,
    },
}

/// What a session needs of a port; a test has one without hardware.
pub trait Line: AsyncRead + AsyncWrite + Send + Unpin + 'static {
    fn set_break(&self, on: bool) -> io::Result<()>;
    /// Drops what was written and not sent yet. Windows otherwise keeps the port open, and Unix
    /// the close waiting, until a device that holds back its flow control has taken all of it.
    fn discard_output(&self);
}

impl Line for SerialStream {
    fn set_break(&self, on: bool) -> io::Result<()> {
        if on {
            tokio_serial::SerialPort::set_break(self)
        } else {
            self.clear_break()
        }
        .map_err(io::Error::from)
    }

    fn discard_output(&self) {
        let _ = self.clear(ClearBuffer::Output);
    }
}

enum Command {
    Input(Vec<u8>),
    Break(oneshot::Sender<bool>),
    Close,
}

pub struct SerialSession {
    commands: mpsc::UnboundedSender<Command>,
}

impl SerialSession {
    pub fn start(port: impl Line) -> (Arc<Self>, mpsc::Receiver<SerialEvent>) {
        let (commands, commands_rx) = mpsc::unbounded_channel();
        let (events_tx, events_rx) = mpsc::channel(EVENT_CAPACITY);
        tokio::spawn(run(port, commands_rx, events_tx));
        (Arc::new(Self { commands }), events_rx)
    }

    pub fn write(&self, data: Vec<u8>) -> Result<(), SerialError> {
        self.commands
            .send(Command::Input(data))
            .map_err(|_| SerialError::Closed)
    }

    /// Returns once the break has begun.
    pub async fn send_break(&self) -> Result<(), SerialError> {
        let (begun, wait) = oneshot::channel();
        self.commands
            .send(Command::Break(begun))
            .map_err(|_| SerialError::Closed)?;
        match wait.await {
            Ok(true) => Ok(()),
            Ok(false) => Err(SerialError::Unusable("no break signal".into())),
            Err(_) => Err(SerialError::Closed),
        }
    }

    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }
}

impl Drop for SerialSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// Output waiting for the terminal. The first after a pause goes at once, so typing feels direct.
struct Batch {
    bytes: BytesMut,
    due: Instant,
}

impl Batch {
    fn new() -> Self {
        Self {
            bytes: BytesMut::new(),
            due: Instant::now(),
        }
    }

    fn is_full(&self) -> bool {
        self.bytes.len() >= BATCH_BYTES
    }

    fn is_due(&self) -> bool {
        self.is_full() || (!self.bytes.is_empty() && Instant::now() >= self.due)
    }

    fn take(&mut self) -> Bytes {
        self.due = Instant::now() + BATCH_INTERVAL;
        self.bytes.split().freeze()
    }
}

async fn run(
    mut port: impl Line,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::Sender<SerialEvent>,
) {
    let mut read_buf = vec![0u8; READ_BYTES];
    let mut batch = Batch::new();
    let mut outgoing = BytesMut::new();
    let mut break_ends: Option<Instant> = None;
    let error = loop {
        let is_due = batch.is_due();
        let into = (!batch.is_full()).then_some(&mut read_buf);
        let out = if break_ends.is_none() {
            &outgoing[..outgoing.len().min(WRITE_BYTES)]
        } else {
            &[]
        };
        tokio::select! {
            permit = events.reserve(), if is_due => match permit {
                Ok(permit) => permit.send(SerialEvent::Data(batch.take())),
                Err(_) => break None,
            },
            () = tokio::time::sleep_until(batch.due), if !is_due && !batch.bytes.is_empty() => {}
            moved = transfer(&mut port, into, out) => match moved {
                // Reading nothing is how a port that was pulled out ends on Unix.
                Ok(Moved { read: Some(0), .. }) => break Some(SerialError::Gone),
                Ok(Moved { read, written }) => {
                    batch.bytes.extend_from_slice(&read_buf[..read.unwrap_or(0)]);
                    outgoing.advance(written.unwrap_or(0));
                }
                Err(e) => {
                    tracing::info!("serial port failed: {e}");
                    break Some(SerialError::Gone);
                }
            },
            () = until(break_ends), if break_ends.is_some() => {
                let _ = port.set_break(false);
                break_ends = None;
            }
            command = commands.recv() => match command {
                Some(Command::Input(data)) => outgoing.extend_from_slice(&data),
                Some(Command::Break(begun)) => {
                    let set = port.set_break(true);
                    if let Err(e) = &set {
                        tracing::debug!("break not sent: {e}");
                    } else {
                        break_ends = Some(Instant::now() + BREAK);
                    }
                    let _ = begun.send(set.is_ok());
                }
                Some(Command::Close) | None => break None,
            },
        }
    };
    if break_ends.is_some() {
        let _ = port.set_break(false);
    }
    port.discard_output();
    // Before the last events, which a terminal that falls behind can hold up, so the port is free
    // again at once. A close can block while a driver drains.
    let _ = tokio::task::spawn_blocking(move || drop(port)).await;
    if !batch.bytes.is_empty() {
        let _ = events.send(SerialEvent::Data(batch.take())).await;
    }
    let _ = events.send(SerialEvent::Closed { error }).await;
}

struct Moved {
    read: Option<usize>,
    written: Option<usize>,
}

/// Reads or writes, whichever the port is ready for, or both. It uses the stream whole rather than
/// split, as the break needs it, and through its poll functions: `try_read` after `readable` never
/// waits again on Unix.
async fn transfer(
    port: &mut impl Line,
    mut into: Option<&mut Vec<u8>>,
    out: &[u8],
) -> io::Result<Moved> {
    poll_fn(|cx: &mut Context<'_>| {
        let read = match into.as_deref_mut() {
            Some(buf) => {
                let mut buf = ReadBuf::new(buf);
                match Pin::new(&mut *port).poll_read(cx, &mut buf) {
                    Poll::Ready(Ok(())) => Some(buf.filled().len()),
                    Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                    Poll::Pending => None,
                }
            }
            None => None,
        };
        let written = if out.is_empty() {
            None
        } else {
            match Pin::new(&mut *port).poll_write(cx, out) {
                Poll::Ready(Ok(n)) => Some(n),
                // What was read with it still shows; the next read meets the same end.
                Poll::Ready(Err(_)) if read.is_some_and(|n| n > 0) => None,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => None,
            }
        };
        if read.is_none() && written.is_none() {
            return Poll::Pending;
        }
        Poll::Ready(Ok(Moved { read, written }))
    })
    .await
}

async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};

    use super::*;

    /// Each call the session made, with when it came.
    type Calls = Arc<Mutex<Vec<(&'static str, Instant)>>>;

    struct TestPort {
        stream: DuplexStream,
        calls: Calls,
        breaks: bool,
    }

    impl TestPort {
        fn note(&self, call: &'static str) {
            self.calls.lock().unwrap().push((call, Instant::now()));
        }
    }

    impl Drop for TestPort {
        fn drop(&mut self) {
            self.note("close");
        }
    }

    impl Line for TestPort {
        fn set_break(&self, on: bool) -> io::Result<()> {
            if !self.breaks {
                return Err(io::ErrorKind::Unsupported.into());
            }
            self.note(if on { "break on" } else { "break off" });
            Ok(())
        }

        fn discard_output(&self) {
            self.note("discard");
        }
    }

    impl AsyncRead for TestPort {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut self.stream).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for TestPort {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Pin::new(&mut self.stream).poll_write(cx, buf)
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.stream).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.stream).poll_shutdown(cx)
        }
    }

    struct Rig {
        session: Arc<SerialSession>,
        events: mpsc::Receiver<SerialEvent>,
        device: DuplexStream,
        calls: Calls,
    }

    fn rig(buffer: usize, breaks: bool) -> Rig {
        let (stream, device) = duplex(buffer);
        let calls = Calls::default();
        let (session, events) = SerialSession::start(TestPort {
            stream,
            calls: calls.clone(),
            breaks,
        });
        Rig {
            session,
            events,
            device,
            calls,
        }
    }

    impl Rig {
        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().iter().map(|c| c.0).collect()
        }

        async fn next(&mut self) -> SerialEvent {
            tokio::time::timeout(Duration::from_secs(5), self.events.recv())
                .await
                .expect("no event came")
                .expect("the session ended without Closed")
        }

        async fn closed(&mut self) -> Option<SerialError> {
            loop {
                if let SerialEvent::Closed { error } = self.next().await {
                    return error;
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn output_and_input_pass_through_and_output_is_batched() {
        let mut rig = rig(4096, true);
        rig.device.write_all(b"login: ").await.unwrap();
        assert!(matches!(rig.next().await, SerialEvent::Data(d) if &d[..] == b"login: "));
        rig.session.write(b"admin\r".to_vec()).unwrap();
        let mut typed = [0u8; 6];
        rig.device.read_exact(&mut typed).await.unwrap();
        assert_eq!(&typed, b"admin\r");

        let started = Instant::now();
        for part in [b"one ", b"two "] {
            rig.device.write_all(part).await.unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(matches!(rig.next().await, SerialEvent::Data(d) if &d[..] == b"one two "));
        assert!(started.elapsed() <= BATCH_INTERVAL + Duration::from_millis(1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_port_that_is_pulled_out_ends_the_session_after_its_last_output() {
        let mut rig = rig(4096, true);
        rig.device.write_all(b"bye").await.unwrap();
        let (_, unplugged) = duplex(1);
        rig.device = unplugged;
        assert!(matches!(rig.next().await, SerialEvent::Data(d) if &d[..] == b"bye"));
        assert_eq!(rig.closed().await, Some(SerialError::Gone));
        assert_eq!(
            rig.session.write(b"x".to_vec()).err(),
            Some(SerialError::Closed)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn closing_does_not_wait_for_a_device_that_takes_no_input() {
        let mut rig = rig(16, true);
        rig.session.write(vec![b'a'; 64 * 1024]).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        rig.device.write_all(b"still here").await.unwrap();
        assert!(matches!(rig.next().await, SerialEvent::Data(d) if &d[..] == b"still here"));
        rig.session.close();
        assert_eq!(rig.closed().await, None);
        assert_eq!(rig.calls(), ["discard", "close"]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_port_closes_while_the_terminal_is_behind() {
        let mut rig = rig(64 * 1024, true);
        let mut sent = 0;
        while let Ok(written) = tokio::time::timeout(
            Duration::from_millis(50),
            rig.device.write(&[b'a'; 1024]),
        )
        .await
        {
            sent += written.unwrap();
        }
        assert!(sent < 8 * 1024 * 1024, "the output grew without end");
        rig.session.close();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(rig.calls(), ["discard", "close"]);
        assert_eq!(rig.closed().await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_break_holds_the_input_back_until_it_ends() {
        let mut rig = rig(4096, true);
        rig.session.send_break().await.unwrap();
        let begun = Instant::now();
        rig.session.write(b"x".to_vec()).unwrap();
        let mut typed = [0u8; 1];
        rig.device.read_exact(&mut typed).await.unwrap();
        assert!(begun.elapsed() >= BREAK);
        assert_eq!(rig.calls(), ["break on", "break off"]);

        rig.session.send_break().await.unwrap();
        rig.session.close();
        assert_eq!(rig.closed().await, None);
        assert_eq!(
            rig.calls()[2..],
            ["break on", "break off", "discard", "close"]
        );
    }

    #[tokio::test]
    async fn a_port_without_a_break_signal_says_so() {
        let rig = rig(64, false);
        assert!(matches!(
            rig.session.send_break().await,
            Err(SerialError::Unusable(_))
        ));
    }
}
