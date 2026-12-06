//! The desktop app keeps the commands, and gives the runtime what it needs through small
//! traits: where a turn's events go ([`ai::EventSink`]), the sync trigger and the tabs'
//! sessions ([`ai::AiEnv`]), where MCP status changes go ([`mcp::McpEvents`]), and its
//! async runtime ([`runtime::set`]). So the turn and MCP tests run without Tauri.

pub mod ai;
pub mod dropped;
pub mod dto;
mod http;
pub mod mcp;
pub mod runtime;
pub mod settings;
pub mod skills;

use hatoba_ipc::error;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
