use crate::{DeskClient, DeskError};
use af_protocol::lsp_document::LspDocumentIdentity;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

const MAX_QUERY_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Definition,
    References,
    Diagnostics,
}

pub fn language_for(path: &str) -> Option<&'static str> {
    let path = Path::new(path);
    if path.to_str()?.contains(['\\', '\0'])
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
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

pub struct HeldDocument<'a> {
    pub worktree_root: &'a str,
    pub path: &'a str,
    pub pid: u32,
    pub version: i64,
    pub content_sha256: String,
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

#[derive(Debug, Deserialize)]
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
        let language = self.local_language(path)?;
        let status: Status = self.get_json("api/lsp/status").await?;
        status
            .servers
            .into_iter()
            .find(|server| status.enabled && server.language == language)
            .ok_or_else(|| DeskError::Protocol("language server unavailable".into()))
    }

    pub async fn query_lsp(&self, request: ReadQuery<'_>) -> Result<ReadResult, DeskError> {
        #[derive(Serialize)]
        struct Body<'a> {
            language: &'static str,
            #[serde(flatten)]
            query: &'a ReadQuery<'a>,
        }
        let language = self.local_language(request.path)?;
        if !Path::new(request.worktree_root).is_absolute() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let body = Body {
            language,
            query: &request,
        };
        if serde_json::to_vec(&body)?.len() > MAX_QUERY_BYTES {
            return Err(DeskError::InvalidConfig(
                "document exceeds query limit".into(),
            ));
        }
        let url = self.config().http_url("api/lsp/query")?;
        let result: ReadResult = self.post_url_json(url, &body).await?;
        result.check_response(&request, language)?;
        Ok(result)
    }

    pub async fn verify_lsp_document(&self, document: HeldDocument<'_>) -> Result<(), DeskError> {
        let expected = LspDocumentIdentity {
            language: self.local_language(document.path)?.to_owned(),
            worktree_root: document.worktree_root.to_owned(),
            path: document.path.to_owned(),
            pid: document.pid,
            document_version: document.version,
            content_sha256: document.content_sha256,
        };
        if !expected.is_well_formed() || !Path::new(document.worktree_root).is_absolute() {
            return Err(DeskError::InvalidConfig("document proof required".into()));
        }
        let url = self.config().http_url("api/lsp/document/verify")?;
        let held: LspDocumentIdentity = self.post_url_json(url, &expected).await?;
        if held == expected {
            Ok(())
        } else {
            Err(DeskError::Protocol("unverified document".into()))
        }
    }

    fn local_language(&self, path: &str) -> Result<&'static str, DeskError> {
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        language_for(path).ok_or_else(|| DeskError::InvalidConfig("unsupported file".into()))
    }
}

impl ReadResult {
    fn check_response(&self, request: &ReadQuery<'_>, language: &str) -> Result<(), DeskError> {
        let same_request = self.source == "afdesk_lsp_manager"
            && self.worktree_root == request.worktree_root
            && self.operation == request.operation
            && self.language == language
            && self.pid != 0;
        let needs_revision = self.supported && request.operation == Operation::Diagnostics;
        let has_revision = self.document_version.is_some_and(|version| version >= 1)
            && self
                .diagnostics_generation
                .is_some_and(|generation| generation >= 1);
        let same_revision = self.diagnostics.iter().all(|item| {
            item.location.path == request.path
                && item.document_version == self.document_version
                && Some(item.generation) == self.diagnostics_generation
        });
        if same_request && same_revision && (has_revision || !needs_revision) {
            Ok(())
        } else {
            Err(DeskError::Protocol("stale language server result".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const REQUEST: ReadQuery<'static> = ReadQuery {
        worktree_root: "/project",
        operation: Operation::Diagnostics,
        path: "src/lib.rs",
        line: 0,
        character: 0,
        buffer_text: "fn main() {}",
    };

    fn accepted(patch: Value) -> bool {
        let mut reply = json!({
            "source":"afdesk_lsp_manager","worktreeRoot":"/project","operation":"diagnostics",
            "language":"rust","supported":true,"pid":42,"locations":[],
            "documentVersion":2,"diagnosticsGeneration":3,
            "diagnostics":[{"path":"src/lib.rs","message":"m","generation":3,"documentVersion":2,
                "range":{"startLine":0,"startCharacter":0,"encoding":"utf-8"}}]
        });
        for (key, value) in patch.as_object().unwrap() {
            reply[key] = value.clone();
        }
        serde_json::from_value::<ReadResult>(reply)
            .unwrap()
            .check_response(&REQUEST, "rust")
            .is_ok()
    }

    #[test]
    fn lsp_response_must_match_request_and_server_revision() {
        assert!(accepted(json!({})));
        for patch in [
            json!({"worktreeRoot":"/other"}),
            json!({"operation":"definition"}),
            json!({"language":"swift"}),
            json!({"pid":0}),
            json!({"documentVersion":3}),
            json!({"diagnosticsGeneration":4}),
            json!({"diagnostics":[],"documentVersion":null}),
            json!({"diagnostics":[],"documentVersion":0}),
            json!({"diagnostics":[],"diagnosticsGeneration":null}),
            json!({"diagnostics":[],"diagnosticsGeneration":0}),
        ] {
            assert!(!accepted(patch.clone()), "{patch}");
        }
    }

    #[test]
    fn lsp_unsupported_diagnostics_need_no_revision() {
        assert!(accepted(json!({
            "supported":false,"diagnostics":[],
            "documentVersion":null,"diagnosticsGeneration":null
        })));
        assert!(accepted(json!({
            "supported":false,"diagnostics":[],
            "documentVersion":1,"diagnosticsGeneration":0
        })));
    }

    #[test]
    fn lsp_language_rejects_paths_outside_project() {
        assert_eq!(language_for("src/a.tsx"), Some("type_script"));
        for path in ["../secret.rs", "/tmp/x.rs", "src\\x.rs", "README.md"] {
            assert_eq!(language_for(path), None, "{path}");
        }
    }
}
