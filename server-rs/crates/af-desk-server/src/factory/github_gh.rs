use std::collections::BTreeMap;

use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, Timestamp, WorkflowRun};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::factory::deployment_port::DeploymentPort;
use crate::factory::ports::{
    GithubPort, IssueSnapshot, IssueState, PortError, PortFuture, PrMergeable, PrSnapshot, PrState,
    RepoRef,
};
use crate::factory::revert_port::RevertPort;
pub use crate::github_gh::validate_safe_cli_value;
#[cfg(test)]
use crate::github_gh::{
    filter_and_sort_inline_review_comments, normalize_author_association, parse_issue_comments,
};

pub use crate::github_gh::PullRequestHead;
pub use crate::github_gh::{AFDESK_TEST_GH_BIN_ENV, GhCli, resolve_gh_binary_with_env};

mod deployments;
mod revert;

const MAX_ISSUE_PAGES: usize = 100;
const ISSUE_JSON_FIELDS: &str = "number,title,body,author,labels,state,createdAt,updatedAt,url";
const PR_JSON_FIELDS: &str =
    "number,url,state,headRefOid,baseRefName,baseRefOid,mergeCommit,mergeable,statusCheckRollup";
const RUN_JSON_FIELDS: &str = "databaseId,attempt,status,conclusion,headSha";

fn format_gh_search_timestamp(ts: Timestamp) -> Result<String, PortError> {
    let dt = DateTime::<Utc>::from_timestamp(ts, 0)
        .ok_or_else(|| PortError::InvalidInput(format!("invalid issue since timestamp: {ts}")))?;
    Ok(dt.to_rfc3339_opts(SecondsFormat::Secs, true))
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
            let page_limit = self.issue_page_limit().max(1);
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
