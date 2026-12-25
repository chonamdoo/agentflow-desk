use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_desk_db::write::{
    normalize_github_checks_summary, normalize_github_issue_state_reason,
    normalize_github_mergeable, normalize_github_pr_state, normalize_github_review_decision,
};
use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, Timestamp, WorkflowRun};
use af_redact::redact_text_secrets_untruncated_json;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::Value;
use tokio::process::Command;

use crate::factory::deployment_port::DeploymentPort;
use crate::factory::ports::{
    GithubPort, IssueSnapshot, IssueState, PortError, PortFuture, PrMergeable, PrSnapshot, PrState,
    RepoRef,
};
use crate::factory::revert_port::RevertPort;
use crate::publish_credential::strip_publish_credential_env;

mod deployments;
mod revert;

pub const AFDESK_TEST_GH_BIN_ENV: &str = "AFDESK_TEST_GH_BIN";

const DEFAULT_GH_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_ISSUE_PAGE_LIMIT: usize = 100;
const MAX_ISSUE_PAGES: usize = 100;
const ISSUE_JSON_FIELDS: &str = "number,title,body,author,labels,state,createdAt,updatedAt,url";
const PR_JSON_FIELDS: &str =
    "number,url,state,headRefOid,baseRefName,baseRefOid,mergeCommit,mergeable,statusCheckRollup";
const RUN_JSON_FIELDS: &str = "databaseId,attempt,status,conclusion,headSha";
const PR_HEAD_JSON_FIELDS: &str = "number,state,headRefName,headRefOid";
const PR_HEAD_LIST_LIMIT: usize = 1000;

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
pub(crate) struct PullRequestHead {
    pub(crate) number: u64,
    pub(crate) is_open: bool,
    pub(crate) branch: String,
    pub(crate) commit: String,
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
    Some(serde_json::json!({
        "number": number, "title": title, "state": state, "url": url, "labels": labels,
        "author": author_login(item), "body": item["body"].as_str(), "comments": comments,
        "createdAt": item["createdAt"].as_str(), "updatedAt": item["updatedAt"].as_str(),
        "closedAt": item["closedAt"].as_str(),
        "stateReason": normalize_github_issue_state_reason(item["stateReason"].as_str()),
    }))
}

fn normalize_author_association(raw: &Value) -> Option<String> {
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
    Some(pr)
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

fn parse_issue_comments(raw: Option<&Value>, fallback_url: &str) -> Vec<Value> {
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

    #[cfg(test)]
    pub(crate) fn with_env(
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

    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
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

    async fn run_gh_json(&self, args: &[&str], label: &str) -> Result<Value, PortError> {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let stdout = self.run_gh(&owned).await?;
        serde_json::from_str(stdout.trim())
            .map_err(|err| PortError::ParseError(format!("invalid {label} JSON: {err}")))
    }

    pub async fn connection_status(&self) -> Value {
        let disconnected = |msg: String| {
            serde_json::json!({
                "connected": false, "login": Value::Null, "source": "gh", "account": Value::Null, "message": msg
            })
        };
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
                    return disconnected("GitHub 사용자 정보를 확인할 수 없습니다.".to_string());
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

    pub async fn sync_project_issues(&self, repo: &RepoRef) -> Result<Vec<Value>, PortError> {
        let slug = repo.slug();
        let f = "number,title,state,url,labels,author,body,comments,createdAt,updatedAt,closedAt,stateReason";
        self.run_gh_list(
            &[
                "issue", "list", "--repo", &slug, "--state", "all", "--limit", "100", "--json", f,
            ],
            "gh issue list",
            normalize_issue_json,
        )
        .await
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
        let f = "number,title,state,isDraft,url,headRefName,baseRefName,headRefOid,headRepository,headRepositoryOwner,statusCheckRollup,author,reviewDecision,mergeable,createdAt,updatedAt,mergedAt,closedAt";
        self.run_gh_list(
            &[
                "pr", "list", "--repo", &slug, "--state", "all", "--limit", "100", "--json", f,
            ],
            "gh pr list",
            normalize_pr_json,
        )
        .await
    }

    pub(crate) async fn pull_request_heads(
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

    pub(crate) async fn view_pr_details_for_feedback(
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

    pub(crate) async fn view_trusted_pr_review_comments(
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

    pub(super) async fn check_spot_check_label(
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

    pub(super) async fn spot_check_issue_by_marker(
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
    if !is_file_comment && comment.get("position").is_some_and(Value::is_null) {
        return false;
    }
    true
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

pub(crate) fn filter_and_sort_inline_review_comments(raw: Vec<Value>) -> Vec<Value> {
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhWorkflowRun {
    database_id: u64,
    attempt: u32,
    status: String,
    conclusion: Option<String>,
    head_sha: String,
}

fn parse_commit_runs(stdout: &str, sha: &str) -> Result<Vec<WorkflowRun>, PortError> {
    let runs: Vec<GhWorkflowRun> = serde_json::from_str(stdout.trim())
        .map_err(|err| PortError::ParseError(format!("invalid gh run list JSON: {err}")))?;
    runs.into_iter()
        .map(|run| {
            if !run.head_sha.eq_ignore_ascii_case(sha) {
                return Err(PortError::ParseError(format!(
                    "gh run list returned run {} for another commit",
                    run.database_id
                )));
            }
            Ok(WorkflowRun {
                id: run.database_id,
                attempt: run.attempt,
                status: run.status,
                conclusion: run.conclusion.filter(|value| !value.is_empty()),
            })
        })
        .collect()
}

fn parse_checks_array(items: &[Value]) -> CiSnapshot {
    let mut checks = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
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
    let merge_sha = obj
        .get("mergeCommit")
        .and_then(|commit| commit.get("oid"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|sha| super::af_port::is_valid_commit_sha(sha))
        .map(str::to_string);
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
        .map(|arr| parse_checks_array(arr))
        .unwrap_or_default();

    Ok(PrSnapshot {
        base: val
            .get("baseRefName")
            .and_then(Value::as_str)
            .zip(val.get("baseRefOid").and_then(Value::as_str))
            .map(|(name, oid)| (name.to_string(), oid.to_string())),
        number,
        url,
        state,
        head_sha,
        merge_sha,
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

    fn commit_runs<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
        limit: usize,
    ) -> PortFuture<'a, Result<Vec<WorkflowRun>, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let clean_sha = validate_safe_cli_value(sha, "sha")?;
            let args = [
                "run",
                "list",
                "--repo",
                &repo.slug(),
                "--commit",
                &clean_sha,
                "--limit",
                &limit.to_string(),
                "--json",
                RUN_JSON_FIELDS,
            ]
            .map(str::to_string);
            parse_commit_runs(&self.run_gh(&args).await?, &clean_sha)
        })
    }

    fn deployments(&self) -> &dyn DeploymentPort {
        self
    }

    fn reverts(&self) -> &dyn RevertPort {
        self
    }
}

#[cfg(test)]
mod review_comment_tests {
    use serde_json::json;

    use super::{
        filter_and_sort_inline_review_comments, normalize_author_association, parse_issue_comments,
    };

    #[test]
    fn inline_review_comments_filter_outdated_resolved_and_sort_newest_first() {
        let raw = vec![
            json!({
                "id": 1,
                "body": "oldest active",
                "created_at": "2026-12-20T01:00:00Z",
                "position": 4
            }),
            json!({
                "id": 2,
                "body": "outdated flag",
                "created_at": "2026-12-22T05:00:00Z",
                "outdated": true,
                "position": 4
            }),
            json!({
                "id": 3,
                "body": "resolved flag",
                "created_at": "2026-12-22T04:00:00Z",
                "resolved": true,
                "position": 4
            }),
            json!({
                "id": 4,
                "body": "null position diff comment",
                "created_at": "2026-12-22T03:00:00Z",
                "position": null
            }),
            json!({
                "id": 5,
                "body": "active file comment",
                "created_at": "2026-12-21T02:00:00Z",
                "position": null,
                "subject_type": "file"
            }),
            json!({
                "id": 6,
                "body": "newest active",
                "created_at": "2026-12-22T01:00:00Z",
                "position": 8
            }),
        ];
        let out = filter_and_sort_inline_review_comments(raw);
        let ids: Vec<i64> = out.iter().filter_map(|c| c["id"].as_i64()).collect();
        assert_eq!(ids, vec![6, 5, 1]);
    }

    #[test]
    fn author_association_normalizes_known_and_drops_unknown() {
        assert_eq!(
            normalize_author_association(&json!({ "authorAssociation": "OWNER" })).as_deref(),
            Some("owner")
        );
        assert_eq!(
            normalize_author_association(&json!({ "author_association": "COLLABORATOR" }))
                .as_deref(),
            Some("collaborator")
        );
        assert!(normalize_author_association(&json!({ "authorAssociation": "UNKNOWN" })).is_none());
        assert!(normalize_author_association(&json!({})).is_none());

        let comments = parse_issue_comments(
            Some(&json!([
                { "id": 10, "body": "hi", "createdAt": "2026-12-22T01:00:00Z", "authorAssociation": "MEMBER" },
                { "id": 11, "body": "yo", "createdAt": "2026-12-22T02:00:00Z", "authorAssociation": "MYSTERY" },
                { "id": "IC_node", "body": "node id", "createdAt": "2026-12-22T03:00:00Z", "url": "https://github.com/acme/demo/issues/1#issuecomment-77" }
            ])),
            "https://github.com/acme/demo/issues/1",
        );
        let ids: Vec<&serde_json::Value> = comments.iter().map(|c| &c["id"]).collect();
        assert_eq!(ids, [&json!(10), &json!(11), &json!(77)]);
        assert_eq!(comments[0]["authorAssociation"], "member");
        assert!(comments[1].get("authorAssociation").is_none());
    }
}
