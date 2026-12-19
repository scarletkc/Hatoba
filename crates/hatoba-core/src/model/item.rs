use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{
    AiConversation, AiMemory, AiMessage, AiProvider, Group, Host, KnownHost, McpServer,
    PortForward, Proxy, SearchProvider, SerialHost, Settings, Skill, SkillFile, Snippet, SshKey,
    TelnetHost,
};
use crate::error::{Error, Result};

/// Time-ordered, so the item map iterates in creation order.
#[must_use]
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// The most plaintext bytes an item may hold, so that its envelope stays under the 64 KiB that the
/// sync Worker and D1 accept (§6.2); the same budget as
/// [`AI_PART_MAX_BYTES`](crate::AI_PART_MAX_BYTES).
pub const MAX_ITEM_PLAINTEXT_BYTES: usize = 40 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    Host(Host),
    TelnetHost(TelnetHost),
    SerialHost(SerialHost),
    Group(Group),
    Key(SshKey),
    KnownHost(KnownHost),
    Forward(PortForward),
    Snippet(Snippet),
    Proxy(Proxy),
    AiProvider(AiProvider),
    SearchProvider(SearchProvider),
    AiConversation(AiConversation),
    AiMessage(AiMessage),
    Skill(Skill),
    SkillFile(SkillFile),
    McpServer(McpServer),
    AiMemory(AiMemory),
    Settings(Settings),
}

impl Item {
    #[must_use]
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Host(_) => "host",
            Self::TelnetHost(_) => "telnet_host",
            Self::SerialHost(_) => "serial_host",
            Self::Group(_) => "group",
            Self::Key(_) => "key",
            Self::KnownHost(_) => "known_host",
            Self::Forward(_) => "forward",
            Self::Snippet(_) => "snippet",
            Self::Proxy(_) => "proxy",
            Self::AiProvider(_) => "ai_provider",
            Self::SearchProvider(_) => "search_provider",
            Self::AiConversation(_) => "ai_conversation",
            Self::AiMessage(_) => "ai_message",
            Self::Skill(_) => "skill",
            Self::SkillFile(_) => "skill_file",
            Self::McpServer(_) => "mcp_server",
            Self::AiMemory(_) => "ai_memory",
            Self::Settings(_) => "settings",
        }
    }

    #[must_use]
    pub fn updated_at(&self) -> i64 {
        match self {
            Self::Host(i) => i.updated_at,
            Self::TelnetHost(i) => i.updated_at,
            Self::SerialHost(i) => i.updated_at,
            Self::Group(i) => i.updated_at,
            Self::Key(i) => i.updated_at,
            Self::KnownHost(i) => i.updated_at,
            Self::Forward(i) => i.updated_at,
            Self::Snippet(i) => i.updated_at,
            Self::Proxy(i) => i.updated_at,
            Self::AiProvider(i) => i.updated_at,
            Self::SearchProvider(i) => i.updated_at,
            Self::AiConversation(i) => i.updated_at,
            Self::AiMessage(i) => i.updated_at,
            Self::Skill(i) => i.updated_at,
            Self::SkillFile(i) => i.updated_at,
            Self::McpServer(i) => i.updated_at,
            Self::AiMemory(i) => i.updated_at,
            Self::Settings(i) => i.updated_at,
        }
    }

    pub fn set_updated_at(&mut self, at: i64) {
        match self {
            Self::Host(i) => i.updated_at = at,
            Self::TelnetHost(i) => i.updated_at = at,
            Self::SerialHost(i) => i.updated_at = at,
            Self::Group(i) => i.updated_at = at,
            Self::Key(i) => i.updated_at = at,
            Self::KnownHost(i) => i.updated_at = at,
            Self::Forward(i) => i.updated_at = at,
            Self::Snippet(i) => i.updated_at = at,
            Self::Proxy(i) => i.updated_at = at,
            Self::AiProvider(i) => i.updated_at = at,
            Self::SearchProvider(i) => i.updated_at = at,
            Self::AiConversation(i) => i.updated_at = at,
            Self::AiMessage(i) => i.updated_at = at,
            Self::Skill(i) => i.updated_at = at,
            Self::SkillFile(i) => i.updated_at = at,
            Self::McpServer(i) => i.updated_at = at,
            Self::AiMemory(i) => i.updated_at = at,
            Self::Settings(i) => i.updated_at = at,
        }
    }

    /// Never a secret.
    #[must_use]
    pub fn display_name(&self) -> String {
        match self {
            Self::Host(i) => i.name.clone(),
            Self::TelnetHost(i) => i.name.clone(),
            Self::SerialHost(i) => i.name.clone(),
            Self::Group(i) => i.name.clone(),
            Self::Key(i) => i.name.clone(),
            Self::KnownHost(i) => format!("{}:{}", i.host, i.port),
            Self::Forward(i) if i.name.is_empty() => format!("{}:{}", i.bind_address, i.bind_port),
            Self::Forward(i) => i.name.clone(),
            Self::Snippet(i) => i.name.clone(),
            Self::Proxy(i) => i.name.clone(),
            Self::AiProvider(i) => i.name.clone(),
            Self::SearchProvider(i) => i.kind.as_str().to_owned(),
            Self::AiConversation(i) => i.title.clone(),
            Self::AiMessage(_) => "message".to_owned(),
            Self::Skill(i) => i.name.clone(),
            Self::SkillFile(i) => i.path.clone(),
            Self::McpServer(i) => i.name.clone(),
            Self::AiMemory(i) => i.name.clone(),
            Self::Settings(_) => "settings".to_owned(),
        }
    }

    /// Keys are never silently dropped by conflict resolution.
    #[must_use]
    pub fn is_key(&self) -> bool {
        matches!(self, Self::Key(_))
    }

    /// Whether this item belongs solely to the assistant's own state: conversations, their message
    /// parts, and memories. Providers, skills, MCP servers, and settings stay outside this scope.
    #[must_use]
    pub fn is_ai_data(&self) -> bool {
        matches!(
            self,
            Self::AiConversation(_) | Self::AiMessage(_) | Self::AiMemory(_)
        )
    }

    #[must_use]
    pub fn as_host(&self) -> Option<&Host> {
        if let Self::Host(h) = self {
            Some(h)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_telnet_host(&self) -> Option<&TelnetHost> {
        if let Self::TelnetHost(h) = self {
            Some(h)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_serial_host(&self) -> Option<&SerialHost> {
        if let Self::SerialHost(h) = self {
            Some(h)
        } else {
            None
        }
    }

    /// Whether this is an entry of the hosts page: an SSH, a Telnet or a serial host.
    #[must_use]
    pub fn is_any_host(&self) -> bool {
        matches!(
            self,
            Self::Host(_) | Self::TelnetHost(_) | Self::SerialHost(_)
        )
    }

    #[must_use]
    pub fn as_group(&self) -> Option<&Group> {
        if let Self::Group(g) = self {
            Some(g)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_key(&self) -> Option<&SshKey> {
        if let Self::Key(k) = self {
            Some(k)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_known_host(&self) -> Option<&KnownHost> {
        if let Self::KnownHost(k) = self {
            Some(k)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_forward(&self) -> Option<&PortForward> {
        if let Self::Forward(f) = self {
            Some(f)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_snippet(&self) -> Option<&Snippet> {
        if let Self::Snippet(s) = self {
            Some(s)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_proxy(&self) -> Option<&Proxy> {
        if let Self::Proxy(p) = self {
            Some(p)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_ai_provider(&self) -> Option<&AiProvider> {
        if let Self::AiProvider(p) = self {
            Some(p)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_search_provider(&self) -> Option<&SearchProvider> {
        if let Self::SearchProvider(p) = self {
            Some(p)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_ai_conversation(&self) -> Option<&AiConversation> {
        if let Self::AiConversation(c) = self {
            Some(c)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_ai_message(&self) -> Option<&AiMessage> {
        if let Self::AiMessage(m) = self {
            Some(m)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_skill(&self) -> Option<&Skill> {
        if let Self::Skill(s) = self {
            Some(s)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_skill_file(&self) -> Option<&SkillFile> {
        if let Self::SkillFile(f) = self {
            Some(f)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_mcp_server(&self) -> Option<&McpServer> {
        if let Self::McpServer(m) = self {
            Some(m)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_ai_memory(&self) -> Option<&AiMemory> {
        if let Self::AiMemory(m) = self {
            Some(m)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_settings(&self) -> Option<&Settings> {
        if let Self::Settings(s) = self {
            Some(s)
        } else {
            None
        }
    }

    #[must_use]
    pub fn with_name_suffix(&self, suffix: &str) -> Self {
        let mut copy = self.clone();
        match &mut copy {
            Self::Host(i) => i.name.push_str(suffix),
            Self::TelnetHost(i) => i.name.push_str(suffix),
            Self::SerialHost(i) => i.name.push_str(suffix),
            Self::Group(i) => i.name.push_str(suffix),
            Self::Key(i) => i.name.push_str(suffix),
            Self::Snippet(i) => i.name.push_str(suffix),
            Self::Proxy(i) => i.name.push_str(suffix),
            Self::AiProvider(i) => i.name.push_str(suffix),
            Self::Skill(i) => i.name.push_str(suffix),
            Self::McpServer(i) => i.name.push_str(suffix),
            Self::AiMemory(i) => i.name.push_str(suffix),
            Self::KnownHost(_)
            | Self::Forward(_)
            | Self::SearchProvider(_)
            | Self::AiConversation(_)
            | Self::AiMessage(_)
            | Self::SkillFile(_)
            | Self::Settings(_) => {}
        }
        copy
    }

    /// Wipes the `data` of an `ai_message` before dropping it: the item map keeps only the header
    /// of a message part, because a long history must not stay in memory.
    pub fn strip_message_data(&mut self) {
        if let Self::AiMessage(m) = self {
            std::mem::take(&mut m.data).zeroize();
        }
    }

    pub fn plaintext_len(&self) -> Result<usize> {
        let mut counter = ByteCounter(0);
        serde_json::to_writer(&mut counter, self)?;
        Ok(counter.0)
    }

    pub fn to_plaintext(&self) -> Result<Zeroizing<Vec<u8>>> {
        // Pre-size so typical items (even a 4096-bit RSA key) never reallocate, which would
        // leave an un-wiped copy of the plaintext in freed memory. A message part can be larger
        // than that and holds conversation content, so its exact size is measured first.
        let capacity = match self {
            Self::AiMessage(_) => {
                let mut counter = ByteCounter(0);
                serde_json::to_writer(&mut counter, self)?;
                counter.0
            }
            _ => 16 * 1024,
        };
        let mut buf = Zeroizing::new(Vec::with_capacity(capacity));
        serde_json::to_writer(&mut *buf, self)?;
        Ok(buf)
    }

    pub fn from_plaintext(bytes: &[u8]) -> Result<Self> {
        Self::from_plaintext_inner(bytes, false)
    }

    /// For the in-memory item map: skips `AiMessage.data` without allocating or unescaping it.
    pub(crate) fn from_plaintext_stripped(bytes: &[u8]) -> Result<Self> {
        Self::from_plaintext_inner(bytes, true)
    }

    fn from_plaintext_inner(bytes: &[u8], strip_message_data: bool) -> Result<Self> {
        // `Item` is internally tagged (`#[serde(tag = "type")]`), which forces serde to buffer the
        // whole JSON into `serde::Content` first. When `"type"` is the first field (as produced by
        // `to_plaintext`), dispatch directly to the variant struct with zero intermediate AST.
        if let Some(kind) = peek_leading_type(bytes) {
            let parsed = match kind {
                "host" => serde_json::from_slice(bytes).map(Self::Host),
                "telnet_host" => serde_json::from_slice(bytes).map(Self::TelnetHost),
                "serial_host" => serde_json::from_slice(bytes).map(Self::SerialHost),
                "group" => serde_json::from_slice(bytes).map(Self::Group),
                "key" => serde_json::from_slice(bytes).map(Self::Key),
                "known_host" => serde_json::from_slice(bytes).map(Self::KnownHost),
                "forward" => serde_json::from_slice(bytes).map(Self::Forward),
                "snippet" => serde_json::from_slice(bytes).map(Self::Snippet),
                "proxy" => serde_json::from_slice(bytes).map(Self::Proxy),
                "ai_provider" => serde_json::from_slice(bytes).map(Self::AiProvider),
                "search_provider" => serde_json::from_slice(bytes).map(Self::SearchProvider),
                "ai_conversation" => serde_json::from_slice(bytes).map(Self::AiConversation),
                "ai_message" if strip_message_data => {
                    serde_json::from_slice::<AiMessageHeader>(bytes)
                        .map(|h| Self::AiMessage(h.into_message()))
                }
                "ai_message" => serde_json::from_slice(bytes).map(Self::AiMessage),
                "skill" => serde_json::from_slice(bytes).map(Self::Skill),
                "skill_file" => serde_json::from_slice(bytes).map(Self::SkillFile),
                "mcp_server" => serde_json::from_slice(bytes).map(Self::McpServer),
                "ai_memory" => serde_json::from_slice(bytes).map(Self::AiMemory),
                "settings" => serde_json::from_slice(bytes).map(Self::Settings),
                _ => return Err(Error::Format("unreadable item".into())),
            };
            return parsed.map_err(|_| Error::Format("unreadable item".into()));
        }
        let mut item: Self =
            serde_json::from_slice(bytes).map_err(|_| Error::Format("unreadable item".into()))?;
        if strip_message_data {
            item.strip_message_data();
        }
        Ok(item)
    }
}

/// Header-only projection; `data` is skipped in place by serde_json without allocating or
/// unescaping up to 40 KB of conversation content.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct AiMessageHeader {
    conversation_id: String,
    entry_id: String,
    part: u32,
    part_count: u32,
    updated_at: i64,
}

impl AiMessageHeader {
    fn into_message(self) -> AiMessage {
        AiMessage {
            conversation_id: self.conversation_id,
            entry_id: self.entry_id,
            part: self.part,
            part_count: self.part_count,
            data: String::new(),
            updated_at: self.updated_at,
        }
    }
}

fn peek_leading_type(bytes: &[u8]) -> Option<&str> {
    let skip_ws = |mut i: usize| -> usize {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        i
    };
    let mut i = skip_ws(0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(i + 1);
    const KEY: &[u8] = b"\"type\"";
    if !bytes.get(i..)?.starts_with(KEY) {
        return None;
    }
    i = skip_ws(i + KEY.len());
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i = skip_ws(i + 1);
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let start = i + 1;
    let mut end = start;
    while end < bytes.len() {
        let b = bytes[end];
        if b == b'"' {
            return std::str::from_utf8(&bytes[start..end]).ok();
        }
        if b == b'\\' || b < 0x20 {
            return None;
        }
        end += 1;
    }
    None
}

struct ByteCounter(usize);

impl std::io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
