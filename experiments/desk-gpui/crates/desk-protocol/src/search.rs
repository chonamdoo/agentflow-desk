use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::DeskError;
use crate::transcript::ToolKind;

/// Session role filter accepted by `GET /api/search/transcripts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptSearchRole {
    Orchestrator,
    Pm,
    Agent,
}

impl TranscriptSearchRole {
    /// Returns the wire query string representation expected by Desk.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::Pm => "pm",
            Self::Agent => "agent",
        }
    }
}

/// Query parameters for `GET /api/search/transcripts`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptSearchQuery {
    pub q: String,
    pub project_id: Option<String>,
    pub role: Option<TranscriptSearchRole>,
    pub include_archived: Option<bool>,
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

impl TranscriptSearchQuery {
    /// Creates a transcript search query with default optional filters.
    pub fn new(q: impl Into<String>) -> Self {
        Self {
            q: q.into(),
            ..Self::default()
        }
    }

    /// Validates client-side bounds matching `@codeden/contracts` `TranscriptSearchQuery`.
    pub fn validate(&self) -> Result<(), DeskError> {
        let trimmed = self.q.trim();
        let char_count = trimmed.chars().count();
        if char_count == 0 || char_count > 200 {
            return Err(DeskError::InvalidConfig(
                "search query q must be 1..=200 non-whitespace characters".to_string(),
            ));
        }
        if let Some(limit) = self.limit
            && !(1..=100).contains(&limit)
        {
            return Err(DeskError::InvalidConfig(
                "search limit must be in 1..=100".to_string(),
            ));
        }
        if let Some(cursor) = self.cursor.as_deref()
            && (cursor.is_empty()
                || cursor.len() > 16
                || !cursor.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(DeskError::InvalidConfig(
                "search cursor must be 1..=16 ASCII digits".to_string(),
            ));
        }
        Ok(())
    }

    pub(crate) fn write_query_pairs(&self, url: &mut Url) -> Result<(), DeskError> {
        self.validate()?;
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("q", self.q.trim());
        if let Some(project_id) = self
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("projectId", project_id);
        }
        if let Some(role) = self.role {
            pairs.append_pair("role", role.as_str());
        }
        if let Some(include_archived) = self.include_archived {
            pairs.append_pair(
                "includeArchived",
                if include_archived { "true" } else { "false" },
            );
        }
        if let Some(cursor) = self.cursor.as_deref() {
            pairs.append_pair("cursor", cursor);
        }
        if let Some(limit) = self.limit {
            pairs.append_pair("limit", &limit.to_string());
        }
        Ok(())
    }
}

/// Highlighted fragment of a transcript search hit snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetPart {
    pub text: String,
    #[serde(rename = "match")]
    pub is_match: bool,
}

/// Single matched transcript item returned by `GET /api/search/transcripts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSearchHit {
    pub session_id: String,
    pub thread_id: String,
    pub item_id: String,
    pub anchor_item_id: String,
    pub kind: String,
    #[serde(default)]
    pub tool_kind: Option<ToolKind>,
    #[serde(default)]
    pub snippet: Vec<SnippetPart>,
    pub ts: String,
}

/// Response payload from `GET /api/search/transcripts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSearchResponse {
    pub query: String,
    #[serde(default)]
    pub hits: Vec<TranscriptSearchHit>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}
