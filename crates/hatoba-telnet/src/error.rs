use thiserror::Error;

#[derive(Debug, Error)]
pub enum TelnetError {
    #[error("the connection has ended")]
    Closed,
}
