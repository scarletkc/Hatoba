//! Runs against the scripted in-process SSH server and small proxies written here. No sshd needed.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use common::ask_server::*;
use common::*;
use hatoba_ssh::{
    AuthMethod, ConnectConfig, ProxyConfig, ProxyKind, SshErrorKind, connect, tcp_probe_via,
};
use russh::MethodKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use zeroize::Zeroizing;

/// The only name the test proxies can reach. It does not resolve anywhere, so a connection
/// that works proves the name went to the proxy rather than to this machine's resolver.
const SERVER_NAME: &str = "ssh.hatoba.test";

struct TestProxy {
    port: u16,
    targets: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone, Copy)]
struct Behaviour {
    kind: ProxyKind,
    credentials: Option<(&'static str, &'static str)>,
    confirm_first: bool,
}

impl TestProxy {
    fn targets(&self) -> Vec<String> {
        self.targets.lock().unwrap().clone()
    }

    fn config(&self, kind: ProxyKind, credentials: Option<(&str, &str)>) -> ProxyConfig {
        let mut proxy = ProxyConfig::new(kind, "127.0.0.1", self.port);
        if let Some((user, pass)) = credentials {
            proxy.username = user.to_owned();
            proxy.password = Zeroizing::new(pass.to_owned());
        }
        proxy
    }
}

async fn start_proxy(behaviour: Behaviour, upstream: Option<u16>) -> TestProxy {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let targets = Arc::new(Mutex::new(Vec::new()));
    let seen = targets.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let _ = match behaviour.kind {
                    ProxyKind::Socks5 => serve_socks5(client, behaviour, upstream, seen).await,
                    ProxyKind::Http => serve_http(client, behaviour, upstream, seen).await,
                };
            });
        }
    });
    TestProxy { port, targets }
}

async fn dial(host: &str, port: u16, upstream: Option<u16>) -> Option<TcpStream> {
    if host != SERVER_NAME || Some(port) != upstream {
        return None;
    }
    TcpStream::connect(("127.0.0.1", port)).await.ok()
}

async fn serve_socks5(
    mut client: TcpStream,
    behaviour: Behaviour,
    upstream: Option<u16>,
    seen: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Ok(());
    }
    let mut methods = vec![0u8; usize::from(head[1])];
    client.read_exact(&mut methods).await?;
    if let Some((user, pass)) = behaviour.credentials {
        if !methods.contains(&2) {
            return client.write_all(&[5, 0xff]).await;
        }
        client.write_all(&[5, 2]).await?;
        let mut ver_len = [0u8; 2];
        client.read_exact(&mut ver_len).await?;
        let mut got_user = vec![0u8; usize::from(ver_len[1])];
        client.read_exact(&mut got_user).await?;
        let mut pass_len = [0u8; 1];
        client.read_exact(&mut pass_len).await?;
        let mut got_pass = vec![0u8; usize::from(pass_len[0])];
        client.read_exact(&mut got_pass).await?;
        let ok = got_user == user.as_bytes() && got_pass == pass.as_bytes();
        client.write_all(&[1, u8::from(!ok)]).await?;
        if !ok {
            return Ok(());
        }
    } else {
        client.write_all(&[5, 0]).await?;
    }
    let mut request = [0u8; 4];
    client.read_exact(&mut request).await?;
    let host = match request[3] {
        3 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await?;
            let mut name = vec![0u8; usize::from(len[0])];
            client.read_exact(&mut name).await?;
            String::from_utf8(name).unwrap()
        }
        1 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        _ => return Ok(()),
    };
    let mut port = [0u8; 2];
    client.read_exact(&mut port).await?;
    let port = u16::from_be_bytes(port);
    seen.lock().unwrap().push(format!("{host}:{port}"));
    let success = [5, 0, 0, 1, 127, 0, 0, 1, 0, 0];
    if behaviour.confirm_first {
        client.write_all(&success).await?;
    }
    match dial(&host, port, upstream).await {
        Some(mut server) => {
            if !behaviour.confirm_first {
                client.write_all(&success).await?;
            }
            tokio::io::copy_bidirectional(&mut client, &mut server).await?;
        }
        None if !behaviour.confirm_first => {
            client.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        }
        None => {}
    }
    Ok(())
}

async fn serve_http(
    mut client: TcpStream,
    behaviour: Behaviour,
    upstream: Option<u16>,
    seen: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        client.read_exact(&mut byte).await?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let target = head
        .strip_prefix("CONNECT ")
        .and_then(|rest| rest.split(' ').next())
        .unwrap_or_default()
        .to_owned();
    seen.lock().unwrap().push(target.clone());
    if let Some((user, pass)) = behaviour.credentials {
        let want = format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
        );
        if !head.contains(&want) {
            return client
                .write_all(
                    b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
        }
    }
    let (host, port) = target.rsplit_once(':').unwrap_or_default();
    match dial(host, port.parse().unwrap_or(0), upstream).await {
        Some(mut server) => {
            client
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await?;
            tokio::io::copy_bidirectional(&mut client, &mut server).await?;
        }
        None => {
            client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await?;
        }
    }
    Ok(())
}

async fn server() -> AskServer {
    start_ask_server(AskScript::offering(&[MethodKind::Password])).await
}

fn config(port: u16, proxy: ProxyConfig) -> ConnectConfig {
    let mut cfg = ConnectConfig::new(
        SERVER_NAME,
        port,
        "alice",
        AuthMethod::Password(Zeroizing::new(ASK_PASSWORD.to_owned())),
    );
    cfg.proxy = Some(proxy);
    cfg.connect_timeout = Duration::from_secs(10);
    cfg
}

fn socks(credentials: Option<(&'static str, &'static str)>) -> Behaviour {
    Behaviour {
        kind: ProxyKind::Socks5,
        credentials,
        confirm_first: false,
    }
}

fn http(credentials: Option<(&'static str, &'static str)>) -> Behaviour {
    Behaviour {
        kind: ProxyKind::Http,
        ..socks(credentials)
    }
}

#[tokio::test]
async fn socks5_carries_the_session_and_resolves_the_name() {
    let server = server().await;
    let proxy = start_proxy(socks(None), Some(server.port)).await;
    let verifier = Verifier::accepting();
    let session = connect(
        config(server.port, proxy.config(ProxyKind::Socks5, None)),
        verifier.clone(),
    )
    .await
    .expect("connected through the proxy");
    assert_eq!(
        proxy.targets(),
        vec![format!("{SERVER_NAME}:{}", server.port)]
    );
    // The host key is checked for the server, not the proxy.
    let calls = verifier.calls();
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1),
        (SERVER_NAME, server.port)
    );
    assert!(session.latency_ms() >= 1);
    let settled = tokio::time::timeout(Duration::from_secs(5), session.wait_latency_ms())
        .await
        .expect("proxy ping should settle");
    assert!(settled >= 1);
    assert_eq!(session.latency_ms(), settled);
    assert_eq!(session.settled_latency_ms(), Some(settled));
    session.disconnect().await;
}

#[tokio::test]
async fn proxy_credentials() {
    let server = server().await;
    let creds = Some(("proxyuser", "proxy-pass"));
    for behaviour in [socks(creds), http(creds)] {
        let proxy = start_proxy(behaviour, Some(server.port)).await;
        let session = connect(
            config(server.port, proxy.config(behaviour.kind, creds)),
            Verifier::accepting(),
        )
        .await
        .expect("right proxy credentials");
        session.disconnect().await;

        let err = connect(
            config(
                server.port,
                proxy.config(behaviour.kind, Some(("proxyuser", "wrong"))),
            ),
            Verifier::accepting(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::ProxyAuth, "{err}");
        assert!(!err.message.contains("wrong"), "{err}");

        let err = connect(
            config(server.port, proxy.config(behaviour.kind, None)),
            Verifier::accepting(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::ProxyAuth, "{err}");
    }
    assert!(server.received().iter().all(|p| p == ASK_PASSWORD));
}

#[tokio::test]
async fn http_connect_carries_the_session() {
    let server = server().await;
    let proxy = start_proxy(http(None), Some(server.port)).await;
    let session = connect(
        config(server.port, proxy.config(ProxyKind::Http, None)),
        Verifier::accepting(),
    )
    .await
    .expect("connected through the HTTP proxy");
    assert_eq!(
        proxy.targets(),
        vec![format!("{SERVER_NAME}:{}", server.port)]
    );
    session.disconnect().await;
}

#[tokio::test]
async fn unreachable_servers_and_proxies() {
    let server = server().await;
    let wrong_port = free_port();

    let proxy = start_proxy(socks(None), Some(server.port)).await;
    let err = connect(
        config(wrong_port, proxy.config(ProxyKind::Socks5, None)),
        Verifier::accepting(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Unreachable, "{err}");

    let proxy = start_proxy(http(None), Some(server.port)).await;
    let err = connect(
        config(wrong_port, proxy.config(ProxyKind::Http, None)),
        Verifier::accepting(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Proxy, "{err}");
    assert!(err.message.contains("HTTP 502"), "{err}");

    let proxy = start_proxy(
        Behaviour {
            confirm_first: true,
            ..socks(None)
        },
        Some(server.port),
    )
    .await;
    let err = connect(
        config(wrong_port, proxy.config(ProxyKind::Socks5, None)),
        Verifier::accepting(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Proxy, "{err}");
    assert!(
        err.message.contains("closed before the SSH handshake"),
        "{err}"
    );

    let nothing = ProxyConfig::new(ProxyKind::Socks5, "127.0.0.1", free_port());
    let err = connect(config(server.port, nothing), Verifier::accepting())
        .await
        .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::ProxyUnreachable, "{err}");

    let proxy = start_proxy(socks(None), Some(server.port)).await;
    let err = connect(
        config(server.port, proxy.config(ProxyKind::Http, None)),
        Verifier::accepting(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Proxy, "{err}");
}

#[tokio::test]
async fn probes_go_through_the_proxy_and_wait_for_the_server() {
    let server = server().await;
    let timeout = Duration::from_secs(3);
    let proxy = start_proxy(socks(None), Some(server.port)).await;
    let cfg = proxy.config(ProxyKind::Socks5, None);
    assert!(
        tcp_probe_via(Some(&cfg), SERVER_NAME, server.port, timeout)
            .await
            .is_some()
    );
    assert!(
        tcp_probe_via(None, SERVER_NAME, server.port, timeout)
            .await
            .is_none()
    );

    // A proxy that confirms at once does not make a missing server look online.
    let eager = start_proxy(
        Behaviour {
            confirm_first: true,
            ..socks(None)
        },
        Some(server.port),
    )
    .await;
    let cfg = eager.config(ProxyKind::Socks5, None);
    assert!(
        tcp_probe_via(Some(&cfg), SERVER_NAME, free_port(), timeout)
            .await
            .is_none()
    );
    assert!(
        tcp_probe_via(Some(&cfg), SERVER_NAME, server.port, timeout)
            .await
            .is_some()
    );
}

struct PingTestHandler {
    armed: Arc<std::sync::atomic::AtomicBool>,
}

impl russh::server::Handler for PingTestHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<russh::server::Auth, Self::Error> {
        self.armed.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(russh::server::Auth::Accept)
    }
}

async fn start_gated_proxy_server() -> (
    u16,
    u16,
    Arc<tokio::sync::Notify>,
    tokio::sync::watch::Sender<bool>,
) {
    use std::sync::atomic::{AtomicBool, Ordering};

    let key = russh::keys::PrivateKey::random(
        &mut russh::keys::key::safe_rng(),
        russh::keys::Algorithm::Ed25519,
    )
    .unwrap();
    let ssh_cfg = Arc::new(russh::server::Config {
        keys: vec![key],
        methods: russh::MethodSet::from(&[MethodKind::None][..]),
        auth_rejection_time: Duration::from_millis(20),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..russh::server::Config::default()
    });
    let ssh_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ssh_port = ssh_listener.local_addr().unwrap().port();
    let armed = Arc::new(AtomicBool::new(false));
    let armed_srv = Arc::clone(&armed);
    tokio::spawn(async move {
        while let Ok((stream, _)) = ssh_listener.accept().await {
            let ssh_cfg = Arc::clone(&ssh_cfg);
            let handler = PingTestHandler {
                armed: Arc::clone(&armed_srv),
            };
            tokio::spawn(async move {
                if let Ok(running) = russh::server::run_stream(ssh_cfg, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });

    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = proxy_listener.local_addr().unwrap().port();
    let ping_held = Arc::new(tokio::sync::Notify::new());
    let ping_held_proxy = Arc::clone(&ping_held);
    let (release_tx, release_rx) = tokio::sync::watch::channel(false);

    tokio::spawn(async move {
        while let Ok((mut client, _)) = proxy_listener.accept().await {
            let armed = Arc::clone(&armed);
            let ping_held = Arc::clone(&ping_held_proxy);
            let mut release_rx = release_rx.clone();
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                if client.read_exact(&mut head).await.is_err() {
                    return;
                }
                let mut methods = vec![0u8; usize::from(head[1])];
                if client.read_exact(&mut methods).await.is_err() {
                    return;
                }
                let _ = client.write_all(&[5, 0]).await;
                let mut req = [0u8; 4];
                if client.read_exact(&mut req).await.is_err() {
                    return;
                }
                let mut len = [0u8; 1];
                let _ = client.read_exact(&mut len).await;
                let mut name = vec![0u8; usize::from(len[0]) + 2];
                let _ = client.read_exact(&mut name).await;
                let _ = client.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await;
                let Ok(upstream) = TcpStream::connect(("127.0.0.1", ssh_port)).await else {
                    return;
                };
                let _ = client.set_nodelay(true);
                let _ = upstream.set_nodelay(true);
                let (mut cr, mut cw) = client.into_split();
                let (mut sr, mut sw) = upstream.into_split();

                let c2s = tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = cr.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if armed.load(Ordering::SeqCst) {
                            ping_held.notify_one();
                            if release_rx.wait_for(|&go| go).await.is_err() {
                                break;
                            }
                        }
                        if sw.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                    let _ = sw.shutdown().await;
                });
                let s2c = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut sr, &mut cw).await;
                    let _ = cw.shutdown().await;
                });
                let _ = tokio::join!(c2s, s2c);
            });
        }
    });

    (ssh_port, proxy_port, ping_held, release_tx)
}

#[tokio::test]
async fn proxied_connect_does_not_block_on_ping_and_updates_latency() {
    let (ssh_port, proxy_port, ping_held, release_tx) = start_gated_proxy_server().await;
    let mut cfg = ConnectConfig::new(SERVER_NAME, ssh_port, "alice", AuthMethod::None);
    cfg.proxy = Some(ProxyConfig::new(ProxyKind::Socks5, "127.0.0.1", proxy_port));
    cfg.connect_timeout = Duration::from_secs(5);

    // The proxy holds the post-auth keepalive ping until `release_tx` opens, so a blocking ping
    // inside `connect()` would time out here instead of returning immediately.
    let session = tokio::time::timeout(Duration::from_secs(5), connect(cfg, Verifier::accepting()))
        .await
        .expect("connect() must not block waiting for the proxy keepalive ping")
        .expect("proxied connect should succeed");

    assert!(session.latency_ms() >= 1);
    assert_eq!(session.settled_latency_ms(), None);

    tokio::time::timeout(Duration::from_secs(2), ping_held.notified())
        .await
        .expect("background proxy ping should be sent");
    tokio::time::sleep(Duration::from_millis(120)).await;
    let _ = release_tx.send(true);

    let settled = tokio::time::timeout(Duration::from_secs(5), session.wait_latency_ms())
        .await
        .expect("wait_latency_ms should resolve once the ping answers");
    assert!(
        settled >= 100,
        "expected latency to update to the measured ping RTT (>= 100 ms), got {settled} ms"
    );
    assert_eq!(session.latency_ms(), settled);
    assert_eq!(session.settled_latency_ms(), Some(settled));

    session.disconnect().await;
}

#[tokio::test]
async fn direct_connect_has_settled_latency_immediately() {
    let (ssh_port, _proxy_port, _ping_held, _release_tx) = start_gated_proxy_server().await;
    let cfg = ConnectConfig::new("127.0.0.1", ssh_port, "alice", AuthMethod::None);
    let session = connect(cfg, Verifier::accepting()).await.unwrap();
    let latency = session.latency_ms();
    assert!(latency >= 1);
    assert_eq!(session.settled_latency_ms(), Some(latency));
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), session.wait_latency_ms())
            .await
            .unwrap(),
        latency
    );
    session.disconnect().await;
}

#[tokio::test]
async fn disconnect_while_proxy_ping_is_in_flight_settles_immediately() {
    let (ssh_port, proxy_port, ping_held, _release_tx) = start_gated_proxy_server().await;
    let mut cfg = ConnectConfig::new(SERVER_NAME, ssh_port, "alice", AuthMethod::None);
    cfg.proxy = Some(ProxyConfig::new(ProxyKind::Socks5, "127.0.0.1", proxy_port));
    cfg.connect_timeout = Duration::from_secs(5);

    let session = connect(cfg, Verifier::accepting()).await.unwrap();
    let fallback = session.latency_ms();
    assert!(fallback >= 1);
    tokio::time::timeout(Duration::from_secs(2), ping_held.notified())
        .await
        .expect("background proxy ping should be sent");

    session.disconnect().await;
    let settled = tokio::time::timeout(Duration::from_secs(1), session.wait_latency_ms())
        .await
        .expect("disconnecting must settle wait_latency_ms without waiting for ping timeout");
    assert_eq!(settled, fallback);
    assert_eq!(session.settled_latency_ms(), Some(fallback));
}
