use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostProxy {
    /// That choice is device-local, because a proxy such as one running on `127.0.0.1` exists only
    /// on some devices.
    #[default]
    DeviceDefault,
    Direct,
    Proxy {
        proxy_id: String,
    },
}

impl HostProxy {
    #[must_use]
    pub fn is_device_default(&self) -> bool {
        matches!(self, Self::DeviceDefault)
    }

    #[must_use]
    pub fn proxy_id(&self) -> Option<&str> {
        match self {
            Self::Proxy { proxy_id } => Some(proxy_id),
            Self::DeviceDefault | Self::Direct => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyKind {
    /// SOCKS5 (RFC 1928), with optional username and password (RFC 1929).
    #[default]
    Socks5,
    /// An HTTP proxy that supports `CONNECT`, with optional Basic authentication.
    Http,
}

impl ProxyKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Socks5 => "socks5",
            Self::Http => "http",
        }
    }
}

/// The password is wiped on drop and never printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct Proxy {
    pub name: String,
    #[zeroize(skip)]
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    pub username: String,
    /// Used only with a username. Never sent to the front-end.
    pub password: Zeroizing<String>,
    pub updated_at: i64,
}

impl Default for Proxy {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: ProxyKind::default(),
            address: String::new(),
            port: 1080,
            username: String::new(),
            password: Zeroizing::default(),
            updated_at: 0,
        }
    }
}

impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("address", &self.address)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// A host group (one level of nesting in the MVP).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct Group {
    pub name: String,
    pub parent_id: Option<String>,
    pub sort: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyAlgorithm {
    #[default]
    Ed25519,
    Ecdsa,
    Rsa,
    Mldsa44Ed25519,
    Mldsa87P384,
}

/// The private key and passphrase are wiped on drop.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct SshKey {
    pub name: String,
    #[zeroize(skip)]
    pub algorithm: KeyAlgorithm,
    pub private_key: Zeroizing<String>,
    pub passphrase: Option<Zeroizing<String>>,
    pub public_key: String,
    pub fingerprint: String,
    pub comment: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Default for SshKey {
    fn default() -> Self {
        Self {
            name: String::new(),
            algorithm: KeyAlgorithm::default(),
            private_key: Zeroizing::new(String::new()),
            passphrase: None,
            public_key: String::new(),
            fingerprint: String::new(),
            comment: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }
}

impl fmt::Debug for SshKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshKey")
            .field("name", &self.name)
            .field("algorithm", &self.algorithm)
            .field("private_key", &"<redacted>")
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "<redacted>"),
            )
            .field("fingerprint", &self.fingerprint)
            .field("updated_at", &self.updated_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct KnownHost {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub public_key: String,
    pub fingerprint: String,
    pub first_seen_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    /// `-L`.
    #[default]
    Local,
    /// `-R`.
    Remote,
    /// `-D` (SOCKS).
    Dynamic,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct PortForward {
    pub host_id: String,
    /// What the forward is for; empty when it has none, and it is named by its rule.
    pub name: String,
    #[zeroize(skip)]
    pub kind: ForwardKind,
    pub bind_address: String,
    pub bind_port: u16,
    pub dest_host: Option<String>,
    pub dest_port: Option<u16>,
    pub auto_start: bool,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct Snippet {
    pub name: String,
    pub command: String,
    pub tags: Vec<String>,
    pub updated_at: i64,
}
