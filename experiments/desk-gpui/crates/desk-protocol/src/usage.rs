pub use af_protocol::{
    AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow, QuotaOrigin, QuotaScope,
    SessionCompactionPolicySummary, SessionContextUsageSummary,
};
use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::search::SnippetPart;

fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn default_true() -> bool {
    true
}

fn default_warn_percent() -> i64 {
    80
}

fn default_rate_limit_warn_percent() -> i64 {
    85
}

fn default_period_daily() -> String {
    "daily".to_string()
}

fn validate_path_id<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || matches!(trimmed, "." | "..")
    {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a valid non-empty identifier"
        )));
    }
    Ok(trimmed)
}

/// Query parameters accepted by `GET /api/search/transcripts` on the Desk server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerTranscriptSearchQuery {
    pub q: String,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub include_archived: Option<bool>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

impl ServerTranscriptSearchQuery {
    /// Creates a transcript search query with default optional filters.
    pub fn new(q: impl Into<String>) -> Self {
        Self {
            q: q.into(),
            ..Self::default()
        }
    }

    /// Validates search query bounds before sending `GET /api/search/transcripts`.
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
        if let Some(session_id) = self
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("sessionId", session_id);
        }
        if let Some(include_archived) = self.include_archived {
            pairs.append_pair(
                "includeArchived",
                if include_archived { "true" } else { "false" },
            );
        }
        if let Some(limit) = self.limit {
            pairs.append_pair("limit", &limit.to_string());
        }
        if let Some(cursor) = self
            .cursor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("cursor", cursor);
        }
        Ok(())
    }
}

/// Splits `snippet` into highlighted and plain [`SnippetPart`] slices around case-insensitive `query` matches.
pub fn highlight_snippet_parts(snippet: &str, query: &str) -> Vec<SnippetPart> {
    if snippet.is_empty() {
        return Vec::new();
    }
    let needle_chars: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    if needle_chars.is_empty() {
        return vec![SnippetPart {
            text: snippet.to_string(),
            is_match: false,
        }];
    }

    let boundaries: Vec<usize> = snippet.char_indices().map(|(idx, _)| idx).collect();
    let mut parts = Vec::new();
    let mut plain_start = 0usize;
    let mut char_pos = 0usize;

    while char_pos < boundaries.len() {
        if let Some(match_end_byte) =
            match_case_folded_prefix(snippet, &boundaries, char_pos, &needle_chars)
        {
            let match_start_byte = boundaries[char_pos];
            if match_start_byte > plain_start {
                parts.push(SnippetPart {
                    text: snippet[plain_start..match_start_byte].to_string(),
                    is_match: false,
                });
            }
            parts.push(SnippetPart {
                text: snippet[match_start_byte..match_end_byte].to_string(),
                is_match: true,
            });
            plain_start = match_end_byte;
            while char_pos < boundaries.len() && boundaries[char_pos] < match_end_byte {
                char_pos += 1;
            }
        } else {
            char_pos += 1;
        }
    }

    if plain_start < snippet.len() {
        parts.push(SnippetPart {
            text: snippet[plain_start..].to_string(),
            is_match: false,
        });
    }
    parts
}

fn match_case_folded_prefix(
    snippet: &str,
    boundaries: &[usize],
    start_char_pos: usize,
    needle_chars: &[char],
) -> Option<usize> {
    let mut char_idx = start_char_pos;
    let mut needle_idx = 0usize;
    while needle_idx < needle_chars.len() {
        let byte_start = *boundaries.get(char_idx)?;
        let ch = snippet[byte_start..].chars().next()?;
        for lower_ch in ch.to_lowercase() {
            if needle_chars.get(needle_idx) != Some(&lower_ch) {
                return None;
            }
            needle_idx += 1;
            if needle_idx == needle_chars.len() {
                return Some(byte_start + ch.len_utf8());
            }
        }
        char_idx += 1;
    }
    None
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum SnippetWire {
    Text(String),
    Parts(Vec<SnippetPart>),
}

impl Default for SnippetWire {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerTranscriptSearchHitWire {
    #[serde(default, deserialize_with = "null_to_default")]
    session_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    thread_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    item_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    anchor_item_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    kind: String,
    #[serde(default)]
    tool_kind: Option<String>,
    #[serde(default)]
    snippet: SnippetWire,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    ts: Option<String>,
}

/// Single matched transcript item returned by `GET /api/search/transcripts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTranscriptSearchHit {
    pub session_id: String,
    pub thread_id: String,
    pub item_id: String,
    pub anchor_item_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_kind: Option<String>,
    pub snippet: String,
    #[serde(skip_serializing)]
    pub snippet_parts: Vec<SnippetPart>,
    pub created_at: String,
}

impl<'de> Deserialize<'de> for ServerTranscriptSearchHit {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ServerTranscriptSearchHitWire::deserialize(deserializer)?;
        let (snippet, snippet_parts) = match wire.snippet {
            SnippetWire::Text(text) => (text, Vec::new()),
            SnippetWire::Parts(parts) => {
                let combined: String = parts.iter().map(|p| p.text.as_str()).collect();
                (combined, parts)
            }
        };
        let created_at = wire.created_at.or(wire.ts).unwrap_or_default();
        Ok(Self {
            session_id: wire.session_id,
            thread_id: wire.thread_id,
            item_id: wire.item_id,
            anchor_item_id: wire.anchor_item_id,
            kind: wire.kind,
            tool_kind: wire.tool_kind,
            snippet,
            snippet_parts,
            created_at,
        })
    }
}

/// Response payload from `GET /api/search/transcripts` matching the Desk server schema.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTranscriptSearchResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    pub query: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hits: Vec<ServerTranscriptSearchHit>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

impl ServerTranscriptSearchResponse {
    /// Populates `snippet_parts` for any plain-string hits using `query`.
    pub fn resolve_snippet_highlights(&mut self, fallback_query: &str) {
        let q = if self.query.trim().is_empty() {
            fallback_query
        } else {
            self.query.as_str()
        };
        for hit in &mut self.hits {
            if hit.snippet_parts.is_empty() && !hit.snippet.is_empty() {
                hit.snippet_parts = highlight_snippet_parts(&hit.snippet, q);
            }
        }
    }
}

/// Aggregated token counts, cost, and turn count matching `TokenCountsSummary` in `af-desk-db`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCountsSummary {
    #[serde(default, deserialize_with = "null_to_default")]
    pub input_tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub output_tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cache_read_tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cache_write_tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub reasoning_tokens: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_output_tokens: Option<i64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub total_tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unknown_token_turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cost_usd: f64,
    #[serde(default)]
    pub known_cost_usd: Option<f64>,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cost_status: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unpriced_turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub turns: i64,
}

impl TokenCountsSummary {
    pub fn shown_output_tokens(&self) -> i64 {
        self.display_output_tokens.unwrap_or(self.output_tokens)
    }

    pub fn are_tokens_unknown(&self) -> bool {
        self.total_tokens <= 0 && self.unknown_token_turns > 0
    }

    /// Computes cache hit fraction `cache_read / (cache_read + cache_write + input)` if denominator > 0.
    pub fn cache_hit_rate(&self) -> Option<f64> {
        let denom = self
            .cache_read_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.input_tokens);
        if denom <= 0 {
            None
        } else {
            Some((self.cache_read_tokens as f64 / denom as f64).clamp(0.0, 1.0))
        }
    }
}

/// Single dimension bucket in `UsageReportResponse` and `UsageBreakdownResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    #[serde(default, deserialize_with = "null_to_default")]
    pub key: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub label: String,
    #[serde(default)]
    pub totals: TokenCountsSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAccountBucket {
    #[serde(default, deserialize_with = "null_to_default")]
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub provider: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub account_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_source: Option<String>,
    #[serde(default)]
    pub totals: TokenCountsSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDailyAccountRow {
    #[serde(default, deserialize_with = "null_to_default")]
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub provider: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub account_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_source: Option<String>,
    #[serde(default)]
    pub totals: TokenCountsSummary,
}

/// Query parameters for `GET /api/usage/report` and `GET /api/usage/export.csv`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageReportQuery {
    pub from: Option<String>,
    pub to: Option<String>,
    pub host_id: Option<String>,
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub account_id: Option<String>,
    pub tz_offset_minutes: Option<i32>,
}

impl UsageReportQuery {
    pub(crate) fn write_query_pairs(&self, url: &mut Url) {
        let from = self
            .from
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let to = self.to.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let host_id = self
            .host_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let project_id = self
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let provider = self
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let account_id = self
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let tz_offset = self.tz_offset_minutes.map(|tz| tz.clamp(-840, 840));
        if from.is_none()
            && to.is_none()
            && host_id.is_none()
            && project_id.is_none()
            && provider.is_none()
            && account_id.is_none()
            && tz_offset.is_none()
        {
            return;
        }
        let mut pairs = url.query_pairs_mut();
        if let Some(from) = from {
            pairs.append_pair("from", from);
        }
        if let Some(to) = to {
            pairs.append_pair("to", to);
        }
        if let Some(host_id) = host_id {
            pairs.append_pair("hostId", host_id);
        }
        if let Some(project_id) = project_id {
            pairs.append_pair("projectId", project_id);
        }
        if let Some(provider) = provider {
            pairs.append_pair("provider", provider);
        }
        if let Some(account_id) = account_id {
            pairs.append_pair("accountId", account_id);
        }
        if let Some(tz) = tz_offset {
            pairs.append_pair("tzOffsetMinutes", &tz.to_string());
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSeriesRecord {
    #[serde(default, deserialize_with = "null_to_default")]
    pub key: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_source: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cost_usd: f64,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cost_status: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unpriced_turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unknown_token_turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub daily_cost_usd: Vec<f64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub daily_resolved_cost_usd: Vec<Option<f64>>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub daily_tokens: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReportSessionRow {
    #[serde(default, deserialize_with = "null_to_default")]
    pub session_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub model: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub tokens: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unknown_token_turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cost_usd: f64,
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cost_status: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unpriced_turns: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "RawUsageReportResponse")]
pub struct UsageReportResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    pub from: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub days: Vec<String>,
    #[serde(skip)]
    pub has_totals: bool,
    #[serde(default)]
    pub totals: TokenCountsSummary,
    #[serde(default)]
    pub previous_totals: TokenCountsSummary,
    #[serde(default, deserialize_with = "null_to_default")]
    pub series: std::collections::BTreeMap<String, Vec<UsageSeriesRecord>>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub account_series: Vec<UsageSeriesRecord>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub top_sessions: Vec<UsageReportSessionRow>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub by_day: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub by_provider: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub by_account: Vec<UsageAccountBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub daily_by_account: Vec<UsageDailyAccountRow>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub by_model: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub by_project: Vec<UsageBucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawUsageReportResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    from: String,
    #[serde(default, deserialize_with = "null_to_default")]
    to: String,
    #[serde(default)]
    host_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    days: Vec<String>,
    #[serde(default)]
    totals: Option<TokenCountsSummary>,
    #[serde(default)]
    previous_totals: Option<TokenCountsSummary>,
    #[serde(default, deserialize_with = "null_to_default")]
    series: std::collections::BTreeMap<String, Vec<UsageSeriesRecord>>,
    #[serde(default, deserialize_with = "null_to_default")]
    account_series: Vec<UsageSeriesRecord>,
    #[serde(default, deserialize_with = "null_to_default")]
    top_sessions: Vec<UsageReportSessionRow>,
    #[serde(default, deserialize_with = "null_to_default")]
    by_day: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    by_provider: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    by_account: Vec<UsageAccountBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    daily_by_account: Vec<UsageDailyAccountRow>,
    #[serde(default, deserialize_with = "null_to_default")]
    by_model: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    by_project: Vec<UsageBucket>,
}

impl From<RawUsageReportResponse> for UsageReportResponse {
    fn from(raw: RawUsageReportResponse) -> Self {
        Self {
            from: raw.from,
            to: raw.to,
            host_id: raw.host_id,
            days: raw.days,
            has_totals: raw.totals.is_some(),
            totals: raw.totals.unwrap_or_default(),
            previous_totals: raw.previous_totals.unwrap_or_default(),
            series: raw.series,
            account_series: raw.account_series,
            top_sessions: raw.top_sessions,
            by_day: raw.by_day,
            by_provider: raw.by_provider,
            by_account: raw.by_account,
            daily_by_account: raw.daily_by_account,
            by_model: raw.by_model,
            by_project: raw.by_project,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCheckUsageSummary {
    #[serde(default, deserialize_with = "null_to_default")]
    pub turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub unknown_turns: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub usage_status: String,
    #[serde(default)]
    pub total_tokens: Option<u64>,
}

fn deserialize_optional_completion_check_usage<'de, D>(
    deserializer: D,
) -> Result<Option<SessionCheckUsageSummary>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(serde_json::Value::Object(obj)) = raw else {
        return Ok(None);
    };
    let Some(turns) = obj.get("turns").and_then(serde_json::Value::as_i64) else {
        return Ok(None);
    };
    if turns < 0 {
        return Ok(None);
    }
    let unknown_turns = obj
        .get("unknownTurns")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let usage_status = obj
        .get("usageStatus")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or("unknown")
        .to_string();
    let total_tokens = if obj.contains_key("totalTokens") {
        obj.get("totalTokens").and_then(serde_json::Value::as_u64)
    } else {
        obj.get("totals")
            .and_then(serde_json::Value::as_object)
            .and_then(|totals| totals.get("totalTokens"))
            .and_then(serde_json::Value::as_u64)
    };
    Ok(Some(SessionCheckUsageSummary {
        turns,
        unknown_turns,
        usage_status,
        total_tokens,
    }))
}

/// Response payload from `GET /api/usage/sessions/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSessionSummary {
    #[serde(default, deserialize_with = "null_to_default")]
    pub session_id: String,
    #[serde(default)]
    pub totals: TokenCountsSummary,
    #[serde(default, deserialize_with = "null_to_default")]
    pub turns: i64,
    #[serde(default, alias = "currentContextTokens")]
    pub latest_turn_context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<SessionContextUsageSummary>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_completion_check_usage",
        skip_serializing_if = "Option::is_none"
    )]
    pub completion_checks: Option<SessionCheckUsageSummary>,
}

/// Response payload from `GET /api/usage/projects/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageProjectSummary {
    #[serde(default, deserialize_with = "null_to_default")]
    pub project_id: String,
    #[serde(default)]
    pub totals: TokenCountsSummary,
    #[serde(default, deserialize_with = "null_to_default")]
    pub turns: i64,
}

/// Rate-limit window record returned inside `GET /api/usage/limits`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRateLimitWindowRecord {
    #[serde(default, deserialize_with = "null_to_default")]
    pub account_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub provider: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub window_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub status: String,
    #[serde(default)]
    pub used_percent: Option<f64>,
    #[serde(default)]
    pub used_percent_at: Option<String>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub window_minutes: Option<i64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub observed_at: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub stale: bool,
}

/// Response payload from `GET /api/usage/limits` matching `RateLimitsResponse` in `af-desk-db`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimitsResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    pub windows: Vec<UsageRateLimitWindowRecord>,
}

/// User-configured daily or monthly spend budget stored in `usage-settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBudget {
    #[serde(default, deserialize_with = "null_to_default")]
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default = "default_period_daily", deserialize_with = "null_to_default")]
    pub period: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub limit_usd: f64,
    #[serde(default = "default_warn_percent")]
    pub warn_at_percent: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for UsageBudget {
    fn default() -> Self {
        Self {
            id: String::new(),
            project_id: None,
            period: default_period_daily(),
            limit_usd: 0.0,
            warn_at_percent: default_warn_percent(),
            enabled: true,
        }
    }
}

/// Budget entry returned by `GET /api/usage/budgets` (supports both raw `UsageBudget` and wrapped status payloads).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBudgetEntry {
    pub budget: UsageBudget,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spent_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WrappedUsageBudgetWire {
    budget: UsageBudget,
    #[serde(default)]
    period_start: Option<String>,
    #[serde(default)]
    spent_usd: Option<f64>,
    #[serde(default)]
    percent: Option<f64>,
    #[serde(default)]
    state: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DirectUsageBudgetWire {
    #[serde(flatten)]
    budget: UsageBudget,
    #[serde(default)]
    period_start: Option<String>,
    #[serde(default)]
    spent_usd: Option<f64>,
    #[serde(default)]
    percent: Option<f64>,
    #[serde(default)]
    state: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum UsageBudgetEntryWire {
    Wrapped(WrappedUsageBudgetWire),
    Direct(DirectUsageBudgetWire),
}

impl<'de> Deserialize<'de> for UsageBudgetEntry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match UsageBudgetEntryWire::deserialize(deserializer)? {
            UsageBudgetEntryWire::Wrapped(w) => Ok(Self {
                budget: w.budget,
                period_start: w.period_start,
                spent_usd: w.spent_usd,
                percent: w.percent,
                state: w.state,
            }),
            UsageBudgetEntryWire::Direct(d) => Ok(Self {
                budget: d.budget,
                period_start: d.period_start,
                spent_usd: d.spent_usd,
                percent: d.percent,
                state: d.state,
            }),
        }
    }
}

/// Response payload from `GET /api/usage/budgets`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBudgetsResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    pub budgets: Vec<UsageBudgetEntry>,
}

/// Per-model token pricing entry in `UsageSettingsResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageModelPrice {
    #[serde(default, deserialize_with = "null_to_default")]
    pub provider: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub model: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub input_per_m_tok: f64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub output_per_m_tok: f64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cache_read_per_m_tok: f64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cache_write_per_m_tok: f64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub as_of: String,
    #[serde(default)]
    pub source_url: Option<String>,
}

/// User-editable usage configuration persisted by `PUT /api/usage/settings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSettings {
    #[serde(default, deserialize_with = "null_to_default")]
    pub prices: Vec<UsageModelPrice>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub budgets: Vec<UsageBudget>,
    #[serde(default = "default_rate_limit_warn_percent")]
    pub rate_limit_warn_percent: i64,
    #[serde(default)]
    pub timezone: Option<String>,
}

impl Default for UsageSettings {
    fn default() -> Self {
        Self {
            prices: Vec::new(),
            budgets: Vec::new(),
            rate_limit_warn_percent: default_rate_limit_warn_percent(),
            timezone: None,
        }
    }
}

/// Response payload from `GET /api/usage/settings` and `PUT /api/usage/settings`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSettingsResponse {
    #[serde(default)]
    pub settings: UsageSettings,
    #[serde(default, deserialize_with = "null_to_default")]
    pub bundled_prices: Vec<UsageModelPrice>,
}

/// Grouping dimension accepted by `POST /api/usage/breakdown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageBreakdownDimension {
    #[default]
    Provider,
    Model,
    Project,
    Day,
    AfRun,
    AfTask,
}

impl UsageBreakdownDimension {
    pub const ALL: [Self; 6] = [
        Self::Provider,
        Self::Model,
        Self::Project,
        Self::Day,
        Self::AfRun,
        Self::AfTask,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Model => "model",
            Self::Project => "project",
            Self::Day => "day",
            Self::AfRun => "af_run",
            Self::AfTask => "af_task",
        }
    }

    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::Provider => "프로바이더",
            Self::Model => "모델",
            Self::Project => "프로젝트",
            Self::Day => "일별",
            Self::AfRun => "실행",
            Self::AfTask => "작업",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Provider => "Provider",
            Self::Model => "Model",
            Self::Project => "Project",
            Self::Day => "Daily",
            Self::AfRun => "Runs",
            Self::AfTask => "Tasks",
        }
    }
}

/// Request payload for `POST /api/usage/breakdown`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBreakdownRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tz_offset_minutes: Option<i32>,
}

/// Response payload from `POST /api/usage/breakdown`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBreakdownResponse {
    #[serde(default, deserialize_with = "null_to_default")]
    pub group_by: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub from: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub to: String,
    #[serde(default)]
    pub totals: TokenCountsSummary,
    #[serde(default, deserialize_with = "null_to_default")]
    pub buckets: Vec<UsageBucket>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub af_runs: Vec<AfRunUsageRow>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub af_tasks: Vec<AfTaskUsageRow>,
    #[serde(default)]
    pub af_run_summary: Option<AfRunUsageSummary>,
}

impl DeskClient {
    /// Calls `GET /api/search/transcripts` and decodes `server-rs` search hits with highlighted snippets.
    pub async fn search_transcripts_server(
        &self,
        query: &ServerTranscriptSearchQuery,
    ) -> Result<ServerTranscriptSearchResponse, DeskError> {
        let mut url = self.config().http_url("api/search/transcripts")?;
        query.write_query_pairs(&mut url)?;
        let mut response: ServerTranscriptSearchResponse = self.get_url_json(url).await?;
        response.resolve_snippet_highlights(query.q.trim());
        Ok(response)
    }

    /// Calls `GET /api/usage/report` with optional date range and project filter.
    pub async fn get_usage_report(
        &self,
        query: &UsageReportQuery,
    ) -> Result<UsageReportResponse, DeskError> {
        let mut url = self.config().http_url("api/usage/report")?;
        query.write_query_pairs(&mut url);
        self.get_url_json(url).await
    }

    /// Calls `GET /api/usage/export.csv` and returns the raw UTF-8 CSV payload.
    pub async fn export_usage_csv(&self, query: &UsageReportQuery) -> Result<String, DeskError> {
        let mut url = self.config().http_url("api/usage/export.csv")?;
        query.write_query_pairs(&mut url);
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_else(|_| status.to_string());
            return Err(DeskError::HttpStatus {
                status: status.as_u16(),
                message: body,
            });
        }
        response
            .text()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))
    }

    /// Calls `GET /api/usage/sessions/{id}` for per-session token and cost totals.
    pub async fn get_usage_session(
        &self,
        session_id: &str,
    ) -> Result<UsageSessionSummary, DeskError> {
        self.get_usage_session_with_query(session_id, &UsageReportQuery::default())
            .await
    }

    /// Calls `GET /api/usage/sessions/{id}` with optional date range and timezone offset.
    pub async fn get_usage_session_with_query(
        &self,
        session_id: &str,
        query: &UsageReportQuery,
    ) -> Result<UsageSessionSummary, DeskError> {
        self.get_usage_session_for_conversation(session_id, None, query)
            .await
    }

    pub async fn get_usage_session_for_conversation(
        &self,
        session_id: &str,
        conversation_id: Option<&str>,
        query: &UsageReportQuery,
    ) -> Result<UsageSessionSummary, DeskError> {
        let clean_id = validate_path_id(session_id, "session_id")?;
        let mut url = self.config().http_url("api/usage/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        query.write_query_pairs(&mut url);
        if let Some(conv) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("conversationId", conv);
        }
        self.get_url_json(url).await
    }

    /// Calls `GET /api/usage/projects/{id}` for per-project token and cost totals.
    pub async fn get_usage_project(
        &self,
        project_id: &str,
    ) -> Result<UsageProjectSummary, DeskError> {
        let clean_id = validate_path_id(project_id, "project_id")?;
        let mut url = self.config().http_url("api/usage/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        self.get_url_json(url).await
    }

    /// Calls `GET /api/usage/limits` returning `server-rs` rate-limit windows.
    pub async fn get_usage_rate_limits(&self) -> Result<UsageLimitsResponse, DeskError> {
        self.get_json("api/usage/limits").await
    }

    /// Calls `GET /api/usage/budgets` returning configured budgets.
    pub async fn get_usage_budgets(&self) -> Result<UsageBudgetsResponse, DeskError> {
        self.get_usage_budgets_with_tz(None).await
    }

    /// Calls `GET /api/usage/budgets` with optional local timezone offset in minutes.
    pub async fn get_usage_budgets_with_tz(
        &self,
        tz_offset_minutes: Option<i32>,
    ) -> Result<UsageBudgetsResponse, DeskError> {
        let mut url = self.config().http_url("api/usage/budgets")?;
        if let Some(tz) = tz_offset_minutes {
            url.query_pairs_mut()
                .append_pair("tzOffsetMinutes", &tz.clamp(-840, 840).to_string());
        }
        self.get_url_json(url).await
    }

    /// Calls `GET /api/usage/settings` returning current usage settings and bundled model prices.
    pub async fn get_usage_settings(&self) -> Result<UsageSettingsResponse, DeskError> {
        self.get_json("api/usage/settings").await
    }

    /// Calls `POST /api/usage/breakdown` for grouped usage buckets (`provider`, `model`, `project`, `day`).
    pub async fn post_usage_breakdown(
        &self,
        req: &UsageBreakdownRequest,
    ) -> Result<UsageBreakdownResponse, DeskError> {
        let mut url = self.config().http_url("api/usage/breakdown")?;
        if let Some(tz) = req.tz_offset_minutes {
            url.query_pairs_mut()
                .append_pair("tzOffsetMinutes", &tz.clamp(-840, 840).to_string());
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `PUT /api/usage/settings` to persist budgets, price overrides, and rate-limit settings.
    pub async fn put_usage_settings(
        &self,
        settings: &impl Serialize,
    ) -> Result<UsageSettingsResponse, DeskError> {
        let url = self.config().http_url("api/usage/settings")?;
        let response = self
            .authorized_request(Method::PUT, url)?
            .json(settings)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::config::DeskConfig;

    #[test]
    fn server_search_hit_deserializes_both_server_rs_and_legacy_shapes() {
        let server_payload: ServerTranscriptSearchResponse = serde_json::from_value(json!({
            "query": "토큰",
            "hits": [{
                "sessionId": "s-1",
                "threadId": "t-1",
                "itemId": "i-1",
                "anchorItemId": "a-1",
                "kind": "assistant_message",
                "toolKind": null,
                "snippet": "사용량 토큰 분석 결과입니다",
                "createdAt": "2026-11-30T01:02:03Z"
            }],
            "nextCursor": "42"
        }))
        .unwrap();
        let mut resolved = server_payload.clone();
        resolved.resolve_snippet_highlights("토큰");
        assert_eq!(resolved.hits.len(), 1);
        assert_eq!(resolved.hits[0].created_at, "2026-11-30T01:02:03Z");
        assert_eq!(resolved.hits[0].snippet_parts.len(), 3);
        assert!(resolved.hits[0].snippet_parts[1].is_match);
        assert_eq!(resolved.hits[0].snippet_parts[1].text, "토큰");

        let legacy_payload: ServerTranscriptSearchResponse = serde_json::from_value(json!({
            "query": "resync",
            "hits": [{
                "sessionId": "s-2",
                "threadId": "t-2",
                "itemId": "i-2",
                "anchorItemId": "a-2",
                "kind": "tool_call",
                "toolKind": "search",
                "snippet": [
                    { "text": "trigger ", "match": false },
                    { "text": "resync", "match": true }
                ],
                "ts": "2026-11-29T12:00:00Z"
            }],
            "nextCursor": null
        }))
        .unwrap();
        assert_eq!(legacy_payload.hits[0].snippet, "trigger resync");
        assert_eq!(legacy_payload.hits[0].created_at, "2026-11-29T12:00:00Z");
        assert!(legacy_payload.hits[0].snippet_parts[1].is_match);
    }

    #[test]
    fn highlight_snippet_handles_unicode_case_expansion_without_panicking() {
        let parts = highlight_snippet_parts("İİİ nested_MATCH() done", "nested_match");
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].text, "İİİ ");
        assert!(!parts[0].is_match);
        assert_eq!(parts[1].text, "nested_MATCH");
        assert!(parts[1].is_match);
        assert_eq!(parts[2].text, "() done");
        assert!(!parts[2].is_match);
    }

    #[test]
    fn usage_budgets_deserialize_both_raw_and_wrapped_entries() {
        let resp: UsageBudgetsResponse = serde_json::from_value(json!({
            "budgets": [
                {
                    "id": "b-raw",
                    "projectId": null,
                    "period": "daily",
                    "limitUsd": 25.0,
                    "warnAtPercent": 80,
                    "enabled": true,
                    "spentUsd": 12.25
                },
                {
                    "budget": {
                        "id": "b-wrapped",
                        "projectId": "p-1",
                        "period": "monthly",
                        "limitUsd": 120.0,
                        "warnAtPercent": 90,
                        "enabled": true
                    },
                    "periodStart": "2026-11-01",
                    "spentUsd": 60.0,
                    "percent": 50.0,
                    "state": "ok"
                }
            ]
        }))
        .unwrap();
        assert_eq!(resp.budgets.len(), 2);
        assert_eq!(resp.budgets[0].budget.id, "b-raw");
        assert_eq!(resp.budgets[0].spent_usd, Some(12.25));
        assert_eq!(resp.budgets[1].budget.id, "b-wrapped");
        assert_eq!(resp.budgets[1].spent_usd, Some(60.0));
        assert_eq!(resp.budgets[1].state.as_deref(), Some("ok"));
    }

    #[test]
    fn token_counts_cache_hit_rate_handles_zero_and_nonzero_denominators() {
        let zero = TokenCountsSummary::default();
        assert_eq!(zero.cache_hit_rate(), None);

        let nonzero = TokenCountsSummary {
            input_tokens: 200,
            cache_read_tokens: 600,
            cache_write_tokens: 200,
            ..Default::default()
        };
        let rate = nonzero.cache_hit_rate().expect("cache hit rate");
        assert!((rate - 0.6).abs() < 1e-6);
    }

    async fn spawn_one_shot_server(
        content_type: &'static str,
        body: String,
    ) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = tx.send(req);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });
        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn recall_verified_source_sends_only_reference_and_forbids_changed_text() {
        let raw = "unique-owner-sentence";
        let source = json!({
            "sessionId":"s1", "threadId":"t1", "itemId":"i1","speakerOrigin":"owner",
            "projectId":"p1","kind":"user_message","visibilityScope":"private",
            "text":raw,"contentSha256":crate::digest::sha256_hex(raw.as_bytes()),"contentRevision":1,
            "createdAt":"2026-12-12","updatedAt":"2026-12-13"
        });
        let (url, rx) = spawn_one_shot_server("application/json", source.to_string()).await;
        let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
        let mut verified = client.owner_source("s1", "i1").await.unwrap();
        assert!(
            rx.await
                .unwrap()
                .starts_with("GET /api/sessions/s1/items/i1/source ")
        );
        let reference = verified.quote_ref().unwrap();
        verified.text.push('!');
        assert!(verified.quote_ref().is_err());
        verified.text.pop();
        verified.message.speaker_origin = "assistant".into();
        assert!(verified.quote_ref().is_err());
        let choice = crate::recall::RecallSelection::new(
            "turn-1".into(),
            vec![reference],
            vec!["mem-b".into(), "mem-a".into(), "mem-a".into()],
        )
        .unwrap();
        let (url, rx) =
            spawn_one_shot_server("application/json", json!({"status":"sent"}).to_string()).await;
        let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
        client
            .send_session_message_with_recall(
                "s2",
                "current question",
                &[],
                crate::WhenBusy::Queue,
                None,
                Some(&choice),
            )
            .await
            .unwrap();
        let request = rx.await.unwrap();
        assert!(request.starts_with("POST /api/sessions/s2/messages "));
        assert!(!request.contains(raw));
        let body: serde_json::Value =
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["input"]["text"], "current question");
        assert_eq!(body["clientMessageId"], "turn-1");
        assert_eq!(
            body["quoteRefs"],
            json!([{"sessionId":"s1","itemId":"i1","contentSha256":source["contentSha256"],"contentRevision":1}])
        );
        assert_eq!(body["excludeMemoryIds"], json!(["mem-a", "mem-b"]));
    }

    #[tokio::test]
    async fn recall_revoke_accepts_only_the_requested_revoked_memory() {
        for (id, status, ok) in [
            ("m1", "active", false),
            ("m2", "revoked", false),
            ("m1", "revoked", true),
        ] {
            let body = json!({"alreadyRevoked":false,"memory":{
                "memoryId":id,"approvedBy":"owner","sourceSessionId":"s1","sourceItemId":"i1",
                "contentRevision":1,"contentSha256":"ab".repeat(32),"targetKind":"new_session",
                "visibilityScope":"private_session","pinned":false,"approvedAt":"2026-12-12",
                "status":status,"updatedAt":"2026-12-12"
            }});
            let (url, rx) = spawn_one_shot_server("application/json", body.to_string()).await;
            let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
            assert_eq!(client.revoke_recall_memory("m1").await.is_ok(), ok);
            assert!(
                rx.await
                    .unwrap()
                    .starts_with("POST /api/recall/memories/m1/revoke ")
            );
        }
    }

    #[tokio::test]
    async fn recall_approval_checks_exact_source_and_sends_only_the_reference() {
        let private = "example-private-origin";
        let digest = crate::digest::sha256_hex(private.as_bytes());
        let source: crate::recall::OwnerSource = serde_json::from_value(json!({
            "sessionId":"s1","threadId":"t1","itemId":"i1","speakerOrigin":"owner",
            "kind":"user_message","visibilityScope":"private_session","text":private,
            "contentRevision":1,"contentSha256":digest,"createdAt":"2026-12-12","updatedAt":"2026-12-12"
        })).unwrap();
        let reference = source.quote_ref().unwrap();
        for revision in [1, 2] {
            let body = json!({"duplicate":false,"memory":{
                "memoryId":"m1","approvedBy":"owner","sourceSessionId":"s1","sourceItemId":"i1",
                "contentRevision":revision,"contentSha256":digest,"targetKind":"new_session",
                "visibilityScope":"private_session","pinned":false,"approvedAt":"2026-12-12",
                "status":"active","updatedAt":"2026-12-12"
            }});
            let (url, rx) = spawn_one_shot_server("application/json", body.to_string()).await;
            let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
            let result = client.approve_recall_memory(&reference).await;
            assert_eq!(result.is_ok(), revision == 1);
            let request = rx.await.unwrap();
            assert!(request.starts_with("POST /api/recall/memories "));
            assert!(!request.contains(private));
            let json: serde_json::Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(json, serde_json::to_value(&reference).unwrap());
        }
    }

    #[tokio::test]
    async fn recall_owner_search_and_new_session_exclusions_keep_legacy_shape() {
        let (url, rx) = spawn_one_shot_server(
            "application/json",
            json!({"query":"hello","hits":[]}).to_string(),
        )
        .await;
        let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
        client
            .search_owner_transcripts(&ServerTranscriptSearchQuery::new("hello"))
            .await
            .unwrap();
        assert!(
            rx.await
                .unwrap()
                .starts_with("GET /api/search/transcripts?q=hello&speaker=owner ")
        );
        for excluded in [Vec::new(), vec!["mem-1".to_owned()]] {
            let (url, rx) = spawn_one_shot_server(
                "application/json",
                json!({"status":"started","sessionId":"s3"}).to_string(),
            )
            .await;
            let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
            let options = crate::StartSessionRequest {
                project_id: Some("p1".into()),
                ..Default::default()
            };
            client
                .start_session_excluding_memories(&options, Some("hello"), &[], &excluded)
                .await
                .unwrap();
            let request = rx.await.unwrap();
            let body: serde_json::Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(body["projectId"], "p1");
            assert_eq!(body["input"]["text"], "hello");
            assert!(body.get("quoteRefs").is_none());
            if excluded.is_empty() {
                assert!(body.get("excludeMemoryIds").is_none());
            } else {
                assert_eq!(body["excludeMemoryIds"], json!(excluded));
            }
        }
    }
    #[tokio::test]
    async fn client_calls_all_usage_and_search_endpoints_with_exact_paths() {
        let report_body = json!({
            "from": "2026-11-01",
            "to": "2026-11-30",
            "totals": {
                "inputTokens": 1000,
                "outputTokens": 500,
                "cacheReadTokens": 200,
                "cacheWriteTokens": 50,
                "reasoningTokens": 100,
                "totalTokens": 1850,
                "costUsd": 1.25,
                "turns": 4
            },
            "byDay": [{ "key": "2026-11-29", "label": "2026-11-29", "totals": { "totalTokens": 1850, "costUsd": 1.25, "turns": 4 } }],
            "byProvider": [{ "key": "claude", "label": "claude", "totals": { "totalTokens": 1850, "costUsd": 1.25, "turns": 4 } }],
            "byModel": [{ "key": "claude-sonnet-5-5", "label": "claude-sonnet-5-5", "totals": { "totalTokens": 1850, "costUsd": 1.25, "turns": 4 } }],
            "byProject": [{ "key": "p-1", "label": "Alpha", "totals": { "totalTokens": 1850, "costUsd": 1.25, "turns": 4 } }]
        })
        .to_string();
        let (url, req_rx) = spawn_one_shot_server("application/json", report_body).await;
        let client = DeskClient::new(DeskConfig::new(&url, "tok-123456").unwrap()).unwrap();
        let report = client
            .get_usage_report(&UsageReportQuery {
                from: Some("2026-11-01".to_string()),
                to: Some("2026-11-30".to_string()),
                project_id: Some("p-1".to_string()),
                tz_offset_minutes: Some(540),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(report.totals.turns, 4);
        assert_eq!(report.by_project[0].label, "Alpha");
        let req = req_rx.await.unwrap();
        assert!(req.starts_with(
            "GET /api/usage/report?from=2026-11-01&to=2026-11-30&projectId=p-1&tzOffsetMinutes=540 "
        ));

        let (csv_url, csv_rx) = spawn_one_shot_server(
            "text/csv; charset=utf-8",
            "ts,sessionId,cost\n2026-11-29,s-1,0.5\n".to_string(),
        )
        .await;
        let csv_client = DeskClient::new(DeskConfig::new(&csv_url, "tok-123456").unwrap()).unwrap();
        let csv = csv_client
            .export_usage_csv(&UsageReportQuery::default())
            .await
            .unwrap();
        assert!(csv.contains("ts,sessionId,cost"));
        assert!(
            csv_rx
                .await
                .unwrap()
                .starts_with("GET /api/usage/export.csv ")
        );

        let (bd_url, bd_rx) = spawn_one_shot_server(
            "application/json",
            json!({
                "groupBy": "model",
                "from": "2026-11-01",
                "to": "2026-11-30",
                "totals": { "costUsd": 2.0, "turns": 3 },
                "buckets": [{ "key": "gpt-5.4", "label": "gpt-5.4", "totals": { "costUsd": 2.0, "turns": 3 } }]
            })
            .to_string(),
        )
        .await;
        let bd_client = DeskClient::new(DeskConfig::new(&bd_url, "tok-123456").unwrap()).unwrap();
        let bd = bd_client
            .post_usage_breakdown(&UsageBreakdownRequest {
                group_by: Some("model".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(bd.group_by, "model");
        assert_eq!(bd.buckets[0].key, "gpt-5.4");
        assert!(
            bd_rx
                .await
                .unwrap()
                .starts_with("POST /api/usage/breakdown ")
        );

        let (put_url, put_rx) = spawn_one_shot_server(
            "application/json",
            json!({
                "settings": { "budgets": [], "prices": [], "rateLimitWarnPercent": 85, "timezone": null },
                "bundledPrices": []
            })
            .to_string(),
        )
        .await;
        let put_client = DeskClient::new(DeskConfig::new(&put_url, "tok-123456").unwrap()).unwrap();
        let saved = put_client
            .put_usage_settings(&UsageSettings::default())
            .await
            .unwrap();
        assert_eq!(saved.settings.rate_limit_warn_percent, 85);
        assert!(
            put_rx
                .await
                .unwrap()
                .starts_with("PUT /api/usage/settings ")
        );

        let (sess_url, sess_rx) = spawn_one_shot_server(
            "application/json",
            json!({ "sessionId": "s-9", "totals": { "costUsd": 0.42, "turns": 2 }, "turns": 2 })
                .to_string(),
        )
        .await;
        let sess_client =
            DeskClient::new(DeskConfig::new(&sess_url, "tok-123456").unwrap()).unwrap();
        let sess = sess_client.get_usage_session("s-9").await.unwrap();
        assert_eq!(sess.session_id, "s-9");
        assert_eq!(sess.turns, 2);
        assert!(
            sess_rx
                .await
                .unwrap()
                .starts_with("GET /api/usage/sessions/s-9 ")
        );

        let (proj_url, proj_rx) = spawn_one_shot_server(
            "application/json",
            json!({ "projectId": "p-9", "totals": { "costUsd": 3.25, "turns": 8 }, "turns": 8 })
                .to_string(),
        )
        .await;
        let proj_client =
            DeskClient::new(DeskConfig::new(&proj_url, "tok-123456").unwrap()).unwrap();
        let proj = proj_client.get_usage_project("p-9").await.unwrap();
        assert_eq!(proj.project_id, "p-9");
        assert!(
            proj_rx
                .await
                .unwrap()
                .starts_with("GET /api/usage/projects/p-9 ")
        );

        let (lim_url, lim_rx) = spawn_one_shot_server(
            "application/json",
            json!({
                "windows": [{
                    "accountId": "acc-1",
                    "provider": "claude",
                    "windowId": "5h",
                    "status": "ok",
                    "usedPercent": 32.0,
                    "usedPercentAt": "2026-11-30T01:00:00Z",
                    "resetsAt": "2026-11-30T05:00:00Z",
                    "observedAt": "2026-11-30T01:00:00Z",
                    "sessionId": null
                }]
            })
            .to_string(),
        )
        .await;
        let lim_client = DeskClient::new(DeskConfig::new(&lim_url, "tok-123456").unwrap()).unwrap();
        let lim = lim_client.get_usage_rate_limits().await.unwrap();
        assert_eq!(lim.windows[0].window_id, "5h");
        assert_eq!(lim.windows[0].used_percent, Some(32.0));
        assert!(lim_rx.await.unwrap().starts_with("GET /api/usage/limits "));

        let (search_url, search_rx) = spawn_one_shot_server(
            "application/json",
            json!({
                "query": "panic",
                "hits": [{
                    "sessionId": "s-1",
                    "threadId": "t-1",
                    "itemId": "i-1",
                    "anchorItemId": "a-1",
                    "kind": "tool_call",
                    "toolKind": "command",
                    "snippet": "found panic in test",
                    "createdAt": "2026-11-30T01:00:00Z"
                }],
                "nextCursor": null
            })
            .to_string(),
        )
        .await;
        let search_client =
            DeskClient::new(DeskConfig::new(&search_url, "tok-123456").unwrap()).unwrap();
        let found = search_client
            .search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "panic".to_string(),
                project_id: Some("p-1".to_string()),
                session_id: None,
                include_archived: None,
                limit: Some(25),
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(found.hits.len(), 1);
        assert!(found.hits[0].snippet_parts[1].is_match);
        assert!(
            search_rx
                .await
                .unwrap()
                .starts_with("GET /api/search/transcripts?q=panic&projectId=p-1&limit=25 ")
        );

        for (include_archived, expected_qs) in [
            (false, "q=panic&includeArchived=false"),
            (true, "q=panic&includeArchived=true"),
        ] {
            let mut url = Url::parse("http://127.0.0.1:4327/api/search/transcripts").unwrap();
            ServerTranscriptSearchQuery {
                q: "panic".to_string(),
                project_id: None,
                session_id: None,
                include_archived: Some(include_archived),
                limit: None,
                cursor: None,
            }
            .write_query_pairs(&mut url)
            .unwrap();
            assert_eq!(url.query(), Some(expected_qs));
        }

        let (tz_sess_url, tz_sess_rx) = spawn_one_shot_server(
            "application/json",
            json!({ "sessionId": "s-10", "totals": { "costUsd": 1.0, "turns": 1 }, "turns": 1 })
                .to_string(),
        )
        .await;
        let tz_sess_client =
            DeskClient::new(DeskConfig::new(&tz_sess_url, "tok-123456").unwrap()).unwrap();
        let tz_sess = tz_sess_client
            .get_usage_session_with_query(
                "s-10",
                &UsageReportQuery {
                    from: Some("2026-11-24".to_string()),
                    to: Some("2026-11-30".to_string()),
                    tz_offset_minutes: Some(-300),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(tz_sess.session_id, "s-10");
        assert!(tz_sess_rx.await.unwrap().starts_with(
            "GET /api/usage/sessions/s-10?from=2026-11-24&to=2026-11-30&tzOffsetMinutes=-300 "
        ));

        let (tz_bud_url, tz_bud_rx) = spawn_one_shot_server(
            "application/json",
            json!({
                "budgets": [{
                    "id": "b-1",
                    "projectId": null,
                    "period": "daily",
                    "limitUsd": 10.0,
                    "warnAtPercent": 80,
                    "enabled": true,
                    "spentUsd": 2.5
                }]
            })
            .to_string(),
        )
        .await;
        let tz_bud_client =
            DeskClient::new(DeskConfig::new(&tz_bud_url, "tok-123456").unwrap()).unwrap();
        let tz_bud = tz_bud_client
            .get_usage_budgets_with_tz(Some(540))
            .await
            .unwrap();
        assert_eq!(tz_bud.budgets[0].spent_usd, Some(2.5));
        assert!(
            tz_bud_rx
                .await
                .unwrap()
                .starts_with("GET /api/usage/budgets?tzOffsetMinutes=540 ")
        );

        let (tz_bd_url, tz_bd_rx) = spawn_one_shot_server(
            "application/json",
            json!({
                "groupBy": "day",
                "from": "2026-11-24",
                "to": "2026-11-30",
                "totals": { "costUsd": 1.0, "turns": 1 },
                "buckets": []
            })
            .to_string(),
        )
        .await;
        let tz_bd_client =
            DeskClient::new(DeskConfig::new(&tz_bd_url, "tok-123456").unwrap()).unwrap();
        let _ = tz_bd_client
            .post_usage_breakdown(&UsageBreakdownRequest {
                group_by: Some("day".to_string()),
                from: Some("2026-11-24".to_string()),
                to: Some("2026-11-30".to_string()),
                project_id: None,
                tz_offset_minutes: Some(540),
            })
            .await
            .unwrap();
        let tz_bd_req = tz_bd_rx.await.unwrap();
        assert!(tz_bd_req.starts_with("POST /api/usage/breakdown?tzOffsetMinutes=540 "));
        assert!(tz_bd_req.contains("\"tzOffsetMinutes\":540"));
    }

    #[test]
    fn usage_session_summary_decodes_context_usage_unknown_vs_observed_zero() {
        let unknown_json = json!({
            "sessionId": "s-unknown",
            "totals": { "turns": 0 },
            "turns": 0,
            "contextUsage": {
                "model": "claude-sonnet-4-6",
                "usageStatus": "unknown",
                "usedTokens": null,
                "remainingTokens": null,
                "contextWindowTokens": 200000,
                "usedPercent": null,
                "compaction": {
                    "owner": "provider",
                    "source": "provider_default",
                    "inheritedFrom": "provider",
                    "thresholdPercent": null,
                    "thresholdTokens": null,
                    "wouldTrigger": null,
                    "autoCompactCount": 0,
                    "manualCompactCount": 0,
                    "totalCompactCount": 0
                }
            }
        });
        let unknown: UsageSessionSummary = serde_json::from_value(unknown_json).unwrap();
        let ctx = unknown.context_usage.expect("context_usage");
        assert_eq!(ctx.usage_status, "unknown");
        assert_eq!(ctx.used_tokens, None);
        assert_eq!(ctx.remaining_tokens, None);
        assert_eq!(ctx.context_window_tokens, Some(200_000));
        assert_eq!(ctx.compaction.owner, "provider");
        assert_eq!(ctx.compaction.source, "provider_default");

        let zero_json = json!({
            "sessionId": "s-zero",
            "totals": { "turns": 1 },
            "turns": 1,
            "latestTurnContextTokens": 0,
            "contextUsage": {
                "model": "claude-opus-4-6[1m]",
                "usageStatus": "observed",
                "usedTokens": 0,
                "remainingTokens": 1000000,
                "contextWindowTokens": 1000000,
                "usedPercent": 0.0,
                "compaction": {
                    "owner": "session",
                    "source": "session_override",
                    "inheritedFrom": null,
                    "thresholdPercent": 40,
                    "thresholdTokens": 400000,
                    "wouldTrigger": false,
                    "autoCompactCount": 2,
                    "manualCompactCount": 1,
                    "totalCompactCount": 3
                }
            }
        });
        let zero: UsageSessionSummary = serde_json::from_value(zero_json).unwrap();
        let ctx_zero = zero.context_usage.expect("context_usage");
        assert_eq!(ctx_zero.usage_status, "observed");
        assert_eq!(ctx_zero.used_tokens, Some(0));
        assert_eq!(ctx_zero.remaining_tokens, Some(1_000_000));
        assert_eq!(ctx_zero.context_window_tokens, Some(1_000_000));
        assert_eq!(ctx_zero.used_percent, Some(0.0));
        assert_eq!(ctx_zero.compaction.source, "session_override");
        assert_eq!(ctx_zero.compaction.threshold_percent, Some(40));
        assert_eq!(ctx_zero.compaction.threshold_tokens, Some(400_000));
        assert_eq!(ctx_zero.compaction.auto_compact_count, 2);
        assert_eq!(ctx_zero.compaction.manual_compact_count, 1);
        assert_eq!(ctx_zero.compaction.total_compact_count, 3);
    }

    #[test]
    fn usage_report_response_tracks_totals_key_presence() {
        let missing: UsageReportResponse = serde_json::from_str("{}").unwrap();
        assert!(!missing.has_totals);
        assert_eq!(missing.totals.turns, 0);

        let null_totals: UsageReportResponse = serde_json::from_str(r#"{"totals":null}"#).unwrap();
        assert!(!null_totals.has_totals);

        let zero_totals: UsageReportResponse =
            serde_json::from_str(r#"{"totals":{"turns":0,"totalTokens":0}}"#).unwrap();
        assert!(zero_totals.has_totals);
        assert_eq!(zero_totals.totals.turns, 0);
        assert_eq!(zero_totals.totals.total_tokens, 0);
    }

    #[test]
    fn usage_session_summary_decodes_completion_checks_leniently() {
        let observed: UsageSessionSummary = serde_json::from_value(serde_json::json!({
            "sessionId": "s-1",
            "completionChecks": {
                "turns": 2,
                "unknownTurns": 0,
                "usageStatus": "observed",
                "totals": { "turns": 2, "totalTokens": 1200, "costUsd": 0.05 },
                "futureField": true
            }
        }))
        .expect("observed");
        let cc = observed
            .completion_checks
            .clone()
            .expect("completion checks");
        assert_eq!(cc.turns, 2);
        assert_eq!(cc.unknown_turns, 0);
        assert_eq!(cc.usage_status, "observed");
        assert_eq!(cc.total_tokens, Some(1200));

        let roundtrip: UsageSessionSummary =
            serde_json::from_value(serde_json::to_value(&observed).expect("serialize"))
                .expect("roundtrip");
        assert_eq!(roundtrip.completion_checks, Some(cc));

        let partial: UsageSessionSummary = serde_json::from_value(serde_json::json!({
            "sessionId": "s-2",
            "completionChecks": {
                "turns": 2,
                "unknownTurns": 1,
                "usageStatus": "partial",
                "totals": { "turns": 1, "totalTokens": 500 }
            }
        }))
        .expect("partial");
        let cc = partial.completion_checks.expect("partial");
        assert_eq!(cc.usage_status, "partial");
        assert_eq!(cc.total_tokens, Some(500));

        let partial_missing_total: UsageSessionSummary =
            serde_json::from_value(serde_json::json!({
                "sessionId": "s-2b",
                "completionChecks": {
                    "turns": 2,
                    "unknownTurns": 1,
                    "usageStatus": "partial",
                    "totals": { "turns": 1 }
                }
            }))
            .expect("partial missing totalTokens");
        let cc = partial_missing_total.completion_checks.expect("partial");
        assert_eq!(cc.usage_status, "partial");
        assert_eq!(cc.total_tokens, None);

        let null_total: UsageSessionSummary = serde_json::from_value(serde_json::json!({
            "sessionId": "s-2c",
            "completionChecks": {
                "turns": 1,
                "unknownTurns": 0,
                "usageStatus": "observed",
                "totals": { "turns": 1, "totalTokens": null }
            }
        }))
        .expect("null totalTokens");
        assert_eq!(
            null_total.completion_checks.expect("null").total_tokens,
            None
        );

        let zero_total: UsageSessionSummary = serde_json::from_value(serde_json::json!({
            "sessionId": "s-2d",
            "completionChecks": {
                "turns": 1,
                "unknownTurns": 0,
                "usageStatus": "observed",
                "totals": { "turns": 1, "totalTokens": 0 }
            }
        }))
        .expect("zero totalTokens");
        assert_eq!(
            zero_total.completion_checks.expect("zero").total_tokens,
            Some(0)
        );

        let unknown: UsageSessionSummary = serde_json::from_value(serde_json::json!({
            "sessionId": "s-3",
            "completionChecks": {
                "turns": 1,
                "unknownTurns": 1,
                "usageStatus": "unknown",
                "totals": null
            }
        }))
        .expect("unknown");
        let cc = unknown.completion_checks.expect("unknown");
        assert_eq!(cc.usage_status, "unknown");
        assert_eq!(cc.total_tokens, None);

        for raw in [
            serde_json::json!({ "sessionId": "s-a" }),
            serde_json::json!({ "sessionId": "s-b", "completionChecks": null }),
            serde_json::json!({ "sessionId": "s-c", "completionChecks": [] }),
            serde_json::json!({ "sessionId": "s-d", "completionChecks": { "usageStatus": "observed" } }),
        ] {
            let parsed: UsageSessionSummary =
                serde_json::from_value(raw).expect("lenient completion checks usage");
            assert_eq!(parsed.completion_checks, None);
        }
    }
}
