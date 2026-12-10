//! `hatoba hosts`, `hatoba exec` and `hatoba cp` let other programs, such as coding agents
//! and scripts, use the hosts saved in Hatoba, and `hatoba memory` lets them read and
//! change the AI assistant's memories of those hosts. The command asks the running app over
//! a local endpoint ([`endpoint`], [`protocol`]); the app signs in with the vault's
//! credentials and sends back only what the command printed or the file copied. Any other
//! command line opens Hatoba with its arguments.
//!
//! On Windows this runs as `hatoba.exe`, a console program beside the app, whose own
//! executable has no console. Elsewhere the app's executable runs it before anything else
//! ([`runs_here`]).

mod args;
mod client;
pub mod endpoint;
pub mod protocol;

use std::ffi::{OsStr, OsString};

pub use args::{COMMANDS, SWITCH};

#[derive(Debug, Clone, Copy)]
pub struct App {
    pub identifier: &'static str,
    pub main_binary: &'static str,
    pub version: &'static str,
}

pub fn own_command(first: Option<&OsStr>) -> bool {
    first
        .and_then(OsStr::to_str)
        .is_some_and(|word| COMMANDS.contains(&word))
}

pub fn runs_here(first: Option<&OsStr>) -> bool {
    own_command(first)
        || first
            .and_then(OsStr::to_str)
            .is_some_and(|word| args::rejected(word).is_some())
}

/// What the macOS and Linux launchers put before the first word of their command line to ask the
/// app's executable whether this command runs it ([`answer`]). The macOS launcher is written once,
/// so a list of the words in it would miss the commands a later version adds, and the words that
/// fail can't be listed.
pub const ASK: &str = "--own-command";

pub fn answer(args: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let mut args = args.into_iter();
    (args.next()? == ASK).then(|| i32::from(!runs_here(args.next().as_deref())))
}

pub fn run(app: &App, argv: impl IntoIterator<Item = OsString>) -> i32 {
    match args::parse(argv.into_iter().skip(1).collect()) {
        Ok(command) => client::run(app, command),
        Err(message) => {
            eprintln!("hatoba: {message}\nRun hatoba --help to see how to use it.");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_whether_this_command_runs_a_word() {
        let answer = |words: &[&str]| answer(words.iter().map(OsString::from));
        for command in COMMANDS {
            assert_eq!(answer(&[ASK, command]), Some(0), "{command}");
        }
        for word in ["exce", "list", "--list"] {
            assert_eq!(answer(&[ASK, word]), Some(0), "{word}");
            assert!(runs_here(Some(OsStr::new(word))), "{word}");
            assert!(!own_command(Some(OsStr::new(word))), "{word}");
        }
        for word in ["db", "Exec", "", "-p"] {
            assert_eq!(answer(&[ASK, word]), Some(1), "{word}");
        }
        assert_eq!(answer(&[ASK]), Some(1));
        for words in [&[][..], &["exec", "db", "ls"], &["db", ASK]] {
            assert_eq!(answer(words), None, "{words:?}");
        }
        assert!(!own_command(Some(OsStr::new(ASK))));
    }
}
