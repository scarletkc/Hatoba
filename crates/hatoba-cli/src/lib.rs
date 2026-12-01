//! The `hatoba` command's own commands (HOST-15): `hatoba hosts`, `hatoba exec` and `hatoba cp`
//! let other programs, such as coding agents and scripts, use the hosts saved in Hatoba, and
//! `hatoba memory` lets them read and change the AI assistant's memories of those hosts (AI-53).
//! The command asks the running app over a local endpoint ([`endpoint`], [`protocol`]); the app
//! signs in with the vault's credentials and sends back only what the command printed or the file
//! copied. Any other command line opens Hatoba with its arguments (HOST-13).
//!
//! On Windows this runs as `hatoba.exe`, a console program beside the app, whose own executable
//! has no console. Elsewhere the app's executable runs it before anything else ([`runs_here`]).

mod args;
mod client;
pub mod endpoint;
pub mod protocol;

use std::ffi::{OsStr, OsString};

pub use args::{COMMANDS, SWITCH};

/// The app this command belongs to, from the build's Tauri configuration.
#[derive(Debug, Clone, Copy)]
pub struct App {
    /// Tauri's `identifier`, which names the endpoint.
    pub identifier: &'static str,
    /// Tauri's `mainBinaryName`, the app's executable without `.exe`.
    pub main_binary: &'static str,
    pub version: &'static str,
}

/// Whether a command line, given without the program, is one of this command's own.
pub fn own_command(first: Option<&OsStr>) -> bool {
    first
        .and_then(OsStr::to_str)
        .is_some_and(|word| COMMANDS.contains(&word))
}

/// Whether this command runs a command line, given without the program, in the terminal instead
/// of opening Hatoba with it: one of its own commands, or a first word that fails, such as a
/// misspelled command, whose message only the terminal can show.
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

/// The exit status that answers a launcher, for a command line, given without the program, that
/// starts with [`ASK`]: 0 when this command runs the word after it ([`runs_here`]), 1 when Hatoba
/// opens with it.
pub fn answer(args: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let mut args = args.into_iter();
    (args.next()? == ASK).then(|| i32::from(!runs_here(args.next().as_deref())))
}

/// Runs a command line, given with the program first as `std::env::args_os` has it, and returns
/// the exit status.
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

    /// HOST-13: the macOS and Linux launchers ask which words this command runs.
    #[test]
    fn answers_whether_this_command_runs_a_word() {
        let answer = |words: &[&str]| answer(words.iter().map(OsString::from));
        for command in COMMANDS {
            assert_eq!(answer(&[ASK, command]), Some(0), "{command}");
        }
        // Words that fail run here too, so the terminal shows why.
        for word in ["exce", "list", "--list"] {
            assert_eq!(answer(&[ASK, word]), Some(0), "{word}");
            assert!(runs_here(Some(OsStr::new(word))), "{word}");
            assert!(!own_command(Some(OsStr::new(word))), "{word}");
        }
        for word in ["db", "Exec", "", "-p"] {
            assert_eq!(answer(&[ASK, word]), Some(1), "{word}");
        }
        assert_eq!(answer(&[ASK]), Some(1));
        // Any other command line asks nothing, and the question is not a command.
        for words in [&[][..], &["exec", "db", "ls"], &["db", ASK]] {
            assert_eq!(answer(words), None, "{words:?}");
        }
        assert!(!own_command(Some(OsStr::new(ASK))));
    }
}
