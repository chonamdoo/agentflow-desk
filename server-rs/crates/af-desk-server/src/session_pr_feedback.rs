#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::automation_guards_pr_feedback::{
    BindSessionPrLinkInput, MAX_PR_FEEDBACK_NOTIFICATIONS_PER_PR, SessionPrFeedbackCategory,
    SessionPrFeedbackInput, SessionPrFeedbackOutcome, SessionPrFeedbackStore,
};
use af_desk_db::{DbError, DeskDb, read_sessions_settings, read_settings_json};
use af_redact::redact_sensitive_text_untruncated;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::automation_engine::{AutomationRuntime, dispatch_automation_event};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::factory::github_gh::GhCli;
use crate::factory::loop_task::{parse_github_remote_url, resolve_project_repo};
use crate::factory::ports::{PortError, RepoRef};
use crate::routes_batch3::Batch3State;
use crate::routes_batch3::derived_sessions::{git_resolve_commit, git_top_level, run_isolated_git};
use crate::utility_model::{
    UtilityModelExecutor, global_notice_dedup, make_utility_executor,
    resolve_notice_summary_with_executor,
};

pub(crate) const DEFAULT_PR_FEEDBACK_POLL_INTERVAL_SECS: u64 = 300;
const BASE_BACKOFF_MS: i64 = 30_000;
const MAX_BACKOFF_MS: i64 = 3_600_000;
const MAX_SNIPPET_CHARS: usize = 300;
const MAX_ITEMS_PER_SECTION: usize = 10;
const POST_TURN_RECONCILE_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrReviewFeedback {
    pub author: Option<String>,
    pub body: String,
    pub url: Option<String>,
    pub submitted_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrInlineComment {
    pub author: Option<String>,
    pub path: String,
    pub line: Option<i64>,
    pub body: String,
    pub url: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrFeedbackSnapshot {
    pub head_sha: String,
    pub state: String,
    pub url: String,
    pub title: String,
    pub checks_state: String,
    pub failing_checks: Vec<String>,
    pub changes_requested_reviews: Vec<PrReviewFeedback>,
    pub inline_comments: Vec<PrInlineComment>,
    pub mergeable: Option<String>,
    pub merge_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrFeedbackFetchError {
    RateLimited {
        retry_after_secs: u64,
        message: String,
    },
    Transient(String),
    NotFound(String),
    Permanent(String),
}

pub(crate) type PrFeedbackFuture<'a> =
    Pin<Box<dyn Future<Output = Result<PrFeedbackSnapshot, PrFeedbackFetchError>> + Send + 'a>>;

pub(crate) trait PrFeedbackSource: Send + Sync {
    fn fetch_pr_feedback<'a>(&'a self, repo: &'a RepoRef, pr_number: u64) -> PrFeedbackFuture<'a>;
}

#[derive(Debug, Clone, Default)]
pub(crate) struct GhPrFeedbackSource {
    gh: GhCli,
}

impl GhPrFeedbackSource {
    pub(crate) fn new(gh: GhCli) -> Self {
        Self { gh }
    }
}

fn is_rate_limit_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("rate limit")
        || lower.contains("secondary rate")
        || lower.contains("429")
        || lower.contains("too many requests")
}

const DEFAULT_RATE_LIMIT_RETRY_AFTER_SECS: u64 = 600;

fn parse_retry_after_secs(message: &str) -> u64 {
    let lower = message.to_ascii_lowercase();
    for marker in ["retry-after:", "retry-after ", "retry after "] {
        if let Some(rest) = lower.split(marker).nth(1) {
            let digits: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(secs) = digits.parse::<u64>()
                && secs > 0
            {
                return secs.min(3_600);
            }
        }
    }
    DEFAULT_RATE_LIMIT_RETRY_AFTER_SECS
}

fn map_gh_error(err: PortError) -> PrFeedbackFetchError {
    match err {
        PortError::NotFound(msg) => PrFeedbackFetchError::NotFound(msg),
        PortError::TimedOut(msg) | PortError::Io(msg) => PrFeedbackFetchError::Transient(msg),
        PortError::CommandFailed { message, .. } if is_rate_limit_error(&message) => {
            PrFeedbackFetchError::RateLimited {
                retry_after_secs: parse_retry_after_secs(&message),
                message,
            }
        }
        PortError::CommandFailed { message, .. } => PrFeedbackFetchError::Transient(message),
        other => PrFeedbackFetchError::Permanent(other.to_string()),
    }
}

fn redact_bounded(raw: &str, max_chars: usize) -> String {
    let redacted = redact_sensitive_text_untruncated(raw);
    let cleaned = redacted.trim();
    if cleaned.chars().count() <= max_chars {
        return cleaned.to_string();
    }
    cleaned.chars().take(max_chars).collect::<String>()
}

fn extract_failing_checks(checks: &Value) -> (String, Vec<String>) {
    let state = checks
        .get("state")
        .or_else(|| checks.get("status"))
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    let mut failing = Vec::new();
    if let Some(arr) = checks.get("checks").and_then(Value::as_array) {
        for item in arr {
            let conclusion = item
                .get("conclusion")
                .or_else(|| item.get("state"))
                .or_else(|| item.get("status"))
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let is_fail = matches!(
                conclusion.as_deref(),
                Some(
                    "failure"
                        | "error"
                        | "timed_out"
                        | "action_required"
                        | "cancelled"
                        | "startup_failure"
                )
            );
            if is_fail && let Some(name) = item.get("name").and_then(Value::as_str) {
                failing.push(redact_bounded(name, 120));
            }
        }
    }
    failing.truncate(MAX_ITEMS_PER_SECTION);
    (state, failing)
}

impl PrFeedbackSource for GhPrFeedbackSource {
    fn fetch_pr_feedback<'a>(&'a self, repo: &'a RepoRef, pr_number: u64) -> PrFeedbackFuture<'a> {
        Box::pin(async move {
            let pr = self
                .gh
                .view_pr_details(repo, pr_number)
                .await
                .map_err(map_gh_error)?;
            let inline_raw = self
                .gh
                .view_pr_review_comments(repo, pr_number)
                .await
                .map_err(map_gh_error)?;
            let head_sha = pr
                .get("headSha")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let state = pr
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("open")
                .to_ascii_lowercase();
            let url = pr
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let title = pr
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let (checks_state, failing_checks) =
                extract_failing_checks(pr.get("checks").unwrap_or(&Value::Null));
            let changes_requested_reviews = pr
                .get("reviews")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|r| {
                    r.get("state")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case("changes_requested"))
                })
                .take(MAX_ITEMS_PER_SECTION)
                .map(|r| PrReviewFeedback {
                    author: r
                        .get("author")
                        .and_then(Value::as_str)
                        .map(|s| redact_bounded(s, 80)),
                    body: redact_bounded(
                        r.get("body").and_then(Value::as_str).unwrap_or(""),
                        MAX_SNIPPET_CHARS,
                    ),
                    url: r
                        .get("url")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    submitted_at: r
                        .get("submittedAt")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                })
                .collect();
            let inline_comments = inline_raw
                .into_iter()
                .take(MAX_ITEMS_PER_SECTION)
                .filter_map(|c| {
                    let body = c.get("body").and_then(Value::as_str)?;
                    let path = c.get("path").and_then(Value::as_str).unwrap_or("");
                    Some(PrInlineComment {
                        author: c
                            .get("user")
                            .and_then(|u| u.get("login"))
                            .and_then(Value::as_str)
                            .map(|s| redact_bounded(s, 80)),
                        path: redact_bounded(path, 200),
                        line: c
                            .get("line")
                            .or_else(|| c.get("original_line"))
                            .and_then(Value::as_i64),
                        body: redact_bounded(body, MAX_SNIPPET_CHARS),
                        url: c
                            .get("html_url")
                            .and_then(Value::as_str)
                            .map(ToString::to_string),
                        created_at: c
                            .get("created_at")
                            .and_then(Value::as_str)
                            .map(ToString::to_string),
                    })
                })
                .collect();
            let mergeable = pr
                .get("mergeable")
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_lowercase());
            let merge_state = pr
                .get("mergeState")
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_lowercase());
            Ok(PrFeedbackSnapshot {
                head_sha,
                state,
                url,
                title,
                checks_state,
                failing_checks,
                changes_requested_reviews,
                inline_comments,
                mergeable,
                merge_state,
            })
        })
    }
}

#[derive(Debug, Clone, Default)]
struct PrBackoffEntry {
    next_allowed_ms: i64,
    consecutive_failures: u32,
}

#[derive(Debug, Default)]
pub(crate) struct PrFeedbackPollerState {
    backoff: HashMap<(String, i64), PrBackoffEntry>,
    rate_limited_until_ms: i64,
    pr_locks: Mutex<HashMap<(String, i64), Arc<tokio::sync::Mutex<()>>>>,
}

impl PrFeedbackPollerState {
    fn pr_lock(&self, repo: &str, pr_number: i64) -> Arc<tokio::sync::Mutex<()>> {
        let key = (repo.to_ascii_lowercase(), pr_number);
        let mut guard = self
            .pr_locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(
            guard
                .entry(key)
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub(crate) fn is_globally_rate_limited(&self, now_ms: i64) -> bool {
        now_ms < self.rate_limited_until_ms
    }

    pub(crate) fn is_due(&self, repo: &str, pr_number: i64, now_ms: i64) -> bool {
        if self.is_globally_rate_limited(now_ms) {
            return false;
        }
        self.backoff
            .get(&(repo.to_ascii_lowercase(), pr_number))
            .is_none_or(|e| now_ms >= e.next_allowed_ms)
    }

    pub(crate) fn record_success(&mut self, repo: &str, pr_number: i64) {
        self.backoff.remove(&(repo.to_ascii_lowercase(), pr_number));
    }

    pub(crate) fn record_rate_limit(
        &mut self,
        repo: &str,
        pr_number: i64,
        retry_after_secs: u64,
        now_ms: i64,
    ) {
        let key = (repo.to_ascii_lowercase(), pr_number);
        let entry = self.backoff.entry(key).or_default();
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        let wait_ms = (retry_after_secs.saturating_mul(1000) as i64).clamp(1_000, MAX_BACKOFF_MS);
        let until_ms = now_ms.saturating_add(wait_ms);
        entry.next_allowed_ms = until_ms;
        self.rate_limited_until_ms = self.rate_limited_until_ms.max(until_ms);
    }

    pub(crate) fn record_transient_failure(&mut self, repo: &str, pr_number: i64, now_ms: i64) {
        let key = (repo.to_ascii_lowercase(), pr_number);
        let entry = self.backoff.entry(key).or_default();
        let exp = entry.consecutive_failures.min(8);
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        let wait_ms = BASE_BACKOFF_MS
            .saturating_mul(1_i64 << exp)
            .min(MAX_BACKOFF_MS);
        entry.next_allowed_ms = now_ms.saturating_add(wait_ms);
    }
}

fn shared_pr_delivery_lock(repo: &str, pr_number: i64) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: std::sync::OnceLock<Mutex<HashMap<(String, i64), Arc<tokio::sync::Mutex<()>>>>> =
        std::sync::OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (repo.to_ascii_lowercase(), pr_number);
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(
        guard
            .entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClassifiedPrFeedback {
    pub category: SessionPrFeedbackCategory,
    pub title: String,
    pub body: String,
    pub pr_json: Value,
    pub summary_json: Value,
}

pub(crate) fn classify_pr_feedback(
    repository: &str,
    pr_number: i64,
    snapshot: &PrFeedbackSnapshot,
) -> Option<ClassifiedPrFeedback> {
    let has_ci_failure = !snapshot.failing_checks.is_empty()
        || matches!(snapshot.checks_state.as_str(), "failure" | "error");
    let has_changes_requested = !snapshot.changes_requested_reviews.is_empty();
    let has_conflict = matches!(snapshot.mergeable.as_deref(), Some("conflicting"))
        || matches!(snapshot.merge_state.as_deref(), Some("dirty"));

    let category = if has_ci_failure {
        SessionPrFeedbackCategory::CiFailure
    } else if has_changes_requested {
        SessionPrFeedbackCategory::ChangesRequested
    } else if has_conflict {
        SessionPrFeedbackCategory::MergeConflict
    } else {
        return None;
    };

    let safe_title = redact_bounded(&snapshot.title, 160);
    let safe_checks: Vec<String> = snapshot
        .failing_checks
        .iter()
        .take(MAX_ITEMS_PER_SECTION)
        .map(|s| redact_bounded(s, 120))
        .collect();
    let safe_reviews: Vec<Value> = snapshot
        .changes_requested_reviews
        .iter()
        .take(MAX_ITEMS_PER_SECTION)
        .map(|r| {
            json!({
                "author": r.author.as_deref().map(|a| redact_bounded(a, 80)),
                "body": redact_bounded(&r.body, MAX_SNIPPET_CHARS),
                "url": r.url,
                "submittedAt": r.submitted_at,
            })
        })
        .collect();
    let safe_inline: Vec<Value> = snapshot
        .inline_comments
        .iter()
        .take(MAX_ITEMS_PER_SECTION)
        .map(|c| {
            json!({
                "author": c.author.as_deref().map(|a| redact_bounded(a, 80)),
                "path": redact_bounded(&c.path, 200),
                "line": c.line,
                "body": redact_bounded(&c.body, MAX_SNIPPET_CHARS),
                "url": c.url,
                "createdAt": c.created_at,
            })
        })
        .collect();

    let label = match category {
        SessionPrFeedbackCategory::CiFailure => "CI failure",
        SessionPrFeedbackCategory::ChangesRequested => "Changes requested",
        SessionPrFeedbackCategory::MergeConflict => "Merge conflict",
    };
    let title = format!("[PR #{pr_number}] {label}: {safe_title}");

    let mut lines = Vec::new();
    if has_ci_failure {
        if safe_checks.is_empty() {
            lines.push("Failing checks detected.".to_string());
        } else {
            lines.push(format!("Failing checks: {}", safe_checks.join(", ")));
        }
    }
    if has_changes_requested {
        for rev in snapshot.changes_requested_reviews.iter().take(3) {
            let author = rev
                .author
                .as_deref()
                .map(|a| redact_bounded(a, 80))
                .unwrap_or_else(|| "reviewer".to_string());
            let body = redact_bounded(&rev.body, MAX_SNIPPET_CHARS);
            lines.push(format!("Review ({author}): {body}"));
        }
    }
    if has_conflict {
        lines.push("Pull request has merge conflicts.".to_string());
    }
    for comment in snapshot.inline_comments.iter().take(3) {
        let path = redact_bounded(&comment.path, 120);
        let body = redact_bounded(&comment.body, 180);
        lines.push(format!("Inline ({path}): {body}"));
    }
    let body = lines.join("\n");

    let pr_json = json!({
        "repository": repository.to_ascii_lowercase(),
        "number": pr_number,
        "url": snapshot.url,
        "state": snapshot.state,
        "title": safe_title,
        "headSha": snapshot.head_sha,
    });
    let summary_json = json!({
        "category": category.as_str(),
        "checksState": snapshot.checks_state,
        "failingChecks": safe_checks,
        "changesRequested": safe_reviews,
        "inlineComments": safe_inline,
        "mergeable": snapshot.mergeable,
        "mergeState": snapshot.merge_state,
        "untrustedExternal": true,
        "autoMutate": false,
    });

    Some(ClassifiedPrFeedback {
        category,
        title,
        body,
        pr_json,
        summary_json,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PrFeedbackPollReport {
    pub disabled: bool,
    pub fetched_prs: usize,
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub cap_reached: usize,
    pub closed: usize,
    pub skipped_unregistered: usize,
    pub skipped_backoff: usize,
}

fn is_active_user_agent_session(session: &af_desk_db::SessionRecord) -> bool {
    session.archived_at.is_none()
        && session.ended_at.is_none()
        && !matches!(
            session.status.as_str(),
            "archived" | "stopped" | "completed" | "failed" | "cancelled"
        )
        && session
            .started_by
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("user")
            == "user"
        && matches!(session.role.as_str(), "agent" | "worker")
}

fn is_valid_commit_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

struct VerifiedWorktreeState {
    session_id: String,
    branch: String,
    head_sha: String,
}

async fn read_verified_worktree_state(
    wt: &Path,
    expected_repo_slug: &str,
    session_id: &str,
) -> Option<VerifiedWorktreeState> {
    if !wt.is_dir() {
        return None;
    }
    let top = git_top_level(wt).await.ok()?;
    let wt_canon = std::fs::canonicalize(wt).ok()?;
    let top_canon = std::fs::canonicalize(&top).ok()?;
    if wt_canon != top_canon {
        return None;
    }
    let origin_out = run_isolated_git(wt, &["config", "--get", "remote.origin.url"])
        .await
        .ok()?;
    if !origin_out.status.success() {
        return None;
    }
    let origin_url = String::from_utf8_lossy(&origin_out.stdout)
        .trim()
        .to_string();
    let origin_repo = parse_github_remote_url(&origin_url)?;
    if !origin_repo.slug().eq_ignore_ascii_case(expected_repo_slug) {
        return None;
    }
    let branch_out = run_isolated_git(wt, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .ok()?;
    if !branch_out.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&branch_out.stdout)
        .trim()
        .to_string();
    if branch.is_empty() || branch == "HEAD" {
        return None;
    }
    let head_sha = git_resolve_commit(wt, "HEAD").await?;
    if !is_valid_commit_sha(&head_sha) {
        return None;
    }
    Some(VerifiedWorktreeState {
        session_id: session_id.to_string(),
        branch,
        head_sha: head_sha.to_ascii_lowercase(),
    })
}

pub(crate) async fn discover_verified_project_pr_owners(
    db: &Arc<DeskDb>,
    project_id: &str,
    repo: &RepoRef,
    prs: &mut [Value],
) -> Result<usize, DbError> {
    let pid = project_id.to_string();
    let db_load = Arc::clone(db);
    let sessions =
        tokio::task::spawn_blocking(move || db_load.list_sessions(Some(&pid), None, None, false))
            .await
            .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let expected_slug = repo.slug().to_ascii_lowercase();
    let mut verified_worktrees: Vec<VerifiedWorktreeState> = Vec::new();
    for sess in sessions {
        if !is_active_user_agent_session(&sess) {
            continue;
        }
        let Some(wt_path) = sess
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(state) =
            read_verified_worktree_state(Path::new(wt_path), &expected_slug, &sess.id).await
        {
            verified_worktrees.push(state);
        }
    }

    if verified_worktrees.is_empty() {
        return Ok(0);
    }

    let mut matched = 0usize;
    for pr in prs.iter_mut() {
        let state = pr.get("state").and_then(Value::as_str).unwrap_or("");
        if !state.eq_ignore_ascii_case("open") {
            continue;
        }
        let Some(head_repo) = pr
            .get("headRepository")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !head_repo.eq_ignore_ascii_case(&expected_slug) {
            continue;
        }
        let head_branch = pr
            .get("headBranch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let head_sha = pr
            .get("headSha")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| is_valid_commit_sha(s))
            .map(|s| s.to_ascii_lowercase());
        let (Some(branch), Some(sha)) = (head_branch, head_sha) else {
            continue;
        };
        let owners: Vec<&str> = verified_worktrees
            .iter()
            .filter(|wt| wt.branch == branch && wt.head_sha == sha)
            .map(|wt| wt.session_id.as_str())
            .collect();
        if owners.len() == 1
            && let Some(obj) = pr.as_object_mut()
        {
            obj.insert(
                "sessionId".to_string(),
                Value::String(owners[0].to_string()),
            );
            matched += 1;
        }
    }
    Ok(matched)
}

pub(crate) fn bind_verified_pr_from_project_record(
    db: &DeskDb,
    session_id: &str,
    project_id: &str,
    pr_number: i64,
    state: &str,
) -> Result<bool, DbError> {
    if pr_number <= 0 || !state.eq_ignore_ascii_case("open") {
        return Ok(false);
    }
    let project = db.get_project(project_id)?;
    let Some(repo) = resolve_project_repo(&project) else {
        return Ok(false);
    };
    let session = db.get_session(session_id)?;
    if session.project_id.as_deref() != Some(project_id) {
        return Ok(false);
    }
    if session.archived_at.is_some()
        || session.ended_at.is_some()
        || matches!(
            session.status.as_str(),
            "archived" | "stopped" | "completed" | "failed" | "cancelled"
        )
    {
        return Ok(false);
    }
    let slug = repo.slug().to_ascii_lowercase();
    db.bind_session_verified_pr(&BindSessionPrLinkInput {
        session_id,
        repository: &slug,
        pr_number,
        server_verified: true,
    })?;
    Ok(true)
}

pub(crate) fn bind_verified_synced_project_prs(
    db: &DeskDb,
    project_id: &str,
    fresh_prs: &[Value],
) -> Result<usize, DbError> {
    let sessions = db.list_sessions(Some(project_id), None, None, false)?;
    let mut bound = 0usize;
    for pr in fresh_prs {
        let Some(num) = pr.get("number").and_then(Value::as_i64).filter(|&n| n > 0) else {
            continue;
        };
        let state = pr.get("state").and_then(Value::as_str).unwrap_or("");
        if !state.eq_ignore_ascii_case("open") {
            continue;
        }
        let explicit_sid = pr
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut matched_sids: BTreeSet<String> = BTreeSet::new();
        if let Some(sid) = explicit_sid {
            matched_sids.insert(sid.to_string());
        }
        for sess in &sessions {
            let server_pr_num = sess
                .pr
                .as_ref()
                .and_then(|p| p.get("number").and_then(Value::as_i64));
            if server_pr_num == Some(num) {
                matched_sids.insert(sess.id.clone());
            }
        }
        for sid in matched_sids {
            if bind_verified_pr_from_project_record(db, &sid, project_id, num, state)? {
                bound += 1;
            }
        }
    }
    Ok(bound)
}

fn can_run_post_turn_pr_reconcile(
    db: &DeskDb,
    data_dir: &Path,
    host_mode: af_protocol::host_mode::HostMode,
) -> bool {
    let settings = read_settings_json(data_dir);
    if !read_sessions_settings(&settings).pr_feedback {
        return false;
    }
    crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_ok()
}

pub(crate) fn spawn_post_turn_pr_ownership_reconcile(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    data_dir: PathBuf,
    session_id: String,
    project_id: Option<String>,
    worktree_path: Option<String>,
) {
    let (Some(project_id), Some(wt_path)) = (
        project_id.filter(|s| !s.trim().is_empty()),
        worktree_path.filter(|s| !s.trim().is_empty()),
    ) else {
        return;
    };
    tokio::spawn(async move {
        let host_mode = state.current_host_mode();
        let db_gate = Arc::clone(&db);
        let dir_gate = data_dir.clone();
        let Ok(true) = tokio::task::spawn_blocking(move || {
            can_run_post_turn_pr_reconcile(&db_gate, &dir_gate, host_mode)
        })
        .await
        else {
            return;
        };
        let db_proj = Arc::clone(&db);
        let pid_load = project_id.clone();
        let Ok(Ok(Some(repo))) = tokio::task::spawn_blocking(move || {
            let proj = db_proj.get_project(&pid_load)?;
            Ok::<_, DbError>(resolve_project_repo(&proj))
        })
        .await
        else {
            return;
        };
        let expected_slug = repo.slug().to_ascii_lowercase();
        let Some(wt_state) =
            read_verified_worktree_state(Path::new(&wt_path), &expected_slug, &session_id).await
        else {
            return;
        };
        let gh = GhCli::new();
        let Ok(Ok(mut prs)) = tokio::time::timeout(
            Duration::from_secs(POST_TURN_RECONCILE_TIMEOUT_SECS),
            gh.sync_project_prs(&repo),
        )
        .await
        else {
            return;
        };
        let has_matching = prs.iter().any(|pr| {
            pr.get("state")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("open"))
                && pr.get("headBranch").and_then(Value::as_str) == Some(wt_state.branch.as_str())
                && pr
                    .get("headSha")
                    .and_then(Value::as_str)
                    .is_some_and(|sha| sha.eq_ignore_ascii_case(&wt_state.head_sha))
        });
        if !has_matching {
            return;
        }
        if discover_verified_project_pr_owners(&db, &project_id, &repo, &mut prs)
            .await
            .is_ok()
        {
            let pid_bind = project_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                bind_verified_synced_project_prs(&db, &pid_bind, &prs)
            })
            .await;
        }
    });
}

fn parse_registered_repos(db: &DeskDb) -> BTreeSet<String> {
    let mut repos = BTreeSet::new();
    let Ok(projects) = db.list_projects(false) else {
        return repos;
    };
    for proj in projects {
        if let Some(repo) = resolve_project_repo(&proj) {
            repos.insert(repo.slug().to_ascii_lowercase());
        }
    }
    repos
}

struct DeliveryEligibility {
    eligible_session_ids: Vec<String>,
    existing_same_head: usize,
    cap_reached: usize,
}

fn check_pr_delivery_eligibility(
    db: &DeskDb,
    repository: &str,
    pr_number: i64,
    head_sha: &str,
    session_ids: &[String],
) -> Result<DeliveryEligibility, DbError> {
    let repo_lower = repository.to_ascii_lowercase();
    db.with_conn(|conn| {
        let mut eligible = Vec::new();
        let mut existing_same_head = 0usize;
        let mut cap_reached = 0usize;
        let total_for_pr: i64 = conn.query_row(
            "SELECT COUNT(*) FROM session_pr_feedback_deliveries WHERE repository = ?1 AND pr_number = ?2",
            rusqlite_params(&repo_lower, pr_number),
            |row| row.get(0),
        )?;
        let mut remaining_cap =
            (MAX_PR_FEEDBACK_NOTIFICATIONS_PER_PR - total_for_pr).max(0) as usize;
        for sid in session_ids {
            let link_active: Option<i64> = {
                let mut stmt = conn.prepare(
                    "SELECT 1
                     FROM session_pr_links l
                     INNER JOIN sessions s ON s.id = l.session_id
                     WHERE l.session_id = ?1
                       AND l.repository = ?2
                       AND l.pr_number = ?3
                       AND l.closed_at IS NULL
                       AND s.archived_at IS NULL
                       AND s.ended_at IS NULL
                       AND s.status NOT IN ('archived', 'stopped', 'completed', 'failed', 'cancelled')
                     LIMIT 1",
                )?;
                let mut rows = stmt.query(af_desk_db::rusqlite::params![sid, &repo_lower, pr_number])?;
                rows.next()?.map(|r| r.get(0)).transpose()?
            };
            if link_active.is_none() {
                continue;
            }
            let already_delivered: Option<i64> = {
                let mut stmt = conn.prepare(
                    "SELECT 1
                     FROM session_pr_feedback_deliveries
                     WHERE session_id = ?1 AND repository = ?2 AND pr_number = ?3 AND head_sha = ?4
                     LIMIT 1",
                )?;
                let mut rows = stmt.query(af_desk_db::rusqlite::params![
                    sid, &repo_lower, pr_number, head_sha
                ])?;
                rows.next()?.map(|r| r.get(0)).transpose()?
            };
            if already_delivered.is_some() {
                existing_same_head += 1;
                continue;
            }
            if remaining_cap == 0 {
                cap_reached += 1;
                continue;
            }
            remaining_cap -= 1;
            eligible.push(sid.clone());
        }
        Ok(DeliveryEligibility {
            eligible_session_ids: eligible,
            existing_same_head,
            cap_reached,
        })
    })
}

fn rusqlite_params<'a>(repo: &'a str, pr_number: i64) -> (&'a str, i64) {
    (repo, pr_number)
}

fn enrich_created_open_delivery_summary(
    db: &DeskDb,
    session_id: &str,
    repository: &str,
    pr_number: i64,
    head_sha: &str,
    inbox_item_id: &str,
    summary_json: &Value,
) -> Result<bool, DbError> {
    let repo_lower = repository.to_ascii_lowercase();
    let summary_str = serde_json::to_string(summary_json)?;
    db.with_write_tx(|tx| {
        let is_still_open: Option<i64> = {
            let mut stmt = tx.prepare(
                "SELECT 1 FROM inbox_items WHERE id = ?1 AND status = 'open' AND resolved_at IS NULL LIMIT 1",
            )?;
            let mut rows = stmt.query([inbox_item_id])?;
            rows.next()?.map(|r| r.get(0)).transpose()?
        };
        if is_still_open.is_none() {
            return Ok(false);
        }
        let now = af_desk_db::write::now_iso();
        let updated = tx.execute(
            "UPDATE session_pr_feedback_deliveries
             SET summary_json = ?1, updated_at = ?2
             WHERE session_id = ?3 AND repository = ?4 AND pr_number = ?5 AND head_sha = ?6 AND inbox_item_id = ?7",
            af_desk_db::rusqlite::params![
                summary_str,
                now,
                session_id,
                repo_lower,
                pr_number,
                head_sha,
                inbox_item_id,
            ],
        )?;
        Ok(updated > 0)
    })
}

pub(crate) async fn poll_session_pr_feedback_once(
    runtime: &AutomationRuntime,
    source: &dyn PrFeedbackSource,
    poller_state: &mut PrFeedbackPollerState,
    now_ms: i64,
) -> PrFeedbackPollReport {
    let util_exec = make_utility_executor(
        Arc::clone(&runtime.db),
        Arc::clone(&runtime.state),
        runtime.data_dir.clone(),
    );
    poll_session_pr_feedback_once_with_executor(
        runtime,
        source,
        poller_state,
        now_ms,
        Some(&util_exec),
    )
    .await
}

pub(crate) async fn poll_session_pr_feedback_once_with_executor(
    runtime: &AutomationRuntime,
    source: &dyn PrFeedbackSource,
    poller_state: &mut PrFeedbackPollerState,
    now_ms: i64,
    util_executor: Option<&Arc<dyn UtilityModelExecutor>>,
) -> PrFeedbackPollReport {
    let mut report = PrFeedbackPollReport::default();
    let settings = read_settings_json(&runtime.data_dir);
    if !read_sessions_settings(&settings).pr_feedback {
        report.disabled = true;
        return report;
    }
    let db_estop = Arc::clone(&runtime.db);
    let host_mode = runtime.state.current_host_mode();
    let estop_blocked = tokio::task::spawn_blocking(move || {
        crate::policy_shadow::enforce_stop_policy(&db_estop, host_mode, false, false).is_err()
    })
    .await
    .unwrap_or(true);
    if estop_blocked {
        return report;
    }
    if poller_state.is_globally_rate_limited(now_ms) {
        report.skipped_backoff += 1;
        return report;
    }

    let db_for_list = Arc::clone(&runtime.db);
    let Ok(Ok((links, registered_repos))) = tokio::task::spawn_blocking(move || {
        let links = db_for_list.list_active_session_pr_links(None)?;
        let repos = parse_registered_repos(&db_for_list);
        Ok::<_, DbError>((links, repos))
    })
    .await
    else {
        return report;
    };

    if links.is_empty() {
        return report;
    }

    let mut grouped: BTreeMap<(String, i64), Vec<String>> = BTreeMap::new();
    for link in links {
        if link.pr_number <= 0 {
            continue;
        }
        let repo_lower = link.repository.to_ascii_lowercase();
        if !registered_repos.contains(&repo_lower) {
            report.skipped_unregistered += 1;
            continue;
        }
        grouped
            .entry((repo_lower, link.pr_number))
            .or_default()
            .push(link.session_id);
    }

    for ((repo_slug, pr_number), session_ids) in grouped {
        if !poller_state.is_due(&repo_slug, pr_number, now_ms) {
            report.skipped_backoff += 1;
            continue;
        }
        let Ok(repo_ref) = RepoRef::parse(&repo_slug) else {
            report.skipped_unregistered += 1;
            continue;
        };
        let Ok(pr_u64) = u64::try_from(pr_number) else {
            continue;
        };

        let _per_poller_guard = poller_state.pr_lock(&repo_slug, pr_number);
        let shared_lock = shared_pr_delivery_lock(&repo_slug, pr_number);
        let _delivery_guard = shared_lock.lock().await;

        let db_reval = Arc::clone(&runtime.db);
        let repo_reval = repo_slug.clone();
        let sids_reval = session_ids.clone();
        let Ok(Ok(valid_sids)) = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for sid in sids_reval {
                let Ok(sess) = db_reval.get_session(&sid) else {
                    continue;
                };
                if let Some(pid) = sess.project_id.as_deref()
                    && let Ok(proj) = db_reval.get_project(pid)
                    && let Some(r) = resolve_project_repo(&proj)
                    && r.slug().eq_ignore_ascii_case(&repo_reval)
                {
                    out.push(sid);
                }
            }
            Ok::<_, DbError>(out)
        })
        .await
        else {
            continue;
        };
        if valid_sids.is_empty() {
            report.skipped_unregistered += 1;
            continue;
        }

        report.fetched_prs += 1;
        let snapshot = match source.fetch_pr_feedback(&repo_ref, pr_u64).await {
            Ok(snap) => {
                poller_state.record_success(&repo_slug, pr_number);
                snap
            }
            Err(PrFeedbackFetchError::RateLimited {
                retry_after_secs, ..
            }) => {
                poller_state.record_rate_limit(&repo_slug, pr_number, retry_after_secs, now_ms);
                break;
            }
            Err(PrFeedbackFetchError::Transient(_)) => {
                poller_state.record_transient_failure(&repo_slug, pr_number, now_ms);
                continue;
            }
            Err(PrFeedbackFetchError::NotFound(_)) => {
                let db_close = Arc::clone(&runtime.db);
                let repo_c = repo_slug.clone();
                let sids = valid_sids.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    for sid in sids {
                        let _ = db_close.mark_session_pr_closed(&sid, &repo_c, pr_number);
                    }
                })
                .await;
                report.closed += 1;
                continue;
            }
            Err(PrFeedbackFetchError::Permanent(_)) => {
                poller_state.record_transient_failure(&repo_slug, pr_number, now_ms);
                continue;
            }
        };

        if matches!(snapshot.state.as_str(), "closed" | "merged") {
            let db_close = Arc::clone(&runtime.db);
            let repo_c = repo_slug.clone();
            let sids = valid_sids.clone();
            let _ = tokio::task::spawn_blocking(move || {
                for sid in sids {
                    let _ = db_close.mark_session_pr_closed(&sid, &repo_c, pr_number);
                }
            })
            .await;
            report.closed += 1;
            continue;
        }

        if snapshot.head_sha.trim().is_empty() {
            continue;
        }

        let Some(classified) = classify_pr_feedback(&repo_slug, pr_number, &snapshot) else {
            continue;
        };

        let db_elig = Arc::clone(&runtime.db);
        let repo_e = repo_slug.clone();
        let head_e = snapshot.head_sha.clone();
        let sids_e = valid_sids.clone();
        let Ok(Ok(elig)) = tokio::task::spawn_blocking(move || {
            check_pr_delivery_eligibility(&db_elig, &repo_e, pr_number, &head_e, &sids_e)
        })
        .await
        else {
            continue;
        };
        report.unchanged += elig.existing_same_head;
        report.cap_reached += elig.cap_reached;
        if elig.eligible_session_ids.is_empty() {
            continue;
        }

        let mut created: Vec<(String, Option<String>, String)> = Vec::new();
        for sid in elig.eligible_session_ids {
            let db_rec = Arc::clone(&runtime.db);
            let repo_c = repo_slug.clone();
            let head_c = snapshot.head_sha.clone();
            let title_c = classified.title.clone();
            let body_c = classified.body.clone();
            let pr_json_c = classified.pr_json.clone();
            let summary_c = classified.summary_json.clone();
            let cat = classified.category;
            let sid_c = sid.clone();
            let res = tokio::task::spawn_blocking(move || {
                let project_id = db_rec.get_session(&sid_c).ok().and_then(|s| s.project_id);
                let outcome = db_rec.record_session_pr_feedback_once(&SessionPrFeedbackInput {
                    session_id: &sid_c,
                    repository: &repo_c,
                    pr_number,
                    head_sha: &head_c,
                    category: cat,
                    project_id: project_id.as_deref(),
                    title: &title_c,
                    body: Some(&body_c),
                    pr_json: &pr_json_c,
                    summary_json: &summary_c,
                    max_notifications_per_pr: None,
                })?;
                Ok::<_, DbError>((project_id, outcome))
            })
            .await;

            if let Ok(Ok((project_id, outcome))) = res {
                match outcome {
                    SessionPrFeedbackOutcome::Created { inbox_item_id, .. } => {
                        report.created += 1;
                        created.push((sid, project_id, inbox_item_id));
                    }
                    SessionPrFeedbackOutcome::UpdatedExistingHead { .. } => {
                        report.updated += 1;
                    }
                    SessionPrFeedbackOutcome::UnchangedExistingHead { .. } => {
                        report.unchanged += 1;
                    }
                    SessionPrFeedbackOutcome::CapReached { .. } => {
                        report.cap_reached += 1;
                    }
                    SessionPrFeedbackOutcome::LinkNotActive => {}
                }
            }
        }

        if created.is_empty() {
            continue;
        }

        let notice_summary = resolve_notice_summary_with_executor(
            &settings,
            &format!("pr:{repo_slug}:{pr_number}:{}", snapshot.head_sha),
            &classified.body,
            Some(global_notice_dedup()),
            util_executor,
        )
        .await;
        let mut final_summary_json = classified.summary_json.clone();
        let mut enriched_inbox_ids: BTreeSet<String> = BTreeSet::new();
        if let (Some(obj), Some(summary)) = (final_summary_json.as_object_mut(), notice_summary) {
            obj.insert("summary".to_string(), Value::String(summary));
            for (sid, _, inbox_item_id) in &created {
                let db_enrich = Arc::clone(&runtime.db);
                let sid_en = sid.clone();
                let repo_en = repo_slug.clone();
                let head_en = snapshot.head_sha.clone();
                let inbox_en = inbox_item_id.clone();
                let sum_en = final_summary_json.clone();
                if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                    enrich_created_open_delivery_summary(
                        &db_enrich, &sid_en, &repo_en, pr_number, &head_en, &inbox_en, &sum_en,
                    )
                })
                .await
                {
                    enriched_inbox_ids.insert(inbox_item_id.clone());
                }
            }
        }

        sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
        for (sid, project_id, inbox_item_id) in created {
            let mut payload = json!({
                "sessionId": sid,
                "projectId": project_id,
                "repository": repo_slug,
                "prNumber": pr_number,
                "headSha": snapshot.head_sha,
                "category": classified.category.as_str(),
                "inboxItemId": inbox_item_id,
                "untrustedExternal": true,
            });
            if enriched_inbox_ids.contains(&inbox_item_id)
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("summary".to_string(), final_summary_json.clone());
            }
            let _ = dispatch_automation_event(
                runtime,
                "session.pr_feedback",
                project_id.as_deref(),
                &payload,
            )
            .await;
        }
    }

    report
}

pub(crate) fn spawn_session_pr_feedback_poller(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let runtime = AutomationRuntime {
        db,
        state,
        realtime,
        data_dir,
    };
    let source = GhPrFeedbackSource::new(GhCli::new());
    tokio::spawn(async move {
        let mut poller_state = PrFeedbackPollerState::default();
        let mut ticker =
            tokio::time::interval(Duration::from_secs(DEFAULT_PR_FEEDBACK_POLL_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let _ = poll_session_pr_feedback_once(
                        &runtime,
                        &source,
                        &mut poller_state,
                        af_desk_db::write::now_millis(),
                    )
                    .await;
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::UsageInitiatorKind;

    use super::*;
    use crate::utility_model::{UtilityModelError, UtilityModelFuture, UtilityModelRequest};

    struct FakePrFeedbackSource {
        calls: AtomicUsize,
        response: Mutex<Result<PrFeedbackSnapshot, PrFeedbackFetchError>>,
    }

    impl FakePrFeedbackSource {
        fn new(response: Result<PrFeedbackSnapshot, PrFeedbackFetchError>) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                response: Mutex::new(response),
            }
        }
    }

    impl PrFeedbackSource for FakePrFeedbackSource {
        fn fetch_pr_feedback<'a>(
            &'a self,
            _repo: &'a RepoRef,
            _pr_number: u64,
        ) -> PrFeedbackFuture<'a> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let resp = self.response.lock().expect("lock").clone();
            Box::pin(async move { resp })
        }
    }

    struct FluctuatingUtilityExecutor {
        calls: AtomicUsize,
        delay_ms: u64,
        on_call: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    }

    impl FluctuatingUtilityExecutor {
        fn new(delay_ms: u64) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                delay_ms,
                on_call: Mutex::new(None),
            })
        }
    }

    impl UtilityModelExecutor for FluctuatingUtilityExecutor {
        fn execute<'a>(
            &'a self,
            _provider: &'a str,
            _model: Option<&'a str>,
            _request: &'a UtilityModelRequest,
        ) -> UtilityModelFuture<'a> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let delay = self.delay_ms;
            let cb = self.on_call.lock().expect("lock").take();
            Box::pin(async move {
                if let Some(f) = cb {
                    f();
                }
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                if n > 10_000 {
                    return Err(UtilityModelError::Failed("unreachable".to_string()));
                }
                Ok(format!("Generated summary #{n}"))
            })
        }
    }

    fn init_git_repo(dir: &Path, origin_url: &str, branch: &str) -> String {
        fs::create_dir_all(dir).expect("mkdir repo");
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(dir)
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run(&["init", "-b", branch]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        run(&["remote", "add", "origin", origin_url]);
        fs::write(dir.join("README.md"), "hello\n").expect("write readme");
        run(&["add", "README.md"]);
        run(&["commit", "-m", "init"]);
        run(&["rev-parse", "HEAD"])
    }

    fn test_runtime(
        label: &str,
        settings_json: Value,
    ) -> (PathBuf, AutomationRuntime, String, String) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("af-pr-fb-{label}-{}-{nanos}", std::process::id()));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
        fs::write(
            data_dir.join("settings.json"),
            serde_json::to_string(&settings_json).expect("settings"),
        )
        .expect("write settings");

        let db = Arc::new(DeskDb::open(&data_dir.join("desk.db"), None).expect("open db"));
        let (proj, _) = db
            .create_project(&json!({
                "name": "PRProj",
                "path": repo_dir.display().to_string(),
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("create project");
        let (session, _) = db
            .create_session(
                &json!({
                    "title": "PR owner",
                    "provider": "claude",
                    "projectId": proj.id,
                    "startedBy": { "kind": "user" }
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create session");
        let runtime = AutomationRuntime {
            db,
            state: Arc::new(Batch3State::default()),
            realtime: Arc::new(Batch4State::default()),
            data_dir,
        };
        (root, runtime, proj.id, session.id)
    }

    fn sample_failing_snapshot(head_sha: &str, extra_comment: Option<&str>) -> PrFeedbackSnapshot {
        let mut inline_comments = vec![PrInlineComment {
            author: Some("reviewer".to_string()),
            path: "src/lib.rs".to_string(),
            line: Some(12),
            body: "Avoid unsafe".to_string(),
            url: None,
            created_at: None,
        }];
        if let Some(body) = extra_comment {
            inline_comments.push(PrInlineComment {
                author: Some("reviewer".to_string()),
                path: "src/main.rs".to_string(),
                line: Some(1),
                body: body.to_string(),
                url: None,
                created_at: None,
            });
        }
        PrFeedbackSnapshot {
            head_sha: head_sha.to_string(),
            state: "open".to_string(),
            url: "https://github.com/acme/demo/pull/7".to_string(),
            title: "Add feature".to_string(),
            checks_state: "success".to_string(),
            failing_checks: Vec::new(),
            changes_requested_reviews: vec![PrReviewFeedback {
                author: Some("reviewer".to_string()),
                body: "Please fix this".to_string(),
                url: None,
                submitted_at: None,
            }],
            inline_comments,
            mergeable: Some("conflicting".to_string()),
            merge_state: Some("dirty".to_string()),
        }
    }

    #[tokio::test]
    async fn capabilities_pr_feedback_disabled_has_zero_calls() {
        let (root, runtime, _pid, sid) = test_runtime(
            "disabled",
            json!({
                "sessions": { "prFeedback": false },
                "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
                "utilityModel": { "provider": "claude", "model": "haiku-4.5", "jobs": { "noticeSummaries": true } }
            }),
        );
        runtime
            .db
            .bind_session_verified_pr(&BindSessionPrLinkInput {
                session_id: &sid,
                repository: "acme/demo",
                pr_number: 42,
                server_verified: true,
            })
            .expect("bind pr");
        let source = FakePrFeedbackSource::new(Ok(sample_failing_snapshot("abc123", None)));
        let fake_util = FluctuatingUtilityExecutor::new(0);
        let exec: Arc<dyn UtilityModelExecutor> = fake_util.clone();
        let mut poller_state = PrFeedbackPollerState::default();
        let report = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut poller_state,
            1_000,
            Some(&exec),
        )
        .await;
        assert!(report.disabled);
        assert_eq!(report.fetched_prs, 0);
        assert_eq!(source.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn capabilities_pr_feedback_dedup_and_no_mutation() {
        let settings = json!({
            "sessions": { "prFeedback": true },
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": { "provider": "claude", "model": "haiku-4.5", "jobs": { "noticeSummaries": true } }
        });
        let (root, runtime, pid, sid) = test_runtime("dedup", settings);
        let (sid2, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "PR watcher 2",
                    "provider": "claude",
                    "projectId": pid,
                    "startedBy": { "kind": "user" }
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create session 2");
        for s in [&sid, &sid2.id] {
            runtime
                .db
                .bind_session_verified_pr(&BindSessionPrLinkInput {
                    session_id: s,
                    repository: "acme/demo",
                    pr_number: 7,
                    server_verified: true,
                })
                .expect("bind");
        }

        let secret = "ghp_123456789012345678901234567890123456";
        let mut snap = sample_failing_snapshot("sha-1-dedup-test", None);
        snap.changes_requested_reviews[0].body = format!("Please remove leaked token {secret}");
        let source = FakePrFeedbackSource::new(Ok(snap.clone()));
        let fake_util = FluctuatingUtilityExecutor::new(0);
        let exec: Arc<dyn UtilityModelExecutor> = fake_util.clone();
        let mut poller_state = PrFeedbackPollerState::default();

        let r1 = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut poller_state,
            1_000,
            Some(&exec),
        )
        .await;
        assert_eq!(r1.fetched_prs, 1);
        assert_eq!(r1.created, 2);
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 1);

        for i in 0..288 {
            let rn = poll_session_pr_feedback_once_with_executor(
                &runtime,
                &source,
                &mut poller_state,
                2_000 + i * 1_000,
                Some(&exec),
            )
            .await;
            assert_eq!(rn.created, 0);
            assert_eq!(rn.unchanged, 2);
        }
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 1);

        let items = runtime.db.list_inbox(None, None, 100).expect("list inbox");
        assert_eq!(items.len(), 2);
        for item in &items {
            let body = item.body.as_deref().unwrap_or("");
            assert!(!body.contains(secret), "secret leaked in inbox body");
            runtime
                .db
                .with_write_tx(|tx| {
                    tx.execute(
                        "UPDATE inbox_items SET status = 'resolved', resolution = '\"done\"', resolved_at = '2026-12-22T01:00:00Z' WHERE id = ?1",
                        [item.id.as_str()],
                    )?;
                    Ok(())
                })
                .expect("resolve inbox item");
        }
        assert!(runtime.db.list_scheduled_runs(20).unwrap().is_empty());

        let r_resolved = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut poller_state,
            400_000,
            Some(&exec),
        )
        .await;
        assert_eq!(r_resolved.created, 0);
        assert_eq!(r_resolved.unchanged, 2);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 1);

        let changed_snap = sample_failing_snapshot("sha-1-dedup-test", Some("New body comment"));
        *source.response.lock().expect("lock") = Ok(changed_snap);
        let events_before = runtime.db.list_events_after(0, 500).expect("events").len();
        let r_changed = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut poller_state,
            401_000,
            Some(&exec),
        )
        .await;
        assert_eq!(r_changed.created, 0);
        assert_eq!(r_changed.unchanged, 2);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 1);
        let events_after = runtime.db.list_events_after(0, 500).expect("events");
        assert!(
            !events_after[events_before..]
                .iter()
                .any(|e| e.event_type == "session.pr_feedback")
        );
        for item in runtime.db.list_inbox(None, None, 100).unwrap() {
            assert_eq!(item.status, "resolved");
            assert_eq!(item.attempts, 1);
        }

        let mut restarted_poller = PrFeedbackPollerState::default();
        let r_restart = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut restarted_poller,
            402_000,
            Some(&exec),
        )
        .await;
        assert_eq!(r_restart.created, 0);
        assert_eq!(r_restart.unchanged, 2);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 1);

        *source.response.lock().expect("lock") =
            Ok(sample_failing_snapshot("sha-2-dedup-test", None));
        let r_new_head = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut restarted_poller,
            403_000,
            Some(&exec),
        )
        .await;
        assert_eq!(r_new_head.created, 1);
        assert_eq!(r_new_head.cap_reached, 1);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 2);

        *source.response.lock().expect("lock") =
            Ok(sample_failing_snapshot("sha-3-dedup-test", None));
        let r_cap = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut restarted_poller,
            404_000,
            Some(&exec),
        )
        .await;
        assert_eq!(r_cap.created, 0);
        assert_eq!(r_cap.cap_reached, 2);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 2);

        let (checks_state, failing) = extract_failing_checks(&json!({
            "state": "failure",
            "total": 2,
            "passed": 1,
            "failed": 1,
            "pending": 0,
            "checks": [
                { "name": "lint", "status": "completed", "conclusion": "success" },
                { "name": "unit-tests", "status": "completed", "conclusion": "failure" }
            ]
        }));
        assert_eq!(checks_state, "failure");
        assert_eq!(failing, vec!["unit-tests".to_string()]);

        assert_eq!(parse_retry_after_secs("HTTP 429 Retry-After: 900"), 900);
        assert_eq!(parse_retry_after_secs("secondary rate limit"), 600);

        let (sid_other_pr, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "PR 8 owner",
                    "provider": "claude",
                    "projectId": pid,
                    "startedBy": { "kind": "user" }
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create sid other pr");
        runtime
            .db
            .bind_session_verified_pr(&BindSessionPrLinkInput {
                session_id: &sid_other_pr.id,
                repository: "acme/demo",
                pr_number: 8,
                server_verified: true,
            })
            .expect("bind pr 8");

        *source.response.lock().expect("lock") = Err(PrFeedbackFetchError::RateLimited {
            retry_after_secs: 600,
            message: "rate limit".to_string(),
        });
        let calls_before_rl = source.calls.load(Ordering::SeqCst);
        let _ = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut restarted_poller,
            500_000,
            Some(&exec),
        )
        .await;
        assert_eq!(source.calls.load(Ordering::SeqCst), calls_before_rl + 1);
        assert!(restarted_poller.is_globally_rate_limited(501_000));
        let skipped_rl = poll_session_pr_feedback_once_with_executor(
            &runtime,
            &source,
            &mut restarted_poller,
            501_000,
            Some(&exec),
        )
        .await;
        assert_eq!(skipped_rl.fetched_prs, 0);
        assert!(skipped_rl.skipped_backoff >= 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pr_feedback_concurrent_polls_and_resolve_during_model() {
        let settings = json!({
            "sessions": { "prFeedback": true },
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": { "provider": "claude", "model": "haiku-4.5", "jobs": { "noticeSummaries": true } }
        });
        let (root, runtime, _pid, sid) = test_runtime("concurrent", settings);
        runtime
            .db
            .bind_session_verified_pr(&BindSessionPrLinkInput {
                session_id: &sid,
                repository: "acme/demo",
                pr_number: 55,
                server_verified: true,
            })
            .expect("bind");

        let source = FakePrFeedbackSource::new(Ok(sample_failing_snapshot("sha-conc-1", None)));
        let fake_util = FluctuatingUtilityExecutor::new(40);
        let db_cb = Arc::clone(&runtime.db);
        *fake_util.on_call.lock().expect("lock") = Some(Box::new(move || {
            let _ = db_cb.with_write_tx(|tx| {
                tx.execute(
                    "UPDATE inbox_items SET status = 'resolved', resolution = '\"mid_flight\"', resolved_at = '2026-12-22T02:00:00Z'",
                    [],
                )?;
                Ok(())
            });
        }));
        let exec: Arc<dyn UtilityModelExecutor> = fake_util.clone();

        let mut p1 = PrFeedbackPollerState::default();
        let mut p2 = PrFeedbackPollerState::default();
        let (r1, r2) = tokio::join!(
            poll_session_pr_feedback_once_with_executor(
                &runtime,
                &source,
                &mut p1,
                1_000,
                Some(&exec),
            ),
            poll_session_pr_feedback_once_with_executor(
                &runtime,
                &source,
                &mut p2,
                1_000,
                Some(&exec),
            )
        );
        assert_eq!(r1.created + r2.created, 1);
        assert_eq!(fake_util.calls.load(Ordering::SeqCst), 1);

        let items = runtime.db.list_inbox(None, None, 100).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "resolved");
        assert_eq!(
            items[0].resolution.as_ref().and_then(Value::as_str),
            Some("mid_flight")
        );
        assert_eq!(items[0].attempts, 1);
        let delivery_summary: String = runtime
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT summary_json FROM session_pr_feedback_deliveries LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .unwrap();
        let summary_val: Value = serde_json::from_str(&delivery_summary).unwrap();
        assert!(summary_val.get("summary").is_none());
        let events = runtime.db.list_events_after(0, 500).unwrap();
        for fb_evt in events
            .iter()
            .filter(|e| e.event_type == "session.pr_feedback")
        {
            assert!(
                fb_evt.payload.get("summary").is_none(),
                "mid-flight resolved item must omit discarded summary: {}",
                fb_evt.payload
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn pr_feedback_verified_git_ownership_discovery() {
        let (root, runtime, pid, _sid) = test_runtime("git-own", json!({}));
        let wt_owner = root.join("wt-owner");
        let sha = init_git_repo(
            &wt_owner,
            "https://github.com/acme/demo.git",
            "feat/verified",
        );

        let (owner_sess, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "Verified worktree owner",
                    "role": "agent",
                    "provider": "claude",
                    "projectId": pid,
                    "worktreePath": wt_owner.display().to_string(),
                    "branch": "feat/verified",
                    "startedBy": { "kind": "user" }
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create owner");
        let (branch_only_sess, _) = runtime
            .db
            .create_session(
                &json!({
                    "title": "Branch guess only",
                    "role": "agent",
                    "provider": "claude",
                    "projectId": pid,
                    "branch": "feat/verified",
                    "startedBy": { "kind": "user" }
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create branch only");

        let repo = RepoRef::parse("acme/demo").unwrap();
        let mut prs = vec![
            json!({
                "number": 105,
                "state": "open",
                "headBranch": "feat/verified",
                "headSha": sha,
                "headRepository": "acme/demo"
            }),
            json!({
                "number": 106,
                "state": "open",
                "headBranch": "feat/verified",
                "headSha": sha,
                "headRepository": "fork/demo"
            }),
            json!({
                "number": 108,
                "state": "open",
                "headBranch": "feat/verified",
                "headSha": sha,
                "headRepository": Value::Null
            }),
            json!({
                "number": 109,
                "state": "open",
                "headBranch": "feat/verified",
                "headSha": sha
            }),
        ];
        let matched = discover_verified_project_pr_owners(&runtime.db, &pid, &repo, &mut prs)
            .await
            .expect("discover");
        assert_eq!(matched, 1);
        assert_eq!(prs[0]["sessionId"], owner_sess.id);
        assert!(prs[1].get("sessionId").is_none());
        assert!(prs[2].get("sessionId").is_none());
        assert!(prs[3].get("sessionId").is_none());

        let bound = bind_verified_synced_project_prs(&runtime.db, &pid, &prs).expect("bind");
        assert_eq!(bound, 1);
        let links = runtime.db.list_active_session_pr_links(None).unwrap();
        assert!(
            links
                .iter()
                .any(|l| l.session_id == owner_sess.id && l.pr_number == 105)
        );
        assert!(!links.iter().any(|l| l.pr_number == 106));
        assert!(!links.iter().any(|l| l.session_id == branch_only_sess.id));

        let wt_dup = root.join("wt-dup");
        let _dup_sha = init_git_repo(&wt_dup, "https://github.com/acme/demo.git", "feat/verified");
        let mut ambig_prs = vec![json!({
            "number": 107,
            "state": "open",
            "headBranch": "feat/verified",
            "headSha": sha,
            "headRepository": "acme/demo"
        })];
        let _dup_sess = runtime
            .db
            .create_session(
                &json!({
                    "title": "Dup owner",
                    "role": "worker",
                    "provider": "claude",
                    "projectId": pid,
                    "worktreePath": wt_owner.display().to_string(),
                    "branch": "feat/verified",
                    "startedBy": { "kind": "user" }
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create dup");
        let matched_ambig =
            discover_verified_project_pr_owners(&runtime.db, &pid, &repo, &mut ambig_prs)
                .await
                .expect("discover ambig");
        assert_eq!(matched_ambig, 0);
        assert!(ambig_prs[0].get("sessionId").is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn post_turn_pr_reconcile_gates_on_pr_feedback_and_estop() {
        let (root_off, rt_off, _pid, _sid) = test_runtime(
            "reconcile-off",
            json!({ "sessions": { "prFeedback": false } }),
        );
        assert!(!can_run_post_turn_pr_reconcile(
            &rt_off.db,
            &rt_off.data_dir,
            af_protocol::host_mode::HostMode::Normal,
        ));
        let _ = fs::remove_dir_all(&root_off);

        let (root_on, rt_on, _pid, _sid) = test_runtime(
            "reconcile-on",
            json!({ "sessions": { "prFeedback": true } }),
        );
        assert!(can_run_post_turn_pr_reconcile(
            &rt_on.db,
            &rt_on.data_dir,
            af_protocol::host_mode::HostMode::Normal,
        ));
        rt_on.db.set_estop(true).expect("enable estop");
        assert!(!can_run_post_turn_pr_reconcile(
            &rt_on.db,
            &rt_on.data_dir,
            af_protocol::host_mode::HostMode::Normal,
        ));
        let _ = fs::remove_dir_all(&root_on);
    }
}
