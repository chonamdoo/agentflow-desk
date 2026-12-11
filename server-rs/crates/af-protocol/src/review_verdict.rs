use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    Approve,
    RequestChanges,
}

impl ReviewVerdict {
    pub fn from_line(line: &str) -> Option<Self> {
        let cleaned = line.trim().replace("**", "").replace('`', "");
        let lower = cleaned.to_ascii_lowercase();
        let rest = lower.strip_prefix("verdict:")?.trim().trim_end_matches('.');
        match rest {
            "approve" | "approved" => Some(Self::Approve),
            "request_changes" | "request changes" | "changes_requested" => {
                Some(Self::RequestChanges)
            }
            _ => None,
        }
    }
}
