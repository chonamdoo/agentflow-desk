use crate::{DeskClient, DeskError};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Definition,
    References,
    Diagnostics,
}

pub fn language_for(path: &str) -> Option<&'static str> {
    if path.contains(['\\', '\0'])
        || Path::new(path)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    match Path::new(path)
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "rs" => Some("rust"),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some("type_script"),
        "kt" | "kts" => Some("kotlin"),
        "swift" => Some("swift"),
        _ => None,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadQuery<'a> {
    pub worktree_root: &'a str,
    pub operation: Operation,
    pub path: &'a str,
    pub line: u32,
    pub character: u32,
    pub buffer_text: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub path: String,
    pub range: Position,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub start_line: u32,
    pub start_character: u32,
    pub encoding: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    #[serde(flatten)]
    pub location: Location,
    pub message: String,
    pub generation: u64,
    pub document_version: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResult {
    source: String,
    worktree_root: String,
    operation: Operation,
    language: String,
    pub supported: bool,
    pub pid: u32,
    pub locations: Vec<Location>,
    pub diagnostics: Vec<Diagnostic>,
    pub document_version: Option<i64>,
    pub diagnostics_generation: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    NotInstalled,
    PendingApproval,
    Installing,
    Installed,
    Cancelled,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    language: String,
    pub install_state: InstallState,
    pub last_install_error: Option<String>,
}

impl DeskClient {
    pub async fn lsp_status(&self, path: &str) -> Result<ServerStatus, DeskError> {
        #[derive(Deserialize)]
        struct Status {
            enabled: bool,
            servers: Vec<ServerStatus>,
        }
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let language = language_for(path)
            .ok_or_else(|| DeskError::InvalidConfig("unsupported file".into()))?;
        let status: Status = self.get_json("api/lsp/status").await?;
        status
            .servers
            .into_iter()
            .find(|s| status.enabled && s.language == language)
            .ok_or_else(|| DeskError::Protocol("language server unavailable".into()))
    }

    pub async fn query_lsp(&self, request: ReadQuery<'_>) -> Result<ReadResult, DeskError> {
        #[derive(Serialize)]
        struct Body<'a> {
            language: &'static str,
            #[serde(flatten)]
            query: &'a ReadQuery<'a>,
        }
        if self.config().is_remote_attach() || !Path::new(request.worktree_root).is_absolute() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let language = language_for(request.path)
            .ok_or_else(|| DeskError::InvalidConfig("unsupported file".into()))?;
        let body = Body {
            language,
            query: &request,
        };
        if serde_json::to_vec(&body)?.len() > 1024 * 1024 {
            return Err(DeskError::InvalidConfig(
                "document exceeds query limit".into(),
            ));
        }
        let url = self.config().http_url("api/lsp/query")?;
        let result: ReadResult = self.post_url_json(url, &body).await?;
        if result.source != "afdesk_lsp_manager"
            || result.worktree_root != request.worktree_root
            || result.operation != request.operation
            || result.language != language
            || result.pid == 0
            || (request.operation == Operation::Diagnostics
                && (result.document_version.is_none_or(|v| v < 1)
                    || result.diagnostics_generation.is_none()))
            || result.diagnostics.iter().any(|item| {
                item.location.path != request.path
                    || item.document_version != result.document_version
                    || Some(item.generation) != result.diagnostics_generation
            })
        {
            return Err(DeskError::InvalidConfig(
                "stale language server result".into(),
            ));
        }
        Ok(result)
    }
}
