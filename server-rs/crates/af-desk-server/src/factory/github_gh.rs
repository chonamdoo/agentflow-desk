use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, Timestamp};
use af_redact::redact_text_secrets_untruncated_json;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use tokio::process::Command;

use crate::factory::ports::{
    GithubPort, IssueSnapshot, IssueState, PortError, PortFuture, PrMergeable, PrSnapshot, PrState,
    RepoRef,
};
use crate::publish_credential::strip_publish_credential_env;

pub const AFDESK_TEST_GH_BIN_ENV: &str = "AFDESK_TEST_GH_BIN";

const DEFAULT_GH_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_ISSUE_PAGE_LIMIT: usize = 100;
const MAX_ISSUE_PAGES: usize = 100;
const ISSUE_JSON_FIELDS: &str = "number,title,body,author,labels,state,createdAt,updatedAt,url";
const PR_JSON_FIELDS: &str = "number,url,state,headRefOid,mergeable,statusCheckRollup";
const RUN_JSON_FIELDS: &str = "name,status,conclusion,headSha";

#[derive(Debug, Clone)]
pub struct GhCli {
    bin_override: Option<PathBuf>,
    test_bin_env_override: Option<Option<String>>,
    path_env_override: Option<Option<String>>,
    system_dirs: Vec<PathBuf>,
    timeout: Duration,
    issue_page_limit: usize,
}

impl Default for GhCli {
    fn default() -> Self {
        Self::new()
    }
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

    async fn run_gh(&self, args: &[String]) -> Result<String, PortError> {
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
                PortError::Io(format!("failed to spawn {}: {err}", bin.display()))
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
                return Err(PortError::GhUnauthenticated(detail));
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

    pub async fn connection_status(&self) -> Value {
        if let Err(err) = self.resolve_binary() {
            let msg = match err {
                PortError::GhNotFound => "GitHub CLI(gh)가 설치되지 않았습니다.".to_string(),
                other => other.to_string(),
            };
            return serde_json::json!({
                "connected": false,
                "login": Value::Null,
                "source": "gh",
                "account": Value::Null,
                "message": msg
            });
        }
        let args = vec!["api".to_string(), "user".to_string()];
        match self.run_gh(&args).await {
            Ok(stdout) => {
                let parsed: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
                let login = parsed
                    .get("login")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if let Some(login) = login {
                    let account = serde_json::json!({
                        "login": login,
                        "name": parsed.get("name").cloned().unwrap_or(Value::Null),
                        "avatarUrl": parsed.get("avatar_url").cloned().unwrap_or(Value::Null),
                        "htmlUrl": parsed.get("html_url").cloned().unwrap_or(Value::Null),
                    });
                    serde_json::json!({
                        "connected": true,
                        "login": login,
                        "source": "gh",
                        "account": account,
                        "message": Value::Null
                    })
                } else {
                    serde_json::json!({
                        "connected": false,
                        "login": Value::Null,
                        "source": "gh",
                        "account": Value::Null,
                        "message": "GitHub 사용자 정보를 확인할 수 없습니다."
                    })
                }
            }
            Err(PortError::GhUnauthenticated(_)) => serde_json::json!({
                "connected": false,
                "login": Value::Null,
                "source": "gh",
                "account": Value::Null,
                "message": "GitHub CLI(gh) 로그인이 필요합니다 (`gh auth login`)."
            }),
            Err(PortError::GhNotFound) => serde_json::json!({
                "connected": false,
                "login": Value::Null,
                "source": "gh",
                "account": Value::Null,
                "message": "GitHub CLI(gh)가 설치되지 않았습니다."
            }),
            Err(other) => serde_json::json!({
                "connected": false,
                "login": Value::Null,
                "source": "gh",
                "account": Value::Null,
                "message": other.to_string()
            }),
        }
    }

    pub async fn sync_project_issues(&self, repo: &RepoRef) -> Result<Vec<Value>, PortError> {
        let args = vec![
            "issue".to_string(),
            "list".to_string(),
            "--repo".to_string(),
            repo.slug(),
            "--state".to_string(),
            "all".to_string(),
            "--limit".to_string(),
            "100".to_string(),
            "--json".to_string(),
            "number,title,state,url,labels,author,body,comments,createdAt,updatedAt,closedAt,stateReason".to_string(),
        ];
        let stdout = self.run_gh(&args).await?;
        let raw: Value = serde_json::from_str(stdout.trim())
            .map_err(|err| PortError::ParseError(format!("invalid gh issue list JSON: {err}")))?;
        let arr = raw.as_array().ok_or_else(|| {
            PortError::ParseError("gh issue list output was not a JSON array".to_string())
        })?;
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(number) = item
                .get("number")
                .and_then(Value::as_i64)
                .filter(|&n| n > 0)
            else {
                continue;
            };
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let url = item
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if title.is_empty() || url.is_empty() {
                continue;
            }
            let state = item
                .get("state")
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_else(|| "open".to_string());
            let labels: Vec<String> = item
                .get("labels")
                .and_then(Value::as_array)
                .map(|vals| {
                    vals.iter()
                        .filter_map(|l| {
                            l.as_str()
                                .or_else(|| l.get("name").and_then(Value::as_str))
                                .map(ToString::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let author = item
                .get("author")
                .and_then(|a| {
                    a.as_str()
                        .or_else(|| a.get("login").and_then(Value::as_str))
                })
                .map(ToString::to_string);
            let comments = item
                .get("comments")
                .and_then(|c| c.as_i64().or_else(|| c.as_array().map(|a| a.len() as i64)))
                .unwrap_or(0);
            out.push(serde_json::json!({
                "number": number,
                "title": title,
                "state": state,
                "url": url,
                "labels": labels,
                "author": author,
                "body": item.get("body").and_then(Value::as_str),
                "comments": comments,
                "createdAt": item.get("createdAt").and_then(Value::as_str),
                "updatedAt": item.get("updatedAt").and_then(Value::as_str),
                "closedAt": item.get("closedAt").and_then(Value::as_str),
                "stateReason": item.get("stateReason").and_then(Value::as_str),
            }));
        }
        Ok(out)
    }

    pub async fn sync_project_prs(&self, repo: &RepoRef) -> Result<Vec<Value>, PortError> {
        let args = vec![
            "pr".to_string(),
            "list".to_string(),
            "--repo".to_string(),
            repo.slug(),
            "--state".to_string(),
            "all".to_string(),
            "--limit".to_string(),
            "100".to_string(),
            "--json".to_string(),
            "number,title,state,url,headRefName,baseRefName,statusCheckRollup,author,reviewDecision,mergeable,updatedAt".to_string(),
        ];
        let stdout = self.run_gh(&args).await?;
        let raw: Value = serde_json::from_str(stdout.trim())
            .map_err(|err| PortError::ParseError(format!("invalid gh pr list JSON: {err}")))?;
        let arr = raw.as_array().ok_or_else(|| {
            PortError::ParseError("gh pr list output was not a JSON array".to_string())
        })?;
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(number) = item
                .get("number")
                .and_then(Value::as_i64)
                .filter(|&n| n > 0)
            else {
                continue;
            };
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let url = item
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if title.is_empty() || url.is_empty() {
                continue;
            }
            let state = item
                .get("state")
                .and_then(Value::as_str)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_else(|| "open".to_string());
            let author = item
                .get("author")
                .and_then(|a| {
                    a.as_str()
                        .or_else(|| a.get("login").and_then(Value::as_str))
                })
                .map(ToString::to_string);
            out.push(serde_json::json!({
                "number": number,
                "title": title,
                "state": state,
                "url": url,
                "headBranch": item.get("headRefName").and_then(Value::as_str).unwrap_or(""),
                "baseBranch": item.get("baseRefName").and_then(Value::as_str).unwrap_or(""),
                "checks": item.get("statusCheckRollup").cloned(),
                "author": author,
                "reviewDecision": item.get("reviewDecision").and_then(Value::as_str).unwrap_or(""),
                "mergeable": item.get("mergeable").and_then(Value::as_str).unwrap_or(""),
                "updatedAt": item.get("updatedAt").and_then(Value::as_str),
            }));
        }
        Ok(out)
    }

    pub async fn create_issue(
        &self,
        repo: &RepoRef,
        title: &str,
        body: Option<&str>,
        labels: &[String],
    ) -> Result<Value, PortError> {
        let mut args = vec![
            "issue".to_string(),
            "create".to_string(),
            "--repo".to_string(),
            repo.slug(),
            "--title".to_string(),
            title.to_string(),
            "--body".to_string(),
            body.unwrap_or("").to_string(),
        ];
        for label in labels {
            let trimmed = label.trim();
            if !trimmed.is_empty() {
                args.push("--label".to_string());
                args.push(trimmed.to_string());
            }
        }
        let stdout = self.run_gh(&args).await?;
        let url = stdout
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| line.starts_with("https://") || line.starts_with("http://"))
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
            .and_then(|seg| seg.parse::<i64>().ok())
            .filter(|&n| n > 0)
            .ok_or_else(|| {
                PortError::ParseError(format!("failed to parse issue number from URL '{url}'"))
            })?;
        Ok(serde_json::json!({
            "number": number,
            "title": title,
            "state": "open",
            "url": url,
            "labels": labels,
            "body": body,
            "comments": 0,
        }))
    }

    pub async fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: &str,
    ) -> Result<String, PortError> {
        let flag = match method {
            "merge" => "--merge",
            "rebase" => "--rebase",
            _ => "--squash",
        };
        let args = vec![
            "pr".to_string(),
            "merge".to_string(),
            number.to_string(),
            "--repo".to_string(),
            repo.slug(),
            flag.to_string(),
        ];
        self.run_gh(&args).await
    }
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

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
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

fn format_gh_search_timestamp(ts: Timestamp) -> Result<String, PortError> {
    let dt = DateTime::<Utc>::from_timestamp(ts, 0)
        .ok_or_else(|| PortError::InvalidInput(format!("invalid issue since timestamp: {ts}")))?;
    Ok(dt.to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn validate_safe_cli_value(value: &str, field: &str) -> Result<String, PortError> {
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

fn parse_timestamp_value(val: &Value, field: &str) -> Result<Timestamp, PortError> {
    if let Some(ts) = val.as_i64() {
        return Ok(ts);
    }
    if let Some(raw) = val.as_str() {
        let dt = DateTime::parse_from_rfc3339(raw.trim()).map_err(|err| {
            PortError::ParseError(format!("invalid RFC3339 timestamp for {field}: {err}"))
        })?;
        return Ok(dt.timestamp());
    }
    Err(PortError::ParseError(format!(
        "missing or invalid timestamp field '{field}'"
    )))
}

fn parse_issue_snapshot(val: &Value) -> Result<IssueSnapshot, PortError> {
    let obj = val
        .as_object()
        .ok_or_else(|| PortError::ParseError("issue JSON must be an object".to_string()))?;
    let number = obj
        .get("number")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or_else(|| PortError::ParseError("issue missing positive number".to_string()))?;
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PortError::ParseError("issue missing title".to_string()))?
        .to_string();
    let body = obj
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let author = obj
        .get("author")
        .and_then(|a| {
            a.get("login")
                .and_then(Value::as_str)
                .or_else(|| a.as_str())
        })
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let labels = obj
        .get("labels")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.get("name")
                        .and_then(Value::as_str)
                        .or_else(|| item.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let raw_state = obj
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("OPEN")
        .trim()
        .to_ascii_uppercase();
    let state = match raw_state.as_str() {
        "OPEN" => IssueState::Open,
        "CLOSED" => IssueState::Closed,
        other => {
            return Err(PortError::ParseError(format!(
                "unknown issue state '{other}'"
            )));
        }
    };
    let created_val = obj
        .get("createdAt")
        .or_else(|| obj.get("created_at"))
        .ok_or_else(|| PortError::ParseError("issue missing createdAt".to_string()))?;
    let created_at = parse_timestamp_value(created_val, "createdAt")?;
    let updated_at = match obj.get("updatedAt").or_else(|| obj.get("updated_at")) {
        Some(v) if !v.is_null() => parse_timestamp_value(v, "updatedAt")?,
        _ => created_at,
    };
    let url = obj
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();

    Ok(IssueSnapshot {
        number,
        title,
        body,
        author,
        labels,
        state,
        created_at,
        updated_at,
        url,
    })
}

fn parse_check_conclusion(obj: &serde_json::Map<String, Value>) -> CiCheckConclusion {
    if let Some(state) = obj
        .get("state")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        && !state.is_empty()
    {
        return match state.as_str() {
            "SUCCESS" => CiCheckConclusion::Success,
            "PENDING" | "EXPECTED" => CiCheckConclusion::Pending,
            "FAILURE" | "ERROR" => CiCheckConclusion::Failure,
            _ => CiCheckConclusion::Pending,
        };
    }

    let status = obj
        .get("status")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .unwrap_or_default();
    let conclusion = obj
        .get("conclusion")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .unwrap_or_default();

    if conclusion.is_empty() {
        return match status.as_str() {
            "COMPLETED" => CiCheckConclusion::Neutral,
            _ => CiCheckConclusion::Pending,
        };
    }

    match conclusion.as_str() {
        "SUCCESS" => CiCheckConclusion::Success,
        "NEUTRAL" => CiCheckConclusion::Neutral,
        "SKIPPED" => CiCheckConclusion::Skipped,
        "CANCELLED" | "CANCELED" => CiCheckConclusion::Cancelled,
        "TIMED_OUT" => CiCheckConclusion::TimedOut,
        "FAILURE" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "STALE" => CiCheckConclusion::Failure,
        _ => CiCheckConclusion::Pending,
    }
}

fn parse_checks_array(items: &[Value], sha_filter: Option<&str>) -> CiSnapshot {
    let mut checks = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if let Some(expected_sha) = sha_filter
            && let Some(item_sha) = obj
                .get("headSha")
                .or_else(|| obj.get("head_sha"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && !item_sha.eq_ignore_ascii_case(expected_sha)
        {
            continue;
        }
        let name = obj
            .get("name")
            .or_else(|| obj.get("context"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("check")
            .to_string();
        let conclusion = parse_check_conclusion(obj);
        checks.push(CiCheckRun { name, conclusion });
    }
    CiSnapshot { checks }
}

fn parse_pr_snapshot(val: &Value, expected_number: u64) -> Result<PrSnapshot, PortError> {
    let obj = val
        .as_object()
        .ok_or_else(|| PortError::ParseError("PR JSON must be an object".to_string()))?;
    let number = obj
        .get("number")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .unwrap_or(expected_number);
    let url = obj
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PortError::ParseError("PR missing url".to_string()))?
        .to_string();
    let raw_state = obj
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| PortError::ParseError("PR missing state".to_string()))?
        .trim()
        .to_ascii_uppercase();
    let state = match raw_state.as_str() {
        "OPEN" => PrState::Open,
        "CLOSED" => PrState::Closed,
        "MERGED" => PrState::Merged,
        other => {
            return Err(PortError::ParseError(format!("unknown PR state '{other}'")));
        }
    };
    let head_sha = obj
        .get("headRefOid")
        .or_else(|| obj.get("head_sha"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PortError::ParseError("PR missing headRefOid".to_string()))?
        .to_string();
    let mergeable = match obj
        .get("mergeable")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .as_deref()
    {
        Some("MERGEABLE") => PrMergeable::Mergeable,
        Some("CONFLICTING") => PrMergeable::Conflicting,
        _ => PrMergeable::Unknown,
    };
    let checks = obj
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .map(|arr| parse_checks_array(arr, None))
        .unwrap_or_default();

    Ok(PrSnapshot {
        number,
        url,
        state,
        head_sha,
        mergeable,
        checks,
    })
}

impl GithubPort for GhCli {
    fn viewer_login(&self) -> PortFuture<'_, Result<String, PortError>> {
        Box::pin(async move {
            let args = vec!["api".to_string(), "user".to_string()];
            let stdout = self.run_gh(&args).await?;
            let val: Value = serde_json::from_str(stdout.trim())
                .map_err(|err| PortError::ParseError(format!("invalid gh api user JSON: {err}")))?;
            val.get("login")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .ok_or_else(|| PortError::ParseError("gh api user missing login".to_string()))
        })
    }

    fn list_issues<'a>(
        &'a self,
        repo: &'a RepoRef,
        since: Timestamp,
    ) -> PortFuture<'a, Result<Vec<IssueSnapshot>, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let page_limit = self.issue_page_limit.max(1);
            let mut cursor = since;
            let mut by_number: BTreeMap<u64, IssueSnapshot> = BTreeMap::new();

            for page in 0..MAX_ISSUE_PAGES {
                let cursor_rfc3339 = format_gh_search_timestamp(cursor)?;
                let search_query = format!("updated:>={cursor_rfc3339} sort:updated-asc");
                let args = vec![
                    "issue".to_string(),
                    "list".to_string(),
                    "--repo".to_string(),
                    repo.slug(),
                    "--state".to_string(),
                    "all".to_string(),
                    "--search".to_string(),
                    search_query,
                    "--limit".to_string(),
                    page_limit.to_string(),
                    "--json".to_string(),
                    ISSUE_JSON_FIELDS.to_string(),
                ];
                let stdout = self.run_gh(&args).await?;
                let items: Vec<Value> = serde_json::from_str(stdout.trim()).map_err(|err| {
                    PortError::ParseError(format!("invalid gh issue list JSON: {err}"))
                })?;

                let mut max_updated: Option<Timestamp> = None;
                for item in &items {
                    let parsed = parse_issue_snapshot(item)?;
                    max_updated = Some(
                        max_updated.map_or(parsed.updated_at, |cur| cur.max(parsed.updated_at)),
                    );
                    by_number.insert(parsed.number, parsed);
                }

                if items.len() < page_limit {
                    let out: Vec<IssueSnapshot> = by_number
                        .into_values()
                        .filter(|issue| issue.updated_at >= since || issue.created_at >= since)
                        .collect();
                    return Ok(out);
                }

                if page + 1 >= MAX_ISSUE_PAGES {
                    return Err(PortError::ParseError(
                        "gh issue list pagination exceeded maximum page budget".to_string(),
                    ));
                }

                let Some(next_cursor) = max_updated else {
                    return Err(PortError::ParseError(
                        "gh issue list returned full page without timestamps".to_string(),
                    ));
                };
                if next_cursor <= cursor {
                    return Err(PortError::ParseError(format!(
                        "gh issue list pagination stalled at updatedAt {cursor_rfc3339}"
                    )));
                }
                cursor = next_cursor;
            }

            Err(PortError::ParseError(
                "gh issue list pagination did not terminate".to_string(),
            ))
        })
    }

    fn issue<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<IssueSnapshot, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            if number == 0 {
                return Err(PortError::InvalidInput(
                    "issue number must be positive".to_string(),
                ));
            }
            let args = vec![
                "issue".to_string(),
                "view".to_string(),
                number.to_string(),
                "--repo".to_string(),
                repo.slug(),
                "--json".to_string(),
                ISSUE_JSON_FIELDS.to_string(),
            ];
            let stdout = self.run_gh(&args).await?;
            let val: Value = serde_json::from_str(stdout.trim()).map_err(|err| {
                PortError::ParseError(format!("invalid gh issue view JSON: {err}"))
            })?;
            parse_issue_snapshot(&val)
        })
    }

    fn pr_status<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<PrSnapshot, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            if number == 0 {
                return Err(PortError::InvalidInput(
                    "PR number must be positive".to_string(),
                ));
            }
            let args = vec![
                "pr".to_string(),
                "view".to_string(),
                number.to_string(),
                "--repo".to_string(),
                repo.slug(),
                "--json".to_string(),
                PR_JSON_FIELDS.to_string(),
            ];
            let stdout = self.run_gh(&args).await?;
            let val: Value = serde_json::from_str(stdout.trim())
                .map_err(|err| PortError::ParseError(format!("invalid gh pr view JSON: {err}")))?;
            parse_pr_snapshot(&val, number)
        })
    }

    fn branch_ci<'a>(
        &'a self,
        repo: &'a RepoRef,
        branch: &'a str,
        sha: &'a str,
    ) -> PortFuture<'a, Result<CiSnapshot, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let clean_branch = validate_safe_cli_value(branch, "branch")?;
            let clean_sha = validate_safe_cli_value(sha, "sha")?;
            let args = vec![
                "run".to_string(),
                "list".to_string(),
                "--repo".to_string(),
                repo.slug(),
                "--branch".to_string(),
                clean_branch,
                "--commit".to_string(),
                clean_sha.clone(),
                "--json".to_string(),
                RUN_JSON_FIELDS.to_string(),
            ];
            let stdout = self.run_gh(&args).await?;
            let val: Value = serde_json::from_str(stdout.trim())
                .map_err(|err| PortError::ParseError(format!("invalid gh run list JSON: {err}")))?;
            if let Some(arr) = val.as_array() {
                return Ok(parse_checks_array(arr, Some(&clean_sha)));
            }
            if let Some(arr) = val.get("check_runs").and_then(Value::as_array) {
                return Ok(parse_checks_array(arr, Some(&clean_sha)));
            }
            Err(PortError::ParseError(
                "gh run list JSON must be an array or object with check_runs".to_string(),
            ))
        })
    }
}
