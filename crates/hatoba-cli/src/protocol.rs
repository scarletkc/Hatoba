//! What the `hatoba` command and the running app say to each other over the endpoint
//! ([`crate::endpoint`]): the command sends one [`Frame::Request`], and the app answers with
//! frames until [`Frame::End`]. Each frame is a kind byte, the length of its payload as a
//! little-endian `u32`, and the payload: raw bytes for output, UTF-8 for a notice and a token, JSON
//! for the rest.
//!
//! An `exec` that passes its stdin is asked for it with [`Frame::SendStdin`]: the command then
//! opens a second connection, sends [`Op::Stdin`] with the token, and after it the stdin as it
//! comes, closing the connection where the stdin ends. The first connection stays free for the
//! output, and its end still stops the command.
//!
//! The memory requests are answered with what the command prints: the memories, a memory's
//! content or what was done as [`Frame::Stdout`], and a line for the person as [`Frame::Notice`].

use std::borrow::Cow;
use std::io::{self, Read};

use serde::{Deserialize, Serialize};

/// Changes when a request or a frame changes in a way the other side cannot read.
pub const VERSION: u32 = 4;

pub const MAX_FRAME: usize = 1 << 20;

pub const HEADER: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub version: u32,
    #[serde(flatten)]
    pub op: Op,
}

/// What a request asks for. A host is a saved host's id or name; local paths are absolute.
/// `sudo` runs the command, or reads or writes the remote file, as root with sudo; a version 1
/// request has none, and still reads, so the app can say the versions differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Hosts,
    Exec {
        host: String,
        command: String,
        cwd: Option<String>,
        prompt: bool,
        #[serde(default)]
        sudo: bool,
        #[serde(default)]
        stdin: bool,
    },
    Upload {
        host: String,
        local: String,
        remote: String,
        prompt: bool,
        #[serde(default)]
        sudo: bool,
        /// The permission bits of the file written; `None` keeps those of a file already there.
        #[serde(default)]
        mode: Option<u32>,
    },
    Download {
        host: String,
        remote: String,
        local: String,
        prompt: bool,
        #[serde(default)]
        sudo: bool,
    },
    Stdin {
        token: String,
    },
    Memories {
        host: String,
        json: bool,
    },
    MemorySave {
        host: String,
        name: String,
        description: Option<String>,
        content: String,
    },
    MemoryRead {
        host: String,
        name: String,
    },
    /// The memory tool's `edit`, with `old` and `new` as its `old_string` and `new_string`.
    MemoryEdit {
        host: String,
        name: String,
        description: Option<String>,
        old: Option<String>,
        new: Option<String>,
    },
    MemoryDelete {
        host: String,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthKind,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub jump: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ai_notes: String,
}

/// How a host signs in. `Ask` is a password that is not saved, which Hatoba asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    Password,
    Key,
    Agent,
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub bytes: u64,
    /// 0 when unknown.
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct End {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl End {
    pub fn ok() -> Self {
        Self::default()
    }

    pub fn status(status: i32) -> Self {
        Self {
            status: Some(status),
            error: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            status: None,
            error: Some(message.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Request(Request),
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Notice(String),
    SendStdin(String),
    Progress(Progress),
    Hosts(Vec<HostInfo>),
    End(End),
}

const REQUEST: u8 = b'R';
const STDOUT: u8 = b'1';
const STDERR: u8 = b'2';
const NOTICE: u8 = b'N';
const SEND_STDIN: u8 = b'I';
const PROGRESS: u8 = b'P';
const HOSTS: u8 = b'H';
const END: u8 = b'X';

impl Frame {
    fn payload(&self) -> (u8, Cow<'_, [u8]>) {
        match self {
            Self::Request(r) => (REQUEST, Cow::Owned(json(r))),
            Self::Stdout(b) => (STDOUT, Cow::Borrowed(b)),
            Self::Stderr(b) => (STDERR, Cow::Borrowed(b)),
            Self::Notice(text) => (NOTICE, Cow::Borrowed(text.as_bytes())),
            Self::SendStdin(token) => (SEND_STDIN, Cow::Borrowed(token.as_bytes())),
            Self::Progress(p) => (PROGRESS, Cow::Owned(json(p))),
            Self::Hosts(h) => (HOSTS, Cow::Owned(json(h))),
            Self::End(e) => (END, Cow::Owned(json(e))),
        }
    }

    /// The frame as it goes over the endpoint. A payload over [`MAX_FRAME`] is the sender's
    /// mistake; output is sent in smaller pieces.
    pub fn encode(&self) -> Vec<u8> {
        let (kind, payload) = self.payload();
        pack(kind, &payload)
    }

    /// Like [`Self::encode`], refusing a payload larger than [`MAX_FRAME`] before sending it.
    pub(crate) fn try_encode(&self) -> io::Result<Vec<u8>> {
        let (kind, payload) = self.payload();
        if payload.len() > MAX_FRAME {
            return Err(invalid(format!(
                "a frame of {} bytes is too large",
                payload.len()
            )));
        }
        Ok(pack(kind, &payload))
    }

    pub fn header(header: [u8; HEADER]) -> io::Result<(u8, usize)> {
        let len = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
        if len > MAX_FRAME {
            return Err(invalid(format!("a frame of {len} bytes is too large")));
        }
        Ok((header[0], len))
    }

    pub fn decode(kind: u8, payload: Vec<u8>) -> io::Result<Self> {
        Ok(match kind {
            REQUEST => Self::Request(parse(&payload)?),
            STDOUT => Self::Stdout(payload),
            STDERR => Self::Stderr(payload),
            NOTICE => Self::Notice(String::from_utf8_lossy(&payload).into_owned()),
            SEND_STDIN => Self::SendStdin(String::from_utf8_lossy(&payload).into_owned()),
            PROGRESS => Self::Progress(parse(&payload)?),
            HOSTS => Self::Hosts(parse(&payload)?),
            END => Self::End(parse(&payload)?),
            other => return Err(invalid(format!("unknown frame kind {other}"))),
        })
    }

    pub fn read(from: &mut impl Read) -> io::Result<Option<Self>> {
        let mut header = [0u8; HEADER];
        match from.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }
        let (kind, len) = Self::header(header)?;
        let mut payload = vec![0u8; len];
        from.read_exact(&mut payload)?;
        Self::decode(kind, payload).map(Some)
    }
}

fn pack(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("protocol types serialize")
}

fn parse<'a, T: Deserialize<'a>>(payload: &'a [u8]) -> io::Result<T> {
    serde_json::from_slice(payload).map_err(|e| invalid(e.to_string()))
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_read_back_as_they_were_sent() {
        let frames = [
            Frame::Request(Request {
                version: VERSION,
                op: Op::Exec {
                    host: "db".into(),
                    command: "ls -la".into(),
                    cwd: Some("/srv".into()),
                    prompt: true,
                    sudo: true,
                    stdin: true,
                },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::Stdin { token: "t1".into() },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::Memories {
                    host: "db".into(),
                    json: true,
                },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::MemorySave {
                    host: "db".into(),
                    name: "deploy".into(),
                    description: Some("How db is deployed".into()),
                    content: "Uses doas.\nNot sudo.".into(),
                },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::MemoryRead {
                    host: "db".into(),
                    name: "deploy".into(),
                },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::MemoryEdit {
                    host: "db".into(),
                    name: "deploy".into(),
                    description: None,
                    old: Some("Restart nginx.\n".into()),
                    new: Some(String::new()),
                },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::MemoryEdit {
                    host: "db".into(),
                    name: "deploy".into(),
                    description: Some("How db is deployed".into()),
                    old: None,
                    new: None,
                },
            }),
            Frame::Request(Request {
                version: VERSION,
                op: Op::MemoryDelete {
                    host: "db".into(),
                    name: "sudo".into(),
                },
            }),
            Frame::Stdout(b"out\n".to_vec()),
            Frame::Stderr(Vec::new()),
            Frame::Notice("waiting".into()),
            Frame::SendStdin("t1".into()),
            Frame::Progress(Progress { bytes: 5, total: 9 }),
            Frame::Hosts(vec![HostInfo {
                id: "h1".into(),
                name: "db".into(),
                address: "10.0.0.5".into(),
                port: 22,
                username: "deploy".into(),
                auth: AuthKind::Ask,
                group: None,
                tags: vec!["prod".into()],
                jump: Some("bastion".into()),
                ai_notes: String::new(),
            }]),
            Frame::End(End::status(3)),
            Frame::End(End::error("locked")),
        ];
        let mut bytes = Vec::new();
        for frame in &frames {
            bytes.extend(frame.encode());
        }
        let mut reader = bytes.as_slice();
        for frame in &frames {
            assert_eq!(Frame::read(&mut reader).unwrap().as_ref(), Some(frame));
        }
        assert_eq!(Frame::read(&mut reader).unwrap(), None);
    }

    #[test]
    fn requests_name_their_operation() {
        let json = serde_json::to_value(Request {
            version: VERSION,
            op: Op::Hosts,
        })
        .unwrap();
        assert_eq!(json, serde_json::json!({"version": VERSION, "op": "hosts"}));
    }

    #[test]
    fn a_version_1_request_still_reads() {
        let request: Request = parse(
            br#"{"version":1,"op":"exec","host":"db","command":"ls","cwd":null,"prompt":true}"#,
        )
        .unwrap();
        assert_eq!(request.version, 1);
        assert!(matches!(request.op, Op::Exec { sudo: false, .. }));
    }

    #[test]
    fn a_frame_too_large_is_refused() {
        let mut header = [b'1', 0, 0, 0, 0];
        header[1..].copy_from_slice(&((MAX_FRAME as u32) + 1).to_le_bytes());
        assert!(Frame::header(header).is_err());
        assert!(Frame::decode(b'?', Vec::new()).is_err());
        assert!(Frame::Stdout(vec![0u8; MAX_FRAME]).try_encode().is_ok());
        assert!(
            Frame::Stdout(vec![0u8; MAX_FRAME + 1])
                .try_encode()
                .is_err()
        );
    }
}
