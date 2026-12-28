#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::lsp_manager::bridge::{
    ActiveLspBridgeMcp, LSP_BRIDGE_TOOLS, LSP_TOOL_IMPACT, LSP_TOOL_TYPE_DEFINITION,
    SessionLspBridgeInput, maybe_prepare_session_lsp_bridge_mcp,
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
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::sync::watch;
use uuid::Uuid;

const TOKEN: &str = "lsp-ls4-impact-e2e-token-0123456789abcdef";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);
const SECRET: &str = "sk-ant-api03-ls4-secret-do-not-leak";
const LIB_RS: &str = "pub fn ls4_target() {}\nls4_target();\n";
const A_RS: &str = "use crate::ls4_target;\nls4_target();\n";
const B_RS: &str =
    "const K: &str = \"sk-ant-api03-ls4-secret-do-not-leak\"; fn b() { ls4_target(); }\n";
const TYPES_RS: &str = "pub struct Ls4Type;\n";

const FAKE_LS4_LSP_JS: &str = r#"
const mode = process.argv[2] || "full";
let buf = Buffer.alloc(0);
function send(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}
function loc(uri, line, start, end) {
  return { uri, range: { start: { line, character: start }, end: { line, character: end } } };
}
function handle(msg) {
  const { id, method, params } = msg;
  if (method === "initialize") {
    require("node:fs").writeFileSync(require("node:path").join(__dirname, "init.json"), JSON.stringify({
      options: params.initializationOptions,
      cache: process.env.XDG_CACHE_HOME,
      target: process.env.CARGO_TARGET_DIR
    }));
    send({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          positionEncoding: "utf-16",
          definitionProvider: true,
          referencesProvider: mode !== "no_refs",
          typeDefinitionProvider: mode === "full",
          hoverProvider: false,
          documentSymbolProvider: false,
          workspaceSymbolProvider: false,
          diagnosticProvider: false,
          textDocumentSync: 0
        }
      }
    });
  } else if (method === "textDocument/definition") {
    send({ jsonrpc: "2.0", id, result: [loc(params.textDocument.uri, 0, 7, 17)] });
  } else if (method === "textDocument/typeDefinition" && mode === "full") {
    const base = params.textDocument.uri.replace(/\/[^/]*$/, "");
    send({
      jsonrpc: "2.0",
      id,
      result: [{
        targetUri: `${base}/types.rs`,
        targetRange: { start: { line: 0, character: 0 }, end: { line: 0, character: 19 } },
        targetSelectionRange: { start: { line: 0, character: 11 }, end: { line: 0, character: 18 } }
      }]
    });
  } else if (method === "textDocument/references" && mode !== "no_refs") {
    const uri = params.textDocument.uri;
    const base = uri.replace(/\/[^/]*$/, "");
    const refs = [
      loc(uri, 1, 0, 10),
      loc(`${base}/a.rs`, 0, 11, 21),
      loc(`${base}/a.rs`, 1, 0, 10),
      loc(`${base}/b.rs`, 0, 61, 71),
      loc("file:///etc/passwd", 0, 0, 1)
    ];
    if (params.context && params.context.includeDeclaration) {
      refs.push(loc(uri, 0, 7, 17));
    }
    send({ jsonrpc: "2.0", id, result: refs });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: `unsupported method must never be dispatched: ${method}` }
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
                "Offline LS4 test forbids network artifact downloads",
            ))
        })
    }
}

async fn send_http(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let payload = match body {
        Some(val) => {
            builder = builder.header("content-type", "application/json");
            Bytes::from(serde_json::to_vec(&val).expect("serialize body"))
        }
        None => Bytes::new(),
    };
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = tokio::time::timeout(REQ_TIMEOUT, sender.send_request(req))
        .await
        .expect("http timeout")
        .expect("http response");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&raw).unwrap_or_else(|_| json!({})),
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write_worktree(worktree: &Path) {
    fs::create_dir_all(worktree.join("src")).expect("mkdir src");
    fs::create_dir_all(worktree.join(".git")).expect("mkdir .git");
    fs::write(worktree.join("src/lib.rs"), LIB_RS).expect("write lib.rs");
    fs::write(worktree.join("src/a.rs"), A_RS).expect("write a.rs");
    fs::write(worktree.join("src/b.rs"), B_RS).expect("write b.rs");
    fs::write(worktree.join("src/types.rs"), TYPES_RS).expect("write types.rs");
    fs::write(worktree.join(".git/config"), "[core]\n").expect("write .git/config");
}

fn assert_worktree_untouched(worktree: &Path) {
    for (rel, expected) in [
        ("src/lib.rs", LIB_RS),
        ("src/a.rs", A_RS),
        ("src/b.rs", B_RS),
        ("src/types.rs", TYPES_RS),
    ] {
        assert_eq!(
            fs::read_to_string(worktree.join(rel)).expect("read worktree file"),
            expected,
            "read-only LS4 queries must not modify {rel}"
        );
    }
}

fn managed_install_count(data: &Path) -> usize {
    let dir = data.join("tools").join("lsp");
    if !dir.exists() {
        return 0;
    }
    fs::read_dir(dir)
        .map(|entries| entries.flatten().count())
        .unwrap_or(0)
}

struct BridgeFixture {
    root: PathBuf,
    data: PathBuf,
    worktree: PathBuf,
    manager: Arc<LspManager>,
    bridge: ActiveLspBridgeMcp,
    _shutdown: watch::Sender<bool>,
}

impl BridgeFixture {
    async fn start(mode: &str) -> Self {
        let root = std::env::temp_dir().join(format!("af-ls4-{mode}-{}", Uuid::new_v4()));
        let data = root.join("data");
        let worktree = root.join("worktree");
        fs::create_dir_all(&data).expect("mkdir data");
        write_worktree(&worktree);
        fs::write(root.join("outside.rs"), "pub fn outside() {}\n").expect("write outside");
        let script = root.join("fake-ls4-lsp.js");
        fs::write(&script, FAKE_LS4_LSP_JS).expect("write fake lsp");

        let db = Arc::new(
            DeskDb::open(
                &root.join("desk.sqlite"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open test db"),
        );
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut cfg = LspManagerConfig::default();
        cfg.binary_overrides.insert(
            LspLanguage::Rust,
            BinarySpec {
                binary: PathBuf::from("node"),
                args: vec![script.display().to_string(), mode.to_string()],
            },
        );
        fs::write(
            data.join("settings.json"),
            serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
        )
        .expect("write settings.json");
        let manager = LspManager::start_with_options(
            data.clone(),
            format!("host-ls4-{mode}"),
            cfg,
            Arc::new(SystemRssSampler),
            Arc::new(StrictOfflineRejectSource),
            shutdown_rx,
            Some(db),
        );
        let writable = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let settings = json!({ "lsp": { "enabled": true } });
        let bridge = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &manager,
            data_dir: &data,
            settings: Some(&settings),
            session_id: &format!("sess-ls4-{mode}"),
            project_id: Some("proj-ls4"),
            worktree_root: &worktree,
            provider: SupportedProvider::Claude,
            isolation: IsolationScope::Session,
            permission: writable,
        })
        .await
        .expect("afdesk_lsp bridge attaches for writable session");
        Self {
            root,
            data,
            worktree,
            manager,
            bridge,
            _shutdown: shutdown_tx,
        }
    }

    fn port(&self) -> u16 {
        self.bridge
            .attachment
            .url
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.split('/').next())
            .expect("bridge port")
            .parse()
            .expect("parse port")
    }

    async fn rpc(&self, id: u64, method: &str, params: Option<Value>) -> Value {
        let bearer = format!("Bearer {}", self.bridge.attachment.token);
        let mut body = json!({ "jsonrpc": "2.0", "id": id, "method": method });
        if let Some(p) = params {
            body["params"] = p;
        }
        let (st, val) = send_http(
            self.port(),
            Method::POST,
            "/mcp",
            &[("authorization", bearer.as_str())],
            Some(body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{method}: {val}");
        val
    }

    async fn tool_names(&self, id: u64) -> Vec<String> {
        let val = self.rpc(id, "tools/list", None).await;
        let tools = val["result"]["tools"].as_array().expect("tools array");
        for tool in tools {
            assert_eq!(tool["annotations"]["readOnlyHint"], json!(true));
            assert_eq!(tool["annotations"]["destructiveHint"], json!(false));
        }
        tools
            .iter()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect()
    }

    async fn call(&self, id: u64, tool: &str, args: Value) -> Value {
        self.rpc(
            id,
            "tools/call",
            Some(json!({ "name": tool, "arguments": args })),
        )
        .await
    }

    async fn shutdown(self) {
        self.manager.shutdown().await;
        drop(self.bridge);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn position_args() -> Value {
    json!({ "language": "rust", "path": "src/lib.rs", "line": 0, "character": 7 })
}

#[tokio::test]
async fn ls4_real_server_query_route_gates_new_operations_fail_closed_with_zero_installs() {
    let root = std::env::temp_dir().join(format!("af-ls4-route-{}", Uuid::new_v4()));
    let data = root.join("data");
    let lock = root.join("lock");
    let home = root.join("home");
    let bin = root.join("bin");
    let worktree = root.join("worktree");
    for dir in [&data, &lock, &home, &bin] {
        fs::create_dir_all(dir).expect("mkdir fixture");
    }
    write_worktree(&worktree);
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
        version: "lsp-ls4-e2e-test".into(),
        instance_id: format!("inst-lsp-ls4-{}", Uuid::new_v4()),
        attach_port: Some(0),
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv: RunningServer = spawn_server_with_isolated_discovery(cfg, home, bin, true)
        .await
        .expect("spawn real af-desk-server");
    let port = srv.port();
    let auth = format!("Bearer {TOKEN}");
    let owner = [("authorization", auth.as_str())];
    let worktree_str = worktree.display().to_string();

    for operation in ["type_definition", "impact"] {
        let (st, body) = send_http(
            port,
            Method::POST,
            "/api/lsp/query",
            &[],
            Some(json!({
                "language": "rust",
                "worktreeRoot": worktree_str,
                "operation": operation,
                "path": "src/lib.rs",
                "line": 0,
                "character": 7
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::UNAUTHORIZED,
            "{operation} without owner auth: {body}"
        );

        let (st, body) = send_http(
            port,
            Method::POST,
            "/api/lsp/query",
            &owner,
            Some(json!({
                "language": "rust",
                "worktreeRoot": worktree_str,
                "operation": operation,
                "path": "src/lib.rs",
                "line": 0,
                "character": 7
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::SERVICE_UNAVAILABLE,
            "{operation} must fail closed while lsp.manager is disabled: {body}"
        );
        assert_eq!(body["error"]["code"], "capability_unavailable");
        assert_eq!(body["error"]["capability"], "lsp.manager");
    }

    fs::write(
        data.join("settings.json"),
        serde_json::to_vec_pretty(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");

    for operation in ["type_definition", "impact"] {
        for forbidden in [
            "workspace/applyEdit",
            "textDocument/rename",
            "workspace/executeCommand",
        ] {
            let (st, body) = send_http(
                port,
                Method::POST,
                "/api/lsp/query",
                &owner,
                Some(json!({
                    "language": "rust",
                    "worktreeRoot": worktree_str,
                    "operation": operation,
                    "rawMethod": forbidden,
                    "path": "src/lib.rs",
                    "line": 0,
                    "character": 7
                })),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "{operation}/{forbidden} must be rejected: {body}"
            );
            assert_eq!(body["error"]["code"], "lsp_write_forbidden");
        }
    }

    for bogus in ["rename", "apply_edit", "pre_edit_write"] {
        let (st, body) = send_http(
            port,
            Method::POST,
            "/api/lsp/query",
            &owner,
            Some(json!({
                "language": "rust",
                "worktreeRoot": worktree_str,
                "operation": bogus,
                "path": "src/lib.rs"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bogus}: {body}");
        assert_eq!(body["error"]["code"], "invalid_lsp_request");
    }

    let (st, status) = send_http(port, Method::GET, "/api/lsp/status", &owner, None).await;
    assert_eq!(st, StatusCode::OK, "{status}");

    assert_eq!(
        managed_install_count(&data),
        0,
        "headless queries without an approval surface must install nothing"
    );
    assert_worktree_untouched(&worktree);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls4_bridge_type_definition_and_complete_pre_edit_impact_with_bounded_hashed_evidence() {
    let fx = BridgeFixture::start("full").await;

    assert!(
        fx.bridge
            .attachment
            .allowed_tool_names
            .iter()
            .any(|n| n == LSP_TOOL_IMPACT)
    );
    assert!(
        fx.bridge
            .attachment
            .allowed_tool_names
            .iter()
            .any(|n| n == LSP_TOOL_TYPE_DEFINITION)
    );
    let writable = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let account_env = AccountRuntimeEnv::default();
    let instructions = TurnInstructions::empty();
    match SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "ls4 claude",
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
        lsp_bridge_mcp: Some(fx.bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&fx.worktree),
    }) {
        TurnTransport::OneShotCli { spawn, .. } => {
            for tool in [LSP_TOOL_TYPE_DEFINITION, LSP_TOOL_IMPACT] {
                let needle = format!("mcp__afdesk_lsp__{tool}");
                assert!(
                    spawn.args.iter().any(|a| a.contains(&needle)),
                    "claude allowlist must include {needle}"
                );
            }
        }
        other => panic!("expected claude one-shot, got {other:?}"),
    }

    let pre = fx.tool_names(1).await;
    assert_eq!(pre, LSP_BRIDGE_TOOLS.to_vec());

    let typedef = fx.call(2, LSP_TOOL_TYPE_DEFINITION, position_args()).await;
    assert_eq!(typedef["result"]["isError"], json!(false), "{typedef}");
    let sc = &typedef["result"]["structuredContent"];
    assert_eq!(sc["source"], LSP_EVIDENCE_SOURCE);
    assert_eq!(sc["result"]["operation"], "type_definition");
    assert_eq!(sc["result"]["supported"], json!(true));
    assert_eq!(
        sc["result"]["advertisedCapabilities"]["typeDefinition"],
        json!(true)
    );
    let ev = &sc["evidence"];
    assert_eq!(ev["status"], "ok", "{typedef}");
    assert_eq!(ev["operation"], "type_definition");
    assert_eq!(ev["items"][0]["relativePath"], "src/types.rs");
    assert_eq!(
        ev["items"][0]["fileSha256"],
        sha256_hex(TYPES_RS.as_bytes())
    );
    assert_eq!(ev["items"][0]["range"]["startCharacter"], json!(11));
    assert_eq!(ev["items"][0]["snippet"], "pub struct Ls4Type;");

    let impact = fx.call(3, LSP_TOOL_IMPACT, position_args()).await;
    assert_eq!(impact["result"]["isError"], json!(false), "{impact}");
    let text = serde_json::to_string(&impact).expect("serialize impact");
    assert!(
        !text.contains(SECRET),
        "impact evidence must redact secrets: {text}"
    );
    assert!(
        !text.contains("/etc/passwd"),
        "out-of-worktree refs must be dropped"
    );
    let sc = &impact["result"]["structuredContent"];
    let summary = &sc["result"]["impact"];
    assert_eq!(sc["result"]["operation"], "impact");
    assert_eq!(summary["status"], "complete", "{impact}");
    assert_eq!(summary["missingOperations"], json!([]));
    assert_eq!(summary["originPath"], "src/lib.rs");
    assert_eq!(summary["referenceCount"], json!(4));
    assert_eq!(summary["affectedFileCount"], json!(3));
    assert_eq!(summary["crossFile"], json!(true));
    assert_eq!(summary["affectedFiles"][0]["path"], "src/a.rs");
    assert_eq!(summary["affectedFiles"][0]["referenceCount"], json!(2));
    assert_eq!(summary["definitions"][0]["path"], "src/lib.rs");
    assert_eq!(summary["typeDefinitions"][0]["path"], "src/types.rs");
    let ev = &sc["evidence"];
    assert_eq!(ev["status"], "ok");
    assert_eq!(ev["operation"], "impact");
    assert_eq!(ev["totalCount"], json!(4));
    assert_eq!(ev["impact"]["status"], "complete");
    for item in ev["items"].as_array().expect("impact evidence items") {
        assert_eq!(item["fileSha256"].as_str().map(str::len), Some(64));
    }
    let b_item = ev["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["relativePath"] == "src/b.rs")
        .expect("b.rs evidence item");
    assert_eq!(b_item["fileSha256"], sha256_hex(B_RS.as_bytes()));

    let mut with_decl = position_args();
    with_decl["includeDeclaration"] = json!(true);
    with_decl["maxItems"] = json!(1);
    let bounded = fx.call(4, LSP_TOOL_IMPACT, with_decl).await;
    let sc = &bounded["result"]["structuredContent"];
    assert_eq!(sc["result"]["impact"]["referenceCount"], json!(5));
    assert_eq!(sc["result"]["impact"]["affectedFileCount"], json!(3));
    assert_eq!(
        sc["result"]["impact"]["affectedFiles"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(sc["result"]["impact"]["truncated"], json!(true));
    assert_eq!(sc["result"]["locations"].as_array().map(Vec::len), Some(1));
    assert_eq!(sc["evidence"]["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(sc["evidence"]["truncated"], json!(true));

    let mut raw_write = position_args();
    raw_write["rawMethod"] = json!("textDocument/rename");
    let rejected = fx.call(5, LSP_TOOL_IMPACT, raw_write).await;
    assert_eq!(rejected["error"]["data"]["code"], "lsp_write_forbidden");

    let mut other_root = position_args();
    other_root["worktreeRoot"] = json!(fx.root.display().to_string());
    let scoped = fx.call(6, LSP_TOOL_IMPACT, other_root).await;
    assert_eq!(scoped["error"]["data"]["code"], "worktree_scope_mismatch");

    for escaped in ["../outside.rs", ".git/config"] {
        let mut args = position_args();
        args["path"] = json!(escaped);
        let blocked = fx.call(7, LSP_TOOL_IMPACT, args).await;
        assert_eq!(
            blocked["result"]["isError"],
            json!(true),
            "{escaped}: {blocked}"
        );
        assert_eq!(
            blocked["result"]["structuredContent"]["fallbackTools"],
            json!(["Read", "Grep", "Glob"])
        );
    }

    let post = fx.tool_names(8).await;
    assert_eq!(
        post,
        vec![
            "lsp_definition",
            "lsp_references",
            LSP_TOOL_TYPE_DEFINITION,
            LSP_TOOL_IMPACT
        ]
    );

    let init: Value =
        serde_json::from_slice(&fs::read(fx.root.join("init.json")).unwrap()).unwrap();
    let options = &init["options"];
    assert_eq!(options["cargo"]["extraArgs"], json!(["--frozen"]));
    assert_eq!(options["cargo"]["buildScripts"]["enable"], false);
    assert_eq!(options["procMacro"]["enable"], false);
    assert_eq!(options["checkOnSave"], false);
    let cache = Path::new(init["cache"].as_str().unwrap());
    assert!(cache.starts_with(fx.data.join("lsp-cache")));
    assert_eq!(
        Path::new(init["target"].as_str().unwrap()),
        cache.join("target")
    );
    assert_worktree_untouched(&fx.worktree);
    assert_eq!(managed_install_count(&fx.data), 0);
    fx.shutdown().await;
}

#[tokio::test]
async fn ls4_bridge_distinguishes_partial_impact_and_unsupported_type_definition_and_impact() {
    let partial = BridgeFixture::start("partial").await;
    let typedef = partial
        .call(1, LSP_TOOL_TYPE_DEFINITION, position_args())
        .await;
    assert_eq!(typedef["result"]["isError"], json!(false), "{typedef}");
    let sc = &typedef["result"]["structuredContent"];
    assert_eq!(sc["result"]["supported"], json!(false));
    assert_eq!(sc["evidence"]["status"], "unsupported");
    assert_eq!(
        sc["evidence"]["fallbackTools"],
        json!(["Read", "Grep", "Glob"])
    );

    let impact = partial.call(2, LSP_TOOL_IMPACT, position_args()).await;
    let sc = &impact["result"]["structuredContent"];
    assert_eq!(sc["result"]["supported"], json!(true), "{impact}");
    assert_eq!(sc["result"]["impact"]["status"], "partial");
    assert_eq!(
        sc["result"]["impact"]["missingOperations"],
        json!(["type_definition"])
    );
    assert_eq!(sc["result"]["impact"]["typeDefinitions"], json!([]));
    assert_eq!(sc["result"]["impact"]["referenceCount"], json!(4));
    assert_eq!(sc["evidence"]["status"], "ok");

    let post = partial.tool_names(3).await;
    assert!(post.iter().any(|n| n == LSP_TOOL_IMPACT), "{post:?}");
    assert!(
        !post.iter().any(|n| n == LSP_TOOL_TYPE_DEFINITION),
        "{post:?}"
    );
    assert_worktree_untouched(&partial.worktree);
    assert_eq!(managed_install_count(&partial.data), 0);
    partial.shutdown().await;

    let no_refs = BridgeFixture::start("no_refs").await;
    let impact = no_refs.call(1, LSP_TOOL_IMPACT, position_args()).await;
    assert_eq!(impact["result"]["isError"], json!(false), "{impact}");
    let sc = &impact["result"]["structuredContent"];
    assert_eq!(sc["result"]["supported"], json!(false));
    assert!(sc["result"].get("impact").is_none(), "{impact}");
    assert_eq!(sc["evidence"]["status"], "unsupported");
    assert_eq!(
        sc["evidence"]["fallbackTools"],
        json!(["Read", "Grep", "Glob"])
    );
    let post = no_refs.tool_names(2).await;
    assert_eq!(post, vec!["lsp_definition"]);
    assert_worktree_untouched(&no_refs.worktree);
    assert_eq!(managed_install_count(&no_refs.data), 0);
    no_refs.shutdown().await;
}
