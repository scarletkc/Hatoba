use std::future::{Future, poll_fn};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use russh::MethodKind;
use russh::MethodSet;
use russh::client::{Handle, KeyboardInteractiveAuthResponse};
use russh::keys::PrivateKeyWithHashAlg;
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_key::HashAlg;
use tokio::sync::{Mutex, mpsc};
use zeroize::Zeroizing;

use crate::agent;
use crate::error::{SshError, SshErrorKind};
use crate::handler::{ClientHandler, CloseReason, SessionShared};
use crate::interactive::{BannerWait, KeyboardInteractive, Prompt, PromptRequest};
use crate::keys;
use crate::net::ConnectClock;
use crate::session::AuthMethod;

/// Safety valve against servers that keep asking forever.
const MAX_KI_ROUNDS: usize = 10;

pub(crate) struct AuthContext<'a> {
    pub host: &'a str,
    pub port: u16,
    pub username: &'a str,
    pub interactive: Option<&'a Arc<dyn KeyboardInteractive>>,
    pub clock: &'a Arc<ConnectClock>,
    pub shared: &'a Arc<SessionShared>,
    pub agent_sockets: &'a [String],
    pub banners: &'a Mutex<mpsc::UnboundedReceiver<BannerWait>>,
}

/// Waits for the server's answer to an authentication request. A banner that comes meanwhile
/// and that someone sees ([`KeyboardInteractive::banner`]) pauses the connect timeout until the
/// answer, since the server may hold the login until the user acts on it, as Tailscale SSH's check
/// mode does until they sign in at the link it sends. The user giving up first cancels the login.
async fn answer<F: Future>(ctx: &AuthContext<'_>, request: F) -> Result<F::Output, SshError> {
    let mut banners = ctx.banners.lock().await;
    let mut waits: Vec<BannerWait> = Vec::new();
    let mut paused = None;
    tokio::pin!(request);
    let answer = loop {
        tokio::select! {
            answer = &mut request => break Ok(answer),
            Some(wait) = banners.recv() => {
                paused.get_or_insert_with(|| ctx.clock.pause());
                waits.push(wait);
            }
            () = any_ended(&mut waits) => break Err(SshError::cancelled()),
        }
    };
    while banners.try_recv().is_ok() {}
    answer
}

fn any_ended(waits: &mut [BannerWait]) -> impl Future<Output = ()> + '_ {
    poll_fn(move |cx| {
        if waits.iter_mut().any(|w| w.as_mut().poll(cx).is_ready()) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
}

pub(crate) async fn authenticate(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
    auth: &AuthMethod,
) -> Result<(), SshError> {
    // Probe with "none": it succeeds on open servers and otherwise tells us
    // which methods are offered, so we do not burn attempts on methods the
    // server has disabled.
    let offered = match answer(ctx, handle.authenticate_none(ctx.username)).await?? {
        russh::client::AuthResult::Success => return Ok(()),
        russh::client::AuthResult::Failure {
            remaining_methods, ..
        } => {
            fail_if_disconnected(ctx, &remaining_methods)?;
            remaining_methods
        }
    };

    match auth {
        AuthMethod::None => Err(auth_failed(
            "the server requires authentication",
            Some(&offered),
        )),
        AuthMethod::Password(password) => password_auth(handle, ctx, password, &offered).await,
        AuthMethod::PrivateKey {
            openssh,
            passphrase,
        } => {
            let key =
                keys::load_for_auth(openssh.as_str(), passphrase.as_ref().map(|p| p.as_str()))
                    .await?;
            let key = Arc::new(key);
            let hash = if key.algorithm().is_rsa() {
                handle.best_supported_rsa_hash().await?.flatten()
            } else {
                None
            };
            let request =
                handle.authenticate_publickey(ctx.username, PrivateKeyWithHashAlg::new(key, hash));
            let result = answer(ctx, request).await??;
            finish(handle, ctx, result, "the server rejected the private key").await
        }
        AuthMethod::Agent => agent_auth(handle, ctx).await,
        AuthMethod::AgentThenAsk => agent_then_ask(handle, ctx, &offered).await,
        AuthMethod::Ask => ask(handle, ctx, &offered).await,
    }
}

/// Start of the error [`AuthMethod::AgentThenAsk`] fails with when the server hangs up while the
/// ssh-agent identities are tried, as OpenSSH does after `MaxAuthTries` rejections.
/// [`crate::connect`] then connects again with [`AuthMethod::Ask`].
const AGENT_EXHAUSTED: &str =
    "the server closed the connection while ssh-agent identities were tried";

pub(crate) fn agent_exhausted(err: &SshError) -> bool {
    err.kind == SshErrorKind::Disconnected && err.message.starts_with(AGENT_EXHAUSTED)
}

async fn agent_then_ask(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
    offered: &MethodSet,
) -> Result<(), SshError> {
    let exhausted =
        |e: SshError| SshError::disconnected(format!("{AGENT_EXHAUSTED}: {}", e.message));
    let mut rejected = false;
    if offered.contains(&MethodKind::PublicKey) {
        match agent_auth(handle, ctx).await {
            Ok(()) => return Ok(()),
            Err(e) if e.kind == SshErrorKind::Disconnected => return Err(exhausted(e)),
            Err(e) if matches!(e.kind, SshErrorKind::AuthFailed | SshErrorKind::Other) => {
                tracing::debug!("ssh-agent did not authenticate: {}", e.message);
                rejected = e.kind == SshErrorKind::AuthFailed;
            }
            Err(e) => return Err(e),
        }
    }
    match ask(handle, ctx, offered).await {
        // Some servers hang up on the first request after the last rejection they allow.
        Err(e) if rejected && e.kind == SshErrorKind::Disconnected => Err(exhausted(e)),
        done => done,
    }
}

/// [`AuthMethod::Ask`]. Like `ssh`, keyboard-interactive comes first, since the server's own
/// prompts may ask for more than a password; when it fails, a password is asked if the server
/// also takes one.
async fn ask(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
    offered: &MethodSet,
) -> Result<(), SshError> {
    let password = offered.contains(&MethodKind::Password);
    if offered.contains(&MethodKind::KeyboardInteractive) {
        match keyboard_interactive(handle, ctx, None).await {
            Err(e) if e.kind == SshErrorKind::AuthFailed && password => {
                tracing::debug!("keyboard-interactive failed: {}", e.message);
            }
            done => return done,
        }
    }
    if !password {
        return Err(auth_failed(
            "the server takes no password or keyboard-interactive login",
            Some(offered),
        ));
    }
    let Some(callback) = ctx.interactive else {
        return Err(SshError::new(
            SshErrorKind::AuthFailed,
            "the server asks for a password but no handler is available",
        ));
    };
    let request = PromptRequest {
        host: ctx.host.to_owned(),
        port: ctx.port,
        username: ctx.username.to_owned(),
        password: true,
        name: String::new(),
        instructions: String::new(),
        prompts: vec![Prompt {
            text: "Password: ".to_owned(),
            echo: false,
        }],
    };
    let answers = {
        let _pause = ctx.clock.pause();
        callback.respond(request).await
    };
    let Some(password) = answers.and_then(|a| a.into_iter().next()) else {
        return Err(SshError::cancelled());
    };
    let request = handle.authenticate_password(ctx.username, password.as_str());
    let result = answer(ctx, request).await??;
    finish(handle, ctx, result, "the server rejected the password").await
}

async fn password_auth(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
    password: &Zeroizing<String>,
    offered: &MethodSet,
) -> Result<(), SshError> {
    let has_password = offered.contains(&MethodKind::Password);
    let has_ki = offered.contains(&MethodKind::KeyboardInteractive);

    if has_password || !has_ki {
        let request = handle.authenticate_password(ctx.username, password.as_str());
        let result = answer(ctx, request).await??;
        return finish(handle, ctx, result, "the server rejected the password").await;
    }
    // PasswordAuthentication is off but keyboard-interactive (PAM) is on:
    // the first password-looking prompt is answered with the saved password.
    keyboard_interactive(handle, ctx, Some(password)).await
}

async fn finish(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
    result: russh::client::AuthResult,
    rejected: &str,
) -> Result<(), SshError> {
    match result {
        russh::client::AuthResult::Success => Ok(()),
        russh::client::AuthResult::Failure {
            remaining_methods,
            partial_success,
        } => {
            fail_if_disconnected(ctx, &remaining_methods)?;
            if partial_success && remaining_methods.contains(&MethodKind::KeyboardInteractive) {
                keyboard_interactive(handle, ctx, None).await
            } else {
                Err(auth_failed(rejected, Some(&remaining_methods)))
            }
        }
    }
}

/// russh reports a dropped connection as "failure with no methods left".
fn fail_if_disconnected(ctx: &AuthContext<'_>, remaining: &MethodSet) -> Result<(), SshError> {
    if !remaining.is_empty() || !ctx.shared.is_closed() {
        return Ok(());
    }
    Err(connection_lost(ctx))
}

fn connection_lost(ctx: &AuthContext<'_>) -> SshError {
    match ctx.shared.reason() {
        Some(CloseReason::Error(e)) => e.with_context("connection lost during authentication"),
        Some(CloseReason::Remote { detail, .. }) => {
            SshError::disconnected(format!("{detail} (during authentication)"))
        }
        _ => SshError::disconnected("the server closed the connection during authentication"),
    }
}

fn auth_failed(what: &str, offered: Option<&MethodSet>) -> SshError {
    let methods = offered
        .filter(|m| !m.is_empty())
        .map(|m| m.iter().map(<&str>::from).collect::<Vec<_>>().join(", "))
        .map(|m| format!(" (server accepts: {m})"))
        .unwrap_or_default();
    SshError::new(SshErrorKind::AuthFailed, format!("{what}{methods}"))
}

/// The first lone password-looking prompt is answered with `password` (once), if given.
async fn keyboard_interactive(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
    password: Option<&Zeroizing<String>>,
) -> Result<(), SshError> {
    let mut password_unused = password;
    let mut response = answer(
        ctx,
        handle.authenticate_keyboard_interactive_start(ctx.username, None),
    )
    .await??;

    for _ in 0..MAX_KI_ROUNDS {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(()),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods, ..
            } => {
                fail_if_disconnected(ctx, &remaining_methods)?;
                return Err(auth_failed(
                    if password.is_some() {
                        "the server rejected the password (keyboard-interactive)"
                    } else {
                        "keyboard-interactive authentication failed"
                    },
                    Some(&remaining_methods),
                ));
            }
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                let answers: Vec<Zeroizing<String>> = if prompts.is_empty() {
                    Vec::new()
                } else if is_lone_password_prompt(&prompts)
                    && let Some(pw) = password_unused.take()
                {
                    vec![Zeroizing::new(pw.to_string())]
                } else {
                    let Some(callback) = ctx.interactive else {
                        return Err(SshError::new(
                            SshErrorKind::AuthFailed,
                            "the server requires interactive input (for example a verification code) but no handler is available",
                        ));
                    };
                    let request = PromptRequest {
                        host: ctx.host.to_owned(),
                        port: ctx.port,
                        username: ctx.username.to_owned(),
                        password: false,
                        name,
                        instructions,
                        prompts: prompts
                            .into_iter()
                            .map(|p| Prompt {
                                text: p.prompt,
                                echo: p.echo,
                            })
                            .collect(),
                    };
                    let expected = request.prompts.len();
                    let _pause = ctx.clock.pause();
                    let Some(answers) = callback.respond(request).await else {
                        return Err(SshError::cancelled());
                    };
                    if answers.len() != expected {
                        return Err(SshError::other(
                            "keyboard-interactive handler returned the wrong number of answers",
                        ));
                    }
                    answers
                };
                let request = handle.authenticate_keyboard_interactive_respond(
                    answers.iter().map(|a| a.as_str().to_owned()).collect(),
                );
                response = answer(ctx, request).await??;
            }
        }
    }
    Err(SshError::new(
        SshErrorKind::AuthFailed,
        "too many keyboard-interactive rounds",
    ))
}

fn is_lone_password_prompt(prompts: &[russh::client::Prompt]) -> bool {
    prompts.len() == 1 && prompts[0].prompt.to_ascii_lowercase().contains("password")
}

/// Caps how long an interactive agent confirmation (e.g. hardware-key touch) may pause the
/// connect timeout. While `auth_sign` runs, russh's session task is waiting on the signature and
/// cannot observe a server disconnect (such as OpenSSH's `LoginGraceTime`), so an unbounded pause
/// would hang the sign-in indefinitely.
const AGENT_SIGN_PAUSE_LIMIT: Duration = Duration::from_secs(120);

struct AgentSigner<'a, S> {
    agent: &'a mut S,
    clock: &'a Arc<ConnectClock>,
    pause: bool,
}

impl<S: russh::Signer + Send> russh::Signer for AgentSigner<'_, S>
where
    S::Error: Send,
{
    type Error = S::Error;

    async fn auth_sign(
        &mut self,
        key: &AgentIdentity,
        hash_alg: Option<HashAlg>,
        to_sign: Vec<u8>,
    ) -> Result<Vec<u8>, Self::Error> {
        // Pause only while the agent itself signs (after PK_OK), so hardware/password-manager
        // prompts do not trip the connect timeout while a stalled server still does.
        if !self.pause {
            return self.agent.auth_sign(key, hash_alg, to_sign).await;
        }
        let pause = self.clock.pause();
        let sign = self.agent.auth_sign(key, hash_alg, to_sign);
        tokio::pin!(sign);
        let early = tokio::select! {
            signed = &mut sign => Some(signed),
            () = tokio::time::sleep(AGENT_SIGN_PAUSE_LIMIT) => None,
        };
        if let Some(signed) = early {
            return signed;
        }
        drop(pause);
        sign.await
    }
}

async fn agent_auth(
    handle: &mut Handle<ClientHandler>,
    ctx: &AuthContext<'_>,
) -> Result<(), SshError> {
    let (mut agent, identities) = agent::connect(ctx.agent_sockets).await?;
    if identities.is_empty() {
        return Err(SshError::new(
            SshErrorKind::AuthFailed,
            "ssh-agent holds no identities",
        ));
    }
    let total = identities.len();
    let pause = ctx.interactive.is_some_and(|i| i.is_interactive());
    let mut signer = AgentSigner {
        agent: &mut agent,
        clock: ctx.clock,
        pause,
    };
    for identity in identities {
        let outcome = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash = rsa_hash(handle, key.algorithm().is_rsa()).await;
                let request =
                    handle.authenticate_publickey_with(ctx.username, key, hash, &mut signer);
                answer(ctx, request).await?
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let hash = rsa_hash(handle, certificate.algorithm().is_rsa()).await;
                let request = handle.authenticate_certificate_with(
                    ctx.username,
                    certificate,
                    hash,
                    &mut signer,
                );
                answer(ctx, request).await?
            }
        };
        match outcome {
            Ok(russh::client::AuthResult::Success) => return Ok(()),
            Ok(result) => {
                // A partial success may still require a second factor.
                if let russh::client::AuthResult::Failure {
                    partial_success: true,
                    ref remaining_methods,
                } = result
                    && remaining_methods.contains(&MethodKind::KeyboardInteractive)
                {
                    return keyboard_interactive(handle, ctx, None).await;
                }
                if let russh::client::AuthResult::Failure {
                    remaining_methods, ..
                } = &result
                {
                    fail_if_disconnected(ctx, remaining_methods)?;
                    // The handler may not have heard of the hang-up yet.
                    if remaining_methods.is_empty() && handle.is_closed() {
                        return Err(connection_lost(ctx));
                    }
                }
            }
            // A server that hangs up after too many rejections (OpenSSH's `MaxAuthTries`)
            // fails the next identity this way.
            Err(_) if handle.is_closed() || ctx.shared.is_closed() => {
                return Err(connection_lost(ctx));
            }
            Err(e) => tracing::debug!("ssh-agent identity failed: {e}"),
        }
    }
    Err(SshError::new(
        SshErrorKind::AuthFailed,
        format!("none of the {total} ssh-agent identities was accepted by the server"),
    ))
}

/// `None` = legacy `ssh-rsa`.
async fn rsa_hash(handle: &Handle<ClientHandler>, is_rsa: bool) -> Option<HashAlg> {
    if is_rsa {
        handle
            .best_supported_rsa_hash()
            .await
            .ok()
            .flatten()
            .flatten()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use russh::Signer;
    use russh::keys::{Algorithm, PrivateKey};

    use super::*;

    struct SlowSigner(Duration);

    impl Signer for SlowSigner {
        type Error = russh::AgentAuthError;

        async fn auth_sign(
            &mut self,
            _key: &AgentIdentity,
            _hash_alg: Option<HashAlg>,
            to_sign: Vec<u8>,
        ) -> Result<Vec<u8>, Self::Error> {
            tokio::time::sleep(self.0).await;
            Ok(to_sign)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn agent_signer_pauses_connect_clock_only_when_interactive() {
        let key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let identity = AgentIdentity::PublicKey {
            key: key.public_key().clone(),
            comment: String::new(),
        };

        let interactive_clock = ConnectClock::new();
        let mut inner = SlowSigner(Duration::from_millis(250));
        let mut signer = AgentSigner {
            agent: &mut inner,
            clock: &interactive_clock,
            pause: true,
        };
        let signed = interactive_clock
            .run(
                Duration::from_millis(50),
                signer.auth_sign(&identity, None, b"payload".to_vec()),
            )
            .await
            .expect("interactive agent signing must pause the connect clock")
            .unwrap();
        assert_eq!(signed, b"payload");

        let unattended_clock = ConnectClock::new();
        let mut inner = SlowSigner(Duration::from_millis(250));
        let mut signer = AgentSigner {
            agent: &mut inner,
            clock: &unattended_clock,
            pause: false,
        };
        let err = unattended_clock
            .run(
                Duration::from_millis(50),
                signer.auth_sign(&identity, None, b"payload".to_vec()),
            )
            .await
            .expect_err("unattended agent signing must still time out");
        assert!(err.message.contains("timed out"), "{err}");

        let stalled_clock = ConnectClock::new();
        let mut inner = SlowSigner(AGENT_SIGN_PAUSE_LIMIT + Duration::from_secs(60));
        let mut signer = AgentSigner {
            agent: &mut inner,
            clock: &stalled_clock,
            pause: true,
        };
        let err = stalled_clock
            .run(
                Duration::from_millis(50),
                signer.auth_sign(&identity, None, b"payload".to_vec()),
            )
            .await
            .expect_err("stalled interactive agent signing must eventually resume the clock");
        assert!(err.message.contains("timed out"), "{err}");
    }
}
