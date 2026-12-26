use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("drizzle migrations directory not found")]
    MigrationsNotFound,
    #[error(
        "database was created by a newer or different server version: this server knows \
         migrations up to {newest_known}, but the database also has {}; the database was not \
         changed; install that server version again or restore a backup made by this version",
        .unknown.join(", ")
    )]
    UnknownMigrations {
        newest_known: String,
        unknown: Vec<String>,
    },
    #[error("foreign key check failed after migrations: {0}")]
    ForeignKeyCheck(String),
    #[error("not found: {code}: {message}")]
    NotFound { code: &'static str, message: String },
    #[error("invalid argument: {code}: {message}")]
    InvalidInput { code: &'static str, message: String },
    #[error("conflict: {code}: {message}")]
    Conflict { code: &'static str, message: String },
    #[error("forbidden: {code}: {message}")]
    Forbidden { code: &'static str, message: String },
    #[error("forbidden: {code}: {message}")]
    ForbiddenForBot {
        code: &'static str,
        message: String,
        bot_id: String,
    },
    #[error("gone: {code}: {message}")]
    Gone { code: &'static str, message: String },
    #[error("insufficient storage: {code}: {message}")]
    InsufficientStorage { code: &'static str, message: String },
    #[error("capability unavailable: {}: {message}", .capability.id())]
    CapabilityUnavailable {
        capability: af_protocol::capabilities::CapabilityId,
        reason: af_protocol::capabilities::CapabilityUnavailableReason,
        message: String,
    },
    #[error("database mutex poisoned")]
    Poisoned,
}

#[cfg(any(test, feature = "test-support"))]
impl DbError {
    pub fn forbidden_code(&self) -> Option<&'static str> {
        match self {
            Self::Forbidden { code, .. } | Self::ForbiddenForBot { code, .. } => Some(code),
            _ => None,
        }
    }
}
