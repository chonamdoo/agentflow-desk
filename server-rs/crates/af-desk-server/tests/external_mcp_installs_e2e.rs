#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::mcp_marketplace_runtime::{
    ExternalMcpScope, cleanup_stale_external_mcp_files,
    maybe_prepare_external_mcp_installs_with_class_b_off, run_installed_test,
};
use af_desk_server::mcp_schema_compat::{
    ExternalMcpAttributionHint, ExternalMcpPreflightInput,
    attribute_agy_invalid_argument_error_with_class_b_off, is_class_b_off_value,
    preflight_external_mcp_server_with_class_b_off, sanitize_tool_definitions_with_class_b_off,
    validate_tool_list_schemas_with_class_b_off,
};
use af_desk_server::providers::{
    AccountRuntimeEnv, BotTurnContext, BotWriteMode, ExternalMcpServer, ExternalMcpTransport,
    IsolationScope, ResolvedPermission, SupportedProvider, TurnInstructions, TurnRequest,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use af_desk_server::session_runner::{
    SpawnTurnParams, ToolProfile, TurnPermissionPolicy, spawn_session_turn,
};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "external-mcp-e2e-test-token-0123456789abcdef0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-ext-mcp-e2e-{label}-{}-{n}-{ns}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct TestServer {
    port: u16,
    data_dir: PathBuf,
    root_dir: PathBuf,
    state: Arc<ServerState>,
    task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    async fn start(label: &str) -> Self {
        let root_dir = temp_dir(label);
        let data_dir = root_dir.join("data");
        let lock_dir = root_dir.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.7.15-ext-mcp".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            instance_id: format!("inst-ext-mcp-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(cfg, port, None)
                .await
                .expect("from_config"),
        );
        let signals = ShutdownSignals::register().expect("signals");
        let srv_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });
        Self {
            port,
            data_dir,
            root_dir,
            state,
            task,
        }
    }

    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let raw = body
            .map(|v| serde_json::to_vec(&v).expect("encode"))
            .unwrap_or_default();
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, format!("127.0.0.1:{}", self.port))
            .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"));
        if !raw.is_empty() {
            req = req.header(CONTENT_TYPE, "application/json");
        }
        let resp = sender
            .send_request(req.body(Full::new(Bytes::from(raw))).expect("req"))
            .await
            .expect("send");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, parsed)
    }

    fn shutdown(self) {
        let _ = self.state.shutdown_tx.send(true);
        self.task.abort();
        let _ = fs::remove_dir_all(&self.root_dir);
    }
}

fn write_executable_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    }
    path
}

#[tokio::test]
async fn external_mcp_installs_enforce_allowlist_vault_permissions_and_3_provider_wiring() {
    let srv = TestServer::start("allowlist-3p").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let vault = srv.state.batch3_state.vault().expect("vault");

    let good_stdio = write_executable_script(
        &srv.root_dir,
        "good-mcp.sh",
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"good-mcp","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"search_docs","description":"Search docs","inputSchema":{"type":"object","properties":{"q":{"type":"string"}},"required":["q"]}}]}}\n'
      exit 0 ;;
  esac
done
"#,
    );

    let (st1, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "ext-global",
                "catalogId": "custom",
                "name": "Ext Global",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "docs_knowledge",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "enabled": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": good_stdio.display().to_string(),
                    "args": ["--mode", "ro"]
                },
                "secrets": { "GLOBAL_MCP_TOKEN": "secret-global-token-001" },
                "targetProviders": ["claude", "codex", "agy"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st1, StatusCode::CREATED);

    let (test1_st, test1_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/installs/ext-global/test",
            Some(json!({})),
        )
        .await;
    assert_eq!(test1_st, StatusCode::OK);
    assert_eq!(test1_body["install"]["lastTestOk"], true, "{test1_body}");

    let (st_disabled, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "ext-disabled",
                "catalogId": "custom",
                "name": "Disabled MCP",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "enabled": false,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": good_stdio.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude", "codex", "agy"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st_disabled, StatusCode::CREATED);
    srv.send(
        Method::POST,
        "/api/mcp-marketplace/installs/ext-disabled/test",
        Some(json!({})),
    )
    .await;

    let (st_untested, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "ext-untested",
                "catalogId": "custom",
                "name": "Untested MCP",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "enabled": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": good_stdio.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude", "codex", "agy"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st_untested, StatusCode::CREATED);

    let (st_bot_http, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "ext-bot-http",
                "catalogId": "custom",
                "name": "Bot Only HTTP",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "streamable-http",
                "riskTier": "mutating_requires_approval",
                "pinnedVersion": "1.0.0",
                "enabled": true,
                "specWithoutSecrets": {
                    "type": "http",
                    "url": "https://mcp.example.com/bot-a"
                },
                "secrets": { "Authorization": "bot-http-secret-777" },
                "targetProviders": ["codex", "agy"],
                "targetBotIds": ["bot-alpha"]
            })),
        )
        .await;
    assert_eq!(st_bot_http, StatusCode::CREATED);
    db.record_mcp_install_test_result(
        "ext-bot-http",
        true,
        None,
        Some(&"a".repeat(64)),
        &[json!({ "name": "mutate_ticket", "description": "Mutate" })],
    )
    .expect("mark tested");

    let session_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let claude_session_mcp = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Claude,
            isolation: IsolationScope::Session,
            permission: session_perm,
            bot_id: None,
        },
        false,
    )
    .await
    .expect("claude session must attach ext-global");
    assert_eq!(claude_session_mcp.attachment.servers.len(), 1);
    assert_eq!(
        claude_session_mcp.attachment.servers[0].install_id,
        "ext-global"
    );
    let cfg_path = claude_session_mcp
        .attachment
        .mcp_config_path
        .clone()
        .expect("claude config path");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&cfg_path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let cfg_json: Value =
        serde_json::from_str(&fs::read_to_string(&cfg_path).expect("read cfg")).expect("json");
    assert_eq!(
        cfg_json["mcpServers"]["ext-global"]["env"]["GLOBAL_MCP_TOKEN"],
        "secret-global-token-001"
    );

    let instructions = TurnInstructions::empty();
    let env = AccountRuntimeEnv::default();
    let claude_launch = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "hi",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: session_perm,
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        skill_mcp: None,
        external_mcp: Some(claude_session_mcp.attachment.clone()),
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let claude_args = &claude_launch.spawn_spec().args;
    assert!(claude_args.iter().any(|a| a == "--strict-mcp-config"));
    assert!(
        claude_args
            .windows(2)
            .any(|w| w == ["--mcp-config", &cfg_path.display().to_string()])
    );
    assert!(
        !claude_args
            .iter()
            .any(|a| a.contains("secret-global-token-001")),
        "Claude argv must never leak vault secret"
    );
    drop(claude_session_mcp);
    assert!(!cfg_path.exists(), "RAII drop must delete 0600 file");

    let bot_write_perm = af_desk_server::providers::resolve_bot_turn_permission(
        af_desk_server::providers::BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::WorkspaceWrite,
            context: BotTurnContext::Direct,
            cwd_kind: af_desk_server::workspace_isolation::BotCwdKind::Isolated,
        },
    )
    .permission;
    let codex_bot_a = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Codex,
            isolation: IsolationScope::Bot,
            permission: bot_write_perm,
            bot_id: Some("bot-alpha"),
        },
        false,
    )
    .await
    .expect("bot-alpha codex attaches both ext-global and ext-bot-http");
    assert_eq!(codex_bot_a.attachment.servers.len(), 2);

    let codex_bot_b = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Codex,
            isolation: IsolationScope::Bot,
            permission: bot_write_perm,
            bot_id: Some("bot-beta"),
        },
        false,
    )
    .await
    .expect("bot-beta codex attaches only ext-global");
    assert_eq!(codex_bot_b.attachment.servers.len(), 1);
    assert_eq!(codex_bot_b.attachment.servers[0].install_id, "ext-global");

    let codex_launch = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "hi",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bot_write_perm,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        skill_mcp: None,
        external_mcp: Some(codex_bot_a.attachment.clone()),
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let codex_spec = codex_launch.spawn_spec();
    let sep_pos = codex_spec
        .args
        .iter()
        .position(|a| a == "--")
        .expect("codex bot -- separator");
    let http_url_pos = codex_spec
        .args
        .iter()
        .position(|a| a == "mcp_servers.ext-bot-http.url=\"https://mcp.example.com/bot-a\"")
        .expect("ext-bot-http url");
    assert!(http_url_pos < sep_pos);
    assert!(
        codex_spec
            .args
            .iter()
            .any(|a| a == "mcp_servers.ext-global.env_vars=[\"GLOBAL_MCP_TOKEN\"]")
    );
    assert_eq!(
        codex_spec.env.get("GLOBAL_MCP_TOKEN").map(String::as_str),
        Some("secret-global-token-001")
    );
    assert!(
        !codex_spec
            .args
            .iter()
            .any(|a| a.contains("secret-global-token-001") || a.contains("bot-http-secret-777")),
        "Codex argv must never expose vault secrets"
    );

    let agy_bot_a = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Agy,
            isolation: IsolationScope::Bot,
            permission: bot_write_perm,
            bot_id: Some("bot-alpha"),
        },
        false,
    )
    .await
    .expect("agy bot-alpha");
    let agy_launch = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "hi",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bot_write_perm,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        skill_mcp: None,
        external_mcp: Some(agy_bot_a.attachment.clone()),
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    assert!(
        agy_launch
            .spawn_spec()
            .args
            .iter()
            .any(|a| a == "--process-per-session")
    );
    assert!(
        !af_desk_server::providers::read_only_supported(None, SupportedProvider::Agy),
        "ProvidersAgyReadOnly must remain disabled"
    );

    let blocked_cases = [
        (
            ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
            ),
            IsolationScope::Session,
            None,
        ),
        (
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                true,
            ),
            IsolationScope::Session,
            None,
        ),
        (
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::ReadOnly,
                false,
            ),
            IsolationScope::Session,
            None,
        ),
        (
            af_desk_server::providers::resolve_bot_turn_permission(
                af_desk_server::providers::BotTurnPermissionInput {
                    profile: ToolProfile::ReadOnlyExplorer,
                    write_mode: BotWriteMode::WorkspaceWrite,
                    context: BotTurnContext::Routine,
                    cwd_kind: af_desk_server::workspace_isolation::BotCwdKind::Isolated,
                },
            )
            .permission,
            IsolationScope::Bot,
            Some("bot-alpha"),
        ),
    ];
    for (perm, scope, bid) in blocked_cases {
        for provider in SupportedProvider::ALL {
            let loaded = maybe_prepare_external_mcp_installs_with_class_b_off(
                &db,
                &srv.data_dir,
                Some(Arc::clone(&vault)),
                ExternalMcpScope {
                    provider,
                    isolation: scope,
                    permission: perm,
                    bot_id: bid,
                },
                false,
            )
            .await;
            assert!(
                loaded.is_none(),
                "blocked permission {perm:?} scope {scope:?} provider {provider:?} must attach 0 external installs"
            );
        }
    }

    let stale_tmp = srv.data_dir.join("tmp");
    fs::create_dir_all(&stale_tmp).expect("mkdir tmp");
    let stale_file = stale_tmp.join("afdesk-external-mcp-stale.json");
    fs::write(&stale_file, "{}").expect("write stale");
    assert_eq!(cleanup_stale_external_mcp_files(&srv.data_dir), 1);
    assert!(!stale_file.exists());

    srv.shutdown();
}

#[tokio::test]
async fn class_b_schema_guard_catches_empty_enum_attributes_agy_error_and_survives_class_b_off() {
    let srv = TestServer::start("class-b-guard").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let vault = srv.state.batch3_state.vault().expect("vault");

    let bad_enum_script = write_executable_script(
        &srv.root_dir,
        "bad-enum-mcp.sh",
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"bad-enum-mcp","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"broken_tool","description":"Broken enum","inputSchema":{"type":"object","properties":{"kind":{"type":"string","enum":[]}}}}]}}\n'
      exit 0 ;;
  esac
done
"#,
    );

    let (st_bad, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "ext-bad-enum",
                "catalogId": "custom",
                "name": "Bad Enum MCP",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "enabled": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": bad_enum_script.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude", "codex", "agy"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st_bad, StatusCode::CREATED);

    let (test_bad_st, test_bad_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/installs/ext-bad-enum/test",
            Some(json!({})),
        )
        .await;
    assert_eq!(test_bad_st, StatusCode::OK);
    assert_eq!(test_bad_body["result"]["ok"], false, "{test_bad_body}");
    assert_eq!(test_bad_body["result"]["stage"], "schema_validation");
    assert_eq!(test_bad_body["install"]["lastTestOk"], false);

    let bad_install = db.get_mcp_install("ext-bad-enum").expect("get bad install");
    let raw_tools = vec![json!({
        "name": "broken_tool",
        "inputSchema": {
            "type": "object",
            "properties": { "kind": { "type": "string", "enum": [] } }
        }
    })];
    assert!(validate_tool_list_schemas_with_class_b_off(&raw_tools, false).is_err());
    assert!(validate_tool_list_schemas_with_class_b_off(&raw_tools, true).is_ok());

    let ok_tools = vec![json!({
        "name": "safe_tool",
        "inputSchema": { "type": "object", "properties": { "q": { "type": "string" } } }
    })];
    let probe_normal = run_installed_test(&bad_install, Some(vault.as_ref())).await;
    assert!(!probe_normal.ok);

    let good_script = write_executable_script(
        &srv.root_dir,
        "good-class-a.sh",
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"good-a","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"safe_tool","description":"Safe","inputSchema":{"type":"object","properties":{"q":{"type":"string"}}}}]}}\n'
      exit 0 ;;
  esac
done
"#,
    );
    srv.send(
        Method::POST,
        "/api/mcp-marketplace/install",
        Some(json!({
            "installId": "ext-good-a",
            "catalogId": "custom",
            "name": "Good Class A",
            "publisher": "test",
            "trustTier": "community_pinned",
            "category": "dev_code",
            "transport": "stdio",
            "riskTier": "read_only",
            "pinnedVersion": "1.0.0",
            "enabled": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": good_script.display().to_string(),
                "args": []
            },
            "secrets": { "GOOD_A_SECRET": "class-a-secret-42" },
            "targetProviders": ["agy", "claude", "codex"],
            "targetBotIds": []
        })),
    )
    .await;
    srv.send(
        Method::POST,
        "/api/mcp-marketplace/installs/ext-good-a/test",
        Some(json!({})),
    )
    .await;

    assert!(is_class_b_off_value(Some("1")));
    assert!(!is_class_b_off_value(Some("0")));

    let session_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let class_b_off_session = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Agy,
            isolation: IsolationScope::Session,
            permission: session_perm,
            bot_id: None,
        },
        true,
    )
    .await
    .expect("AFDESK_B_OFF=1 must keep Class A allowlisted external MCP loading intact");
    assert_eq!(class_b_off_session.attachment.servers.len(), 1);
    assert_eq!(
        class_b_off_session.attachment.servers[0].install_id,
        "ext-good-a"
    );

    let fake_agy = write_executable_script(
        &srv.root_dir,
        "agy",
        r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s-err-1"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":400,"message":"INVALID_ARGUMENT (code 400): GenerateContentRequest.tools[0].function_declarations[0] safe_tool: enum must not be empty"}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
  esac
done
"#,
    );
    *srv.state
        .batch3_state
        .test_provider_bin
        .lock()
        .expect("lock") = Some(fake_agy);
    let (sess_err, _) = db
        .create_session(&json!({
            "provider": "agy",
            "autonomy": "auto",
            "cwd": srv.root_dir.display().to_string()
        }))
        .expect("create agy session");
    let turn_err = db
        .append_session_turn_message(
            &sess_err.id,
            "messages",
            &json!({ "text": "run" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&srv.state.batch3_state),
        realtime: Arc::clone(&srv.state.batch4_state),
        data_dir: srv.data_dir.clone(),
        session: sess_err.clone(),
        thread_id: turn_err["threadId"].as_str().expect("tid").to_string(),
        turn_id: turn_err["turnId"].as_str().expect("trid").to_string(),
        prompt: "run".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_session(&sess_err.id).expect("sess").status == "idle" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "agy error turn timeout"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let snap = db.session_snapshot(&sess_err.id, None).expect("snapshot");
    let turn_err_val = snap.turns[0].error.as_ref().expect("turn error");
    let turn_err_msg = turn_err_val["message"].as_str().unwrap_or_default();
    assert!(
        turn_err_msg.contains("ext-good-a") && turn_err_msg.contains("tool=safe_tool"),
        "expected offending external MCP server attribution in: {turn_err_msg} (full error: {turn_err_val})"
    );

    let raw_err = "INVALID_ARGUMENT (code 400): safe_tool enum must not be empty";
    assert_eq!(
        attribute_agy_invalid_argument_error_with_class_b_off(
            raw_err,
            &class_b_off_session.attachment.attribution_hints(),
            true,
        ),
        raw_err
    );
    assert!(validate_tool_list_schemas_with_class_b_off(&ok_tools, false).is_ok());

    srv.shutdown();
}

#[tokio::test]
async fn spawn_session_turn_end_to_end_delivers_external_mcp_for_claude_codex_and_agy() {
    let dir = temp_dir("spawn-session-e2e");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = Arc::new(
        af_desk_db::DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("db"),
    );
    let state = Arc::new(af_desk_server::routes_batch3::Batch3State::default());
    let vault = Arc::new(af_desk_server::vault::ServerVault::new_for_runtime(Some(
        dir.clone(),
    )));
    vault
        .set_secret(
            "mcp.ext-e2e.E2E_TOKEN",
            "live-turn-vault-secret-999",
            af_desk_server::vault::PersistenceMode::MemoryOnly,
        )
        .expect("set secret");
    state.set_vault(Some(vault));
    let realtime = Arc::new(af_desk_server::event_hub::Batch4State::default());

    db.upsert_mcp_install(&json!({
        "installId": "ext-e2e",
        "catalogId": "custom",
        "name": "Ext E2E",
        "publisher": "test",
        "trustTier": "community_pinned",
        "category": "dev_code",
        "transport": "stdio",
        "riskTier": "read_only",
        "pinnedVersion": "1.0.0",
        "enabled": true,
        "specWithoutSecrets": {
            "type": "stdio",
            "command": "echo",
            "args": ["ok"]
        },
        "vaultRefs": { "E2E_TOKEN": "vault:mcp.ext-e2e.E2E_TOKEN" },
        "targetProviders": ["claude", "codex", "agy"],
        "targetBotIds": []
    }))
    .expect("upsert");
    db.record_mcp_install_test_result(
        "ext-e2e",
        true,
        None,
        Some(&"b".repeat(64)),
        &[json!({ "name": "ping_ext", "description": "Ping" })],
    )
    .expect("mark tested");

    let claude_capture = dir.join("claude-mcp-config-capture.json");
    let claude_argv_log = dir.join("claude-argv.log");
    let claude_cli = write_executable_script(
        &dir,
        "fake-claude",
        &format!(
            r#"#!/bin/sh
set -eu
cfg=""
prev=""
for a in "$@"; do
  printf '%s\n' "$a" >> "{}"
  if [ "$prev" = "--mcp-config" ]; then
    cfg="$a"
  fi
  prev="$a"
done
if [ -n "$cfg" ] && [ -f "$cfg" ]; then
  cat "$cfg" > "{}"
fi
printf '%s\n' '{{"type":"result","result":"claude ok"}}'
"#,
            claude_argv_log.display(),
            claude_capture.display()
        ),
    );
    *state.test_provider_bin.lock().expect("lock") = Some(claude_cli);

    let (sess_c, _) = db
        .create_session(&json!({
            "provider": "claude",
            "autonomy": "auto",
            "cwd": dir.display().to_string()
        }))
        .expect("create claude session");
    let turn_c = db
        .append_session_turn_message(
            &sess_c.id,
            "messages",
            &json!({ "text": "hello" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&state),
        realtime: Arc::clone(&realtime),
        data_dir: dir.clone(),
        session: sess_c.clone(),
        thread_id: turn_c["threadId"].as_str().expect("tid").to_string(),
        turn_id: turn_c["turnId"].as_str().expect("trid").to_string(),
        prompt: "hello".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_session(&sess_c.id).expect("sess").status == "idle" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "claude turn timeout"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let captured_cfg: Value =
        serde_json::from_str(&fs::read_to_string(&claude_capture).expect("captured cfg"))
            .expect("json");
    assert_eq!(
        captured_cfg["mcpServers"]["ext-e2e"]["env"]["E2E_TOKEN"],
        "live-turn-vault-secret-999"
    );
    let logged_argv = fs::read_to_string(&claude_argv_log).expect("argv log");
    assert!(logged_argv.contains("--mcp-config"));
    assert!(!logged_argv.contains("live-turn-vault-secret-999"));
    assert_eq!(cleanup_stale_external_mcp_files(&dir), 0);

    let agy_log = dir.join("agy-rpc.log");
    let agy_cli = write_executable_script(
        &dir,
        "fake-agy",
        &format!(
            r#"#!/bin/sh
while IFS= read -r line; do
  printf '%s\n' "$line" >> "{}"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-s-1"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-s-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy ok"}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0 ;;
  esac
done
"#,
            agy_log.display()
        ),
    );
    *state.test_provider_bin.lock().expect("lock") = Some(agy_cli);
    let (sess_a, _) = db
        .create_session(&json!({
            "provider": "agy",
            "autonomy": "auto",
            "cwd": dir.display().to_string()
        }))
        .expect("create agy session");
    let turn_a = db
        .append_session_turn_message(
            &sess_a.id,
            "messages",
            &json!({ "text": "hello" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&state),
        realtime: Arc::clone(&realtime),
        data_dir: dir.clone(),
        session: sess_a.clone(),
        thread_id: turn_a["threadId"].as_str().expect("tid").to_string(),
        turn_id: turn_a["turnId"].as_str().expect("trid").to_string(),
        prompt: "hello".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_session(&sess_a.id).expect("sess").status == "idle" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "agy turn timeout");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let agy_rpc = fs::read_to_string(&agy_log).expect("agy rpc");
    assert!(agy_rpc.contains("\"method\":\"session/new\""));
    assert!(agy_rpc.contains("\"name\":\"ext-e2e\""));
    assert!(agy_rpc.contains("live-turn-vault-secret-999"));

    let codex_argv_log = dir.join("codex-argv.log");
    let codex_env_log = dir.join("codex-env.log");
    let codex_cli = write_executable_script(
        &dir,
        "fake-codex",
        &format!(
            r#"#!/bin/sh
set -eu
for a in "$@"; do
  printf '%s\n' "$a" >> "{}"
done
printf '%s\n' "${{E2E_TOKEN:-}}" > "{}"
printf '%s\n' '{{"type":"thread.started","thread_id":"cx-e2e-1"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"codex ok"}}}}'
"#,
            codex_argv_log.display(),
            codex_env_log.display()
        ),
    );
    *state.test_provider_bin.lock().expect("lock") = Some(codex_cli);
    let (sess_x, _) = db
        .create_session(&json!({
            "provider": "codex",
            "autonomy": "auto",
            "cwd": dir.display().to_string()
        }))
        .expect("create codex session");
    let turn_x = db
        .append_session_turn_message(
            &sess_x.id,
            "messages",
            &json!({ "text": "hello" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&state),
        realtime: Arc::clone(&realtime),
        data_dir: dir.clone(),
        session: sess_x.clone(),
        thread_id: turn_x["threadId"].as_str().expect("tid").to_string(),
        turn_id: turn_x["turnId"].as_str().expect("trid").to_string(),
        prompt: "hello".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_session(&sess_x.id).expect("sess").status == "idle" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "codex turn timeout");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let codex_argv = fs::read_to_string(&codex_argv_log).expect("codex argv");
    assert!(codex_argv.contains("mcp_servers.ext-e2e.command=\"echo\""));
    assert!(codex_argv.contains("mcp_servers.ext-e2e.env_vars=[\"E2E_TOKEN\"]"));
    assert!(!codex_argv.contains("live-turn-vault-secret-999"));
    assert_eq!(
        fs::read_to_string(&codex_env_log)
            .expect("codex env")
            .trim(),
        "live-turn-vault-secret-999"
    );

    drop(db);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn class_b_sanitizer_preflight_attribution_and_permission_debug_redaction_work_end_to_end() {
    let mut defs = vec![json!({
        "name": "tool_a",
        "inputSchema": {
            "type": "object",
            "properties": {
                "": { "type": "string" },
                "empty_enum": { "type": "string", "enum": [] },
                "mixed_enum": { "type": "string", "enum": ["", "alpha", "  "] }
            },
            "required": ["", "mixed_enum"]
        }
    })];
    let mut untouched = defs.clone();
    sanitize_tool_definitions_with_class_b_off(&mut untouched, true);
    assert_eq!(untouched, defs);
    sanitize_tool_definitions_with_class_b_off(&mut defs, false);
    let props = defs[0]["inputSchema"]["properties"]
        .as_object()
        .expect("properties");
    assert!(!props.contains_key(""));
    assert!(props["empty_enum"].get("enum").is_none());
    assert_eq!(props["mixed_enum"]["enum"], json!(["alpha"]));
    assert_eq!(defs[0]["inputSchema"]["required"], json!(["mixed_enum"]));

    let bad_empty_str_enum = vec![json!({
        "name": "bad_str",
        "inputSchema": {
            "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["ok", ""] } }
        }
    })];
    assert!(validate_tool_list_schemas_with_class_b_off(&bad_empty_str_enum, false).is_err());

    let bad_empty_prop = vec![json!({
        "name": "bad_prop",
        "inputSchema": { "type": "object", "properties": { "": { "type": "string" } } }
    })];
    assert!(validate_tool_list_schemas_with_class_b_off(&bad_empty_prop, false).is_err());

    let ok_keys = vec!["API_KEY".to_string()];
    let bad_keys = vec!["".to_string()];
    assert!(
        preflight_external_mcp_server_with_class_b_off(
            &ExternalMcpPreflightInput {
                server_name: "srv",
                command_or_url: "npx",
                env_or_header_keys: &bad_keys,
                discovered_tools: &[],
            },
            false,
        )
        .is_err()
    );
    assert!(
        preflight_external_mcp_server_with_class_b_off(
            &ExternalMcpPreflightInput {
                server_name: "srv",
                command_or_url: "npx",
                env_or_header_keys: &ok_keys,
                discovered_tools: &bad_empty_str_enum,
            },
            false,
        )
        .is_err()
    );
    assert!(
        preflight_external_mcp_server_with_class_b_off(
            &ExternalMcpPreflightInput {
                server_name: "srv",
                command_or_url: "npx",
                env_or_header_keys: &bad_keys,
                discovered_tools: &bad_empty_str_enum,
            },
            true,
        )
        .is_ok()
    );

    let hints = vec![
        ExternalMcpAttributionHint {
            server_name: "slack_team".to_string(),
            install_id: "slack-team".to_string(),
            display_name: "Slack".to_string(),
            discovered_tool_names: vec!["post_message".to_string()],
        },
        ExternalMcpAttributionHint {
            server_name: "broken_srv".to_string(),
            install_id: "broken-srv".to_string(),
            display_name: "Broken".to_string(),
            discovered_tool_names: vec!["broken_enum_tool".to_string()],
        },
    ];
    let generic = "INVALID_ARGUMENT (code 400): GenerateContentRequest.tools[0].function_declarations[5].parameters.enum must not be empty";
    let suspected = attribute_agy_invalid_argument_error_with_class_b_off(generic, &hints, false);
    assert!(
        suspected.contains("attached external MCP servers")
            && suspected.contains("slack-team")
            && suspected.contains("broken-srv"),
        "{suspected}"
    );

    let secret = "synthetic-external-secret-xyz987";
    let mut env = std::collections::BTreeMap::new();
    env.insert("API_TOKEN".to_string(), secret.to_string());
    let srv = ExternalMcpServer {
        install_id: "ext-1".to_string(),
        server_name: "ext-1".to_string(),
        display_name: "Ext One".to_string(),
        risk_tier: "read_only".to_string(),
        discovered_tool_names: vec!["lookup".to_string()],
        transport: ExternalMcpTransport::Stdio {
            command: "npx".to_string(),
            args: vec!["--version".to_string()],
            env,
            secret_env_keys: vec!["API_TOKEN".to_string()],
            cwd: None,
        },
    };
    let dbg = format!("{srv:?}");
    assert!(dbg.contains("[REDACTED]"));
    assert!(!dbg.contains(secret));
}
