use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use http::StatusCode;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::evidence::{
    AdvertisedLspCapabilities, BoundedEvidenceLimits, LSP_EVIDENCE_SOURCE, LSP_FALLBACK_TOOLS,
    LspCapabilityOp, allowed_languages_for_op, bound_reply_payload, build_evidence_value_for_reply,
    detect_worktree_languages, validate_readonly_evidence_request,
};
use super::install::LspLanguage;
use super::path_guard::CanonicalWorktreeRoot;
use super::{LspManager, LspReadRequest};
pub use crate::capability::{State, lsp_bridge_state_for_turn};
use crate::mcp_http::{
    MCP_PATH, McpResponse, PROTOCOL_VERSIONS, TempMcpConfigFile, accept_connections,
    handle_mcp_request,
};
use crate::providers::{IsolationScope, ResolvedPermission, SkillTransport, SupportedProvider};
use crate::routes_wave0::json_response_opts;

pub const LSP_BRIDGE_SERVER_NAME: &str = "afdesk_lsp";
pub const LSP_BRIDGE_TOKEN_ENV_VAR: &str = "AFDESK_LSP_BRIDGE_TOKEN";
pub const LSP_BRIDGE_MCP_FILE_PREFIX: &str = "afdesk-lsp-bridge-mcp";

pub fn cleanup_stale_lsp_bridge_mcp_files(data_dir: &Path) -> usize {
    crate::mcp_http::cleanup_stale_tmp_mcp_files_with_prefix(data_dir, LSP_BRIDGE_MCP_FILE_PREFIX)
}

pub const LSP_TOOL_DEFINITION: &str = "lsp_definition";
pub const LSP_TOOL_REFERENCES: &str = "lsp_references";
pub const LSP_TOOL_HOVER: &str = "lsp_hover";
pub const LSP_TOOL_DOCUMENT_SYMBOLS: &str = "lsp_document_symbols";
pub const LSP_TOOL_WORKSPACE_SYMBOLS: &str = "lsp_workspace_symbols";
pub const LSP_TOOL_DIAGNOSTICS: &str = "lsp_diagnostics";
pub const LSP_TOOL_TYPE_DEFINITION: &str = "lsp_type_definition";
pub const LSP_TOOL_IMPACT: &str = "lsp_impact";

pub const LSP_BRIDGE_TOOLS: [&str; 8] = [
    LSP_TOOL_DEFINITION,
    LSP_TOOL_REFERENCES,
    LSP_TOOL_HOVER,
    LSP_TOOL_DOCUMENT_SYMBOLS,
    LSP_TOOL_WORKSPACE_SYMBOLS,
    LSP_TOOL_DIAGNOSTICS,
    LSP_TOOL_TYPE_DEFINITION,
    LSP_TOOL_IMPACT,
];

#[derive(Clone, PartialEq, Eq)]
pub struct LspBridgeMcpAttachment {
    pub url: String,
    pub token: String,
    pub server_name: String,
    pub token_env_var: String,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
}

impl std::fmt::Debug for LspBridgeMcpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspBridgeMcpAttachment")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("server_name", &self.server_name)
            .field("token_env_var", &self.token_env_var)
            .field("allowed_tool_names", &self.allowed_tool_names)
            .field("mcp_config_path", &self.mcp_config_path)
            .finish()
    }
}

impl LspBridgeMcpAttachment {
    pub fn acp_server_entry(&self) -> Value {
        json!({
            "type": "http",
            "name": self.server_name,
            "url": self.url,
            "headers": [
                { "name": "Authorization", "value": format!("Bearer {}", self.token) }
            ],
        })
    }
}

pub struct ActiveLspBridgeMcp {
    pub attachment: LspBridgeMcpAttachment,
    _claude_config_guard: Option<TempMcpConfigFile>,
    accept_task: JoinHandle<()>,
}

impl Drop for ActiveLspBridgeMcp {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

struct BoundLspBridgeTurn {
    manager: Arc<LspManager>,
    session_id: String,
    project_id: Option<String>,
    worktree_root: String,
    token: String,
    port: u16,
}

pub struct SessionLspBridgeInput<'a> {
    pub manager: &'a Arc<LspManager>,
    pub data_dir: &'a Path,
    pub settings: Option<&'a Value>,
    pub session_id: &'a str,
    pub project_id: Option<&'a str>,
    pub worktree_root: &'a Path,
    pub provider: SupportedProvider,
    pub isolation: IsolationScope,
    pub permission: ResolvedPermission,
}

pub async fn maybe_prepare_session_lsp_bridge_mcp(
    input: SessionLspBridgeInput<'_>,
) -> Option<ActiveLspBridgeMcp> {
    if !matches!(input.isolation, IsolationScope::Session) {
        return None;
    }
    if !input.permission.allows_lsp_bridge(input.isolation) {
        return None;
    }
    if lsp_bridge_state_for_turn(
        Some(input.data_dir),
        input.settings,
        input.manager.is_disabled() || input.manager.is_policy_disabled(),
    ) != State::Available
    {
        return None;
    }
    if input.manager.is_disabled()
        || input.manager.is_policy_disabled()
        || input.manager.check_estop_active()
    {
        return None;
    }
    let sid = input.session_id.trim();
    if sid.is_empty() {
        return None;
    }
    let canonical =
        CanonicalWorktreeRoot::parse(&input.worktree_root.display().to_string()).ok()?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = format!(
        "lsp-bridge-{}-{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    );
    let url = format!("http://127.0.0.1:{port}{MCP_PATH}");
    let claude_config_guard = match input.provider.descriptor().capabilities.mcp_transport {
        SkillTransport::StdioConfig => {
            let tmp_dir = input.data_dir.join("tmp");
            TempMcpConfigFile::create_with_prefix(
                &tmp_dir,
                LSP_BRIDGE_MCP_FILE_PREFIX,
                LSP_BRIDGE_SERVER_NAME,
                &url,
                &token,
            )
            .ok()
        }
        SkillTransport::Host | SkillTransport::Stdio | SkillTransport::SandboxedStdio => None,
    };
    if input.provider.descriptor().capabilities.mcp_transport == SkillTransport::StdioConfig
        && claude_config_guard.is_none()
    {
        return None;
    }
    let mcp_config_path = claude_config_guard
        .as_ref()
        .map(|guard| guard.path().to_path_buf());
    let turn = Arc::new(BoundLspBridgeTurn {
        manager: Arc::clone(input.manager),
        session_id: sid.to_string(),
        project_id: input
            .project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        worktree_root: canonical.path().display().to_string(),
        token: token.clone(),
        port,
    });
    let accept_task = tokio::spawn(accept_connections(
        listener,
        turn,
        |request, turn| async move {
            let dispatch_turn = Arc::clone(&turn);
            handle_mcp_request(request, turn.port, &turn.token, move |body| {
                let dispatch_turn = Arc::clone(&dispatch_turn);
                async move { dispatch_lsp_bridge_rpc(&dispatch_turn, &body).await }
            })
            .await
        },
    ));
    let attachment = LspBridgeMcpAttachment {
        url,
        token,
        server_name: LSP_BRIDGE_SERVER_NAME.to_string(),
        token_env_var: LSP_BRIDGE_TOKEN_ENV_VAR.to_string(),
        allowed_tool_names: LSP_BRIDGE_TOOLS
            .iter()
            .map(|name| (*name).to_string())
            .collect(),
        mcp_config_path,
    };
    Some(ActiveLspBridgeMcp {
        attachment,
        _claude_config_guard: claude_config_guard,
        accept_task,
    })
}

async fn dispatch_lsp_bridge_rpc(turn: &BoundLspBridgeTurn, body: &Bytes) -> McpResponse {
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => {
            return rpc_json(
                StatusCode::BAD_REQUEST,
                &json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": "Invalid JSON-RPC payload" }
                }),
            );
        }
    };
    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = parsed.get("method").and_then(Value::as_str) else {
        return rpc_json(
            StatusCode::BAD_REQUEST,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32600, "message": "Missing JSON-RPC method" }
            }),
        );
    };

    if turn.manager.is_bridge_disabled() {
        return rpc_json(
            StatusCode::OK,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32003,
                    "message": "LSP bridge is disabled",
                    "data": {
                        "code": "lsp_disabled",
                        "source": LSP_EVIDENCE_SOURCE,
                        "status": "disabled_fallback",
                        "fallbackTools": LSP_FALLBACK_TOOLS,
                    }
                }
            }),
        );
    }
    if turn.manager.check_estop_active() {
        return rpc_json(
            StatusCode::OK,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32003,
                    "message": "Emergency stop is active; LSP bridge is blocked",
                    "data": {
                        "code": "estop_active",
                        "source": LSP_EVIDENCE_SOURCE,
                        "status": "disabled_fallback",
                        "fallbackTools": LSP_FALLBACK_TOOLS,
                    }
                }
            }),
        );
    }

    match method {
        "initialize" => {
            let negotiated = parsed
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            rpc_json(
                StatusCode::OK,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": negotiated,
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": {
                            "name": LSP_BRIDGE_SERVER_NAME,
                            "version": "1.0.0"
                        }
                    }
                }),
            )
        }
        "notifications/initialized" | "ping" => rpc_json(
            StatusCode::OK,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
        ),
        "tools/list" => {
            let running_caps = turn
                .manager
                .worktree_advertised_capabilities_by_language(&turn.worktree_root)
                .await;
            let applicable_languages =
                detect_worktree_languages(Path::new(&turn.worktree_root), &running_caps);
            rpc_json(
                StatusCode::OK,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tools": bridge_tool_schemas(&applicable_languages, &running_caps) }
                }),
            )
        }
        "tools/call" => handle_tool_call(turn, id, parsed.get("params")).await,
        other => rpc_json(
            StatusCode::OK,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method `{other}` is forbidden on read-only afdesk_lsp bridge"),
                    "data": { "code": "lsp_write_forbidden" }
                }
            }),
        ),
    }
}

async fn handle_tool_call(
    turn: &BoundLspBridgeTurn,
    id: Value,
    params: Option<&Value>,
) -> McpResponse {
    let Some(params) = params else {
        return rpc_error(id, -32602, "invalid_lsp_request", "Missing params");
    };
    let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "invalid_lsp_request", "Missing tool name");
    };
    let args = params
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(raw_method) = args.get("rawMethod").and_then(Value::as_str) {
        let _ = validate_readonly_evidence_request(tool_name, Some(raw_method));
        return rpc_error(
            id,
            -32602,
            "lsp_write_forbidden",
            &format!("Raw LSP method `{raw_method}` is forbidden on read-only bridge"),
        );
    }
    let cap_op = match validate_readonly_evidence_request(tool_name, None) {
        Ok(op) => op,
        Err(err) => return rpc_error(id, -32601, err.code, &err.message),
    };
    let operation = cap_op.to_read_query_kind();
    let limits = BoundedEvidenceLimits::clamped_from_args(&args);
    if let Some(requested_root) = args.get("worktreeRoot").and_then(Value::as_str) {
        let trimmed = requested_root.trim();
        if !trimmed.is_empty() && trimmed != turn.worktree_root {
            return rpc_error(
                id,
                -32003,
                "worktree_scope_mismatch",
                "afdesk_lsp bridge is bound strictly to the session canonical worktree root",
            );
        }
    }
    let Some(lang_raw) = args.get("language").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "invalid_lsp_request", "Missing language");
    };
    let language = match LspLanguage::parse(lang_raw) {
        Ok(l) => l,
        Err(err) => return rpc_error(id, -32602, err.code, &err.message),
    };
    let req = LspReadRequest {
        language,
        worktree_root: turn.worktree_root.clone(),
        operation,
        raw_method: None,
        path: args.get("path").and_then(Value::as_str).map(str::to_string),
        line: args
            .get("line")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        character: args
            .get("character")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        include_declaration: args.get("includeDeclaration").and_then(Value::as_bool),
        query: args
            .get("query")
            .and_then(Value::as_str)
            .map(str::to_string),
        buffer_text: args
            .get("bufferText")
            .and_then(Value::as_str)
            .map(str::to_string),
        timeout_ms: args.get("timeoutMs").and_then(Value::as_u64),
    };
    match turn.manager.query(req.clone()).await {
        Ok(reply) => {
            let evidence = match CanonicalWorktreeRoot::parse(&turn.worktree_root) {
                Ok(canonical_root) => {
                    build_evidence_value_for_reply(&canonical_root, &req, &reply, limits)
                }
                Err(_) => json!({
                    "source": LSP_EVIDENCE_SOURCE,
                    "status": "disabled_fallback",
                    "fallbackTools": LSP_FALLBACK_TOOLS,
                }),
            };
            let bounded_reply = bound_reply_payload(reply, limits);
            let structured = json!({
                "source": LSP_EVIDENCE_SOURCE,
                "sessionId": turn.session_id,
                "projectId": turn.project_id,
                "result": bounded_reply,
                "evidence": evidence,
            });
            let text = serde_json::to_string(&structured).unwrap_or_else(|_| "{}".to_string());
            rpc_json(
                StatusCode::OK,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }],
                        "structuredContent": structured,
                        "isError": false
                    }
                }),
            )
        }
        Err(err) => {
            let err_payload = json!({
                "source": LSP_EVIDENCE_SOURCE,
                "fallbackTools": LSP_FALLBACK_TOOLS,
                "error": {
                    "code": err.code,
                    "message": err.message,
                    "fallback": err.fallback,
                }
            });
            let text = serde_json::to_string(&err_payload).unwrap_or_else(|_| "{}".to_string());
            rpc_json(
                StatusCode::OK,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }],
                        "structuredContent": err_payload,
                        "isError": true
                    }
                }),
            )
        }
    }
}

fn rpc_error(id: Value, rpc_code: i64, code: &str, message: &str) -> McpResponse {
    rpc_json(
        StatusCode::OK,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": rpc_code,
                "message": message,
                "data": { "code": code }
            }
        }),
    )
}

fn rpc_json(status: StatusCode, body: &Value) -> McpResponse {
    json_response_opts(status, body, None, true)
}

fn bridge_tool_schemas(
    applicable_languages: &[LspLanguage],
    running_caps: &BTreeMap<LspLanguage, AdvertisedLspCapabilities>,
) -> Value {
    let readonly_annotations = json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    });
    let mut tools = Vec::new();
    let specs = [
        (
            LspCapabilityOp::Definition,
            LSP_TOOL_DEFINITION,
            "Read-only shared afdesk_lsp_manager go-to-definition returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::References,
            LSP_TOOL_REFERENCES,
            "Read-only shared afdesk_lsp_manager find-references returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::Hover,
            LSP_TOOL_HOVER,
            "Read-only shared afdesk_lsp_manager hover documentation returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::DocumentSymbols,
            LSP_TOOL_DOCUMENT_SYMBOLS,
            "Read-only shared afdesk_lsp_manager document symbols returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::WorkspaceSymbols,
            LSP_TOOL_WORKSPACE_SYMBOLS,
            "Read-only shared afdesk_lsp_manager workspace symbols returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::Diagnostics,
            LSP_TOOL_DIAGNOSTICS,
            "Read-only shared afdesk_lsp_manager diagnostics returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::TypeDefinition,
            LSP_TOOL_TYPE_DEFINITION,
            "Read-only shared afdesk_lsp_manager go-to-type-definition returning bounded hashed evidence within the session canonical worktree",
        ),
        (
            LspCapabilityOp::Impact,
            LSP_TOOL_IMPACT,
            "Read-only shared afdesk_lsp_manager pre-edit impact summary aggregating definition, type definition and references per file before any change, returning bounded hashed evidence within the session canonical worktree",
        ),
    ];

    for (op, name, description) in specs {
        let allowed_langs = allowed_languages_for_op(applicable_languages, running_caps, op);
        if allowed_langs.is_empty() {
            continue;
        }
        let lang_prop = json!({
            "type": "string",
            "enum": allowed_langs
        });
        let input_schema = match op {
            LspCapabilityOp::Definition | LspCapabilityOp::TypeDefinition => json!({
                "type": "object",
                "required": ["language", "path", "line", "character"],
                "properties": {
                    "language": lang_prop,
                    "path": { "type": "string" },
                    "line": { "type": "integer", "minimum": 0 },
                    "character": { "type": "integer", "minimum": 0 },
                    "bufferText": { "type": "string" },
                    "maxItems": { "type": "integer", "minimum": 1, "maximum": 25 },
                    "maxSnippetLines": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "maxSnippetBytes": { "type": "integer", "minimum": 16, "maximum": 512 }
                }
            }),
            LspCapabilityOp::References | LspCapabilityOp::Impact => json!({
                "type": "object",
                "required": ["language", "path", "line", "character"],
                "properties": {
                    "language": lang_prop,
                    "path": { "type": "string" },
                    "line": { "type": "integer", "minimum": 0 },
                    "character": { "type": "integer", "minimum": 0 },
                    "includeDeclaration": { "type": "boolean" },
                    "bufferText": { "type": "string" },
                    "maxItems": { "type": "integer", "minimum": 1, "maximum": 25 },
                    "maxSnippetLines": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "maxSnippetBytes": { "type": "integer", "minimum": 16, "maximum": 512 }
                }
            }),
            LspCapabilityOp::Hover => json!({
                "type": "object",
                "required": ["language", "path", "line", "character"],
                "properties": {
                    "language": lang_prop,
                    "path": { "type": "string" },
                    "line": { "type": "integer", "minimum": 0 },
                    "character": { "type": "integer", "minimum": 0 },
                    "bufferText": { "type": "string" },
                    "maxSnippetLines": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "maxSnippetBytes": { "type": "integer", "minimum": 16, "maximum": 512 }
                }
            }),
            LspCapabilityOp::DocumentSymbols => json!({
                "type": "object",
                "required": ["language", "path"],
                "properties": {
                    "language": lang_prop,
                    "path": { "type": "string" },
                    "bufferText": { "type": "string" },
                    "maxItems": { "type": "integer", "minimum": 1, "maximum": 25 },
                    "maxSnippetLines": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "maxSnippetBytes": { "type": "integer", "minimum": 16, "maximum": 512 }
                }
            }),
            LspCapabilityOp::WorkspaceSymbols => json!({
                "type": "object",
                "required": ["language"],
                "properties": {
                    "language": lang_prop,
                    "query": { "type": "string" },
                    "maxItems": { "type": "integer", "minimum": 1, "maximum": 25 },
                    "maxSnippetLines": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "maxSnippetBytes": { "type": "integer", "minimum": 16, "maximum": 512 }
                }
            }),
            LspCapabilityOp::Diagnostics => json!({
                "type": "object",
                "required": ["language", "path"],
                "properties": {
                    "language": lang_prop,
                    "path": { "type": "string" },
                    "bufferText": { "type": "string" },
                    "maxItems": { "type": "integer", "minimum": 1, "maximum": 25 },
                    "maxSnippetBytes": { "type": "integer", "minimum": 16, "maximum": 512 }
                }
            }),
        };
        tools.push(json!({
            "name": name,
            "description": description,
            "annotations": readonly_annotations,
            "inputSchema": input_schema
        }));
    }

    Value::Array(tools)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
    use crate::lsp_manager::install::StrictOfflineRejectSource;
    use crate::lsp_manager::{LspManagerConfig, SystemRssSampler};
    use http_body_util::BodyExt;
    use tokio::sync::watch;

    #[tokio::test]
    async fn o02_bridge_disables_independently_on_existing_attachment() {
        let root = std::env::temp_dir().join(format!("af-o02-bridge-{}", Uuid::new_v4()));
        let data_dir = root.join("data");
        let worktree = root.join("worktree");
        std::fs::create_dir_all(&data_dir).expect("mkdir data");
        std::fs::create_dir_all(&worktree).expect("mkdir worktree");
        std::fs::write(worktree.join("Cargo.toml"), "[package]\nname = \"x\"\n").expect("cargo");
        std::fs::write(
            data_dir.join("settings.json"),
            serde_json::to_vec(&json!({ "lsp": { "enabled": true, "bridgeEnabled": true } }))
                .expect("settings"),
        )
        .expect("write settings");

        let (_tx, rx) = watch::channel(false);
        let manager = LspManager::start_with_options(
            data_dir.clone(),
            "test-host".to_string(),
            LspManagerConfig::default(),
            Arc::new(SystemRssSampler),
            Arc::new(StrictOfflineRejectSource),
            rx,
            None,
        );
        let permission = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let active = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &manager,
            data_dir: &data_dir,
            settings: None,
            session_id: "sess-o02",
            project_id: None,
            worktree_root: &worktree,
            provider: SupportedProvider::Codex,
            isolation: IsolationScope::Session,
            permission,
        })
        .await
        .expect("bridge attached when enabled");

        let turn = BoundLspBridgeTurn {
            manager: Arc::clone(&manager),
            session_id: "sess-o02".to_string(),
            project_id: None,
            worktree_root: worktree
                .canonicalize()
                .expect("canon")
                .display()
                .to_string(),
            token: active.attachment.token.clone(),
            port: 0,
        };
        let list_req = Bytes::from(
            serde_json::to_vec(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/list",
                "params": {}
            }))
            .expect("req"),
        );
        let ok_resp = dispatch_lsp_bridge_rpc(&turn, &list_req).await;
        let ok_bytes = ok_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let ok_json: Value = serde_json::from_slice(&ok_bytes).expect("json");
        assert!(ok_json.get("result").is_some(), "{ok_json}");

        std::fs::write(
            data_dir.join("settings.json"),
            serde_json::to_vec(&json!({ "lsp": { "enabled": true, "bridgeEnabled": false } }))
                .expect("settings off"),
        )
        .expect("write settings off");

        assert!(!manager.is_disabled());
        assert!(manager.is_bridge_disabled());
        let off_resp = dispatch_lsp_bridge_rpc(&turn, &list_req).await;
        let off_bytes = off_resp
            .into_body()
            .collect()
            .await
            .expect("body off")
            .to_bytes();
        let off_json: Value = serde_json::from_slice(&off_bytes).expect("json off");
        assert_eq!(off_json["error"]["code"], -32003);
        assert_eq!(off_json["error"]["data"]["code"], "lsp_disabled");
        assert_eq!(off_json["error"]["data"]["status"], "disabled_fallback");

        let denied_attach = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &manager,
            data_dir: &data_dir,
            settings: None,
            session_id: "sess-o02-2",
            project_id: None,
            worktree_root: &worktree,
            provider: SupportedProvider::Codex,
            isolation: IsolationScope::Session,
            permission,
        })
        .await;
        assert!(denied_attach.is_none());

        drop(active);
        let _ = std::fs::remove_dir_all(&root);
    }
}
