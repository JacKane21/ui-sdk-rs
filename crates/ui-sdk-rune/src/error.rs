use thiserror::Error;
use ui_sdk::SdkError;

/// Typed errors returned by the Rune `ui-sdk` bridge and offscreen renderer.
#[derive(Debug, Error)]
pub enum RuneBridgeError {
    #[error("SDK error: {0}")]
    Sdk(#[from] SdkError),

    #[error("GPU initialization failed: {0}")]
    Gpu(String),

    #[error("invalid capture dimensions: {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },

    #[error("RGBA buffer length mismatch: expected {expected} bytes, got {actual}")]
    PixelBufferMismatch { expected: usize, actual: usize },

    #[error("PNG encoding failed: {0}")]
    PngEncode(String),

    #[error("Rune UI thread closed before handling bridge request")]
    UiClosed,

    #[error("bridge runtime error: {0}")]
    Runtime(String),

    #[error("Rune app error: {0}")]
    App(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<RuneBridgeError> for SdkError {
    fn from(err: RuneBridgeError) -> Self {
        match err {
            RuneBridgeError::Sdk(sdk) => sdk,
            RuneBridgeError::Io(io) => Self::Io(io),
            other => Self::Server(other.to_string()),
        }
    }
}
