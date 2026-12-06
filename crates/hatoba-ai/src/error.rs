//! Messages never carry an API key or request content: an HTTP error carries the provider's own
//! error message, and network errors describe the failure without the URL, so the desktop shell can
//! show them and hand them to the model as tool results.

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    /// The message never contains the key.
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("HTTP {status}: {message}")]
    Http {
        /// HTTP status, or the status implied by a mid-stream error event.
        status: u16,
        message: String,
    },
    #[error("network error: {0}")]
    Network(String),
    #[error("unexpected response: {0}")]
    Protocol(String),
    #[error("blocked: {0}")]
    Blocked(String),
    #[error("unsupported content type: {0}")]
    UnsupportedContentType(String),
    #[error("{0}")]
    SignIn(String),
    #[error("cancelled")]
    Cancelled,
}

impl AiError {
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Http { status, .. } => Some(*status),
            _ => None,
        }
    }
}
