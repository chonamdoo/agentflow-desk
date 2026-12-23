use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use af_factory_core::{
    HeldPreviousStage, HeldReason, ItemStage, ItemState, SpecApprovalState, StageData,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};
use crate::models::ProjectRecord;
use crate::read::get_project_on_conn;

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

impl DeskDb {
    pub fn list_starter_issues(
        &self,
        project_id: &str,
        limit: usize,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssuesListResponse, DbError> {
        self.list_starter_issues_at(
            project_id,
            limit,
            Utc::now(),
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            af_signals,
        )
    }

    fn list_starter_issues_at(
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
        self.revalidate_starter_issue_at(
            project_id,
            number,
            expected_repo,
            Utc::now(),
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            af_signals,
        )
    }

    fn revalidate_starter_issue_at(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::migrations_dir;
    use af_factory_core::{IssueRef, SpecApprovalRecord};
    use chrono::Duration;
    use rusqlite::params;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDbDir(PathBuf);

    impl Drop for TempDbDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open_test_db(label: &str) -> (DeskDb, TempDbDir) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-db-{label}-{}-{}-{nanos}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create temp db dir");
        let db = DeskDb::open(&dir.join("test.db"), Some(&migrations_dir())).expect("open test db");
        (db, TempDbDir(dir))
    }

    fn seed_project(db: &DeskDb, id: &str, github: Option<Value>, archived_at: Option<&str>) {
        let now = "2026-12-13T03:00:00Z";
        let gh_str = github.map(|v| serde_json::to_string(&v).expect("github json"));
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, autonomy_mode, vision_path, kill_switch, pinned, sort_order, github, created_at, updated_at, archived_at)
                 VALUES (?1, 'github', ?2, ?2, '/tmp/demo', 1, 'assisted', 'VISION.md', 0, 0, 0, ?3, ?4, ?4, ?5)",
                params![id, id, gh_str, now, archived_at],
            )?;
            Ok(())
        })
        .expect("seed project");
    }

    fn seed_sync_state(
        db: &DeskDb,
        project_id: &str,
        last_sync_at: Option<&str>,
        last_error: Option<&str>,
    ) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO github_sync_state (project_id, last_sync_at, last_error, updated_at)
                 VALUES (?1, ?2, ?3, '2026-12-13T03:00:00Z')",
                params![project_id, last_sync_at, last_error],
            )?;
            Ok(())
        })
        .expect("seed sync state");
    }

    struct SeedIssue<'a> {
        project_id: &'a str,
        number: i64,
        title: &'a str,
        state: &'a str,
        url: &'a str,
        body: &'a str,
        synced_at: &'a str,
    }

    fn seed_issue(db: &DeskDb, issue: SeedIssue<'_>) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO github_issues (project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '[]', 'tester', ?6, 7, ?7, ?7, NULL, NULL, ?7)",
                params![
                    issue.project_id,
                    issue.number,
                    issue.title,
                    issue.state,
                    issue.url,
                    issue.body,
                    issue.synced_at
                ],
            )?;
            Ok(())
        })
        .expect("seed issue");
    }

    struct SeedSession<'a> {
        id: &'a str,
        project_id: &'a str,
        title: Option<&'a str>,
        status: &'a str,
        issue: Option<Value>,
        updated_at: &'a str,
        archived_at: Option<&'a str>,
        start_error: Option<&'a str>,
    }

    fn seed_session(db: &DeskDb, session: SeedSession<'_>) {
        let issue_str = session
            .issue
            .map(|v| serde_json::to_string(&v).expect("issue json"));
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, plan_mode, status, cwd, issue, created_at, updated_at, archived_at, start_error)
                 VALUES (?1, ?2, 'coding', '{\"kind\":\"human\"}', 'work', 'work', '{}', ?3, 'claude', 'supervised', 0, ?4, '/tmp/demo', ?5, ?6, ?6, ?7, ?8)",
                params![
                    session.id,
                    session.project_id,
                    session.title,
                    session.status,
                    issue_str,
                    session.updated_at,
                    session.archived_at,
                    session.start_error
                ],
            )?;
            Ok(())
        })
        .expect("seed session");
    }

    struct SeedInbox<'a> {
        id: &'a str,
        kind: &'a str,
        status: &'a str,
        project_id: &'a str,
        session_id: Option<&'a str>,
        item_id: Option<&'a str>,
        updated_at: &'a str,
    }

    fn seed_inbox(db: &DeskDb, inbox: SeedInbox<'_>) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, item_id, attempts, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'normal', 'normal', 'inbox title', ?4, ?5, ?6, 0, ?7, ?7)",
                params![
                    inbox.id,
                    inbox.kind,
                    inbox.status,
                    inbox.project_id,
                    inbox.session_id,
                    inbox.item_id,
                    inbox.updated_at
                ],
            )?;
            Ok(())
        })
        .expect("seed inbox");
    }

    fn seed_turn(
        db: &DeskDb,
        session_id: &str,
        turn_id: &str,
        status: &str,
        started_at: &str,
        completed_at: Option<&str>,
    ) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, 't-main', ?2)",
                params![session_id, started_at],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES (?1, ?2, 't-main', ?3, ?4, ?5)",
                params![session_id, turn_id, status, started_at, completed_at],
            )?;
            Ok(())
        })
        .expect("seed turn");
    }

    fn seed_factory_item(
        db: &DeskDb,
        id: &str,
        project_id: &str,
        work_key: &str,
        state: &ItemState,
        updated_at: &str,
    ) {
        let item_json = serde_json::to_string(state).expect("item json");
        let stage = state.stage().as_str().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)",
                params![id, project_id, stage, work_key, item_json, updated_at],
            )?;
            Ok(())
        })
        .expect("seed factory item");
    }

    #[test]
    fn sanitize_plain_text_title_strips_controls_bidi_and_truncates_utf8() {
        let raw = "  \u{202E}<script>alert(1)</script>\n\t/deploy\x00 rm -rf  ";
        let clean = sanitize_plain_text_title(raw, 140);
        assert_eq!(clean, "<script>alert(1)</script> /deploy rm -rf");
        assert!(!clean.chars().any(char::is_control));

        let long = "한글제목 ".repeat(50);
        let truncated = sanitize_plain_text_title(&long, 20);
        assert!(truncated.chars().count() <= 20);
        assert!(truncated.ends_with('\u{2026}'));
    }

    #[test]
    fn list_filters_cross_repo_unlinked_closed_stale_and_ranks_deterministically() {
        let (db, _dir) = open_test_db("starter-issues-rank");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:05:00Z";
        let older_sync = "2026-12-13T02:55:00Z";

        seed_project(
            &db,
            "p1",
            Some(json!({ "owner": "Example-Org", "repo": "Demo-App" })),
            None,
        );
        seed_sync_state(&db, "p1", Some(synced), None);

        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 10,
                title: "Linked open older",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/10",
                body: "SECRET BODY 10",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 11,
                title: "Failed turn issue",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/11",
                body: "SECRET BODY 11",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 12,
                title: "Approval needed\n<script>x</script>",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/12",
                body: "SECRET BODY 12",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 13,
                title: "Unlinked open issue",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/13",
                body: "SECRET BODY 13",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 14,
                title: "Closed linked issue",
                state: "closed",
                url: "https://github.com/example-org/demo-app/issues/14",
                body: "SECRET BODY 14",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 15,
                title: "Dropped from latest sync",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/15",
                body: "SECRET BODY 15",
                synced_at: older_sync,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 16,
                title: "Linked open tie-break lower",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/16",
                body: "SECRET BODY 16",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 17,
                title: "Same number other repo",
                state: "open",
                url: "https://github.com/example-org/demo-app/issues/17",
                body: "SECRET BODY 17",
                synced_at: synced,
            },
        );

        seed_session(
            &db,
            SeedSession {
                id: "s-10",
                project_id: "p1",
                title: Some("Session 10"),
                status: "idle",
                issue: Some(
                    json!({ "number": 10, "url": "https://github.com/example-org/demo-app/issues/10" }),
                ),
                updated_at: "2026-12-13T03:04:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-11",
                project_id: "p1",
                title: Some("Session 11"),
                status: "idle",
                issue: Some(
                    json!({ "number": 11, "url": "https://github.com/example-org/demo-app/issues/11" }),
                ),
                updated_at: "2026-12-13T03:01:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_turn(
            &db,
            "s-11",
            "turn-1",
            "failed",
            "2026-12-13T03:02:00Z",
            Some("2026-12-13T03:02:30Z"),
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-12-a",
                project_id: "p1",
                title: Some("Older 12"),
                status: "idle",
                issue: Some(
                    json!({ "number": 12, "url": "https://github.com/example-org/demo-app/issues/12" }),
                ),
                updated_at: "2026-12-13T03:00:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-12-b",
                project_id: "p1",
                title: Some("Newer 12\x00"),
                status: "idle",
                issue: Some(
                    json!({ "number": 12, "url": "https://github.com/example-org/demo-app/issues/12" }),
                ),
                updated_at: "2026-12-13T03:03:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_inbox(
            &db,
            SeedInbox {
                id: "inb-12",
                kind: "approval",
                status: "open",
                project_id: "p1",
                session_id: Some("s-12-a"),
                item_id: None,
                updated_at: "2026-12-13T03:03:30Z",
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-14",
                project_id: "p1",
                title: Some("Closed session"),
                status: "idle",
                issue: Some(
                    json!({ "number": 14, "url": "https://github.com/example-org/demo-app/issues/14" }),
                ),
                updated_at: "2026-12-13T03:04:30Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-15",
                project_id: "p1",
                title: Some("Stale row session"),
                status: "idle",
                issue: Some(
                    json!({ "number": 15, "url": "https://github.com/example-org/demo-app/issues/15" }),
                ),
                updated_at: "2026-12-13T03:04:40Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-16",
                project_id: "p1",
                title: Some("Session 16"),
                status: "idle",
                issue: Some(
                    json!({ "number": 16, "url": "https://github.com/example-org/demo-app/issues/16" }),
                ),
                updated_at: "2026-12-13T03:01:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-17-other-repo",
                project_id: "p1",
                title: Some("Other repo link"),
                status: "idle",
                issue: Some(
                    json!({ "number": 17, "url": "https://github.com/other-org/other-app/issues/17" }),
                ),
                updated_at: "2026-12-13T03:04:50Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-17-invalid-url",
                project_id: "p1",
                title: Some("Fallback invalid URL"),
                status: "idle",
                issue: Some(json!({ "number": 17, "url": "https://issue.invalid/p1/issues/17" })),
                updated_at: "2026-12-13T03:04:51Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-13-title-only",
                project_id: "p1",
                title: Some("fix #13 without explicit link"),
                status: "idle",
                issue: None,
                updated_at: "2026-12-13T03:04:55Z",
                archived_at: None,
                start_error: None,
            },
        );

        let res = db
            .list_starter_issues_at("p1", 10, now, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC, &[])
            .expect("list starter issues");
        assert_eq!(res.status, StarterIssuesStatus::Ok);
        assert_eq!(res.repo.as_deref(), Some("Example-Org/Demo-App"));
        assert_eq!(res.synced_at.as_deref(), Some(synced));
        assert_eq!(res.items.len(), 3);

        assert_eq!(res.items[0].number, 12);
        assert_eq!(
            res.items[0].reason_kind,
            StarterIssueReasonKind::NeedsConfirmation
        );
        assert_eq!(res.items[0].linked_session_count, 2);
        assert_eq!(res.items[0].latest_session_id.as_deref(), Some("s-12-a"));
        assert_eq!(res.items[0].title, "Approval needed <script>x</script>");
        assert_eq!(res.items[0].state, "open");

        assert_eq!(res.items[1].number, 11);
        assert_eq!(res.items[1].reason_kind, StarterIssueReasonKind::FailedWork);
        assert_eq!(res.items[1].linked_session_count, 1);

        assert_eq!(res.items[2].number, 10);
        assert_eq!(res.items[2].reason_kind, StarterIssueReasonKind::LinkedOpen);

        let serialized = serde_json::to_string(&res).expect("serialize");
        assert!(!serialized.contains("SECRET BODY"));
        assert!(!serialized.contains("\"body\""));
        assert!(!serialized.contains("\"comments\""));

        let stale_now = now + Duration::seconds(901);
        let stale_res = db
            .list_starter_issues_at(
                "p1",
                3,
                stale_now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("stale list");
        assert_eq!(stale_res.status, StarterIssuesStatus::Stale);
        assert!(stale_res.items.is_empty());
    }

    #[test]
    fn verified_factory_work_items_included_only_with_same_repo_and_active_stage() {
        let (db, _dir) = open_test_db("starter-issues-factory");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:08:00Z";

        seed_project(
            &db,
            "p1",
            Some(json!({ "owner": "acme", "repo": "desk" })),
            None,
        );
        seed_sync_state(&db, "p1", Some(synced), None);
        for num in [20, 21, 22, 23] {
            seed_issue(
                &db,
                SeedIssue {
                    project_id: "p1",
                    number: num,
                    title: &format!("Issue {num}"),
                    state: "open",
                    url: &format!("https://github.com/acme/desk/issues/{num}"),
                    body: "BODY NEVER RETURNED",
                    synced_at: synced,
                },
            );
        }

        let valid_state = ItemState {
            id: "fi-20".to_string(),
            issue: IssueRef {
                repo: "acme/desk".to_string(),
                number: 20,
                title: "Issue 20".to_string(),
                author: "dev".to_string(),
                labels: Vec::new(),
                created_at: 100,
            },
            work_type: None,
            trust: None,
            last_request_id: None,
            protected_touched: false,
            retry_count: 0,
            provider: None,
            spec_approval: Some(SpecApprovalRecord {
                state: SpecApprovalState::Pending,
                requested_at: None,
                decided_at: None,
                by: None,
                feedback: None,
                rounds: 1,
            }),
            post_merge: None,
            data: StageData::Queued {
                request_id: "req-20".to_string(),
                resume_required: false,
            },
        };
        seed_factory_item(
            &db,
            "fi-20",
            "p1",
            "issue:acme/desk#20",
            &valid_state,
            "2026-12-13T03:07:00Z",
        );

        let wrong_repo_state = ItemState {
            id: "fi-21".to_string(),
            issue: IssueRef {
                repo: "other/repo".to_string(),
                number: 21,
                title: "Issue 21".to_string(),
                author: "dev".to_string(),
                labels: Vec::new(),
                created_at: 100,
            },
            work_type: None,
            trust: None,
            last_request_id: None,
            protected_touched: false,
            retry_count: 0,
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Queued {
                request_id: "req-21".to_string(),
                resume_required: false,
            },
        };
        seed_factory_item(
            &db,
            "fi-21",
            "p1",
            "issue:other/repo#21",
            &wrong_repo_state,
            "2026-12-13T03:07:30Z",
        );

        let candidate_only = ItemState::candidate(
            "fi-22",
            IssueRef {
                repo: "acme/desk".to_string(),
                number: 22,
                title: "Issue 22".to_string(),
                author: "dev".to_string(),
                labels: Vec::new(),
                created_at: 100,
            },
        );
        seed_factory_item(
            &db,
            "fi-22",
            "p1",
            "issue:acme/desk#22",
            &candidate_only,
            "2026-12-13T03:07:40Z",
        );

        let manual_item = ItemState {
            id: "fi-23".to_string(),
            issue: IssueRef {
                repo: "local".to_string(),
                number: 23,
                title: "Manual task".to_string(),
                author: "dev".to_string(),
                labels: Vec::new(),
                created_at: 100,
            },
            work_type: None,
            trust: None,
            last_request_id: None,
            protected_touched: false,
            retry_count: 0,
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Queued {
                request_id: "req-23".to_string(),
                resume_required: false,
            },
        };
        seed_factory_item(
            &db,
            "fi-23",
            "p1",
            "manual-task-23",
            &manual_item,
            "2026-12-13T03:07:50Z",
        );

        let res = db
            .list_starter_issues_at("p1", 3, now, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC, &[])
            .expect("list factory starter issues");
        assert_eq!(res.status, StarterIssuesStatus::Ok);
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].number, 20);
        assert_eq!(
            res.items[0].reason_kind,
            StarterIssueReasonKind::NeedsConfirmation
        );
        assert_eq!(res.items[0].link_source, StarterIssueLinkSource::WorkItem);
        assert_eq!(res.items[0].linked_session_count, 0);
        assert!(res.items[0].latest_session_id.is_none());
    }

    #[test]
    fn revalidation_detects_closed_repo_mismatch_unlinked_and_sync_failed() {
        let (db, _dir) = open_test_db("starter-issues-revalidate");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:09:00Z";

        seed_project(
            &db,
            "p1",
            Some(json!({ "owner": "acme", "repo": "desk" })),
            None,
        );
        seed_sync_state(&db, "p1", Some(synced), None);
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 42,
                title: "Login white screen",
                state: "open",
                url: "https://github.com/acme/desk/issues/42",
                body: "PRIVATE BODY",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 43,
                title: "Unlinked open",
                state: "open",
                url: "https://github.com/acme/desk/issues/43",
                body: "PRIVATE BODY 43",
                synced_at: synced,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-42",
                project_id: "p1",
                title: Some("Fix login"),
                status: "idle",
                issue: Some(
                    json!({ "number": 42, "url": "https://github.com/acme/desk/issues/42" }),
                ),
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: None,
                start_error: None,
            },
        );

        let ok = db
            .revalidate_starter_issue_at(
                "p1",
                42,
                Some("ACME/DESK"),
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("revalidate ok");
        assert!(ok.valid);
        assert_eq!(ok.status, StarterIssueRevalidationStatus::Ok);
        assert_eq!(ok.item.as_ref().map(|i| i.number), Some(42));

        let mismatch = db
            .revalidate_starter_issue_at(
                "p1",
                42,
                Some("other/desk"),
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("revalidate mismatch");
        assert!(!mismatch.valid);
        assert_eq!(
            mismatch.status,
            StarterIssueRevalidationStatus::RepoMismatch
        );
        assert!(mismatch.item.is_none());

        let unlinked_issue = db
            .revalidate_starter_issue_at(
                "p1",
                43,
                Some("acme/desk"),
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("revalidate not linked");
        assert!(!unlinked_issue.valid);
        assert_eq!(
            unlinked_issue.status,
            StarterIssueRevalidationStatus::NotLinked
        );

        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 42,
                title: "Login white screen",
                state: "closed",
                url: "https://github.com/acme/desk/issues/42",
                body: "PRIVATE BODY",
                synced_at: synced,
            },
        );
        let closed = db
            .revalidate_starter_issue_at(
                "p1",
                42,
                Some("acme/desk"),
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("revalidate closed");
        assert!(!closed.valid);
        assert_eq!(closed.status, StarterIssueRevalidationStatus::Closed);

        seed_sync_state(&db, "p1", Some(synced), Some("offline"));
        let failed = db
            .revalidate_starter_issue_at(
                "p1",
                42,
                Some("acme/desk"),
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("revalidate sync failed");
        assert!(!failed.valid);
        assert_eq!(failed.status, StarterIssueRevalidationStatus::SyncFailed);

        db.disconnect_project_github("p1").expect("disconnect");
        let disconnected = db
            .revalidate_starter_issue_at(
                "p1",
                42,
                None,
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("revalidate unlinked");
        assert!(!disconnected.valid);
        assert_eq!(
            disconnected.status,
            StarterIssueRevalidationStatus::Unlinked
        );
        assert!(disconnected.repo.is_none());
    }

    #[test]
    fn in_memory_af_failure_signals_promote_matching_session_and_factory_item() {
        let (db, _dir) = open_test_db("starter-issues-af-signals");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:09:00Z";

        seed_project(
            &db,
            "p1",
            Some(json!({ "owner": "acme", "repo": "desk" })),
            None,
        );
        seed_sync_state(&db, "p1", Some(synced), None);
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 51,
                title: "AF run linked session",
                state: "open",
                url: "https://github.com/acme/desk/issues/51",
                body: "SECRET 51",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 52,
                title: "Plain linked session",
                state: "open",
                url: "https://github.com/acme/desk/issues/52",
                body: "SECRET 52",
                synced_at: synced,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-51",
                project_id: "p1",
                title: Some("AF Session 51"),
                status: "idle",
                issue: Some(
                    json!({ "number": 51, "url": "https://github.com/acme/desk/issues/51" }),
                ),
                updated_at: "2026-12-13T03:01:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET af_run = 'run-51' WHERE id = 's-51'",
                [],
            )?;
            Ok(())
        })
        .expect("set af_run");
        seed_session(
            &db,
            SeedSession {
                id: "s-52",
                project_id: "p1",
                title: Some("Plain Session 52"),
                status: "idle",
                issue: Some(
                    json!({ "number": 52, "url": "https://github.com/acme/desk/issues/52" }),
                ),
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: None,
                start_error: None,
            },
        );

        let af_signals = vec![StarterAfFailureSignal {
            run: Some("run-51".to_string()),
            card_key: Some("issue:acme/desk#51".to_string()),
            request_id: None,
            updated_at: "2026-12-13T03:09:30Z".to_string(),
        }];
        let res = db
            .list_starter_issues_at(
                "p1",
                3,
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &af_signals,
            )
            .expect("list with af signals");
        assert_eq!(res.items.len(), 2);
        assert_eq!(res.items[0].number, 51);
        assert_eq!(res.items[0].reason_kind, StarterIssueReasonKind::FailedWork);
        assert_eq!(res.items[0].last_activity_at, "2026-12-13T03:09:30Z");
        assert_eq!(res.items[1].number, 52);
        assert_eq!(res.items[1].reason_kind, StarterIssueReasonKind::LinkedOpen);
    }

    #[test]
    fn latest_turn_query_scales_with_1200_multithread_turns_and_filters_accurately() {
        let (db, _dir) = open_test_db("starter-issues-1200-turns");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:09:00Z";

        seed_project(
            &db,
            "p1",
            Some(json!({ "owner": "acme", "repo": "desk" })),
            None,
        );
        seed_project(
            &db,
            "p2",
            Some(json!({ "owner": "acme", "repo": "desk" })),
            None,
        );
        seed_sync_state(&db, "p1", Some(synced), None);
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 60,
                title: "Long conversation recovered",
                state: "open",
                url: "https://github.com/acme/desk/issues/60",
                body: "SECRET 60",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 61,
                title: "Tied timestamp latest failed",
                state: "open",
                url: "https://github.com/acme/desk/issues/61",
                body: "SECRET 61",
                synced_at: synced,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-big",
                project_id: "p1",
                title: Some("Big linked session"),
                status: "idle",
                issue: Some(
                    json!({ "number": 60, "url": "https://github.com/acme/desk/issues/60" }),
                ),
                updated_at: "2026-12-13T03:05:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-tied-fail",
                project_id: "p1",
                title: Some("Tied fail session"),
                status: "idle",
                issue: Some(
                    json!({ "number": 61, "url": "https://github.com/acme/desk/issues/61" }),
                ),
                updated_at: "2026-12-13T03:04:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-archived",
                project_id: "p1",
                title: Some("Archived session"),
                status: "idle",
                issue: Some(
                    json!({ "number": 60, "url": "https://github.com/acme/desk/issues/60" }),
                ),
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: Some("2026-12-13T03:08:30Z"),
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-other-proj",
                project_id: "p2",
                title: Some("Other project"),
                status: "idle",
                issue: Some(
                    json!({ "number": 60, "url": "https://github.com/acme/desk/issues/60" }),
                ),
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-empty-issue",
                project_id: "p1",
                title: Some("Blank issue"),
                status: "idle",
                issue: None,
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: None,
                start_error: None,
            },
        );

        db.with_conn(|conn| {
            conn.execute("UPDATE sessions SET issue = '   ' WHERE id = 's-empty-issue'", [])?;
            for tid in ["t-1", "t-2", "t-3"] {
                conn.execute(
                    "INSERT INTO threads (session_id, id, created_at) VALUES ('s-big', ?1, '2026-12-13T00:00:00Z')",
                    params![tid],
                )?;
            }
            conn.execute_batch("BEGIN")?;
            let threads = ["t-1", "t-2", "t-3"];
            for idx in 0..1_200usize {
                let ts = (DateTime::parse_from_rfc3339("2026-12-13T00:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc)
                    + Duration::seconds(idx as i64))
                .to_rfc3339();
                let status = if idx % 10 == 0 { "failed" } else { "completed" };
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                     VALUES ('s-big', ?1, ?2, ?3, ?4, ?4)",
                    params![format!("turn-{idx}"), threads[idx % threads.len()], status, ts],
                )?;
            }
            let tie_ts = "2026-12-13T03:07:00Z";
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-big', 'turn-tie-a', 't-2', 'failed', ?1, ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-big', 'turn-tie-b', 't-3', 'completed', ?1, ?1)",
                params![tie_ts],
            )?;

            for (sid, status) in [
                ("s-archived", "failed"),
                ("s-other-proj", "failed"),
                ("s-empty-issue", "failed"),
            ] {
                conn.execute(
                    "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 't-main', ?2)",
                    params![sid, tie_ts],
                )?;
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                     VALUES (?1, 'turn-x', 't-main', ?2, ?3, ?3)",
                    params![sid, status, tie_ts],
                )?;
            }
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-tied-fail', 't-a', ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-tied-fail', 't-b', ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-tied-fail', 'tf-1', 't-a', 'completed', ?1, ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-tied-fail', 'tf-2', 't-b', 'failed', ?1, ?1)",
                params![tie_ts],
            )?;
            conn.execute_batch("COMMIT")?;

            let latest = load_latest_turn_by_linked_session(conn, "p1")?;
            assert_eq!(latest.len(), 2);
            assert_eq!(latest.get("s-big").map(|v| v.0.as_str()), Some("completed"));
            assert_eq!(latest.get("s-tied-fail").map(|v| v.0.as_str()), Some("failed"));
            assert!(!latest.contains_key("s-archived"));
            assert!(!latest.contains_key("s-other-proj"));
            assert!(!latest.contains_key("s-empty-issue"));
            Ok(())
        })
        .expect("verify latest turn query");

        let res = db
            .list_starter_issues_at("p1", 3, now, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC, &[])
            .expect("list 1200-turn project");
        assert_eq!(res.items.len(), 2);
        assert_eq!(res.items[0].number, 61);
        assert_eq!(res.items[0].reason_kind, StarterIssueReasonKind::FailedWork);
        assert_eq!(res.items[1].number, 60);
        assert_eq!(res.items[1].reason_kind, StarterIssueReasonKind::LinkedOpen);
    }

    #[test]
    fn cross_host_same_slug_url_is_rejected_and_case_insensitive_card_key_matches() {
        let (db, _dir) = open_test_db("starter-issues-host-cardkey");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:09:00Z";

        seed_project(
            &db,
            "p1",
            Some(json!({ "owner": "acme", "repo": "desk" })),
            None,
        );
        seed_sync_state(&db, "p1", Some(synced), None);
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 70,
                title: "Wrong host session only",
                state: "open",
                url: "https://github.com/acme/desk/issues/70",
                body: "SECRET 70",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: 71,
                title: "Same host uppercase URL",
                state: "open",
                url: "https://github.com/acme/desk/issues/71",
                body: "SECRET 71",
                synced_at: synced,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-70-evil-host",
                project_id: "p1",
                title: Some("Other host same slug"),
                status: "idle",
                issue: Some(
                    json!({ "number": 70, "url": "https://evil-git.example/acme/desk/issues/70" }),
                ),
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-71-good-host",
                project_id: "p1",
                title: Some("Valid host"),
                status: "idle",
                issue: Some(
                    json!({ "number": 71, "url": "https://GITHUB.COM/acme/desk/issues/71" }),
                ),
                updated_at: "2026-12-13T03:07:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET work_key = 'issue:acme/desk#71' WHERE id = 's-71-good-host'",
                [],
            )?;
            Ok(())
        })
        .expect("set work_key");

        let af_signals = vec![StarterAfFailureSignal {
            run: None,
            card_key: Some("ISSUE:ACME/DESK#71".to_string()),
            request_id: None,
            updated_at: "2026-12-13T03:09:30Z".to_string(),
        }];
        let res = db
            .list_starter_issues_at(
                "p1",
                3,
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &af_signals,
            )
            .expect("list host filtered");
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].number, 71);
        assert_eq!(res.items[0].reason_kind, StarterIssueReasonKind::FailedWork);

        let reval_wrong_host = db
            .revalidate_starter_issue_at(
                "p1",
                70,
                Some("acme/desk"),
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &af_signals,
            )
            .expect("revalidate wrong host");
        assert!(!reval_wrong_host.valid);
        assert_eq!(
            reval_wrong_host.status,
            StarterIssueRevalidationStatus::NotLinked
        );
    }

    #[test]
    fn issue_url_and_host_parser_enforce_scheme_port_ipv6_and_fallback_keys() {
        let upper = parse_issue_url("HTTPS://github.com/acme/desk/issues/80").expect("uppercase");
        assert_eq!(upper.host, "github.com");
        assert_eq!(upper.repo, "acme/desk");
        assert_eq!(upper.number, 80);

        let default_port =
            parse_issue_url("https://github.com:443/acme/desk/issues/80").expect("default port");
        assert_eq!(default_port.host, "github.com");

        let custom_port =
            parse_issue_url("https://github.com:8443/acme/desk/issues/80").expect("custom port");
        assert_eq!(custom_port.host, "github.com:8443");
        assert_ne!(custom_port.host, upper.host);

        assert!(parse_issue_url("https://github.com:notaport/acme/desk/issues/80").is_none());
        assert!(parse_issue_url("https://github.com:0/acme/desk/issues/80").is_none());
        assert!(parse_issue_url("https://github.com:1:2/acme/desk/issues/80").is_none());
        assert!(parse_issue_url("http://[::1]/acme/desk/issues/80").is_none());
        assert!(parse_issue_url("http://[::1]:8080/acme/desk/issues/80").is_none());
        assert!(parse_issue_url("ssh://git@github.com/acme/desk/issues/80").is_none());
        assert!(parse_valid_host("ssh://git@github.com/acme/desk").is_none());
        assert!(parse_valid_host("javascript:alert(1)").is_none());
        assert!(parse_valid_host("http://[::1]:8080").is_none());
        assert_eq!(
            parse_valid_host("HTTPS://github.com:443/acme/desk").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            parse_valid_host("https://github.com:8443/acme/desk").as_deref(),
            Some("github.com:8443")
        );

        let (db, _dir) = open_test_db("starter-issues-port-fallback");
        let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let synced = "2026-12-13T03:09:00Z";
        seed_project(
            &db,
            "p-port",
            Some(json!({
                "owner": "acme",
                "repo": "desk",
                "host": "",
                "url": "https://github.com/acme/desk"
            })),
            None,
        );
        seed_sync_state(&db, "p-port", Some(synced), None);
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p-port",
                number: 81,
                title: "Port mismatch test",
                state: "open",
                url: "https://github.com/acme/desk/issues/81",
                body: "SECRET 81",
                synced_at: synced,
            },
        );
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p-port",
                number: 82,
                title: "Uppercase scheme match",
                state: "open",
                url: "https://github.com/acme/desk/issues/82",
                body: "SECRET 82",
                synced_at: synced,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-81-custom-port",
                project_id: "p-port",
                title: Some("Wrong port"),
                status: "idle",
                issue: Some(
                    json!({ "number": 81, "url": "https://github.com:8443/acme/desk/issues/81" }),
                ),
                updated_at: "2026-12-13T03:08:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        seed_session(
            &db,
            SeedSession {
                id: "s-82-upper-scheme",
                project_id: "p-port",
                title: Some("Upper scheme"),
                status: "idle",
                issue: Some(
                    json!({ "number": 82, "url": "HTTPS://github.com:443/acme/desk/issues/82" }),
                ),
                updated_at: "2026-12-13T03:07:00Z",
                archived_at: None,
                start_error: None,
            },
        );
        let res = db
            .list_starter_issues_at(
                "p-port",
                3,
                now,
                DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
                &[],
            )
            .expect("list port filtered");
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].number, 82);
    }
}
