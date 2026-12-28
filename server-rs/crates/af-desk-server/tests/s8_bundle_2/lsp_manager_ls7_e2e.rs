#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::lsp_manager::bridge::{
    LSP_BRIDGE_SERVER_NAME, LSP_BRIDGE_TOKEN_ENV_VAR, LSP_BRIDGE_TOOLS, SessionLspBridgeInput,
    maybe_prepare_session_lsp_bridge_mcp,
};
use af_desk_server::lsp_manager::evidence::LSP_EVIDENCE_SOURCE;
use af_desk_server::lsp_manager::install::{InstallArtifactSource, InstallSourceSpec, LspLanguage};
use af_desk_server::lsp_manager::process::SystemRssSampler;
use af_desk_server::lsp_manager::{BinarySpec, LspError, LspManager, LspManagerConfig};
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider, TurnInstructions,
    TurnRequest, TurnTransport,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use bytes::Bytes;
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::sync::watch;
use uuid::Uuid;

const TOKEN: &str = "lsp-ls7-evidence-e2e-token-0123456789abcdef";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);

struct StrictOfflineRejectSource;

impl InstallArtifactSource for StrictOfflineRejectSource {
    fn fetch_to_partial<'a>(
        &'a self,
        _spec: &'a InstallSourceSpec,
        _partial_path: &'a Path,
        _cancel: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        Box::pin(async {
            Err(LspError::new(
                StatusCode::FORBIDDEN,
                "offline_test_no_download",
                "Offline LS7 test forbids network artifact downloads",
            ))
        })
    }
}

const FAKE_PARTIAL_LSP_JS: &str = r#"
const fs = require("fs");
let buf = Buffer.alloc(0);
function send(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}
function handle(msg) {
  const { id, method, params } = msg;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          positionEncoding: "utf-16",
          definitionProvider: true,
          referencesProvider: false,
          hoverProvider: true,
          documentSymbolProvider: true,
          workspaceSymbolProvider: false,
          diagnosticProvider: false,
          textDocumentSync: 0
        }
      }
    });
  } else if (method === "textDocument/definition") {
    const uri = params.textDocument.uri;
    const line = params.position.line;
    if (line === 1) {
      send({ jsonrpc: "2.0", id, result: [] });
    } else if (line === 5) {
      send({
        jsonrpc: "2.0",
        id,
        result: [{
          uri,
          range: { start: { line: 5, character: 0 }, end: { line: 5, character: 60 } }
        }]
      });
    } else {
      const locs = [];
      for (let i = 0; i < 5; i++) {
        locs.push({
          uri,
          range: { start: { line: 10 + i * 2, character: 0 }, end: { line: 15 + i * 2, character: 10 } }
        });
      }
      send({ jsonrpc: "2.0", id, result: locs });
    }
  } else if (method === "textDocument/hover") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        contents: {
          kind: "markdown",
          value: "fn ls7_hover_sig() token=sk-ant-api03-ls7-secret-do-not-leak"
        }
      }
    });
  } else if (method === "textDocument/documentSymbol") {
    const uri = params.textDocument.uri;
    send({
      jsonrpc: "2.0",
      id,
      result: [{
        name: "ls7_target",
        kind: 12,
        location: {
          uri,
          range: { start: { line: 0, character: 0 }, end: { line: 0, character: 22 } }
        }
      }]
    });
  } else if (method === "textDocument/references" || method === "workspace/symbol") {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: "unsupported method must never be dispatched" }
    });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: `method not found: ${method}` }
    });
  }
}
process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const sep = buf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const header = buf.slice(0, sep).toString("utf8");
    const match = /Content-Length:\s*(\d+)/i.exec(header);
    if (!match) break;
    const len = parseInt(match[1], 10);
    const total = sep + 4 + len;
    if (buf.length < total) break;
    const body = buf.slice(sep + 4, total).toString("utf8");
    buf = buf.slice(total);
    try { handle(JSON.parse(body)); } catch (_) {}
  }
});
"#;

const FAKE_DIAG_LSP_JS: &str = r#"
let buf = Buffer.alloc(0);
function send(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}
function handle(msg) {
  const { id, method, params } = msg;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          positionEncoding: "utf-16",
          definitionProvider: true,
          referencesProvider: true,
          hoverProvider: true,
          documentSymbolProvider: true,
          workspaceSymbolProvider: true,
          textDocumentSync: 1
        }
      }
    });
  } else if (method === "textDocument/didOpen") {
    const uri = params.textDocument && params.textDocument.uri;
    if (uri) {
      send({
        jsonrpc: "2.0",
        method: "textDocument/publishDiagnostics",
        params: {
          uri,
          diagnostics: [{
            range: { start: { line: 0, character: 0 }, end: { line: 0, character: 12 } },
            severity: 2,
            code: "ls7_diag",
            source: "fake-diag-lsp",
            message: "unused token=ghp_ls7SecretDiagnosticToken1234567890"
          }]
        }
      });
    }
  } else if (method === "textDocument/diagnostic") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        kind: "full",
        items: [{
          range: { start: { line: 0, character: 0 }, end: { line: 0, character: 12 } },
          severity: 2,
          code: "ls7_diag",
          source: "fake-diag-lsp",
          message: "unused token=ghp_ls7SecretDiagnosticToken1234567890"
        }]
      }
    });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: `method not found: ${method}` }
    });
  }
}
process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const sep = buf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const header = buf.slice(0, sep).toString("utf8");
    const match = /Content-Length:\s*(\d+)/i.exec(header);
    if (!match) break;
    const len = parseInt(match[1], 10);
    const total = sep + 4 + len;
    if (buf.length < total) break;
    const body = buf.slice(sep + 4, total).toString("utf8");
    buf = buf.slice(total);
    try { handle(JSON.parse(body)); } catch (_) {}
  }
});
"#;

async fn send_http(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let io = TokioIo::new(
        TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect tcp"),
    );
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder().method(method).uri(path);
    let mut has_host = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        builder = builder.header(*k, *v);
    }
    if !has_host {
        builder = builder.header("host", format!("127.0.0.1:{port}"));
    }
    let payload = if let Some(val) = body {
        builder = builder.header("content-type", "application/json");
        Bytes::from(serde_json::to_vec(&val).expect("serialize body"))
    } else {
        Bytes::new()
    };
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = tokio::time::timeout(REQ_TIMEOUT, sender.send_request(req))
        .await
        .expect("http timeout")
        .expect("http response");
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let json = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
    (status, resp_headers, json)
}

fn open_test_db(root: &Path) -> Arc<DeskDb> {
    let db_path = root.join("desk.sqlite");
    let db = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open test db");
    Arc::new(db)
}

fn bridge_port(url: &str) -> u16 {
    url.strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.split('/').next())
        .expect("bridge port")
        .parse()
        .expect("parse port")
}

struct Ls7Fixture {
    srv: Option<RunningServer>,
    root: PathBuf,
    data: PathBuf,
    worktree: PathBuf,
}

impl Ls7Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-lsp-ls7-e2e-{}", Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let home = root.join("home");
        let bin = root.join("bin");
        let worktree = root.join("worktree");
        for dir in [&data, &lock, &home, &bin, &worktree] {
            fs::create_dir_all(dir).expect("mkdir fixture");
        }
        fs::create_dir_all(worktree.join("src")).expect("mkdir src");
        fs::create_dir_all(worktree.join(".git")).expect("mkdir .git");
        fs::write(worktree.join("src/lib.rs"), "pub fn ls7_target() {}\n").expect("write lib.rs");
        fs::write(worktree.join(".git/config"), "[core]\n").expect("write .git/config");
        fs::write(root.join("outside.rs"), "pub fn outside() {}\n").expect("write outside.rs");

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "lsp-ls7-e2e-test".into(),
            instance_id: format!("inst-lsp-ls7-{}", Uuid::new_v4()),
            attach_port: Some(0),
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home, bin, true)
            .await
            .expect("spawn real af-desk-server");
        Self {
            srv: Some(srv),
            root,
            data,
            worktree,
        }
    }

    fn srv(&self) -> &RunningServer {
        self.srv.as_ref().expect("server still running")
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn ls7_blocks_write_methods_and_worktree_escapes_while_preserving_status_reads() {
    let fx = Ls7Fixture::start().await;
    let port = fx.srv().port();
    let auth_val = format!("Bearer {TOKEN}");
    let owner_refs = [("authorization", auth_val.as_str())];

    let (st_status, _, status_body) =
        send_http(port, Method::GET, "/api/lsp/status", &owner_refs, None).await;
    assert_eq!(st_status, StatusCode::OK, "status failed: {status_body}");

    let (disabled_st, _, disabled_body) = send_http(
        port,
        Method::POST,
        "/api/lsp/query",
        &owner_refs,
        Some(json!({
            "language": "rust",
            "worktreeRoot": fx.worktree.display().to_string(),
            "operation": "definition",
            "path": "src/lib.rs",
            "line": 0,
            "character": 0
        })),
    )
    .await;
    assert_eq!(
        disabled_st,
        StatusCode::SERVICE_UNAVAILABLE,
        "default disabled lsp.manager must return 503: {disabled_body}"
    );
    assert_eq!(disabled_body["error"]["code"], "capability_unavailable");
    assert_eq!(disabled_body["error"]["capability"], "lsp.manager");

    fs::write(
        fx.data.join("settings.json"),
        serde_json::to_vec_pretty(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");

    for forbidden_method in [
        "workspace/applyEdit",
        "textDocument/rename",
        "workspace/executeCommand",
    ] {
        let (st, _, body) = send_http(
            port,
            Method::POST,
            "/api/lsp/query",
            &owner_refs,
            Some(json!({
                "language": "rust",
                "worktreeRoot": fx.worktree.display().to_string(),
                "operation": "definition",
                "rawMethod": forbidden_method,
                "path": "src/lib.rs",
                "line": 0,
                "character": 0
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "write method {forbidden_method} must fail closed: {body}"
        );
        assert_eq!(body["error"]["code"], "lsp_write_forbidden");
    }

    for escaped_path in ["../outside.rs", ".git/config"] {
        let (st, _, body) = send_http(
            port,
            Method::POST,
            "/api/lsp/query",
            &owner_refs,
            Some(json!({
                "language": "rust",
                "worktreeRoot": fx.worktree.display().to_string(),
                "operation": "definition",
                "path": escaped_path,
                "line": 0,
                "character": 0
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "escaped path {escaped_path} must be blocked: {body}"
        );
    }

    fx.shutdown().await;
}

#[tokio::test]
async fn ls7_three_provider_attachment_partial_capabilities_bounded_evidence_and_unsupported_vs_zero_hits()
 {
    let root = std::env::temp_dir().join(format!("af-ls7-3prov-{}", Uuid::new_v4()));
    let data = root.join("data");
    let worktree = root.join("worktree");
    fs::create_dir_all(worktree.join("src")).expect("mkdir src");
    fs::create_dir_all(worktree.join(".git")).expect("mkdir .git");
    fs::create_dir_all(&data).expect("mkdir data");

    let mut lines = Vec::new();
    for idx in 0..40 {
        if idx == 5 {
            lines.push("const LEAK: &str = \"sk-ant-api03-ls7-secret-do-not-leak\";".to_string());
        } else {
            lines.push(format!("pub fn ls7_target_{idx:02}() {{}}"));
        }
    }
    fs::write(worktree.join("src/lib.rs"), lines.join("\n")).expect("write lib.rs");
    fs::write(worktree.join(".git/config"), "[core]\n").expect("write .git/config");
    fs::write(root.join("outside.rs"), "pub fn outside() {}\n").expect("write outside.rs");

    let fake_script = root.join("fake-partial-lsp.js");
    fs::write(&fake_script, FAKE_PARTIAL_LSP_JS).expect("write fake partial lsp");

    let db = open_test_db(&root);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut cfg = LspManagerConfig::default();
    cfg.binary_overrides.insert(
        LspLanguage::Rust,
        BinarySpec {
            binary: PathBuf::from("node"),
            args: vec![fake_script.display().to_string()],
        },
    );
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");
    let manager = LspManager::start_with_options(
        data.clone(),
        "host-ls7".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        shutdown_rx,
        Some(Arc::clone(&db)),
    );

    let writable = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let no_tools =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    let unattended_reject = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::UnattendedReject,
        false,
    );
    let enabled_settings = json!({ "lsp": { "enabled": true } });
    let account_env = AccountRuntimeEnv::default();
    let instructions = TurnInstructions::empty();

    for provider in [
        SupportedProvider::Claude,
        SupportedProvider::Codex,
        SupportedProvider::Agy,
    ] {
        for (iso, perm) in [
            (IsolationScope::AfWorker, writable),
            (IsolationScope::Bot, writable),
            (IsolationScope::Session, no_tools),
            (IsolationScope::Session, unattended_reject),
        ] {
            assert!(
                maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
                    manager: &manager,
                    data_dir: &data,
                    settings: Some(&enabled_settings),
                    session_id: "sess-blocked",
                    project_id: Some("proj-ls7"),
                    worktree_root: &worktree,
                    provider,
                    isolation: iso,
                    permission: perm,
                })
                .await
                .is_none(),
                "{provider:?} must NOT attach afdesk_lsp for {iso:?}/{perm:?}"
            );
        }
    }

    let claude_bridge = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
        manager: &manager,
        data_dir: &data,
        settings: Some(&enabled_settings),
        session_id: "sess-claude",
        project_id: Some("proj-ls7"),
        worktree_root: &worktree,
        provider: SupportedProvider::Claude,
        isolation: IsolationScope::Session,
        permission: writable,
    })
    .await
    .expect("claude bridge");
    let codex_bridge = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
        manager: &manager,
        data_dir: &data,
        settings: Some(&enabled_settings),
        session_id: "sess-codex",
        project_id: Some("proj-ls7"),
        worktree_root: &worktree,
        provider: SupportedProvider::Codex,
        isolation: IsolationScope::Session,
        permission: writable,
    })
    .await
    .expect("codex bridge");
    let agy_bridge = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
        manager: &manager,
        data_dir: &data,
        settings: Some(&enabled_settings),
        session_id: "sess-agy",
        project_id: Some("proj-ls7"),
        worktree_root: &worktree,
        provider: SupportedProvider::Agy,
        isolation: IsolationScope::Session,
        permission: writable,
    })
    .await
    .expect("agy bridge");

    match SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "ls7 claude",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(claude_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    }) {
        TurnTransport::OneShotCli { spawn, .. } => {
            assert!(
                spawn
                    .args
                    .iter()
                    .any(|a| a.contains("mcp__afdesk_lsp__lsp_definition"))
            );
        }
        other => panic!("expected claude one-shot, got {other:?}"),
    }

    match SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "ls7 codex",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(codex_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    }) {
        TurnTransport::OneShotCli { spawn, .. } => {
            assert!(
                spawn
                    .args
                    .iter()
                    .any(|a| a.contains("mcp_servers.afdesk_lsp.url"))
            );
            assert_eq!(
                spawn.env.get(LSP_BRIDGE_TOKEN_ENV_VAR),
                Some(&codex_bridge.attachment.token)
            );
        }
        other => panic!("expected codex one-shot, got {other:?}"),
    }

    match SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "ls7 agy",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(agy_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    }) {
        TurnTransport::AcpSession { plan, .. } => {
            let attached = plan.lsp_bridge_mcp.expect("agy lsp bridge attached");
            assert_eq!(attached.server_name, LSP_BRIDGE_SERVER_NAME);
            assert_eq!(attached.acp_server_entry()["name"], LSP_BRIDGE_SERVER_NAME);
        }
        other => panic!("expected agy acp, got {other:?}"),
    }

    let port = bridge_port(&claude_bridge.attachment.url);
    let bearer = format!("Bearer {}", claude_bridge.attachment.token);
    let headers = [("authorization", bearer.as_str())];

    let (list_pre_st, _, list_pre_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(list_pre_st, StatusCode::OK);
    let pre_tools = list_pre_val["result"]["tools"].as_array().expect("tools");
    let pre_names: Vec<&str> = pre_tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(pre_names, LSP_BRIDGE_TOOLS.to_vec());
    for tool in pre_tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(tool["annotations"]["destructiveHint"], json!(false));
    }

    let (def_st, _, def_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": {
                    "language": "rust",
                    "path": "src/lib.rs",
                    "line": 10,
                    "character": 0,
                    "maxItems": 2,
                    "maxSnippetLines": 2,
                    "maxSnippetBytes": 200
                }
            }
        })),
    )
    .await;
    assert_eq!(def_st, StatusCode::OK, "{def_val}");
    assert_eq!(def_val["result"]["isError"], json!(false), "{def_val}");
    let sc = &def_val["result"]["structuredContent"];
    assert_eq!(sc["source"], LSP_EVIDENCE_SOURCE);
    assert_eq!(sc["result"]["locations"].as_array().map(Vec::len), Some(2));
    assert_eq!(sc["evidence"]["source"], LSP_EVIDENCE_SOURCE);
    assert_eq!(sc["evidence"]["status"], "ok");
    assert_eq!(sc["evidence"]["totalCount"], 5);
    assert_eq!(sc["evidence"]["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(sc["evidence"]["truncated"], true);
    assert_eq!(sc["evidence"]["omittedCount"], 3);
    assert_eq!(sc["evidence"]["items"][0]["relativePath"], "src/lib.rs");
    assert_eq!(
        sc["evidence"]["items"][0]["fileSha256"]
            .as_str()
            .map(str::len),
        Some(64)
    );
    assert_eq!(sc["evidence"]["items"][0]["snippetTruncated"], true);

    let (list_post_st, _, list_post_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })),
    )
    .await;
    assert_eq!(list_post_st, StatusCode::OK);
    let post_tools = list_post_val["result"]["tools"]
        .as_array()
        .expect("filtered tools");
    let post_names: Vec<&str> = post_tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        post_names,
        vec!["lsp_definition", "lsp_hover", "lsp_document_symbols"],
        "tools/list must expose only capabilities advertised by the active LSP server in a single-language worktree"
    );
    for tool in post_tools {
        assert_eq!(
            tool["inputSchema"]["properties"]["language"]["enum"],
            json!(["rust"]),
            "single-language worktree tool schema must list rust: {tool}"
        );
    }

    let (zero_st, _, zero_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": { "language": "rust", "path": "src/lib.rs", "line": 1, "character": 0 }
            }
        })),
    )
    .await;
    assert_eq!(zero_st, StatusCode::OK);
    let zero_ev = &zero_val["result"]["structuredContent"]["evidence"];
    assert_eq!(zero_ev["status"], "ok");
    assert_eq!(zero_ev["totalCount"], 0);
    assert_eq!(zero_ev["items"], json!([]));
    assert_eq!(zero_ev["fallbackTools"], json!([]));

    for (req_id, tool_name, args) in [
        (
            5,
            "lsp_references",
            json!({ "language": "rust", "path": "src/lib.rs", "line": 10, "character": 0 }),
        ),
        (
            6,
            "lsp_workspace_symbols",
            json!({ "language": "rust", "query": "ls7" }),
        ),
        (
            7,
            "lsp_diagnostics",
            json!({ "language": "rust", "path": "src/lib.rs" }),
        ),
    ] {
        let (st, _, val) = send_http(
            port,
            Method::POST,
            "/mcp",
            &headers,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": { "name": tool_name, "arguments": args }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{tool_name}: {val}");
        assert_eq!(val["result"]["isError"], json!(false), "{tool_name}: {val}");
        let ev = &val["result"]["structuredContent"]["evidence"];
        assert_eq!(ev["status"], "unsupported", "{tool_name}: {val}");
        assert_eq!(ev["source"], LSP_EVIDENCE_SOURCE);
        assert_eq!(ev["fallbackTools"], json!(["Read", "Grep", "Glob"]));
    }

    let (sec_def_st, _, sec_def_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": { "language": "rust", "path": "src/lib.rs", "line": 5, "character": 0 }
            }
        })),
    )
    .await;
    assert_eq!(sec_def_st, StatusCode::OK);
    let sec_def_str = serde_json::to_string(&sec_def_val).expect("serialize");
    assert!(
        !sec_def_str.contains("sk-ant-api03-ls7-secret-do-not-leak"),
        "snippet must redact plaintext secrets: {sec_def_str}"
    );

    let (hover_st, _, hover_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "lsp_hover",
                "arguments": { "language": "rust", "path": "src/lib.rs", "line": 0, "character": 7 }
            }
        })),
    )
    .await;
    assert_eq!(hover_st, StatusCode::OK);
    let hover_str = serde_json::to_string(&hover_val).expect("serialize hover");
    assert!(
        !hover_str.contains("sk-ant-api03-ls7-secret-do-not-leak"),
        "hover must redact plaintext secrets: {hover_str}"
    );
    assert_eq!(
        hover_val["result"]["structuredContent"]["evidence"]["status"],
        "ok"
    );
    assert_eq!(
        hover_val["result"]["structuredContent"]["evidence"]["items"][0]["fileSha256"]
            .as_str()
            .map(str::len),
        Some(64)
    );

    let (sym_st, _, sym_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "lsp_document_symbols",
                "arguments": { "language": "rust", "path": "src/lib.rs" }
            }
        })),
    )
    .await;
    assert_eq!(sym_st, StatusCode::OK);
    assert_eq!(
        sym_val["result"]["structuredContent"]["evidence"]["items"][0]["name"],
        "ls7_target"
    );

    let unsaved_buf = "pub fn unsaved_hover_line_0() {}\nfn l1() {}\nfn l2() {}\nfn l3() {}\nfn l4() {}\npub fn unsaved_def_line_5() {}\n";
    let expected_buf_sha = format!("{:x}", Sha256::digest(unsaved_buf.as_bytes()));

    let (buf_def_st, _, buf_def_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": {
                    "language": "rust",
                    "path": "src/lib.rs",
                    "line": 5,
                    "character": 0,
                    "bufferText": unsaved_buf
                }
            }
        })),
    )
    .await;
    assert_eq!(buf_def_st, StatusCode::OK, "{buf_def_val}");
    assert_eq!(
        buf_def_val["result"]["isError"],
        json!(false),
        "{buf_def_val}"
    );
    let buf_def_ev = &buf_def_val["result"]["structuredContent"]["evidence"];
    assert_eq!(buf_def_ev["status"], "ok");
    assert_eq!(buf_def_ev["items"][0]["fileSha256"], expected_buf_sha);
    assert_eq!(
        buf_def_ev["items"][0]["snippet"],
        "pub fn unsaved_def_line_5() {}"
    );

    let (buf_hover_st, _, buf_hover_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "lsp_hover",
                "arguments": {
                    "language": "rust",
                    "path": "src/lib.rs",
                    "line": 0,
                    "character": 7,
                    "bufferText": unsaved_buf
                }
            }
        })),
    )
    .await;
    assert_eq!(buf_hover_st, StatusCode::OK, "{buf_hover_val}");
    assert_eq!(
        buf_hover_val["result"]["isError"],
        json!(false),
        "{buf_hover_val}"
    );
    let buf_hover_ev = &buf_hover_val["result"]["structuredContent"]["evidence"];
    assert_eq!(buf_hover_ev["status"], "ok");
    assert_eq!(buf_hover_ev["items"][0]["fileSha256"], expected_buf_sha);
    assert_eq!(
        buf_hover_ev["items"][0]["snippet"],
        "pub fn unsaved_hover_line_0() {}"
    );

    fs::write(worktree.join("tsconfig.json"), "{}\n").expect("write tsconfig");
    fs::write(worktree.join("src/index.ts"), "export const x = 1;\n").expect("write index.ts");
    let (multi_list_st, _, multi_list_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({ "jsonrpc": "2.0", "id": 16, "method": "tools/list" })),
    )
    .await;
    assert_eq!(multi_list_st, StatusCode::OK, "{multi_list_val}");
    let multi_tools = multi_list_val["result"]["tools"]
        .as_array()
        .expect("multilingual tools");
    let multi_names: Vec<&str> = multi_tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        multi_names,
        LSP_BRIDGE_TOOLS.to_vec(),
        "partial rust server must not hide tools for unstarted typescript language"
    );
    for tool in multi_tools {
        let name = tool["name"].as_str().expect("tool name");
        let expected_langs = match name {
            "lsp_definition" | "lsp_hover" | "lsp_document_symbols" => {
                json!(["rust", "typescript"])
            }
            _ => json!(["typescript"]),
        };
        assert_eq!(
            tool["inputSchema"]["properties"]["language"]["enum"], expected_langs,
            "unexpected language enum for {name}: {tool}"
        );
    }

    for forbidden in [
        "lsp_rename",
        "lsp_install",
        "workspace_apply_edit",
        "run_command",
    ] {
        let (_, _, err_val) = send_http(
            port,
            Method::POST,
            "/mcp",
            &headers,
            Some(json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": { "name": forbidden, "arguments": {} }
            })),
        )
        .await;
        assert_eq!(err_val["error"]["data"]["code"], "lsp_write_forbidden");
    }

    let (_, _, raw_err) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": {
                    "language": "rust",
                    "path": "src/lib.rs",
                    "rawMethod": "workspace/applyEdit"
                }
            }
        })),
    )
    .await;
    assert_eq!(raw_err["error"]["data"]["code"], "lsp_write_forbidden");

    let (_, _, esc_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": {
                    "language": "rust",
                    "path": "../outside.rs",
                    "line": 0,
                    "character": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(esc_val["result"]["isError"], json!(true));

    drop(claude_bridge);
    drop(codex_bridge);
    drop(agy_bridge);
    let _ = shutdown_tx.send(true);
    manager.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn ls7_disabled_and_estop_fallback_preserves_normal_work_and_diagnostics_support() {
    let root = std::env::temp_dir().join(format!("af-ls7-disable-{}", Uuid::new_v4()));
    let data = root.join("data");
    let worktree = root.join("worktree");
    fs::create_dir_all(worktree.join("src")).expect("mkdir src");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::write(worktree.join("src/lib.rs"), "pub fn diag_target() {}\n").expect("write lib.rs");

    let fake_diag = root.join("fake-diag-lsp.js");
    fs::write(&fake_diag, FAKE_DIAG_LSP_JS).expect("write fake diag lsp");

    let db = open_test_db(&root);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let disabled_cfg = LspManagerConfig {
        disabled_override: Some(true),
        ..LspManagerConfig::default()
    };
    let disabled_manager = LspManager::start_with_options(
        data.clone(),
        "host-ls7-disabled".into(),
        disabled_cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        shutdown_rx.clone(),
        Some(Arc::clone(&db)),
    );

    let writable = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let enabled_settings = json!({ "lsp": { "enabled": true } });
    assert!(
        maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &disabled_manager,
            data_dir: &data,
            settings: Some(&enabled_settings),
            session_id: "sess-disabled",
            project_id: Some("proj-ls7"),
            worktree_root: &worktree,
            provider: SupportedProvider::Claude,
            isolation: IsolationScope::Session,
            permission: writable,
        })
        .await
        .is_none(),
        "AFDESK_B_OFF/AFDESK_LSP_OFF must disable bridge attachment cleanly"
    );
    let disabled_status = disabled_manager.status().await;
    assert!(!disabled_status.enabled);

    let mut diag_cfg = LspManagerConfig::default();
    diag_cfg.binary_overrides.insert(
        LspLanguage::Rust,
        BinarySpec {
            binary: PathBuf::from("node"),
            args: vec![fake_diag.display().to_string()],
        },
    );
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");
    let diag_manager = LspManager::start_with_options(
        data.clone(),
        "host-ls7-diag".into(),
        diag_cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        shutdown_rx,
        Some(Arc::clone(&db)),
    );

    let bridge = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
        manager: &diag_manager,
        data_dir: &data,
        settings: Some(&enabled_settings),
        session_id: "sess-diag",
        project_id: Some("proj-ls7"),
        worktree_root: &worktree,
        provider: SupportedProvider::Codex,
        isolation: IsolationScope::Session,
        permission: writable,
    })
    .await
    .expect("diag bridge active");
    let port = bridge_port(&bridge.attachment.url);
    let bearer = format!("Bearer {}", bridge.attachment.token);
    let headers = [("authorization", bearer.as_str())];

    let (diag_st, _, diag_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "lsp_diagnostics",
                "arguments": { "language": "rust", "path": "src/lib.rs" }
            }
        })),
    )
    .await;
    assert_eq!(diag_st, StatusCode::OK, "{diag_val}");
    assert_eq!(diag_val["result"]["isError"], json!(false), "{diag_val}");
    let diag_ev = &diag_val["result"]["structuredContent"]["evidence"];
    assert_eq!(diag_ev["status"], "ok");
    assert_eq!(diag_ev["source"], LSP_EVIDENCE_SOURCE);
    assert_eq!(diag_ev["totalCount"], 1);
    assert_eq!(
        diag_ev["items"][0]["fileSha256"].as_str().map(str::len),
        Some(64)
    );
    let diag_str = serde_json::to_string(&diag_val).expect("serialize diag");
    assert!(
        !diag_str.contains("ghp_ls7SecretDiagnosticToken1234567890"),
        "diagnostics must redact plaintext secrets: {diag_str}"
    );

    db.set_policy_flag("estop", "1").expect("set estop");
    assert!(
        maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &diag_manager,
            data_dir: &data,
            settings: Some(&enabled_settings),
            session_id: "sess-estop",
            project_id: Some("proj-ls7"),
            worktree_root: &worktree,
            provider: SupportedProvider::Agy,
            isolation: IsolationScope::Session,
            permission: writable,
        })
        .await
        .is_none(),
        "estop=1 must prevent new bridge attachment"
    );

    let (estop_st, _, estop_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "lsp_diagnostics",
                "arguments": { "language": "rust", "path": "src/lib.rs" }
            }
        })),
    )
    .await;
    assert_eq!(estop_st, StatusCode::OK);
    assert_eq!(estop_val["error"]["data"]["code"], "estop_active");
    assert_eq!(estop_val["error"]["data"]["status"], "disabled_fallback");
    assert_eq!(
        estop_val["error"]["data"]["fallbackTools"],
        json!(["Read", "Grep", "Glob"])
    );

    drop(bridge);
    let _ = shutdown_tx.send(true);
    disabled_manager.shutdown().await;
    diag_manager.shutdown().await;
    let _ = fs::remove_dir_all(root);
}
