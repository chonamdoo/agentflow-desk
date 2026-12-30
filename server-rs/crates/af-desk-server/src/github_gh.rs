use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use af_desk_db::write::{
    normalize_github_checks_summary, normalize_github_issue_state_reason,
    normalize_github_mergeable, normalize_github_pr_state, normalize_github_review_decision,
};
use af_redact::redact_text_secrets_untruncated_json;
use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::github_remote::{PortError, RepoRef};
use crate::publish_credential::strip_publish_credential_env;
use crate::qa_tooling::is_executable_file;

pub const AFDESK_TEST_GH_BIN_ENV: &str = "AFDESK_TEST_GH_BIN";

const DEFAULT_GH_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECTION_DISPLAY_TTL: Duration = Duration::from_secs(60);
const DEFAULT_ISSUE_PAGE_LIMIT: usize = 100;
const PR_HEAD_JSON_FIELDS: &str = "number,state,headRefName,headRefOid";
const PR_HEAD_LIST_LIMIT: usize = 1000;
const GITHUB_USER_UNKNOWN: &str = "GitHub 사용자 정보를 확인할 수 없습니다.";

fn disconnected(msg: String) -> Value {
    serde_json::json!({
        "connected": false, "login": Value::Null, "source": "gh", "account": Value::Null, "message": msg
    })
}

struct SharedConnectionCheck {
    order: u64,
    result: watch::Receiver<Option<Value>>,
}

#[derive(Default)]
struct ConnectionEntry {
    last_started: u64,
    last_recorded: u64,
    connected: Option<(Instant, Value)>,
    in_flight: Option<SharedConnectionCheck>,
}

impl ConnectionEntry {
    fn start(&mut self) -> u64 {
        self.last_started += 1;
        self.last_started
    }

    fn record(&mut self, order: u64, status: &Value) {
        if order < self.last_recorded {
            return;
        }
        self.last_recorded = order;
        self.connected = (status["connected"] == true).then(|| (Instant::now(), status.clone()));
        self.in_flight.take_if(|check| check.order <= order);
    }
}

#[derive(Default)]
pub struct ConnectionDisplayCache {
    entries: Mutex<HashMap<PathBuf, ConnectionEntry>>,
}

impl ConnectionDisplayCache {
    fn entries(&self) -> MutexGuard<'_, HashMap<PathBuf, ConnectionEntry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record(&self, bin: &Path, order: u64, status: &Value) {
        if let Some(entry) = self.entries().get_mut(bin) {
            entry.record(order, status);
        }
    }

    pub fn forget_login(&self) {
        for entry in self.entries().values_mut() {
            let order = entry.start();
            entry.record(order, &Value::Null);
        }
    }

    pub async fn recheck(&self, gh: &GhCli) -> Value {
        let Ok(bin) = gh.resolve_binary() else {
            return gh.connection_status().await;
        };
        let order = self.entries().entry(bin.clone()).or_default().start();
        let status = gh.connection_status().await;
        self.record(&bin, order, &status);
        status
    }

    pub async fn recent(self: &Arc<Self>, gh: &GhCli) -> Value {
        let Ok(bin) = gh.resolve_binary() else {
            return gh.connection_status().await;
        };
        let mut result = {
            let mut entries = self.entries();
            let entry = entries.entry(bin.clone()).or_default();
            if let Some((completed_at, status)) = &entry.connected
                && completed_at.elapsed() < CONNECTION_DISPLAY_TTL
            {
                return status.clone();
            }
            match &entry.in_flight {
                Some(check) if check.result.has_changed().is_ok() => check.result.clone(),
                _ => {
                    let (finish, result) = watch::channel(None);
                    let order = entry.start();
                    entry.in_flight = Some(SharedConnectionCheck {
                        order,
                        result: result.clone(),
                    });
                    let (cache, gh) = (Arc::clone(self), gh.clone());
                    tokio::spawn(async move {
                        let status = gh.connection_status().await;
                        cache.record(&bin, order, &status);
                        finish.send_replace(Some(status));
                    });
                    result
                }
            }
        };
        result
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|status| status.clone())
            .unwrap_or_else(|| disconnected(GITHUB_USER_UNKNOWN.to_string()))
    }
}

#[derive(Debug, Clone)]
pub struct GhCli {
    bin_override: Option<PathBuf>,
    test_bin_env_override: Option<Option<String>>,
    path_env_override: Option<Option<String>>,
    system_dirs: Vec<PathBuf>,
    timeout: Duration,
    issue_page_limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestHead {
    pub number: u64,
    pub is_open: bool,
    pub branch: String,
    pub commit: String,
}

impl PullRequestHead {
    fn parse(item: &Value) -> Result<Self, PortError> {
        let incomplete =
            || PortError::ParseError("gh pr list returned an incomplete pull request".into());
        let state = str_field(item, "state", None).ok_or_else(incomplete)?;
        Ok(Self {
            number: item["number"].as_u64().ok_or_else(incomplete)?,
            is_open: !["merged", "closed"]
                .iter()
                .any(|ended| state.eq_ignore_ascii_case(ended)),
            branch: str_field(item, "headRefName", None)
                .ok_or_else(incomplete)?
                .to_string(),
            commit: str_field(item, "headRefOid", None)
                .ok_or_else(incomplete)?
                .to_string(),
        })
    }
}

impl Default for GhCli {
    fn default() -> Self {
        Self::new()
    }
}

fn str_field<'a>(obj: &'a Value, k1: &str, k2: Option<&str>) -> Option<&'a str> {
    obj.get(k1)
        .or_else(|| k2.and_then(|k| obj.get(k)))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn author_login(obj: &Value) -> Option<String> {
    obj.get("author")
        .or_else(|| obj.get("user"))
        .and_then(|a| {
            a.as_str()
                .or_else(|| a.get("login").and_then(Value::as_str))
        })
        .map(ToString::to_string)
}

fn normalize_issue_json(item: &Value) -> Option<Value> {
    let number = item
        .get("number")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)?;
    let (title, url) = (
        str_field(item, "title", None)?,
        str_field(item, "url", None)?,
    );
    let state = if str_field(item, "state", None).is_some_and(|s| s.eq_ignore_ascii_case("closed"))
    {
        "closed"
    } else {
        "open"
    };
    let labels: Vec<String> = item
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| {
            l.as_str()
                .or_else(|| l.get("name").and_then(Value::as_str))
                .map(ToString::to_string)
        })
        .collect();
    let comments = item
        .get("comments")
        .and_then(|c| c.as_i64().or_else(|| c.as_array().map(|a| a.len() as i64)))
        .unwrap_or(0)
        .max(0);
    let mut out = serde_json::json!({
        "number": number, "title": title, "state": state, "url": url, "labels": labels,
        "author": author_login(item), "body": item["body"].as_str(), "comments": comments,
        "createdAt": item["createdAt"].as_str(), "updatedAt": item["updatedAt"].as_str(),
        "closedAt": item["closedAt"].as_str(),
        "stateReason": normalize_github_issue_state_reason(item["stateReason"].as_str()),
    });
    if let Some(assoc) = normalize_author_association(item)
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("authorAssociation".into(), Value::String(assoc));
    }
    Some(out)
}

pub fn normalize_author_association(raw: &Value) -> Option<String> {
    let assoc = str_field(raw, "authorAssociation", None)
        .or_else(|| str_field(raw, "author_association", None))?
        .to_ascii_lowercase();
    if [
        "owner",
        "member",
        "collaborator",
        "contributor",
        "first_time_contributor",
        "first_timer",
        "mannequin",
        "none",
    ]
    .contains(&assoc.as_str())
    {
        Some(assoc)
    } else {
        None
    }
}

fn normalize_pr_reviews_with_mode(raw: Option<&Value>, trust_before_cap: bool) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let parsed: Vec<Value> = arr
        .iter()
        .enumerate()
        .filter_map(|(ix, r)| {
            let state = match str_field(r, "state", None)?.to_ascii_lowercase().as_str() {
                s @ ("approved" | "changes_requested" | "commented" | "dismissed" | "pending") => {
                    s.to_string()
                }
                _ => return None,
            };
            let assoc = normalize_author_association(r);
            if trust_before_cap
                && !matches!(assoc.as_deref(), Some("owner" | "member" | "collaborator"))
            {
                return None;
            }
            let id = r
                .get("id")
                .and_then(|v| {
                    v.as_str()
                        .map(ToString::to_string)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                })
                .unwrap_or_else(|| format!("review-{}", ix + 1));
            let mut obj = serde_json::json!({
                "id": id, "author": author_login(r), "state": state,
                "body": r["body"].as_str().unwrap_or(""), "submittedAt": r["submittedAt"].as_str(), "url": r["url"].as_str(),
            });
            if let Some(a) = assoc {
                obj["authorAssociation"] = Value::String(a);
            }
            Some(obj)
        })
        .collect();
    let cap = if trust_before_cap { 100 } else { 20 };
    parsed[parsed.len().saturating_sub(cap)..].to_vec()
}

fn normalize_pr_reviews(raw: Option<&Value>) -> Vec<Value> {
    normalize_pr_reviews_with_mode(raw, false)
}

fn normalize_pr_json(item: &Value) -> Option<Value> {
    let number = item
        .get("number")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)?;
    let (title, url) = (
        str_field(item, "title", None)?,
        str_field(item, "url", None)?,
    );
    let is_draft = item["isDraft"].as_bool().unwrap_or(false);
    let state = normalize_github_pr_state(str_field(item, "state", None), is_draft);
    let head_sha = str_field(item, "headRefOid", Some("headSha"))
        .or_else(|| str_field(item, "head_sha", None));
    let head_repository = item
        .get("headRepository")
        .and_then(|hr| {
            let name = hr
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let owner = item
                .get("headRepositoryOwner")
                .and_then(|o| o.get("login").and_then(Value::as_str))
                .or_else(|| {
                    hr.get("owner")
                        .and_then(|o| o.get("login").and_then(Value::as_str))
                })
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match (owner, name) {
                (Some(o), Some(n)) => Some(format!("{o}/{n}").to_ascii_lowercase()),
                _ => hr
                    .get("nameWithOwner")
                    .or_else(|| hr.get("full_name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_ascii_lowercase()),
            }
        })
        .or_else(|| {
            item.get("headRepository")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase())
        });
    let mut pr = serde_json::json!({
        "number": number, "title": title, "state": state, "isDraft": is_draft, "url": url,
        "headBranch": item["headRefName"].as_str().unwrap_or(""), "baseBranch": item["baseRefName"].as_str().unwrap_or(""),
        "headSha": head_sha,
        "checks": normalize_github_checks_summary(item.get("statusCheckRollup").or_else(|| item.get("checks"))),
        "author": author_login(item),
        "reviewDecision": normalize_github_review_decision(item["reviewDecision"].as_str()),
        "mergeable": normalize_github_mergeable(item["mergeable"].as_str()),
        "createdAt": item["createdAt"].as_str(), "updatedAt": item["updatedAt"].as_str(),
        "mergedAt": item["mergedAt"].as_str(), "closedAt": item["closedAt"].as_str(),
    });
    if let Some(hr) = head_repository
        && let Some(obj) = pr.as_object_mut()
    {
        obj.insert("headRepository".into(), Value::String(hr));
    }
    if let Some(assoc) = normalize_author_association(item)
        && let Some(obj) = pr.as_object_mut()
    {
        obj.insert("authorAssociation".into(), Value::String(assoc));
    }
    if let Some(req_arr) = item
        .get("reviewRequests")
        .or_else(|| item.get("requestedReviewers"))
        .and_then(Value::as_array)
        && let Some(obj) = pr.as_object_mut()
    {
        let mut reviewers = Vec::new();
        for req in req_arr {
            let name = req
                .as_str()
                .or_else(|| req.get("login").and_then(Value::as_str))
                .or_else(|| req.get("slug").and_then(Value::as_str))
                .or_else(|| req.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(n) = name
                && !reviewers
                    .iter()
                    .any(|existing: &String| existing.eq_ignore_ascii_case(n))
            {
                reviewers.push(n.to_string());
            }
        }
        obj.insert("requestedReviewers".into(), serde_json::json!(reviewers));
    }
    Some(pr)
}

pub fn is_self_posted_comment_body(body: &str) -> bool {
    let lc = body.to_ascii_lowercase();
    lc.contains("<!-- afdesk-") || lc.contains("<!-- af-desk-") || lc.contains("<!-- agentflow-")
}

fn parse_issue_comments_with_mode(
    raw: Option<&Value>,
    fallback_url: &str,
    trust_before_cap: bool,
) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let parsed: Vec<Value> = arr
        .iter()
        .enumerate()
        .filter_map(|(ix, c)| {
            let assoc = normalize_author_association(c);
            if trust_before_cap
                && !matches!(assoc.as_deref(), Some("owner" | "member" | "collaborator"))
            {
                return None;
            }
            let (body, created_at) = (
                c.get("body").and_then(Value::as_str)?,
                str_field(c, "createdAt", Some("created_at"))?,
            );
            let url = str_field(c, "url", Some("html_url"))
                .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                .unwrap_or(fallback_url);
            let raw_id = c.get("databaseId").or_else(|| c.get("id"));
            let id = raw_id
                .filter(|v| trust_before_cap && v.is_string())
                .cloned()
                .unwrap_or_else(|| {
                    raw_id
                        .and_then(Value::as_i64)
                        .or_else(|| {
                            url.rsplit("issuecomment-")
                                .next()
                                .and_then(|s| s.parse::<i64>().ok())
                        })
                        .unwrap_or((ix + 1) as i64)
                        .into()
                });
            let mut obj = serde_json::json!({
                "id": id,
                "author": author_login(c),
                "body": body,
                "createdAt": created_at,
                "url": url,
                "fromSelf": is_self_posted_comment_body(body),
            });
            if let Some(a) = assoc {
                obj["authorAssociation"] = Value::String(a);
            }
            Some(obj)
        })
        .collect();
    let cap = if trust_before_cap { 100 } else { 20 };
    parsed[parsed.len().saturating_sub(cap)..].to_vec()
}

pub fn parse_issue_comments(raw: Option<&Value>, fallback_url: &str) -> Vec<Value> {
    parse_issue_comments_with_mode(raw, fallback_url, false)
}

fn extract_merge_commit_sha(stdout: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(stdout.trim()).ok()?;
    str_field(&parsed, "sha", Some("merge_commit_sha"))
        .or_else(|| {
            parsed
                .get("mergeCommit")
                .and_then(|m| str_field(m, "oid", None))
        })
        .map(ToString::to_string)
}

fn is_gh_merge_conflict(msg: &str) -> bool {
    let lc = msg.to_ascii_lowercase();
    [
        "head branch was modified",
        "head commit",
        "head sha",
        "head_sha",
        "headrefoid",
        "match-head-commit",
        "expectedheadoid",
        "expected head",
        "stale",
        "does not match",
        "mismatch",
        "merge conflict",
        "not mergeable",
        "cannot be merged",
        "http 409",
        "http 422",
        "409 conflict",
        "422 unprocessable",
    ]
    .iter()
    .any(|n| lc.contains(n))
}

impl GhCli {
    pub fn new() -> Self {
        Self {
            bin_override: None,
            test_bin_env_override: None,
            path_env_override: None,
            system_dirs: vec![
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ],
            timeout: DEFAULT_GH_TIMEOUT,
            issue_page_limit: DEFAULT_ISSUE_PAGE_LIMIT,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_bin(bin_path: PathBuf) -> Self {
        Self {
            bin_override: Some(bin_path),
            test_bin_env_override: None,
            path_env_override: None,
            system_dirs: Vec::new(),
            timeout: DEFAULT_GH_TIMEOUT,
            issue_page_limit: DEFAULT_ISSUE_PAGE_LIMIT,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_env(
        test_gh_bin: Option<String>,
        path_env: Option<String>,
        system_dirs: Vec<PathBuf>,
    ) -> Self {
        Self {
            bin_override: None,
            test_bin_env_override: Some(test_gh_bin),
            path_env_override: Some(path_env),
            system_dirs,
            timeout: DEFAULT_GH_TIMEOUT,
            issue_page_limit: DEFAULT_ISSUE_PAGE_LIMIT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_issue_page_limit(mut self, limit: usize) -> Self {
        self.issue_page_limit = limit.max(1);
        self
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn issue_page_limit(&self) -> usize {
        self.issue_page_limit
    }

    pub fn resolve_binary(&self) -> Result<PathBuf, PortError> {
        let test_bin_env = match &self.test_bin_env_override {
            Some(val) => val.clone(),
            None => std::env::var(AFDESK_TEST_GH_BIN_ENV).ok(),
        };
        let path_env = match &self.path_env_override {
            Some(val) => val.clone(),
            None => std::env::var("PATH").ok(),
        };
        let system_refs: Vec<&Path> = self.system_dirs.iter().map(PathBuf::as_path).collect();
        resolve_gh_binary_with_env(
            self.bin_override.as_deref(),
            test_bin_env.as_deref(),
            path_env.as_deref(),
            &system_refs,
        )
    }

    pub async fn run_gh(&self, args: &[String]) -> Result<String, PortError> {
        let bin = self.resolve_binary()?;
        let mut cmd = Command::new(&bin);
        strip_publish_credential_env(&mut cmd);
        cmd.env_remove(crate::config::TOKEN_ENV_VAR);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let child = cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                PortError::GhNotFound
            } else {
                PortError::SpawnFailed(format!("{}: {err}", bin.display()))
            }
        })?;

        let output = match tokio::time::timeout(self.timeout, child.wait_with_output()).await {
            Ok(Ok(out)) => out,
            Ok(Err(err)) => {
                return Err(PortError::Io(format!(
                    "gh process wait failed ({}): {err}",
                    bin.display()
                )));
            }
            Err(_) => {
                return Err(PortError::TimedOut(format!(
                    "gh {} timed out after {}ms",
                    args.first().map_or("command", String::as_str),
                    self.timeout.as_millis()
                )));
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if !output.status.success() {
            let code = output.status.code();
            let detail = summarize_gh_error(&stderr, &stdout);
            if is_gh_unauthenticated(code, &stderr, &stdout) {
                return Err(PortError::GhUnauthenticated(code, detail));
            }
            if is_gh_not_found(code, &stderr, &stdout) {
                return Err(PortError::NotFound(detail));
            }
            return Err(PortError::CommandFailed {
                code,
                message: detail,
            });
        }
        Ok(stdout)
    }

    pub async fn run_gh_json(&self, args: &[&str], label: &str) -> Result<Value, PortError> {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let stdout = self.run_gh(&owned).await?;
        serde_json::from_str(stdout.trim())
            .map_err(|err| PortError::ParseError(format!("invalid {label} JSON: {err}")))
    }

    pub async fn connection_status(&self) -> Value {
        if let Err(err) = self.resolve_binary() {
            let msg = match err {
                PortError::GhNotFound => "GitHub CLI(gh)가 설치되지 않았습니다.".to_string(),
                other => other.to_string(),
            };
            return disconnected(msg);
        }
        match self.run_gh_json(&["api", "user"], "gh api user").await {
            Ok(parsed) => {
                let Some(login) = str_field(&parsed, "login", None).map(ToString::to_string) else {
                    return disconnected(GITHUB_USER_UNKNOWN.to_string());
                };
                serde_json::json!({
                    "connected": true,
                    "login": login,
                    "source": "gh",
                    "account": {
                        "login": login,
                        "name": parsed.get("name").cloned().unwrap_or(Value::Null),
                        "avatarUrl": parsed.get("avatar_url").cloned().unwrap_or(Value::Null),
                        "htmlUrl": parsed.get("html_url").cloned().unwrap_or(Value::Null),
                    },
                    "message": Value::Null
                })
            }
            Err(PortError::GhUnauthenticated(..)) => {
                disconnected("GitHub CLI(gh) 로그인이 필요합니다 (`gh auth login`).".to_string())
            }
            Err(PortError::GhNotFound) => {
                disconnected("GitHub CLI(gh)가 설치되지 않았습니다.".to_string())
            }
            Err(other) => disconnected(other.to_string()),
        }
    }

    async fn run_gh_list(
        &self,
        args: &[&str],
        label: &str,
        map: fn(&Value) -> Option<Value>,
    ) -> Result<Vec<Value>, PortError> {
        let raw = self.run_gh_json(args, label).await?;
        let arr = raw
            .as_array()
            .ok_or_else(|| PortError::ParseError(format!("{label} output was not a JSON array")))?;
        Ok(arr.iter().filter_map(map).collect())
    }

    async fn fetch_author_associations(
        &self,
        repo: &RepoRef,
        endpoint: &str,
    ) -> std::collections::HashMap<i64, String> {
        if repo.validate().is_err() {
            return std::collections::HashMap::new();
        }
        if endpoint == "issues" {
            let query = "query($owner:String!,$name:String!){repository(owner:$owner,name:$name){issues(first:100,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{number authorAssociation}}}}";
            let q_arg = format!("query={query}");
            let o_arg = format!("owner={}", repo.owner);
            let n_arg = format!("name={}", repo.name);
            if let Ok(raw) = self
                .run_gh_json(
                    &["api", "graphql", "-f", &q_arg, "-f", &o_arg, "-f", &n_arg],
                    "gh api graphql",
                )
                .await
                && let Some(nodes) = raw
                    .pointer("/data/repository/issues/nodes")
                    .and_then(Value::as_array)
            {
                let mut out = std::collections::HashMap::new();
                for item in nodes {
                    if let (Some(num), Some(assoc)) = (
                        item.get("number").and_then(Value::as_i64),
                        normalize_author_association(item),
                    ) {
                        out.insert(num, assoc);
                    }
                }
                return out;
            }
        }
        let path = format!("repos/{}/{endpoint}?state=all&per_page=100", repo.slug());
        let Ok(raw) = self.run_gh_json(&["api", &path], "gh api").await else {
            return std::collections::HashMap::new();
        };
        let Some(arr) = raw.as_array() else {
            return std::collections::HashMap::new();
        };
        let mut out = std::collections::HashMap::new();
        for item in arr {
            if endpoint == "issues" && item.get("pull_request").is_some() {
                continue;
            }
            if let (Some(num), Some(assoc)) = (
                item.get("number").and_then(Value::as_i64),
                normalize_author_association(item),
            ) {
                out.insert(num, assoc);
            }
        }
        out
    }

    pub async fn sync_project_issues(&self, repo: &RepoRef) -> Result<Vec<Value>, PortError> {
        let slug = repo.slug();
        let f = "number,title,state,url,labels,author,body,comments,createdAt,updatedAt,closedAt,stateReason";
        let mut issues = self
            .run_gh_list(
                &[
                    "issue", "list", "--repo", &slug, "--state", "all", "--limit", "100", "--json",
                    f,
                ],
                "gh issue list",
                normalize_issue_json,
            )
            .await?;
        let assocs = self.fetch_author_associations(repo, "issues").await;
        for issue in &mut issues {
            if let Some(num) = issue.get("number").and_then(Value::as_i64)
                && let Some(assoc) = assocs.get(&num)
                && let Some(obj) = issue.as_object_mut()
            {
                obj.insert("authorAssociation".into(), Value::String(assoc.clone()));
            }
        }
        Ok(issues)
    }

    pub async fn view_issue_details(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<(Value, Vec<Value>), PortError> {
        let (num_s, slug) = (number.to_string(), repo.slug());
        let f = "number,title,state,url,labels,author,body,comments,createdAt,updatedAt,closedAt,stateReason";
        let raw = self
            .run_gh_json(
                &["issue", "view", &num_s, "--repo", &slug, "--json", f],
                "gh issue view",
            )
            .await?;
        let issue = normalize_issue_json(&raw)
            .ok_or_else(|| PortError::ParseError("gh issue view missing fields".into()))?;
        let comments =
            parse_issue_comments(raw.get("comments"), issue["url"].as_str().unwrap_or(""));
        Ok((issue, comments))
    }

    pub async fn sync_project_prs(&self, repo: &RepoRef) -> Result<Vec<Value>, PortError> {
        let slug = repo.slug();
        let f = "number,title,state,isDraft,url,headRefName,baseRefName,headRefOid,headRepository,headRepositoryOwner,statusCheckRollup,author,reviewRequests,reviewDecision,mergeable,createdAt,updatedAt,mergedAt,closedAt";
        let mut prs = self
            .run_gh_list(
                &[
                    "pr", "list", "--repo", &slug, "--state", "all", "--limit", "100", "--json", f,
                ],
                "gh pr list",
                normalize_pr_json,
            )
            .await?;
        let assocs = self.fetch_author_associations(repo, "pulls").await;
        for pr in &mut prs {
            if let Some(num) = pr.get("number").and_then(Value::as_i64)
                && let Some(assoc) = assocs.get(&num)
                && let Some(obj) = pr.as_object_mut()
            {
                obj.insert("authorAssociation".into(), Value::String(assoc.clone()));
            }
        }
        Ok(prs)
    }

    pub async fn pull_request_heads(
        &self,
        repo: &RepoRef,
        branch: Option<&str>,
    ) -> Result<Vec<PullRequestHead>, PortError> {
        repo.validate()?;
        let (slug, limit) = (repo.slug(), PR_HEAD_LIST_LIMIT.to_string());
        let mut args = vec!["pr", "list", "--repo", &slug, "--limit", &limit];
        args.extend(["--json", PR_HEAD_JSON_FIELDS]);
        let head = branch
            .map(|name| validate_safe_cli_value(name, "branch"))
            .transpose()?;
        match &head {
            Some(name) => args.extend(["--state", "all", "--head", name]),
            None => args.extend(["--state", "open"]),
        }
        let raw = self.run_gh_json(&args, "gh pr list").await?;
        let listed = raw.as_array().ok_or_else(|| {
            PortError::ParseError("gh pr list output was not a JSON array".into())
        })?;
        if listed.len() >= PR_HEAD_LIST_LIMIT {
            return Err(PortError::ParseError(format!(
                "gh pr list returned {PR_HEAD_LIST_LIMIT} or more pull requests"
            )));
        }
        listed.iter().map(PullRequestHead::parse).collect()
    }

    pub async fn open_pr_from_branch(
        &self,
        repo: &RepoRef,
        branch: &str,
    ) -> Result<Option<u64>, PortError> {
        let branch = validate_safe_cli_value(branch, "branch")?;
        let slug = repo.slug();
        let args = [
            "pr", "list", "--repo", &slug, "--state", "open", "--head", &branch, "--limit", "1",
            "--json", "number",
        ];
        let raw = self.run_gh_json(&args, "gh pr list").await?;
        let unreadable = || PortError::ParseError("gh pr list output was not readable".into());
        match raw.as_array().ok_or_else(unreadable)?.first() {
            None => Ok(None),
            Some(row) => row["number"].as_u64().map(Some).ok_or_else(unreadable),
        }
    }

    pub async fn commit_is_branch_head(
        &self,
        repo: &RepoRef,
        sha: &str,
    ) -> Result<bool, PortError> {
        let unreadable = || PortError::ParseError("gh api output was not readable".into());
        if sha.is_empty() || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(unreadable());
        }
        let path = format!("repos/{}/commits/{sha}/branches-where-head", repo.slug());
        let raw = self.run_gh_json(&["api", &path], "gh api").await?;
        Ok(!raw.as_array().ok_or_else(unreadable)?.is_empty())
    }

    pub async fn api_rows(&self, path: &str, label: &str) -> Result<Vec<Value>, PortError> {
        const PAGE_SIZE: usize = 100;
        const MAX_PAGES: usize = 100;
        let joint = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!("{path}{joint}per_page={PAGE_SIZE}&page={page}");
            let raw = self.run_gh_json(&["api", &path], label).await?;
            let found = raw.as_array().ok_or_else(|| {
                PortError::ParseError(format!("gh returned an unreadable {label}"))
            })?;
            rows.extend(found.iter().cloned());
            if found.len() < PAGE_SIZE {
                return Ok(rows);
            }
        }
        Err(PortError::ParseError(format!("incomplete {label}")))
    }

    pub async fn view_pr_details(&self, repo: &RepoRef, number: u64) -> Result<Value, PortError> {
        let (num_s, slug) = (number.to_string(), repo.slug());
        let f = "number,title,state,isDraft,url,author,headRefName,baseRefName,headRefOid,headRepository,headRepositoryOwner,statusCheckRollup,reviewDecision,reviews,mergeable,mergeStateStatus,commits,body,additions,deletions,changedFiles,files,createdAt,updatedAt,mergedAt,closedAt";
        let raw = self
            .run_gh_json(
                &["pr", "view", &num_s, "--repo", &slug, "--json", f],
                "gh pr view",
            )
            .await?;
        let mut pr = normalize_pr_json(&raw)
            .ok_or_else(|| PortError::ParseError("gh pr view missing fields".into()))?;
        let nn = |v: &Value, k: &str, d: i64| v[k].as_i64().unwrap_or(d).max(0);
        let files: Vec<Value> = raw["files"].as_array().into_iter().flatten().filter_map(|f| {
            let status = str_field(f, "status", Some("changeType")).map(str::to_ascii_lowercase).unwrap_or_else(|| "modified".into());
            let mut obj = serde_json::json!({ "path": f["path"].as_str()?, "status": status, "additions": nn(f, "additions", 0), "deletions": nn(f, "deletions", 0) });
            if let Some(prev) = f["previousPath"].as_str() { obj["previousPath"] = Value::String(prev.into()); }
            Some(obj)
        }).collect();
        let commits: Vec<Value> = raw["commits"].as_array().into_iter().flatten().filter_map(|c| {
            Some(serde_json::json!({ "sha": str_field(c, "oid", Some("sha"))?, "message": c["messageHeadline"].as_str().or_else(|| c["message"].as_str()).unwrap_or("") }))
        }).collect();
        if let Some(obj) = pr.as_object_mut() {
            for (k, v) in [
                (
                    "body",
                    serde_json::json!(raw["body"].as_str().unwrap_or("")),
                ),
                ("additions", serde_json::json!(nn(&raw, "additions", 0))),
                ("deletions", serde_json::json!(nn(&raw, "deletions", 0))),
                (
                    "changedFiles",
                    serde_json::json!(nn(&raw, "changedFiles", files.len() as i64)),
                ),
                ("files", Value::Array(files)),
                ("commits", Value::Array(commits)),
                (
                    "reviews",
                    Value::Array(normalize_pr_reviews(raw.get("reviews"))),
                ),
            ] {
                obj.insert(k.into(), v);
            }
            if let Some(ms) = str_field(&raw, "mergeStateStatus", None).map(str::to_ascii_lowercase)
            {
                obj.insert("mergeState".into(), Value::String(ms));
            }
        }
        Ok(pr)
    }

    pub async fn view_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<Value, PortError> {
        let pull = format!("repos/{}/pulls/{number}", repo.slug());
        let head = self.run_gh_json(&["api", &pull], "gh pr rest").await?;
        let mut files: Vec<Value> = Vec::new();
        for page in 1..=PR_FILE_PAGE_LIMIT {
            let path = format!("{pull}/files?per_page=100&page={page}");
            let raw = self.run_gh_json(&["api", &path], "gh pr files").await?;
            let rows = raw
                .as_array()
                .ok_or_else(|| PortError::ParseError("gh pr files is not a list".into()))?;
            files.extend(rows.iter().filter_map(pr_diff_file));
            if rows.len() < 100 {
                break;
            }
        }
        let changed = head["changed_files"].as_u64().unwrap_or(files.len() as u64);
        Ok(serde_json::json!({
            "headSha": head["head"]["sha"].as_str(),
            "changedFiles": changed,
            "files": files
        }))
    }

    pub(crate) async fn view_pr_author_association(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Option<String>, PortError> {
        if number == 0 {
            return Err(PortError::ParseError("PR number must be positive".into()));
        }
        let path = format!("repos/{}/pulls/{number}", repo.slug());
        let raw = self.run_gh_json(&["api", &path], "gh pr rest").await?;
        Ok(normalize_author_association(&raw))
    }

    pub async fn view_pr_details_for_feedback(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Value, PortError> {
        let (num_s, slug) = (number.to_string(), repo.slug());
        let f = "number,title,state,isDraft,url,author,headRefName,baseRefName,headRefOid,headRepository,headRepositoryOwner,statusCheckRollup,reviewDecision,reviews,comments,mergeable,mergeStateStatus,createdAt,updatedAt,mergedAt,closedAt";
        let raw = self
            .run_gh_json(
                &["pr", "view", &num_s, "--repo", &slug, "--json", f],
                "gh pr view",
            )
            .await?;
        let mut pr = normalize_pr_json(&raw)
            .ok_or_else(|| PortError::ParseError("gh pr view missing fields".into()))?;
        let pr_url = pr["url"].as_str().unwrap_or("").to_string();
        let rest_assoc = self.view_pr_author_association(repo, number).await?;
        if let Some(obj) = pr.as_object_mut() {
            obj.insert(
                "reviews".into(),
                Value::Array(normalize_pr_reviews_with_mode(raw.get("reviews"), true)),
            );
            obj.insert(
                "comments".into(),
                Value::Array(parse_issue_comments_with_mode(
                    raw.get("comments"),
                    &pr_url,
                    true,
                )),
            );
            if let Some(ms) = str_field(&raw, "mergeStateStatus", None).map(str::to_ascii_lowercase)
            {
                obj.insert("mergeState".into(), Value::String(ms));
            }
            if let Some(assoc) = rest_assoc {
                obj.insert("authorAssociation".into(), Value::String(assoc));
            }
        }
        Ok(pr)
    }

    pub async fn view_trusted_pr_review_comments(
        &self,
        repo: &RepoRef,
        number: u64,
        limit: usize,
    ) -> Result<Vec<Value>, PortError> {
        if number == 0 {
            return Err(PortError::ParseError("PR number must be positive".into()));
        }
        let target = limit.max(1);
        let mut trusted: Vec<Value> = Vec::new();
        for page in 1..=5usize {
            let path = format!(
                "repos/{}/pulls/{number}/comments?sort=created&direction=desc&per_page=100&page={page}",
                repo.slug()
            );
            let raw = self
                .run_gh_json(&["api", &path], "gh pr review comments")
                .await?;
            let page_items = raw.as_array().cloned().unwrap_or_default();
            let page_len = page_items.len();
            let active = filter_and_sort_inline_review_comments(page_items);
            for comment in active {
                let assoc = normalize_author_association(&comment);
                if matches!(assoc.as_deref(), Some("owner" | "member" | "collaborator")) {
                    trusted.push(comment);
                }
            }
            if trusted.len() >= target || page_len < 100 {
                break;
            }
        }
        let mut sorted = filter_and_sort_inline_review_comments(trusted);
        sorted.truncate(target);
        Ok(sorted)
    }

    pub async fn check_spot_check_label(
        &self,
        repo: &RepoRef,
        label: &str,
    ) -> Result<(), PortError> {
        let path = format!("repos/{}/labels/{label}", repo.slug());
        let found = self.run_gh_json(&["api", &path], "follow-up label").await?;
        if found["name"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(label))
        {
            Ok(())
        } else {
            Err(PortError::ParseError("unexpected follow-up label".into()))
        }
    }

    pub async fn spot_check_issue_by_marker(
        &self,
        repo: &RepoRef,
        id: &str,
        since: &str,
    ) -> Result<Option<Value>, PortError> {
        let marker = format!("<!-- afdesk-spot-check:{id} -->");
        let since = chrono::DateTime::parse_from_rfc3339(since)
            .map_err(|_| PortError::ParseError("invalid filing timestamp".into()))?
            .with_timezone(&chrono::Utc)
            .date_naive()
            .pred_opt()
            .ok_or_else(|| PortError::ParseError("invalid filing date".into()))?;
        let slug = repo.slug();
        let mut result = None;
        for page in 1..=self.issue_page_limit {
            let endpoint = format!(
                "repos/{slug}/issues?state=all&since={since}T00:00:00Z&sort=created&direction=desc&per_page=100&page={page}"
            );
            let matches = self
                .run_gh_json(&["api", &endpoint], "issue listing")
                .await?;
            let candidates = matches
                .as_array()
                .ok_or_else(|| PortError::ParseError("invalid issue list".into()))?;
            for issue in candidates {
                let created = issue["created_at"]
                    .as_str()
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .ok_or_else(|| {
                        PortError::ParseError("invalid issue creation timestamp".into())
                    })?;
                if created.with_timezone(&Utc).date_naive() < since {
                    return Ok(result);
                }
                if issue.get("pull_request").is_some() || issue["body"].is_null() {
                    continue;
                }
                let body = issue["body"]
                    .as_str()
                    .ok_or_else(|| PortError::ParseError("invalid issue body".into()))?;
                if !body.lines().any(|line| line == marker) {
                    continue;
                }
                if result.is_some() {
                    return Err(PortError::Conflict(
                        "more than one issue has the filing marker".into(),
                    ));
                }
                let n = issue["number"]
                    .as_u64()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| PortError::ParseError("missing issue number".into()))?;
                let url = format!("https://github.com/{slug}/issues/{n}");
                if !issue["html_url"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&url))
                {
                    return Err(PortError::ParseError("unexpected issue URL".into()));
                }
                result = Some(serde_json::json!({"number":n, "url":url}));
            }
            if candidates.len() < 100 {
                return Ok(result);
            }
        }
        Err(PortError::Conflict("incomplete marker search".into()))
    }

    pub async fn create_issue(
        &self,
        repo: &RepoRef,
        title: &str,
        body: Option<&str>,
        labels: &[String],
    ) -> Result<Value, PortError> {
        let mut args = vec![
            "issue".into(),
            "create".into(),
            "--repo".into(),
            repo.slug(),
            "--title".into(),
            title.into(),
            "--body".into(),
            body.unwrap_or("").into(),
        ];
        for label in labels.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            args.extend(["--label".into(), label.into()]);
        }
        let stdout = self.run_gh(&args).await?;
        let url = stdout
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| l.starts_with("https://") || l.starts_with("http://"))
            .ok_or_else(|| {
                PortError::ParseError(format!(
                    "gh issue create did not return an issue URL: {}",
                    summarize_gh_error("", &stdout)
                ))
            })?
            .to_string();
        let number = url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|&n| n > 0)
            .ok_or_else(|| {
                PortError::ParseError(format!("failed to parse issue number from URL '{url}'"))
            })?;
        Ok(
            serde_json::json!({ "number": number, "title": title, "state": "open", "url": url, "labels": labels, "body": body, "comments": 0 }),
        )
    }

    pub async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: &str,
        match_head_commit: Option<&str>,
    ) -> Result<Option<String>, PortError> {
        let flag = match method {
            "merge" => "--merge",
            "rebase" => "--rebase",
            _ => "--squash",
        };
        let mut args = vec![
            "pr".into(),
            "merge".into(),
            number.to_string(),
            "--repo".into(),
            repo.slug(),
            flag.into(),
        ];
        if let Some(sha) = match_head_commit {
            args.extend([
                "--match-head-commit".into(),
                validate_safe_cli_value(sha, "sha")?,
            ]);
        }
        match self.run_gh(&args).await {
            Ok(stdout) => Ok(extract_merge_commit_sha(&stdout)),
            Err(PortError::CommandFailed { message, .. }) if is_gh_merge_conflict(&message) => {
                Err(PortError::Conflict(message))
            }
            Err(err) => Err(err),
        }
    }
}

const PR_FILE_PAGE_LIMIT: usize = 30;

fn pr_diff_file(row: &Value) -> Option<Value> {
    let path = row["filename"].as_str()?;
    let previous = row["previous_filename"].as_str();
    let status = row["status"].as_str().unwrap_or("modified");
    let old = previous.unwrap_or(path);
    let old_header = if status == "added" {
        "/dev/null".to_string()
    } else {
        format!("a/{old}")
    };
    let new_header = if status == "removed" {
        "/dev/null".to_string()
    } else {
        format!("b/{path}")
    };
    let mode = match status {
        "added" => "new file mode 100644\n",
        "removed" => "deleted file mode 100644\n",
        _ => "",
    };
    let patch = row["patch"].as_str().map(|hunks| {
        format!("diff --git a/{old} b/{path}\n{mode}--- {old_header}\n+++ {new_header}\n{hunks}\n")
    });
    let mut file = serde_json::json!({
        "path": path,
        "status": status,
        "additions": row["additions"].as_u64().unwrap_or(0),
        "deletions": row["deletions"].as_u64().unwrap_or(0),
        "patch": patch
    });
    if let Some(previous) = previous {
        file["previousPath"] = Value::String(previous.to_string());
    }
    Some(file)
}

pub fn resolve_gh_binary_with_env(
    explicit: Option<&Path>,
    test_gh_bin_env: Option<&str>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> Result<PathBuf, PortError> {
    if let Some(path) = explicit {
        return if is_executable_file(path) {
            Ok(path.to_path_buf())
        } else {
            Err(PortError::GhNotFound)
        };
    }

    if let Some(raw) = test_gh_bin_env {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            return if is_executable_file(&candidate) {
                Ok(candidate)
            } else {
                Err(PortError::GhNotFound)
            };
        }
    }

    if let Some(raw_path) = env_path {
        for dir in std::env::split_paths(raw_path) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join("gh");
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
    }

    for dir in system_dirs {
        let candidate = dir.join("gh");
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
    }

    Err(PortError::GhNotFound)
}

fn summarize_gh_error(stderr: &str, stdout: &str) -> String {
    let raw = if !stderr.trim().is_empty() {
        stderr.trim()
    } else if !stdout.trim().is_empty() {
        stdout.trim()
    } else {
        "gh command failed"
    };
    let redacted = redact_text_secrets_untruncated_json(raw);
    redacted
        .lines()
        .next()
        .unwrap_or("gh command failed")
        .trim()
        .to_string()
}

fn is_active_inline_review_comment(comment: &Value) -> bool {
    if comment.get("outdated").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if comment.get("resolved").and_then(Value::as_bool) == Some(true)
        || comment.get("isResolved").and_then(Value::as_bool) == Some(true)
    {
        return false;
    }
    let is_file_comment = comment
        .get("subject_type")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("file"));
    !(!is_file_comment && comment.get("position").is_some_and(Value::is_null))
}

fn inline_comment_sort_key(idx: usize, comment: &Value) -> (Option<i64>, Option<i64>, usize) {
    let ts = comment
        .get("created_at")
        .or_else(|| comment.get("createdAt"))
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_millis());
    let id = comment.get("id").and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    (ts, id, idx)
}

pub fn filter_and_sort_inline_review_comments(raw: Vec<Value>) -> Vec<Value> {
    let mut active: Vec<(usize, Value)> = raw
        .into_iter()
        .enumerate()
        .filter(|(_, c)| is_active_inline_review_comment(c))
        .collect();
    active.sort_by(|(ia, a), (ib, b)| {
        let (ta, ida, _) = inline_comment_sort_key(*ia, a);
        let (tb, idb, _) = inline_comment_sort_key(*ib, b);
        tb.cmp(&ta)
            .then_with(|| idb.cmp(&ida))
            .then_with(|| ib.cmp(ia))
    });
    active.into_iter().map(|(_, c)| c).collect()
}

fn is_gh_unauthenticated(code: Option<i32>, stderr: &str, stdout: &str) -> bool {
    if code == Some(4) {
        return true;
    }
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    [
        "not logged into",
        "gh auth login",
        "authentication required",
        "bad credentials",
        "http 401",
        "401 unauthorized",
        "no oauth token",
        "token is invalid",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

fn is_gh_not_found(code: Option<i32>, stderr: &str, stdout: &str) -> bool {
    if code != Some(1) {
        return false;
    }
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    [
        "could not resolve to an issue",
        "could not resolve to a pullrequest",
        "could not resolve to a repository",
        "no pull requests found",
        "http 404",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

pub fn validate_safe_cli_value(value: &str, field: &str) -> Result<String, PortError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err(PortError::InvalidInput(format!(
            "invalid {field}: '{value}'"
        )));
    }
    Ok(trimmed.to_string())
}
