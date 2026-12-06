use thiserror::Error;

#[derive(Debug, Error)]
pub enum LocalError {
    #[error("this computer has no shell \"{0}\"")]
    UnknownShell(String),
    #[error("the shell could not be started: {0}")]
    Spawn(String),
    #[error("the terminal has ended")]
    Closed,
    #[error("{0}")]
    Io(String),
}
