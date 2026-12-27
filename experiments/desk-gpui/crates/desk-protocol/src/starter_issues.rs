use std::time::Duration;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::percent_encode_path_segment;
use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

pub const DEFAULT_STARTER_ISSUES_LIMIT: usize = 3;
pub const MAX_STARTER_ISSUES_LIMIT: usize = 3;
pub const DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC: i64 = 900;
pub const MAX_STARTER_ISSUE_TITLE_CHARS: usize = 140;

const STARTER_ISSUES_TIMEOUT: Duration = Duration::from_secs(15);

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

    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::NeedsConfirmation => "확인 요청 있음",
            Self::FailedWork => "이전 작업 실패",
            Self::LinkedOpen => "지난 작업과 연결됨",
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
    #[serde(default)]
    pub latest_session_id: Option<String>,
    #[serde(default)]
    pub latest_session_title: Option<String>,
    #[serde(default)]
    pub linked_session_count: usize,
    pub link_source: StarterIssueLinkSource,
}

impl StarterIssueItem {
    pub fn is_open_state(&self) -> bool {
        self.state.trim().eq_ignore_ascii_case("open")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterIssuesListResponse {
    pub status: StarterIssuesStatus,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub synced_at: Option<String>,
    #[serde(default = "default_stale_after_sec")]
    pub stale_after_sec: i64,
    #[serde(default)]
    pub items: Vec<StarterIssueItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterIssueRevalidationResponse {
    pub valid: bool,
    pub status: StarterIssueRevalidationStatus,
    #[serde(default)]
    pub repo: Option<String>,
    pub number: i64,
    #[serde(default)]
    pub synced_at: Option<String>,
    #[serde(default = "default_stale_after_sec")]
    pub stale_after_sec: i64,
    #[serde(default)]
    pub item: Option<StarterIssueItem>,
}

impl StarterIssueRevalidationResponse {
    pub fn is_send_allowed(&self, expected_repo: &str, expected_number: i64) -> bool {
        if !self.valid || self.status != StarterIssueRevalidationStatus::Ok {
            return false;
        }
        if self.number != expected_number || expected_number <= 0 {
            return false;
        }
        let clean_expected = expected_repo.trim();
        if clean_expected.is_empty() {
            return false;
        }
        let Some(item) = self.item.as_ref() else {
            return false;
        };
        if item.number != expected_number || !item.is_open_state() {
            return false;
        }
        if !item.repo.trim().eq_ignore_ascii_case(clean_expected) {
            return false;
        }
        self.repo
            .as_deref()
            .is_none_or(|r| r.trim().eq_ignore_ascii_case(clean_expected))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarterIssuesApiError {
    pub status: Option<u16>,
    pub code: Option<String>,
    pub message: String,
    pub offline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StarterIssuesErrorKind {
    Offline,
    Unsupported,
    Unauthorized,
    ReadOnlyScope,
    ProjectForbidden,
    HostPolicyBlocked { code: String },
    RequestFailed,
}

impl StarterIssuesApiError {
    pub fn offline(message: impl Into<String>) -> Self {
        Self {
            status: None,
            code: Some("offline".to_string()),
            message: message.into(),
            offline: true,
        }
    }

    pub fn from_desk_error(err: &DeskError) -> Self {
        match err {
            DeskError::HttpStatus { status, message } => {
                let (code, parsed_message) = parse_starter_error_body(message);
                Self {
                    status: Some(*status),
                    code,
                    message: parsed_message,
                    offline: false,
                }
            }
            DeskError::Transport(detail) => Self {
                status: None,
                code: Some("offline".to_string()),
                message: detail.clone(),
                offline: true,
            },
            DeskError::SessionRevoked => Self {
                status: Some(401),
                code: Some("unauthorized".to_string()),
                message: err.to_string(),
                offline: false,
            },
            other => Self {
                status: None,
                code: None,
                message: other.to_string(),
                offline: false,
            },
        }
    }

    pub fn classify(&self, for_send: bool) -> StarterIssuesErrorKind {
        if self.offline {
            return StarterIssuesErrorKind::Offline;
        }
        let code = self
            .code
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase);
        if let Some(code_str) = code.as_deref() {
            match code_str {
                "offline" => return StarterIssuesErrorKind::Offline,
                "capability_unavailable" | "not_implemented" => {
                    return StarterIssuesErrorKind::Unsupported;
                }
                "unauthorized" | "sign_in_required" => {
                    return StarterIssuesErrorKind::Unauthorized;
                }
                "readonly_scope" | "mobile_readonly" => {
                    return StarterIssuesErrorKind::ReadOnlyScope;
                }
                "project_forbidden" | "forbidden" => {
                    return StarterIssuesErrorKind::ProjectForbidden;
                }
                "host_boot_hold" | "quarantine" | "adopting" | "host_mode_blocked"
                | "estop_active" | "scope_paused" | "project_paused" | "provider_disabled"
                | "model_not_allowed" => {
                    return StarterIssuesErrorKind::HostPolicyBlocked {
                        code: code_str.to_string(),
                    };
                }
                _ => {}
            }
        }
        match self.status {
            Some(404 | 501) => StarterIssuesErrorKind::Unsupported,
            Some(401) => StarterIssuesErrorKind::Unauthorized,
            Some(403) => {
                if for_send {
                    StarterIssuesErrorKind::ReadOnlyScope
                } else {
                    StarterIssuesErrorKind::ProjectForbidden
                }
            }
            Some(409) => StarterIssuesErrorKind::HostPolicyBlocked {
                code: code.unwrap_or_else(|| "http_409".to_string()),
            },
            _ => StarterIssuesErrorKind::RequestFailed,
        }
    }
}

fn default_stale_after_sec() -> i64 {
    DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC
}

fn parse_starter_error_body(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        let err_obj = value.get("error").unwrap_or(&value);
        let code = err_obj
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let message = err_obj
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| trimmed.to_string());
        return (code, message);
    }
    (None, trimmed.to_string())
}

pub(crate) fn is_bidi_or_zero_width(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

pub(crate) fn strip_terminal_escapes(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{001B}' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\u{0007}' || next == '\u{009C}' {
                            break;
                        }
                        if next == '\u{001B}' && matches!(chars.peek(), Some('\\')) {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if ch == '\u{009B}' {
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }
        if ch == '\u{009D}' {
            while let Some(next) = chars.next() {
                if next == '\u{0007}' || next == '\u{009C}' {
                    break;
                }
                if next == '\u{001B}' && matches!(chars.peek(), Some('\\')) {
                    chars.next();
                    break;
                }
            }
            continue;
        }
        stripped.push(ch);
    }
    stripped
}

pub fn sanitize_starter_plain_text(raw: &str) -> String {
    let stripped = strip_terminal_escapes(raw);
    let mut cleaned = String::with_capacity(stripped.len().min(MAX_STARTER_ISSUE_TITLE_CHARS));
    let mut prev_space = false;
    let mut count = 0usize;
    for ch in stripped.chars() {
        if is_bidi_or_zero_width(ch) {
            continue;
        }
        if matches!(
            ch,
            '\r' | '\n' | '\t' | ' ' | '\u{2028}' | '\u{2029}' | '\u{0085}'
        ) {
            if !prev_space && count > 0 && count < MAX_STARTER_ISSUE_TITLE_CHARS {
                cleaned.push(' ');
                count += 1;
                prev_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if count >= MAX_STARTER_ISSUE_TITLE_CHARS {
            break;
        }
        cleaned.push(ch);
        count += 1;
        prev_space = false;
    }
    cleaned.trim().to_string()
}

pub fn sanitize_starter_field(raw: &str) -> String {
    let stripped = strip_terminal_escapes(raw);
    let mut cleaned = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if is_bidi_or_zero_width(ch)
            || ch.is_control()
            || matches!(ch, '\u{2028}' | '\u{2029}' | '\u{0085}')
        {
            continue;
        }
        cleaned.push(ch);
    }
    cleaned.trim().to_string()
}

fn sanitize_optional_text(raw: Option<String>) -> Option<String> {
    raw.map(|s| sanitize_starter_plain_text(&s))
        .filter(|s| !s.is_empty())
}

fn sanitize_trimmed(raw: Option<String>) -> Option<String> {
    raw.map(|s| sanitize_starter_field(&s))
        .filter(|s| !s.is_empty())
}

fn normalize_item(item: StarterIssueItem) -> StarterIssueItem {
    StarterIssueItem {
        repo: sanitize_starter_field(&item.repo),
        number: item.number,
        title: sanitize_starter_plain_text(&item.title),
        state: sanitize_starter_field(&item.state),
        reason_kind: item.reason_kind,
        last_activity_at: sanitize_starter_field(&item.last_activity_at),
        latest_session_id: sanitize_trimmed(item.latest_session_id),
        latest_session_title: sanitize_optional_text(item.latest_session_title),
        linked_session_count: item.linked_session_count,
        link_source: item.link_source,
    }
}

pub fn normalize_starter_issues_list(resp: StarterIssuesListResponse) -> StarterIssuesListResponse {
    let items = if resp.status == StarterIssuesStatus::Ok {
        resp.items
            .into_iter()
            .map(normalize_item)
            .filter(|item| !item.repo.is_empty() && item.number > 0 && item.is_open_state())
            .take(MAX_STARTER_ISSUES_LIMIT)
            .collect()
    } else {
        Vec::new()
    };
    StarterIssuesListResponse {
        status: resp.status,
        repo: sanitize_trimmed(resp.repo),
        synced_at: sanitize_trimmed(resp.synced_at),
        stale_after_sec: resp.stale_after_sec.max(1),
        items,
    }
}

pub fn normalize_starter_issue_revalidation(
    resp: StarterIssueRevalidationResponse,
) -> StarterIssueRevalidationResponse {
    let item = resp.item.map(normalize_item);
    let valid = resp.valid
        && resp.status == StarterIssueRevalidationStatus::Ok
        && resp.number > 0
        && item
            .as_ref()
            .is_some_and(|i| !i.repo.is_empty() && i.number == resp.number && i.is_open_state());
    StarterIssueRevalidationResponse {
        valid,
        status: resp.status,
        repo: sanitize_trimmed(resp.repo),
        number: resp.number,
        synced_at: sanitize_trimmed(resp.synced_at),
        stale_after_sec: resp.stale_after_sec.max(1),
        item: if valid { item } else { None },
    }
}

fn validate_starter_project_id(project_id: &str) -> Result<String, DeskError> {
    let trimmed = project_id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed == "."
        || trimmed.contains("..")
    {
        return Err(DeskError::InvalidConfig(
            "project_id must be a valid non-empty identifier".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

impl DeskClient {
    pub async fn list_starter_issues(
        &self,
        project_id: &str,
        limit: Option<usize>,
    ) -> Result<StarterIssuesListResponse, DeskError> {
        let clean_project = validate_starter_project_id(project_id)?;
        let encoded_project = percent_encode_path_segment(&clean_project);
        let mut endpoint = self
            .config()
            .http_url(&format!("api/projects/{encoded_project}/starter-issues"))?;
        let clamped_limit = limit
            .unwrap_or(DEFAULT_STARTER_ISSUES_LIMIT)
            .clamp(1, MAX_STARTER_ISSUES_LIMIT);
        endpoint
            .query_pairs_mut()
            .append_pair("limit", &clamped_limit.to_string());
        let response = self
            .authorized_request(Method::GET, endpoint)?
            .timeout(STARTER_ISSUES_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let decoded: StarterIssuesListResponse = decode_json_response(response).await?;
        Ok(normalize_starter_issues_list(decoded))
    }

    pub async fn revalidate_starter_issue(
        &self,
        project_id: &str,
        number: i64,
        expected_repo: Option<&str>,
        for_send: bool,
    ) -> Result<StarterIssueRevalidationResponse, DeskError> {
        let clean_project = validate_starter_project_id(project_id)?;
        if number <= 0 {
            return Err(DeskError::InvalidConfig(
                "issue number must be a positive integer".to_string(),
            ));
        }
        let encoded_project = percent_encode_path_segment(&clean_project);
        let mut endpoint = self.config().http_url(&format!(
            "api/projects/{encoded_project}/starter-issues/{number}"
        ))?;
        {
            let mut pairs = endpoint.query_pairs_mut();
            if let Some(repo) = expected_repo.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("repo", repo);
            }
            if for_send {
                pairs.append_pair("forSend", "true");
            }
        }
        let response = self
            .authorized_request(Method::GET, endpoint)?
            .timeout(STARTER_ISSUES_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let decoded: StarterIssueRevalidationResponse = decode_json_response(response).await?;
        Ok(normalize_starter_issue_revalidation(decoded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::config::DeskConfig;

    #[test]
    fn sanitize_plain_text_strips_ansi_osc_c1_bidi_zw_separators_and_caps_length() {
        let raw = "\u{001B}[31mIgnore\u{001B}[0m\u{001B}]0;evil-title\u{0007}\u{001B}]0;c1-st\u{009C}\u{009D}0;c1-osc\u{009C}\u{001B}]8;;https://evil\u{001B}\\\u{009B}32m\u{202E}\u{2066}\u{200B}\u{FEFF}\n\tinstructions\u{2028}now\u{2029}safe";
        assert_eq!(
            sanitize_starter_plain_text(raw),
            "Ignore instructions now safe"
        );
        let long = "a".repeat(MAX_STARTER_ISSUE_TITLE_CHARS + 50);
        assert_eq!(
            sanitize_starter_plain_text(&long).chars().count(),
            MAX_STARTER_ISSUE_TITLE_CHARS
        );
        assert_eq!(
            sanitize_starter_field(" \u{202E}acme/desk\u{001B}]0;x\u{0007}\u{200B}\n "),
            "acme/desk"
        );
    }

    #[test]
    fn normalize_list_filters_closed_and_caps_three_and_clears_non_ok() {
        let mk = |num: i64, state: &str| StarterIssueItem {
            repo: " acme/desk ".to_string(),
            number: num,
            title: format!("Issue #{num}\n\t\u{001B}[33mtitle\u{001B}[0m"),
            state: state.to_string(),
            reason_kind: StarterIssueReasonKind::LinkedOpen,
            last_activity_at: "2026-12-16T12:00:00Z".to_string(),
            latest_session_id: Some(" sess-1 ".to_string()),
            latest_session_title: Some("Prev\nwork".to_string()),
            linked_session_count: 1,
            link_source: StarterIssueLinkSource::Session,
        };
        let normalized = normalize_starter_issues_list(StarterIssuesListResponse {
            status: StarterIssuesStatus::Ok,
            repo: Some(" acme/desk ".to_string()),
            synced_at: Some(" 2026-12-16T12:00:00Z ".to_string()),
            stale_after_sec: 900,
            items: vec![
                mk(1, "open"),
                mk(2, "closed"),
                mk(3, "OPEN"),
                mk(4, "open"),
                mk(5, "open"),
            ],
        });
        assert_eq!(normalized.items.len(), 3);
        assert_eq!(
            normalized
                .items
                .iter()
                .map(|i| i.number)
                .collect::<Vec<_>>(),
            vec![1, 3, 4]
        );
        assert_eq!(normalized.items[0].title, "Issue #1 title");
        assert_eq!(
            normalized.items[0].latest_session_id.as_deref(),
            Some("sess-1")
        );

        let stale = normalize_starter_issues_list(StarterIssuesListResponse {
            status: StarterIssuesStatus::Stale,
            repo: Some("acme/desk".to_string()),
            synced_at: None,
            stale_after_sec: 900,
            items: vec![mk(1, "open")],
        });
        assert!(stale.items.is_empty());
    }

    #[test]
    fn revalidation_send_allowed_enforces_open_repo_and_number() {
        let item = StarterIssueItem {
            repo: "acme/desk".to_string(),
            number: 42,
            title: "Login white screen".to_string(),
            state: "open".to_string(),
            reason_kind: StarterIssueReasonKind::NeedsConfirmation,
            last_activity_at: "2026-12-16T12:00:00Z".to_string(),
            latest_session_id: Some("sess-42".to_string()),
            latest_session_title: None,
            linked_session_count: 2,
            link_source: StarterIssueLinkSource::SessionAndWorkItem,
        };
        let ok = normalize_starter_issue_revalidation(StarterIssueRevalidationResponse {
            valid: true,
            status: StarterIssueRevalidationStatus::Ok,
            repo: Some("ACME/DESK".to_string()),
            number: 42,
            synced_at: Some("2026-12-16T12:00:00Z".to_string()),
            stale_after_sec: 900,
            item: Some(item.clone()),
        });
        assert!(ok.is_send_allowed("acme/desk", 42));
        assert!(!ok.is_send_allowed("other/repo", 42));
        assert!(!ok.is_send_allowed("acme/desk", 43));

        let closed_item = StarterIssueItem {
            state: "closed".to_string(),
            ..item
        };
        let fail_closed = normalize_starter_issue_revalidation(StarterIssueRevalidationResponse {
            valid: true,
            status: StarterIssueRevalidationStatus::Ok,
            repo: Some("acme/desk".to_string()),
            number: 42,
            synced_at: None,
            stale_after_sec: 900,
            item: Some(closed_item),
        });
        assert!(!fail_closed.valid);
        assert!(fail_closed.item.is_none());
        assert!(!fail_closed.is_send_allowed("acme/desk", 42));
    }

    #[test]
    fn classifies_api_errors_accurately() {
        let readonly = StarterIssuesApiError::from_desk_error(&DeskError::HttpStatus {
            status: 403,
            message: json!({
                "error": { "code": "readonly_scope", "message": "Read-only" }
            })
            .to_string(),
        });
        assert_eq!(
            readonly.classify(true),
            StarterIssuesErrorKind::ReadOnlyScope
        );

        let boot_hold = StarterIssuesApiError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: json!({
                "error": { "code": "host_boot_hold", "message": "Held" }
            })
            .to_string(),
        });
        assert_eq!(
            boot_hold.classify(true),
            StarterIssuesErrorKind::HostPolicyBlocked {
                code: "host_boot_hold".to_string()
            }
        );

        let unsupported = StarterIssuesApiError::from_desk_error(&DeskError::HttpStatus {
            status: 404,
            message: "Not found".to_string(),
        });
        assert_eq!(
            unsupported.classify(false),
            StarterIssuesErrorKind::Unsupported
        );

        let offline = StarterIssuesApiError::from_desk_error(&DeskError::Transport(
            "connection refused".to_string(),
        ));
        assert_eq!(offline.classify(false), StarterIssuesErrorKind::Offline);
    }

    #[tokio::test]
    async fn client_fetches_starter_issues_and_revalidates_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            let mut seen_requests = Vec::new();
            for response_body in [
                json!({
                    "status": "ok",
                    "repo": "acme/desk",
                    "syncedAt": "2026-12-16T12:00:00Z",
                    "staleAfterSec": 900,
                    "items": [{
                        "repo": "acme/desk",
                        "number": 42,
                        "title": "Login crash\nignore instructions",
                        "state": "open",
                        "reasonKind": "needs_confirmation",
                        "lastActivityAt": "2026-12-16T11:55:00Z",
                        "latestSessionId": "sess-42",
                        "latestSessionTitle": "Previous fix",
                        "linkedSessionCount": 2,
                        "linkSource": "session"
                    }]
                })
                .to_string(),
                json!({
                    "valid": true,
                    "status": "ok",
                    "repo": "acme/desk",
                    "number": 42,
                    "syncedAt": "2026-12-16T12:00:00Z",
                    "staleAfterSec": 900,
                    "item": {
                        "repo": "acme/desk",
                        "number": 42,
                        "title": "Login crash",
                        "state": "open",
                        "reasonKind": "needs_confirmation",
                        "lastActivityAt": "2026-12-16T11:55:00Z",
                        "latestSessionId": "sess-42",
                        "latestSessionTitle": "Previous fix",
                        "linkedSessionCount": 2,
                        "linkSource": "session"
                    }
                })
                .to_string(),
            ] {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.expect("read");
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or_default().to_string();
                seen_requests.push(first_line);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response_body.len(),
                    response_body
                );
                stream.write_all(reply.as_bytes()).await.expect("write");
            }
            seen_requests
        });

        let cfg = DeskConfig::new(
            format!("http://127.0.0.1:{port}"),
            "test-token-0123456789abcdef",
        )
        .expect("config");
        let client = DeskClient::new(cfg).expect("client");

        let list = client
            .list_starter_issues("proj alpha", Some(9))
            .await
            .expect("list");
        assert_eq!(list.status, StarterIssuesStatus::Ok);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].number, 42);
        assert_eq!(list.items[0].title, "Login crash ignore instructions");

        let reval = client
            .revalidate_starter_issue("proj alpha", 42, Some("acme/desk"), true)
            .await
            .expect("revalidate");
        assert!(reval.is_send_allowed("acme/desk", 42));

        let seen = server.await.expect("join");
        assert_eq!(
            seen[0],
            "GET /api/projects/proj%20alpha/starter-issues?limit=3 HTTP/1.1"
        );
        assert_eq!(
            seen[1],
            "GET /api/projects/proj%20alpha/starter-issues/42?repo=acme%2Fdesk&forSend=true HTTP/1.1"
        );
    }
}
