use thiserror::Error;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("{0}")]
    Config(String),
    #[error("transport: {0}")]
    Transport(String),
    #[error("server error {code}: {message}")]
    Rpc { code: i64, message: String },
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("{message}")]
    Rejected { code: &'static str, message: String },
    #[error("state: {0}")]
    State(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

impl SyncError {
    pub fn rejected(code: &'static str, message: impl Into<String>) -> Self {
        Self::Rejected {
            code,
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Config(_) => "config_invalid",
            Self::Transport(_) => "transport",
            Self::Rpc { .. } => "server_error",
            Self::Protocol(_) => "protocol",
            Self::Rejected { code, .. } => code,
            Self::State(_) => "state_unreadable",
            Self::Io(_) => "io",
        }
    }
}
