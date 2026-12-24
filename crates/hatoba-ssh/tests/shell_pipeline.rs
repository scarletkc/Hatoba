//! Shell request pipelining (`pty-req`, `env`, `shell`) and error cleanup against an in-process
//! SSH server. No `sshd` needed.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::Verifier;
use hatoba_ssh::{
    AuthMethod, ConnectConfig, LocalForward, RemoteForward, ShellEnd, ShellEvent, ShellOptions,
    SshErrorKind, connect,
};
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{Auth, ChannelOpenHandle, Config, Handler, Msg, Session};
use russh::{Channel, ChannelId, Disconnect, MethodKind, MethodSet, Pty, Sig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};

#[derive(Clone)]
enum ShellReply {
    Accept,
    Refuse,
    Close,
    AcceptThenEnd(ShellEnd),
}

#[derive(Clone)]
struct Script {
    pty_accepts: bool,
    shell_reply: ShellReply,
    hold_pty_reply_until_shell: bool,
}

struct ServerState {
    events: Mutex<Vec<String>>,
    closed: Notify,
}

struct ShellTestHandler {
    script: Script,
    state: Arc<ServerState>,
    hold_s2c: watch::Sender<bool>,
}

impl Handler for ShellTestHandler {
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
        term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .events
            .lock()
            .unwrap()
            .push(format!("pty:{term}:{col_width}x{row_height}"));
        if self.script.hold_pty_reply_until_shell {
            let _ = self.hold_s2c.send(true);
        }
        if self.script.pty_accepts {
            session.channel_success(channel)?;
        } else {
            session.channel_failure(channel)?;
        }
        Ok(())
    }

    async fn env_request(
        &mut self,
        _channel: ChannelId,
        variable_name: &str,
        variable_value: &str,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .events
            .lock()
            .unwrap()
            .push(format!("env:{variable_name}={variable_value}"));
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state.events.lock().unwrap().push("shell".to_owned());
        if self.script.hold_pty_reply_until_shell {
            let _ = self.hold_s2c.send(false);
        }
        match &self.script.shell_reply {
            ShellReply::Accept => {
                session.channel_success(channel)?;
                session.data(channel, b"shell-ready\n".as_slice())?;
            }
            ShellReply::Refuse => {
                session.channel_failure(channel)?;
            }
            ShellReply::Close => {
                session.close(channel)?;
            }
            ShellReply::AcceptThenEnd(end) => {
                session.channel_success(channel)?;
                match end {
                    ShellEnd::Exited(status) => session.exit_status_request(channel, *status)?,
                    ShellEnd::Signal(name) => {
                        let signal = Sig::Custom(name.clone());
                        session.exit_signal_request(channel, signal, false, "", "")?;
                    }
                    ShellEnd::Server(message) if !message.is_empty() => {
                        return session.disconnect(Disconnect::ByApplication, message, "en");
                    }
                    _ => {}
                }
                session.close(channel)?;
            }
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        _name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        _data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn channel_close(
        &mut self,
        _channel: ChannelId,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state.closed.notify_one();
        Ok(())
    }
}

async fn start_server(script: Script) -> (u16, Arc<ServerState>) {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let config = Arc::new(Config {
        keys: vec![key],
        methods: MethodSet::from(&[MethodKind::None][..]),
        auth_rejection_time: Duration::from_millis(20),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Config::default()
    });
    let ssh_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ssh_port = ssh_listener.local_addr().unwrap().port();
    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_port = relay_listener.local_addr().unwrap().port();

    let state = Arc::new(ServerState {
        events: Mutex::new(Vec::new()),
        closed: Notify::new(),
    });
    let (hold_tx, hold_rx) = watch::channel(false);

    let state_clone = Arc::clone(&state);
    let hold_tx_clone = hold_tx.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = ssh_listener.accept().await {
            let config = Arc::clone(&config);
            let handler = ShellTestHandler {
                script: script.clone(),
                state: Arc::clone(&state_clone),
                hold_s2c: hold_tx_clone.clone(),
            };
            tokio::spawn(async move {
                if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });

    tokio::spawn(async move {
        while let Ok((client, _)) = relay_listener.accept().await {
            let mut hold_rx = hold_rx.clone();
            tokio::spawn(async move {
                let Ok(server) = TcpStream::connect(("127.0.0.1", ssh_port)).await else {
                    return;
                };
                let _ = client.set_nodelay(true);
                let _ = server.set_nodelay(true);
                let (mut cr, mut cw) = client.into_split();
                let (mut sr, mut sw) = server.into_split();

                let c2s = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut cr, &mut sw).await;
                    let _ = sw.shutdown().await;
                });
                let s2c = tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = sr.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if hold_rx.wait_for(|&blocked| !blocked).await.is_err() {
                            break;
                        }
                        if cw.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                    let _ = cw.shutdown().await;
                });
                let _ = tokio::join!(c2s, s2c);
            });
        }
    });

    (relay_port, state)
}

#[tokio::test]
async fn shell_pipelines_pty_env_and_shell_without_waiting_for_pty_reply() {
    let (port, state) = start_server(Script {
        pty_accepts: true,
        shell_reply: ShellReply::Accept,
        hold_pty_reply_until_shell: true,
    })
    .await;

    let session = connect(
        ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let opts = ShellOptions {
        term: "xterm-256color".to_owned(),
        cols: 100,
        rows: 30,
        env: vec![
            ("LANG".to_owned(), "en_US.UTF-8".to_owned()),
            ("FOO".to_owned(), "bar".to_owned()),
        ],
    };

    // Server holds the PTY reply until `shell` arrives, so waiting for the PTY reply before
    // sending `env` and `shell` would deadlock until this timeout fires.
    let (shell, mut rx) = tokio::time::timeout(Duration::from_secs(5), session.open_shell(opts))
        .await
        .expect("pipelined open_shell must not deadlock waiting for pty reply")
        .expect("open_shell should succeed");

    let mut received = Vec::new();
    while !received
        .windows(b"shell-ready\n".len())
        .any(|w| w == b"shell-ready\n")
    {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("shell data")
        {
            Some(ShellEvent::Data(chunk)) => received.extend_from_slice(&chunk),
            other => panic!("unexpected shell event: {other:?}"),
        }
    }

    assert_eq!(
        *state.events.lock().unwrap(),
        vec![
            "pty:xterm-256color:100x30",
            "env:LANG=en_US.UTF-8",
            "env:FOO=bar",
            "shell",
        ]
    );

    shell.close().await;
    session.disconnect().await;
}

#[tokio::test]
async fn pty_refusal_returns_channel_error_and_closes_channel() {
    let (port, state) = start_server(Script {
        pty_accepts: false,
        shell_reply: ShellReply::Accept,
        hold_pty_reply_until_shell: false,
    })
    .await;

    let session = connect(
        ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let err = session
        .open_shell(ShellOptions::default())
        .await
        .err()
        .expect("pty refusal should fail open_shell");
    assert_eq!(err.kind, SshErrorKind::Channel, "{err}");
    assert!(err.message.contains("pty"), "{err}");

    tokio::time::timeout(Duration::from_secs(2), state.closed.notified())
        .await
        .expect("client must close channel after pty refusal");
    assert!(!session.is_closed(), "session itself must remain usable");

    session.disconnect().await;
}

#[tokio::test]
async fn shell_refusal_returns_channel_error_and_closes_channel() {
    let (port, state) = start_server(Script {
        pty_accepts: true,
        shell_reply: ShellReply::Refuse,
        hold_pty_reply_until_shell: false,
    })
    .await;

    let session = connect(
        ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let err = session
        .open_shell(ShellOptions::default())
        .await
        .err()
        .expect("shell refusal should fail open_shell");
    assert_eq!(err.kind, SshErrorKind::Channel, "{err}");
    assert!(err.message.contains("shell"), "{err}");

    tokio::time::timeout(Duration::from_secs(2), state.closed.notified())
        .await
        .expect("client must close channel after shell refusal");

    session.disconnect().await;
}

#[tokio::test]
async fn channel_close_before_shell_reply_returns_channel_error() {
    let (port, _state) = start_server(Script {
        pty_accepts: true,
        shell_reply: ShellReply::Close,
        hold_pty_reply_until_shell: false,
    })
    .await;

    let session = connect(
        ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let err = session
        .open_shell(ShellOptions::default())
        .await
        .err()
        .expect("channel close before shell reply should fail open_shell");
    assert_eq!(err.kind, SshErrorKind::Channel, "{err}");
    assert!(err.message.contains("shell"), "{err}");

    session.disconnect().await;
}

#[tokio::test]
async fn a_shell_says_how_it_ended() {
    for end in [
        ShellEnd::Exited(3),
        ShellEnd::Signal("TERM".to_owned()),
        ShellEnd::Server(String::new()),
        ShellEnd::Server("maintenance".to_owned()),
    ] {
        let (port, _state) = start_server(Script {
            pty_accepts: true,
            shell_reply: ShellReply::AcceptThenEnd(end.clone()),
            hold_pty_reply_until_shell: false,
        })
        .await;
        let config = ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None);
        let session = connect(config, Verifier::accepting()).await.unwrap();
        let (_shell, mut events) = session.open_shell(ShellOptions::default()).await.unwrap();
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("the shell ends");
        let Some(ShellEvent::Closed(got)) = event else {
            panic!("expected {end:?}, got {event:?}");
        };
        assert_eq!(got, end);
        session.disconnect().await;
    }
}

#[tokio::test]
async fn a_forward_that_cannot_listen_says_where() {
    let (port, _state) = start_server(Script {
        pty_accepts: true,
        shell_reply: ShellReply::Accept,
        hold_pty_reply_until_shell: false,
    })
    .await;
    let config = ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None);
    let session = connect(config, Verifier::accepting()).await.unwrap();

    let forward = |bind_address: &str, bind_port| LocalForward {
        bind_address: bind_address.to_owned(),
        bind_port,
        dest_host: "localhost".to_owned(),
        dest_port: 80,
    };
    let taken = session.local_forward(forward("", port)).await;
    let taken = taken.err().expect("the server listens there");
    assert_eq!(taken.kind, SshErrorKind::PortInUse, "{taken}");
    assert_eq!(taken.at, Some(("127.0.0.1".to_owned(), port)));

    // An address reserved for documentation, which this computer does not have.
    let elsewhere = session.local_forward(forward("192.0.2.1", 8080)).await;
    let elsewhere = elsewhere.err().expect("not an address of this computer");
    assert_eq!(elsewhere.kind, SshErrorKind::Listen, "{elsewhere}");
    assert_eq!(elsewhere.at, Some(("192.0.2.1".to_owned(), 8080)));

    // The server's handler denies every `tcpip-forward`.
    let refused = session
        .remote_forward(RemoteForward {
            bind_address: String::new(),
            bind_port: 8080,
            dest_host: "localhost".to_owned(),
            dest_port: 80,
        })
        .await;
    let refused = refused.err().expect("the server refuses");
    assert_eq!(refused.kind, SshErrorKind::RemoteListen, "{refused}");
    session.disconnect().await;
}

#[tokio::test]
async fn sftp_subsystem_refusal_returns_sftp_error_and_closes_channel() {
    let (port, state) = start_server(Script {
        pty_accepts: true,
        shell_reply: ShellReply::Accept,
        hold_pty_reply_until_shell: false,
    })
    .await;

    let session = connect(
        ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let err = session
        .sftp()
        .await
        .err()
        .expect("sftp subsystem refusal should fail sftp()");
    assert_eq!(err.kind, SshErrorKind::Sftp, "{err}");

    tokio::time::timeout(Duration::from_secs(2), state.closed.notified())
        .await
        .expect("client must close channel after sftp subsystem refusal");
    assert!(!session.is_closed(), "session itself must remain usable");

    session.disconnect().await;
}

#[tokio::test]
async fn stats_exec_refusal_returns_channel_error_and_closes_channel() {
    let (port, state) = start_server(Script {
        pty_accepts: true,
        shell_reply: ShellReply::Accept,
        hold_pty_reply_until_shell: false,
    })
    .await;

    let session = connect(
        ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let err = session
        .open_stats(Duration::from_secs(2))
        .await
        .expect_err("stats exec refusal should fail open_stats()");
    assert_eq!(err.kind, SshErrorKind::Channel, "{err}");

    tokio::time::timeout(Duration::from_secs(2), state.closed.notified())
        .await
        .expect("client must close channel after stats exec refusal");
    assert!(!session.is_closed(), "session itself must remain usable");

    session.disconnect().await;
}
