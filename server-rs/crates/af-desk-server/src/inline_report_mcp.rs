use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::fmt::Write as _;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use af_protocol::inline_report::{
    CompiledInlineReport, CompiledInlineReportBlock, INLINE_REPORT_MAX_AS_OF_CHARS,
    INLINE_REPORT_MAX_CELL_CHARS, INLINE_REPORT_MAX_COLUMN_CHARS,
    INLINE_REPORT_MAX_COMPARISON_ITEMS, INLINE_REPORT_MAX_INPUT_BYTES, INLINE_REPORT_MAX_KPIS,
    INLINE_REPORT_MAX_LABEL_CHARS, INLINE_REPORT_MAX_NUMBER, INLINE_REPORT_MAX_PROGRESS_ITEMS,
    INLINE_REPORT_MAX_PROGRESS_VALUE, INLINE_REPORT_MAX_SOURCE_CHARS,
    INLINE_REPORT_MAX_TABLE_COLUMNS, INLINE_REPORT_MAX_TABLE_ROWS, INLINE_REPORT_MAX_TITLE_CHARS,
    INLINE_REPORT_MAX_UNIT_CHARS, INLINE_REPORT_MIN_COMPARISON_ITEMS, INLINE_REPORT_SCHEMA,
    INLINE_REPORT_VERSION, InlineReportError, InlineReportErrorCode,
    compile_inline_report_json_with_secret_check, inline_report_compact_json_bytes,
};
use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{Request, Response, StatusCode};
use http_body_util::Full;
use hyper::body::Incoming;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use crate::mcp_contract::{
    INLINE_REPORT_MCP_FILE_PREFIX, INLINE_REPORT_MCP_SERVER_NAME, INLINE_REPORT_MCP_TOOLS,
    INLINE_REPORT_TOKEN_ENV_VAR, MCP_TOOL_RENDER_REPORT,
};
use crate::mcp_contract::{
    ToolAnnotations, envelope_output_schema, err_tool_call_result, ok_tool_call_result,
};
use crate::mcp_http::{
    LATEST_PROTOCOL_VERSION, MAX_REQUEST_BODY_BYTES, MCP_PATH, McpResponse, PROTOCOL_VERSIONS,
    TempMcpConfigFile, accept_connections, handle_mcp_request, status_response,
};

pub const UNSHIP_TRIGGER: &str = "Remove proactive inline report Class B tool description and toggle when providers natively emit the report contract without nudges and all 4 apps pass the 9 shared inline report fixtures (ADR-0040).";
pub const MAX_INLINE_REPORT_VALIDATION_RETRIES: usize = 1;
const DEFAULT_STAGED_BLOCK_ID_PREFIX: &str = "staged-report";
const MAX_JSONRPC_SCAN_DEPTH: usize = 64;
const JSONRPC_PARSE_ERROR: i64 = -32700;
const JSONRPC_INVALID_REQUEST: i64 = -32600;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineReportTurnState {
    Pending,
    Open,
    Staged,
    Committed,
    Discarded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineReportMcpConfig {
    pub capability_enabled: bool,
    pub block_id_prefix: String,
    pub max_validation_retries: usize,
    pub class_b_enabled: bool,
}

impl Default for InlineReportMcpConfig {
    fn default() -> Self {
        Self {
            capability_enabled: false,
            block_id_prefix: DEFAULT_STAGED_BLOCK_ID_PREFIX.to_string(),
            max_validation_retries: MAX_INLINE_REPORT_VALIDATION_RETRIES,
            class_b_enabled: !crate::mcp_schema_compat::is_class_b_off(),
        }
    }
}

struct StagedReport {
    digest: [u8; 32],
    compiled: CompiledInlineReport,
}

struct TurnInner {
    state: InlineReportTurnState,
    failed_attempts: usize,
    staged: Option<StagedReport>,
}

struct InlineReportShared {
    token: String,
    port: u16,
    config: InlineReportMcpConfig,
    inner: Mutex<TurnInner>,
}

#[derive(Clone)]
pub struct InlineReportTurnGate(Arc<InlineReportShared>);

impl InlineReportTurnGate {
    pub fn open(&self) {
        self.0.open();
    }

    pub fn close(&self) {
        self.0.discard();
    }

    pub fn discard(&self) {
        self.0.discard();
    }

    pub fn commit(&self) -> Option<CompiledInlineReport> {
        self.0.commit()
    }

    pub fn state(&self) -> InlineReportTurnState {
        self.0.state()
    }

    pub fn failed_attempts(&self) -> usize {
        self.0.failed_attempts()
    }

    pub fn staged_blocks(&self) -> Option<Vec<CompiledInlineReportBlock>> {
        self.0.staged_blocks()
    }

    pub fn staged_report(&self) -> Option<CompiledInlineReport> {
        self.0.staged_report()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct InlineReportMcpAttachment {
    pub url: String,
    pub token: String,
    pub server_name: String,
    pub token_env_var: String,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
}

impl std::fmt::Debug for InlineReportMcpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InlineReportMcpAttachment")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("server_name", &self.server_name)
            .field("token_env_var", &self.token_env_var)
            .field("allowed_tool_names", &self.allowed_tool_names)
            .field("mcp_config_path", &self.mcp_config_path)
            .finish()
    }
}

impl InlineReportMcpAttachment {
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

pub struct ActiveInlineReportMcp {
    pub attachment: InlineReportMcpAttachment,
    server: InlineReportMcpServer,
    _claude_config_guard: Option<TempMcpConfigFile>,
}

impl Drop for ActiveInlineReportMcp {
    fn drop(&mut self) {
        self.server.discard();
    }
}

impl ActiveInlineReportMcp {
    pub fn commit(self) -> Option<CompiledInlineReport> {
        self.server.commit()
    }

    pub fn discard(self) {
        self.server.discard();
    }

    pub fn state(&self) -> InlineReportTurnState {
        self.server.state()
    }

    pub fn turn_gate(&self) -> InlineReportTurnGate {
        self.server.turn_gate()
    }
}

pub fn is_proactive_enabled() -> bool {
    !crate::mcp_schema_compat::is_class_b_off()
}

pub fn cleanup_stale_inline_report_mcp_files(data_dir: &Path) -> usize {
    crate::mcp_http::cleanup_stale_tmp_mcp_files_with_prefix(
        data_dir,
        INLINE_REPORT_MCP_FILE_PREFIX,
    )
}

pub async fn maybe_prepare_session_inline_report_mcp(
    data_dir: &Path,
    capability_enabled: bool,
    write_mcp_config_file: bool,
    block_id_prefix: Option<&str>,
) -> Option<ActiveInlineReportMcp> {
    if !capability_enabled || crate::mcp_schema_compat::is_class_b_off() {
        return None;
    }
    let config = InlineReportMcpConfig {
        capability_enabled: true,
        block_id_prefix: block_id_prefix
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_STAGED_BLOCK_ID_PREFIX)
            .to_string(),
        max_validation_retries: MAX_INLINE_REPORT_VALIDATION_RETRIES,
        class_b_enabled: true,
    };
    let server = InlineReportMcpServer::start_with_config(config)
        .await
        .ok()?;
    let claude_config_guard = if write_mcp_config_file {
        let tmp_dir = data_dir.join("tmp");
        match server.write_claude_mcp_config(&tmp_dir) {
            Ok(guard) => Some(guard),
            Err(_) => {
                server.discard();
                return None;
            }
        }
    } else {
        None
    };
    let mcp_config_path = claude_config_guard
        .as_ref()
        .map(|guard| guard.path().to_path_buf());
    server.open();
    let attachment = InlineReportMcpAttachment {
        url: server.url(),
        token: server.token().to_string(),
        server_name: INLINE_REPORT_MCP_SERVER_NAME.to_string(),
        token_env_var: INLINE_REPORT_TOKEN_ENV_VAR.to_string(),
        allowed_tool_names: INLINE_REPORT_MCP_TOOLS
            .iter()
            .map(|name| (*name).to_string())
            .collect(),
        mcp_config_path,
    };
    Some(ActiveInlineReportMcp {
        attachment,
        server,
        _claude_config_guard: claude_config_guard,
    })
}

pub struct InlineReportMcpServer {
    shared: Arc<InlineReportShared>,
    accept_task: JoinHandle<()>,
}

impl Drop for InlineReportMcpServer {
    fn drop(&mut self) {
        self.shared.discard();
        self.accept_task.abort();
    }
}

impl InlineReportMcpServer {
    pub async fn start() -> std::io::Result<Self> {
        Self::start_with_config(InlineReportMcpConfig::default()).await
    }

    pub async fn start_with_config(config: InlineReportMcpConfig) -> std::io::Result<Self> {
        let token = random_bearer_token()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(InlineReportShared {
            token,
            port,
            config,
            inner: Mutex::new(TurnInner {
                state: InlineReportTurnState::Pending,
                failed_attempts: 0,
                staged: None,
            }),
        });
        let accept_task = tokio::spawn(accept_connections(
            listener,
            Arc::clone(&shared),
            handle_http_request,
        ));
        Ok(Self {
            shared,
            accept_task,
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}{MCP_PATH}", self.shared.port)
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn token(&self) -> &str {
        &self.shared.token
    }

    pub fn open(&self) {
        self.shared.open();
    }

    pub fn close(&self) {
        self.shared.discard();
    }

    pub fn discard(&self) {
        self.shared.discard();
    }

    pub fn commit(&self) -> Option<CompiledInlineReport> {
        self.shared.commit()
    }

    pub fn state(&self) -> InlineReportTurnState {
        self.shared.state()
    }

    pub fn failed_attempts(&self) -> usize {
        self.shared.failed_attempts()
    }

    pub fn staged_blocks(&self) -> Option<Vec<CompiledInlineReportBlock>> {
        self.shared.staged_blocks()
    }

    pub fn staged_report(&self) -> Option<CompiledInlineReport> {
        self.shared.staged_report()
    }

    pub fn turn_gate(&self) -> InlineReportTurnGate {
        InlineReportTurnGate(Arc::clone(&self.shared))
    }

    pub fn write_claude_mcp_config(&self, dir: &Path) -> std::io::Result<TempMcpConfigFile> {
        TempMcpConfigFile::create_with_prefix(
            dir,
            INLINE_REPORT_MCP_FILE_PREFIX,
            INLINE_REPORT_MCP_SERVER_NAME,
            &self.url(),
            self.token(),
        )
    }

    pub fn acp_server_entry(&self) -> Value {
        json!({
            "type": "http",
            "name": INLINE_REPORT_MCP_SERVER_NAME,
            "url": self.url(),
            "headers": [
                { "name": "Authorization", "value": format!("Bearer {}", self.shared.token) }
            ],
        })
    }
}

pub fn af_redact_detects_secret(text: &str) -> bool {
    match af_redact::inspect_text_clean(text) {
        Ok(()) => false,
        Err(af_redact::SecretVerdict::Indeterminate {
            reason: "json_parse_error",
        }) => af_redact::inspect_plain_text_clean(text).is_err(),
        Err(_) => true,
    }
}

pub fn render_report_tool_description_neutral() -> &'static str {
    "Render a compact, read-only structured report card in the current conversation from measured or user-provided values. Never use this tool for approval, permission, installation, billing authority, gate results, or execution controls."
}

pub fn render_report_tool_description() -> &'static str {
    "Render a compact, read-only report directly in the current conversation. Use this proactively when the user asks for a status update, progress, performance comparison, benchmark, statistics, or a comparison that benefits from visual presentation. Use measured or user-provided values only. Finish gathering the data before invoking this tool. Use KPIs for key numbers, comparison bars for values with the same unit, progress for known current and total counts, and tables for exact details. Call once per answer. Omit unnecessary sections. After success, give a short conclusion without repeating the entire report. Never use this tool for approval, permission, installation, billing authority, gate results, or execution controls."
}

pub fn render_report_input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "version": {
                "type": "integer",
                "const": INLINE_REPORT_VERSION,
                "description": "Report input schema version (must be 1).",
            },
            "title": {
                "type": "string",
                "minLength": 1,
                "maxLength": INLINE_REPORT_MAX_TITLE_CHARS,
                "description": "Short plain-text report title.",
            },
            "source": {
                "type": "string",
                "minLength": 1,
                "maxLength": INLINE_REPORT_MAX_SOURCE_CHARS,
                "description": "Plain-text description of where the data came from.",
            },
            "asOf": {
                "type": "string",
                "minLength": 1,
                "maxLength": INLINE_REPORT_MAX_AS_OF_CHARS,
                "description": "Optional RFC 3339 measurement timestamp.",
            },
            "kpis": {
                "type": "array",
                "minItems": 1,
                "maxItems": INLINE_REPORT_MAX_KPIS,
                "items": {
                    "type": "object",
                    "properties": {
                        "label": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": INLINE_REPORT_MAX_LABEL_CHARS,
                        },
                        "value": {
                            "type": "number",
                            "minimum": -INLINE_REPORT_MAX_NUMBER,
                            "maximum": INLINE_REPORT_MAX_NUMBER,
                        },
                        "unit": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": INLINE_REPORT_MAX_UNIT_CHARS,
                        },
                        "baseline": {
                            "type": "number",
                            "minimum": -INLINE_REPORT_MAX_NUMBER,
                            "maximum": INLINE_REPORT_MAX_NUMBER,
                        },
                    },
                    "required": ["label", "value", "unit"],
                    "additionalProperties": false,
                },
            },
            "comparison": {
                "type": "object",
                "properties": {
                    "title": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": INLINE_REPORT_MAX_TITLE_CHARS,
                    },
                    "unit": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": INLINE_REPORT_MAX_UNIT_CHARS,
                    },
                    "items": {
                        "type": "array",
                        "minItems": INLINE_REPORT_MIN_COMPARISON_ITEMS,
                        "maxItems": INLINE_REPORT_MAX_COMPARISON_ITEMS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "label": {
                                    "type": "string",
                                    "minLength": 1,
                                    "maxLength": INLINE_REPORT_MAX_LABEL_CHARS,
                                },
                                "value": {
                                    "type": "number",
                                    "minimum": 0,
                                    "maximum": INLINE_REPORT_MAX_NUMBER,
                                },
                            },
                            "required": ["label", "value"],
                            "additionalProperties": false,
                        },
                    },
                },
                "required": ["title", "unit", "items"],
                "additionalProperties": false,
            },
            "progress": {
                "type": "array",
                "minItems": 1,
                "maxItems": INLINE_REPORT_MAX_PROGRESS_ITEMS,
                "items": {
                    "type": "object",
                    "properties": {
                        "label": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": INLINE_REPORT_MAX_LABEL_CHARS,
                        },
                        "current": {
                            "type": "integer",
                            "minimum": 0,
                            "maximum": INLINE_REPORT_MAX_PROGRESS_VALUE,
                        },
                        "total": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": INLINE_REPORT_MAX_PROGRESS_VALUE,
                        },
                    },
                    "required": ["label", "current", "total"],
                    "additionalProperties": false,
                },
            },
            "table": {
                "type": "object",
                "properties": {
                    "columns": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": INLINE_REPORT_MAX_TABLE_COLUMNS,
                        "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": INLINE_REPORT_MAX_COLUMN_CHARS,
                        },
                    },
                    "rows": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": INLINE_REPORT_MAX_TABLE_ROWS,
                        "items": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": INLINE_REPORT_MAX_TABLE_COLUMNS,
                            "items": {
                                "type": "string",
                                "maxLength": INLINE_REPORT_MAX_CELL_CHARS,
                            },
                        },
                    },
                },
                "required": ["columns", "rows"],
                "additionalProperties": false,
            },
        },
        "required": ["version", "title", "source"],
        "additionalProperties": false,
    })
}

pub fn render_report_output_schema() -> Value {
    envelope_output_schema(
        INLINE_REPORT_SCHEMA,
        json!({
            "type": "object",
            "properties": {
                "state": { "type": "string", "const": "staged" },
                "sectionCount": { "type": "integer", "minimum": 1, "maximum": 4 },
            },
            "required": ["state", "sectionCount"],
            "additionalProperties": false,
        }),
    )
}

pub fn render_report_tool_definition() -> Value {
    render_report_tool_definition_with_class_b(!crate::mcp_schema_compat::is_class_b_off())
}

pub fn render_report_tool_definition_with_class_b(class_b_enabled: bool) -> Value {
    let description = if class_b_enabled {
        render_report_tool_description()
    } else {
        render_report_tool_description_neutral()
    };
    json!({
        "name": MCP_TOOL_RENDER_REPORT,
        "description": description,
        "inputSchema": render_report_input_schema(),
        "outputSchema": render_report_output_schema(),
        "annotations": ToolAnnotations::local_write(true).to_json(),
    })
}

impl InlineReportShared {
    fn open(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if inner.state == InlineReportTurnState::Pending {
            inner.state = InlineReportTurnState::Open;
        }
    }

    fn discard(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if matches!(
            inner.state,
            InlineReportTurnState::Pending
                | InlineReportTurnState::Open
                | InlineReportTurnState::Staged
        ) {
            inner.state = InlineReportTurnState::Discarded;
            inner.staged = None;
        }
    }

    fn commit(&self) -> Option<CompiledInlineReport> {
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        match inner.state {
            InlineReportTurnState::Staged => {
                inner.state = InlineReportTurnState::Committed;
                inner.staged.take().map(|staged| staged.compiled)
            }
            InlineReportTurnState::Pending | InlineReportTurnState::Open => {
                inner.state = InlineReportTurnState::Discarded;
                inner.staged = None;
                None
            }
            InlineReportTurnState::Committed | InlineReportTurnState::Discarded => None,
        }
    }

    fn state(&self) -> InlineReportTurnState {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .state
    }

    fn failed_attempts(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .failed_attempts
    }

    fn staged_blocks(&self) -> Option<Vec<CompiledInlineReportBlock>> {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .staged
            .as_ref()
            .map(|staged| staged.compiled.blocks.clone())
    }

    fn staged_report(&self) -> Option<CompiledInlineReport> {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .staged
            .as_ref()
            .map(|staged| staged.compiled.clone())
    }

    fn respond(&self, body: &[u8]) -> McpResponse {
        if body.len() > MAX_REQUEST_BODY_BYTES {
            return status_response(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let Ok(raw_text) = std::str::from_utf8(body) else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(Value::Null, JSONRPC_PARSE_ERROR, "Parse error"),
            );
        };
        let parsed_msg = match parse_raw_jsonrpc_request(raw_text) {
            Ok(msg) => msg,
            Err(JsonRpcParseFailure::ParseError) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &rpc_error(Value::Null, JSONRPC_PARSE_ERROR, "Parse error"),
                );
            }
            Err(JsonRpcParseFailure::InvalidRequest) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &rpc_error(
                        Value::Null,
                        JSONRPC_INVALID_REQUEST,
                        "Expected one JSON-RPC 2.0 message",
                    ),
                );
            }
        };
        let Some(id) = parsed_msg.id else {
            return status_response(StatusCode::ACCEPTED);
        };
        let reply = match self.dispatch(&parsed_msg.method, parsed_msg.params_raw) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => rpc_error(id, code, &message),
        };
        json_response(StatusCode::OK, &reply)
    }

    fn dispatch(&self, method: &str, params_raw: Option<&str>) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.initialize_result(params_raw)),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let state = self.state();
                let tools = if !self.config.capability_enabled
                    || matches!(
                        state,
                        InlineReportTurnState::Committed | InlineReportTurnState::Discarded
                    ) {
                    Vec::new()
                } else {
                    vec![render_report_tool_definition_with_class_b(
                        self.config.class_b_enabled,
                    )]
                };
                Ok(json!({ "tools": tools }))
            }
            "tools/call" => self.call_tool(params_raw),
            other => {
                let _ = other;
                Err((JSONRPC_METHOD_NOT_FOUND, "Method not found".to_string()))
            }
        }
    }

    fn initialize_result(&self, params_raw: Option<&str>) -> Value {
        let requested = params_raw
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|val| {
                val.get("protocolVersion")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            });
        let version = requested
            .as_deref()
            .filter(|v| PROTOCOL_VERSIONS.contains(v))
            .unwrap_or(LATEST_PROTOCOL_VERSION);
        json!({
            "protocolVersion": version,
            "capabilities": {
                "tools": { "listChanged": false },
            },
            "serverInfo": {
                "name": INLINE_REPORT_MCP_SERVER_NAME,
                "title": "Nara inline visual report",
                "version": env!("CARGO_PKG_VERSION"),
            },
        })
    }

    fn call_tool(&self, params_raw: Option<&str>) -> Result<Value, (i64, String)> {
        let Some(raw) = params_raw else {
            return Err((
                JSONRPC_INVALID_PARAMS,
                "Missing tools/call params object".to_string(),
            ));
        };
        let fields = match extract_object_fields(raw, 0) {
            Ok(Some(fields)) => fields,
            Ok(None) | Err(()) => {
                return Err((
                    JSONRPC_INVALID_REQUEST,
                    "Expected valid JSON-RPC params object".to_string(),
                ));
            }
        };
        let mut tool_name: Option<String> = None;
        let mut arguments_raw: Option<&str> = None;
        for (key, (start, end)) in fields {
            match key.as_str() {
                "name" => {
                    let parsed =
                        serde_json::from_str::<String>(&raw[start..end]).map_err(|_| {
                            (
                                JSONRPC_INVALID_PARAMS,
                                "Tool name must be a string".to_string(),
                            )
                        })?;
                    tool_name = Some(parsed);
                }
                "arguments" => {
                    arguments_raw = Some(&raw[start..end]);
                }
                _ => {}
            }
        }
        let name = tool_name.unwrap_or_default();
        if name != MCP_TOOL_RENDER_REPORT {
            return Err((JSONRPC_INVALID_PARAMS, "Unknown tool".to_string()));
        }
        Ok(self.handle_render_report(arguments_raw))
    }

    fn handle_render_report(&self, arguments_raw: Option<&str>) -> Value {
        if !self.config.capability_enabled {
            return report_err_result(
                InlineReportErrorCode::CapabilityUnavailable,
                "inline reports capability is unavailable",
            );
        }

        let initial_state = {
            let inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
            if !matches!(
                inner.state,
                InlineReportTurnState::Open | InlineReportTurnState::Staged
            ) {
                return report_err_result(
                    InlineReportErrorCode::TurnClosed,
                    "turn is not open for inline report calls",
                );
            }
            (inner.state, inner.failed_attempts)
        };

        if let Some(raw_args) = arguments_raw
            && inline_report_compact_json_bytes(raw_args) > INLINE_REPORT_MAX_INPUT_BYTES
        {
            return self.record_validation_failure(
                initial_state.0,
                InlineReportError::new(
                    InlineReportErrorCode::ReportTooLarge,
                    "inline report input exceeds 16 KiB limit",
                ),
                false,
            );
        }

        let max_failed_attempts = self.config.max_validation_retries.saturating_add(1);
        if initial_state.0 == InlineReportTurnState::Open && initial_state.1 >= max_failed_attempts
        {
            return report_err_result(
                InlineReportErrorCode::ReportRetryLimitExceeded,
                "inline report retry limit exceeded for this turn",
            );
        }

        let Some(raw_args) = arguments_raw else {
            return self.record_validation_failure(
                initial_state.0,
                InlineReportError::new(
                    InlineReportErrorCode::InvalidReport,
                    "render_report arguments object is required",
                ),
                true,
            );
        };

        let compiled = match compile_inline_report_json_with_secret_check(
            raw_args,
            &self.config.block_id_prefix,
            af_redact_detects_secret,
        ) {
            Ok(compiled) => compiled,
            Err(err) => {
                if initial_state.0 == InlineReportTurnState::Staged
                    && matches!(
                        err.code,
                        InlineReportErrorCode::ReportCompileFailed
                            | InlineReportErrorCode::ReportTooLarge
                    )
                {
                    return report_err_result(
                        InlineReportErrorCode::ReportAlreadyStaged,
                        "a different inline report is already staged for this turn",
                    );
                }
                return self.record_validation_failure(initial_state.0, err, true);
            }
        };

        let digest = match canonical_report_digest(&compiled) {
            Ok(digest) => digest,
            Err(err) => {
                if initial_state.0 == InlineReportTurnState::Staged {
                    return report_err_result(
                        InlineReportErrorCode::ReportAlreadyStaged,
                        "a different inline report is already staged for this turn",
                    );
                }
                return self.record_validation_failure(initial_state.0, err, true);
            }
        };

        let section_count = compiled.section_count;
        let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        match inner.state {
            InlineReportTurnState::Staged => {
                if let Some(existing) = &inner.staged {
                    if existing.digest == digest {
                        return report_ok_result(existing.compiled.section_count);
                    }
                    return report_err_result(
                        InlineReportErrorCode::ReportAlreadyStaged,
                        "a different inline report is already staged for this turn",
                    );
                }
                report_err_result(
                    InlineReportErrorCode::TurnClosed,
                    "turn is not open for inline report calls",
                )
            }
            InlineReportTurnState::Open => {
                if inner.failed_attempts >= max_failed_attempts {
                    return report_err_result(
                        InlineReportErrorCode::ReportRetryLimitExceeded,
                        "inline report retry limit exceeded for this turn",
                    );
                }
                inner.staged = Some(StagedReport { digest, compiled });
                inner.state = InlineReportTurnState::Staged;
                report_ok_result(section_count)
            }
            InlineReportTurnState::Pending
            | InlineReportTurnState::Committed
            | InlineReportTurnState::Discarded => report_err_result(
                InlineReportErrorCode::TurnClosed,
                "turn is not open for inline report calls",
            ),
        }
    }

    fn record_validation_failure(
        &self,
        observed_state: InlineReportTurnState,
        err: InlineReportError,
        enforce_retry_cap: bool,
    ) -> Value {
        if observed_state == InlineReportTurnState::Open {
            let max_failed_attempts = self.config.max_validation_retries.saturating_add(1);
            let mut inner = self.inner.lock().unwrap_or_else(|err| err.into_inner());
            if inner.state == InlineReportTurnState::Open {
                if enforce_retry_cap && inner.failed_attempts >= max_failed_attempts {
                    return report_err_result(
                        InlineReportErrorCode::ReportRetryLimitExceeded,
                        "inline report retry limit exceeded for this turn",
                    );
                }
                inner.failed_attempts = inner.failed_attempts.saturating_add(1);
            } else if inner.state != InlineReportTurnState::Staged {
                return report_err_result(
                    InlineReportErrorCode::TurnClosed,
                    "turn is not open for inline report calls",
                );
            }
        }
        report_err_result(err.code, &err.message)
    }
}

fn report_ok_result(section_count: usize) -> Value {
    ok_tool_call_result(
        INLINE_REPORT_SCHEMA,
        json!({
            "state": "staged",
            "sectionCount": section_count,
        }),
    )
}

fn report_err_result(code: InlineReportErrorCode, message: &str) -> Value {
    err_tool_call_result(INLINE_REPORT_SCHEMA, code.as_str(), message)
}

fn canonical_report_digest(compiled: &CompiledInlineReport) -> Result<[u8; 32], InlineReportError> {
    let blocks = compiled.to_genui_blocks_value()?;
    let payload = canonicalize_value(json!({
        "title": compiled.title,
        "source": compiled.source,
        "asOf": compiled.as_of,
        "sectionCount": compiled.section_count,
        "blocks": blocks,
    }));
    let bytes = serde_json::to_vec(&payload).map_err(|_| {
        InlineReportError::new(
            InlineReportErrorCode::ReportCompileFailed,
            "failed to canonicalize compiled inline report",
        )
    })?;
    let hash = Sha256::digest(&bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&hash);
    Ok(out)
}

fn canonicalize_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (key, val) in map {
                sorted.insert(key, canonicalize_value(val));
            }
            let mut out = Map::with_capacity(sorted.len());
            for (key, val) in sorted {
                out.insert(key, val);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_value).collect()),
        other => other,
    }
}

async fn handle_http_request(
    request: Request<Incoming>,
    shared: Arc<InlineReportShared>,
) -> Result<McpResponse, Infallible> {
    let responder = Arc::clone(&shared);
    handle_mcp_request(
        request,
        shared.port,
        &shared.token,
        |body: Bytes| async move { responder.respond(&body) },
    )
    .await
}

fn json_response(status: StatusCode, body: &Value) -> McpResponse {
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    response
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

fn random_bearer_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

enum JsonRpcParseFailure {
    ParseError,
    InvalidRequest,
}

struct ParsedJsonRpcRequest<'a> {
    id: Option<Value>,
    method: String,
    params_raw: Option<&'a str>,
}

fn parse_raw_jsonrpc_request(raw: &str) -> Result<ParsedJsonRpcRequest<'_>, JsonRpcParseFailure> {
    if serde_json::from_str::<serde::de::IgnoredAny>(raw).is_err() {
        return Err(JsonRpcParseFailure::ParseError);
    }
    let trimmed_start = skip_ws(raw.as_bytes(), 0);
    if trimmed_start >= raw.len() {
        return Err(JsonRpcParseFailure::ParseError);
    }
    let Some((fields, end)) = extract_object_fields_with_end(raw, trimmed_start)
        .map_err(|_| JsonRpcParseFailure::InvalidRequest)?
    else {
        return Err(JsonRpcParseFailure::InvalidRequest);
    };
    if skip_ws(raw.as_bytes(), end) != raw.len() {
        return Err(JsonRpcParseFailure::ParseError);
    }

    let mut jsonrpc_ok = false;
    let mut method: Option<String> = None;
    let mut id: Option<Value> = None;
    let mut has_id = false;
    let mut params_raw: Option<&str> = None;
    let mut has_result = false;
    let mut has_error = false;
    let mut result_span: Option<(usize, usize)> = None;
    let mut error_span: Option<(usize, usize)> = None;

    for (key, (start, val_end)) in fields {
        let slice = &raw[start..val_end];
        match key.as_str() {
            "jsonrpc" => {
                jsonrpc_ok =
                    serde_json::from_str::<String>(slice).is_ok_and(|version| version == "2.0");
            }
            "method" => {
                method = Some(
                    serde_json::from_str::<String>(slice)
                        .map_err(|_| JsonRpcParseFailure::InvalidRequest)?,
                );
            }
            "id" => {
                has_id = true;
                let parsed_id = serde_json::from_str::<Value>(slice)
                    .map_err(|_| JsonRpcParseFailure::ParseError)?;
                id = Some(parsed_id);
            }
            "params" => {
                let first = raw.as_bytes().get(start).copied();
                if first != Some(b'{') {
                    return Err(JsonRpcParseFailure::InvalidRequest);
                }
                params_raw = Some(slice);
            }
            "result" => {
                has_result = true;
                result_span = Some((start, val_end));
            }
            "error" => {
                has_error = true;
                error_span = Some((start, val_end));
            }
            _ => {}
        }
    }

    if !jsonrpc_ok {
        return Err(JsonRpcParseFailure::InvalidRequest);
    }

    let Some(method) = method else {
        let valid_response = match (has_result, has_error) {
            (true, false) => {
                let res_ok = result_span
                    .and_then(|(s, e)| serde_json::from_str::<Value>(&raw[s..e]).ok())
                    .is_some_and(|v| v.is_object());
                res_ok && id.as_ref().is_some_and(is_request_id)
            }
            (false, true) => {
                let err_ok = error_span
                    .and_then(|(s, e)| serde_json::from_str::<Value>(&raw[s..e]).ok())
                    .is_some_and(|v| {
                        v.as_object().is_some_and(|obj| {
                            obj.get("code").is_some_and(|c| c.is_i64() || c.is_u64())
                                && obj.get("message").is_some_and(Value::is_string)
                        })
                    });
                err_ok && id.as_ref().is_none_or(|v| v.is_null() || is_request_id(v))
            }
            _ => false,
        };
        if valid_response {
            return Ok(ParsedJsonRpcRequest {
                id: None,
                method: String::new(),
                params_raw: None,
            });
        }
        return Err(JsonRpcParseFailure::InvalidRequest);
    };

    if has_id && !id.as_ref().is_some_and(is_request_id) {
        return Err(JsonRpcParseFailure::InvalidRequest);
    }

    Ok(ParsedJsonRpcRequest {
        id: if has_id { id } else { None },
        method,
        params_raw,
    })
}

fn is_request_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn scan_string_end(bytes: &[u8], start: usize) -> Result<usize, ()> {
    if bytes.get(start) != Some(&b'"') {
        return Err(());
    }
    let mut i = start + 1;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            return Ok(i + 1);
        } else if b < 0x20 {
            return Err(());
        }
        i += 1;
    }
    Err(())
}

fn scan_value_end(bytes: &[u8], start: usize, depth: usize) -> Result<usize, ()> {
    if depth > MAX_JSONRPC_SCAN_DEPTH {
        return Err(());
    }
    let i = skip_ws(bytes, start);
    let Some(&first) = bytes.get(i) else {
        return Err(());
    };
    match first {
        b'"' => scan_string_end(bytes, i),
        b'{' => {
            let mut pos = skip_ws(bytes, i + 1);
            if bytes.get(pos) == Some(&b'}') {
                return Ok(pos + 1);
            }
            loop {
                let key_end = scan_string_end(bytes, pos)?;
                pos = skip_ws(bytes, key_end);
                if bytes.get(pos) != Some(&b':') {
                    return Err(());
                }
                pos = scan_value_end(bytes, pos + 1, depth + 1)?;
                pos = skip_ws(bytes, pos);
                match bytes.get(pos) {
                    Some(&b',') => pos = skip_ws(bytes, pos + 1),
                    Some(&b'}') => return Ok(pos + 1),
                    _ => return Err(()),
                }
            }
        }
        b'[' => {
            let mut pos = skip_ws(bytes, i + 1);
            if bytes.get(pos) == Some(&b']') {
                return Ok(pos + 1);
            }
            loop {
                pos = scan_value_end(bytes, pos, depth + 1)?;
                pos = skip_ws(bytes, pos);
                match bytes.get(pos) {
                    Some(&b',') => pos = skip_ws(bytes, pos + 1),
                    Some(&b']') => return Ok(pos + 1),
                    _ => return Err(()),
                }
            }
        }
        _ => {
            let mut pos = i;
            while pos < bytes.len()
                && !matches!(
                    bytes[pos],
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                pos += 1;
            }
            if pos == i {
                return Err(());
            }
            Ok(pos)
        }
    }
}

type JsonObjectField = (String, (usize, usize));

fn extract_object_fields(raw: &str, start: usize) -> Result<Option<Vec<JsonObjectField>>, ()> {
    let bytes = raw.as_bytes();
    let open = skip_ws(bytes, start);
    let Some((fields, end)) = extract_object_fields_with_end(raw, open)? else {
        return Ok(None);
    };
    if skip_ws(bytes, end) != raw.len() {
        return Err(());
    }
    Ok(Some(fields))
}

fn extract_object_fields_with_end(
    raw: &str,
    open: usize,
) -> Result<Option<(Vec<JsonObjectField>, usize)>, ()> {
    let bytes = raw.as_bytes();
    if bytes.get(open) != Some(&b'{') {
        return Ok(None);
    }
    let mut pos = skip_ws(bytes, open + 1);
    let mut fields = Vec::new();
    let mut seen = HashSet::new();
    if bytes.get(pos) == Some(&b'}') {
        return Ok(Some((fields, pos + 1)));
    }
    loop {
        let key_end = scan_string_end(bytes, pos)?;
        let key = serde_json::from_str::<String>(&raw[pos..key_end]).map_err(|_| ())?;
        if !seen.insert(key.clone()) {
            return Err(());
        }
        pos = skip_ws(bytes, key_end);
        if bytes.get(pos) != Some(&b':') {
            return Err(());
        }
        let val_start = skip_ws(bytes, pos + 1);
        let val_end = scan_value_end(bytes, val_start, 1)?;
        fields.push((key, (val_start, val_end)));
        pos = skip_ws(bytes, val_end);
        match bytes.get(pos) {
            Some(&b',') => pos = skip_ws(bytes, pos + 1),
            Some(&b'}') => return Ok(Some((fields, pos + 1))),
            _ => return Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use http::header::{AUTHORIZATION, HOST, ORIGIN};
    use http::{Method, Request};
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpStream;

    use super::*;
    use crate::mcp_contract::{
        validate_codemode_tool_descriptor, validate_tool_call_result_envelope,
    };

    fn fixture_json(name: &str) -> Value {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("design/fixtures/inline-reports/v1")
            .join(name);
        let text = fs::read_to_string(&path).expect("fixture must exist");
        serde_json::from_str(&text).expect("fixture must be valid JSON")
    }

    async fn send_raw_http(
        port: u16,
        method: Method,
        path: &str,
        host: &str,
        origin: Option<&str>,
        token: Option<&str>,
        body: Vec<u8>,
    ) -> (StatusCode, Vec<u8>) {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("connect loopback mcp");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("http1 handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, host)
            .header(CONTENT_TYPE, "application/json");
        if let Some(orig) = origin {
            builder = builder.header(ORIGIN, orig);
        }
        if let Some(tok) = token {
            builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
        }
        let req = builder
            .body(Full::new(Bytes::from(body)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        (status, bytes.to_vec())
    }

    async fn post_rpc_raw(server: &InlineReportMcpServer, raw_json: &str) -> (StatusCode, Value) {
        let host = format!("127.0.0.1:{}", server.port());
        let (status, bytes) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            &host,
            None,
            Some(server.token()),
            raw_json.as_bytes().to_vec(),
        )
        .await;
        let parsed = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("rpc response must be valid JSON")
        };
        (status, parsed)
    }

    async fn call_render_report(server: &InlineReportMcpServer, args: &Value) -> Value {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": MCP_TOOL_RENDER_REPORT,
                "arguments": args,
            },
        });
        let (status, resp) = post_rpc_raw(server, &serde_json::to_string(&payload).unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        resp["result"].clone()
    }

    async fn start_enabled_server() -> InlineReportMcpServer {
        InlineReportMcpServer::start_with_config(InlineReportMcpConfig {
            capability_enabled: true,
            ..InlineReportMcpConfig::default()
        })
        .await
        .expect("start enabled server")
    }

    fn simple_valid_report(title: &str) -> Value {
        json!({
            "version": 1,
            "title": title,
            "source": "회귀 시험 측정",
            "kpis": [
                {
                    "label": "응답 시간",
                    "value": 80,
                    "unit": "ms",
                    "baseline": 120,
                }
            ],
        })
    }

    #[tokio::test]
    async fn tool_descriptor_and_tools_list_match_strict_contract() {
        let descriptor = render_report_tool_definition();
        validate_codemode_tool_descriptor(&descriptor, "render_report")
            .expect("render_report descriptor must pass strict Code Mode meta-schema");
        assert_eq!(descriptor["annotations"]["readOnlyHint"], json!(false));
        assert_eq!(descriptor["annotations"]["destructiveHint"], json!(false));
        assert_eq!(descriptor["annotations"]["idempotentHint"], json!(true));
        assert_eq!(descriptor["annotations"]["openWorldHint"], json!(false));

        let server = start_enabled_server().await;
        server.open();

        let (init_status, init_resp) = post_rpc_raw(
            &server,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
        )
        .await;
        assert_eq!(init_status, StatusCode::OK);
        assert_eq!(
            init_resp["result"]["serverInfo"]["name"],
            json!(INLINE_REPORT_MCP_SERVER_NAME)
        );
        assert_eq!(init_resp["result"]["protocolVersion"], json!("2025-11-25"));

        let (notif_status, notif_resp) = post_rpc_raw(
            &server,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        )
        .await;
        assert_eq!(notif_status, StatusCode::ACCEPTED);
        assert!(notif_resp.is_null());

        let (list_status, list_resp) =
            post_rpc_raw(&server, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).await;
        assert_eq!(list_status, StatusCode::OK);
        let tools = list_resp["result"]["tools"]
            .as_array()
            .expect("tools array");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], json!(MCP_TOOL_RENDER_REPORT));

        server.discard();
        let (closed_status, closed_resp) =
            post_rpc_raw(&server, r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).await;
        assert_eq!(closed_status, StatusCode::OK);
        assert_eq!(closed_resp["result"]["tools"], json!([]));
    }

    #[tokio::test]
    async fn fixtures_01_through_04_stage_and_compile_identically() {
        let output_schema = render_report_output_schema();
        for name in [
            "01-complete-report.json",
            "02-zero-values.json",
            "03-progress-boundaries.json",
            "04-table-limits.json",
        ] {
            let fixture = fixture_json(name);
            let wire_id = fixture["wire"]["id"].as_str().expect("wire.id");
            let server = InlineReportMcpServer::start_with_config(InlineReportMcpConfig {
                capability_enabled: true,
                block_id_prefix: wire_id.to_string(),
                max_validation_retries: MAX_INLINE_REPORT_VALIDATION_RETRIES,
                ..InlineReportMcpConfig::default()
            })
            .await
            .expect("start server");
            server.open();

            let result = call_render_report(&server, &fixture["input"]).await;
            validate_tool_call_result_envelope(&result, &output_schema, name)
                .expect("tool result must validate against outputSchema");
            assert_eq!(result["isError"], json!(false), "{name}: {result}");
            assert_eq!(
                result["structuredContent"], fixture["mcpResponse"],
                "{name} mcpResponse mismatch"
            );
            assert_eq!(server.state(), InlineReportTurnState::Staged);

            let compiled = server.commit().expect("staged report must commit once");
            assert_eq!(server.state(), InlineReportTurnState::Committed);
            assert!(server.commit().is_none());
            let actual_blocks = compiled.to_genui_blocks_value().expect("blocks JSON");
            assert_eq!(
                actual_blocks, fixture["wire"]["genuiBlocks"],
                "{name} compiled genuiBlocks mismatch"
            );

            let post_commit = call_render_report(&server, &fixture["input"]).await;
            assert_eq!(post_commit["isError"], json!(true));
            assert_eq!(
                post_commit["structuredContent"]["error"]["code"],
                json!("turn_closed")
            );
        }
    }

    #[tokio::test]
    async fn fixture_05_and_06_and_af_redact_reject_without_secret_echo() {
        let output_schema = render_report_output_schema();
        let f5 = fixture_json("05-hostile-input.json");
        for case in f5["cases"].as_array().expect("cases") {
            let case_id = case["caseId"].as_str().expect("caseId");
            let expected_ok = case["expectedOk"].as_bool().expect("expectedOk");
            let server = start_enabled_server().await;
            server.open();

            let result = call_render_report(&server, &case["input"]).await;
            validate_tool_call_result_envelope(&result, &output_schema, case_id)
                .expect("envelope valid");
            if expected_ok {
                assert_eq!(result["isError"], json!(false), "{case_id}: {result}");
                assert_eq!(server.state(), InlineReportTurnState::Staged);
                assert_eq!(server.staged_blocks().expect("staged").len(), 1);
            } else {
                let expected_code = case["expectedErrorCode"].as_str().expect("code");
                assert_eq!(result["isError"], json!(true), "{case_id}: {result}");
                assert_eq!(
                    result["structuredContent"]["error"]["code"],
                    json!(expected_code),
                    "{case_id}: {result}"
                );
                assert!(server.staged_blocks().is_none(), "{case_id} stored blocks");
                let body_str = serde_json::to_string(&result).unwrap();
                assert!(
                    !body_str.contains("fixture-dummy-token-0000"),
                    "{case_id} echoed bearer token"
                );
                assert!(
                    !body_str.contains("fixture-dummy-password-0000"),
                    "{case_id} echoed password"
                );
            }
        }

        let extra_hostiles = [
            (
                "sk-ant-api03-SUPERSECRETKEY999888777",
                "sensitive_content",
                json!({
                    "version": 1,
                    "title": "키 유출 시험",
                    "source": "sk-ant-api03-SUPERSECRETKEY999888777",
                    "kpis": [{ "label": "값", "value": 1, "unit": "건" }],
                }),
            ),
            (
                "ghp_SUPERSECRETGITHUBTOKEN1234567890",
                "sensitive_content",
                json!({
                    "version": 1,
                    "title": "깃허브 토큰 시험",
                    "source": "로그 요약",
                    "table": {
                        "columns": ["항목", "메모"],
                        "rows": [["토큰", "ghp_SUPERSECRETGITHUBTOKEN1234567890"]],
                    },
                }),
            ),
            (
                "data:text/html",
                "invalid_report",
                json!({
                    "version": 1,
                    "title": "HTML URI 시험",
                    "source": "data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==",
                    "kpis": [{ "label": "값", "value": 1, "unit": "건" }],
                }),
            ),
            (
                "official billing",
                "authority_mimicry",
                json!({
                    "version": 1,
                    "title": "Official Billing Summary",
                    "source": "내부 계산",
                    "kpis": [{ "label": "값", "value": 1, "unit": "USD" }],
                }),
            ),
            (
                "공식 비용",
                "authority_mimicry",
                json!({
                    "version": 1,
                    "title": "공식 비용 청구서",
                    "source": "내부 계산",
                    "kpis": [{ "label": "값", "value": 1, "unit": "원" }],
                }),
            ),
        ];
        for (secret_marker, expected_code, input) in extra_hostiles {
            let server = start_enabled_server().await;
            server.open();
            let result = call_render_report(&server, &input).await;
            assert_eq!(result["isError"], json!(true), "{secret_marker}: {result}");
            assert_eq!(
                result["structuredContent"]["error"]["code"],
                json!(expected_code),
                "{secret_marker}: {result}"
            );
            assert!(server.staged_blocks().is_none());
            let body_str = serde_json::to_string(&result).unwrap();
            assert!(
                !body_str.contains(secret_marker),
                "response echoed hostile marker {secret_marker}"
            );
        }

        let f6 = fixture_json("06-invalid-numbers.json");
        for case in f6["cases"].as_array().expect("cases") {
            let case_id = case["caseId"].as_str().expect("caseId");
            let expected_code = case["expectedErrorCode"].as_str().expect("code");
            let server = start_enabled_server().await;
            server.open();
            let result = call_render_report(&server, &case["input"]).await;
            assert_eq!(result["isError"], json!(true), "{case_id}: {result}");
            assert_eq!(
                result["structuredContent"]["error"]["code"],
                json!(expected_code),
                "{case_id}: {result}"
            );
            assert!(server.staged_blocks().is_none(), "{case_id} stored blocks");
        }
    }

    #[tokio::test]
    async fn af_redact_callback_catches_patterns_beyond_basic_prefix() {
        let server = start_enabled_server().await;
        server.open();
        let secret = "xoxb-123456789012-123456789012-abcdefghijklmnopqrstuvwx";
        assert!(af_redact_detects_secret(secret));
        let input = json!({
            "version": 1,
            "title": "메신저 키 시험",
            "source": format!("발견됨: {secret}"),
            "kpis": [{ "label": "값", "value": 1, "unit": "건" }],
        });
        let result = call_render_report(&server, &input).await;
        assert_eq!(result["isError"], json!(true));
        assert_eq!(
            result["structuredContent"]["error"]["code"],
            json!("sensitive_content")
        );
        assert!(server.staged_blocks().is_none());
        let serialized = serde_json::to_string(&result).unwrap();
        assert!(!serialized.contains(secret));
    }

    #[tokio::test]
    async fn duplicate_keys_in_raw_json_are_rejected_without_collapsing() {
        let server = start_enabled_server().await;
        server.open();

        let dup_arg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"render_report","arguments":{"version":1,"version":1,"title":"중복","source":"시험","kpis":[{"label":"값","value":1,"unit":"건"}]}}}"#;
        let (status, resp) = post_rpc_raw(&server, dup_arg).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(resp["result"]["isError"], json!(true));
        assert_eq!(
            resp["result"]["structuredContent"]["error"]["code"],
            json!("invalid_report")
        );
        assert!(server.staged_blocks().is_none());

        let dup_params = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"render_report","name":"other","arguments":{}}}"#;
        let (status, resp) = post_rpc_raw(&server, dup_params).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(resp["error"]["code"], json!(JSONRPC_INVALID_REQUEST));
    }

    #[tokio::test]
    async fn idempotent_replay_conflict_and_retry_limit_enforced() {
        let server = start_enabled_server().await;
        server.open();

        let first = simple_valid_report("첫 보고서");
        let r1 = call_render_report(&server, &first).await;
        assert_eq!(r1["isError"], json!(false));
        assert_eq!(r1["structuredContent"]["data"]["state"], json!("staged"));
        assert_eq!(r1["structuredContent"]["data"]["sectionCount"], json!(1));

        let reordered_raw = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"render_report","arguments":{"kpis":[{"unit":"ms","baseline":120,"value":80,"label":"응답 시간"}],"source":"회귀 시험 측정","title":"첫 보고서","version":1}}}"#;
        let (status, r2_rpc) = post_rpc_raw(&server, reordered_raw).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(r2_rpc["result"]["isError"], json!(false));
        assert_eq!(
            r2_rpc["result"]["structuredContent"],
            r1["structuredContent"]
        );

        let different = simple_valid_report("다른 보고서");
        let r3 = call_render_report(&server, &different).await;
        assert_eq!(r3["isError"], json!(true));
        assert_eq!(
            r3["structuredContent"]["error"]["code"],
            json!("report_already_staged")
        );
        assert_eq!(
            server.staged_report().expect("original stays staged").title,
            "첫 보고서"
        );

        let retry_ok_server = start_enabled_server().await;
        retry_ok_server.open();
        let bad_progress = json!({
            "version": 1,
            "title": "진행률 오류",
            "source": "시험",
            "progress": [{ "label": "항목", "current": 5, "total": 3 }],
        });
        let f1 = call_render_report(&retry_ok_server, &bad_progress).await;
        assert_eq!(
            f1["structuredContent"]["error"]["code"],
            json!("invalid_progress")
        );
        assert_eq!(retry_ok_server.failed_attempts(), 1);
        let ok_retry = call_render_report(&retry_ok_server, &first).await;
        assert_eq!(ok_retry["isError"], json!(false));
        assert_eq!(retry_ok_server.state(), InlineReportTurnState::Staged);

        let retry_exhausted = start_enabled_server().await;
        retry_exhausted.open();
        let f1 = call_render_report(&retry_exhausted, &bad_progress).await;
        assert_eq!(
            f1["structuredContent"]["error"]["code"],
            json!("invalid_progress")
        );
        let f2 = call_render_report(&retry_exhausted, &bad_progress).await;
        assert_eq!(
            f2["structuredContent"]["error"]["code"],
            json!("invalid_progress")
        );
        assert_eq!(retry_exhausted.failed_attempts(), 2);
        let f3_valid = call_render_report(&retry_exhausted, &first).await;
        assert_eq!(f3_valid["isError"], json!(true));
        assert_eq!(
            f3_valid["structuredContent"]["error"]["code"],
            json!("report_retry_limit_exceeded")
        );
        assert!(retry_exhausted.staged_blocks().is_none());

        let oversized = json!({
            "version": 1,
            "title": "크기 우선순위",
            "source": "시험",
            "table": {
                "columns": ["열"],
                "rows": vec![vec!["가".repeat(96)]; 60],
            },
        });
        let f4_oversized = call_render_report(&retry_exhausted, &oversized).await;
        assert_eq!(f4_oversized["isError"], json!(true));
        assert_eq!(
            f4_oversized["structuredContent"]["error"]["code"],
            json!("report_too_large")
        );
    }

    #[tokio::test]
    async fn lifecycle_capability_and_drop_revocation_enforced() {
        let disabled = InlineReportMcpServer::start_with_config(InlineReportMcpConfig {
            capability_enabled: false,
            ..InlineReportMcpConfig::default()
        })
        .await
        .expect("start disabled server");
        disabled.open();
        let (_, list_resp) = post_rpc_raw(
            &disabled,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        )
        .await;
        assert_eq!(list_resp["result"]["tools"], json!([]));
        let res = call_render_report(&disabled, &simple_valid_report("비활성")).await;
        assert_eq!(
            res["structuredContent"]["error"]["code"],
            json!("capability_unavailable")
        );

        let pending = start_enabled_server().await;
        let res = call_render_report(&pending, &simple_valid_report("대기")).await;
        assert_eq!(
            res["structuredContent"]["error"]["code"],
            json!("turn_closed")
        );

        let server = start_enabled_server().await;
        let gate = server.turn_gate();
        let port = server.port();
        server.open();
        let ok = call_render_report(&server, &simple_valid_report("폐기 예정")).await;
        assert_eq!(ok["isError"], json!(false));
        assert_eq!(gate.state(), InlineReportTurnState::Staged);
        drop(server);

        assert_eq!(gate.state(), InlineReportTurnState::Discarded);
        assert!(gate.staged_blocks().is_none());
        tokio::task::yield_now().await;
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn http_security_boundaries_and_unknown_routes_enforced() {
        let server = start_enabled_server().await;
        server.open();
        let host = format!("127.0.0.1:{}", server.port());
        let valid_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.as_bytes().to_vec();

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            &host,
            None,
            None,
            valid_body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            &host,
            None,
            Some("wrong-token"),
            valid_body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            &format!("evil.example:{}", server.port()),
            None,
            Some(server.token()),
            valid_body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            "127.0.0.1:1",
            None,
            Some(server.token()),
            valid_body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            &host,
            Some("https://evil.example"),
            Some(server.token()),
            valid_body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            "/other",
            &host,
            None,
            Some(server.token()),
            valid_body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = send_raw_http(
            server.port(),
            Method::GET,
            MCP_PATH,
            &host,
            None,
            Some(server.token()),
            Vec::new(),
        )
        .await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

        let (status, _) = send_raw_http(
            server.port(),
            Method::POST,
            MCP_PATH,
            &host,
            None,
            Some(server.token()),
            vec![b'a'; MAX_REQUEST_BODY_BYTES + 1],
        )
        .await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

        let (status, unknown_tool) = post_rpc_raw(
            &server,
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"other_tool","arguments":{}}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(unknown_tool["error"]["code"], json!(JSONRPC_INVALID_PARAMS));

        let (status, unknown_method) = post_rpc_raw(
            &server,
            r#"{"jsonrpc":"2.0","id":11,"method":"unknown/op"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            unknown_method["error"]["code"],
            json!(JSONRPC_METHOD_NOT_FOUND)
        );

        let (status, bad_json) = post_rpc_raw(&server, "{invalid").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(bad_json["error"]["code"], json!(JSONRPC_PARSE_ERROR));

        let (status, missing_args) = post_rpc_raw(
            &server,
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"render_report"}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(missing_args["result"]["isError"], json!(true));
        assert_eq!(
            missing_args["result"]["structuredContent"]["error"]["code"],
            json!("invalid_report")
        );
    }

    #[tokio::test]
    async fn round1_compact_size_rfc8259_precedence_and_defaults() {
        assert!(!InlineReportMcpConfig::default().capability_enabled);
        let default_server = InlineReportMcpServer::start()
            .await
            .expect("start default server");
        default_server.open();
        let default_res =
            call_render_report(&default_server, &simple_valid_report("기본 비활성")).await;
        assert_eq!(
            default_res["structuredContent"]["error"]["code"],
            json!("capability_unavailable")
        );

        let neutral = render_report_tool_definition_with_class_b(false);
        let active = render_report_tool_definition_with_class_b(true);
        validate_codemode_tool_descriptor(&neutral, "neutral").expect("neutral schema valid");
        validate_codemode_tool_descriptor(&active, "active").expect("active schema valid");
        assert_ne!(neutral["description"], active["description"]);
        assert!(
            !neutral["description"]
                .as_str()
                .unwrap()
                .contains("proactively")
        );

        let neutral_server = InlineReportMcpServer::start_with_config(InlineReportMcpConfig {
            capability_enabled: true,
            class_b_enabled: false,
            ..InlineReportMcpConfig::default()
        })
        .await
        .expect("start neutral server");
        neutral_server.open();
        let (_, neutral_list) = post_rpc_raw(
            &neutral_server,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        )
        .await;
        assert_eq!(
            neutral_list["result"]["tools"][0]["description"],
            neutral["description"]
        );

        let escaped_cell = r"\uAC00".repeat(50);
        let row_cells = std::iter::repeat_n(format!("\"{escaped_cell}\""), 6)
            .collect::<Vec<_>>()
            .join(",");
        let rows_raw = std::iter::repeat_n(format!("[{row_cells}]"), 12)
            .collect::<Vec<_>>()
            .join(",");
        let cols_raw = r#""a","b","c","d","e","f""#;
        let escaped_args = format!(
            r#"{{"version":1,"title":"한글 이스케이프","source":"시험","table":{{"columns":[{cols_raw}],"rows":[{rows_raw}]}}}}"#
        );
        assert!(escaped_args.len() > INLINE_REPORT_MAX_INPUT_BYTES);
        assert!(inline_report_compact_json_bytes(&escaped_args) <= INLINE_REPORT_MAX_INPUT_BYTES);
        let escaped_server = start_enabled_server().await;
        escaped_server.open();
        let escaped_rpc = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"render_report","arguments":{escaped_args}}}}}"#
        );
        let (status, escaped_resp) = post_rpc_raw(&escaped_server, &escaped_rpc).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            escaped_resp["result"]["isError"],
            json!(false),
            "{escaped_resp}"
        );
        assert_eq!(escaped_server.state(), InlineReportTurnState::Staged);

        let rfc_server = start_enabled_server().await;
        rfc_server.open();
        for bad_raw in [
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"render_report","arguments":not_json}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"ping","extra":garbage}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"render_report","arguments":{"title":"\q"}}}"#,
            r#"{"x":@@}"#,
        ] {
            let (status, resp) = post_rpc_raw(&rfc_server, bad_raw).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_raw}");
            assert_eq!(
                resp["error"]["code"],
                json!(JSONRPC_PARSE_ERROR),
                "{bad_raw}"
            );
            assert_eq!(rfc_server.failed_attempts(), 0, "{bad_raw}");
        }

        let bad_progress = json!({
            "version": 1,
            "title": "진행률 오류",
            "source": "시험",
            "progress": [{ "label": "항목", "current": 5, "total": 3 }],
        });
        let _ = call_render_report(&rfc_server, &bad_progress).await;
        let _ = call_render_report(&rfc_server, &bad_progress).await;
        assert_eq!(rfc_server.failed_attempts(), 2);

        let (status, missing_after_exhaust) = post_rpc_raw(
            &rfc_server,
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"render_report"}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            missing_after_exhaust["result"]["structuredContent"]["error"]["code"],
            json!("report_retry_limit_exceeded")
        );

        let sci_array = std::iter::repeat_n("1e12", 1_200)
            .collect::<Vec<_>>()
            .join(",");
        let sci_args = format!(r#"{{"version":1,"title":"t","source":"s","pad":[{sci_array}]}}"#);
        assert!(sci_args.len() < INLINE_REPORT_MAX_INPUT_BYTES);
        assert!(inline_report_compact_json_bytes(&sci_args) > INLINE_REPORT_MAX_INPUT_BYTES);
        let sci_rpc = format!(
            r#"{{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{{"name":"render_report","arguments":{sci_args}}}}}"#
        );
        let (status, sci_resp) = post_rpc_raw(&rfc_server, &sci_rpc).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            sci_resp["result"]["structuredContent"]["error"]["code"],
            json!("report_too_large")
        );

        assert!(!af_redact_detects_secret("{id}"));
        assert!(!af_redact_detects_secret("{count} items"));
        assert!(af_redact_detects_secret(
            "{Authorization: Bearer supersecret123456}"
        ));
        assert!(af_redact_detects_secret("{api_key=sk-ant-1234567890}"));
        assert!(af_redact_detects_secret(r#"{"password":"supersecret""#));
        assert!(af_redact_detects_secret(
            "xoxb-123456789012-123456789012-abcdefghijklmnopqrstuvwx"
        ));

        let race_server = Arc::new(start_enabled_server().await);
        race_server.open();
        let mut handles = Vec::new();
        for _ in 0..8 {
            let shared = Arc::clone(&race_server.shared);
            handles.push(tokio::spawn(async move {
                let raw = r#"{"version":1,"title":"동시","source":"시험","progress":[{"label":"a","current":5,"total":3}]}"#;
                let res = shared.handle_render_report(Some(raw));
                res["structuredContent"]["error"]["code"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            }));
        }
        let mut validation_errs = 0usize;
        let mut retry_exceeded = 0usize;
        for handle in handles {
            match handle.await.expect("join").as_str() {
                "invalid_progress" => validation_errs += 1,
                "report_retry_limit_exceeded" => retry_exceeded += 1,
                other => panic!("unexpected error code: {other}"),
            }
        }
        assert_eq!(validation_errs, 2);
        assert_eq!(retry_exceeded, 6);
        assert_eq!(race_server.failed_attempts(), 2);

        let staged_server = start_enabled_server().await;
        staged_server.open();
        let staged_ok = call_render_report(&staged_server, &simple_valid_report("스테이지")).await;
        assert_eq!(staged_ok["isError"], json!(false));
        let placeholder_ok = staged_server
            .shared
            .handle_render_report(Some(
                r#"{"version":1,"title":"플레이스홀더","source":"시험","table":{"columns":["항목","값"],"rows":[["템플릿","{id}"]]}}"#,
            ));
        assert_eq!(
            placeholder_ok["structuredContent"]["error"]["code"],
            json!("report_already_staged")
        );
    }

    #[test]
    fn cleanup_stale_inline_report_mcp_files_removes_only_matching_prefix() {
        let dir = std::env::temp_dir().join(format!("af-d17-s3-cleanup-{}", uuid::Uuid::new_v4()));
        let tmp_dir = dir.join("tmp");
        fs::create_dir_all(&tmp_dir).expect("tmp dir");
        let stale_a = tmp_dir.join(format!("{INLINE_REPORT_MCP_FILE_PREFIX}-aaa.json"));
        let stale_b = tmp_dir.join(format!("{INLINE_REPORT_MCP_FILE_PREFIX}-bbb.json"));
        let unrelated = tmp_dir.join("afdesk-other-mcp-keep.json");
        fs::write(&stale_a, "{}").expect("write stale_a");
        fs::write(&stale_b, "{}").expect("write stale_b");
        fs::write(&unrelated, "{}").expect("write unrelated");

        let removed = super::cleanup_stale_inline_report_mcp_files(&dir);
        assert_eq!(removed, 2);
        assert!(!stale_a.exists());
        assert!(!stale_b.exists());
        assert!(unrelated.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
