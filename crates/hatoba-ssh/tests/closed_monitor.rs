//! Event-driven session close detection (local disconnect, remote disconnect, abrupt transport
//! drop, and jump host death) against in-process SSH servers. No `sshd` needed.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::Verifier;
use hatoba_ssh::{AuthMethod, ConnectConfig, JumpHop, SshErrorKind, connect};
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{Auth, ChannelOpenHandle, Config, Handle, Handler, Msg, Session};
use russh::{Channel, Disconnect, MethodKind, MethodSet};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

struct SimpleHandler {
    handles: Arc<Mutex<Vec<Handle>>>,
    connected: Arc<Notify>,
}

impl Handler for SimpleHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn auth_succeeded(&mut self, session: &mut Session) -> Result<(), Self::Error> {
        self.handles.lock().unwrap().push(session.handle());
        self.connected.notify_one();
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let port = u16::try_from(port_to_connect).unwrap_or(0);
        if let Ok(mut target) = TcpStream::connect((host_to_connect, port)).await {
            reply.accept().await;
            tokio::spawn(async move {
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut target).await;
            });
        }
        Ok(())
    }
}

struct MockServer {
    port: u16,
    handles: Arc<Mutex<Vec<Handle>>>,
    connected: Arc<Notify>,
}

impl MockServer {
    async fn start() -> Self {
        let key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let config = Arc::new(Config {
            keys: vec![key],
            methods: MethodSet::from(&[MethodKind::None][..]),
            auth_rejection_time: Duration::from_millis(20),
            auth_rejection_time_initial: Some(Duration::ZERO),
            ..Config::default()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handles = Arc::new(Mutex::new(Vec::new()));
        let connected = Arc::new(Notify::new());
        let handles_srv = Arc::clone(&handles);
        let connected_srv = Arc::clone(&connected);

        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let config = Arc::clone(&config);
                let handler = SimpleHandler {
                    handles: Arc::clone(&handles_srv),
                    connected: Arc::clone(&connected_srv),
                };
                tokio::spawn(async move {
                    if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });

        Self {
            port,
            handles,
            connected,
        }
    }

    async fn disconnect_all(&self, reason: &str) {
        let handles = self.handles.lock().unwrap().clone();
        for handle in handles {
            let _ = handle
                .disconnect(
                    Disconnect::ByApplication,
                    reason.to_owned(),
                    "en".to_owned(),
                )
                .await;
        }
    }
}

struct SeverableRelay {
    port: u16,
    tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl SeverableRelay {
    async fn start(upstream: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let tasks = Arc::new(Mutex::new(Vec::new()));
        let tasks_srv = Arc::clone(&tasks);

        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let task = tokio::spawn(async move {
                    let Ok(mut server) = TcpStream::connect(("127.0.0.1", upstream)).await else {
                        return;
                    };
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                });
                tasks_srv.lock().unwrap().push(task);
            }
        });

        Self { port, tasks }
    }

    fn sever(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

#[tokio::test]
async fn local_disconnect_wakes_closed_with_local_reason() {
    let server = MockServer::start().await;
    let session = connect(
        ConnectConfig::new("127.0.0.1", server.port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();
    assert!(!session.is_closed());

    let closed_session = session.clone();
    let waiter = tokio::spawn(async move { closed_session.closed().await });

    session.disconnect().await;
    let err = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("closed() should wake immediately on local disconnect")
        .unwrap();
    assert!(session.is_closed());
    assert_eq!(err.kind, SshErrorKind::Disconnected);
    assert!(err.message.contains("client"), "{err}");
}

#[tokio::test]
async fn remote_disconnect_wakes_closed_with_server_message() {
    let server = MockServer::start().await;
    let session = connect(
        ConnectConfig::new("127.0.0.1", server.port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), server.connected.notified())
        .await
        .expect("server should record connection");

    let closed_session = session.clone();
    let waiter = tokio::spawn(async move { closed_session.closed().await });

    server.disconnect_all("scheduled maintenance").await;
    let err = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("closed() should wake immediately on remote disconnect")
        .unwrap();
    assert!(session.is_closed());
    assert_eq!(err.kind, SshErrorKind::Disconnected);
    assert!(err.message.contains("scheduled maintenance"), "{err}");
}

#[tokio::test]
async fn abrupt_transport_drop_wakes_closed_immediately() {
    let server = MockServer::start().await;
    let relay = SeverableRelay::start(server.port).await;
    let session = connect(
        ConnectConfig::new("127.0.0.1", relay.port, "alice", AuthMethod::None),
        Verifier::accepting(),
    )
    .await
    .unwrap();

    let closed_session = session.clone();
    let waiter = tokio::spawn(async move { closed_session.closed().await });

    let started = Instant::now();
    relay.sever();

    let err = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("closed() should wake on abrupt transport drop")
        .unwrap();
    assert!(session.is_closed());
    assert_eq!(err.kind, SshErrorKind::Disconnected);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "abrupt drop took too long: {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn jump_host_death_wakes_inner_session_closed() {
    let jump_server = MockServer::start().await;
    let target_server = MockServer::start().await;
    let jump_relay = SeverableRelay::start(jump_server.port).await;

    let mut cfg = ConnectConfig::new("127.0.0.1", target_server.port, "alice", AuthMethod::None);
    cfg.jump = vec![JumpHop {
        host: "127.0.0.1".to_owned(),
        port: jump_relay.port,
        username: "alice".to_owned(),
        auth: AuthMethod::None,
        agent_sockets: Vec::new(),
    }];

    let session = connect(cfg, Verifier::accepting()).await.unwrap();
    assert!(!session.is_closed());

    let closed_session = session.clone();
    let waiter = tokio::spawn(async move { closed_session.closed().await });

    let started = Instant::now();
    jump_relay.sever();

    let err = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("closed() should wake when jump host dies")
        .unwrap();
    assert!(session.is_closed());
    assert_eq!(err.kind, SshErrorKind::Disconnected);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "jump host death took too long: {:?}",
        started.elapsed()
    );
}
