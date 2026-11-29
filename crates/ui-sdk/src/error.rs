use thiserror::Error;

/// Typed errors returned by `ui-sdk` registry, agent bridge, behaviors, and dev server.
#[derive(Debug, Error)]
pub enum SdkError {
    #[error("{0}")]
    InvalidStep(String),

    #[error("{0}")]
    InvalidQuery(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    Ambiguous(String),

    #[error("{0}")]
    Hidden(String),

    #[error("{message}")]
    NeedsConfirm { confirm: String, message: String },

    #[error("{0}")]
    Denied(String),

    #[error("{0}")]
    Disabled(String),

    #[error("{0}")]
    UnsupportedAction(String),

    #[error("{0}")]
    InvalidArgument(String),

    #[error("{0}")]
    ActionFailed(String),

    #[error("{0}")]
    Timeout(String),

    #[error("{0}")]
    Cancelled(String),

    #[error("{0}")]
    Server(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
