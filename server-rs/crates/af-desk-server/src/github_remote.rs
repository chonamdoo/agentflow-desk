use std::fmt;
use std::fs;
use std::path::Path;

use af_desk_db::models::ProjectRecord;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PortError {
    #[error("github CLI binary not found")]
    GhNotFound,
    #[error("github CLI is not authenticated: {1}")]
    GhUnauthenticated(Option<i32>, String),
    #[error("af executable unavailable ({code}): {message}")]
    AfUnavailable { code: String, message: String },
    #[error("command timed out: {0}")]
    TimedOut(String),
    #[error("command failed ({code:?}): {message}")]
    CommandFailed { code: Option<i32>, message: String },
    #[error("invalid response: {0}")]
    ParseError(String),
    #[error("resource not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("port io error: {0}")]
    Io(String),
    #[error("command could not start: {0}")]
    SpawnFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Result<Self, PortError> {
        let candidate = Self {
            owner: owner.into().trim().to_string(),
            name: name.into().trim().to_string(),
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub fn parse(slug: &str) -> Result<Self, PortError> {
        let trimmed = slug.trim();
        let Some((owner, name)) = trimmed.split_once('/') else {
            return Err(PortError::InvalidInput(format!(
                "repo slug must be 'owner/name': {trimmed}"
            )));
        };
        if name.contains('/') {
            return Err(PortError::InvalidInput(format!(
                "repo slug must have a single '/': {trimmed}"
            )));
        }
        Self::new(owner, name)
    }

    pub fn validate(&self) -> Result<(), PortError> {
        validate_repo_segment(&self.owner, "owner")?;
        validate_repo_segment(&self.name, "name")?;
        Ok(())
    }

    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

impl fmt::Display for RepoRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

fn validate_repo_segment(value: &str, field: &str) -> Result<(), PortError> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.starts_with('-')
        || value.contains("..")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(PortError::InvalidInput(format!(
            "invalid repo {field}: '{value}'"
        )));
    }
    Ok(())
}

pub fn resolve_project_repo(project: &ProjectRecord) -> Option<RepoRef> {
    if let Some(gh) = project.github.as_ref() {
        if let (Some(owner), Some(name)) = (
            gh.get("owner").and_then(Value::as_str),
            gh.get("repo")
                .or_else(|| gh.get("name"))
                .and_then(Value::as_str),
        ) && let Ok(parsed) = RepoRef::new(owner, name)
        {
            return Some(parsed);
        }
        if let Some(slug) = gh
            .get("fullName")
            .or_else(|| gh.get("slug"))
            .and_then(Value::as_str)
            && let Ok(parsed) = RepoRef::parse(slug)
        {
            return Some(parsed);
        }
    }
    parse_github_origin_from_git_config(Path::new(&project.path))
}

pub(crate) fn parse_github_origin_from_git_config(repo_root: &Path) -> Option<RepoRef> {
    let config_path = repo_root.join(".git").join("config");
    let raw = fs::read_to_string(config_path).ok()?;
    let mut in_origin = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_origin = trimmed == "[remote \"origin\"]";
            continue;
        }
        if !in_origin {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("url") {
            return parse_github_remote_url(value.trim());
        }
    }
    None
}

pub(crate) fn parse_github_remote_url(url: &str) -> Option<RepoRef> {
    let stripped = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("git@github.com:"))?;
    let without_git = stripped.strip_suffix(".git").unwrap_or(stripped);
    let clean = without_git.trim_end_matches('/');
    RepoRef::parse(clean).ok()
}
