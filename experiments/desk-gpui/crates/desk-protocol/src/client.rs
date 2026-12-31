use std::sync::{Arc, RwLock};
use std::time::Duration;

use http::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN};
use reqwest::{Client, ClientBuilder, Method, RequestBuilder};
use serde::{Deserialize, Serialize};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::Request;
use url::Url;

use crate::config::{
    AuthCredential, DeskConfig, SessionGate, SessionInvalidationSubscription, host_header_for_url,
    parse_loopback_http_url,
};
use crate::error::DeskError;
use crate::inbox::{DismissInboxResponse, InboxItem, RuntimeResponse};
use crate::mcp::McpPreviewResponse;
use crate::mcp_marketplace::{
    McpCustomInstallRequest, McpCustomPreviewTestRequest, McpMarketplaceCatalogResponse,
    McpMarketplaceInstallEnvelope, McpMarketplaceInstallRequest, McpMarketplaceInstallsResponse,
    McpMarketplacePreviewRequest, McpMarketplacePreviewResponse, McpMarketplacePreviewTestRequest,
    McpMarketplaceTestInstallResponse, McpMarketplaceToggleRequest, McpOAuthRefreshEnvelope,
    McpOAuthSaveTokenRequest, McpOAuthTokenEnvelope, McpServerTestResult,
};
use crate::orchestration::{
    ConfirmHomeProjectRequestBody, HomeProjectRequestBody, HomeProjectRequestResponse,
};
use crate::provider_accounts::ProviderAccountsListResponse;
use crate::search::{TranscriptSearchQuery, TranscriptSearchResponse};
use crate::sessions::{
    ArchiveSessionRequest, ArchiveSessionResponse, MessageAttachment, ResumableSessionEntry,
    ResumableSessionsResponse, ResumeRecoveryResponse, SendMessageModelSelection,
    StartSessionOutcome, StartSessionRequest, UnarchiveSessionResponse, UpdateSessionRequest,
};
use crate::transcript::{
    DeleteQueuedMessageResponse, EditQueuedMessageResponse, QueuedMessageRecord,
    QueuedMessagesResponse, SendMessageResponse, SendNowQueuedMessageResponse, SessionSnapshot,
    WhenBusy,
};
use crate::types::{
    ArchivedSession, DiffResult, DiffScope, HealthResponse, HostResumeResponse, HostStatusResponse,
    RestoreFilesRequest, RestoreFilesResponse, Session, SessionFileContentResponse,
    SessionFileListResponse, SessionGitStatusResponse, SlashCommand, Snapshot,
    StartSideChatRequest, StartSideChatResponse,
};

#[derive(Serialize)]
struct SendMessageInput<'a> {
    text: &'a str,
    attachments: &'a [MessageAttachment],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageBody<'a> {
    input: SendMessageInput<'a>,
    when_busy: WhenBusy,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_message_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_selection: Option<&'a SendMessageModelSelection>,
    #[serde(flatten)]
    recall: Option<&'a crate::recall::RecallSelection>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RespondBody<'a> {
    request_id: &'a str,
    response: &'a RuntimeResponse,
}

#[derive(Serialize)]
struct DismissInboxBody {
    ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Deserialize)]
struct RoleSessionIdRef {
    id: String,
}

#[derive(Deserialize)]
struct RoleSessionIdEnvelope {
    #[serde(default)]
    session: Option<RoleSessionIdRef>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartFreshRoleBody<'a> {
    session_id: &'a str,
}

fn validate_provider_path_segment(provider_id: &str) -> Result<&str, DeskError> {
    let clean_id = provider_id.trim();
    if clean_id.is_empty()
        || clean_id.contains('\0')
        || clean_id.contains('/')
        || clean_id.contains('\\')
        || clean_id.contains('?')
        || clean_id.contains('#')
        || matches!(clean_id, "." | "..")
    {
        return Err(DeskError::InvalidConfig(format!(
            "provider_id must be a single non-empty path segment: {clean_id}"
        )));
    }
    Ok(clean_id)
}

fn validate_orchestration_project_id(project_id: &str) -> Result<&str, DeskError> {
    let clean_id = project_id.trim();
    if clean_id.is_empty()
        || clean_id.contains('\0')
        || clean_id.contains('/')
        || clean_id.contains('\\')
        || matches!(clean_id, "." | "..")
    {
        return Err(DeskError::InvalidConfig(
            "project_id must be a valid non-empty identifier".to_string(),
        ));
    }
    Ok(clean_id)
}

fn validate_home_binding_id(binding_id: &str) -> Result<&str, DeskError> {
    let clean_id = binding_id.trim();
    if clean_id.is_empty()
        || clean_id.contains('\0')
        || clean_id.contains('/')
        || clean_id.contains('\\')
        || clean_id.contains("..")
        || clean_id.chars().any(char::is_whitespace)
    {
        return Err(DeskError::InvalidConfig(
            "binding_id must be a valid single path segment".to_string(),
        ));
    }
    Ok(clean_id)
}

/// Global Dark Factory pipeline controls returned under `settings.factory`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub lessons_auto_inject: bool,
    #[serde(default)]
    pub kill_switch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_switch_revision: Option<u64>,
}

#[derive(Deserialize)]
struct SettingsFactoryEnvelope {
    #[serde(default)]
    factory: Option<FactorySettings>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FactorySettingsPatchFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lessons_auto_inject: Option<bool>,
}

#[derive(Serialize)]
struct FactorySettingsPatchBody {
    factory: FactorySettingsPatchFields,
}

fn build_factory_settings_patch(
    enabled: Option<bool>,
    lessons_auto_inject: Option<bool>,
) -> FactorySettingsPatchBody {
    FactorySettingsPatchBody {
        factory: FactorySettingsPatchFields {
            enabled,
            lessons_auto_inject,
        },
    }
}

fn default_proposal_mode() -> String {
    "draft_only".to_string()
}

fn default_max_allowed_stage() -> String {
    "proposed".to_string()
}

fn default_g7_blocked() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub capture_review_lessons: bool,
    #[serde(default = "default_proposal_mode")]
    pub proposal_mode: String,
}

impl Default for SelfImprovementSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            capture_review_lessons: false,
            proposal_mode: default_proposal_mode(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsSelfImprovementEnvelope {
    #[serde(default)]
    self_improvement: Option<SelfImprovementSettings>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfImprovementSettingsPatchFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_review_lessons: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfImprovementSettingsPatchBody {
    self_improvement: SelfImprovementSettingsPatchFields,
}

fn build_self_improvement_settings_patch(
    enabled: Option<bool>,
    capture_review_lessons: Option<bool>,
) -> SelfImprovementSettingsPatchBody {
    SelfImprovementSettingsPatchBody {
        self_improvement: SelfImprovementSettingsPatchFields {
            enabled,
            capture_review_lessons,
        },
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementProposal {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub device_class: String,
    #[serde(default)]
    pub status: String,
    #[serde(default = "default_max_allowed_stage")]
    pub max_allowed_stage: String,
    #[serde(default)]
    pub cue: String,
    #[serde(default)]
    pub lesson: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub remove_when: String,
    #[serde(default)]
    pub model_observed: Option<String>,
    #[serde(default)]
    pub review_status: String,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub suggested_command: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementLesson {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_seen_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementProjectState {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub settings: SelfImprovementSettings,
    #[serde(default = "default_g7_blocked")]
    pub g7_promotion_blocked: bool,
    #[serde(default = "default_max_allowed_stage")]
    pub max_allowed_stage: String,
    #[serde(default)]
    pub proposals: Vec<SelfImprovementProposal>,
    #[serde(default)]
    pub lessons: Vec<SelfImprovementLesson>,
}

impl Default for SelfImprovementProjectState {
    fn default() -> Self {
        Self {
            project_id: String::new(),
            settings: SelfImprovementSettings::default(),
            g7_promotion_blocked: true,
            max_allowed_stage: default_max_allowed_stage(),
            proposals: Vec::new(),
            lessons: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTranscriptExport {
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub markdown: String,
    #[serde(default)]
    pub json_file_name: Option<String>,
    #[serde(default)]
    pub json: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementProposalExport {
    #[serde(default)]
    pub proposal_id: String,
    #[serde(default)]
    pub target_path: String,
    #[serde(default)]
    pub markdown: String,
    #[serde(default)]
    pub suggested_human_command: Option<String>,
    #[serde(default = "default_g7_blocked")]
    pub g7_promotion_blocked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFlowStep {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub owner_kind: String,
    #[serde(rename = "ownerName", alias = "owner", default)]
    pub owner_name: String,
    #[serde(default)]
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFlowResponse {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub editable: bool,
    #[serde(default)]
    pub steps: Vec<SessionFlowStep>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionArtifactRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub size_bytes: i64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub is_executable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactHtmlPreviewResponse {
    pub artifact_id: String,
    pub session_id: String,
    pub item_id: String,
    pub title: String,
    pub raw_source: String,
    pub html_preview: crate::bot_pages::HtmlResultPreview,
}

fn is_lower_hex_64(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_turn_result_id(raw: &str) -> bool {
    raw.strip_prefix("tres-").is_some_and(is_lower_hex_64)
}

fn is_strict_preview_param(raw: &str) -> bool {
    !raw.is_empty() && raw.trim() == raw && !raw.contains('\0')
}

pub fn is_valid_artifact_id(raw: &str) -> bool {
    is_strict_preview_param(raw)
        && raw != "."
        && !raw.contains("..")
        && !raw.contains('/')
        && !raw.contains('\\')
        && !raw.contains('?')
        && !raw.contains('#')
        && !raw.chars().any(char::is_control)
}

fn normalize_artifact_mime_type(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub fn is_attributed_html_turn_artifact(
    artifact: &SessionArtifactRecord,
    session_id: &str,
    expected_thread_id: Option<&str>,
) -> bool {
    if !is_strict_preview_param(session_id) || !is_turn_result_id(&artifact.id) {
        return false;
    }
    if artifact.kind != "file" || artifact.is_executable {
        return false;
    }
    if artifact.session_id.as_deref() != Some(session_id) {
        return false;
    }
    let Some(thread_id) = artifact.thread_id.as_deref() else {
        return false;
    };
    if !is_strict_preview_param(thread_id) {
        return false;
    }
    if let Some(expected) = expected_thread_id
        && thread_id != expected
    {
        return false;
    }
    let Some(item_id) = artifact.item_id.as_deref() else {
        return false;
    };
    if !is_strict_preview_param(item_id) {
        return false;
    }
    if normalize_artifact_mime_type(&artifact.media_type) != "text/html" {
        return false;
    }
    artifact.sha256.as_deref().is_some_and(is_lower_hex_64)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGithubIssueRef {
    #[serde(default)]
    pub number: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGithubResponse {
    #[serde(default)]
    pub connection: Option<crate::ops_studios::GithubConnectionStatus>,
    #[serde(default)]
    pub issue: Option<SessionGithubIssueRef>,
    #[serde(default)]
    pub pr: Option<crate::ops_studios::GithubPrRecord>,
}

impl SessionGithubResponse {
    pub fn linked_count(&self) -> usize {
        usize::from(self.issue.is_some()) + usize::from(self.pr.is_some())
    }
}

#[derive(Deserialize)]
struct SelfImprovementProposalEnvelope {
    proposal: SelfImprovementProposal,
}

#[derive(Deserialize)]
struct SelfImprovementDeleteLessonEnvelope {
    #[serde(default)]
    forgotten: bool,
}

fn validate_safe_path_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(DeskError::InvalidConfig(format!("invalid {label}")));
    }
    Ok(trimmed)
}

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
pub const WS_CONNECTION_ID_HEADER: &str = "X-AF-Connection-Id";

fn normalize_ws_connection_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    http::HeaderValue::from_str(trimmed).ok()?;
    Some(trimmed.to_string())
}

#[derive(Clone, Default)]
struct WsConnectionIdSlot(Arc<RwLock<Option<(u64, String)>>>);

impl std::fmt::Debug for WsConnectionIdSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            f.write_str("WsConnectionIdSlot(<redacted>)")
        } else {
            f.write_str("WsConnectionIdSlot(none)")
        }
    }
}

impl WsConnectionIdSlot {
    fn set(&self, raw: Option<&str>, gate: &SessionGate) -> bool {
        let normalized = normalize_ws_connection_id(raw);
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() {
            *guard = None;
            return false;
        }
        let is_set = normalized.is_some();
        *guard = normalized.map(|id| (gate.connection_cycle(), id));
        is_set
    }

    fn clear(&self) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    fn clear_for_cycle(&self, gate: &SessionGate, expected_cycle: u64) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        let current_cycle = gate.connection_cycle();
        if gate.is_revoked()
            || guard.as_ref().is_some_and(|(stored_cycle, _)| {
                *stored_cycle == expected_cycle || *stored_cycle != current_cycle
            })
        {
            *guard = None;
        }
    }

    fn get(&self, gate: &SessionGate) -> Option<String> {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() {
            return None;
        }
        let current_cycle = gate.connection_cycle();
        guard
            .as_ref()
            .and_then(|(stored_cycle, id)| (*stored_cycle == current_cycle).then(|| id.clone()))
    }
}

const MAX_SNAPSHOT_ETAG_CACHE_ENTRIES: usize = 8;

fn normalize_snapshot_etag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let quoted = trimmed.strip_prefix("W/").unwrap_or(trimmed);
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('"') {
        return None;
    }
    http::HeaderValue::from_str(trimmed).ok()?;
    Some(trimmed.to_string())
}

fn response_has_no_store(headers: &http::HeaderMap) -> bool {
    headers
        .get_all(http::header::CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .any(|tok| tok.trim().eq_ignore_ascii_case("no-store"))
}

fn extract_snapshot_etag(headers: &http::HeaderMap) -> Option<String> {
    headers
        .get(http::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .and_then(normalize_snapshot_etag)
}

#[derive(Clone, PartialEq, Eq)]
struct SnapshotCacheKey {
    url: String,
    credential: AuthCredential,
    connection_cycle: u64,
}

#[derive(Clone)]
struct CachedSnapshotEntry {
    key: SnapshotCacheKey,
    etag: String,
    snapshot: Snapshot,
}

#[derive(Default)]
struct SnapshotEtagCacheInner {
    generation: u64,
    entries: Vec<CachedSnapshotEntry>,
}

#[derive(Clone, Default)]
struct SnapshotEtagCache(Arc<RwLock<SnapshotEtagCacheInner>>);

impl std::fmt::Debug for SnapshotEtagCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("SnapshotEtagCache")
            .field("generation", &guard.generation)
            .field("entries", &guard.entries.len())
            .finish()
    }
}

impl SnapshotEtagCache {
    fn clear(&self) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        guard.generation = guard.generation.wrapping_add(1);
        guard.entries.clear();
    }

    fn clear_for_cycle(&self, gate: &SessionGate, expected_cycle: u64) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() || gate.connection_cycle() == expected_cycle {
            guard.generation = guard.generation.wrapping_add(1);
            guard.entries.clear();
        } else {
            guard
                .entries
                .retain(|entry| entry.key.connection_cycle != expected_cycle);
        }
    }

    fn lookup(&self, key: &SnapshotCacheKey, gate: &SessionGate) -> (u64, Option<String>) {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() || gate.connection_cycle() != key.connection_cycle {
            return (guard.generation, None);
        }
        let etag = guard
            .entries
            .iter()
            .find(|entry| entry.key == *key)
            .map(|entry| entry.etag.clone());
        (guard.generation, etag)
    }

    fn remove_key(&self, key: &SnapshotCacheKey, expected_gen: u64, gate: &SessionGate) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() {
            guard.generation = guard.generation.wrapping_add(1);
            guard.entries.clear();
            return;
        }
        if guard.generation != expected_gen || gate.connection_cycle() != key.connection_cycle {
            return;
        }
        guard.entries.retain(|entry| entry.key != *key);
    }

    fn store(
        &self,
        key: SnapshotCacheKey,
        etag: String,
        snapshot: Snapshot,
        expected_gen: u64,
        gate: &SessionGate,
    ) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() {
            guard.generation = guard.generation.wrapping_add(1);
            guard.entries.clear();
            return;
        }
        if guard.generation != expected_gen || gate.connection_cycle() != key.connection_cycle {
            return;
        }
        guard
            .entries
            .retain(|entry| entry.key != key && entry.key.connection_cycle == key.connection_cycle);
        if guard.entries.len() >= MAX_SNAPSHOT_ETAG_CACHE_ENTRIES {
            guard.entries.remove(0);
        }
        guard.entries.push(CachedSnapshotEntry {
            key,
            etag,
            snapshot,
        });
    }

    fn take_on_not_modified(
        &self,
        key: &SnapshotCacheKey,
        sent_etag: &str,
        updated_etag: Option<String>,
        no_store: bool,
        expected_gen: u64,
        gate: &SessionGate,
    ) -> Option<Snapshot> {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        if gate.is_revoked() {
            guard.generation = guard.generation.wrapping_add(1);
            guard.entries.clear();
            return None;
        }
        if guard.generation != expected_gen || gate.connection_cycle() != key.connection_cycle {
            return None;
        }
        let pos = guard.entries.iter().position(|entry| entry.key == *key)?;
        if guard.entries[pos].etag != sent_etag {
            return Some(guard.entries[pos].snapshot.clone());
        }
        let mut entry = guard.entries.remove(pos);
        if no_store {
            return Some(entry.snapshot);
        }
        if let Some(etag) = updated_etag {
            entry.etag = etag;
        }
        let snapshot = entry.snapshot.clone();
        guard.entries.push(entry);
        Some(snapshot)
    }
}

/// Authenticated loopback HTTP and WebSocket client for AgentFlow Desk.
#[derive(Debug, Clone)]
pub struct DeskClient {
    config: DeskConfig,
    http: Client,
    gate: SessionGate,
    ws_connection_id: WsConnectionIdSlot,
    snapshot_etag_cache: SnapshotEtagCache,
    _invalidation_sub: Option<Arc<SessionInvalidationSubscription>>,
}

fn is_auth_loss_forbidden_message(message: &str) -> bool {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(message) {
        let code = value
            .get("code")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                value
                    .get("error")
                    .and_then(|e| e.get("code"))
                    .and_then(serde_json::Value::as_str)
            })
            .map(str::trim);
        if matches!(
            code,
            Some("readonly_forbidden" | "forbidden_origin" | "token_revoked")
        ) {
            return true;
        }
    }
    false
}

impl DeskClient {
    /// Creates a new client bound to a validated loopback [`DeskConfig`].
    pub fn new(config: DeskConfig) -> Result<Self, DeskError> {
        Self::new_with_gate(config, SessionGate::open())
    }

    /// Creates a new client paired with an explicit [`SessionGate`] kill-switch.
    pub fn new_with_gate(config: DeskConfig, gate: SessionGate) -> Result<Self, DeskError> {
        let http = build_loopback_http_client(config.is_remote_attach())?;
        let snapshot_etag_cache = SnapshotEtagCache::default();
        let weak_cache = Arc::downgrade(&snapshot_etag_cache.0);
        let invalidation_sub = gate
            .on_invalidate(move || {
                if let Some(inner) = weak_cache.upgrade() {
                    SnapshotEtagCache(inner).clear();
                }
            })
            .map(Arc::new);
        Ok(Self {
            config,
            http,
            gate,
            ws_connection_id: WsConnectionIdSlot::default(),
            snapshot_etag_cache,
            _invalidation_sub: invalidation_sub,
        })
    }

    pub fn set_ws_connection_id(&self, connection_id: Option<&str>) -> bool {
        if self.gate.is_revoked() {
            self.clear_ws_connection_id();
            return false;
        }
        let is_set = self.ws_connection_id.set(connection_id, &self.gate);
        if self.gate.is_revoked() {
            self.snapshot_etag_cache.clear();
            return false;
        }
        is_set
    }

    pub fn clear_ws_connection_id(&self) {
        self.ws_connection_id.clear();
        self.snapshot_etag_cache.clear();
    }

    fn clear_ws_connection_id_for_cycle(&self, expected_cycle: u64) {
        self.ws_connection_id
            .clear_for_cycle(&self.gate, expected_cycle);
        self.snapshot_etag_cache
            .clear_for_cycle(&self.gate, expected_cycle);
    }

    pub fn clear_snapshot_cache(&self) {
        self.snapshot_etag_cache.clear();
    }

    pub fn ws_connection_id(&self) -> Option<String> {
        self.ws_connection_id.get(&self.gate)
    }

    fn clear_ws_connection_id_on_auth_loss<T>(
        &self,
        result: Result<T, DeskError>,
        clear_on_any_forbidden: bool,
    ) -> Result<T, DeskError> {
        match &result {
            Err(DeskError::SessionRevoked | DeskError::HttpStatus { status: 401, .. }) => {
                self.clear_ws_connection_id();
            }
            Err(DeskError::HttpStatus {
                status: 403,
                message,
            }) if clear_on_any_forbidden || is_auth_loss_forbidden_message(message) => {
                self.clear_ws_connection_id();
            }
            _ => {}
        }
        result
    }

    pub fn is_session_revoked(&self) -> bool {
        self.gate.is_revoked()
    }

    /// Probes `GET /api/health` on a loopback URL without reading or sending credentials.
    pub async fn probe_health(base_url: &str) -> Result<HealthResponse, DeskError> {
        let base = parse_loopback_http_url(base_url)?;
        let url = base
            .join("api/health")
            .map_err(|err| DeskError::InvalidConfig(format!("invalid health path: {err}")))?;
        let host = host_header_for_url(&base)?;
        let http = build_loopback_http_client_with_timeout(
            false,
            HEALTH_PROBE_TIMEOUT,
            HEALTH_PROBE_TIMEOUT,
        )?;
        get_unauthenticated_json(&http, url, &host).await
    }

    /// Returns the validated configuration.
    pub fn config(&self) -> &DeskConfig {
        &self.config
    }

    /// Returns the [`SessionGate`] controlling this client.
    pub fn gate(&self) -> &SessionGate {
        &self.gate
    }

    pub(crate) fn authorized_request(
        &self,
        method: Method,
        url: Url,
    ) -> Result<RequestBuilder, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let host = self.config.host_header_value()?;
        let builder = self.http.request(method, url).header(HOST, host);
        let builder = match self.config.credential() {
            AuthCredential::InstallToken(_) => {
                builder.header(AUTHORIZATION, self.config.bearer_header_value())
            }
            AuthCredential::AttachSessionCookie {
                cookie_header,
                origin,
            } => builder.header(COOKIE, cookie_header).header(ORIGIN, origin),
        };
        let builder = match self.ws_connection_id() {
            Some(connection_id) => builder.header(WS_CONNECTION_ID_HEADER, connection_id),
            None => builder,
        };
        Ok(builder)
    }

    pub(crate) fn authorized_stream_request(
        &self,
        method: Method,
        url: Url,
    ) -> Result<RequestBuilder, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let stream_http = loopback_http_builder(false)
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .build()
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let host = self.config.host_header_value()?;
        let builder = stream_http
            .request(method, url)
            .header(HOST, host)
            .header(http::header::ACCEPT, "text/event-stream");
        let builder = match self.config.credential() {
            AuthCredential::InstallToken(_) => {
                builder.header(AUTHORIZATION, self.config.bearer_header_value())
            }
            AuthCredential::AttachSessionCookie {
                cookie_header,
                origin,
            } => builder.header(COOKIE, cookie_header).header(ORIGIN, origin),
        };
        let builder = match self.ws_connection_id() {
            Some(connection_id) => builder.header(WS_CONNECTION_ID_HEADER, connection_id),
            None => builder,
        };
        Ok(builder)
    }

    /// Calls `GET /api/health` on the configured server without sending credentials.
    pub async fn health(&self) -> Result<HealthResponse, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let url = self.config.http_url("api/health")?;
        let host = self.config.host_header_value()?;
        get_unauthenticated_json(&build_loopback_http_client(false)?, url, &host).await
    }

    /// Calls `GET /api/host/status`.
    pub async fn get_host_status(&self) -> Result<HostStatusResponse, DeskError> {
        self.get_json("api/host/status").await
    }

    pub async fn get_bot_skill_health_summary(
        &self,
        days: u32,
    ) -> Result<crate::BotSkillHealthSummaryDto, DeskError> {
        let clamped = days.clamp(1, 90);
        self.get_json(&format!("api/bots/health-summary?days={clamped}"))
            .await
    }

    pub async fn get_oncall_repro_runs(
        &self,
        limit: usize,
    ) -> Result<crate::OncallReproRunsResponseDto, DeskError> {
        let clamped = limit.clamp(1, 100);
        self.get_json(&format!("api/oncall/repro-runs?limit={clamped}"))
            .await
    }

    pub async fn create_oncall_repro_plan(
        &self,
        req: &crate::CreateOncallReproPlanRequest,
    ) -> Result<crate::OncallReproPlanDto, DeskError> {
        let url = self.config.http_url("api/oncall/repro-plan")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: crate::OncallReproPlanEnvelope = decode_json_response(response).await?;
        Ok(envelope.plan)
    }

    pub async fn decide_oncall_repro_run(
        &self,
        plan_id: &str,
        decision: &str,
        reason: Option<&str>,
    ) -> Result<crate::OncallReproPlanDto, DeskError> {
        if plan_id.is_empty()
            || plan_id.len() > 64
            || !plan_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(DeskError::InvalidConfig(
                "invalid on-call repro plan identifier".to_string(),
            ));
        }
        let url = self
            .config
            .http_url(&format!("api/oncall/repro-runs/{plan_id}/decision"))?;
        let mut payload = serde_json::json!({ "decision": decision });
        if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
            payload["reason"] = serde_json::json!(r);
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&payload)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: crate::OncallReproPlanEnvelope = decode_json_response(response).await?;
        Ok(envelope.plan)
    }

    pub async fn get_hill_climb_runs(
        &self,
        limit: usize,
    ) -> Result<crate::HillClimbRunsResponseDto, DeskError> {
        let clamped = limit.clamp(1, 50);
        self.get_json(&format!("api/bots/hill-climb-runs?limit={clamped}"))
            .await
    }

    pub async fn start_hill_climb_run(
        &self,
        req: &crate::StartHillClimbRequest,
    ) -> Result<crate::StartHillClimbResponse, DeskError> {
        let url = self.config.http_url("api/bots/hill-climb-runs")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/host/resume` to transition a `boot-hold` host back to `normal`.
    pub async fn resume_host(&self) -> Result<HostResumeResponse, DeskError> {
        let url = self.config.http_url("api/host/resume")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/settings` and extracts `.factory`, defaulting cleanly when omitted.
    pub async fn get_factory_settings(&self) -> Result<FactorySettings, DeskError> {
        let envelope: SettingsFactoryEnvelope = self.get_json("api/settings").await?;
        Ok(envelope.factory.unwrap_or_default())
    }

    /// Calls `PATCH /api/settings` with `{ "factory": { ... } }` and returns the updated `.factory`.
    pub async fn patch_factory_settings(
        &self,
        enabled: Option<bool>,
        lessons_auto_inject: Option<bool>,
    ) -> Result<FactorySettings, DeskError> {
        let url = self.config.http_url("api/settings")?;
        let body = build_factory_settings_patch(enabled, lessons_auto_inject);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SettingsFactoryEnvelope = decode_json_response(response).await?;
        Ok(envelope.factory.unwrap_or_default())
    }

    pub async fn update_self_improvement_settings(
        &self,
        enabled: Option<bool>,
        capture_review_lessons: Option<bool>,
    ) -> Result<SelfImprovementSettings, DeskError> {
        let url = self.config.http_url("api/settings")?;
        let body = build_self_improvement_settings_patch(enabled, capture_review_lessons);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SettingsSelfImprovementEnvelope = decode_json_response(response).await?;
        Ok(envelope.self_improvement.unwrap_or_default())
    }

    pub async fn get_self_improvement_state(
        &self,
        project_id: &str,
    ) -> Result<SelfImprovementProjectState, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement");
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn refresh_self_improvement(
        &self,
        project_id: &str,
    ) -> Result<SelfImprovementProjectState, DeskError> {
        self.refresh_self_improvement_with_mode(project_id, "auto")
            .await
    }

    pub async fn refresh_self_improvement_with_mode(
        &self,
        project_id: &str,
        mode: &str,
    ) -> Result<SelfImprovementProjectState, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("refresh");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({ "mode": mode }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn dismiss_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Result<SelfImprovementProposal, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let prop_id = validate_safe_path_segment(proposal_id, "proposal_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("proposals")
            .push(prop_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::json!({ "status": "dismissed" }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SelfImprovementProposalEnvelope = decode_json_response(response).await?;
        Ok(envelope.proposal)
    }

    pub async fn export_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Result<SelfImprovementProposalExport, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let prop_id = validate_safe_path_segment(proposal_id, "proposal_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("proposals")
            .push(prop_id)
            .push("export");
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn add_self_improvement_lesson(
        &self,
        project_id: &str,
        text: &str,
        source_ref: Option<&str>,
    ) -> Result<serde_json::Value, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("lessons");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({ "text": text, "sourceRef": source_ref }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn delete_self_improvement_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let lid = validate_safe_path_segment(lesson_id, "lesson_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("lessons")
            .push(lid);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SelfImprovementDeleteLessonEnvelope = decode_json_response(response).await?;
        Ok(envelope.forgotten)
    }

    /// Calls `PATCH /api/providers/:id` with `{ "enabled": enabled }`.
    pub async fn set_provider_enabled(
        &self,
        provider_id: &str,
        enabled: bool,
    ) -> Result<serde_json::Value, DeskError> {
        let clean_id = validate_provider_path_segment(provider_id)?;
        let mut url = self.config.http_url("api/providers")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::json!({ "enabled": enabled }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/providers/:id/refresh-models` with an empty JSON body.
    pub async fn refresh_provider_models(
        &self,
        provider_id: &str,
    ) -> Result<serde_json::Value, DeskError> {
        let clean_id = provider_id.trim();
        if clean_id.is_empty()
            || clean_id == "."
            || clean_id == ".."
            || clean_id.contains('/')
            || clean_id.contains('\\')
        {
            return Err(DeskError::InvalidConfig(
                "provider_id must be a single non-empty path segment".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/providers")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("refresh-models");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/snapshot` with the active credential.
    pub async fn get_snapshot(&self) -> Result<Snapshot, DeskError> {
        let url = self.config.http_url("api/snapshot")?;
        let mut retried = false;
        loop {
            if self.gate.is_revoked() {
                self.clear_ws_connection_id();
                return Err(DeskError::SessionRevoked);
            }
            let cache_key = SnapshotCacheKey {
                url: url.as_str().to_string(),
                credential: self.config.credential().clone(),
                connection_cycle: self.gate.connection_cycle(),
            };
            let (start_gen, cached_etag) = self.snapshot_etag_cache.lookup(&cache_key, &self.gate);
            let mut request = match self.authorized_request(Method::GET, url.clone()) {
                Ok(req) => req,
                Err(err) => {
                    if matches!(err, DeskError::SessionRevoked) || self.gate.is_revoked() {
                        self.clear_ws_connection_id();
                    }
                    return Err(err);
                }
            };
            if let Some(etag) = cached_etag.as_deref() {
                request = request.header(http::header::IF_NONE_MATCH, etag);
            }
            let response = request
                .send()
                .await
                .map_err(|err| DeskError::Transport(err.to_string()))?;
            let status = response.status();
            let is_auth_loss_status = status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN;
            if is_auth_loss_status {
                self.clear_ws_connection_id_for_cycle(cache_key.connection_cycle);
            }
            if status == reqwest::StatusCode::NOT_MODIFIED {
                let updated_etag = extract_snapshot_etag(response.headers());
                let no_store = response_has_no_store(response.headers());
                if self.gate.is_revoked() {
                    self.clear_ws_connection_id();
                    return Err(DeskError::SessionRevoked);
                }
                let Some(sent_etag) = cached_etag.as_deref() else {
                    return Err(DeskError::Protocol(
                        "unexpected 304 Not Modified without cached snapshot".to_string(),
                    ));
                };
                if let Some(snapshot) = self.snapshot_etag_cache.take_on_not_modified(
                    &cache_key,
                    sent_etag,
                    updated_etag,
                    no_store,
                    start_gen,
                    &self.gate,
                ) {
                    return Ok(snapshot);
                }
                if self.gate.is_revoked() {
                    self.clear_ws_connection_id();
                    return Err(DeskError::SessionRevoked);
                }
                if retried {
                    return Err(DeskError::Protocol(
                        "snapshot cache invalidated during 304 revalidation".to_string(),
                    ));
                }
                retried = true;
                continue;
            }
            let etag = extract_snapshot_etag(response.headers());
            let no_store = response_has_no_store(response.headers());
            let bytes = match response_bytes(response).await {
                Ok(bytes) => bytes,
                Err(err) => {
                    if matches!(err, DeskError::SessionRevoked) || self.gate.is_revoked() {
                        self.clear_ws_connection_id();
                    } else if !is_auth_loss_status
                        && matches!(
                            err,
                            DeskError::HttpStatus {
                                status: 401 | 403,
                                ..
                            }
                        )
                    {
                        self.clear_ws_connection_id_for_cycle(cache_key.connection_cycle);
                    }
                    return Err(err);
                }
            };
            if self.gate.is_revoked() {
                self.clear_ws_connection_id();
                return Err(DeskError::SessionRevoked);
            }
            let snapshot: Snapshot = serde_json::from_slice(bytes.as_ref())?;
            if self.gate.is_revoked() {
                self.clear_ws_connection_id();
                return Err(DeskError::SessionRevoked);
            }
            if !no_store && let Some(etag) = etag {
                self.snapshot_etag_cache.store(
                    cache_key,
                    etag,
                    snapshot.clone(),
                    start_gen,
                    &self.gate,
                );
            } else {
                self.snapshot_etag_cache
                    .remove_key(&cache_key, start_gen, &self.gate);
            }
            return Ok(snapshot);
        }
    }

    /// Calls `POST /api/sessions/:id/diff` in read-only mode for the given scope.
    pub async fn post_session_diff(
        &self,
        session_id: &str,
        scope: &DiffScope,
    ) -> Result<DiffResult, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("diff");

        let response = self
            .authorized_request(Method::POST, url)?
            .json(scope)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    pub async fn post_session_restore(
        &self,
        session_id: &str,
        req: &RestoreFilesRequest,
    ) -> Result<RestoreFilesResponse, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        if !req.is_valid() {
            return Err(DeskError::InvalidConfig(
                "restore request must specify exactly one of turn_id or index".to_string(),
            ));
        }
        let url = self.session_url(session_id, "restore")?;
        self.post_url_json(url, req).await
    }

    pub async fn list_session_files(
        &self,
        session_id: &str,
    ) -> Result<SessionFileListResponse, DeskError> {
        let url = self.session_url(session_id, "files")?;
        self.get_url_json(url).await
    }

    pub async fn read_session_file(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<SessionFileContentResponse, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        if path.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "path must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("files")
            .push("content");
        url.query_pairs_mut().append_pair("path", path);
        self.get_url_json(url).await
    }

    pub async fn get_session_git_status(
        &self,
        session_id: &str,
    ) -> Result<SessionGitStatusResponse, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("git")
            .push("status");
        self.get_url_json(url).await
    }

    /// Calls `GET /api/sessions/:id/snapshot` with optional `?turns=N`.
    pub async fn get_session_snapshot(
        &self,
        session_id: &str,
        turns: Option<u32>,
    ) -> Result<SessionSnapshot, DeskError> {
        let mut url = self.session_url(session_id, "snapshot")?;
        if let Some(count) = turns {
            url.query_pairs_mut()
                .append_pair("turns", &count.to_string());
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let res = decode_json_response(response).await;
        self.clear_ws_connection_id_on_auth_loss(res, false)
    }

    /// Calls `GET /api/sessions/:id/export` to export the full thread as Markdown and JSON.
    pub async fn export_session(
        &self,
        session_id: &str,
    ) -> Result<SessionTranscriptExport, DeskError> {
        let url = self.session_url(session_id, "export")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    pub async fn get_session_flow(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionFlowResponse>, DeskError> {
        let url = self.session_url(session_id, "flow")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        match decode_json_response::<serde_json::Value>(response).await {
            Ok(value) => parse_session_flow_value(value).map(Some),
            Err(DeskError::HttpStatus { status: 404, .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub async fn list_session_artifacts(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionArtifactRecord>, DeskError> {
        let clean_id = session_id.trim();
        if clean_id.is_empty() {
            return Ok(Vec::new());
        }
        let mut url = self.config().http_url("api/artifacts")?;
        url.query_pairs_mut()
            .append_pair("sessionId", clean_id)
            .append_pair("origin", "turn");
        let response = self
            .authorized_request(Method::GET, url)?
            .header("Cache-Control", "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    pub async fn get_artifact_html_preview(
        &self,
        artifact_id: &str,
        session_id: &str,
        item_id: &str,
    ) -> Result<ArtifactHtmlPreviewResponse, DeskError> {
        if !is_turn_result_id(artifact_id)
            || !is_strict_preview_param(session_id)
            || !is_strict_preview_param(item_id)
        {
            return Err(DeskError::InvalidConfig(
                "invalid html preview target".to_owned(),
            ));
        }
        let mut url = self
            .config()
            .http_url(&format!("api/artifacts/{artifact_id}"))?;
        url.query_pairs_mut()
            .append_pair("view", "html-preview")
            .append_pair("sessionId", session_id)
            .append_pair("itemId", item_id);
        let response = self
            .authorized_request(Method::GET, url)?
            .header("Cache-Control", "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let parsed: ArtifactHtmlPreviewResponse = decode_json_response(response).await?;
        if parsed.artifact_id != artifact_id
            || parsed.session_id != session_id
            || parsed.item_id != item_id
            || parsed.html_preview.schema != crate::bot_pages::HTML_PREVIEW_SCHEMA
            || parsed.raw_source.contains('\0')
        {
            return Err(DeskError::Protocol(
                "html_preview_identity_mismatch".to_owned(),
            ));
        }
        Ok(parsed)
    }

    fn build_artifact_url(
        &self,
        artifact_id: &str,
        meta: bool,
    ) -> Result<Url, crate::file_viewer::FileViewerClientError> {
        if !is_valid_artifact_id(artifact_id) {
            return Err(crate::file_viewer::FileViewerClientError::InvalidPath {
                message: "invalid artifact id".to_owned(),
            });
        }
        let mut url = self.config().base_url().clone();
        {
            let mut segs = url.path_segments_mut().map_err(|_| {
                crate::file_viewer::FileViewerClientError::InvalidPath {
                    message: "base url cannot accept path segments".to_owned(),
                }
            })?;
            segs.pop_if_empty();
            segs.push("api");
            segs.push("artifacts");
            segs.push(artifact_id);
            if meta {
                segs.push("meta");
            }
        }
        url.set_query(None);
        Ok(url)
    }

    pub async fn get_artifact_meta(
        &self,
        artifact_id: &str,
    ) -> Result<SessionArtifactRecord, crate::file_viewer::FileViewerClientError> {
        let url = self.build_artifact_url(artifact_id, true)?;
        let resp = self
            .authorized_request(Method::GET, url)?
            .header("Cache-Control", "no-store")
            .send()
            .await
            .map_err(|err| crate::file_viewer::FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(crate::file_viewer::FileViewerClientError::RedirectBlocked);
        }
        if !status.is_success() {
            return Err(crate::file_viewer::map_error_status(self, status, resp).await);
        }
        let body = crate::file_viewer::read_capped_bytes(
            resp,
            crate::file_viewer::MAX_TEXT_PREVIEW_BYTES,
        )
        .await?;
        let parsed: SessionArtifactRecord = serde_json::from_slice(&body).map_err(|err| {
            crate::file_viewer::FileViewerClientError::Protocol {
                message: err.to_string(),
            }
        })?;
        if parsed.id != artifact_id {
            return Err(crate::file_viewer::FileViewerClientError::Protocol {
                message: "artifact_identity_mismatch".to_owned(),
            });
        }
        Ok(parsed)
    }

    pub async fn get_artifact_bytes(
        &self,
        artifact_id: &str,
        max_bytes: u64,
    ) -> Result<(Option<String>, Vec<u8>), crate::file_viewer::FileViewerClientError> {
        let url = self.build_artifact_url(artifact_id, false)?;
        let resp = self
            .authorized_request(Method::GET, url)?
            .header("Cache-Control", "no-store")
            .send()
            .await
            .map_err(|err| crate::file_viewer::FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(crate::file_viewer::FileViewerClientError::RedirectBlocked);
        }
        if !status.is_success() {
            return Err(crate::file_viewer::map_error_status(self, status, resp).await);
        }
        let content_type = crate::file_viewer::header_str(&resp, http::header::CONTENT_TYPE);
        let bytes = crate::file_viewer::read_capped_bytes(resp, max_bytes).await?;
        Ok((content_type, bytes))
    }

    pub async fn get_session_github(
        &self,
        session_id: &str,
    ) -> Result<SessionGithubResponse, DeskError> {
        let url = self.session_url(session_id, "github")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/sessions/:id/work-items` to fetch the persistent work-item ledger.
    pub async fn get_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
        let url = self.session_url(session_id, "work-items")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let value: serde_json::Value = decode_json_response(response).await?;
        parse_work_items_response(value)
    }

    pub async fn create_session_work_item(
        &self,
        session_id: &str,
        title: &str,
        verbatim_constraint: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
        let url = self.session_url(session_id, "work-items")?;
        let mut body = serde_json::Map::new();
        body.insert("title".to_string(), serde_json::json!(title));
        if let Some(constraint) = verbatim_constraint.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert(
                "verbatimConstraint".to_string(),
                serde_json::json!(constraint),
            );
        }
        if let Some(key) = idempotency_key.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("idempotencyKey".to_string(), serde_json::json!(key));
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::Value::Object(body))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let value: serde_json::Value = decode_json_response(response).await?;
        parse_work_items_response(value)
    }

    pub async fn get_session_work_item_history(
        &self,
        session_id: &str,
    ) -> Result<crate::transcript::SessionWorkItemHistoryResponse, DeskError> {
        let mut url = self.session_url(session_id, "work-items")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base URL cannot be a base".to_string()))?
            .push("history");
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let value: serde_json::Value = decode_json_response(response).await?;
        parse_work_item_history_response(value)
    }

    /// Calls `PATCH /api/sessions/:id/work-items/:item_id` to transition status and optional completion evidence.
    pub async fn transition_session_work_item(
        &self,
        session_id: &str,
        item_id: &str,
        status: &str,
        evidence_ref: Option<&str>,
        expected_revision: i64,
    ) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
        let mut url = self.session_url(session_id, "work-items")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base URL cannot be a base".to_string()))?
            .push(item_id);
        let mut body = serde_json::Map::new();
        body.insert("status".to_string(), serde_json::json!(status));
        body.insert(
            "expectedRevision".to_string(),
            serde_json::json!(expected_revision),
        );
        if let Some(evidence) = evidence_ref {
            body.insert("evidenceRef".to_string(), serde_json::json!(evidence));
        }
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::Value::Object(body))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let value: serde_json::Value = decode_json_response(response).await?;
        parse_work_items_response(value)
    }

    /// Calls `POST /api/sessions/:id/messages` to send, queue, or steer a user message.
    pub async fn send_session_message(
        &self,
        session_id: &str,
        text: &str,
        when_busy: WhenBusy,
    ) -> Result<SendMessageResponse, DeskError> {
        self.send_session_message_with_attachments(session_id, text, &[], when_busy)
            .await
    }

    /// Calls `POST /api/sessions/:id/messages` with optional image or file attachments.
    pub async fn send_session_message_with_attachments(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[MessageAttachment],
        when_busy: WhenBusy,
    ) -> Result<SendMessageResponse, DeskError> {
        self.send_session_message_with_options(session_id, text, attachments, when_busy, None)
            .await
    }

    pub async fn send_session_message_with_options(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[MessageAttachment],
        when_busy: WhenBusy,
        model_selection: Option<&SendMessageModelSelection>,
    ) -> Result<SendMessageResponse, DeskError> {
        self.send_session_message_with_recall(
            session_id,
            text,
            attachments,
            when_busy,
            model_selection,
            None,
        )
        .await
    }

    pub async fn send_session_message_with_client_id(
        &self,
        session_id: &str,
        text: &str,
        when_busy: WhenBusy,
        client_message_id: &str,
    ) -> Result<SendMessageResponse, DeskError> {
        let trimmed = client_message_id.trim();
        if trimmed.is_empty() {
            return Err(DeskError::InvalidConfig(
                "client_message_id must not be empty".to_string(),
            ));
        }
        let url = self.session_url(session_id, "messages")?;
        let body = SendMessageBody {
            input: SendMessageInput {
                text,
                attachments: &[],
            },
            when_busy,
            client_message_id: Some(trimmed),
            model_selection: None,
            recall: None,
        };
        self.post_url_json(url, &body).await
    }

    pub async fn send_session_message_with_recall(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[MessageAttachment],
        when_busy: WhenBusy,
        model_selection: Option<&SendMessageModelSelection>,
        recall: Option<&crate::recall::RecallSelection>,
    ) -> Result<SendMessageResponse, DeskError> {
        self.send_session_message_with_recall_and_client_id(
            session_id,
            text,
            attachments,
            when_busy,
            model_selection,
            recall,
            None,
        )
        .await
    }

    pub async fn send_session_message_with_recall_and_client_id(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[MessageAttachment],
        when_busy: WhenBusy,
        model_selection: Option<&SendMessageModelSelection>,
        recall: Option<&crate::recall::RecallSelection>,
        client_message_id: Option<&str>,
    ) -> Result<SendMessageResponse, DeskError> {
        let client_message_id = match client_message_id {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "client_message_id must not be empty".to_string(),
                    ));
                }
                Some(trimmed)
            }
            None => None,
        };
        let url = self.session_url(session_id, "messages")?;
        let body = SendMessageBody {
            input: SendMessageInput { text, attachments },
            when_busy,
            client_message_id,
            model_selection,
            recall,
        };
        self.post_url_json(url, &body).await
    }

    pub async fn list_session_queue(
        &self,
        session_id: &str,
    ) -> Result<Vec<QueuedMessageRecord>, DeskError> {
        let url = self.session_url(session_id, "queue")?;
        let res: QueuedMessagesResponse = self.get_url_json(url).await?;
        Ok(res.messages)
    }

    pub async fn edit_session_queue_message(
        &self,
        session_id: &str,
        message_id: &str,
        text: &str,
    ) -> Result<Vec<QueuedMessageRecord>, DeskError> {
        let mid = validate_safe_path_segment(message_id, "message_id")?;
        let mut url = self.session_url(session_id, "queue")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("invalid base URL".into()))?
            .push(mid);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::json!({ "text": text }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let res: EditQueuedMessageResponse =
            self.clear_ws_connection_id_on_auth_loss(decode_json_response(response).await, false)?;
        Ok(res.messages)
    }

    pub async fn delete_session_queue_message(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<Vec<QueuedMessageRecord>, DeskError> {
        let mid = validate_safe_path_segment(message_id, "message_id")?;
        let mut url = self.session_url(session_id, "queue")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("invalid base URL".into()))?
            .push(mid);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let res: DeleteQueuedMessageResponse =
            self.clear_ws_connection_id_on_auth_loss(decode_json_response(response).await, false)?;
        Ok(res.messages)
    }

    pub async fn send_now_session_queue_message(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<SendNowQueuedMessageResponse, DeskError> {
        let mid = validate_safe_path_segment(message_id, "message_id")?;
        let mut url = self.session_url(session_id, "queue")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("invalid base URL".into()))?
            .push(mid)
            .push("send-now");
        self.post_url_json(url, &serde_json::json!({})).await
    }

    pub async fn stop_subagent(&self, plan: &crate::SubagentStopPlan) -> Result<(), DeskError> {
        let session = validate_safe_path_segment(&plan.session_id, "session")?;
        if session == "."
            || session != plan.session_id
            || plan.item_id.trim().is_empty()
            || plan.control_id.is_empty()
            || plan.control_id.trim() != plan.control_id
        {
            return Err(DeskError::InvalidConfig(
                "invalid subagent stop target".into(),
            ));
        }
        let mut url = self.session_url(session, "subagents")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("invalid base URL".into()))?
            .push("stop");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({"itemId":plan.item_id,"controlId":plan.control_id}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        let body: serde_json::Value =
            self.clear_ws_connection_id_on_auth_loss(decode_json_response(response).await, false)?;
        if status != reqwest::StatusCode::ACCEPTED
            || !matches!(
                body.get("status").and_then(serde_json::Value::as_str),
                Some("requested" | "unknown")
            )
        {
            return Err(DeskError::Protocol("invalid subagent stop response".into()));
        }
        Ok(())
    }

    /// Calls `POST /api/sessions/:id/interrupt` to interrupt an active turn.
    pub async fn interrupt_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "interrupt")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `GET /api/inbox` to fetch open inbox items.
    pub async fn list_inbox(&self) -> Result<Vec<InboxItem>, DeskError> {
        self.get_json("api/inbox").await
    }

    pub async fn list_resolved_inbox(&self, limit: usize) -> Result<Vec<InboxItem>, DeskError> {
        let mut url = self.config().http_url("api/inbox")?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("status", "resolved");
            pairs.append_pair("limit", &limit.to_string());
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions/:id/respond` to answer an approval request or user question.
    pub async fn respond_session_request(
        &self,
        session_id: &str,
        request_id: &str,
        response_payload: RuntimeResponse,
    ) -> Result<(), DeskError> {
        if request_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "request_id must not be empty".to_string(),
            ));
        }
        let url = self.session_url(session_id, "respond")?;
        let body = RespondBody {
            request_id,
            response: &response_payload,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    pub async fn respond_session_request_receipt(
        &self,
        session_id: &str,
        request_id: &str,
        response_payload: RuntimeResponse,
    ) -> Result<crate::session_question::SessionRequestRespondReceipt, DeskError> {
        crate::session_question::validate_session_question_identifier(session_id, "sessionId")
            .map_err(|e| DeskError::InvalidConfig(e.to_string()))?;
        crate::session_question::validate_session_question_identifier(request_id, "requestId")
            .map_err(|e| DeskError::InvalidConfig(e.to_string()))?;
        let url = self.session_url(session_id, "respond")?;
        let body = RespondBody {
            request_id,
            response: &response_payload,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let receipt: crate::session_question::SessionRequestRespondReceipt =
            decode_json_response(response).await?;
        if !receipt.ok
            || receipt.session_id != session_id
            || receipt.request_id != request_id
            || !matches!(
                receipt.status,
                crate::inbox::InboxItemStatus::Resolved | crate::inbox::InboxItemStatus::Dismissed
            )
        {
            return Err(DeskError::Protocol(
                "invalid session request respond receipt".to_string(),
            ));
        }
        Ok(receipt)
    }

    pub async fn cancel_session_limit_resume(
        &self,
        session_id: &str,
        failed_turn_id: &str,
    ) -> Result<crate::types::LimitResumeMutationResponse, DeskError> {
        let sid = session_id.trim();
        let tid = failed_turn_id.trim();
        if sid.is_empty() || sid != session_id || sid.chars().any(char::is_control) {
            return Err(DeskError::InvalidConfig(
                "session_id must be a valid identifier".to_string(),
            ));
        }
        if tid.is_empty() || tid != failed_turn_id || tid.chars().any(char::is_control) {
            return Err(DeskError::InvalidConfig(
                "failed_turn_id must be a valid identifier".to_string(),
            ));
        }
        let url = self.session_path_url(sid, &["limit-resume", "cancel"])?;
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct CancelLimitResumeBody<'a> {
            failed_turn_id: &'a str,
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&CancelLimitResumeBody {
                failed_turn_id: tid,
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let receipt: crate::types::LimitResumeMutationResponse =
            decode_json_response(response).await?;
        if !receipt.ok || receipt.session_id != sid || receipt.failed_turn_id != tid {
            return Err(DeskError::Protocol(
                "invalid limit resume cancel receipt".to_string(),
            ));
        }
        Ok(receipt)
    }

    pub async fn change_session_limit_resume(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        mode: crate::types::LimitResumeChangeMode,
        expected_revision: &str,
    ) -> Result<crate::types::LimitResumeMutationResponse, DeskError> {
        let sid = session_id.trim();
        let tid = failed_turn_id.trim();
        let rev = expected_revision.trim();
        if sid.is_empty() || sid != session_id || sid.chars().any(char::is_control) {
            return Err(DeskError::InvalidConfig(
                "session_id must be a valid identifier".to_string(),
            ));
        }
        if tid.is_empty() || tid != failed_turn_id || tid.chars().any(char::is_control) {
            return Err(DeskError::InvalidConfig(
                "failed_turn_id must be a valid identifier".to_string(),
            ));
        }
        if rev.is_empty() || rev != expected_revision || rev.chars().any(char::is_control) {
            return Err(DeskError::InvalidConfig(
                "expected_revision must be a valid identifier".to_string(),
            ));
        }
        let url = self.session_path_url(sid, &["limit-resume", "change"])?;
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct ChangeLimitResumeBody<'a> {
            failed_turn_id: &'a str,
            mode: &'a str,
            expected_revision: &'a str,
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ChangeLimitResumeBody {
                failed_turn_id: tid,
                mode: mode.as_str(),
                expected_revision: rev,
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let receipt: crate::types::LimitResumeMutationResponse =
            decode_json_response(response).await?;
        if !receipt.ok || receipt.session_id != sid || receipt.failed_turn_id != tid {
            return Err(DeskError::Protocol(
                "invalid limit resume change receipt".to_string(),
            ));
        }
        Ok(receipt)
    }

    /// Calls `POST /api/inbox/:id/resolve`, preserving exact server errors (e.g. `af:` guard).
    pub async fn resolve_inbox_item(
        &self,
        item_id: &str,
        resolution: serde_json::Value,
    ) -> Result<InboxItem, DeskError> {
        if item_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "item_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/inbox")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(item_id)
            .push("resolve");

        let response = self
            .authorized_request(Method::POST, url)?
            .json(&resolution)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/inbox/dismiss` for one or more non-`af:` inbox item ids.
    pub async fn dismiss_inbox_items(
        &self,
        ids: Vec<String>,
        note: Option<String>,
    ) -> Result<DismissInboxResponse, DeskError> {
        if ids.is_empty() {
            return Err(DeskError::InvalidConfig(
                "ids must contain at least one inbox item id".to_string(),
            ));
        }
        let url = self.config.http_url("api/inbox/dismiss")?;
        let body = DismissInboxBody { ids, note };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions` and handles both `200` and `409 Conflict` outcomes.
    pub async fn start_session(
        &self,
        req: &StartSessionRequest,
    ) -> Result<StartSessionOutcome, DeskError> {
        self.start_session_with_input(req, req.text.as_deref(), &req.attachments)
            .await
    }

    pub async fn start_session_with_input(
        &self,
        options: &StartSessionRequest,
        text: Option<&str>,
        attachments: &[MessageAttachment],
    ) -> Result<StartSessionOutcome, DeskError> {
        self.start_session_excluding_memories(options, text, attachments, &[])
            .await
    }

    pub async fn start_session_excluding_memories(
        &self,
        options: &StartSessionRequest,
        text: Option<&str>,
        attachments: &[MessageAttachment],
        excluded: &[String],
    ) -> Result<StartSessionOutcome, DeskError> {
        #[derive(Serialize)]
        struct Body<'a, T> {
            #[serde(flatten)]
            session: T,
            #[serde(rename = "excludeMemoryIds", skip_serializing_if = "Option::is_none")]
            excluded: Option<&'a [String]>,
        }
        crate::recall::validate_exclusions(excluded)?;
        let url = self.config.http_url("api/sessions")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&Body {
                session: options.wire(text, attachments),
                excluded: (!excluded.is_empty()).then_some(excluded),
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if status.is_success() {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        if status.as_u16() == 409
            && let Ok(body) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && body.get("error").is_none()
            && let Ok(outcome @ StartSessionOutcome::Conflict { .. }) = serde_json::from_value(body)
        {
            return Ok(outcome);
        }
        Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }

    pub async fn update_session(
        &self,
        session_id: &str,
        req: &UpdateSessionRequest,
    ) -> Result<Session, DeskError> {
        let clean_sid = session_id.trim();
        if clean_sid.is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_sid);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn set_session_pinned(
        &self,
        session_id: &str,
        pinned: bool,
    ) -> Result<Session, DeskError> {
        self.update_session(
            session_id,
            &UpdateSessionRequest {
                pinned: Some(pinned),
                ..Default::default()
            },
        )
        .await
    }

    /// Calls `POST /api/sessions/:id/stop` to stop a running session.
    pub async fn stop_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "stop")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/sessions/:id/compact` to compact a session's conversation.
    pub async fn compact_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "compact")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/sessions/:id/side-chat` to start a read-only side chat beside a session.
    pub async fn start_side_chat(
        &self,
        session_id: &str,
        req: &StartSideChatRequest,
    ) -> Result<StartSideChatResponse, DeskError> {
        let url = self.session_url(session_id, "side-chat")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/sessions/:id/commands` for a session's `/` commands and skills.
    pub async fn list_session_slash_commands(
        &self,
        session_id: &str,
        provider: Option<&str>,
    ) -> Result<Vec<SlashCommand>, DeskError> {
        let mut url = self.session_url(session_id, "commands")?;
        if let Some(p) = provider.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("provider", p);
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/projects/:id/commands?provider=` for a project's `/` commands and skills.
    pub async fn list_project_slash_commands(
        &self,
        project_id: &str,
        provider: Option<&str>,
    ) -> Result<Vec<SlashCommand>, DeskError> {
        let clean_pid = project_id.trim();
        if clean_pid.is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_pid)
            .push("commands");
        if let Some(p) = provider.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("provider", p);
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/commands` for global `/` commands and skills (Home / projectless drafts).
    pub async fn list_global_slash_commands(
        &self,
        provider: Option<&str>,
    ) -> Result<Vec<SlashCommand>, DeskError> {
        let mut url = self.config.http_url("api/commands")?;
        if let Some(p) = provider.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("provider", p);
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    pub async fn archived_sessions_page(
        &self,
        project_id: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<ArchivedSession>, Option<String>), DeskError> {
        let project_id = validate_orchestration_project_id(project_id)?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .extend([project_id, "sessions", "archived"]);
        if let Some(cursor) = cursor {
            url.query_pairs_mut().append_pair("cursor", cursor);
        }
        parse_archived_sessions_page(self.get_url_json(url).await?, project_id)
    }

    /// Calls `POST /api/sessions/:id/archive` to archive a session and optionally force-remove its worktree.
    pub async fn archive_session(
        &self,
        session_id: &str,
        force: bool,
    ) -> Result<ArchiveSessionResponse, DeskError> {
        let url = self.session_url(session_id, "archive")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ArchiveSessionRequest { force })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    pub async fn unarchive_session(
        &self,
        session_id: &str,
    ) -> Result<UnarchiveSessionResponse, DeskError> {
        let url = self.session_url(session_id, "unarchive")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/sessions/resumable` to list interrupted sessions eligible for restart recovery.
    pub async fn list_resumable_sessions(&self) -> Result<Vec<ResumableSessionEntry>, DeskError> {
        let env: ResumableSessionsResponse = self.get_json("api/sessions/resumable").await?;
        Ok(env.sessions)
    }

    /// Calls `POST /api/sessions/:id/resume-recovery` to idempotently queue a single recovery turn.
    pub async fn resume_session_recovery(
        &self,
        session_id: &str,
    ) -> Result<ResumeRecoveryResponse, DeskError> {
        let url = self.session_url(session_id, "resume-recovery")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/mcp/preview?projectId=...&botId=...` for pre-send MCP server status pills.
    pub async fn preview_mcp_servers(
        &self,
        project_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<McpPreviewResponse, DeskError> {
        let mut url = self.config.http_url("api/mcp/preview")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("projectId", pid);
            }
            if let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("botId", bid);
            }
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `DELETE /api/projects/:id` to remove a non-`af` project from the project list.
    pub async fn delete_project(&self, project_id: &str) -> Result<(), DeskError> {
        let clean_id = project_id.trim();
        if clean_id.is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/orchestration/orchestrator` to ensure the Home orchestrator session.
    pub async fn ensure_orchestrator(&self) -> Result<Option<String>, DeskError> {
        let url = self.config.http_url("api/orchestration/orchestrator")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: RoleSessionIdEnvelope = decode_json_response(response).await?;
        Ok(envelope.session.map(|s| s.id))
    }

    /// Calls `POST /api/orchestration/orchestrator/start-fresh` to archive and reset the Home orchestrator session.
    pub async fn start_fresh_orchestrator(&self) -> Result<Option<String>, DeskError> {
        let url = self
            .config
            .http_url("api/orchestration/orchestrator/start-fresh")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: RoleSessionIdEnvelope = decode_json_response(response).await?;
        Ok(envelope.session.map(|s| s.id))
    }

    /// Calls `POST /api/orchestration/home/project-request` to deliver a Home project request or receive an ambiguity card.
    pub async fn send_home_project_request(
        &self,
        req: &HomeProjectRequestBody,
    ) -> Result<HomeProjectRequestResponse, DeskError> {
        if req.content.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "content must not be empty".to_string(),
            ));
        }
        let has_target_id = req
            .target_project_id
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty());
        let has_project_name = req
            .project_name
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty());
        if !has_target_id && !has_project_name {
            return Err(DeskError::InvalidConfig(
                "target_project_id or project_name is required".to_string(),
            ));
        }
        self.post_json("api/orchestration/home/project-request", req)
            .await
    }

    /// Calls `POST /api/orchestration/home/project-request/{binding_id}/confirm` to confirm an ambiguous target candidate.
    pub async fn confirm_home_project_request(
        &self,
        binding_id: &str,
        req: &ConfirmHomeProjectRequestBody,
    ) -> Result<HomeProjectRequestResponse, DeskError> {
        let clean_binding_id = validate_home_binding_id(binding_id)?;
        if req.content.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "content must not be empty".to_string(),
            ));
        }
        let _ = validate_orchestration_project_id(&req.target_project_id)?;
        if req.target_epoch.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "target_epoch must not be empty".to_string(),
            ));
        }
        let mut url = self
            .config
            .http_url("api/orchestration/home/project-request")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_binding_id)
            .push("confirm");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/orchestration/projects/:projectId/pm` to ensure the project's PM session.
    pub async fn ensure_project_pm(&self, project_id: &str) -> Result<(), DeskError> {
        let clean_id = validate_orchestration_project_id(project_id)?;
        let mut url = self.config.http_url("api/orchestration/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("pm");
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/orchestration/projects/:projectId/pm/start-fresh` to archive and reset the PM session.
    pub async fn start_fresh_project_pm(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> Result<Option<String>, DeskError> {
        let clean_id = validate_orchestration_project_id(project_id)?;
        let clean_sid = session_id.trim();
        if clean_sid.is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/orchestration/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("pm")
            .push("start-fresh");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&StartFreshRoleBody {
                session_id: clean_sid,
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: RoleSessionIdEnvelope = decode_json_response(response).await?;
        Ok(envelope.session.map(|s| s.id))
    }

    /// Calls `GET /api/search/transcripts` with validated search filters.
    pub async fn search_transcripts(
        &self,
        query: &TranscriptSearchQuery,
    ) -> Result<TranscriptSearchResponse, DeskError> {
        let mut url = self.config.http_url("api/search/transcripts")?;
        query.write_query_pairs(&mut url)?;
        self.get_url_json(url).await
    }

    pub(crate) fn session_url(&self, session_id: &str, suffix: &str) -> Result<Url, DeskError> {
        self.session_path_url(session_id, &[suffix])
    }

    pub(crate) fn session_path_url(
        &self,
        session_id: &str,
        segments: &[&str],
    ) -> Result<Url, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            path.push(session_id);
            for segment in segments {
                path.push(segment);
            }
        }
        Ok(url)
    }

    /// Builds an authenticated WebSocket upgrade request for a relative path and query.
    pub fn build_ws_request(&self, path_and_query: &str) -> Result<Request<()>, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let relative = path_and_query.trim_start_matches('/');
        let ws_url = self.config.ws_url(relative)?;
        let mut request = ws_url
            .as_str()
            .into_client_request()
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let host = self
            .config
            .host_header_value()?
            .parse()
            .map_err(|err| DeskError::InvalidConfig(format!("invalid host header: {err}")))?;
        request.headers_mut().insert(HOST, host);

        match self.config.credential() {
            AuthCredential::InstallToken(_) => {
                let bearer = self.config.bearer_header_value().parse().map_err(|err| {
                    DeskError::InvalidConfig(format!("invalid bearer header: {err}"))
                })?;
                request.headers_mut().insert(AUTHORIZATION, bearer);
            }
            AuthCredential::AttachSessionCookie {
                cookie_header,
                origin,
            } => {
                let cookie_val = cookie_header.parse().map_err(|err| {
                    DeskError::InvalidConfig(format!("invalid cookie header: {err}"))
                })?;
                let origin_val = origin.parse().map_err(|err| {
                    DeskError::InvalidConfig(format!("invalid origin header: {err}"))
                })?;
                request.headers_mut().insert(COOKIE, cookie_val);
                request.headers_mut().insert(ORIGIN, origin_val);
            }
        }
        Ok(request)
    }

    pub async fn get_mcp_marketplace_catalog(
        &self,
    ) -> Result<McpMarketplaceCatalogResponse, DeskError> {
        self.get_json("api/mcp-marketplace/catalog").await
    }

    pub async fn list_mcp_marketplace_installs(
        &self,
    ) -> Result<McpMarketplaceInstallsResponse, DeskError> {
        self.get_json("api/mcp-marketplace/installs").await
    }

    pub async fn preview_mcp_marketplace(
        &self,
        req: &McpMarketplacePreviewRequest,
    ) -> Result<McpMarketplacePreviewResponse, DeskError> {
        self.post_json("api/mcp-marketplace/preview", req).await
    }

    pub async fn preview_test_mcp_marketplace(
        &self,
        req: &McpMarketplacePreviewTestRequest,
    ) -> Result<McpServerTestResult, DeskError> {
        self.post_json("api/mcp-marketplace/preview-test", req)
            .await
    }

    pub async fn install_mcp_marketplace(
        &self,
        req: &McpMarketplaceInstallRequest,
    ) -> Result<McpMarketplaceInstallEnvelope, DeskError> {
        self.post_json("api/mcp-marketplace/install", req).await
    }

    pub async fn preview_test_custom_mcp_marketplace(
        &self,
        req: &McpCustomPreviewTestRequest,
    ) -> Result<McpServerTestResult, DeskError> {
        self.post_json("api/mcp-marketplace/preview-test", req)
            .await
    }

    pub async fn install_custom_mcp_marketplace(
        &self,
        req: &McpCustomInstallRequest,
    ) -> Result<McpMarketplaceInstallEnvelope, DeskError> {
        self.post_json("api/mcp-marketplace/install", req).await
    }

    pub async fn save_mcp_oauth_token(
        &self,
        install_id: &str,
        req: &McpOAuthSaveTokenRequest,
    ) -> Result<McpOAuthTokenEnvelope, DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id)
            .push("oauth")
            .push("token");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn refresh_mcp_oauth_token(
        &self,
        install_id: &str,
    ) -> Result<McpOAuthRefreshEnvelope, DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id)
            .push("oauth")
            .push("refresh");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn test_mcp_marketplace_install(
        &self,
        install_id: &str,
    ) -> Result<McpMarketplaceTestInstallResponse, DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id)
            .push("test");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn toggle_mcp_marketplace_install(
        &self,
        install_id: &str,
        req: &McpMarketplaceToggleRequest,
    ) -> Result<McpMarketplaceInstallEnvelope, DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn uninstall_mcp_marketplace(&self, install_id: &str) -> Result<(), DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    pub async fn probe_all_provider_accounts(
        &self,
        registry: &crate::types::ProviderRegistry,
    ) -> Result<ProviderAccountsListResponse, DeskError> {
        let url = self.config.http_url("api/provider-accounts/probe-all")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        match decode_json_response::<ProviderAccountsListResponse>(response).await {
            Ok(list) => Ok(list),
            Err(DeskError::HttpStatus {
                status: 404 | 405 | 501,
                ..
            }) => {
                let list = self.list_provider_accounts().await?;
                let mut probed_any = false;
                for item in &list.accounts {
                    if item.account.enabled
                        && item.account.archived_at.is_none()
                        && !crate::provider_accounts::is_manual_refresh_only_provider(
                            registry,
                            &item.account.provider_kind,
                            &item.account.id,
                        )
                        && self.probe_provider_account(&item.account.id).await.is_ok()
                    {
                        probed_any = true;
                    }
                }
                if probed_any {
                    self.list_provider_accounts().await
                } else {
                    Ok(list)
                }
            }
            Err(err) => Err(err),
        }
    }

    async fn post_json<B: serde::Serialize + ?Sized, T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, DeskError> {
        self.post_url_json(self.config.http_url(path)?, body).await
    }

    pub(crate) async fn post_url_json<B: Serialize + ?Sized, T: serde::de::DeserializeOwned>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<T, DeskError> {
        let response = self
            .authorized_request(Method::POST, url)?
            .json(body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let res = decode_json_response(response).await;
        self.clear_ws_connection_id_on_auth_loss(res, false)
    }

    pub(crate) async fn post_url_json_with_timeout<
        B: Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    >(
        &self,
        url: Url,
        body: &B,
        timeout: Duration,
    ) -> Result<T, DeskError> {
        let response = self
            .authorized_request(Method::POST, url)?
            .timeout(timeout)
            .json(body)
            .send()
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    DeskError::Transport(format!("request timed out: {err}"))
                } else {
                    DeskError::Transport(err.to_string())
                }
            })?;
        let res = decode_json_response(response).await;
        self.clear_ws_connection_id_on_auth_loss(res, false)
    }

    pub(crate) async fn send_json<B, T>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        B: Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let mut request = self.authorized_request(method, url)?;
        if let Some(payload) = body {
            request = request.json(payload);
        }
        let response = request
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub(crate) async fn send_json_path<B, T>(
        &self,
        method: Method,
        relative_path: &str,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        B: Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let url = self.config.http_url(relative_path)?;
        self.send_json(method, url, body).await
    }

    pub(crate) async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<T, DeskError> {
        let url = self.config.http_url(path)?;
        self.get_url_json(url).await
    }

    /// Fetches a binary response through the authenticated Desk connection.
    pub async fn get_bytes(&self, path: &str) -> Result<Vec<u8>, DeskError> {
        let url = self.config.http_url(path)?;
        let response = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::ACCEPT, "image/png")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let bytes =
            self.clear_ws_connection_id_on_auth_loss(response_bytes(response).await, false)?;
        Ok(bytes.as_ref().to_vec())
    }

    pub(crate) async fn get_url_json<T: serde::de::DeserializeOwned>(
        &self,
        url: Url,
    ) -> Result<T, DeskError> {
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let res = decode_json_response(response).await;
        self.clear_ws_connection_id_on_auth_loss(res, false)
    }
}

fn loopback_http_builder(gzip: bool) -> ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .gzip(gzip)
}

pub(crate) fn build_loopback_http_client(gzip: bool) -> Result<Client, DeskError> {
    build_loopback_http_client_with_timeout(gzip, DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT)
}

fn build_loopback_http_client_with_timeout(
    gzip: bool,
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<Client, DeskError> {
    loopback_http_builder(gzip)
        .connect_timeout(connect_timeout)
        .timeout(request_timeout)
        .build()
        .map_err(|err| DeskError::Transport(err.to_string()))
}

async fn get_unauthenticated_json<T: serde::de::DeserializeOwned>(
    http: &Client,
    url: Url,
    host: &str,
) -> Result<T, DeskError> {
    let response = http
        .get(url)
        .header(HOST, host)
        .send()
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))?;

    decode_json_response(response).await
}

pub(crate) async fn decode_json_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, DeskError> {
    Ok(serde_json::from_slice(
        response_bytes(response).await?.as_ref(),
    )?)
}

async fn response_bytes(response: reqwest::Response) -> Result<impl AsRef<[u8]>, DeskError> {
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))?;
    if !status.is_success() {
        let message = String::from_utf8_lossy(&bytes).into_owned();
        return Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message,
        });
    }
    Ok(bytes)
}

fn parse_archived_sessions_page(
    mut page: serde_json::Value,
    project_id: &str,
) -> Result<(Vec<ArchivedSession>, Option<String>), DeskError> {
    let rows = page
        .get_mut("sessions")
        .ok_or_else(|| DeskError::Protocol("missing project archive sessions".into()))?;
    let sessions: Vec<ArchivedSession> = serde_json::from_value(rows.take())?;
    if sessions.iter().any(|ArchivedSession { session, .. }| {
        session.project_id.as_deref() != Some(project_id)
            || session.archived_at.as_deref().is_none_or(str::is_empty)
    }) {
        return Err(DeskError::Protocol("invalid project archive entry".into()));
    }
    let cursor = match page.get_mut("nextCursor").map(serde_json::Value::take) {
        Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(cursor)) if !cursor.is_empty() => Some(cursor),
        _ => return Err(DeskError::Protocol("invalid project archive cursor".into())),
    };
    Ok((sessions, cursor))
}

fn parse_work_items_response(
    value: serde_json::Value,
) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
    let items_val = value.get("workItems").ok_or_else(|| {
        DeskError::Protocol("work-items response missing required 'workItems' array".to_string())
    })?;
    if !items_val.is_array() {
        return Err(DeskError::Protocol(
            "work-items response 'workItems' field must be an array".to_string(),
        ));
    }
    let work_items = serde_json::from_value(items_val.clone()).map_err(DeskError::Decode)?;
    let seq = match value.get("seq") {
        None | Some(serde_json::Value::Null) => None,
        Some(raw) => Some(raw.as_u64().ok_or_else(|| {
            DeskError::Protocol("work-items response 'seq' must be an unsigned integer".to_string())
        })?),
    };
    Ok(crate::transcript::SessionWorkItemsResponse { work_items, seq })
}

fn parse_work_item_history_response(
    value: serde_json::Value,
) -> Result<crate::transcript::SessionWorkItemHistoryResponse, DeskError> {
    let history_val = value.get("history").ok_or_else(|| {
        DeskError::Protocol(
            "work-items history response missing required 'history' array".to_string(),
        )
    })?;
    if !history_val.is_array() {
        return Err(DeskError::Protocol(
            "work-items history response 'history' field must be an array".to_string(),
        ));
    }
    let history = serde_json::from_value(history_val.clone()).map_err(DeskError::Decode)?;
    Ok(crate::transcript::SessionWorkItemHistoryResponse { history })
}

fn parse_session_flow_value(value: serde_json::Value) -> Result<SessionFlowResponse, DeskError> {
    if value.is_array() {
        let steps = serde_json::from_value(value).map_err(DeskError::Decode)?;
        return Ok(SessionFlowResponse {
            steps,
            ..Default::default()
        });
    }
    serde_json::from_value(value).map_err(DeskError::Decode)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn factory_settings_deserializes_full_and_missing_fields() {
        let full: FactorySettings = serde_json::from_value(json!({
            "enabled": true,
            "lessonsAutoInject": true,
            "killSwitch": false,
            "killSwitchRevision": 2
        }))
        .expect("full factory settings");
        assert_eq!(
            full,
            FactorySettings {
                enabled: true,
                lessons_auto_inject: true,
                kill_switch: false,
                kill_switch_revision: Some(2),
            }
        );

        let partial: FactorySettings =
            serde_json::from_value(json!({ "enabled": true })).expect("partial factory settings");
        assert_eq!(
            partial,
            FactorySettings {
                enabled: true,
                lessons_auto_inject: false,
                kill_switch: false,
                kill_switch_revision: None,
            }
        );

        let envelope_missing: SettingsFactoryEnvelope =
            serde_json::from_value(json!({})).expect("older server settings without factory");
        assert_eq!(
            envelope_missing.factory.unwrap_or_default(),
            FactorySettings::default()
        );

        let envelope_null: SettingsFactoryEnvelope =
            serde_json::from_value(json!({ "factory": null })).expect("null factory");
        assert_eq!(
            envelope_null.factory.unwrap_or_default(),
            FactorySettings::default()
        );
    }

    #[test]
    fn factory_settings_roundtrip_uses_camel_case() {
        let settings = FactorySettings {
            enabled: true,
            lessons_auto_inject: true,
            kill_switch: true,
            kill_switch_revision: Some(4),
        };
        let encoded = serde_json::to_value(&settings).expect("serialize");
        assert_eq!(
            encoded,
            json!({
                "enabled": true,
                "lessonsAutoInject": true,
                "killSwitch": true,
                "killSwitchRevision": 4,
            })
        );
        let decoded: FactorySettings = serde_json::from_value(encoded).expect("roundtrip");
        assert_eq!(decoded, settings);
    }

    #[test]
    fn factory_settings_patch_omits_none_fields() {
        let toggle_enabled = serde_json::to_value(build_factory_settings_patch(Some(true), None))
            .expect("serialize enabled patch");
        assert_eq!(toggle_enabled, json!({ "factory": { "enabled": true } }));

        let toggle_lessons = serde_json::to_value(build_factory_settings_patch(None, Some(false)))
            .expect("serialize lessons patch");
        assert_eq!(
            toggle_lessons,
            json!({ "factory": { "lessonsAutoInject": false } })
        );

        let toggle_all =
            serde_json::to_value(build_factory_settings_patch(Some(false), Some(true)))
                .expect("serialize full patch");
        assert_eq!(
            toggle_all,
            json!({
                "factory": {
                    "enabled": false,
                    "lessonsAutoInject": true,
                }
            })
        );
    }

    #[test]
    fn self_improvement_settings_deserializes_and_builds_camel_case_patch() {
        let full: SelfImprovementSettings = serde_json::from_value(json!({
            "enabled": true,
            "captureReviewLessons": true,
            "proposalMode": "draft_only"
        }))
        .expect("full self improvement settings");
        assert_eq!(
            full,
            SelfImprovementSettings {
                enabled: true,
                capture_review_lessons: true,
                proposal_mode: "draft_only".to_string(),
            }
        );

        let missing_envelope: SettingsSelfImprovementEnvelope =
            serde_json::from_value(json!({})).expect("older server envelope");
        assert_eq!(
            missing_envelope.self_improvement.unwrap_or_default(),
            SelfImprovementSettings::default()
        );

        let patch_enabled =
            serde_json::to_value(build_self_improvement_settings_patch(Some(true), None))
                .expect("serialize enabled patch");
        assert_eq!(
            patch_enabled,
            json!({ "selfImprovement": { "enabled": true } })
        );

        let patch_capture =
            serde_json::to_value(build_self_improvement_settings_patch(None, Some(true)))
                .expect("serialize capture patch");
        assert_eq!(
            patch_capture,
            json!({ "selfImprovement": { "captureReviewLessons": true } })
        );

        assert!(validate_safe_path_segment("../escape", "project_id").is_err());
        assert_eq!(
            validate_safe_path_segment("proj-1", "project_id").expect("valid id"),
            "proj-1"
        );
    }

    #[tokio::test]
    async fn refresh_self_improvement_sends_explicit_auto_mode_and_decodes_state() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(
                req_text.starts_with("POST /api/projects/proj-1/self-improvement/refresh HTTP/1.1"),
                "unexpected refresh request: {req_text}"
            );
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: serde_json::Value = serde_json::from_str(body_str).unwrap();
            assert_eq!(body_json, json!({ "mode": "auto" }));
            let refresh_resp = json!({
                "projectId": "proj-1",
                "settings": {
                    "enabled": true,
                    "captureReviewLessons": true,
                    "proposalMode": "draft_only"
                },
                "g7PromotionBlocked": true,
                "maxAllowedStage": "proposed",
                "proposals": [],
                "lessons": []
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                refresh_resp.len(),
                refresh_resp
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let state = client.refresh_self_improvement("proj-1").await.unwrap();
        assert_eq!(state.project_id, "proj-1");
        assert!(state.settings.enabled);
        assert!(state.settings.capture_review_lessons);
        server.await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn refresh_self_improvement_real_server_journey_verifies_modes_and_errors() {
        use std::fs::{self, File};
        use std::io::{BufRead, BufReader};
        use std::os::unix::fs::PermissionsExt;
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command, Stdio};
        use std::sync::OnceLock;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
        static SERVER_BIN: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();

        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        struct ServerHandle {
            port: u16,
            child: Child,
            _guard: TempDirGuard,
        }
        impl Drop for ServerHandle {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        let (server_bin, migrations_dir) = SERVER_BIN
            .get_or_init(|| {
                let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
                let repo_root = manifest_dir
                    .ancestors()
                    .find(|p| {
                        p.join("server-rs/Cargo.toml").is_file()
                            && p.join("server-rs/crates/af-desk-db/migrations").is_dir()
                    })
                    .expect("locate repo root")
                    .to_path_buf();
                let migrations = repo_root.join("server-rs/crates/af-desk-db/migrations");
                if let Ok(raw) = std::env::var("AFDESK_SERVER_BIN") {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        let p = PathBuf::from(trimmed);
                        let resolved = if p.is_absolute() {
                            p
                        } else {
                            repo_root.join(p)
                        };
                        assert!(resolved.is_file(), "missing AFDESK_SERVER_BIN");
                        return (resolved, migrations);
                    }
                }
                let target_dir = std::env::var("CARGO_TARGET_DIR")
                    .ok()
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                    .map(|v| {
                        let p = PathBuf::from(v);
                        if p.is_absolute() {
                            p
                        } else {
                            repo_root.join(p)
                        }
                    })
                    .unwrap_or_else(|| repo_root.join("server-rs/target"));
                let manifest = repo_root.join("server-rs/Cargo.toml");
                let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
                let status = Command::new(cargo)
                    .current_dir(&repo_root)
                    .args([
                        "build",
                        "--locked",
                        "--quiet",
                        "--manifest-path",
                        &manifest.display().to_string(),
                        "--target-dir",
                        &target_dir.display().to_string(),
                        "-p",
                        "af-desk-server",
                        "--bin",
                        "af-desk-server",
                    ])
                    .status()
                    .expect("build af-desk-server");
                assert!(status.success(), "cargo build af-desk-server failed");
                let bin = target_dir
                    .join("debug")
                    .join(format!("af-desk-server{}", std::env::consts::EXE_SUFFIX));
                assert!(bin.is_file(), "built af-desk-server missing");
                (bin, migrations)
            })
            .clone();

        let spawn_srv = |label: &str, af_bin: Option<&Path>| -> (PathBuf, ServerHandle) {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "af-desk-proto-si-{label}-{}-{seq}-{nanos}",
                std::process::id()
            ));
            for sub in ["home", "xdg-state", "afdesk-home", "data", "lock"] {
                fs::create_dir_all(root.join(sub)).expect("create temp sub");
            }
            let guard = TempDirGuard(root.clone());

            fs::write(
                root.join("data/settings.json"),
                serde_json::to_string(&json!({
                    "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
                    "selfImprovement": {
                        "enabled": true,
                        "captureReviewLessons": true,
                        "proposalMode": "draft_only"
                    }
                }))
                .expect("serialize settings"),
            )
            .expect("write settings");

            let token_file = root.join("install-token");
            fs::write(&token_file, format!("{TEST_TOKEN}\n")).expect("write token");
            fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600))
                .expect("chmod token");
            let stderr_file = File::create(root.join("server.stderr")).expect("create stderr");

            let path_env =
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/opt/homebrew/bin".into());
            let mut cmd = Command::new(&server_bin);
            cmd.env_clear()
                .env("PATH", path_env)
                .env("HOME", root.join("home"))
                .env("XDG_STATE_HOME", root.join("xdg-state"))
                .env("AFDESK_HOME", root.join("afdesk-home"))
                .env("AFDESK_TEST", "1")
                .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
                .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
                .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
                .env("NO_PROXY", "127.0.0.1,localhost,::1")
                .env("no_proxy", "127.0.0.1,localhost,::1")
                .args([
                    "--host",
                    "127.0.0.1",
                    "--port",
                    "0",
                    "--version",
                    "0.1.0-desk-si-e2e",
                ])
                .arg("--token-file")
                .arg(&token_file)
                .arg("--lock-home")
                .arg(root.join("lock"))
                .arg("--data-dir")
                .arg(root.join("data"))
                .arg("--migrations-dir")
                .arg(&migrations_dir)
                .arg("--instance-id")
                .arg(format!("desk-proto-si-{seq}"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::from(stderr_file));

            for k in ["TMPDIR", "LANG", "LC_ALL"] {
                if let Ok(v) = std::env::var(k) {
                    cmd.env(k, v);
                }
            }
            if let Some(af) = af_bin {
                cmd.env("AF_BIN", af);
            }

            let mut child = cmd.spawn().expect("spawn af-desk-server");
            let stdout = child.stdout.take().expect("capture stdout");
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read ready line");
            assert!(n > 0, "af-desk-server exited before ready line");
            let ready: serde_json::Value = serde_json::from_str(line.trim()).expect("parse ready");
            let port = ready["port"].as_u64().expect("ready port") as u16;
            assert!(port > 0, "ready port must be positive");
            (
                root,
                ServerHandle {
                    port,
                    child,
                    _guard: guard,
                },
            )
        };

        let init_git_repo = |repo: &Path| {
            fs::create_dir_all(repo.join(".agent-flow")).expect("create .agent-flow");
            let run_git = |args: &[&str]| {
                let out = Command::new("git")
                    .arg("-C")
                    .arg(repo)
                    .args(args)
                    .output()
                    .expect("spawn git");
                assert!(
                    out.status.success(),
                    "git {:?} failed: {}",
                    args,
                    String::from_utf8_lossy(&out.stderr)
                );
            };
            run_git(&["init", "-b", "main"]);
            run_git(&["config", "user.name", "Test"]);
            run_git(&["config", "user.email", "test@example.com"]);
            fs::write(
                repo.join(".agent-flow/arch-rules.toml"),
                "schema_version = \"af-arch-rules/1\"\n\n[repo]\ndefault_branch = \"main\"\nbaseline_file = \".agent-flow/arch-baseline.json\"\nexclude_globs = []\n\n[[rules]]\nid = \"shadow-no-legacy-hack\"\nkind = \"diff_token_ratchet\"\nmode = \"shadow\"\nenabled = true\ntokens = [\"LEGACY_HACK\"]\nnet_delta = false\norigin = \"test\"\nmax_dismissal_rate = 0.25\nmin_eval_samples = 10\n",
            )
            .expect("write valid arch-rules.toml");
            fs::write(repo.join("lib.rs"), "pub fn ok() -> i32 { 1 }\n").expect("write");
            run_git(&["add", "."]);
            run_git(&["commit", "-m", "feat: initial"]);
            fs::write(repo.join("lib.rs"), "pub fn bad() -> i32 { LEGACY_HACK }\n").expect("write");
            run_git(&["add", "."]);
            run_git(&["commit", "-m", "feat: add hack"]);
            fs::write(repo.join("lib.rs"), "pub fn ok() -> i32 { 2 }\n").expect("write");
            run_git(&["add", "."]);
            run_git(&["commit", "-m", "fix: remove hack"]);
        };

        let raw_http = Client::builder()
            .no_proxy()
            .gzip(false)
            .build()
            .expect("raw http");

        let (no_af_root, no_af_srv) = spawn_srv("no-af", None);
        let no_af_repo = no_af_root.join("git-repo");
        init_git_repo(&no_af_repo);

        let create_resp = raw_http
            .post(format!("http://127.0.0.1:{}/api/projects", no_af_srv.port))
            .bearer_auth(TEST_TOKEN)
            .json(&json!({
                "name": "No-AF Local Git",
                "path": no_af_repo.display().to_string()
            }))
            .send()
            .await
            .expect("create project");
        assert_eq!(create_resp.status().as_u16(), 201);
        let created_json: serde_json::Value = create_resp.json().await.expect("project json");
        let pid = created_json["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();

        let cfg = DeskConfig::new(format!("http://127.0.0.1:{}", no_af_srv.port), TEST_TOKEN)
            .expect("desk config");
        let client = DeskClient::new(cfg).expect("desk client");
        for _ in 0..40 {
            if DeskClient::probe_health(&format!("http://127.0.0.1:{}", no_af_srv.port))
                .await
                .is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let local_state = client
            .refresh_self_improvement(&pid)
            .await
            .expect("auto fallback refresh");
        assert_eq!(local_state.project_id, pid);
        assert!(
            !local_state.proposals.is_empty(),
            "expected git fallback proposal when af is absent"
        );
        assert!(local_state.lessons.is_empty());

        let retro_err = client
            .refresh_self_improvement_with_mode(&pid, "retro")
            .await
            .expect_err("explicit retro without af must fail");
        match retro_err {
            DeskError::HttpStatus { status, message } => {
                assert_eq!(status, 502);
                assert!(
                    message.contains("tools_lock_missing"),
                    "unexpected retro error message: {message}"
                );
            }
            other => panic!("unexpected retro error: {other:?}"),
        }

        let bad_mode_err = client
            .refresh_self_improvement_with_mode(&pid, "bogus")
            .await
            .expect_err("invalid mode must fail");
        match bad_mode_err {
            DeskError::HttpStatus { status, message } => {
                assert_eq!(status, 400);
                assert!(
                    message.contains("invalid_refresh_mode"),
                    "unexpected invalid mode error: {message}"
                );
            }
            other => panic!("unexpected invalid mode error: {other:?}"),
        }

        fs::write(
            no_af_repo.join(".agent-flow/arch-rules.toml"),
            "invalid = [toml",
        )
        .expect("write invalid arch-rules.toml");
        let bad_toml_err = client
            .refresh_self_improvement(&pid)
            .await
            .expect_err("invalid arch-rules.toml must fail even with persisted proposals");
        match bad_toml_err {
            DeskError::HttpStatus { status, message } => {
                assert_eq!(status, 400);
                assert!(
                    message.contains("arch_backtest_failed"),
                    "unexpected bad toml error: {message}"
                );
            }
            other => panic!("unexpected bad toml error: {other:?}"),
        }

        fs::write(
            no_af_repo.join(".agent-flow/arch-rules.toml"),
            "schema_version = \"af-arch-rules/1\"\n\n[repo]\ndefault_branch = \"main\"\nbaseline_file = \".agent-flow/arch-baseline.json\"\nexclude_globs = []\n\n[[rules]]\nid = \"shadow-empty\"\nkind = \"diff_token_ratchet\"\nmode = \"shadow\"\nenabled = true\ntokens = [\"NEVER_MATCHES_ANYTHING_HERE\"]\nnet_delta = false\norigin = \"test\"\nmax_dismissal_rate = 0.25\nmin_eval_samples = 10\n",
        )
        .expect("write valid empty arch-rules.toml");
        let empty_local = client
            .refresh_self_improvement(&pid)
            .await
            .expect("valid empty backtest must return 200");
        assert_eq!(empty_local.proposals.len(), 1);

        let empty_repo = no_af_root.join("git-repo-empty");
        init_git_repo(&empty_repo);
        fs::write(
            empty_repo.join(".agent-flow/arch-rules.toml"),
            "schema_version = \"af-arch-rules/1\"\n\n[repo]\ndefault_branch = \"main\"\nbaseline_file = \".agent-flow/arch-baseline.json\"\nexclude_globs = []\n\n[[rules]]\nid = \"shadow-empty\"\nkind = \"diff_token_ratchet\"\nmode = \"shadow\"\nenabled = true\ntokens = [\"NEVER_MATCHES_ANYTHING_HERE\"]\nnet_delta = false\norigin = \"test\"\nmax_dismissal_rate = 0.25\nmin_eval_samples = 10\n",
        )
        .expect("write fresh empty arch-rules.toml");
        let empty_resp = raw_http
            .post(format!("http://127.0.0.1:{}/api/projects", no_af_srv.port))
            .bearer_auth(TEST_TOKEN)
            .json(&json!({
                "name": "No-AF Empty Local Git",
                "path": empty_repo.display().to_string()
            }))
            .send()
            .await
            .expect("create empty project");
        assert_eq!(empty_resp.status().as_u16(), 201);
        let empty_json: serde_json::Value = empty_resp.json().await.expect("empty project json");
        let pid_empty = empty_json["project"]["id"]
            .as_str()
            .expect("empty project id")
            .to_string();
        let fresh_empty_local = client
            .refresh_self_improvement(&pid_empty)
            .await
            .expect("fresh valid empty backtest must return 200");
        assert!(fresh_empty_local.proposals.is_empty());

        drop(no_af_srv);

        let af_setup_seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let af_setup_root = std::env::temp_dir().join(format!(
            "af-desk-proto-si-bin-{}-{af_setup_seq}",
            std::process::id()
        ));
        fs::create_dir_all(&af_setup_root).expect("create af setup root");
        let _af_setup_guard = TempDirGuard(af_setup_root.clone());
        let calls_log = af_setup_root.join("af-calls.log");
        let retro_json_path = af_setup_root.join("retro.json");
        let retro_payload = json!({
            "format": "af-retro/1",
            "read_only": true,
            "run": null,
            "runs_analyzed": 1,
            "outcomes": {
                "done": 1, "aborted": 0, "active": 0,
                "blocked_events": 0, "task_failures": 0, "provider_errors": 0
            },
            "verify": {
                "total": 2, "green": 2, "failed": 0, "error": 0, "unavailable": 0,
                "incomplete": 0, "invalid": 0, "flaky": 0, "contract_broken": 0,
                "test_first": 0, "failing_gates": {}
            },
            "cost": {
                "calls": 4, "usd": 0.42, "known_usd": 0.42, "usd_missing": 0,
                "effort_drift_calls": 0, "effort_unknown_calls": 0, "model_drift_calls": 0
            },
            "review": {
                "total": 3, "approve": 1, "request_changes": 2, "unavailable": 0,
                "rework_renders": 1, "ungrounded_findings": 1,
                "partial_or_failed_coverage": 0, "limit_reached": 0,
                "max_request_changes_per_run": 2
            },
            "skills": {
                "renders": 2, "budget_over_renders": 0, "truncated_renders": 0,
                "total_render_bytes": 512, "total_skill_bytes": 128, "skipped_skill_events": 0,
                "skill_reads": 1, "full_reads": 1, "partial_reads": 0,
                "duplicate_reads": 0, "top_read_files": []
            },
            "runs": [
                {
                    "run": "run-1", "composition": "default", "model_observed": "model-a",
                    "status": "done", "verify_total": 1, "verify_failed": 0, "verify_error": 0,
                    "verify_unavailable": 0, "verify_incomplete": 0, "verify_invalid": 0,
                    "verify_flaky": 0, "review_request_changes": 2, "rework_renders": 1,
                    "calls": 2, "known_usd": 0.21, "usd_missing": 0, "effort_drift_calls": 0,
                    "skill_reads": 1, "duplicate_skill_reads": 0, "budget_over_renders": 0
                }
            ],
            "recommendations": [
                {
                    "code": "auth_scope_leak",
                    "severity": "high",
                    "category": "security",
                    "targetSurface": "auth",
                    "evidence": "Token leaked in log",
                    "action": "Harden non-review security boundary"
                },
                {
                    "code": "review_contract_drift",
                    "severity": "high",
                    "category": "review",
                    "targetSurface": "skills",
                    "evidence": "Repeated review rework with Bearer clientSecret1234567890",
                    "action": "Verify contract before review without api_key=sk-proj-9876543210client"
                }
            ]
        });
        fs::write(
            &retro_json_path,
            serde_json::to_string(&retro_payload).expect("retro json"),
        )
        .expect("write retro fixture");
        let state_root_dir = af_setup_root.join("state-root");
        fs::create_dir_all(&state_root_dir).expect("create state-root");
        let state_root_json_path = af_setup_root.join("state-root.json");
        fs::write(
            &state_root_json_path,
            serde_json::to_string(&json!({
                "resolved": state_root_dir.display().to_string(),
                "source": "env",
            }))
            .expect("state root json"),
        )
        .expect("write state root fixture");
        let fake_af = af_setup_root.join("fake-af.sh");
        fs::write(
            &fake_af,
            format!(
                "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  cat \"{}\"\n  exit 0\nfi\necho \"$*\" >> \"{}\"\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{}\"\n  exit 0\nfi\necho \"unexpected args: $*\" >&2\nexit 2\n",
                state_root_json_path.display(),
                calls_log.display(),
                retro_json_path.display()
            ),
        )
        .expect("write fake af");
        fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");

        let (af_root, af_srv) = spawn_srv("with-af", Some(&fake_af));
        let af_repo_on = af_root.join("repo-on");
        let af_repo_off = af_root.join("repo-off");
        fs::create_dir_all(&af_repo_on).expect("repo on");
        fs::create_dir_all(&af_repo_off).expect("repo off");

        let mut pids = Vec::new();
        for (name, path) in [("AF On", &af_repo_on), ("AF Off", &af_repo_off)] {
            let resp = raw_http
                .post(format!("http://127.0.0.1:{}/api/projects", af_srv.port))
                .bearer_auth(TEST_TOKEN)
                .json(&json!({
                    "name": name,
                    "path": path.display().to_string(),
                    "projectMode": "coding"
                }))
                .send()
                .await
                .expect("create af project");
            assert_eq!(resp.status().as_u16(), 201);
            let body: serde_json::Value = resp.json().await.expect("project body");
            pids.push(body["project"]["id"].as_str().expect("pid").to_string());
        }
        let pid_on = &pids[0];
        let pid_off = &pids[1];

        let cfg_af = DeskConfig::new(format!("http://127.0.0.1:{}", af_srv.port), TEST_TOKEN)
            .expect("desk config af");
        let client_af = DeskClient::new(cfg_af).expect("desk client af");
        for _ in 0..40 {
            if DeskClient::probe_health(&format!("http://127.0.0.1:{}", af_srv.port))
                .await
                .is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        client_af
            .update_self_improvement_settings(Some(true), Some(true))
            .await
            .expect("enable captureReviewLessons");
        let state_on = client_af
            .refresh_self_improvement(pid_on)
            .await
            .expect("auto refresh with fake af");
        assert!(
            state_on
                .proposals
                .iter()
                .any(|p| p.lesson.contains("Verify contract before review")),
            "expected retro proposal from fake af"
        );
        assert!(
            state_on
                .lessons
                .iter()
                .any(|l| l.source_ref.as_deref() == Some("retro:review_contract_drift")),
            "expected review lesson captured when enabled"
        );
        assert!(
            state_on
                .lessons
                .iter()
                .all(|l| l.source_ref.as_deref() != Some("retro:auth_scope_leak")),
            "non-review recommendation must not become a review lesson"
        );
        assert!(
            state_on.lessons.iter().all(|l| {
                !l.text.contains("clientSecret1234567890")
                    && !l.text.contains("sk-proj-9876543210client")
            }),
            "secrets in captured review lessons must be redacted"
        );

        let updated_settings = client_af
            .update_self_improvement_settings(Some(true), Some(false))
            .await
            .expect("disable captureReviewLessons");
        assert!(!updated_settings.capture_review_lessons);
        let state_off = client_af
            .refresh_self_improvement(pid_off)
            .await
            .expect("auto refresh with captureReviewLessons disabled");
        assert!(
            !state_off.proposals.is_empty(),
            "expected retro proposals even when captureReviewLessons is false"
        );
        assert!(
            state_off.lessons.is_empty(),
            "lessons must remain empty when captureReviewLessons is false"
        );

        let calls = fs::read_to_string(&calls_log).expect("read af calls");
        assert!(calls.contains("retro --json"));
    }

    #[test]
    fn archive_pages_keep_old_sessions_and_require_project_scope_and_cursor() {
        let mut page = json!({
            "sessions": [{
                "id": "old", "projectId": "p", "role": "pm", "status": "archived",
                "archivedAt": "2026-12-04T00:00:00Z", "title": "오래된 대화",
                "worktreeRemovedAt": "2026-12-05T00:00:00Z"
            }],
            "nextCursor": "2026-12-04T00:00:00+00:00|old"
        });
        let (sessions, cursor) = parse_archived_sessions_page(page.clone(), "p").unwrap();
        assert_eq!(sessions[0].session.id, "old");
        assert!(sessions[0].worktree_removed());
        assert_eq!(cursor.as_deref(), Some("2026-12-04T00:00:00+00:00|old"));
        assert!(parse_archived_sessions_page(page.clone(), "other").is_err());
        page["sessions"][0]["archivedAt"] = json!(null);
        assert!(parse_archived_sessions_page(page, "p").is_err());
        assert!(parse_archived_sessions_page(json!({"sessions": []}), "p").is_err());
    }

    #[tokio::test]
    async fn subagent_stop_uses_parent_and_never_falls_back_to_interrupt() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for (status, result) in [
                ("202 Accepted", "requested"),
                ("202 Accepted", "unknown"),
                ("409 Conflict", "subagent_stale"),
                ("200 OK", "cancelled"),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let body = loop {
                    assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
                    let text = String::from_utf8_lossy(&request);
                    if let Some((headers, data)) = text.split_once("\r\n\r\n")
                        && let Ok(body) = serde_json::from_str::<serde_json::Value>(data)
                    {
                        assert!(
                            headers
                                .starts_with("POST /api/sessions/parent/subagents/stop HTTP/1.1")
                        );
                        break body;
                    }
                };
                assert_eq!(body, json!({"itemId":"record","controlId":"opaque"}));
                let response = json!({"status":result}).to_string();
                stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).as_bytes()).await.unwrap();
            }
        });
        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-token").unwrap())
                .unwrap();
        let plan = crate::SubagentStopPlan {
            session_id: "parent".into(),
            item_id: "record".into(),
            control_id: "opaque".into(),
            child_thread_id: "child".into(),
            parent_thread_id: "root".into(),
        };
        client.stop_subagent(&plan).await.unwrap();
        client.stop_subagent(&plan).await.unwrap();
        assert!(matches!(
            client.stop_subagent(&plan).await,
            Err(DeskError::HttpStatus { status: 409, .. })
        ));
        assert!(matches!(
            client.stop_subagent(&plan).await,
            Err(DeskError::Protocol(_))
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn archive_session_and_delete_project_wire_requests_match_contracts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(
                req_text.starts_with("POST /api/sessions/sess-1/archive HTTP/1.1"),
                "unexpected archive request: {req_text}"
            );
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: serde_json::Value = serde_json::from_str(body_str).unwrap();
            assert_eq!(body_json, json!({ "force": false }));
            let archive_resp = json!({
                "session": {
                    "id": "sess-1",
                    "projectId": "proj-1",
                    "purpose": "test",
                    "status": "stopped",
                    "archivedAt": "2026-11-27T07:50:00.000Z"
                },
                "worktree": {
                    "status": "none",
                    "message": null
                }
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                archive_resp.len(),
                archive_resp
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();

            let (mut stream2, _) = listener.accept().await.unwrap();
            let mut buf2 = vec![0u8; 4096];
            let n2 = stream2.read(&mut buf2).await.unwrap();
            let req_text2 = String::from_utf8_lossy(&buf2[..n2]).into_owned();
            assert!(
                req_text2.starts_with("DELETE /api/projects/proj-legacy HTTP/1.1"),
                "unexpected delete project request: {req_text2}"
            );
            let del_resp = json!({ "ok": true }).to_string();
            let http_resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                del_resp.len(),
                del_resp
            );
            stream2.write_all(http_resp2.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.archive_session("  ", false).await.is_err());
        assert!(client.delete_project("  ").await.is_err());

        let archived = client.archive_session("sess-1", false).await.unwrap();
        assert_eq!(archived.session.id, "sess-1");
        assert!(archived.session.archived_at.is_some());

        client.delete_project("proj-legacy").await.unwrap();

        server.await.unwrap();
    }

    #[tokio::test]
    async fn ensure_project_pm_posts_expected_path_and_validates_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for expected_path in [
                "/api/orchestration/projects/ai_bot_trading/pm",
                "/api/orchestration/projects/proj%20with%20space/pm",
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let expected_line = format!("POST {expected_path} HTTP/1.1");
                assert!(
                    req_text.starts_with(&expected_line),
                    "unexpected ensure_project_pm request: {req_text}"
                );
                let body = json!({ "session": null }).to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.ensure_project_pm("").await.is_err());
        assert!(client.ensure_project_pm("   ").await.is_err());
        assert!(client.ensure_project_pm("proj/bad").await.is_err());
        assert!(client.ensure_project_pm("..").await.is_err());

        client.ensure_project_pm("ai_bot_trading").await.unwrap();
        client.ensure_project_pm("proj with space").await.unwrap();

        server.await.unwrap();
    }

    #[tokio::test]
    async fn ensure_orchestrator_posts_expected_path_and_parses_session_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for body in [
                json!({ "session": { "id": "orch-1" } }).to_string(),
                json!({ "session": null }).to_string(),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with("POST /api/orchestration/orchestrator HTTP/1.1"),
                    "unexpected ensure_orchestrator request: {req_text}"
                );
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert_eq!(
            client.ensure_orchestrator().await.unwrap().as_deref(),
            Some("orch-1")
        );
        assert_eq!(client.ensure_orchestrator().await.unwrap(), None);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn start_fresh_project_pm_posts_expected_path_body_and_validates_inputs() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for (expected_path, expected_sid, returned_sid) in [
                (
                    "/api/orchestration/projects/ai_bot_trading/pm/start-fresh",
                    "sess-pm-1",
                    "sess-pm-2",
                ),
                (
                    "/api/orchestration/projects/proj%20with%20space/pm/start-fresh",
                    "sess-pm-3",
                    "sess-pm-4",
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let expected_line = format!("POST {expected_path} HTTP/1.1");
                assert!(
                    req_text.starts_with(&expected_line),
                    "unexpected start_fresh_project_pm request: {req_text}"
                );
                let req_body = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let req_json: serde_json::Value = serde_json::from_str(req_body).unwrap();
                assert_eq!(req_json, json!({ "sessionId": expected_sid }));

                let resp_body = json!({
                    "session": { "id": returned_sid },
                    "archivedSessionId": expected_sid
                })
                .to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.start_fresh_project_pm("", "sess-1").await.is_err());
        assert!(
            client
                .start_fresh_project_pm("proj/bad", "sess-1")
                .await
                .is_err()
        );
        assert!(
            client
                .start_fresh_project_pm("proj-1", "   ")
                .await
                .is_err()
        );

        assert_eq!(
            client
                .start_fresh_project_pm("ai_bot_trading", "sess-pm-1")
                .await
                .unwrap()
                .as_deref(),
            Some("sess-pm-2")
        );
        assert_eq!(
            client
                .start_fresh_project_pm("proj with space", "sess-pm-3")
                .await
                .unwrap()
                .as_deref(),
            Some("sess-pm-4")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn start_session_and_update_session_send_model_and_effort() {
        use crate::{StartSessionOutcome, StartSessionRequest, UpdateSessionRequest};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream1, _) = listener.accept().await.unwrap();
            let mut buf1 = vec![0u8; 4096];
            let n1 = stream1.read(&mut buf1).await.unwrap();
            let req1 = String::from_utf8_lossy(&buf1[..n1]).into_owned();
            assert!(
                req1.starts_with("POST /api/sessions HTTP/1.1"),
                "unexpected start_session request: {req1}"
            );
            let body1: serde_json::Value =
                serde_json::from_str(req1.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
            assert_eq!(body1["provider"], "claude");
            assert_eq!(body1["model"], "opus");
            assert_eq!(body1["effort"], "medium");
            let resp1 = json!({
                "status": "started",
                "sessionId": "sess-model-1"
            })
            .to_string();
            let http1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp1.len(),
                resp1
            );
            stream1.write_all(http1.as_bytes()).await.unwrap();

            let (mut stream2, _) = listener.accept().await.unwrap();
            let mut buf2 = vec![0u8; 4096];
            let n2 = stream2.read(&mut buf2).await.unwrap();
            let req2 = String::from_utf8_lossy(&buf2[..n2]).into_owned();
            assert!(
                req2.starts_with("PATCH /api/sessions/sess-model-1 HTTP/1.1"),
                "unexpected update_session request: {req2}"
            );
            let body2: serde_json::Value =
                serde_json::from_str(req2.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
            assert_eq!(body2, json!({ "model": "opus", "effort": "high" }));
            let resp2 = json!({
                "id": "sess-model-1",
                "role": "orchestrator",
                "provider": "claude",
                "model": "opus",
                "effort": "high",
                "status": "idle",
                "createdAt": "2026-11-27T00:00:00Z",
                "updatedAt": "2026-11-27T00:00:01Z"
            })
            .to_string();
            let http2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp2.len(),
                resp2
            );
            stream2.write_all(http2.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let started = client
            .start_session(&StartSessionRequest {
                service_tier: None,
                project_id: None,
                provider: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("medium".to_string()),
                account_id: None,
                autonomy: None,
                purpose: None,
                title: None,
                text: Some("hello".to_string()),
                attachments: Vec::new(),
                create_worktree: Some(false),
                work_key: None,
                issue: None,
            })
            .await
            .unwrap();
        match started {
            StartSessionOutcome::Started { session_id, .. } => {
                assert_eq!(session_id, "sess-model-1");
            }
            other => panic!("expected Started, got {other:?}"),
        }

        let updated = client
            .update_session(
                "sess-model-1",
                &UpdateSessionRequest {
                    provider: None,
                    model: Some(Some("opus".to_string())),
                    effort: Some(Some("high".to_string())),
                    account_id: None,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.provider, "claude");
        assert_eq!(updated.model.as_deref(), Some("opus"));
        assert_eq!(updated.effort.as_deref(), Some("high"));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_all_provider_accounts_posts_probe_all_and_falls_back_on_404() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let list_payload = json!({
                "accounts": [],
                "hostKind": "local_mac",
                "isBOff": false
            })
            .to_string();

            let (mut s1, _) = listener.accept().await.unwrap();
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.unwrap();
            let req1 = String::from_utf8_lossy(&b1[..n1]).into_owned();
            assert!(req1.starts_with("POST /api/provider-accounts/probe-all HTTP/1.1"));
            let resp1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                list_payload.len(),
                list_payload
            );
            s1.write_all(resp1.as_bytes()).await.unwrap();

            let (mut s2, _) = listener.accept().await.unwrap();
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.unwrap();
            let req2 = String::from_utf8_lossy(&b2[..n2]).into_owned();
            assert!(req2.starts_with("POST /api/provider-accounts/probe-all HTTP/1.1"));
            let not_found = "not found";
            let resp2 = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                not_found.len(),
                not_found
            );
            s2.write_all(resp2.as_bytes()).await.unwrap();

            let (mut s3, _) = listener.accept().await.unwrap();
            let mut b3 = vec![0u8; 4096];
            let n3 = s3.read(&mut b3).await.unwrap();
            let req3 = String::from_utf8_lossy(&b3[..n3]).into_owned();
            assert!(req3.starts_with("GET /api/provider-accounts HTTP/1.1"));
            let resp3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                list_payload.len(),
                list_payload
            );
            s3.write_all(resp3.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let empty_registry = crate::types::ProviderRegistry::default();
        let direct = client
            .probe_all_provider_accounts(&empty_registry)
            .await
            .unwrap();
        assert!(direct.accounts.is_empty());

        let fallback = client
            .probe_all_provider_accounts(&empty_registry)
            .await
            .unwrap();
        assert!(fallback.accounts.is_empty());

        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_all_provider_accounts_fallback_skips_agy_manual_only_accounts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let list_payload = json!({
                "accounts": [
                    {
                        "account": {
                            "id": "default:agy",
                            "providerKind": "agy",
                            "label": "Antigravity (기본)",
                            "authMode": "subscription_cli",
                            "profileIsolation": "host_default",
                            "enabled": true,
                            "priority": 0,
                            "createdAt": "2026-12-01T00:00:00Z",
                            "updatedAt": "2026-12-01T00:00:00Z"
                        },
                        "status": {
                            "accountId": "default:agy",
                            "authState": "ready"
                        }
                    },
                    {
                        "account": {
                            "id": "default:codex",
                            "providerKind": "codex",
                            "label": "Codex (기본)",
                            "authMode": "subscription_cli",
                            "profileIsolation": "host_default",
                            "enabled": true,
                            "priority": 1,
                            "createdAt": "2026-12-01T00:00:00Z",
                            "updatedAt": "2026-12-01T00:00:00Z"
                        },
                        "status": {
                            "accountId": "default:codex",
                            "authState": "ready"
                        }
                    }
                ],
                "hostKind": "local_mac",
                "isBOff": false
            })
            .to_string();

            let (mut s1, _) = listener.accept().await.unwrap();
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.unwrap();
            assert!(
                String::from_utf8_lossy(&b1[..n1])
                    .starts_with("POST /api/provider-accounts/probe-all HTTP/1.1")
            );
            s1.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
            )
            .await
            .unwrap();

            let (mut s2, _) = listener.accept().await.unwrap();
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.unwrap();
            assert!(
                String::from_utf8_lossy(&b2[..n2])
                    .starts_with("GET /api/provider-accounts HTTP/1.1")
            );
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list_payload}",
                list_payload.len()
            );
            s2.write_all(resp2.as_bytes()).await.unwrap();

            let (mut s3, _) = listener.accept().await.unwrap();
            let mut b3 = vec![0u8; 4096];
            let n3 = s3.read(&mut b3).await.unwrap();
            let req3 = String::from_utf8_lossy(&b3[..n3]).into_owned();
            assert!(
                req3.starts_with("POST /api/provider-accounts/default:codex/probe HTTP/1.1"),
                "only codex should be probed, got: {req3}"
            );
            let codex_resp = json!({
                "account": {
                    "id": "default:codex",
                    "providerKind": "codex",
                    "label": "Codex (기본)",
                    "authMode": "subscription_cli",
                    "profileIsolation": "host_default",
                    "enabled": true,
                    "priority": 1,
                    "createdAt": "2026-12-01T00:00:00Z",
                    "updatedAt": "2026-12-01T00:00:00Z"
                },
                "status": {
                    "accountId": "default:codex",
                    "authState": "ready"
                }
            })
            .to_string();
            let resp3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{codex_resp}",
                codex_resp.len()
            );
            s3.write_all(resp3.as_bytes()).await.unwrap();

            let (mut s4, _) = listener.accept().await.unwrap();
            let mut b4 = vec![0u8; 4096];
            let n4 = s4.read(&mut b4).await.unwrap();
            assert!(
                String::from_utf8_lossy(&b4[..n4])
                    .starts_with("GET /api/provider-accounts HTTP/1.1")
            );
            s4.write_all(resp2.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let registry = crate::types::ProviderRegistry::new(vec![
            crate::types::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                manual_refresh_only: true,
                ..Default::default()
            },
            crate::types::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                manual_refresh_only: false,
                ..Default::default()
            },
        ]);
        let res = client.probe_all_provider_accounts(&registry).await.unwrap();
        assert_eq!(res.accounts.len(), 2);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn session_files_content_and_git_status_wire_requests_match_contracts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.unwrap();
            let req1 = String::from_utf8_lossy(&b1[..n1]).into_owned();
            assert!(req1.starts_with("GET /api/sessions/sess-1/files HTTP/1.1"));
            let files_resp = json!({
                "root": "/tmp/repo",
                "entries": [
                    { "path": "src", "kind": "dir" },
                    { "path": "src/main.rs", "kind": "file", "sizeBytes": 128 }
                ],
                "truncated": false
            })
            .to_string();
            let http1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                files_resp.len(),
                files_resp
            );
            s1.write_all(http1.as_bytes()).await.unwrap();

            let (mut s2, _) = listener.accept().await.unwrap();
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.unwrap();
            let req2 = String::from_utf8_lossy(&b2[..n2]).into_owned();
            assert!(req2.starts_with(
                "GET /api/sessions/sess-1/files/content?path=docs%2Fread+me.md HTTP/1.1"
            ));
            let content_resp = json!({
                "path": "docs/read me.md",
                "content": "# Hello\n",
                "sizeBytes": 8,
                "binary": false,
                "truncated": false
            })
            .to_string();
            let http2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                content_resp.len(),
                content_resp
            );
            s2.write_all(http2.as_bytes()).await.unwrap();

            let (mut s3, _) = listener.accept().await.unwrap();
            let mut b3 = vec![0u8; 4096];
            let n3 = s3.read(&mut b3).await.unwrap();
            let req3 = String::from_utf8_lossy(&b3[..n3]).into_owned();
            assert!(req3.starts_with("GET /api/sessions/sess-1/git/status HTTP/1.1"));
            let git_resp = json!({
                "branch": "main",
                "baseBranch": "origin/main",
                "ahead": 2,
                "behind": 1,
                "files": [{ "path": "src/main.rs", "status": "M" }]
            })
            .to_string();
            let http3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                git_resp.len(),
                git_resp
            );
            s3.write_all(http3.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.list_session_files("  ").await.is_err());
        assert!(client.read_session_file("  ", "a.rs").await.is_err());
        assert!(client.read_session_file("sess-1", "  ").await.is_err());
        assert!(client.get_session_git_status("  ").await.is_err());

        let files = client.list_session_files("sess-1").await.unwrap();
        assert_eq!(files.root, "/tmp/repo");
        assert_eq!(files.entries.len(), 2);
        assert_eq!(files.entries[1].size_bytes, Some(128));

        let file = client
            .read_session_file("sess-1", "docs/read me.md")
            .await
            .unwrap();
        assert_eq!(file.path, "docs/read me.md");
        assert_eq!(file.content, "# Hello\n");
        assert_eq!(file.size_bytes, 8);
        assert!(!file.binary);

        let git = client.get_session_git_status("sess-1").await.unwrap();
        assert_eq!(git.branch.as_deref(), Some("main"));
        assert_eq!(git.base_branch.as_deref(), Some("origin/main"));
        assert_eq!(git.ahead, 2);
        assert_eq!(git.behind, 1);
        assert_eq!(git.files.len(), 1);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn set_provider_enabled_validates_known_ids_and_patches_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for (idx, (expected_path, expected_enabled)) in [
                ("/api/providers/unknown", false),
                ("/api/providers/codex", false),
                ("/api/providers/codex", true),
            ]
            .into_iter()
            .enumerate()
            {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let expected_line = format!("PATCH {expected_path} HTTP/1.1");
                assert!(
                    req.starts_with(&expected_line),
                    "unexpected set_provider_enabled request: {req}"
                );
                let body_json: serde_json::Value =
                    serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
                assert_eq!(body_json, json!({ "enabled": expected_enabled }));
                let (status_line, resp_body) = if idx == 0 {
                    (
                        "400 Bad Request",
                        json!({
                            "error": "unknown_provider",
                            "message": "Unknown provider: unknown"
                        })
                        .to_string(),
                    )
                } else {
                    let disabled_list = if expected_enabled {
                        json!([])
                    } else {
                        json!(["codex"])
                    };
                    (
                        "200 OK",
                        json!({
                            "id": "codex",
                            "enabled": expected_enabled,
                            "disabled": disabled_list,
                        })
                        .to_string(),
                    )
                };
                let http_resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        for bad_id in [
            "",
            "   ",
            ".",
            "..",
            "../claude",
            "claude/sub",
            "claude?x=1",
            "claude#x",
        ] {
            assert!(
                matches!(
                    client.set_provider_enabled(bad_id, false).await,
                    Err(DeskError::InvalidConfig(_))
                ),
                "expected InvalidConfig for '{bad_id}'"
            );
        }

        assert!(matches!(
            client.set_provider_enabled("unknown", false).await,
            Err(DeskError::HttpStatus { status: 400, .. })
        ));

        let disabled_resp = client.set_provider_enabled("codex", false).await.unwrap();
        assert_eq!(disabled_resp["id"], "codex");
        assert_eq!(disabled_resp["enabled"], false);
        assert_eq!(disabled_resp["disabled"], json!(["codex"]));

        let enabled_resp = client.set_provider_enabled(" codex ", true).await.unwrap();
        assert_eq!(enabled_resp["id"], "codex");
        assert_eq!(enabled_resp["enabled"], true);
        assert_eq!(enabled_resp["disabled"], json!([]));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn resumable_sessions_and_mcp_preview_roundtrip_contracts() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp_body =
                    match idx {
                        0 => {
                            assert!(req.starts_with("GET /api/sessions/resumable HTTP/1.1"));
                            json!({
                                "sessions": [{
                                    "id": "sess-int-1",
                                    "projectId": "proj-1",
                                    "title": "중단된 작업",
                                    "role": "worker",
                                    "status": "interrupted",
                                    "provider": "agy",
                                    "accountId": "acct-agy-1",
                                    "updatedAt": "2026-11-29T00:00:00Z",
                                    "reason": "server_restart"
                                }]
                            })
                            .to_string()
                        }
                        1 => {
                            assert!(req.starts_with(
                                "POST /api/sessions/sess-int-1/resume-recovery HTTP/1.1"
                            ));
                            json!({
                                "ok": true,
                                "sessionId": "sess-int-1",
                                "alreadyQueued": false,
                                "turnId": "turn-rec-1"
                            })
                            .to_string()
                        }
                        _ => {
                            assert!(req.starts_with(
                                "GET /api/mcp/preview?projectId=proj-1&botId=bot-1 HTTP/1.1"
                            ));
                            json!({
                                "servers": [{
                                    "id": "mcp-gh",
                                    "name": "GitHub",
                                    "transport": "http",
                                    "status": "connect_on_send",
                                    "scope": "project"
                                }]
                            })
                            .to_string()
                        }
                    };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                    .await
                    .unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let resumable = client.list_resumable_sessions().await.unwrap();
        assert_eq!(resumable.len(), 1);
        assert_eq!(resumable[0].id, "sess-int-1");
        assert_eq!(resumable[0].account_id.as_deref(), Some("acct-agy-1"));

        let recovery = client.resume_session_recovery("sess-int-1").await.unwrap();
        assert!(recovery.ok);
        assert!(!recovery.already_queued);
        assert_eq!(recovery.turn_id.as_deref(), Some("turn-rec-1"));

        let preview = client
            .preview_mcp_servers(Some("proj-1"), Some("bot-1"))
            .await
            .unwrap();
        assert_eq!(preview.servers.len(), 1);
        assert_eq!(
            preview.servers[0].status,
            crate::mcp::McpPreviewStatus::ConnectOnSend
        );
        assert_eq!(preview.servers[0].status.label_ko(), "전송 시 연결");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn refresh_provider_models_posts_empty_json_to_encoded_endpoint() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                .await
                .unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("POST /api/providers/agy/refresh-models HTTP/1.1"));
            assert!(req.ends_with("{}"));
            let resp_body = json!({ "provider": "agy", "models": [] }).to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                .await
                .unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        assert!(matches!(
            client.refresh_provider_models("../bad").await,
            Err(DeskError::InvalidConfig(_))
        ));
        let resp = client.refresh_provider_models(" agy ").await.unwrap();
        assert_eq!(resp["provider"], "agy");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn work_items_endpoints_fail_fast_when_work_items_array_missing_and_parse_seq() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for step in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp_body = match step {
                    0 => {
                        assert!(req.starts_with("GET /api/sessions/s-wi/work-items HTTP/1.1"));
                        json!({ "sessionId": "s-wi" }).to_string()
                    }
                    1 => {
                        assert!(req.starts_with("GET /api/sessions/s-wi/work-items HTTP/1.1"));
                        json!({
                            "sessionId": "s-wi",
                            "workItems": [{
                                "id": "wi-1",
                                "sessionId": "s-wi",
                                "originTurnSeq": 1,
                                "title": "작업 확인",
                                "status": "open"
                            }],
                            "seq": 12
                        })
                        .to_string()
                    }
                    2 => {
                        assert!(
                            req.starts_with("PATCH /api/sessions/s-wi/work-items/wi-1 HTTP/1.1")
                        );
                        json!({ "sessionId": "s-wi", "workItems": "invalid" }).to_string()
                    }
                    _ => {
                        assert!(
                            req.starts_with("PATCH /api/sessions/s-wi/work-items/wi-1 HTTP/1.1")
                        );
                        json!({
                            "sessionId": "s-wi",
                            "workItems": [{
                                "id": "wi-1",
                                "sessionId": "s-wi",
                                "originTurnSeq": 1,
                                "title": "작업 확인",
                                "status": "verified_done",
                                "evidenceRef": "user_confirmed"
                            }],
                            "seq": 13
                        })
                        .to_string()
                    }
                };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                    .await
                    .unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let missing_err = client.get_session_work_items("s-wi").await.unwrap_err();
        assert!(matches!(missing_err, DeskError::Protocol(_)));

        let loaded = client.get_session_work_items("s-wi").await.unwrap();
        assert_eq!(loaded.work_items.len(), 1);
        assert_eq!(loaded.work_items[0].id, "wi-1");
        assert_eq!(loaded.seq, Some(12));

        let non_array_err = client
            .transition_session_work_item(
                "s-wi",
                "wi-1",
                "verified_done",
                Some("user_confirmed"),
                1,
            )
            .await
            .unwrap_err();
        assert!(matches!(non_array_err, DeskError::Protocol(_)));

        let transitioned = client
            .transition_session_work_item(
                "s-wi",
                "wi-1",
                "verified_done",
                Some("user_confirmed"),
                1,
            )
            .await
            .unwrap();
        assert_eq!(transitioned.work_items.len(), 1);
        assert_eq!(transitioned.work_items[0].status, "verified_done");
        assert_eq!(transitioned.seq, Some(13));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn home_project_request_and_confirm_round_trip_and_validate_inputs() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for step in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body_part = req.split("\r\n\r\n").nth(1).unwrap_or("");
                let parsed: serde_json::Value = serde_json::from_str(body_part).unwrap();

                let resp_body = match step {
                    0 => {
                        assert!(
                            req.starts_with(
                                "POST /api/orchestration/home/project-request HTTP/1.1"
                            ),
                            "unexpected direct request: {req}"
                        );
                        assert_eq!(parsed["content"], "Ship login fix");
                        assert_eq!(parsed["targetProjectId"], "proj-alpha");
                        assert_eq!(parsed["targetEpoch"], "ep-alpha");
                        assert_eq!(parsed["requestId"], "rq-1");
                        json!({
                            "kind": "delivered",
                            "bindingId": "hb-1",
                            "homeMessageId": "hm-1",
                            "projectId": "proj-alpha",
                            "sessionId": "sess-pm-alpha",
                            "wake": { "provenance": "user", "turnIndex": 1 }
                        })
                        .to_string()
                    }
                    1 => {
                        assert!(
                            req.starts_with(
                                "POST /api/orchestration/home/project-request HTTP/1.1"
                            ),
                            "unexpected ambiguous request: {req}"
                        );
                        assert_eq!(parsed["projectName"], "dup");
                        json!({
                            "kind": "ambiguous_project_target",
                            "bindingId": "hb-ambig",
                            "homeMessageId": "hm-ambig",
                            "reason": "multiple_matches",
                            "candidates": [
                                { "projectId": "p-a", "name": "Dup A", "targetEpoch": "ep-a" },
                                { "projectId": "p-b", "name": "Dup B", "targetEpoch": "ep-b" }
                            ],
                            "wakes": 0
                        })
                        .to_string()
                    }
                    _ => {
                        assert!(
                            req.starts_with(
                                "POST /api/orchestration/home/project-request/hb-ambig/confirm HTTP/1.1"
                            ),
                            "unexpected confirm request: {req}"
                        );
                        assert_eq!(parsed["content"], "Fix flaky test");
                        assert_eq!(parsed["targetProjectId"], "p-a");
                        assert_eq!(parsed["targetEpoch"], "ep-a");
                        json!({
                            "kind": "delivered",
                            "bindingId": "hb-ambig",
                            "homeMessageId": "hm-ambig",
                            "projectId": "p-a",
                            "sessionId": "sess-pm-a"
                        })
                        .to_string()
                    }
                };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(matches!(
            client
                .send_home_project_request(&HomeProjectRequestBody {
                    content: "   ".into(),
                    target_project_id: Some("proj-alpha".into()),
                    ..Default::default()
                })
                .await,
            Err(DeskError::InvalidConfig(_))
        ));
        assert!(matches!(
            client
                .send_home_project_request(&HomeProjectRequestBody {
                    content: "hello".into(),
                    ..Default::default()
                })
                .await,
            Err(DeskError::InvalidConfig(_))
        ));
        assert!(matches!(
            client
                .confirm_home_project_request(
                    "../bad",
                    &ConfirmHomeProjectRequestBody {
                        content: "hello".into(),
                        target_project_id: "p-a".into(),
                        target_epoch: "ep-a".into(),
                        model_selection: None,
                    },
                )
                .await,
            Err(DeskError::InvalidConfig(_))
        ));
        assert!(matches!(
            client
                .confirm_home_project_request(
                    "hb-1",
                    &ConfirmHomeProjectRequestBody {
                        content: "   ".into(),
                        target_project_id: "p-a".into(),
                        target_epoch: "ep-a".into(),
                        model_selection: None,
                    },
                )
                .await,
            Err(DeskError::InvalidConfig(_))
        ));

        let direct = client
            .send_home_project_request(&HomeProjectRequestBody {
                content: "Ship login fix".into(),
                target_project_id: Some("proj-alpha".into()),
                target_epoch: Some("ep-alpha".into()),
                request_id: Some("rq-1".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(matches!(
            direct,
            HomeProjectRequestResponse::DirectRouted {
                ref project_id,
                ref session_id,
                ..
            } if project_id == "proj-alpha" && session_id == "sess-pm-alpha"
        ));

        let ambig = client
            .send_home_project_request(&HomeProjectRequestBody {
                content: "Fix flaky test".into(),
                project_name: Some("dup".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let binding_id = match ambig {
            HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id,
                candidates,
                wakes,
                ..
            } => {
                assert_eq!(wakes, 0);
                assert_eq!(candidates.len(), 2);
                assert_eq!(candidates[0].project_name, "Dup A");
                binding_id
            }
            other => panic!("expected AmbiguousProjectTarget, got {other:?}"),
        };

        let confirmed = client
            .confirm_home_project_request(
                &binding_id,
                &ConfirmHomeProjectRequestBody {
                    content: "Fix flaky test".into(),
                    target_project_id: "p-a".into(),
                    target_epoch: "ep-a".into(),
                    model_selection: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            confirmed,
            HomeProjectRequestResponse::DirectRouted {
                ref project_id,
                ref session_id,
                ..
            } if project_id == "p-a" && session_id == "sess-pm-a"
        ));

        server.await.unwrap();
    }

    #[test]
    fn ws_hello_parses_optional_connection_id_and_preserves_backwards_compat() {
        let with_id: crate::types::WsServerMessage = serde_json::from_value(json!({
            "type": "hello",
            "protocolVersion": 1,
            "serverVersion": "0.1.0",
            "seq": 42,
            "connectionId": "wsc_0123456789abcdef0123456789abcdef"
        }))
        .unwrap();
        assert!(matches!(
            with_id,
            crate::types::WsServerMessage::Hello {
                protocol_version: 1,
                seq: 42,
                connection_id: Some(ref cid),
                ..
            } if cid == "wsc_0123456789abcdef0123456789abcdef"
        ));

        let without_id: crate::types::WsServerMessage = serde_json::from_value(json!({
            "type": "hello",
            "protocolVersion": 1,
            "serverVersion": "0.1.0",
            "seq": 43
        }))
        .unwrap();
        assert!(matches!(
            without_id,
            crate::types::WsServerMessage::Hello {
                protocol_version: 1,
                seq: 43,
                connection_id: None,
                ..
            }
        ));
    }

    #[test]
    fn ws_connection_id_normalizes_redacts_debug_and_respects_revoked_gate() {
        let gate = SessionGate::open();
        let client = DeskClient::new_with_gate(
            DeskConfig::new("http://127.0.0.1:4321", "test-token").unwrap(),
            gate.clone(),
        )
        .unwrap();
        let cloned = client.clone();

        assert!(client.set_ws_connection_id(Some("  wsc_0123456789abcdef0123456789abcdef  ")));
        assert_eq!(
            cloned.ws_connection_id().as_deref(),
            Some("wsc_0123456789abcdef0123456789abcdef")
        );
        let debug_repr = format!("{client:?}");
        assert!(!debug_repr.contains("wsc_0123456789abcdef0123456789abcdef"));

        assert!(!client.set_ws_connection_id(Some("   ")));
        assert_eq!(cloned.ws_connection_id(), None);
        assert!(!client.set_ws_connection_id(Some("wsc_bad\r\nheader")));
        assert_eq!(cloned.ws_connection_id(), None);
        assert!(!client.set_ws_connection_id(Some("wsc_한글")));
        assert_eq!(cloned.ws_connection_id(), None);

        assert!(client.set_ws_connection_id(Some("wsc_fedcba9876543210fedcba9876543210")));
        gate.revoke();
        assert_eq!(client.ws_connection_id(), None);
        assert!(!client.set_ws_connection_id(Some("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")));
    }

    #[tokio::test]
    async fn ws_connection_id_header_attached_on_session_gets_and_stop_and_omitted_when_cleared() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let responses = [
                (
                    "200 OK",
                    json!({
                        "seq": 1,
                        "session": {
                            "id": "parent",
                            "projectId": "p1",
                            "provider": "claude",
                            "role": "agent",
                            "status": "running",
                            "title": "Parent"
                        },
                        "threads": [],
                        "items": []
                    })
                    .to_string(),
                ),
                ("202 Accepted", json!({"status": "requested"}).to_string()),
                (
                    "200 OK",
                    json!({
                        "seq": 2,
                        "session": {
                            "id": "parent",
                            "projectId": "p1",
                            "provider": "claude",
                            "role": "agent",
                            "status": "running",
                            "title": "Parent"
                        },
                        "threads": [],
                        "items": []
                    })
                    .to_string(),
                ),
                ("202 Accepted", json!({"status": "requested"}).to_string()),
                (
                    "401 Unauthorized",
                    json!({"error": "unauthorized"}).to_string(),
                ),
                (
                    "403 Forbidden",
                    json!({"code": "session_archived"}).to_string(),
                ),
                (
                    "403 Forbidden",
                    json!({"error": {"code": "readonly_forbidden"}}).to_string(),
                ),
            ];
            let mut captured = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let req = loop {
                    assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                    let text = String::from_utf8_lossy(&buf);
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let content_len = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if rest.len() >= content_len {
                            break text.into_owned();
                        }
                    }
                };
                captured.push(req);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            captured
        });

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-token").unwrap())
                .unwrap();
        let plan = crate::SubagentStopPlan {
            session_id: "parent".into(),
            item_id: "record".into(),
            control_id: "opaque".into(),
            child_thread_id: "child".into(),
            parent_thread_id: "root".into(),
        };

        let cid = "wsc_0123456789abcdef0123456789abcdef";
        assert!(client.set_ws_connection_id(Some(cid)));
        client.get_session_snapshot("parent", None).await.unwrap();
        client.stop_subagent(&plan).await.unwrap();

        client.clear_ws_connection_id();
        client.get_session_snapshot("parent", None).await.unwrap();
        client.stop_subagent(&plan).await.unwrap();

        assert!(client.set_ws_connection_id(Some(cid)));
        assert!(matches!(
            client.get_session_snapshot("parent", None).await,
            Err(DeskError::HttpStatus { status: 401, .. })
        ));
        assert_eq!(client.ws_connection_id(), None);

        assert!(client.set_ws_connection_id(Some(cid)));
        assert!(matches!(
            client.stop_subagent(&plan).await,
            Err(DeskError::HttpStatus { status: 403, .. })
        ));
        assert_eq!(client.ws_connection_id().as_deref(), Some(cid));

        assert!(matches!(
            client.stop_subagent(&plan).await,
            Err(DeskError::HttpStatus { status: 403, .. })
        ));
        assert_eq!(client.ws_connection_id(), None);

        let captured = server.await.unwrap();
        let header_value = |raw: &str| -> Option<String> {
            let head = raw.split("\r\n\r\n").next()?;
            head.lines().find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case(WS_CONNECTION_ID_HEADER)
                    .then(|| v.trim().to_string())
            })
        };

        assert!(captured[0].starts_with("GET /api/sessions/parent/snapshot HTTP/1.1"));
        assert_eq!(header_value(&captured[0]).as_deref(), Some(cid));

        assert!(captured[1].starts_with("POST /api/sessions/parent/subagents/stop HTTP/1.1"));
        assert_eq!(header_value(&captured[1]).as_deref(), Some(cid));
        let stop_body: serde_json::Value =
            serde_json::from_str(captured[1].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            stop_body,
            json!({"itemId": "record", "controlId": "opaque"})
        );

        assert!(captured[2].starts_with("GET /api/sessions/parent/snapshot HTTP/1.1"));
        assert_eq!(header_value(&captured[2]), None);

        assert!(captured[3].starts_with("POST /api/sessions/parent/subagents/stop HTTP/1.1"));
        assert_eq!(header_value(&captured[3]), None);
    }

    #[tokio::test]
    async fn network_opt_snapshot_etag_304_update_revocation_and_isolation() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        fn snapshot_body(seq: u64, version: &str) -> String {
            json!({
                "seq": seq,
                "serverVersion": version,
                "runner": { "state": "connected" }
            })
            .to_string()
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let responses = vec![
                (
                    "200 OK",
                    vec![("ETag", "\"snap-v1\"")],
                    snapshot_body(10, "v1"),
                ),
                (
                    "304 Not Modified",
                    vec![("ETag", "\"snap-v1\"")],
                    String::new(),
                ),
                (
                    "304 Not Modified",
                    vec![("ETag", "W/\"snap-v1b\"")],
                    String::new(),
                ),
                (
                    "200 OK",
                    vec![("ETag", "\"snap-v2\"")],
                    snapshot_body(11, "v2"),
                ),
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"error": "unauthorized"}).to_string(),
                ),
                (
                    "200 OK",
                    vec![("ETag", "\"snap-v3\"")],
                    snapshot_body(12, "v3"),
                ),
                (
                    "403 Forbidden",
                    vec![],
                    json!({"code": "forbidden"}).to_string(),
                ),
                (
                    "200 OK",
                    vec![("ETag", "\"snap-v4\""), ("Cache-Control", "no-store")],
                    snapshot_body(13, "v4"),
                ),
                (
                    "200 OK",
                    vec![("ETag", "\"snap-v5\"")],
                    snapshot_body(14, "v5"),
                ),
            ];
            let mut captured = Vec::new();
            for (status, extra_headers, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let req = loop {
                    assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                    let text = String::from_utf8_lossy(&buf);
                    if text.contains("\r\n\r\n") {
                        break text.into_owned();
                    }
                };
                captured.push(req);
                let mut reply = format!("HTTP/1.1 {status}\r\n");
                for (name, val) in extra_headers {
                    reply.push_str(&format!("{name}: {val}\r\n"));
                }
                if status != "304 Not Modified" {
                    reply.push_str(&format!(
                        "Content-Type: application/json\r\nContent-Length: {}\r\n",
                        body.len()
                    ));
                }
                reply.push_str("Connection: close\r\n\r\n");
                reply.push_str(&body);
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            captured
        });

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "token-alpha").unwrap())
                .unwrap();

        let s1 = client.get_snapshot().await.unwrap();
        assert_eq!(s1.seq, 10);
        assert_eq!(s1.server_version, "v1");

        let s2 = client.get_snapshot().await.unwrap();
        assert_eq!(s2.seq, 10);
        assert_eq!(s2.server_version, "v1");

        let s3 = client.get_snapshot().await.unwrap();
        assert_eq!(s3.seq, 10);
        assert_eq!(s3.server_version, "v1");

        let s4 = client.get_snapshot().await.unwrap();
        assert_eq!(s4.seq, 11);
        assert_eq!(s4.server_version, "v2");

        assert!(matches!(
            client.get_snapshot().await,
            Err(DeskError::HttpStatus { status: 401, .. })
        ));

        let s5 = client.get_snapshot().await.unwrap();
        assert_eq!(s5.seq, 12);
        assert_eq!(s5.server_version, "v3");

        assert!(matches!(
            client.get_snapshot().await,
            Err(DeskError::HttpStatus { status: 403, .. })
        ));

        let s6 = client.get_snapshot().await.unwrap();
        assert_eq!(s6.seq, 13);
        assert_eq!(s6.server_version, "v4");

        let s7 = client.get_snapshot().await.unwrap();
        assert_eq!(s7.seq, 14);
        assert_eq!(s7.server_version, "v5");

        let captured = server.await.unwrap();
        let header_value = |raw: &str, name: &str| -> Option<String> {
            let head = raw.split("\r\n\r\n").next()?;
            head.lines().find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
            })
        };

        assert_eq!(header_value(&captured[0], "if-none-match"), None);
        assert_eq!(
            header_value(&captured[1], "if-none-match").as_deref(),
            Some("\"snap-v1\"")
        );
        assert_eq!(
            header_value(&captured[2], "if-none-match").as_deref(),
            Some("\"snap-v1\"")
        );
        assert_eq!(
            header_value(&captured[3], "if-none-match").as_deref(),
            Some("W/\"snap-v1b\"")
        );
        assert_eq!(
            header_value(&captured[4], "if-none-match").as_deref(),
            Some("\"snap-v2\"")
        );
        assert_eq!(header_value(&captured[5], "if-none-match"), None);
        assert_eq!(
            header_value(&captured[6], "if-none-match").as_deref(),
            Some("\"snap-v3\"")
        );
        assert_eq!(header_value(&captured[7], "if-none-match"), None);
        assert_eq!(header_value(&captured[8], "if-none-match"), None);

        let cache = SnapshotEtagCache::default();
        let gate = SessionGate::open();
        let key_a = SnapshotCacheKey {
            url: "http://127.0.0.1:10001/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-a".to_string()),
            connection_cycle: 0,
        };
        let key_b_url = SnapshotCacheKey {
            url: "http://127.0.0.1:10002/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-a".to_string()),
            connection_cycle: 0,
        };
        let key_b_auth = SnapshotCacheKey {
            url: "http://127.0.0.1:10001/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-b".to_string()),
            connection_cycle: 0,
        };
        let key_b_cycle = SnapshotCacheKey {
            url: "http://127.0.0.1:10001/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-a".to_string()),
            connection_cycle: 1,
        };
        let sample_snap: Snapshot = serde_json::from_str(&snapshot_body(42, "iso")).unwrap();
        let (cache_gen, _) = cache.lookup(&key_a, &gate);
        cache.store(
            key_a.clone(),
            "\"iso-1\"".to_string(),
            sample_snap,
            cache_gen,
            &gate,
        );
        assert_eq!(cache.lookup(&key_a, &gate).1.as_deref(), Some("\"iso-1\""));
        assert_eq!(cache.lookup(&key_b_url, &gate).1, None);
        assert_eq!(cache.lookup(&key_b_auth, &gate).1, None);
        assert_eq!(cache.lookup(&key_b_cycle, &gate).1, None);

        assert!(!format!("{cache:?}").contains("token-a"));
        assert!(!format!("{cache:?}").contains("iso-1"));

        let other_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other_addr = other_listener.local_addr().unwrap();
        let other_server = tokio::spawn(async move {
            let (mut stream, _) = other_listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let req = loop {
                assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                let text = String::from_utf8_lossy(&buf);
                if text.contains("\r\n\r\n") {
                    break text.into_owned();
                }
            };
            let body = snapshot_body(99, "other");
            let reply = format!(
                "HTTP/1.1 200 OK\r\nETag: \"other-v1\"\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
            req
        });
        let other_client =
            DeskClient::new(DeskConfig::new(format!("http://{other_addr}"), "token-beta").unwrap())
                .unwrap();
        let other_snap = other_client.get_snapshot().await.unwrap();
        assert_eq!(other_snap.seq, 99);
        let other_req = other_server.await.unwrap();
        assert_eq!(header_value(&other_req, "if-none-match"), None);
    }

    #[tokio::test]
    async fn network_opt_snapshot_concurrent_304_keeps_newer_etag_and_snapshot() {
        let gate = SessionGate::open();
        let cache = SnapshotEtagCache::default();
        let key = SnapshotCacheKey {
            url: "http://127.0.0.1:10001/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-a".to_string()),
            connection_cycle: 0,
        };
        let v1: Snapshot = serde_json::from_value(json!({
            "seq": 1,
            "serverVersion": "v1",
            "runner": { "state": "connected" }
        }))
        .unwrap();
        let v2: Snapshot = serde_json::from_value(json!({
            "seq": 2,
            "serverVersion": "v2",
            "runner": { "state": "connected" }
        }))
        .unwrap();

        let (start_gen, _) = cache.lookup(&key, &gate);
        cache.store(key.clone(), "\"v1\"".to_string(), v1, start_gen, &gate);
        let (req_gen, sent_etag) = cache.lookup(&key, &gate);
        assert_eq!(sent_etag.as_deref(), Some("\"v1\""));

        cache.store(key.clone(), "\"v2\"".to_string(), v2, req_gen, &gate);

        let returned = cache
            .take_on_not_modified(
                &key,
                sent_etag.as_deref().unwrap(),
                Some("\"v1-stale\"".to_string()),
                false,
                req_gen,
                &gate,
            )
            .expect("returns newer snapshot");
        assert_eq!(returned.seq, 2);
        assert_eq!(returned.server_version, "v2");
        assert_eq!(cache.lookup(&key, &gate).1.as_deref(), Some("\"v2\""));

        let returned_no_store = cache
            .take_on_not_modified(
                &key,
                sent_etag.as_deref().unwrap(),
                None,
                true,
                req_gen,
                &gate,
            )
            .expect("returns newer snapshot without evicting on stale no-store 304");
        assert_eq!(returned_no_store.seq, 2);
        assert_eq!(cache.lookup(&key, &gate).1.as_deref(), Some("\"v2\""));
    }

    #[tokio::test]
    async fn network_opt_snapshot_truncated_401_and_403_wipe_cache_immediately() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        fn snapshot_body(seq: u64, version: &str) -> String {
            json!({
                "seq": seq,
                "serverVersion": version,
                "runner": { "state": "connected" }
            })
            .to_string()
        }

        let header_value = |raw: &str, name: &str| -> Option<String> {
            let head = raw.split("\r\n\r\n").next()?;
            head.lines().find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
            })
        };

        for (status, etag_a, etag_b) in [
            ("401 Unauthorized", "\"s1\"", "\"s2\""),
            ("403 Forbidden", "\"s3\"", "\"s4\""),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let replies = vec![
                    format!(
                        "HTTP/1.1 200 OK\r\nETag: {etag_a}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        snapshot_body(1, "a").len(),
                        snapshot_body(1, "a")
                    ),
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{{"
                    ),
                    format!(
                        "HTTP/1.1 200 OK\r\nETag: {etag_b}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        snapshot_body(2, "b").len(),
                        snapshot_body(2, "b")
                    ),
                ];
                let mut captured = Vec::new();
                for reply in replies {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut buf = Vec::new();
                    let req = loop {
                        assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                        let text = String::from_utf8_lossy(&buf);
                        if text.contains("\r\n\r\n") {
                            break text.into_owned();
                        }
                    };
                    captured.push(req);
                    stream.write_all(reply.as_bytes()).await.unwrap();
                    let _ = stream.shutdown().await;
                }
                captured
            });

            let client =
                DeskClient::new(DeskConfig::new(format!("http://{addr}"), "token-trunc").unwrap())
                    .unwrap();
            assert_eq!(client.get_snapshot().await.unwrap().seq, 1);
            assert!(matches!(
                client.get_snapshot().await,
                Err(DeskError::Transport(_))
            ));
            assert_eq!(
                client
                    .snapshot_etag_cache
                    .0
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .entries
                    .len(),
                0
            );
            assert_eq!(client.get_snapshot().await.unwrap().seq, 2);

            let captured = server.await.unwrap();
            assert_eq!(header_value(&captured[0], "if-none-match"), None);
            assert_eq!(
                header_value(&captured[1], "if-none-match").as_deref(),
                Some(etag_a)
            );
            assert_eq!(header_value(&captured[2], "if-none-match"), None);
        }
    }

    #[tokio::test]
    async fn network_opt_snapshot_gate_revoke_and_cycle_invalidate_cache_and_block_store() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio::sync::Notify;

        fn snapshot_body(seq: u64, version: &str) -> String {
            json!({
                "seq": seq,
                "serverVersion": version,
                "runner": { "state": "connected" }
            })
            .to_string()
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let in_flight_started = Arc::new(Notify::new());
        let release_in_flight = Arc::new(Notify::new());
        let started_srv = in_flight_started.clone();
        let release_srv = release_in_flight.clone();
        let server = tokio::spawn(async move {
            for (idx, (seq, etag)) in [(1, "\"r1\""), (2, "\"r2\"")].into_iter().enumerate() {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                loop {
                    assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                    if String::from_utf8_lossy(&buf).contains("\r\n\r\n") {
                        break;
                    }
                }
                if idx == 1 {
                    started_srv.notify_one();
                    release_srv.notified().await;
                }
                let body = snapshot_body(seq, "rev");
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });

        let gate = SessionGate::open();
        let client = DeskClient::new_with_gate(
            DeskConfig::new(format!("http://{addr}"), "token-rev").unwrap(),
            gate.clone(),
        )
        .unwrap();
        assert_eq!(client.get_snapshot().await.unwrap().seq, 1);
        assert_eq!(
            client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            1
        );

        let client_inflight = client.clone();
        let inflight = tokio::spawn(async move { client_inflight.get_snapshot().await });
        in_flight_started.notified().await;
        gate.revoke();
        assert_eq!(
            client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            0
        );
        release_in_flight.notify_one();
        assert!(matches!(
            inflight.await.unwrap(),
            Err(DeskError::SessionRevoked)
        ));
        assert_eq!(
            client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            0
        );
        let stale_key = SnapshotCacheKey {
            url: format!("http://{addr}/api/snapshot"),
            credential: AuthCredential::InstallToken("token-rev".to_string()),
            connection_cycle: gate.connection_cycle(),
        };
        let sample: Snapshot = serde_json::from_str(&snapshot_body(99, "stale")).unwrap();
        client.snapshot_etag_cache.store(
            stale_key.clone(),
            "\"late\"".to_string(),
            sample.clone(),
            0,
            &gate,
        );
        assert_eq!(
            client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            0
        );
        assert!(matches!(
            client.get_snapshot().await,
            Err(DeskError::SessionRevoked)
        ));
        server.await.unwrap();

        let cycle_gate = SessionGate::open();
        let cycle_client = DeskClient::new_with_gate(
            DeskConfig::new("http://127.0.0.1:10009", "token-cyc").unwrap(),
            cycle_gate.clone(),
        )
        .unwrap();
        let cycle_key = SnapshotCacheKey {
            url: "http://127.0.0.1:10009/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-cyc".to_string()),
            connection_cycle: 0,
        };
        let (cycle_gen, _) = cycle_client
            .snapshot_etag_cache
            .lookup(&cycle_key, &cycle_gate);
        cycle_client.snapshot_etag_cache.store(
            cycle_key.clone(),
            "\"c0\"".to_string(),
            sample.clone(),
            cycle_gen,
            &cycle_gate,
        );
        assert_eq!(
            cycle_client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            1
        );
        cycle_gate.advance_connection_cycle();
        assert_eq!(
            cycle_client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            0
        );
        cycle_client.snapshot_etag_cache.store(
            cycle_key,
            "\"c0-late\"".to_string(),
            sample,
            cycle_gen,
            &cycle_gate,
        );
        assert_eq!(
            cycle_client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn network_opt_snapshot_midflight_wipe_on_304_retries_once_without_etag() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio::sync::Notify;

        fn snapshot_body(seq: u64, version: &str) -> String {
            json!({
                "seq": seq,
                "serverVersion": version,
                "runner": { "state": "connected" }
            })
            .to_string()
        }

        let header_value = |raw: &str, name: &str| -> Option<String> {
            let head = raw.split("\r\n\r\n").next()?;
            head.lines().find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
            })
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let second_started = Arc::new(Notify::new());
        let release_second = Arc::new(Notify::new());
        let started_srv = second_started.clone();
        let release_srv = release_second.clone();
        let server = tokio::spawn(async move {
            let replies = vec![
                format!(
                    "HTTP/1.1 200 OK\r\nETag: \"w1\"\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    snapshot_body(10, "w1").len(),
                    snapshot_body(10, "w1")
                ),
                "HTTP/1.1 304 Not Modified\r\nETag: \"w1\"\r\nConnection: close\r\n\r\n"
                    .to_string(),
                format!(
                    "HTTP/1.1 200 OK\r\nETag: \"w2\"\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    snapshot_body(11, "w2").len(),
                    snapshot_body(11, "w2")
                ),
            ];
            let mut captured = Vec::new();
            for (idx, reply) in replies.into_iter().enumerate() {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let req = loop {
                    assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                    let text = String::from_utf8_lossy(&buf);
                    if text.contains("\r\n\r\n") {
                        break text.into_owned();
                    }
                };
                captured.push(req);
                if idx == 1 {
                    started_srv.notify_one();
                    release_srv.notified().await;
                }
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            captured
        });

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "token-wipe").unwrap())
                .unwrap();
        assert_eq!(client.get_snapshot().await.unwrap().seq, 10);

        let client_req = client.clone();
        let req_task = tokio::spawn(async move { client_req.get_snapshot().await });
        second_started.notified().await;
        client.clear_snapshot_cache();
        release_second.notify_one();

        let snap = req_task.await.unwrap().unwrap();
        assert_eq!(snap.seq, 11);
        assert_eq!(snap.server_version, "w2");

        let captured = server.await.unwrap();
        assert_eq!(header_value(&captured[0], "if-none-match"), None);
        assert_eq!(
            header_value(&captured[1], "if-none-match").as_deref(),
            Some("\"w1\"")
        );
        assert_eq!(header_value(&captured[2], "if-none-match"), None);
    }

    #[tokio::test]
    async fn network_opt_stale_cycle_401_and_403_do_not_wipe_new_cycle_state() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio::sync::Notify;

        let sample: Snapshot = serde_json::from_value(json!({
            "seq": 42,
            "serverVersion": "next-cycle",
            "runner": { "state": "connected" }
        }))
        .unwrap();

        for (status_code, reason) in [(401u16, "Unauthorized"), (403u16, "Forbidden")] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let started = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let started_srv = started.clone();
            let release_srv = release.clone();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                loop {
                    assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
                    if String::from_utf8_lossy(&buf).contains("\r\n\r\n") {
                        break;
                    }
                }
                started_srv.notify_one();
                release_srv.notified().await;
                let reply = format!(
                    "HTTP/1.1 {status_code} {reason}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            });

            let gate = SessionGate::open();
            let client = DeskClient::new_with_gate(
                DeskConfig::new(format!("http://{addr}"), "token-stale-auth").unwrap(),
                gate.clone(),
            )
            .unwrap();
            assert!(client.set_ws_connection_id(Some("ws-old-cycle")));

            let client_req = client.clone();
            let stale_req = tokio::spawn(async move { client_req.get_snapshot().await });
            started.notified().await;

            gate.advance_connection_cycle();
            assert!(client.set_ws_connection_id(Some("ws-new-cycle")));
            let new_key = SnapshotCacheKey {
                url: format!("http://{addr}/api/snapshot"),
                credential: AuthCredential::InstallToken("token-stale-auth".to_string()),
                connection_cycle: gate.connection_cycle(),
            };
            let (new_gen, _) = client.snapshot_etag_cache.lookup(&new_key, &gate);
            client.snapshot_etag_cache.store(
                new_key.clone(),
                "\"cycle-next\"".to_string(),
                sample.clone(),
                new_gen,
                &gate,
            );

            release.notify_one();
            let err = stale_req.await.unwrap().unwrap_err();
            assert!(
                matches!(err, DeskError::HttpStatus { status, .. } if status == status_code),
                "expected HTTP {status_code}, got {err:?}"
            );
            assert_eq!(client.ws_connection_id().as_deref(), Some("ws-new-cycle"));
            assert_eq!(
                client
                    .snapshot_etag_cache
                    .lookup(&new_key, &gate)
                    .1
                    .as_deref(),
                Some("\"cycle-next\"")
            );
            assert_eq!(
                client
                    .snapshot_etag_cache
                    .0
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .entries
                    .len(),
                1
            );
            server.await.unwrap();
        }
    }

    #[test]
    fn network_opt_clear_for_cycle_is_atomic_across_ws_id_and_cache() {
        let gate = SessionGate::open();
        let client = DeskClient::new_with_gate(
            DeskConfig::new("http://127.0.0.1:10011", "token-cycle-atomic").unwrap(),
            gate.clone(),
        )
        .unwrap();
        let sample: Snapshot = serde_json::from_value(json!({
            "seq": 7,
            "serverVersion": "atomic",
            "runner": { "state": "connected" }
        }))
        .unwrap();

        assert!(client.set_ws_connection_id(Some("ws-c0")));
        let key_c0 = SnapshotCacheKey {
            url: "http://127.0.0.1:10011/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-cycle-atomic".to_string()),
            connection_cycle: 0,
        };
        let key_c1 = SnapshotCacheKey {
            url: "http://127.0.0.1:10011/api/snapshot".to_string(),
            credential: AuthCredential::InstallToken("token-cycle-atomic".to_string()),
            connection_cycle: 1,
        };

        gate.advance_connection_cycle();
        assert!(client.set_ws_connection_id(Some("ws-c1")));
        let (gen_before, _) = client.snapshot_etag_cache.lookup(&key_c1, &gate);
        client.snapshot_etag_cache.store(
            key_c1.clone(),
            "\"etag-c1\"".to_string(),
            sample.clone(),
            gen_before,
            &gate,
        );
        client
            .snapshot_etag_cache
            .0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .push(CachedSnapshotEntry {
                key: key_c0.clone(),
                etag: "\"etag-c0\"".to_string(),
                snapshot: sample,
            });

        client.clear_ws_connection_id_for_cycle(0);
        assert_eq!(client.ws_connection_id().as_deref(), Some("ws-c1"));
        {
            let guard = client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner());
            assert_eq!(guard.generation, gen_before);
            assert_eq!(guard.entries.len(), 1);
            assert!(guard.entries[0].key == key_c1);
        }

        client.clear_ws_connection_id_for_cycle(1);
        assert_eq!(client.ws_connection_id(), None);
        {
            let guard = client
                .snapshot_etag_cache
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner());
            assert_eq!(guard.generation, gen_before.wrapping_add(1));
            assert!(guard.entries.is_empty());
        }
    }

    #[test]
    fn ws_connection_id_rejects_stale_cycle_and_revoked_gate_inside_slot() {
        let gate = SessionGate::open();
        let client = DeskClient::new_with_gate(
            DeskConfig::new("http://127.0.0.1:10012", "token-ws-slot-cycle").unwrap(),
            gate.clone(),
        )
        .unwrap();

        assert!(client.set_ws_connection_id(Some("ws-c0")));
        assert_eq!(client.ws_connection_id().as_deref(), Some("ws-c0"));

        gate.advance_connection_cycle();
        assert_eq!(client.ws_connection_id(), None);

        client.clear_ws_connection_id_for_cycle(1);
        assert_eq!(client.ws_connection_id(), None);
        assert!(
            client
                .ws_connection_id
                .0
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
        );

        assert!(client.set_ws_connection_id(Some("ws-c1")));
        assert_eq!(client.ws_connection_id().as_deref(), Some("ws-c1"));
        gate.revoke();
        assert_eq!(client.ws_connection_id(), None);
    }

    #[test]
    fn network_opt_dropping_desk_clients_unregisters_gate_listeners() {
        let gate = SessionGate::open();
        let config = DeskConfig::new("http://127.0.0.1:10010", "token-raii").unwrap();
        let clients: Vec<_> = (0..12)
            .map(|_| DeskClient::new_with_gate(config.clone(), gate.clone()).unwrap())
            .collect();
        assert_eq!(gate.invalidate_listener_count(), 12);
        let cloned = clients[0].clone();
        drop(clients);
        assert_eq!(gate.invalidate_listener_count(), 1);
        drop(cloned);
        assert_eq!(gate.invalidate_listener_count(), 0);
    }

    #[test]
    fn session_flow_response_decodes_object_and_array_payloads() {
        let o1_fixture = parse_session_flow_value(json!({
            "sessionId": "sess-42",
            "editable": true,
            "steps": [
                {
                    "id": "step-1",
                    "label": "Approve plan",
                    "status": "waiting_human",
                    "ownerKind": "human",
                    "ownerName": "나",
                    "providerId": null
                },
                {
                    "id": "step-2",
                    "label": "Implement",
                    "status": "active",
                    "ownerKind": "provider",
                    "ownerName": "claude",
                    "providerId": "claude"
                },
                {
                    "id": "step-3",
                    "label": "Verify",
                    "status": "done",
                    "ownerKind": "bot",
                    "ownerName": "QA봇",
                    "providerId": null
                }
            ]
        }))
        .unwrap();
        assert_eq!(o1_fixture.session_id, "sess-42");
        assert!(o1_fixture.editable);
        assert_eq!(o1_fixture.steps.len(), 3);
        assert_eq!(o1_fixture.steps[0].id, "step-1");
        assert_eq!(o1_fixture.steps[0].label, "Approve plan");
        assert_eq!(o1_fixture.steps[0].status, "waiting_human");
        assert_eq!(o1_fixture.steps[0].owner_kind, "human");
        assert_eq!(o1_fixture.steps[0].owner_name, "나");
        assert_eq!(o1_fixture.steps[0].provider_id, None);
        assert_eq!(o1_fixture.steps[1].status, "active");
        assert_eq!(o1_fixture.steps[1].owner_kind, "provider");
        assert_eq!(o1_fixture.steps[1].owner_name, "claude");
        assert_eq!(o1_fixture.steps[1].provider_id.as_deref(), Some("claude"));
        assert_eq!(o1_fixture.steps[2].owner_kind, "bot");
        assert_eq!(o1_fixture.steps[2].owner_name, "QA봇");

        let legacy_object = parse_session_flow_value(json!({
            "steps": [
                { "label": "Plan", "owner": "Planner", "status": "done" },
                { "label": "Build", "owner": "Coder", "status": "running" }
            ]
        }))
        .unwrap();
        assert_eq!(legacy_object.steps.len(), 2);
        assert_eq!(legacy_object.steps[0].owner_name, "Planner");
        assert_eq!(legacy_object.steps[1].status, "running");

        let array = parse_session_flow_value(json!([
            { "label": "Review", "owner": "QA", "status": "waiting" }
        ]))
        .unwrap();
        assert_eq!(array.steps.len(), 1);
        assert_eq!(array.steps[0].owner_name, "QA");

        let empty = parse_session_flow_value(json!({})).unwrap();
        assert!(empty.steps.is_empty());
        assert!(!empty.editable);
    }

    #[test]
    fn session_artifact_record_decodes_server_turn_artifact_shape() {
        let artifact: SessionArtifactRecord = serde_json::from_value(json!({
            "id": "art-1",
            "kind": "file",
            "name": "report.md",
            "mediaType": "text/markdown",
            "path": "artifacts/report.md",
            "sizeBytes": 1024,
            "sha256": null,
            "projectId": "p1",
            "sessionId": "s1",
            "threadId": "t1",
            "itemId": "i1",
            "createdAt": "2026-12-29T00:00:00Z",
            "isExecutable": false
        }))
        .unwrap();
        assert_eq!(artifact.id, "art-1");
        assert_eq!(artifact.name, "report.md");
        assert_eq!(artifact.size_bytes, 1024);
        assert!(!artifact.is_executable);
        assert_eq!(artifact.session_id.as_deref(), Some("s1"));
    }

    #[test]
    fn session_github_response_counts_linked_issue_and_pr() {
        let none: SessionGithubResponse = serde_json::from_value(json!({
            "connection": { "connected": true, "login": "octo" },
            "issue": null,
            "pr": null
        }))
        .unwrap();
        assert_eq!(none.linked_count(), 0);

        let both: SessionGithubResponse = serde_json::from_value(json!({
            "connection": { "connected": true, "login": "octo" },
            "issue": { "number": 42, "url": "https://github.com/org/repo/issues/42", "title": "Fix overview" },
            "pr": {
                "projectId": "p1",
                "number": 43,
                "title": "Wire overview",
                "state": "open",
                "url": "https://github.com/org/repo/pull/43",
                "headBranch": "feat/overview",
                "baseBranch": "main"
            }
        }))
        .unwrap();
        assert_eq!(both.linked_count(), 2);
        assert_eq!(both.issue.as_ref().map(|i| i.number), Some(42));
        assert_eq!(both.pr.as_ref().map(|p| p.number), Some(43));
    }

    #[tokio::test]
    async fn overview_client_endpoints_request_expected_paths_and_handle_flow_404() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                ("404 Not Found", r#"{"error":"not_found"}"#),
                (
                    "200 OK",
                    r#"[{"id":"art-1","kind":"file","name":"out.txt","mediaType":"text/plain","path":"out.txt","sizeBytes":12,"createdAt":"2026-12-29T00:00:00Z","isExecutable":false}]"#,
                ),
                (
                    "200 OK",
                    r#"{"connection":{"connected":true},"issue":{"number":7,"url":"https://github.com/a/b/issues/7"},"pr":null}"#,
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let line = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                requests.push(line);
                let resp = format!(
                    "HTTP/1.1 {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    reply.0,
                    reply.1.len(),
                    reply.1
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
            requests
        });

        let config = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(config).unwrap();

        assert_eq!(client.get_session_flow("sess-1").await.unwrap(), None);
        let artifacts = client.list_session_artifacts("sess-1").await.unwrap();
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].id, "art-1");
        let gh = client.get_session_github("sess-1").await.unwrap();
        assert_eq!(gh.linked_count(), 1);

        let requests = server.await.unwrap();
        assert!(requests[0].starts_with("GET /api/sessions/sess-1/flow "));
        assert!(requests[1].starts_with("GET /api/artifacts?sessionId=sess-1&origin=turn "));
        assert!(requests[2].starts_with("GET /api/sessions/sess-1/github "));
    }

    #[tokio::test]
    async fn session_html_preview_fetches_verifies_identity_and_rejects_bad_payloads() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let html_id = format!("tres-{}", "a".repeat(64));
        let ok_body = json!({
            "artifactId": html_id,
            "sessionId": "sess-1",
            "itemId": "item-1",
            "title": "summary.html",
            "rawSource": "<h1>요약</h1><script>alert(1)</script>",
            "htmlPreview": {
                "schema": crate::bot_pages::HTML_PREVIEW_SCHEMA,
                "supported": true,
                "nodes": [{ "kind": "heading", "level": 1, "text": "요약" }],
                "strippedCount": 1,
                "truncated": false
            }
        });
        let wrong_item = json!({
            "artifactId": html_id,
            "sessionId": "sess-1",
            "itemId": "item-other",
            "title": "summary.html",
            "rawSource": "<p>x</p>",
            "htmlPreview": {
                "schema": crate::bot_pages::HTML_PREVIEW_SCHEMA,
                "supported": true,
                "nodes": [],
                "strippedCount": 0
            }
        });
        let wrong_schema = json!({
            "artifactId": html_id,
            "sessionId": "sess-1",
            "itemId": "item-1",
            "title": "summary.html",
            "rawSource": "<p>x</p>",
            "htmlPreview": {
                "schema": "afdesk.inline-report/1",
                "supported": true,
                "nodes": [],
                "strippedCount": 0
            }
        });
        let responses = vec![
            ("200 OK", ok_body.to_string()),
            ("200 OK", wrong_item.to_string()),
            ("200 OK", wrong_schema.to_string()),
            (
                "413 Payload Too Large",
                json!({ "error": "preview_too_large" }).to_string(),
            ),
        ];

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                requests.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let resp = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncache-control: no-store\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            requests
        });

        let config = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(config).unwrap();

        assert!(
            client
                .get_artifact_html_preview("att-forged", "sess-1", "item-1")
                .await
                .is_err()
        );

        let preview = client
            .get_artifact_html_preview(&html_id, "sess-1", "item-1")
            .await
            .unwrap();
        assert_eq!(preview.title, "summary.html");
        assert_eq!(preview.html_preview.stripped_count, 1);

        assert!(matches!(
            client
                .get_artifact_html_preview(&html_id, "sess-1", "item-1")
                .await,
            Err(DeskError::Protocol(_))
        ));
        assert!(matches!(
            client
                .get_artifact_html_preview(&html_id, "sess-1", "item-1")
                .await,
            Err(DeskError::Protocol(_))
        ));
        assert!(matches!(
            client
                .get_artifact_html_preview(&html_id, "sess-1", "item-1")
                .await,
            Err(DeskError::HttpStatus { status: 413, .. })
        ));

        let requests = server.await.unwrap();
        assert!(requests[0].starts_with(&format!(
            "GET /api/artifacts/{html_id}?view=html-preview&sessionId=sess-1&itemId=item-1 "
        )));
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("cache-control: no-store")
        );
    }

    const GZIPPED_ITEMS: [u8; 43] = [
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 202, 44, 73, 205, 45, 86, 178, 138, 86, 202,
        207, 75, 85, 210, 81, 42, 41, 207, 87, 138, 173, 5, 0, 52, 145, 20, 157, 23, 0, 0, 0,
    ];
    const GZIPPED_TOKEN_REVOKED: [u8; 42] = [
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 74, 206, 79, 73, 85, 178, 82, 42, 201, 207, 78,
        205, 139, 47, 74, 45, 3, 210, 41, 74, 181, 0, 235, 27, 240, 147, 24, 0, 0, 0,
    ];
    const GZIPPED_ZEROS_START: [u8; 25] = [
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 237, 193, 49, 1, 0, 0, 0, 194, 160, 245, 79, 109, 12,
        31, 160,
    ];

    async fn serve_replies(
        replies: Vec<(u16, bool, Vec<u8>)>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, gzipped, body) in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                requests.push(String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase());
                let encoding = if gzipped {
                    "Content-Encoding: gzip\r\n"
                } else {
                    ""
                };
                let head = format!(
                    "HTTP/1.1 {status} Reply\r\nContent-Type: application/json\r\n{encoding}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).await.unwrap();
                let _ = stream.write_all(&body).await;
            }
            requests
        });
        (base_url, server)
    }

    fn remote_attach_client(base_url: &str) -> DeskClient {
        let config = DeskConfig::new_remote_attach(
            base_url,
            "attach=test-cookie".to_string(),
            base_url.to_string(),
        )
        .unwrap();
        DeskClient::new(config).unwrap()
    }

    #[tokio::test]
    async fn only_remote_attach_requests_ask_for_gzip() {
        let plain = || (200, false, br#"{"items":["one","two"]}"#.to_vec());
        let (base_url, server) = serve_replies(vec![
            (200, true, GZIPPED_ITEMS.to_vec()),
            plain(),
            plain(),
            plain(),
            plain(),
            plain(),
        ])
        .await;
        let expected = json!({ "items": ["one", "two"] });

        let remote = remote_attach_client(&base_url);
        let decoded: serde_json::Value = remote.get_json("api/items").await.unwrap();
        assert_eq!(decoded, expected);

        let local = DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
        let plain_reply: serde_json::Value = local.get_json("api/items").await.unwrap();
        assert_eq!(plain_reply, expected);

        let _ = DeskClient::probe_health(&base_url).await;
        let _ = remote.health().await;
        remote
            .authorized_stream_request(Method::GET, remote.config().http_url("api/stream").unwrap())
            .unwrap()
            .send()
            .await
            .unwrap();
        let exchange = crate::auth::DeviceExchangeRequest {
            code: "one-time".to_string(),
            device_label: "mac".to_string(),
            instance_id: "inst-1".to_string(),
        };
        let _ = DeskClient::exchange_device_code(&base_url, &base_url, &exchange).await;

        let requests = server.await.unwrap();
        for (request, (line, asks)) in requests.iter().zip([
            ("get /api/items ", true),
            ("get /api/items ", false),
            ("get /api/health ", false),
            ("get /api/health ", false),
            ("get /api/stream ", false),
            ("post /api/auth/device/exchange ", false),
        ]) {
            assert!(request.starts_with(line), "{request}");
            assert_eq!(request.contains("\r\naccept-encoding: gzip\r\n"), asks);
            assert_eq!(request.contains("accept-encoding"), asks, "{request}");
        }
    }

    #[tokio::test]
    async fn gzipped_replies_keep_the_size_cap_and_the_auth_loss_wipe() {
        use crate::file_viewer::{FileViewerClientError, MAX_TEXT_PREVIEW_BYTES};

        let mut zeros = GZIPPED_ZEROS_START.to_vec();
        zeros.resize(4096, 0);
        assert!((zeros.len() as u64) < MAX_TEXT_PREVIEW_BYTES);
        let (base_url, server) = serve_replies(vec![
            (200, true, zeros),
            (403, true, GZIPPED_TOKEN_REVOKED.to_vec()),
        ])
        .await;
        let remote = remote_attach_client(&base_url);

        assert_eq!(
            remote.file_viewer_meta("proj-1", "a.txt").await,
            Err(FileViewerClientError::TooLarge {
                max_bytes: MAX_TEXT_PREVIEW_BYTES
            })
        );

        assert!(remote.set_ws_connection_id(Some("conn-1")));
        let revoked = remote.get_json::<serde_json::Value>("api/items").await;
        assert!(matches!(
            revoked,
            Err(DeskError::HttpStatus { status: 403, message }) if message == r#"{"code":"token_revoked"}"#
        ));
        assert_eq!(remote.ws_connection_id(), None);
        server.await.unwrap();
    }
}
