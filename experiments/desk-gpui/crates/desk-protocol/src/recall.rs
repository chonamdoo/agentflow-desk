use crate::client::DeskClient;
use crate::error::DeskError;
use crate::usage::ServerTranscriptSearchQuery;
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerMessage {
    pub session_id: String,
    pub thread_id: String,
    pub item_id: String,
    pub project_id: Option<String>,
    pub visibility_scope: String,
    pub created_at: String,
    pub speaker_origin: String,
    pub kind: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerHit {
    #[serde(flatten)]
    pub message: OwnerMessage,
    pub anchor_item_id: String,
    pub snippet: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerResults {
    pub query: String,
    pub hits: Vec<OwnerHit>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerSource {
    #[serde(flatten)]
    pub message: OwnerMessage,
    pub text: String,
    pub updated_at: String,
    pub content_revision: u64,
    pub content_sha256: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteRef {
    session_id: String,
    item_id: String,
    content_revision: u64,
    content_sha256: String,
}

fn identifier(value: &str) -> Result<&str, DeskError> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().count() > 200
        || matches!(value, "." | "..")
        || value.contains(['/', '\\', ','])
        || value.chars().any(char::is_control)
    {
        return Err(DeskError::InvalidConfig("invalid recall identifier".into()));
    }
    Ok(value)
}

impl OwnerMessage {
    fn check(&self) -> Result<(), DeskError> {
        identifier(&self.session_id)?;
        identifier(&self.item_id)?;
        if self.speaker_origin != "owner"
            || self.kind != "user_message"
            || self.visibility_scope.is_empty()
        {
            return Err(DeskError::Protocol("unexpected recall source".into()));
        }
        Ok(())
    }
}

impl OwnerSource {
    pub fn quote_ref(&self) -> Result<QuoteRef, DeskError> {
        self.message.check()?;
        if self.content_revision == 0
            || self.content_sha256 != crate::digest::sha256_hex(self.text.as_bytes())
        {
            return Err(DeskError::Protocol("source_revision_mismatch".into()));
        }
        Ok(QuoteRef {
            session_id: self.message.session_id.clone(),
            item_id: self.message.item_id.clone(),
            content_revision: self.content_revision,
            content_sha256: self.content_sha256.clone(),
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallSelection {
    client_message_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    quote_refs: Vec<QuoteRef>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    exclude_memory_ids: Vec<String>,
}

pub(crate) fn validate_exclusions(ids: &[String]) -> Result<(), DeskError> {
    if ids.len() > 64 {
        return Err(DeskError::InvalidConfig(
            "too many excluded memories".into(),
        ));
    }
    for id in ids {
        identifier(id)?;
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(DeskError::InvalidConfig("invalid memory identifier".into()));
        }
    }
    Ok(())
}

impl std::fmt::Debug for RecallSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecallSelection")
            .field("quotes", &self.quote_refs.len())
            .field("exclusions", &self.exclude_memory_ids.len())
            .finish()
    }
}

impl RecallSelection {
    pub fn client_message_id(&self) -> &str {
        &self.client_message_id
    }
    pub fn quotes(&self) -> &[QuoteRef] {
        &self.quote_refs
    }
    pub fn exclusions(&self) -> &[String] {
        &self.exclude_memory_ids
    }
    pub fn has_quotes(&self) -> bool {
        !self.quote_refs.is_empty()
    }
    pub fn new(
        client_message_id: String,
        quote_refs: Vec<QuoteRef>,
        mut exclude_memory_ids: Vec<String>,
    ) -> Result<Self, DeskError> {
        identifier(&client_message_id)?;
        if quote_refs.len() > 8 || (quote_refs.is_empty() && exclude_memory_ids.is_empty()) {
            return Err(DeskError::InvalidConfig("invalid recall selection".into()));
        }
        validate_exclusions(&exclude_memory_ids)?;
        exclude_memory_ids.sort();
        exclude_memory_ids.dedup();
        Ok(Self {
            client_message_id,
            quote_refs,
            exclude_memory_ids,
        })
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallMemory {
    pub memory_id: String,
    pub approved_by: String,
    pub source_session_id: String,
    pub source_item_id: String,
    pub content_revision: u64,
    pub content_sha256: String,
    pub project_id: Option<String>,
    pub target_kind: String,
    pub visibility_scope: String,
    pub pinned: bool,
    pub approved_at: String,
    pub status: MemoryStatus,
    pub supersedes_id: Option<String>,
    pub status_reason: Option<String>,
    pub updated_at: String,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Active,
    Revoked,
    Superseded,
    Invalidated,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedMemory {
    pub memory_id: String,
    pub reason_code: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallPlan {
    pub memory_ids: Vec<String>,
    pub skipped: Vec<SkippedMemory>,
    pub total_bytes: u64,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallMemories {
    pub items: Vec<RecallMemory>,
    pub next_session: Option<RecallPlan>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedMemory {
    pub memory: RecallMemory,
    pub duplicate: bool,
    pub superseded_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokedMemory {
    pub memory: RecallMemory,
    pub already_revoked: bool,
}

impl DeskClient {
    fn recall_url(&self, path: &str, segments: &[&str]) -> Result<Url, DeskError> {
        let mut url = self.config().http_url(path)?;
        for part in segments {
            url.path_segments_mut()
                .map_err(|_| DeskError::InvalidConfig("invalid recall base".into()))?
                .push(identifier(part)?);
        }
        Ok(url)
    }

    pub async fn owner_source(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<OwnerSource, DeskError> {
        let url = self.recall_url("api/sessions", &[session_id, "items", item_id, "source"])?;
        let source: OwnerSource = self.get_url_json(url).await?;
        if source.message.session_id != session_id || source.message.item_id != item_id {
            return Err(DeskError::Protocol("unexpected recall source".into()));
        }
        source.quote_ref()?;
        Ok(source)
    }

    pub async fn search_owner_transcripts(
        &self,
        query: &ServerTranscriptSearchQuery,
    ) -> Result<OwnerResults, DeskError> {
        let mut url = self.config().http_url("api/search/transcripts")?;
        query.write_query_pairs(&mut url)?;
        url.query_pairs_mut().append_pair("speaker", "owner");
        let results: OwnerResults = self.get_url_json(url).await?;
        for hit in &results.hits {
            hit.message.check()?;
        }
        Ok(results)
    }

    pub async fn recall_memories(
        &self,
        project_id: Option<&str>,
        excluded: &[String],
    ) -> Result<RecallMemories, DeskError> {
        validate_exclusions(excluded)?;
        let mut url = self.config().http_url("api/recall/memories")?;
        if let Some(id) = project_id {
            url.query_pairs_mut()
                .append_pair("projectId", identifier(id)?);
        }
        if !excluded.is_empty() {
            url.query_pairs_mut()
                .append_pair("excludeMemoryIds", &excluded.join(","));
        }
        self.get_url_json(url).await
    }

    pub async fn approve_recall_memory(
        &self,
        source: &QuoteRef,
    ) -> Result<ApprovedMemory, DeskError> {
        let url = self.config().http_url("api/recall/memories")?;
        let response: ApprovedMemory = self.post_url_json(url, source).await?;
        let memory = &response.memory;
        if memory.source_session_id != source.session_id
            || memory.source_item_id != source.item_id
            || memory.content_revision != source.content_revision
            || memory.content_sha256 != source.content_sha256
        {
            return Err(DeskError::Protocol("unexpected recall approval".into()));
        }
        Ok(response)
    }

    pub async fn recall_memory(&self, memory_id: &str) -> Result<RecallMemory, DeskError> {
        #[derive(Deserialize)]
        struct Single {
            memory: RecallMemory,
        }
        let url = self.recall_url("api/recall/memories", &[memory_id])?;
        let response: Single = self.get_url_json(url).await?;
        if response.memory.memory_id != memory_id {
            return Err(DeskError::Protocol("unexpected recall memory".into()));
        }
        Ok(response.memory)
    }

    pub async fn revoke_recall_memory(&self, memory_id: &str) -> Result<RevokedMemory, DeskError> {
        let url = self.recall_url("api/recall/memories", &[memory_id, "revoke"])?;
        let response: RevokedMemory = self.post_url_json(url, &serde_json::json!({})).await?;
        if response.memory.memory_id != memory_id || response.memory.status != MemoryStatus::Revoked
        {
            return Err(DeskError::Protocol("unexpected recall status".into()));
        }
        Ok(response)
    }
}
