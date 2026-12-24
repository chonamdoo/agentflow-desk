use std::collections::{BTreeMap, BTreeSet};

use af_factory_core::{ChangedFile, PreviousPath, TreeFile, TreeListing};
use serde_json::Value;

use super::GhCli;
use crate::factory::af_port::is_valid_commit_sha;
use crate::factory::ports::{PortError, PortFuture, RepoRef};
use crate::factory::revert_port::{Commit, DraftRevert, PrLink, PullRequest, RevertPort};

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 100;

pub(super) fn unreadable(what: &str) -> PortError {
    PortError::ParseError(format!("gh returned an unreadable {what}"))
}

pub(super) fn text(value: &Value, what: &str) -> Result<String, PortError> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .ok_or_else(|| unreadable(what))
}

fn count(value: &Value, what: &str) -> Result<usize, PortError> {
    value
        .as_u64()
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| unreadable(what))
}

fn commit_sha(value: &Value) -> Result<String, PortError> {
    text(value, "commit id").and_then(checked_sha)
}

pub(super) fn checked_sha(sha: String) -> Result<String, PortError> {
    if is_valid_commit_sha(&sha) {
        Ok(sha)
    } else {
        Err(unreadable("commit id"))
    }
}

fn pull_path(repo: &RepoRef, number: u64) -> Result<String, PortError> {
    repo.validate()?;
    if number == 0 {
        return Err(PortError::InvalidInput(
            "PR number must be positive".to_string(),
        ));
    }
    Ok(format!("repos/{}/pulls/{number}", repo.slug()))
}

fn commit_path(repo: &RepoRef, sha: &str) -> Result<String, PortError> {
    repo.validate()?;
    let sha = checked_sha(sha.to_string())?;
    Ok(format!("repos/{}/commits/{sha}", repo.slug()))
}

fn branch_path(repo: &RepoRef, branch: &str) -> Result<String, PortError> {
    repo.validate()?;
    if branch.is_empty() {
        return Err(PortError::InvalidInput("branch name is empty".to_string()));
    }
    let encoded: Vec<String> = branch
        .split('/')
        .map(|part| url::form_urlencoded::byte_serialize(part.as_bytes()).collect())
        .collect();
    Ok(format!(
        "repos/{}/git/ref/heads/{}",
        repo.slug(),
        encoded.join("/")
    ))
}

fn changed_file(row: &Value) -> Result<ChangedFile, PortError> {
    let lines = |key: &str| row[key].as_u64().ok_or_else(|| unreadable("line count"));
    let previous_path = match row["previous_filename"].as_str() {
        Some(path) => PreviousPath::Renamed(path.to_string()),
        None if row["status"] == "renamed" => PreviousPath::Unread,
        None => PreviousPath::NotRenamed,
    };
    Ok(ChangedFile {
        path: text(&row["filename"], "file name")?,
        previous_path,
        additions: lines("additions")?,
        deletions: lines("deletions")?,
    })
}

fn pr_link(repo: &RepoRef, number: u64, url: &str) -> Result<PrLink, PortError> {
    let expected = format!("https://github.com/{}/pull/{number}", repo.slug());
    if number > 0 && url.eq_ignore_ascii_case(&expected) {
        Ok(PrLink {
            number,
            url: url.to_string(),
        })
    } else {
        Err(unreadable("PR address"))
    }
}

fn created_link(repo: &RepoRef, stdout: &str) -> Result<PrLink, PortError> {
    let url = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with("https://"))
        .ok_or_else(|| unreadable("PR address"))?;
    let number = url
        .rsplit('/')
        .next()
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| unreadable("PR address"))?;
    pr_link(repo, number, url)
}

fn tree_listing(raw: &Value) -> Result<TreeListing, PortError> {
    let truncated = raw["truncated"]
        .as_bool()
        .ok_or_else(|| unreadable("file list"))?;
    let files = raw["tree"]
        .as_array()
        .ok_or_else(|| unreadable("file list"))?
        .iter()
        .filter(|entry| entry["type"] != "tree")
        .map(|entry| {
            let file = TreeFile {
                mode: text(&entry["mode"], "file mode")?,
                object_id: text(&entry["sha"], "object id")?,
            };
            Ok((text(&entry["path"], "file name")?, file))
        })
        .collect::<Result<BTreeMap<_, _>, PortError>>()?;
    Ok(TreeListing { truncated, files })
}

impl GhCli {
    pub(super) async fn api_rows(&self, path: &str, label: &str) -> Result<Vec<Value>, PortError> {
        let joint = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!("{path}{joint}per_page={PAGE_SIZE}&page={page}");
            let raw = self.run_gh_json(&["api", &path], label).await?;
            let found = raw.as_array().ok_or_else(|| unreadable(label))?;
            rows.extend(found.iter().cloned());
            if found.len() < PAGE_SIZE {
                return Ok(rows);
            }
        }
        Err(PortError::ParseError(format!("incomplete {label}")))
    }
}

impl RevertPort for GhCli {
    fn pull_request<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<PullRequest, PortError>> {
        Box::pin(async move {
            let path = pull_path(repo, number)?;
            let raw = self.run_gh_json(&["api", &path], "pull request").await?;
            if raw["number"].as_u64() != Some(number) {
                return Err(unreadable("pull request"));
            }
            let body = match &raw["body"] {
                Value::Null => String::new(),
                Value::String(body) => body.clone(),
                _ => return Err(unreadable("PR body")),
            };
            Ok(PullRequest {
                title: text(&raw["title"], "PR title")?,
                body,
                base_branch: text(&raw["base"]["ref"], "base branch")?,
                changed_files: count(&raw["changed_files"], "file count")?,
                commits: count(&raw["commits"], "commit count")?,
            })
        })
    }

    fn pull_request_files<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<Vec<ChangedFile>, PortError>> {
        Box::pin(async move {
            let path = format!("{}/files", pull_path(repo, number)?);
            let rows = self.api_rows(&path, "PR file list").await?;
            rows.iter().map(changed_file).collect()
        })
    }

    fn pull_request_messages<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<Vec<String>, PortError>> {
        Box::pin(async move {
            let path = format!("{}/commits", pull_path(repo, number)?);
            let rows = self.api_rows(&path, "PR commit list").await?;
            rows.iter()
                .map(|row| {
                    let message = row["commit"]["message"].as_str();
                    message
                        .map(str::to_string)
                        .ok_or_else(|| unreadable("commit message"))
                })
                .collect()
        })
    }

    fn commit<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<Commit, PortError>> {
        Box::pin(async move {
            let path = commit_path(repo, sha)?;
            let raw = self.run_gh_json(&["api", &path], "commit").await?;
            if !commit_sha(&raw["sha"])?.eq_ignore_ascii_case(sha) {
                return Err(unreadable("commit"));
            }
            let message = raw["commit"]["message"]
                .as_str()
                .ok_or_else(|| unreadable("commit message"))?;
            let parents = raw["parents"]
                .as_array()
                .ok_or_else(|| unreadable("parent list"))?
                .iter()
                .map(|parent| commit_sha(&parent["sha"]))
                .collect::<Result<Vec<_>, PortError>>()?;
            Ok(Commit {
                message: message.to_string(),
                parents,
            })
        })
    }

    fn commit_files<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<Vec<ChangedFile>, PortError>> {
        Box::pin(async move {
            let base = commit_path(repo, sha)?;
            let mut seen = BTreeSet::new();
            let mut files = Vec::new();
            for page in 1..=MAX_PAGES {
                let path = format!("{base}?per_page={PAGE_SIZE}&page={page}");
                let raw = self.run_gh_json(&["api", &path], "commit").await?;
                let found = raw["files"]
                    .as_array()
                    .ok_or_else(|| unreadable("commit file list"))?;
                let before = files.len();
                for row in found {
                    let file = changed_file(row)?;
                    if seen.insert(file.path.clone()) {
                        files.push(file);
                    }
                }
                if files.len() == before {
                    return Ok(files);
                }
            }
            Err(PortError::ParseError(
                "incomplete commit file list".to_string(),
            ))
        })
    }

    fn branch_tip<'a>(
        &'a self,
        repo: &'a RepoRef,
        branch: &'a str,
    ) -> PortFuture<'a, Result<String, PortError>> {
        Box::pin(async move {
            let path = branch_path(repo, branch)?;
            let raw = self.run_gh_json(&["api", &path], "branch").await?;
            commit_sha(&raw["object"]["sha"])
        })
    }

    fn tree<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<TreeListing, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let sha = checked_sha(sha.to_string())?;
            let path = format!("repos/{}/git/trees/{sha}?recursive=1", repo.slug());
            tree_listing(&self.run_gh_json(&["api", &path], "file list").await?)
        })
    }

    fn find_by_marker<'a>(
        &'a self,
        repo: &'a RepoRef,
        marker: &'a str,
        newer_than: u64,
    ) -> PortFuture<'a, Result<Option<PrLink>, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let mut oldest = None;
            for page in 1..=MAX_PAGES {
                let path = format!(
                    "repos/{}/pulls?state=all&sort=created&direction=desc&per_page={PAGE_SIZE}&page={page}",
                    repo.slug()
                );
                let raw = self.run_gh_json(&["api", &path], "PR list").await?;
                let found = raw.as_array().ok_or_else(|| unreadable("PR list"))?;
                for row in found {
                    let number = row["number"]
                        .as_u64()
                        .ok_or_else(|| unreadable("PR number"))?;
                    if number <= newer_than {
                        return Ok(oldest);
                    }
                    let marked = row["body"]
                        .as_str()
                        .is_some_and(|body| body.lines().any(|line| line.trim() == marker));
                    if marked {
                        let url = text(&row["html_url"], "PR address")?;
                        oldest = Some(pr_link(repo, number, &url)?);
                    }
                }
                if found.len() < PAGE_SIZE {
                    return Ok(oldest);
                }
            }
            Err(PortError::ParseError("incomplete PR list".to_string()))
        })
    }

    fn create_draft_revert<'a>(
        &'a self,
        repo: &'a RepoRef,
        draft: &'a DraftRevert,
    ) -> PortFuture<'a, Result<PrLink, PortError>> {
        Box::pin(async move {
            pull_path(repo, draft.pr)?;
            let args = [
                "pr",
                "revert",
                &draft.pr.to_string(),
                "--repo",
                &repo.slug(),
                "--draft",
                "--title",
                &draft.title,
                "--body",
                &draft.body,
            ]
            .map(str::to_string);
            created_link(repo, &self.run_gh(&args).await?)
        })
    }
}
