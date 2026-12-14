//! The PTY's reads and writes block, so each runs on a thread of its own: the reader hands
//! what it reads to a task that batches it as SSH output is batched, every 8 ms or once 32
//! KB have built up, into a bounded channel. When the WebView falls behind, the channel
//! fills, the reader waits, and the shell waits on its writes, so about 4 MB is held at
//! most.
//!
//! The tab ends when the shell does. A process the shell left in the background can hold
//! the PTY open, and ConPTY keeps its output open until the pseudo-console is closed, so
//! once the shell has exited, what it printed last is read for a moment and the PTY is
//! closed then.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, native_pty_system};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::error::LocalError;
use crate::shells::Shell;

const FLUSH_INTERVAL: Duration = Duration::from_millis(8);
const FLUSH_BYTES: usize = 32 * 1024;
const EVENT_CAPACITY: usize = 128;
const EXIT_DRAIN: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
}

impl From<PtySize> for portable_pty::PtySize {
    fn from(size: PtySize) -> Self {
        Self {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

#[derive(Debug)]
pub enum PtyEvent {
    Data(Bytes),
    /// Always the last event.
    Exited {
        exit_status: Option<u32>,
    },
}

type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;

pub struct LocalPty {
    master: Master,
    input: std::sync::mpsc::Sender<Vec<u8>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

impl LocalPty {
    pub fn spawn(
        shell: &Shell,
        size: PtySize,
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> Result<(Arc<Self>, mpsc::Receiver<PtyEvent>), LocalError> {
        let pair = native_pty_system()
            .openpty(size.into())
            .map_err(|e| LocalError::Spawn(e.to_string()))?;
        let mut command = CommandBuilder::new(&shell.program);
        command.args(&shell.args);
        if let Some(cwd) = cwd {
            command.cwd(cwd);
        }
        for (name, value) in env {
            command.env(name, value);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| LocalError::Spawn(e.to_string()))?;
        // Only the shell holds the terminal's other end, so its exit ends the reads.
        drop(pair.slave);
        let killer = child.clone_killer();
        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| LocalError::Spawn(e.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| LocalError::Spawn(e.to_string()))?;
        let master: Master = Arc::new(Mutex::new(Some(pair.master)));

        let (raw_tx, raw_rx) = mpsc::channel::<Bytes>(32);
        spawn_thread("hatoba-pty-read", move || read_loop(reader, &raw_tx));
        let (input, input_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        spawn_thread("hatoba-pty-write", move || write_loop(writer, &input_rx));
        let (exit_tx, exit_rx) = oneshot::channel();
        spawn_thread("hatoba-pty-wait", move || {
            let status = child.wait().ok().map(|s| s.exit_code());
            let _ = exit_tx.send(status);
        });

        let (events_tx, events_rx) = mpsc::channel(EVENT_CAPACITY);
        tokio::spawn(pump(raw_rx, exit_rx, events_tx, master.clone()));
        Ok((
            Arc::new(Self {
                master,
                input,
                killer: Mutex::new(killer),
            }),
            events_rx,
        ))
    }

    pub fn write(&self, data: Vec<u8>) -> Result<(), LocalError> {
        if data.is_empty() {
            return Ok(());
        }
        self.input.send(data).map_err(|_| LocalError::Closed)
    }

    pub fn resize(&self, size: PtySize) {
        let master = self.master.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(master) = master.as_ref()
            && let Err(e) = master.resize(size.into())
        {
            tracing::debug!("local terminal resize failed: {e}");
        }
    }

    /// Ends the shell and closes the terminal. Closing the pseudo-console ends the console
    /// programs the shell started too, and on Unix the closed PTY hangs them up, as closing a tab
    /// of another terminal does.
    pub fn close(&self) {
        {
            let mut killer = self.killer.lock().unwrap_or_else(|p| p.into_inner());
            let _ = killer.kill();
        }
        release(&self.master);
    }
}

/// Closes the PTY for good. Closing a pseudo-console waits until its host has written what it
/// still holds, so that happens on a thread of its own, never on the caller's.
fn release(master: &Master) {
    let master = master.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(master) = master {
        spawn_thread("hatoba-pty-close", move || drop(master));
    }
}

impl Drop for LocalPty {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn_thread(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.to_owned()).spawn(f) {
        tracing::error!("cannot start the local terminal's {name} thread: {e}");
    }
}

fn read_loop(mut reader: Box<dyn Read + Send>, raw: &mpsc::Sender<Bytes>) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if raw
                    .blocking_send(Bytes::copy_from_slice(&buf[..n]))
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

fn write_loop(mut writer: Box<dyn Write + Send>, input: &std::sync::mpsc::Receiver<Vec<u8>>) {
    while let Ok(data) = input.recv() {
        if writer
            .write_all(&data)
            .and_then(|()| writer.flush())
            .is_err()
        {
            break;
        }
    }
}

async fn pump(
    mut raw: mpsc::Receiver<Bytes>,
    mut exit: oneshot::Receiver<Option<u32>>,
    events: mpsc::Sender<PtyEvent>,
    master: Master,
) {
    let mut pending = BytesMut::new();
    // Armed after a send: output within the interval waits for it, so the first output after a
    // quiet spell goes at once.
    let mut flush_at: Option<Instant> = None;
    let mut exited: Option<Option<u32>> = None;
    let mut drain_until: Option<Instant> = None;
    let mut reading = true;
    loop {
        tokio::select! {
            chunk = raw.recv(), if reading => match chunk {
                Some(chunk) => {
                    pending.extend_from_slice(&chunk);
                    if flush_at.is_none() || pending.len() >= FLUSH_BYTES {
                        if !send_draining(&mut pending, &events, &mut drain_until).await {
                            return;
                        }
                        flush_at = Some(Instant::now() + FLUSH_INTERVAL);
                    }
                }
                None => {
                    reading = false;
                    if exited.is_some() {
                        break;
                    }
                    // The reads ended first: the shell is exiting, and its status follows.
                    drain_until.get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
                }
            },
            status = &mut exit, if exited.is_none() => {
                exited = Some(status.ok().flatten());
                if !reading {
                    break;
                }
                drain_until = Some(Instant::now() + EXIT_DRAIN);
            }
            () = sleep_until(flush_at), if flush_at.is_some() => {
                if pending.is_empty() {
                    flush_at = None;
                } else {
                    if !send_draining(&mut pending, &events, &mut drain_until).await {
                        return;
                    }
                    flush_at = Some(Instant::now() + FLUSH_INTERVAL);
                }
            }
            () = sleep_until(drain_until), if drain_until.is_some() => break,
        }
    }
    send_pending(&mut pending, &events).await;
    release(&master);
    // What the closing pseudo-console still writes is read and left out, so its host is never
    // stuck on a full pipe.
    if reading {
        let rest = async { while raw.recv().await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_secs(2), rest).await;
    }
    drop(raw);
    let _ = events
        .send(PtyEvent::Exited {
            exit_status: exited.flatten(),
        })
        .await;
}

/// [`send_pending`] while the shell's last output is awaited. The time the consumer took to make
/// room is not time the shell had to write it, so that wait is as much longer: a tab that has
/// fallen behind still gets the output from before the exit.
async fn send_draining(
    pending: &mut BytesMut,
    events: &mpsc::Sender<PtyEvent>,
    drain_until: &mut Option<Instant>,
) -> bool {
    let started = Instant::now();
    let sent = send_pending(pending, events).await;
    if let Some(until) = drain_until {
        *until += started.elapsed();
    }
    sent
}

async fn send_pending(pending: &mut BytesMut, events: &mpsc::Sender<PtyEvent>) -> bool {
    while !pending.is_empty() {
        let n = pending.len().min(FLUSH_BYTES);
        let chunk = pending.split_to(n).freeze();
        if events.send(PtyEvent::Data(chunk)).await.is_err() {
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
    use super::*;
    use crate::shells::ShellKind;

    fn size() -> PtySize {
        PtySize { cols: 80, rows: 24 }
    }

    #[tokio::test(start_paused = true)]
    async fn output_from_before_the_exit_reaches_a_tab_that_fell_behind() {
        // More than the event queue holds, so the pump has to wait for the tab.
        const CHUNKS: usize = EVENT_CAPACITY + 64;
        let (raw_tx, raw_rx) = mpsc::channel::<Bytes>(32);
        let (exit_tx, exit_rx) = oneshot::channel();
        let (events_tx, mut events) = mpsc::channel(EVENT_CAPACITY);
        let pump = tokio::spawn(pump(raw_rx, exit_rx, events_tx, Master::default()));
        let shell = tokio::spawn(async move {
            for _ in 0..CHUNKS {
                let _ = raw_tx.send(Bytes::from(vec![b'x'; FLUSH_BYTES])).await;
            }
        });
        exit_tx.send(Some(3)).unwrap();
        // The tab takes nothing for longer than the pump waits for a shell's last output.
        tokio::time::sleep(EXIT_DRAIN * 3).await;
        let mut bytes = 0;
        let exit_status = loop {
            match events.recv().await.unwrap() {
                PtyEvent::Data(chunk) => bytes += chunk.len(),
                PtyEvent::Exited { exit_status } => break exit_status,
            }
        };
        assert_eq!(bytes, CHUNKS * FLUSH_BYTES);
        assert_eq!(exit_status, Some(3));
        shell.await.unwrap();
        pump.await.unwrap();
    }

    async fn output_until(
        events: &mut mpsc::Receiver<PtyEvent>,
        needle: &str,
    ) -> (String, Option<Option<u32>>) {
        output_within(events, needle, Duration::from_secs(20)).await
    }

    async fn output_within(
        events: &mut mpsc::Receiver<PtyEvent>,
        needle: &str,
        wait: Duration,
    ) -> (String, Option<Option<u32>>) {
        let mut text = String::new();
        let deadline = Instant::now() + wait;
        loop {
            let Ok(event) = tokio::time::timeout_at(deadline, events.recv()).await else {
                panic!("the shell did not answer in time; it printed {text:?}");
            };
            match event {
                Some(PtyEvent::Data(bytes)) => {
                    text.push_str(&String::from_utf8_lossy(&bytes));
                    if !needle.is_empty() && text.contains(needle) {
                        return (text, None);
                    }
                }
                Some(PtyEvent::Exited { exit_status }) => return (text, Some(exit_status)),
                None => return (text, None),
            }
        }
    }

    /// sh's prompt in these tests: as root it would be `# `, and a user's `PS1`, or a file their
    /// `ENV` names, could make it anything.
    const PROMPT: &str = "hatoba> ";

    fn prompt_env() -> [(String, String); 2] {
        [("PS1".into(), PROMPT.into()), ("ENV".into(), String::new())]
    }

    /// macOS's sh can drop what is typed while it starts, so tests type after its prompt.
    #[cfg(not(windows))]
    async fn wait_for_prompt(events: &mut mpsc::Receiver<PtyEvent>) {
        output_until(events, PROMPT).await;
    }

    fn test_shell() -> Shell {
        #[cfg(windows)]
        {
            crate::shells::detect()
                .into_iter()
                .find(|s| s.kind == ShellKind::Cmd)
                .expect("cmd.exe")
        }
        #[cfg(not(windows))]
        {
            Shell {
                id: "/bin/sh".into(),
                name: "sh".into(),
                kind: ShellKind::Unix,
                program: "/bin/sh".into(),
                args: Vec::new(),
            }
        }
    }

    #[tokio::test]
    async fn runs_input_and_reports_the_exit_status() {
        let shell = test_shell();
        let (pty, mut events) =
            LocalPty::spawn(&shell, size(), &prompt_env(), std::env::temp_dir().parent()).unwrap();
        pty.resize(PtySize {
            cols: 100,
            rows: 30,
        });
        // ConPTY asks where the cursor is before it starts the shell, and xterm.js answers; so
        // does the test. sh would read the answer as the start of the command.
        #[cfg(windows)]
        pty.write(b"\x1b[1;1R".to_vec()).unwrap();
        #[cfg(not(windows))]
        wait_for_prompt(&mut events).await;
        pty.write(b"echo hatoba-ok%PROMPT:~0,0%-$((40+2))\r".to_vec())
            .unwrap();
        // cmd drops the empty substring and sh works out $((…)), so only the command's output
        // has this, not the echo of what was typed.
        let printed = if cfg!(windows) {
            "hatoba-ok-$((40+2))"
        } else {
            "hatoba-ok%PROMPT:~0,0%-42"
        };
        let (text, _) = output_until(&mut events, printed).await;
        assert!(text.contains(printed), "{text}");
        pty.write(b"exit 3\r".to_vec()).unwrap();
        let (_, exited) = output_until(&mut events, "").await;
        assert_eq!(exited, Some(Some(3)));
    }

    #[tokio::test]
    async fn close_ends_the_shell() {
        let shell = test_shell();
        let (pty, mut events) = LocalPty::spawn(&shell, size(), &prompt_env(), None).unwrap();
        // macOS's sh can outlive a hangup that comes while it is still starting, and a tab is
        // closed once its shell runs, so the test waits until sh has run a command. Only the
        // command's output, not its echo, has `hatoba-42`.
        #[cfg(not(windows))]
        {
            wait_for_prompt(&mut events).await;
            pty.write(b"echo hatoba-$((40+2))\r".to_vec()).unwrap();
            output_until(&mut events, "hatoba-42").await;
        }
        pty.close();
        let (_, exited) = output_until(&mut events, "").await;
        assert!(exited.is_some());
    }

    /// The AI and xterm send these same bytes. ReadKey checks ConPTY's decoded console events,
    /// in PowerShell and in a console reader launched from Command Prompt.
    #[cfg(windows)]
    #[tokio::test]
    async fn windows_console_reads_function_and_alt_keys_from_xterm_sequences() {
        use base64::Engine;

        let script = "[Console]::WriteLine('hatoba-ready'); \
            for ($i = 0; $i -lt 13; $i++) { \
                $k = [Console]::ReadKey($true); \
                [Console]::WriteLine(('hatoba-key:{0}:{1}' -f \
                    $k.Key, [bool]($k.Modifiers -band [ConsoleModifiers]::Alt))) \
            }; exit 0";
        let encoded = base64::engine::general_purpose::STANDARD.encode(
            script
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        let shells: Vec<_> = crate::shells::detect()
            .into_iter()
            .filter(|s| matches!(s.kind, ShellKind::PowerShell | ShellKind::Cmd))
            .collect();
        assert!(shells.iter().any(|s| s.kind == ShellKind::PowerShell));
        assert!(shells.iter().any(|s| s.kind == ShellKind::Cmd));
        for mut shell in shells {
            shell.args = if shell.kind == ShellKind::Cmd {
                vec![
                    "/d".into(),
                    "/c".into(),
                    format!("powershell.exe -NoLogo -NoProfile -EncodedCommand {encoded}"),
                ]
            } else {
                vec![
                    "-NoLogo".into(),
                    "-NoProfile".into(),
                    "-EncodedCommand".into(),
                    encoded.clone(),
                ]
            };
            let (pty, mut events) = LocalPty::spawn(&shell, size(), &[], None).unwrap();
            pty.write(b"\x1b[1;1R".to_vec()).unwrap();
            // Windows PowerShell on a busy CI machine has stalled past 20 s before running the
            // script; it reads each key after that in well under a second.
            let (text, exited) =
                output_within(&mut events, "hatoba-ready", Duration::from_secs(60)).await;
            assert!(
                exited.is_none() && text.contains("hatoba-ready"),
                "{}: {text}",
                shell.id
            );
            for (bytes, expected) in [
                ("\x1bOP", "F1:False"),
                ("\x1bOQ", "F2:False"),
                ("\x1bOR", "F3:False"),
                ("\x1bOS", "F4:False"),
                ("\x1b[15~", "F5:False"),
                ("\x1b[17~", "F6:False"),
                ("\x1b[18~", "F7:False"),
                ("\x1b[19~", "F8:False"),
                ("\x1b[20~", "F9:False"),
                ("\x1b[21~", "F10:False"),
                ("\x1b[23~", "F11:False"),
                ("\x1b[24~", "F12:False"),
                ("\x1bf", "F:True"),
            ] {
                pty.write(bytes.as_bytes().to_vec()).unwrap();
                let expected = format!("hatoba-key:{expected}");
                let (text, _) = output_until(&mut events, &expected).await;
                assert!(text.contains(&expected), "{}: {text}", shell.id);
            }
            let (_, exited) = output_until(&mut events, "").await;
            assert_eq!(exited, Some(Some(0)), "{}", shell.id);
        }
    }
}
