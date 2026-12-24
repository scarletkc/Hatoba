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
    /// The request or its response broke off, so the same request may work next time.
    #[error("network error: {0}")]
    Network(String),
    /// No connection could be made: offline, a failed DNS lookup, nothing listening.
    #[error("network error: {0}")]
    Connect(String),
    /// The connection fails the same way each time until something is set up differently: TLS or
    /// a certificate, a proxy that wants a sign-in, redirects without end.
    #[error("network error: {0}")]
    Setup(String),
    #[error("unexpected response: {0}")]
    Protocol(String),
    #[error("blocked: {0}")]
    Blocked(String),
    #[error("unsupported content type: {0}")]
    UnsupportedContentType(String),
    #[error("{0}")]
    SignIn(String),
    /// A request made for a provider or a model that the settings no longer have, or have with
    /// another protocol.
    #[error("{0}")]
    Outdated(String),
    /// Nothing was sent: a Workers AI base URL has no `/models`, and takes a request for it as a
    /// call to a model named `models`.
    #[error("no model list at this base URL")]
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
            | Self::Connect(message)
            | Self::Setup(message)
            | Self::Protocol(message) => message.clone(),
            other => other.to_string(),
        }
    }
}
