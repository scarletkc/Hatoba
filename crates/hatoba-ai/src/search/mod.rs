//! Running them on the host is the desktop shell's part, with the scripts in
//! `hatoba_ssh::remote_search`.

mod glob;
mod pattern;
mod results;

#[cfg(test)]
mod tests;

pub use glob::*;
pub use pattern::*;
pub use results::*;
