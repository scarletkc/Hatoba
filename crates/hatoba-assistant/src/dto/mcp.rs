use std::fmt;

use serde::{Deserialize, Serialize};
use specta::Type;
use zeroize::Zeroize;

use super::providers::redacted;

// Environment and header values travel one way, WebView → Rust, like API keys: views carry
// only their names, and the inputs that carry them print them redacted and wipe them when
// dropped.

/// Environment and header values never reach the WebView, only their names.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpTransportView {
    Stdio {
        command: String,
        args: Vec<String>,
        env_keys: Vec<String>,
    },
    Http {
        url: String,
        header_keys: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpServerView {
    pub id: String,
    pub name: String,
    pub transport: McpTransportView,
    /// Ask even in bypass mode. Synced.
    pub always_ask: bool,
    /// A server from another device starts enabled only for `http`.
    pub enabled: bool,
    pub always_allow: bool,
    pub always_allow_tools: Vec<String>,
    pub updated_at: i64,
}

#[derive(Clone, Deserialize, Type)]
pub struct McpSecretInput {
    pub key: String,
    /// `None` keeps the saved value for this key.
    pub value: Option<String>,
}

impl fmt::Debug for McpSecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpSecretInput")
            .field("key", &self.key)
            .field("value", &redacted(self.value.as_deref()))
            .finish()
    }
}

impl Drop for McpSecretInput {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpTransportInput {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<McpSecretInput>,
    },
    Http {
        url: String,
        headers: Vec<McpSecretInput>,
    },
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct McpServerInput {
    pub id: Option<String>,
    pub name: String,
    pub transport: McpTransportInput,
    pub always_ask: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum McpServerState {
    Stopped,
    Starting,
    Running,
    Failed,
}

/// Shown on the approval card; never changes whether a call asks.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq, Default)]
pub struct McpToolAnnotations {
    pub title: Option<String>,
    pub read_only_hint: Option<bool>,
    pub destructive_hint: Option<bool>,
    pub idempotent_hint: Option<bool>,
    pub open_world_hint: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpToolView {
    /// The name offered to the model, `mcp__<server>__<tool>` after cleaning.
    pub name: String,
    pub tool: String,
    pub description: String,
    pub annotations: McpToolAnnotations,
    pub always_allow: bool,
}

/// A server's live state, also pushed as `ai://mcp-status` on every change. The stderr
/// lines stay in memory and are never logged.
#[derive(Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpServerStatus {
    pub server_id: String,
    pub state: McpServerState,
    pub error: Option<String>,
    /// The last stderr lines of a `stdio` server, kept in memory only.
    pub stderr: Vec<String>,
    pub tools: Vec<McpToolView>,
    pub prompts: Vec<McpPromptView>,
    pub resources: Vec<McpResourceView>,
}

impl fmt::Debug for McpServerStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServerStatus")
            .field("server_id", &self.server_id)
            .field("state", &self.state)
            .field("error", &self.error.is_some())
            .field("stderr", &format_args!("<{} lines>", self.stderr.len()))
            .field("tools", &self.tools.len())
            .field("prompts", &self.prompts.len())
            .field("resources", &self.resources.len())
            .finish()
    }
}

/// A server's prompt: the `/` menu offers it as `/mcp__<server>__<prompt>`, which the panel
/// names across the servers a conversation uses, as tool names are.
#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpPromptView {
    pub name: String,
    pub title: Option<String>,
    pub description: String,
    pub arguments: Vec<McpPromptArgumentView>,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpPromptArgumentView {
    pub name: String,
    pub description: String,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpResourceView {
    pub uri: String,
    pub name: String,
    pub title: Option<String>,
    pub description: String,
    pub mime_type: Option<String>,
}

#[derive(Clone, Deserialize, Type)]
pub struct McpPromptArgumentInput {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for McpPromptArgumentInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpPromptArgumentInput")
            .field("name", &self.name)
            .field(
                "value",
                &format_args!("<{} chars>", self.value.chars().count()),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpToolInfo {
    pub server_id: String,
    pub server_name: String,
    pub always_ask: bool,
    pub tool: McpToolView,
}

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
pub struct McpProxyInfo {
    /// Null when the conversation has no tool of that name or its server was deleted.
    pub tool: Option<McpToolInfo>,
    /// False when the call cannot run: it then gets its error result without asking.
    pub runs: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct McpImportServer {
    pub name: String,
    pub transport: McpTransportView,
    /// A saved server has this name; the import adds a numeric suffix.
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct McpImportSkipped {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct McpImportPreview {
    pub servers: Vec<McpImportServer>,
    pub skipped: Vec<McpImportSkipped>,
}
