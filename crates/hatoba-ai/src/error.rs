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
    /// Nothing was sent: Workers AI has no list next to its System One models, and takes a request
    /// for one as a call to a model named `models`.
    #[error("Workers AI has no model list")]
    NoModelList,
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

    /// The message without the prefix of its kind, for a connection test, which shows the kind
    /// on its own.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::Http { message, .. }
            | Self::InvalidUrl(message)
            | Self::Config(message)
            | Self::Network(message)
            | Self::Protocol(message) => message.clone(),
            other => other.to_string(),
        }
    }
}
