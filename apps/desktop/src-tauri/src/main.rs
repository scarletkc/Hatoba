// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // HOST-13: the macOS and Linux launchers ask whether the command runs a word, since the
    // macOS one is written once and the words that fail can't be listed.
    #[cfg(unix)]
    if let Some(status) = hatoba_cli::answer(std::env::args_os().skip(1)) {
        std::process::exit(status);
    }
    // HOST-15: the `hatoba` command's own commands, such as `hatoba exec`, and the command lines
    // it refuses run before the app would start. On Windows `hatoba.exe` runs them
    // (`src/bin/hatoba-cli.rs`), since this executable has no console to print to.
    #[cfg(unix)]
    if hatoba_cli::runs_here(std::env::args_os().nth(1).as_deref()) {
        std::process::exit(hatoba_cli::run(
            &hatoba_desktop_lib::CLI_APP,
            std::env::args_os(),
        ));
    }
    hatoba_desktop_lib::run()
}
