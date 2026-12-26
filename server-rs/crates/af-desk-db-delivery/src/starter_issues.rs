use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use af_factory_core::{
    HeldPreviousStage, HeldReason, ItemStage, ItemState, SpecApprovalState, StageData,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use af_desk_db_core::DbError;
use af_desk_db_core::ProjectRecord;
use af_desk_db_core::get_project_on_conn;

pub const DEFAULT_STARTER_ISSUES_LIMIT: usize = 3;
pub const MAX_STARTER_ISSUES_LIMIT: usize = 3;
pub const DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC: i64 = 900;
pub const MAX_STARTER_ISSUE_TITLE_CHARS: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarterIssuesStatus {
    Ok,
    Stale,
    Unlinked,
    SyncFailed,
    NeverSynced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarterIssueRevalidationStatus {
    Ok,
    Stale,
    Unlinked,
    SyncFailed,
    NeverSynced,
    RepoMismatch,
    Closed,
    NotFound,
    NotLinked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarterIssueReasonKind {
    NeedsConfirmation,
    FailedWork,
    LinkedOpen,
}

impl StarterIssueReasonKind {
    pub const fn rank(self) -> u8 {
        match self {
            Self::NeedsConfirmation => 0,
            Self::FailedWork => 1,
            Self::LinkedOpen => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarterIssueLinkSource {
    Session,
    WorkItem,
    SessionAndWorkItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterIssueItem {
    pub repo: String,
    pub number: i64,
    pub title: String,
    pub state: String,
    pub reason_kind: StarterIssueReasonKind,
    pub last_activity_at: String,
    pub latest_session_id: Option<String>,
    pub latest_session_title: Option<String>,
    pub linked_session_count: usize,
    pub link_source: StarterIssueLinkSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterIssuesListResponse {
    pub status: StarterIssuesStatus,
    pub repo: Option<String>,
    pub synced_at: Option<String>,
    pub stale_after_sec: i64,
    pub items: Vec<StarterIssueItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterIssueRevalidationResponse {
    pub valid: bool,
    pub status: StarterIssueRevalidationStatus,
    pub repo: Option<String>,
    pub number: i64,
    pub synced_at: Option<String>,
    pub stale_after_sec: i64,
    pub item: Option<StarterIssueItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarterAfFailureSignal {
    pub run: Option<String>,
    pub card_key: Option<String>,
    pub request_id: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExplicitRepo {
    display: String,
    canonical: String,
    host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedIssueUrl {
    host: String,
    repo: String,
    number: i64,
}

struct SyncedIssueRow {
    number: i64,
    title: String,
    state: String,
    url: String,
    synced_at: String,
}

struct LinkedSessionRow {
    id: String,
    title: Option<String>,
    status: String,
    issue_json: String,
    work_key: String,
    af_run: Option<String>,
    updated_at: String,
    has_start_error: bool,
}

struct OpenInboxSignal {
    reason_kind: StarterIssueReasonKind,
    updated_at: String,
}

struct CandidateAccumulator {
    reason_kind: StarterIssueReasonKind,
    last_activity_at: String,
    latest_session_id: Option<String>,
    latest_session_title: Option<String>,
    latest_session_activity_at: Option<String>,
    session_ids: BTreeSet<String>,
    has_work_item_link: bool,
}

impl CandidateAccumulator {
    fn new(reason_kind: StarterIssueReasonKind, activity_at: String) -> Self {
        Self {
            reason_kind,
            last_activity_at: activity_at,
            latest_session_id: None,
            latest_session_title: None,
            latest_session_activity_at: None,
            session_ids: BTreeSet::new(),
            has_work_item_link: false,
        }
    }

    fn merge_reason_and_activity(
        &mut self,
        reason_kind: StarterIssueReasonKind,
        activity_at: &str,
    ) {
        if reason_kind.rank() < self.reason_kind.rank() {
            self.reason_kind = reason_kind;
        }
        if is_newer_timestamp(activity_at, &self.last_activity_at) {
            self.last_activity_at = activity_at.to_string();
        }
    }

    fn record_session(
        &mut self,
        session_id: String,
        session_title: Option<String>,
        reason_kind: StarterIssueReasonKind,
        activity_at: String,
    ) {
        self.merge_reason_and_activity(reason_kind, &activity_at);
        self.session_ids.insert(session_id.clone());
        let replace_latest = match (&self.latest_session_activity_at, &self.latest_session_id) {
            (None, _) => true,
            (Some(current_at), Some(current_id)) => {
                match compare_timestamps_desc(&activity_at, current_at) {
                    Ordering::Less => true,
                    Ordering::Equal => session_id > *current_id,
                    Ordering::Greater => false,
                }
            }
            (Some(_), None) => true,
        };
        if replace_latest {
            self.latest_session_id = Some(session_id);
            self.latest_session_title = session_title;
            self.latest_session_activity_at = Some(activity_at);
        }
    }

    fn record_work_item(&mut self, reason_kind: StarterIssueReasonKind, activity_at: String) {
        self.merge_reason_and_activity(reason_kind, &activity_at);
        self.has_work_item_link = true;
    }

    fn link_source(&self) -> StarterIssueLinkSource {
        match (!self.session_ids.is_empty(), self.has_work_item_link) {
            (true, true) => StarterIssueLinkSource::SessionAndWorkItem,
            (true, false) => StarterIssueLinkSource::Session,
            (false, true) => StarterIssueLinkSource::WorkItem,
            (false, false) => StarterIssueLinkSource::Session,
        }
    }
}

fn is_valid_repo_segment(seg: &str) -> bool {
    !seg.is_empty()
        && !matches!(seg, "." | "..")
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn parse_explicit_repo_parts(owner: &str, repo: &str) -> Option<ExplicitRepo> {
    let o = owner.trim();
    let r = repo.trim();
    if !is_valid_repo_segment(o) || !is_valid_repo_segment(r) || o.eq_ignore_ascii_case("local") {
        return None;
    }
    let display = format!("{o}/{r}");
    let canonical = display.to_ascii_lowercase();
    Some(ExplicitRepo {
        display,
        canonical,
        host: None,
    })
}

fn parse_explicit_repo_slug(raw: &str) -> Option<ExplicitRepo> {
    let trimmed = raw.trim();
    let (owner, repo) = trimmed.split_once('/')?;
    if repo.contains('/') {
        return None;
    }
    parse_explicit_repo_parts(owner, repo)
}

fn strip_http_scheme(raw: &str) -> Option<(u16, &str)> {
    let bytes = raw.as_bytes();
    if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        Some((443, &raw[8..]))
    } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        Some((80, &raw[7..]))
    } else {
        None
    }
}

fn parse_port(raw: &str) -> Option<u16> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().filter(|&p| p > 0)
}

fn is_forbidden_host_literal(host_lower: &str) -> bool {
    if host_lower.is_empty()
        || host_lower == "issue.invalid"
        || host_lower.ends_with(".invalid")
        || host_lower == "localhost"
        || host_lower.ends_with(".localhost")
    {
        return true;
    }
    if let Ok(ip) = host_lower.parse::<std::net::IpAddr>() {
        return ip.is_loopback() || ip.is_unspecified();
    }
    false
}

fn parse_authority_host_key(authority: &str, default_port: Option<u16>) -> Option<String> {
    if authority.is_empty()
        || authority.contains('@')
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (host_raw, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if inside.is_empty() || inside.contains('[') || inside.contains(']') {
            return None;
        }
        inside.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if after.is_empty() {
            None
        } else {
            let port_str = after.strip_prefix(':')?;
            Some(parse_port(port_str)?)
        };
        (inside, port)
    } else {
        if authority.contains('[') || authority.contains(']') {
            return None;
        }
        let colon_count = authority.bytes().filter(|&b| b == b':').count();
        if colon_count > 1 {
            return None;
        }
        if let Some((h, p)) = authority.split_once(':') {
            (h, Some(parse_port(p)?))
        } else {
            (authority, None)
        }
    };
    let host_lower = host_raw.to_ascii_lowercase();
    if is_forbidden_host_literal(&host_lower) {
        return None;
    }
    let formatted_host = if host_lower.contains(':') {
        format!("[{host_lower}]")
    } else {
        host_lower
    };
    let effective_port = port.filter(|p| Some(*p) != default_port);
    Some(match effective_port {
        Some(p) => format!("{formatted_host}:{p}"),
        None => formatted_host,
    })
}

fn parse_valid_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (default_port, rest) = if let Some((def_port, after_scheme)) = strip_http_scheme(trimmed) {
        (Some(def_port), after_scheme)
    } else if trimmed.contains("://") {
        return None;
    } else {
        (None, trimmed)
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    parse_authority_host_key(authority, default_port)
}

fn resolve_explicit_project_repo(project: &ProjectRecord) -> Option<ExplicitRepo> {
    if project.archived_at.is_some() {
        return None;
    }
    let gh = project.github.as_ref()?;
    let explicit_host = ["host", "url", "htmlUrl"]
        .into_iter()
        .find_map(|k| gh.get(k).and_then(Value::as_str).and_then(parse_valid_host));
    if let (Some(owner), Some(name)) = (
        gh.get("owner").and_then(Value::as_str),
        gh.get("repo")
            .or_else(|| gh.get("name"))
            .and_then(Value::as_str),
    ) && let Some(mut parsed) = parse_explicit_repo_parts(owner, name)
    {
        parsed.host = explicit_host;
        return Some(parsed);
    }
    if let Some(slug) = gh
        .get("fullName")
        .or_else(|| gh.get("slug"))
        .and_then(Value::as_str)
        && let Some(mut parsed) = parse_explicit_repo_slug(slug)
    {
        parsed.host = explicit_host;
        return Some(parsed);
    }
    None
}

fn parse_issue_url(raw: &str) -> Option<ParsedIssueUrl> {
    let trimmed = raw.trim();
    let (default_port, rest) = strip_http_scheme(trimmed)?;
    let without_query_frag = rest.split(['?', '#']).next()?;
    let (authority, path) = without_query_frag.split_once('/')?;
    let host = parse_authority_host_key(authority, Some(default_port))?;
    let path_trimmed = path.trim_end_matches('/');
    let mut segs = path_trimmed.split('/');
    let owner = segs.next()?;
    let repo = segs.next()?;
    let kind = segs.next()?;
    let num_str = segs.next()?;
    if segs.next().is_some() || !kind.eq_ignore_ascii_case("issues") {
        return None;
    }
    let parsed_repo = parse_explicit_repo_parts(owner, repo)?;
    if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = num_str.parse::<i64>().ok().filter(|&n| n > 0)?;
    Some(ParsedIssueUrl {
        host,
        repo: parsed_repo.canonical,
        number,
    })
}

fn extract_explicit_repo_from_issue_obj(
    obj: &serde_json::Map<String, Value>,
) -> Option<Result<String, ()>> {
    let has_owner = obj.get("owner").is_some_and(|v| !v.is_null());
    let has_repo = obj.get("repo").is_some_and(|v| !v.is_null());
    let has_full = obj.get("fullName").is_some_and(|v| !v.is_null());
    let has_slug = obj.get("slug").is_some_and(|v| !v.is_null());
    if !has_owner && !has_repo && !has_full && !has_slug {
        return None;
    }
    if has_owner {
        let Some(owner) = obj.get("owner").and_then(Value::as_str) else {
            return Some(Err(()));
        };
        let Some(repo) = obj
            .get("repo")
            .or_else(|| obj.get("name"))
            .and_then(Value::as_str)
        else {
            return Some(Err(()));
        };
        return Some(
            parse_explicit_repo_parts(owner, repo)
                .map(|r| r.canonical)
                .ok_or(()),
        );
    }
    let raw_slug = obj
        .get("repo")
        .or_else(|| obj.get("fullName"))
        .or_else(|| obj.get("slug"))
        .and_then(Value::as_str);
    match raw_slug.and_then(parse_explicit_repo_slug) {
        Some(parsed) => Some(Ok(parsed.canonical)),
        None => Some(Err(())),
    }
}

fn verify_session_issue_link(
    raw_issue: &str,
    expected_canonical_repo: &str,
    expected_project_host: Option<&str>,
    synced_issue_hosts: &BTreeMap<i64, String>,
) -> Option<i64> {
    let parsed: Value = serde_json::from_str(raw_issue).ok()?;
    let obj = parsed.as_object()?;
    let number = obj
        .get("number")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)?;

    let mut proven = false;
    if let Some(url_val) = obj.get("url").filter(|v| !v.is_null()) {
        let url_str = url_val.as_str()?;
        let parsed_url = parse_issue_url(url_str)?;
        if parsed_url.number != number || parsed_url.repo != expected_canonical_repo {
            return None;
        }
        if let Some(proj_host) = expected_project_host
            && parsed_url.host != proj_host
        {
            return None;
        }
        if let Some(synced_host) = synced_issue_hosts.get(&number)
            && parsed_url.host != *synced_host
        {
            return None;
        }
        proven = true;
    }

    if let Some(repo_check) = extract_explicit_repo_from_issue_obj(obj) {
        let field_repo = repo_check.ok()?;
        if field_repo != expected_canonical_repo {
            return None;
        }
        proven = true;
    }

    proven.then_some(number)
}

pub fn session_issue_matches_cached_issue(
    parsed: &Value,
    cached_number: i64,
    cached_url: &str,
) -> bool {
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    let Some(number) = obj
        .get("number")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0 && n == cached_number)
    else {
        return false;
    };

    let has_url = obj.get("url").is_some_and(|v| !v.is_null());
    let has_html_url = obj.get("htmlUrl").is_some_and(|v| !v.is_null());
    let has_host = obj.get("host").is_some_and(|v| !v.is_null());
    let has_repository = obj.get("repository").is_some_and(|v| !v.is_null());
    let has_repo_fields = has_repository
        || obj.get("owner").is_some_and(|v| !v.is_null())
        || obj.get("repo").is_some_and(|v| !v.is_null())
        || obj.get("fullName").is_some_and(|v| !v.is_null())
        || obj.get("slug").is_some_and(|v| !v.is_null());

    if !has_url && !has_html_url && !has_host && !has_repo_fields {
        return true;
    }

    let Some(expected) = parse_issue_url(cached_url) else {
        return false;
    };
    if expected.number != number {
        return false;
    }

    if let Some(host_val) = obj.get("host").filter(|v| !v.is_null()) {
        let Some(host_key) = host_val.as_str().and_then(parse_valid_host) else {
            return false;
        };
        if host_key != expected.host {
            return false;
        }
    }

    for key in ["url", "htmlUrl"] {
        if let Some(url_val) = obj.get(key).filter(|v| !v.is_null()) {
            let Some(url_str) = url_val.as_str() else {
                return false;
            };
            let Some(parsed_url) = parse_issue_url(url_str) else {
                return false;
            };
            if parsed_url.number != number
                || parsed_url.repo != expected.repo
                || parsed_url.host != expected.host
            {
                return false;
            }
        }
    }

    if let Some(repo_val) = obj.get("repository").filter(|v| !v.is_null()) {
        let Some(parsed_repo) = repo_val.as_str().and_then(parse_explicit_repo_slug) else {
            return false;
        };
        if parsed_repo.canonical != expected.repo {
            return false;
        }
    }

    if let Some(repo_check) = extract_explicit_repo_from_issue_obj(obj) {
        let Ok(field_repo) = repo_check else {
            return false;
        };
        if field_repo != expected.repo {
            return false;
        }
    }

    true
}

fn verify_factory_item_issue_link(
    work_key: &str,
    state: &ItemState,
    expected_canonical_repo: &str,
) -> Option<i64> {
    match state.stage() {
        ItemStage::Candidate
        | ItemStage::Ignored
        | ItemStage::Merged
        | ItemStage::Rejected
        | ItemStage::Reverted => return None,
        ItemStage::Queued
        | ItemStage::Building
        | ItemStage::Verifying
        | ItemStage::Ready
        | ItemStage::Held
        | ItemStage::Watching
        | ItemStage::Failed => {}
    }
    if matches!(
        &state.data,
        StageData::Held {
            reason: HeldReason::IssueClosed,
            ..
        }
    ) {
        return None;
    }
    let trimmed_key = work_key.trim();
    let rest = trimmed_key
        .get(..6)
        .filter(|prefix| prefix.eq_ignore_ascii_case("issue:"))
        .and_then(|_| trimmed_key.get(6..))?
        .trim();
    let (repo_part, num_part) = rest.split_once('#')?;
    let wk_repo = parse_explicit_repo_slug(repo_part)?;
    if wk_repo.canonical != expected_canonical_repo {
        return None;
    }
    let num_trimmed = num_part.trim();
    if num_trimmed.is_empty() || !num_trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let wk_number = num_trimmed.parse::<i64>().ok().filter(|&n| n > 0)?;
    let state_repo = parse_explicit_repo_slug(&state.issue.repo)?;
    if state_repo.canonical != expected_canonical_repo {
        return None;
    }
    if state.issue.number != wk_number as u64 {
        return None;
    }
    Some(wk_number)
}

fn classify_inbox_kind(kind: &str) -> Option<StarterIssueReasonKind> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "approval" | "question" | "spec_approval" | "setup_change" | "triage" => {
            Some(StarterIssueReasonKind::NeedsConfirmation)
        }
        "run_failed" | "attach_failed" | "attach_stalled" | "conflict" | "cleanup_failed" => {
            Some(StarterIssueReasonKind::FailedWork)
        }
        _ => None,
    }
}

fn classify_factory_item_reason(state: &ItemState) -> StarterIssueReasonKind {
    if state
        .spec_approval
        .as_ref()
        .is_some_and(|spec| spec.state == SpecApprovalState::Pending)
    {
        return StarterIssueReasonKind::NeedsConfirmation;
    }
    match &state.data {
        StageData::Held {
            reason: HeldReason::NeedsHuman,
            ..
        } => StarterIssueReasonKind::NeedsConfirmation,
        StageData::Held { .. } | StageData::Failed { .. } => StarterIssueReasonKind::FailedWork,
        _ => StarterIssueReasonKind::LinkedOpen,
    }
}

fn is_bidi_or_format_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

pub fn sanitize_plain_text_title(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut normalized = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut prev_space = true;
    for ch in raw.chars() {
        if matches!(ch, '\r' | '\n' | '\t') || ch.is_whitespace() {
            if !prev_space {
                normalized.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_control() || is_bidi_or_format_control(ch) {
            continue;
        }
        normalized.push(ch);
        prev_space = false;
    }
    let trimmed = normalized.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    if max_chars == 1 {
        return "\u{2026}".to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars - 1).collect();
    format!("{}\u{2026}", prefix.trim_end())
}

fn parse_rfc3339_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn is_newer_timestamp(candidate: &str, current: &str) -> bool {
    compare_timestamps_desc(candidate, current) == Ordering::Less
}

fn compare_timestamps_desc(a: &str, b: &str) -> Ordering {
    match (parse_rfc3339_utc(a), parse_rfc3339_utc(b)) {
        (Some(da), Some(db)) => db.cmp(&da),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => b.cmp(a),
    }
}

fn max_timestamp(a: String, b: Option<&str>) -> String {
    match b {
        Some(other) if is_newer_timestamp(other, &a) => other.to_string(),
        _ => a,
    }
}

enum SyncCheck {
    Fresh {
        last_sync_at: String,
        last_sync_dt: DateTime<Utc>,
    },
    Failed {
        last_sync_at: Option<String>,
    },
    NeverSynced,
    Stale {
        last_sync_at: String,
    },
}

fn check_sync_state(
    conn: &Connection,
    project_id: &str,
    now: DateTime<Utc>,
    stale_after_sec: i64,
) -> Result<SyncCheck, DbError> {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT last_sync_at, last_error FROM github_sync_state WHERE project_id = ?1 LIMIT 1",
            [project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((raw_sync_at, raw_error)) = row else {
        return Ok(SyncCheck::NeverSynced);
    };
    let last_sync_at = raw_sync_at
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let has_error = raw_error.as_deref().is_some_and(|s| !s.trim().is_empty());
    if has_error {
        return Ok(SyncCheck::Failed { last_sync_at });
    }
    let Some(sync_at) = last_sync_at else {
        return Ok(SyncCheck::NeverSynced);
    };
    let Some(sync_dt) = parse_rfc3339_utc(&sync_at) else {
        return Ok(SyncCheck::NeverSynced);
    };
    if (now - sync_dt).num_seconds() > stale_after_sec {
        return Ok(SyncCheck::Stale {
            last_sync_at: sync_at,
        });
    }
    Ok(SyncCheck::Fresh {
        last_sync_at: sync_at,
        last_sync_dt: sync_dt,
    })
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

type OpenInboxSignalMaps = (
    BTreeMap<String, OpenInboxSignal>,
    BTreeMap<String, OpenInboxSignal>,
);

fn load_open_inbox_signals(
    conn: &Connection,
    project_id: &str,
) -> Result<OpenInboxSignalMaps, DbError> {
    let mut by_session: BTreeMap<String, OpenInboxSignal> = BTreeMap::new();
    let mut by_item: BTreeMap<String, OpenInboxSignal> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT kind, session_id, item_id, updated_at
         FROM inbox_items
         WHERE status = 'open'
           AND resolved_at IS NULL
           AND (project_id = ?1 OR project_id IS NULL)",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (kind, session_id, item_id, updated_at) in rows {
        let Some(reason_kind) = classify_inbox_kind(&kind) else {
            continue;
        };
        if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
            by_session
                .entry(sid)
                .and_modify(|sig| {
                    if reason_kind.rank() < sig.reason_kind.rank() {
                        sig.reason_kind = reason_kind;
                    }
                    if is_newer_timestamp(&updated_at, &sig.updated_at) {
                        sig.updated_at = updated_at.clone();
                    }
                })
                .or_insert_with(|| OpenInboxSignal {
                    reason_kind,
                    updated_at: updated_at.clone(),
                });
        }
        if let Some(iid) = item_id.filter(|s| !s.trim().is_empty()) {
            by_item
                .entry(iid)
                .and_modify(|sig| {
                    if reason_kind.rank() < sig.reason_kind.rank() {
                        sig.reason_kind = reason_kind;
                    }
                    if is_newer_timestamp(&updated_at, &sig.updated_at) {
                        sig.updated_at = updated_at.clone();
                    }
                })
                .or_insert_with(|| OpenInboxSignal {
                    reason_kind,
                    updated_at,
                });
        }
    }
    Ok((by_session, by_item))
}

fn load_latest_turn_by_linked_session(
    conn: &Connection,
    project_id: &str,
) -> Result<BTreeMap<String, (String, String)>, DbError> {
    let mut map = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT t.session_id, t.status, COALESCE(t.completed_at, t.started_at)
         FROM sessions s
         INNER JOIN turns t ON t.rowid = (
             SELECT latest.rowid FROM turns latest
             WHERE latest.session_id = s.id
             ORDER BY latest.started_at DESC, latest.rowid DESC
             LIMIT 1
         )
         WHERE s.project_id = ?1
           AND s.archived_at IS NULL
           AND s.issue IS NOT NULL
           AND TRIM(s.issue) != ''",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (session_id, status, activity_at) in rows {
        map.insert(session_id, (status, activity_at));
    }
    Ok(map)
}

fn factory_item_run_id(state: &ItemState) -> Option<&str> {
    match &state.data {
        StageData::Building { run, .. } => run.as_deref(),
        StageData::Verifying { run, .. } | StageData::Ready { run, .. } => Some(run.as_str()),
        StageData::Held { previous, .. } => match previous.as_ref() {
            HeldPreviousStage::Building { run, .. } => run.as_deref(),
            HeldPreviousStage::Verifying { run, .. } | HeldPreviousStage::Ready { run, .. } => {
                Some(run.as_str())
            }
        },
        _ => None,
    }
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn eq_opt_ignore_ascii_case(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((a, b), (Some(lhs), Some(rhs)) if lhs.eq_ignore_ascii_case(rhs))
}

fn match_af_signal_for_session<'a>(
    af_signals: &'a [StarterAfFailureSignal],
    af_run: Option<&str>,
    work_key: &str,
) -> Option<&'a StarterAfFailureSignal> {
    let run = non_empty_trimmed(af_run);
    let wk = non_empty_trimmed(Some(work_key)).filter(|k| *k != "work");
    let mut best: Option<&'a StarterAfFailureSignal> = None;
    for sig in af_signals {
        let run_match = run.is_some() && non_empty_trimmed(sig.run.as_deref()) == run;
        let card_match = eq_opt_ignore_ascii_case(non_empty_trimmed(sig.card_key.as_deref()), wk);
        if run_match || card_match {
            best = match best {
                Some(cur) if !is_newer_timestamp(&sig.updated_at, &cur.updated_at) => Some(cur),
                _ => Some(sig),
            };
        }
    }
    best
}

fn match_af_signal_for_factory_item<'a>(
    af_signals: &'a [StarterAfFailureSignal],
    item_id: &str,
    work_key: &str,
    state: &ItemState,
) -> Option<&'a StarterAfFailureSignal> {
    let run = non_empty_trimmed(factory_item_run_id(state));
    let req = non_empty_trimmed(state.last_request_id.as_deref());
    let wk = non_empty_trimmed(Some(work_key));
    let iid = non_empty_trimmed(Some(item_id));
    let mut best: Option<&'a StarterAfFailureSignal> = None;
    for sig in af_signals {
        let sig_run = non_empty_trimmed(sig.run.as_deref());
        let sig_card = non_empty_trimmed(sig.card_key.as_deref());
        let sig_req = non_empty_trimmed(sig.request_id.as_deref());
        let matched = (run.is_some() && sig_run == run)
            || (req.is_some() && sig_req == req)
            || eq_opt_ignore_ascii_case(sig_card, wk)
            || eq_opt_ignore_ascii_case(sig_card, iid);
        if matched {
            best = match best {
                Some(cur) if !is_newer_timestamp(&sig.updated_at, &cur.updated_at) => Some(cur),
                _ => Some(sig),
            };
        }
    }
    best
}

fn load_explicit_links(
    conn: &Connection,
    project_id: &str,
    expected_canonical_repo: &str,
    expected_project_host: Option<&str>,
    synced_issue_hosts: &BTreeMap<i64, String>,
    only_number: Option<i64>,
    af_signals: &[StarterAfFailureSignal],
) -> Result<BTreeMap<i64, CandidateAccumulator>, DbError> {
    let (inbox_by_session, inbox_by_item) = load_open_inbox_signals(conn, project_id)?;
    let latest_turns = load_latest_turn_by_linked_session(conn, project_id)?;

    let mut stmt = conn.prepare(
        "SELECT id, title, status, issue, work_key, af_run, updated_at, start_error
         FROM sessions
         WHERE project_id = ?1
           AND archived_at IS NULL
           AND issue IS NOT NULL
           AND TRIM(issue) != ''",
    )?;
    let session_rows = stmt
        .query_map([project_id], |r| {
            let start_error: Option<String> = r.get(7)?;
            let has_start_error = start_error
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty() && s != "null");
            Ok(LinkedSessionRow {
                id: r.get(0)?,
                title: r.get(1)?,
                status: r.get(2)?,
                issue_json: r.get(3)?,
                work_key: r.get(4)?,
                af_run: r.get(5)?,
                updated_at: r.get(6)?,
                has_start_error,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut candidates: BTreeMap<i64, CandidateAccumulator> = BTreeMap::new();

    for row in session_rows {
        let Some(number) = verify_session_issue_link(
            &row.issue_json,
            expected_canonical_repo,
            expected_project_host,
            synced_issue_hosts,
        ) else {
            continue;
        };
        if only_number.is_some_and(|target| target != number) {
            continue;
        }
        let mut reason = StarterIssueReasonKind::LinkedOpen;
        let mut activity_at = row.updated_at.clone();

        if let Some(sig) = inbox_by_session.get(&row.id) {
            if sig.reason_kind.rank() < reason.rank() {
                reason = sig.reason_kind;
            }
            activity_at = max_timestamp(activity_at, Some(&sig.updated_at));
        }
        if let Some(af_sig) =
            match_af_signal_for_session(af_signals, row.af_run.as_deref(), &row.work_key)
        {
            if StarterIssueReasonKind::FailedWork.rank() < reason.rank() {
                reason = StarterIssueReasonKind::FailedWork;
            }
            activity_at = max_timestamp(activity_at, Some(&af_sig.updated_at));
        }
        let session_failed = matches!(
            row.status.trim().to_ascii_lowercase().as_str(),
            "failed" | "error"
        ) || row.has_start_error;
        if session_failed && StarterIssueReasonKind::FailedWork.rank() < reason.rank() {
            reason = StarterIssueReasonKind::FailedWork;
        }
        if let Some((turn_status, turn_at)) = latest_turns.get(&row.id) {
            activity_at = max_timestamp(activity_at, Some(turn_at));
            if turn_status.trim().eq_ignore_ascii_case("failed")
                && StarterIssueReasonKind::FailedWork.rank() < reason.rank()
            {
                reason = StarterIssueReasonKind::FailedWork;
            }
        }

        let clean_session_title = row
            .title
            .as_deref()
            .map(|t| sanitize_plain_text_title(t, MAX_STARTER_ISSUE_TITLE_CHARS))
            .filter(|t| !t.is_empty());

        candidates
            .entry(number)
            .and_modify(|acc| {
                acc.record_session(
                    row.id.clone(),
                    clean_session_title.clone(),
                    reason,
                    activity_at.clone(),
                );
            })
            .or_insert_with(|| {
                let mut acc = CandidateAccumulator::new(reason, activity_at.clone());
                acc.record_session(row.id, clean_session_title, reason, activity_at);
                acc
            });
    }

    if table_exists(conn, "factory_items")? {
        let mut fstmt = conn.prepare(
            "SELECT id, work_key, item, updated_at
             FROM factory_items
             WHERE project_id = ?1",
        )?;
        let frows = fstmt
            .query_map([project_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (item_id, work_key, raw_item, updated_at) in frows {
            let Ok(state) = serde_json::from_str::<ItemState>(&raw_item) else {
                continue;
            };
            let Some(number) =
                verify_factory_item_issue_link(&work_key, &state, expected_canonical_repo)
            else {
                continue;
            };
            if only_number.is_some_and(|target| target != number) {
                continue;
            }
            let mut reason = classify_factory_item_reason(&state);
            let mut activity_at = updated_at;
            if let Some(sig) = inbox_by_item.get(&item_id) {
                if sig.reason_kind.rank() < reason.rank() {
                    reason = sig.reason_kind;
                }
                activity_at = max_timestamp(activity_at, Some(&sig.updated_at));
            }
            if let Some(af_sig) =
                match_af_signal_for_factory_item(af_signals, &item_id, &work_key, &state)
            {
                if StarterIssueReasonKind::FailedWork.rank() < reason.rank() {
                    reason = StarterIssueReasonKind::FailedWork;
                }
                activity_at = max_timestamp(activity_at, Some(&af_sig.updated_at));
            }
            candidates
                .entry(number)
                .and_modify(|acc| {
                    acc.record_work_item(reason, activity_at.clone());
                })
                .or_insert_with(|| {
                    let mut acc = CandidateAccumulator::new(reason, activity_at.clone());
                    acc.record_work_item(reason, activity_at);
                    acc
                });
        }
    }

    Ok(candidates)
}

fn load_synced_issue_rows(
    conn: &Connection,
    project_id: &str,
) -> Result<BTreeMap<i64, SyncedIssueRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT number, title, state, url, synced_at
         FROM github_issues
         WHERE project_id = ?1",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok(SyncedIssueRow {
                number: r.get(0)?,
                title: r.get(1)?,
                state: r.get(2)?,
                url: r.get(3)?,
                synced_at: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut map = BTreeMap::new();
    for row in rows {
        map.insert(row.number, row);
    }
    Ok(map)
}

fn load_single_synced_issue_row(
    conn: &Connection,
    project_id: &str,
    number: i64,
) -> Result<Option<SyncedIssueRow>, DbError> {
    conn.query_row(
        "SELECT number, title, state, url, synced_at
         FROM github_issues
         WHERE project_id = ?1 AND number = ?2
         LIMIT 1",
        rusqlite::params![project_id, number],
        |r| {
            Ok(SyncedIssueRow {
                number: r.get(0)?,
                title: r.get(1)?,
                state: r.get(2)?,
                url: r.get(3)?,
                synced_at: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn build_starter_item(
    repo: &ExplicitRepo,
    issue: &SyncedIssueRow,
    acc: &CandidateAccumulator,
) -> StarterIssueItem {
    StarterIssueItem {
        repo: repo.display.clone(),
        number: issue.number,
        title: sanitize_plain_text_title(&issue.title, MAX_STARTER_ISSUE_TITLE_CHARS),
        state: "open".to_string(),
        reason_kind: acc.reason_kind,
        last_activity_at: acc.last_activity_at.clone(),
        latest_session_id: acc.latest_session_id.clone(),
        latest_session_title: acc.latest_session_title.clone(),
        linked_session_count: acc.session_ids.len(),
        link_source: acc.link_source(),
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn parse_valid_host_for_test(raw: &str) -> Option<String> {
    parse_valid_host(raw)
}

#[cfg(any(test, feature = "test-support"))]
pub fn parse_issue_url_for_test(raw: &str) -> Option<(String, String, i64)> {
    parse_issue_url(raw).map(|p| (p.host, p.repo, p.number))
}

#[cfg(any(test, feature = "test-support"))]
pub fn load_latest_turn_by_linked_session_for_test(
    conn: &Connection,
    project_id: &str,
) -> Result<BTreeMap<String, (String, String)>, DbError> {
    load_latest_turn_by_linked_session(conn, project_id)
}

impl crate::DeliveryDb<'_> {
    pub fn list_starter_issues(
        &self,
        project_id: &str,
        limit: usize,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssuesListResponse, DbError> {
        self.list_starter_issues_at_inner(
            project_id,
            limit,
            Utc::now(),
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            af_signals,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_starter_issues_at(
        &self,
        project_id: &str,
        limit: usize,
        now: DateTime<Utc>,
        stale_after_sec: i64,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssuesListResponse, DbError> {
        self.list_starter_issues_at_inner(project_id, limit, now, stale_after_sec, af_signals)
    }

    fn list_starter_issues_at_inner(
        &self,
        project_id: &str,
        limit: usize,
        now: DateTime<Utc>,
        stale_after_sec: i64,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssuesListResponse, DbError> {
        let clamped_limit = limit.clamp(1, MAX_STARTER_ISSUES_LIMIT);
        let stale_ttl = stale_after_sec.max(1);
        self.with_conn(|conn| {
            let project = get_project_on_conn(conn, project_id)?;
            let Some(repo) = resolve_explicit_project_repo(&project) else {
                return Ok(StarterIssuesListResponse {
                    status: StarterIssuesStatus::Unlinked,
                    repo: None,
                    synced_at: None,
                    stale_after_sec: stale_ttl,
                    items: Vec::new(),
                });
            };
            let (last_sync_at, last_sync_dt) =
                match check_sync_state(conn, project_id, now, stale_ttl)? {
                    SyncCheck::Fresh {
                        last_sync_at,
                        last_sync_dt,
                    } => (last_sync_at, last_sync_dt),
                    SyncCheck::Failed { last_sync_at } => {
                        return Ok(StarterIssuesListResponse {
                            status: StarterIssuesStatus::SyncFailed,
                            repo: Some(repo.display),
                            synced_at: last_sync_at,
                            stale_after_sec: stale_ttl,
                            items: Vec::new(),
                        });
                    }
                    SyncCheck::NeverSynced => {
                        return Ok(StarterIssuesListResponse {
                            status: StarterIssuesStatus::NeverSynced,
                            repo: Some(repo.display),
                            synced_at: None,
                            stale_after_sec: stale_ttl,
                            items: Vec::new(),
                        });
                    }
                    SyncCheck::Stale { last_sync_at } => {
                        return Ok(StarterIssuesListResponse {
                            status: StarterIssuesStatus::Stale,
                            repo: Some(repo.display),
                            synced_at: Some(last_sync_at),
                            stale_after_sec: stale_ttl,
                            items: Vec::new(),
                        });
                    }
                };

            let issues = load_synced_issue_rows(conn, project_id)?;
            let mut synced_issue_hosts = BTreeMap::new();
            for (number, issue) in &issues {
                if let Some(parsed_url) = parse_issue_url(&issue.url)
                    && parsed_url.repo == repo.canonical
                    && parsed_url.number == *number
                    && repo
                        .host
                        .as_deref()
                        .is_none_or(|proj_host| proj_host == parsed_url.host)
                {
                    synced_issue_hosts.insert(*number, parsed_url.host);
                }
            }
            let links = load_explicit_links(
                conn,
                project_id,
                &repo.canonical,
                repo.host.as_deref(),
                &synced_issue_hosts,
                None,
                af_signals,
            )?;
            if links.is_empty() {
                return Ok(StarterIssuesListResponse {
                    status: StarterIssuesStatus::Ok,
                    repo: Some(repo.display),
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    items: Vec::new(),
                });
            }

            let mut items = Vec::new();
            for (number, acc) in &links {
                let Some(issue) = issues.get(number) else {
                    continue;
                };
                if !issue.state.trim().eq_ignore_ascii_case("open") {
                    continue;
                }
                if !synced_issue_hosts.contains_key(number) {
                    continue;
                }
                let Some(issue_synced_dt) = parse_rfc3339_utc(&issue.synced_at) else {
                    continue;
                };
                if issue_synced_dt < last_sync_dt {
                    continue;
                }
                items.push(build_starter_item(&repo, issue, acc));
            }

            items.sort_by(|a, b| {
                a.reason_kind
                    .rank()
                    .cmp(&b.reason_kind.rank())
                    .then_with(|| compare_timestamps_desc(&a.last_activity_at, &b.last_activity_at))
                    .then_with(|| b.number.cmp(&a.number))
            });
            items.truncate(clamped_limit);

            Ok(StarterIssuesListResponse {
                status: StarterIssuesStatus::Ok,
                repo: Some(repo.display),
                synced_at: Some(last_sync_at),
                stale_after_sec: stale_ttl,
                items,
            })
        })
    }

    pub fn revalidate_starter_issue(
        &self,
        project_id: &str,
        number: i64,
        expected_repo: Option<&str>,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssueRevalidationResponse, DbError> {
        self.revalidate_starter_issue_at_inner(
            project_id,
            number,
            expected_repo,
            Utc::now(),
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            af_signals,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn revalidate_starter_issue_at(
        &self,
        project_id: &str,
        number: i64,
        expected_repo: Option<&str>,
        now: DateTime<Utc>,
        stale_after_sec: i64,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssueRevalidationResponse, DbError> {
        self.revalidate_starter_issue_at_inner(
            project_id,
            number,
            expected_repo,
            now,
            stale_after_sec,
            af_signals,
        )
    }

    fn revalidate_starter_issue_at_inner(
        &self,
        project_id: &str,
        number: i64,
        expected_repo: Option<&str>,
        now: DateTime<Utc>,
        stale_after_sec: i64,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssueRevalidationResponse, DbError> {
        if number <= 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Issue number must be a positive integer".to_string(),
            });
        }
        let stale_ttl = stale_after_sec.max(1);
        self.with_conn(|conn| {
            let project = get_project_on_conn(conn, project_id)?;
            let Some(repo) = resolve_explicit_project_repo(&project) else {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::Unlinked,
                    repo: None,
                    number,
                    synced_at: None,
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            };
            if let Some(raw_expected) = expected_repo.map(str::trim).filter(|s| !s.is_empty()) {
                let matches_repo = parse_explicit_repo_slug(raw_expected)
                    .is_some_and(|parsed| parsed.canonical == repo.canonical);
                if !matches_repo {
                    return Ok(StarterIssueRevalidationResponse {
                        valid: false,
                        status: StarterIssueRevalidationStatus::RepoMismatch,
                        repo: Some(repo.display),
                        number,
                        synced_at: None,
                        stale_after_sec: stale_ttl,
                        item: None,
                    });
                }
            }
            let (last_sync_at, last_sync_dt) =
                match check_sync_state(conn, project_id, now, stale_ttl)? {
                    SyncCheck::Fresh {
                        last_sync_at,
                        last_sync_dt,
                    } => (last_sync_at, last_sync_dt),
                    SyncCheck::Failed { last_sync_at } => {
                        return Ok(StarterIssueRevalidationResponse {
                            valid: false,
                            status: StarterIssueRevalidationStatus::SyncFailed,
                            repo: Some(repo.display),
                            number,
                            synced_at: last_sync_at,
                            stale_after_sec: stale_ttl,
                            item: None,
                        });
                    }
                    SyncCheck::NeverSynced => {
                        return Ok(StarterIssueRevalidationResponse {
                            valid: false,
                            status: StarterIssueRevalidationStatus::NeverSynced,
                            repo: Some(repo.display),
                            number,
                            synced_at: None,
                            stale_after_sec: stale_ttl,
                            item: None,
                        });
                    }
                    SyncCheck::Stale { last_sync_at } => {
                        return Ok(StarterIssueRevalidationResponse {
                            valid: false,
                            status: StarterIssueRevalidationStatus::Stale,
                            repo: Some(repo.display),
                            number,
                            synced_at: Some(last_sync_at),
                            stale_after_sec: stale_ttl,
                            item: None,
                        });
                    }
                };

            let single_issue = load_single_synced_issue_row(conn, project_id, number)?;
            let mut synced_issue_hosts = BTreeMap::new();
            if let Some(ref issue) = single_issue
                && let Some(parsed_url) = parse_issue_url(&issue.url)
                && parsed_url.repo == repo.canonical
                && parsed_url.number == number
                && repo
                    .host
                    .as_deref()
                    .is_none_or(|proj_host| proj_host == parsed_url.host)
            {
                synced_issue_hosts.insert(number, parsed_url.host);
            }

            let links = load_explicit_links(
                conn,
                project_id,
                &repo.canonical,
                repo.host.as_deref(),
                &synced_issue_hosts,
                Some(number),
                af_signals,
            )?;
            let Some(acc) = links.get(&number) else {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::NotLinked,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            };

            let Some(issue) = single_issue else {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::NotFound,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            };
            let Some(parsed_url) = parse_issue_url(&issue.url) else {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::RepoMismatch,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            };
            if parsed_url.repo != repo.canonical
                || parsed_url.number != number
                || repo
                    .host
                    .as_deref()
                    .is_some_and(|proj_host| proj_host != parsed_url.host)
            {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::RepoMismatch,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            }
            let Some(issue_synced_dt) = parse_rfc3339_utc(&issue.synced_at) else {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::Stale,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            };
            if issue_synced_dt < last_sync_dt {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::Stale,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            }
            if !issue.state.trim().eq_ignore_ascii_case("open") {
                return Ok(StarterIssueRevalidationResponse {
                    valid: false,
                    status: StarterIssueRevalidationStatus::Closed,
                    repo: Some(repo.display),
                    number,
                    synced_at: Some(last_sync_at),
                    stale_after_sec: stale_ttl,
                    item: None,
                });
            }

            let item = build_starter_item(&repo, &issue, acc);
            Ok(StarterIssueRevalidationResponse {
                valid: true,
                status: StarterIssueRevalidationStatus::Ok,
                repo: Some(repo.display),
                number,
                synced_at: Some(last_sync_at),
                stale_after_sec: stale_ttl,
                item: Some(item),
            })
        })
    }
}
