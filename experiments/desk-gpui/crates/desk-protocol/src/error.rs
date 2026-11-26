use thiserror::Error;

/// Errors returned by `desk-protocol` operations.
#[derive(Debug, Error)]
pub enum DeskError {
    /// Invalid configuration (non-loopback URL, empty token, invalid dimensions, or unsafe path).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// HTTP or WebSocket transport failure.
    #[error("transport error: {0}")]
    Transport(String),

    /// HTTP request returned a non-success status code.
    #[error("http error {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// JSON serialization or deserialization failure.
    #[error("protocol decode error: {0}")]
    Decode(#[from] serde_json::Error),

    /// Protocol invariant violation from the server.
    #[error("protocol error: {0}")]
    Protocol(String),

    /// Attaching to an existing PTY failed; never falls back to spawning a new PTY.
    #[error("failed to attach to pty '{pty_id}': {message}")]
    PtyAttachFailed { pty_id: String, message: String },

    /// Local filesystem I/O failure (e.g. token file or binding file).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}
