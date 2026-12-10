//! Hatoba declares no client capability (no sampling, elicitation or roots). It uses a server's
//! tools for the model, and its prompts and resources only when the user picks one in the panel's
//! `/` or `@` menu.
//!
//! Nothing here logs an environment or header value, a tool's arguments or result, or a server's
//! stderr, and error messages carry none of them. The `rmcp` SDK itself logs protocol messages and
//! session ids through `tracing` (at `info` and below), so the application's log filter must
//! silence the `rmcp` target.

use std::fmt;

use zeroize::Zeroizing;

pub mod change;
mod check;
mod client;
pub mod config;
pub mod deferred;
mod names;
mod schema;
mod stdio;
#[cfg(test)]
mod tests;

pub use client::{McpConnection, prompt_text, resource_text};
pub use names::{MAX_TOOL_NAME_LEN, MCP_PREFIX, tool_names};
pub use schema::clean_schema;
pub use stdio::{STDERR_LINES, StderrTail};

/// How to reach an MCP server. The environment and header values are secrets: they are wiped when
/// dropped, never printed by `Debug`, and only the child process or the server receives them.
/// `Debug` does not print the URL beyond its scheme, host and port (hosted servers often carry a
/// token in the path or query), nor the arguments (only how many there are).
#[derive(Clone, PartialEq, Eq)]
pub enum McpTransportConfig {
    Stdio {
        command: String,
        args: Vec<String>,
        /// A `PATH` here is also the one the command is looked up on.
        env: Vec<(String, Zeroizing<String>)>,
    },
    Http {
        url: String,
        headers: Vec<(String, Zeroizing<String>)>,
    },
}

impl McpTransportConfig {
    #[must_use]
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
        }
    }
}

impl fmt::Debug for McpTransportConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn redacted(pairs: &[(String, Zeroizing<String>)]) -> Vec<(&str, &'static str)> {
            pairs
                .iter()
                .map(|(name, _)| (name.as_str(), "<redacted>"))
                .collect()
        }
        match self {
            Self::Stdio { command, args, env } => f
                .debug_struct("Stdio")
                .field("command", command)
                .field("arg_count", &args.len())
                .field("env", &redacted(env))
                .finish(),
            Self::Http { url, headers } => f
                .debug_struct("Http")
                .field("origin", &origin_of(url))
                .field("headers", &redacted(headers))
                .finish(),
        }
    }
}

fn origin_of(url: &str) -> String {
    let Ok(url) = url::Url::parse(url.trim()) else {
        return "<invalid URL>".into();
    };
    let Some(host) = url.host_str() else {
        return "<no host>".into();
    };
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

/// They are hints for display only and never change whether a call asks for approval.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolAnnotations {
    pub title: Option<String>,
    pub read_only_hint: Option<bool>,
    pub destructive_hint: Option<bool>,
    pub idempotent_hint: Option<bool>,
    pub open_world_hint: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct McpTool {
    pub name: String,
    /// It reaches the model as instructions, so settings show it in full.
    pub description: String,
    pub input_schema: serde_json::Value,
    pub annotations: ToolAnnotations,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpToolResult {
    pub is_error: bool,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpPrompt {
    pub name: String,
    pub title: Option<String>,
    pub description: String,
    pub arguments: Vec<McpPromptArgument>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpPromptArgument {
    pub name: String,
    pub description: String,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub title: Option<String>,
    pub description: String,
    pub mime_type: Option<String>,
}

/// Messages never contain an environment or header value, a URL, a tool's arguments or result, or
/// stderr; the stderr tail is available separately ([`McpConnection::stderr_tail`],
/// [`StderrTail`]).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum McpError {
    #[error("the server could not start: {0}")]
    Spawn(String),
    #[error("command not found: {0}")]
    CommandNotFound(String),
    #[error("could not connect to the server: {0}")]
    Connect(String),
    #[error("unexpected answer from the server: {0}")]
    Protocol(String),
    #[error("the server returned an error: {0}")]
    Server(String),
    #[error("the server connection is closed")]
    Closed,
    #[error("the server did not answer in time")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
}
