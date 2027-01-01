#![forbid(unsafe_code)]

pub mod auto_resolve;
pub mod choice_card_request;
pub mod fs_no_follow;
pub mod lock;
pub mod materialize;
pub mod qa_summary;
pub mod registry;
pub mod skill_md;
pub mod store;
pub mod tree;
pub mod verify;
pub mod withdrawn_skills;
pub mod yaml_scalar;

use thiserror::Error;

/// Error returned by skill bundle verification, parsing, or materialization.
#[derive(Debug, Error)]
pub enum SkillBundleError {
    #[error("{code}: {message}")]
    Rejected { code: &'static str, message: String },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl SkillBundleError {
    pub fn rejected(code: &'static str, message: impl Into<String>) -> Self {
        Self::Rejected {
            code,
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Rejected { code, .. } => code,
            Self::Io(_) => "io_error",
            Self::Json(_) => "invalid_json",
        }
    }
}
