//! The app's executable has no console, so this console program runs the commands that print what
//! they get back, such as `hatoba exec`.

const APP: hatoba_cli::App = hatoba_cli::App {
    identifier: env!("HATOBA_IDENTIFIER"),
    main_binary: env!("HATOBA_MAIN_BINARY"),
    version: env!("CARGO_PKG_VERSION"),
};

fn main() {
    std::process::exit(hatoba_cli::run(&APP, std::env::args_os()));
}
