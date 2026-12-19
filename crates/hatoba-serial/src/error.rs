use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SerialError {
    #[error("there is no such serial port")]
    NotFound,
    #[error("the serial port is in use")]
    Busy,
    #[error("no permission to open the serial port")]
    Denied,
    #[error("the serial port went away")]
    Gone,
    #[error("the session has ended")]
    Closed,
    #[error("the serial port does not work with these settings: {0}")]
    Unusable(String),
}
