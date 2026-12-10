//! The server's banners (`SSH_MSG_USERAUTH_BANNER`), against an in-process server that sends one
//! and then holds a login request, as Tailscale SSH's check mode holds the "none" login until the
//! user signs in at the link in it.

mod common;

use std::borrow::Cow;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::*;
use hatoba_ssh::{
    AuthMethod, Banner, BannerWait, ConnectConfig, KeyboardInteractive, PromptRequest,
    SshErrorKind, connect,
};
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{Auth, Config, Handler, PublicKeyOffer};
use russh::{MethodKind, MethodSet, Preferred, SshId, cipher};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Sleep;
use zeroize::Zeroizing;

const CHECK: &str = "# Tailscale SSH requires an additional check.\r\n\
                     # To authenticate, visit: https://login.tailscale.com/a/1234\r\n";

#[derive(Clone, Copy)]
enum Held {
    None,
    PublicKey,
}

struct HoldingHandler {
    held: Held,
    hold: Duration,
    banner_next: Arc<AtomicBool>,
}

impl Handler for HoldingHandler {
    type Error = russh::Error;

    async fn authentication_banner(&mut self) -> Result<Option<String>, Self::Error> {
        self.banner_next.store(true, Ordering::SeqCst);
        Ok(Some(CHECK.to_owned()))
    }

    async fn auth_none(&mut self, _user: &str) -> Result<Auth, Self::Error> {
        Ok(match self.held {
            Held::None => Auth::Accept,
            Held::PublicKey => Auth::reject(),
        })
    }

    async fn auth_publickey_offered(
        &mut self,
        _user: &str,
        _offer: PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        tokio::time::sleep(self.hold).await;
        Ok(Auth::Accept)
    }
}

/// russh's server writes the banner in one piece with its answer to the request the banner came
/// with, so a handler that waits holds the banner back too. This sends the banner at once and what
/// follows it after `hold`. It finds the end of the banner's packet from the packet length, which
/// AES-GCM leaves unencrypted.
struct HoldAfterBanner {
    stream: TcpStream,
    banner_next: Arc<AtomicBool>,
    hold: Duration,
    banner_left: usize,
    held: Option<Pin<Box<Sleep>>>,
}

const GCM_TAG_LEN: usize = 16;

impl AsyncWrite for HoldAfterBanner {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        if this.banner_next.swap(false, Ordering::SeqCst) {
            let length = u32::from_be_bytes(buf[..4].try_into().unwrap()) as usize;
            this.banner_left = 4 + length + GCM_TAG_LEN;
        }
        if this.banner_left > 0 {
            let banner = &buf[..this.banner_left.min(buf.len())];
            let written = ready!(Pin::new(&mut this.stream).poll_write(cx, banner))?;
            this.banner_left -= written;
            if this.banner_left == 0 {
                this.held = Some(Box::pin(tokio::time::sleep(this.hold)));
            }
            return Poll::Ready(Ok(written));
        }
        if let Some(held) = &mut this.held {
            ready!(held.as_mut().poll(cx));
            this.held = None;
        }
        Pin::new(&mut this.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

impl AsyncRead for HoldAfterBanner {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

async fn start_holding(held: Held, hold: Duration) -> u16 {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let config = Arc::new(Config {
        keys: vec![key],
        methods: MethodSet::from(&[MethodKind::None, MethodKind::PublicKey][..]),
        auth_rejection_time: Duration::from_millis(20),
        auth_rejection_time_initial: Some(Duration::ZERO),
        server_id: SshId::Standard(Cow::Borrowed("SSH-2.0-HatobaMock_1.0 holding")),
        preferred: Preferred {
            cipher: Cow::Borrowed(&[cipher::AES_256_GCM]),
            ..Preferred::DEFAULT
        },
        ..Config::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let config = config.clone();
            tokio::spawn(async move {
                let banner_next = Arc::new(AtomicBool::new(false));
                let handler = HoldingHandler {
                    held,
                    hold,
                    banner_next: Arc::clone(&banner_next),
                };
                let stream = HoldAfterBanner {
                    stream,
                    banner_next,
                    hold: match held {
                        Held::None => hold,
                        Held::PublicKey => Duration::ZERO,
                    },
                    banner_left: 0,
                    held: None,
                };
                if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    port
}

struct Flag(Arc<AtomicBool>);

impl Drop for Flag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct Shows {
    show: bool,
    give_up: Option<Duration>,
    seen: Mutex<Vec<Banner>>,
    ended: Arc<AtomicBool>,
}

impl Shows {
    fn new(show: bool, give_up: Option<Duration>) -> Arc<Self> {
        Arc::new(Self {
            show,
            give_up,
            seen: Mutex::new(Vec::new()),
            ended: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[async_trait]
impl KeyboardInteractive for Shows {
    async fn respond(&self, _request: PromptRequest) -> Option<Vec<Zeroizing<String>>> {
        None
    }

    fn banner(&self, banner: Banner) -> Option<BannerWait> {
        self.seen.lock().unwrap().push(banner);
        if !self.show {
            return None;
        }
        let ended = Flag(Arc::clone(&self.ended));
        let give_up = self.give_up;
        Some(Box::pin(async move {
            let _ended = ended;
            match give_up {
                Some(after) => tokio::time::sleep(after).await,
                None => std::future::pending().await,
            }
        }))
    }
}

fn config(port: u16, shows: &Arc<Shows>, timeout: Duration) -> ConnectConfig {
    let mut c = ConnectConfig::new("127.0.0.1", port, "alice", AuthMethod::None);
    c.keyboard_interactive = Some(Arc::clone(shows) as Arc<dyn KeyboardInteractive>);
    c.connect_timeout = timeout;
    c
}

#[tokio::test]
async fn the_banner_is_shown_cleaned_and_its_wait_ends_with_the_answer() {
    let port = start_holding(Held::None, Duration::ZERO).await;
    let shows = Shows::new(true, None);
    let session = connect(
        config(port, &shows, Duration::from_secs(5)),
        Verifier::accepting(),
    )
    .await
    .expect("the server lets the login through");
    assert_eq!(
        *shows.seen.lock().unwrap(),
        vec![Banner {
            host: "127.0.0.1".into(),
            port,
            username: "alice".into(),
            text: "# Tailscale SSH requires an additional check.\n# To authenticate, visit: \
                   https://login.tailscale.com/a/1234"
                .into(),
        }]
    );
    assert!(shows.ended.load(Ordering::SeqCst), "the wait was dropped");
    session.disconnect().await;
}

#[tokio::test]
async fn a_login_held_after_a_banner_someone_sees_does_not_time_out() {
    let port = start_holding(Held::None, Duration::from_millis(2500)).await;
    let shows = Shows::new(true, None);
    let started = Instant::now();
    let session = connect(
        config(port, &shows, Duration::from_secs(1)),
        Verifier::accepting(),
    )
    .await
    .expect("waiting on the server after the banner is excluded");
    assert!(started.elapsed() >= Duration::from_millis(2500));
    session.disconnect().await;
}

#[tokio::test]
async fn a_banner_nobody_sees_leaves_the_timeout_running() {
    let port = start_holding(Held::None, Duration::from_secs(10)).await;
    let shows = Shows::new(false, None);
    let started = Instant::now();
    let err = connect(
        config(port, &shows, Duration::from_secs(1)),
        Verifier::accepting(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Timeout, "{err}");
    assert!(err.message.contains("authentication"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(shows.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn giving_up_on_a_banner_cancels_the_login() {
    let port = start_holding(Held::None, Duration::from_secs(10)).await;
    let shows = Shows::new(true, Some(Duration::from_millis(200)));
    let started = Instant::now();
    let err = connect(
        config(port, &shows, Duration::from_secs(5)),
        Verifier::accepting(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Cancelled, "{err}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn a_banner_waits_only_on_the_request_it_came_with() {
    // The banner comes with the "none" probe, which the server rejects at once, and the server
    // then holds the public key request: neither the pause nor giving up on the banner reaches it.
    let port = start_holding(Held::PublicKey, Duration::from_secs(10)).await;
    let shows = Shows::new(true, Some(Duration::from_millis(300)));
    let mut c = config(port, &shows, Duration::from_secs(1));
    c.auth = key_auth("ed25519", None);
    let started = Instant::now();
    let err = connect(c, Verifier::accepting()).await.unwrap_err();
    assert_eq!(err.kind, SshErrorKind::Timeout, "{err}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(shows.ended.load(Ordering::SeqCst), "the wait was dropped");
}
