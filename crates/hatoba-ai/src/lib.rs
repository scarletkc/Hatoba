//! Depends on neither Tauri nor `hatoba-ssh`: the desktop shell owns the turn loop, the vault and
//! the terminal, and calls into this crate to build requests from stored entries, stream responses,
//! run the web tools, read skills and talk to MCP servers.
//!
//! Nothing here logs an API key, a request or response body, conversation content, an MCP server's
//! environment or header values, or its stderr.
//!
//! # Cargo features
//!
//! * `test-util`: exposes `test_support` (`provider()`, `bodies()`, `sse()`, `stalling_server()`)
//!   for other crates' tests. Never enable it in a shipping build.

#![forbid(unsafe_code)]

pub mod chat;
pub mod chatgpt;
pub mod decision;
pub mod entry;
pub mod error;
pub mod files;
pub mod judge;
pub mod mcp;
pub mod models;
mod net;
pub mod provider;
pub mod search;
pub mod skills;
#[cfg(any(test, feature = "test-util"))]
pub mod test_support;
pub mod tokens;
pub mod tools;
pub mod web;

pub use error::AiError;
