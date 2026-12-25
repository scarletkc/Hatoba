//! tauri-specta exports them, with their doc comments, to `apps/desktop/src/ipc/bindings.ts`, the
//! frontend's only definition of them.
//! **No DTO carries a secret**: hosts expose `has_password`, keys expose only public material.
//! Inputs may carry secrets one way (WebView → Rust), e.g. a new host password. Only the commands
//! with `_show_` in their name, such as `host_show_password`, send one back, when the user asks to
//! see it.

pub use hatoba_assistant::dto::*;

mod app;
mod convert;
mod hosts;
mod sessions;
mod settings;
mod sync;

#[cfg(test)]
mod tests;

pub use app::*;
pub use hosts::*;
pub use sessions::*;
pub use settings::*;
pub use sync::*;
