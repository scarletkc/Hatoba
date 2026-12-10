//! The server side is russh's own: the `ssh-keygen` and `sshd` the tests can rely on have no
//! ML-DSA keys.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use hatoba_ssh::{
    AuthMethod, ConnectConfig, GenerateKind, HostKeyInfo, HostKeyVerifier, SshErrorKind, connect,
    generate_key,
};
use russh::keys::key::safe_rng;
use russh::keys::ssh_key::{HashAlg, LineEnding};
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{self, Auth, Config, Handler, VerifiedPublicKey};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

struct ServerHandler {
    /// `None` lets every user in without authentication.
    accepted: Option<PublicKey>,
}

impl Handler for ServerHandler {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<Auth, Self::Error> {
        Ok(if self.accepted.is_none() {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        let accepted = self
            .accepted
            .as_ref()
            .is_some_and(|accepted| accepted.key_data() == key.public_key.key_data());
        Ok(if accepted {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }
}

async fn start_server(host_keys: Vec<PrivateKey>, accepted: Option<PublicKey>) -> u16 {
    let config = Arc::new(Config {
        keys: host_keys,
        auth_rejection_time: Duration::from_millis(20),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Config::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let config = config.clone();
            let handler = ServerHandler {
                accepted: accepted.clone(),
            };
            tokio::spawn(async move {
                if let Ok(running) = server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    port
}

#[derive(Default)]
struct Verifier {
    known: Vec<String>,
    presented: Mutex<Vec<HostKeyInfo>>,
}

impl Verifier {
    fn knowing(types: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            known: types.iter().map(|t| (*t).to_owned()).collect(),
            ..Self::default()
        })
    }

    fn presented(&self) -> Vec<HostKeyInfo> {
        self.presented.lock().unwrap().clone()
    }
}

#[async_trait]
impl HostKeyVerifier for Verifier {
    async fn known_key_types(&self, _host: &str, _port: u16) -> Vec<String> {
        self.known.clone()
    }

    async fn verify(&self, _host: &str, _port: u16, key: &HostKeyInfo) -> bool {
        self.presented.lock().unwrap().push(key.clone());
        true
    }
}

fn random_key(algorithm: Algorithm) -> PrivateKey {
    PrivateKey::random(&mut safe_rng(), algorithm).unwrap()
}

struct Identity {
    auth: AuthMethod,
    public: PublicKey,
}

fn random_identity(algorithm: Algorithm) -> Identity {
    let key = random_key(algorithm);
    Identity {
        auth: AuthMethod::PrivateKey {
            openssh: key.to_openssh(LineEnding::LF).unwrap(),
            passphrase: None,
        },
        public: key.public_key().clone(),
    }
}

fn config(port: u16, auth: AuthMethod) -> ConnectConfig {
    ConnectConfig::new("127.0.0.1", port, "alice", auth)
}

async fn host_and_user_keys_of_one_type_sign_in(
    algorithm: Algorithm,
    key_type: &str,
    user: Identity,
) {
    let host = random_key(algorithm.clone());
    let port = start_server(vec![host.clone()], Some(user.public)).await;

    let verifier = Verifier::knowing(&[]);
    let session = connect(config(port, user.auth), verifier.clone())
        .await
        .unwrap_or_else(|e| panic!("{key_type}: {e}"));
    let presented = verifier.presented();
    assert_eq!(presented.len(), 1);
    assert_eq!(presented[0].key_type, key_type);
    assert_eq!(
        presented[0].fingerprint,
        host.fingerprint(HashAlg::Sha256).to_string()
    );
    session.disconnect().await;

    let stranger = random_identity(algorithm);
    let err = connect(config(port, stranger.auth), Verifier::knowing(&[]))
        .await
        .unwrap_err();
    assert_eq!(err.kind, SshErrorKind::AuthFailed, "{err}");
}

#[tokio::test]
async fn mldsa44_ed25519_host_and_generated_user_keys_sign_in() {
    let passphrase = "s3cret pass";
    let generated = generate_key(GenerateKind::Mldsa44Ed25519, "me", Some(passphrase)).unwrap();
    let user = Identity {
        public: PublicKey::from_openssh(&generated.public_openssh).unwrap(),
        auth: AuthMethod::PrivateKey {
            openssh: generated.openssh_private,
            passphrase: Some(Zeroizing::new(passphrase.to_owned())),
        },
    };
    host_and_user_keys_of_one_type_sign_in(Algorithm::MlDsa44Ed25519, "ssh-mldsa44-ed25519", user)
        .await;
}

#[tokio::test]
async fn mldsa87_p384_host_and_user_keys_sign_in() {
    host_and_user_keys_of_one_type_sign_in(
        Algorithm::MlDsa87P384,
        "ssh-mldsa87-p384",
        random_identity(Algorithm::MlDsa87P384),
    )
    .await;
}

#[tokio::test]
async fn a_known_mldsa_host_key_is_chosen_over_ed25519() {
    let port = start_server(
        vec![
            random_key(Algorithm::Ed25519),
            random_key(Algorithm::MlDsa44Ed25519),
        ],
        None,
    )
    .await;
    for (known, expected) in [
        (&[][..], "ssh-ed25519"),
        (&["ssh-mldsa44-ed25519"][..], "ssh-mldsa44-ed25519"),
    ] {
        let verifier = Verifier::knowing(known);
        let session = connect(config(port, AuthMethod::None), verifier.clone())
            .await
            .unwrap();
        let presented: Vec<String> = verifier
            .presented()
            .into_iter()
            .map(|key| key.key_type)
            .collect();
        assert_eq!(presented, [expected], "known: {known:?}");
        session.disconnect().await;
    }
}
