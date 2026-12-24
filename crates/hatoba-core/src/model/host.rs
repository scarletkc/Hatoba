use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::ssh::HostProxy;

/// The password lives in a [`Zeroizing`] string, so it is wiped whenever the value is dropped.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostAuth {
    Password {
        /// Never sent to the front-end.
        password: Zeroizing<String>,
    },
    Key {
        key_id: String,
    },
    Agent,
    #[default]
    Ask,
}

impl HostAuth {
    #[must_use]
    pub fn password(password: impl Into<String>) -> Self {
        Self::Password {
            password: Zeroizing::new(password.into()),
        }
    }

    /// What signing in follows: a blank saved password is none, so the host asks for it.
    #[must_use]
    pub fn effective(&self) -> &Self {
        match self {
            Self::Password { password } if password.is_empty() => &Self::Ask,
            auth => auth,
        }
    }
}

impl fmt::Debug for HostAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { .. } => f.write_str("Password { password: <redacted> }"),
            Self::Key { key_id } => f.debug_struct("Key").field("key_id", key_id).finish(),
            Self::Agent => f.write_str("Agent"),
            Self::Ask => f.write_str("Ask"),
        }
    }
}

fn default_ssh_port() -> u16 {
    22
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct Host {
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: HostAuth,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// Place in the custom order of the hosts page, which Telnet and serial hosts share: lower
    /// comes first. 0 until the host is placed, and then absent.
    #[serde(skip_serializing_if = "is_zero")]
    pub sort: i64,
    pub jump_host_id: Option<String>,
    /// With a jump host, the jump host's own choice applies instead. Absent while it is the
    /// device's default.
    #[serde(skip_serializing_if = "HostProxy::is_device_default")]
    pub proxy: HostProxy,
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ai_notes: String,
    /// Drives last-writer-wins conflict resolution.
    pub updated_at: i64,
    /// Environment variables the terminal asks the server to set, like OpenSSH's `SetEnv`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvVar>,
}

/// Notes this long fit an item beside the most environment variables a host can have, unless much
/// of the text needs escaping in JSON; while sync is on, saving a host that does not fit
/// [`MAX_ITEM_PLAINTEXT_BYTES`] is refused.
pub const MAX_HOST_AI_NOTES_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

impl EnvVar {
    #[must_use]
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

pub const MAX_HOST_ENV_VARS: usize = 64;
pub const MAX_ENV_NAME_CHARS: usize = 128;
pub const MAX_ENV_VALUE_CHARS: usize = 4_096;
/// With control characters ruled out, their JSON stays well within [`MAX_ITEM_PLAINTEXT_BYTES`].
pub const MAX_HOST_ENV_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EnvVarError {
    #[error("a host can have at most {MAX_HOST_ENV_VARS} environment variables")]
    TooMany,
    #[error("an environment variable needs a name")]
    NameMissing,
    #[error(
        "{0:?} is not a valid variable name: use letters, digits and _, not starting with a digit"
    )]
    NameInvalid(String),
    #[error("variable names are limited to {MAX_ENV_NAME_CHARS} characters")]
    NameTooLong,
    #[error("{0} is set more than once")]
    NameDuplicate(String),
    #[error("the value of {0} can't contain line breaks or other control characters")]
    ValueInvalid(String),
    #[error("the value of {0} is longer than {MAX_ENV_VALUE_CHARS} characters")]
    ValueTooLong(String),
    #[error("the environment variables take more than {MAX_HOST_ENV_BYTES} bytes together")]
    TooLarge,
}

pub fn check_env_var(var: &EnvVar) -> std::result::Result<(), EnvVarError> {
    let name = var.name.as_str();
    if name.is_empty() {
        return Err(EnvVarError::NameMissing);
    }
    if name.chars().count() > MAX_ENV_NAME_CHARS {
        return Err(EnvVarError::NameTooLong);
    }
    let valid = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(EnvVarError::NameInvalid(name.to_owned()));
    }
    if var.value.chars().any(|c| c.is_control() && c != '\t') {
        return Err(EnvVarError::ValueInvalid(name.to_owned()));
    }
    if var.value.chars().count() > MAX_ENV_VALUE_CHARS {
        return Err(EnvVarError::ValueTooLong(name.to_owned()));
    }
    Ok(())
}

pub fn check_host_env(vars: &[EnvVar]) -> std::result::Result<(), EnvVarError> {
    if vars.len() > MAX_HOST_ENV_VARS {
        return Err(EnvVarError::TooMany);
    }
    for (i, var) in vars.iter().enumerate() {
        check_env_var(var)?;
        if vars[..i].iter().any(|v| v.name == var.name) {
            return Err(EnvVarError::NameDuplicate(var.name.clone()));
        }
    }
    if env_bytes(vars) > MAX_HOST_ENV_BYTES {
        return Err(EnvVarError::TooLarge);
    }
    Ok(())
}

#[must_use]
pub fn env_bytes(vars: &[EnvVar]) -> usize {
    vars.iter().map(|v| v.name.len() + v.value.len()).sum()
}

impl Default for Host {
    fn default() -> Self {
        Self {
            name: String::new(),
            address: String::new(),
            port: default_ssh_port(),
            username: String::new(),
            auth: HostAuth::default(),
            group_id: None,
            tags: Vec::new(),
            favorite: false,
            sort: 0,
            jump_host_id: None,
            proxy: HostProxy::DeviceDefault,
            note: String::new(),
            ai_notes: String::new(),
            updated_at: 0,
            env: Vec::new(),
        }
    }
}

/// It is an item type of its own rather than a [`Host`] with a protocol, so an app without Telnet
/// skips it instead of reading it as an SSH host and dropping the protocol when it saves it. The
/// password is wiped on drop and never printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct TelnetHost {
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    /// Never sent to the front-end.
    #[serde(skip_serializing_if = "zeroizing_is_empty")]
    pub password: Zeroizing<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub sort: i64,
    #[serde(skip_serializing_if = "HostProxy::is_device_default")]
    pub proxy: HostProxy,
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ai_notes: String,
    pub updated_at: i64,
}

pub const TELNET_PORT: u16 = 23;

fn zeroizing_is_empty(s: &Zeroizing<String>) -> bool {
    s.is_empty()
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Default for TelnetHost {
    fn default() -> Self {
        Self {
            name: String::new(),
            address: String::new(),
            port: TELNET_PORT,
            username: String::new(),
            password: Zeroizing::default(),
            group_id: None,
            tags: Vec::new(),
            favorite: false,
            sort: 0,
            proxy: HostProxy::DeviceDefault,
            note: String::new(),
            ai_notes: String::new(),
            updated_at: 0,
        }
    }
}

impl fmt::Debug for TelnetHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelnetHost")
            .field("name", &self.name)
            .field("address", &self.address)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("group_id", &self.group_id)
            .field("tags", &self.tags)
            .field("favorite", &self.favorite)
            .field("proxy", &self.proxy)
            .field("note", &self.note)
            .field("ai_notes", &self.ai_notes)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(rename_all = "snake_case")]
pub enum SerialParity {
    #[default]
    None,
    Odd,
    Even,
}

impl SerialParity {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Odd => "odd",
            Self::Even => "even",
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(rename_all = "snake_case")]
pub enum SerialFlowControl {
    #[default]
    None,
    /// RTS/CTS.
    Hardware,
    /// XON/XOFF.
    Software,
}

impl SerialFlowControl {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Hardware => "hardware",
            Self::Software => "software",
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub const SERIAL_BAUD_RATE: u32 = 9600;
pub const SERIAL_DATA_BITS: u8 = 8;
pub const SERIAL_STOP_BITS: u8 = 1;

/// A device on a serial port, an item type of its own for the reason [`TelnetHost`] is one. The
/// port is not here: the same adapter has another name on another computer, so each device keeps
/// its own (`serial_port` in [`LocalItemState`](crate::store::LocalItemState)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(default)]
pub struct SerialHost {
    pub name: String,
    pub baud_rate: u32,
    #[serde(skip_serializing_if = "is_usual_data_bits")]
    pub data_bits: u8,
    #[serde(skip_serializing_if = "SerialParity::is_default")]
    pub parity: SerialParity,
    #[serde(skip_serializing_if = "is_usual_stop_bits")]
    pub stop_bits: u8,
    #[serde(skip_serializing_if = "SerialFlowControl::is_default")]
    pub flow_control: SerialFlowControl,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub sort: i64,
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ai_notes: String,
    pub updated_at: i64,
}

fn is_usual_data_bits(n: &u8) -> bool {
    *n == SERIAL_DATA_BITS
}

fn is_usual_stop_bits(n: &u8) -> bool {
    *n == SERIAL_STOP_BITS
}

impl Default for SerialHost {
    fn default() -> Self {
        Self {
            name: String::new(),
            baud_rate: SERIAL_BAUD_RATE,
            data_bits: SERIAL_DATA_BITS,
            parity: SerialParity::None,
            stop_bits: SERIAL_STOP_BITS,
            flow_control: SerialFlowControl::None,
            group_id: None,
            tags: Vec::new(),
            favorite: false,
            sort: 0,
            note: String::new(),
            ai_notes: String::new(),
            updated_at: 0,
        }
    }
}
