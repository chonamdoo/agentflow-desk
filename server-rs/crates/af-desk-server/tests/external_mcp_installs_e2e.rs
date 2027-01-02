#![forbid(unsafe_code)]

#[path = "common/provider_models.rs"]
mod provider_models;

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
            enable_ssh_attach: false,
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
                "confirmedByOwner": true,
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
                "confirmedByOwner": true,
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
                "confirmedByOwner": true,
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
                "confirmedByOwner": true,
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
    let (_, bot_http_cas) = db
        .get_mcp_install_with_snapshot("ext-bot-http")
        .expect("cas snapshot");
    db.record_mcp_install_test_result(
        "ext-bot-http",
        true,
        None,
        Some(&"a".repeat(64)),
        &[json!({ "name": "mutate_ticket", "description": "Mutate" })],
        &bot_http_cas,
    )
    .expect("mark tested")
    .expect("cas match");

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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: session_perm,
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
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

    let launch_codex_bot = |external_mcp| {
        SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: bot_write_perm,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: Some(external_mcp),
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        })
    };
    let codex_launch = launch_codex_bot(codex_bot_a.attachment.clone());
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
    let current_exe = std::env::current_exe()
        .expect("current_exe")
        .display()
        .to_string();
    let global_env_vars_arg = codex_spec
        .args
        .iter()
        .find(|a| a.starts_with("mcp_servers.ext-global.env_vars="))
        .expect("ext-global env_vars");
    let global_aliases: Vec<String> = serde_json::from_str(
        global_env_vars_arg
            .strip_prefix("mcp_servers.ext-global.env_vars=")
            .expect("prefix"),
    )
    .expect("env_vars json");
    assert_eq!(global_aliases.len(), 1);
    let global_alias = &global_aliases[0];
    assert!(
        global_alias.starts_with("AFDESK_EXT_MCP_SECRET_")
            && af_redact::is_sensitive_key(global_alias),
        "unexpected alias: {global_alias}"
    );
    assert_eq!(
        codex_spec.env.get(global_alias).map(String::as_str),
        Some("secret-global-token-001")
    );
    assert!(!codex_spec.env.contains_key("GLOBAL_MCP_TOKEN"));
    assert!(
        codex_spec
            .args
            .iter()
            .any(|a| a == &format!("mcp_servers.ext-global.command={}", json!(current_exe)))
    );
    let global_args_raw = codex_spec
        .args
        .iter()
        .find_map(|a| a.strip_prefix("mcp_servers.ext-global.args="))
        .expect("ext-global args");
    let global_args: Vec<String> = serde_json::from_str(global_args_raw).expect("args json");
    assert_eq!(
        global_args,
        vec![
            "mcp-env-exec".to_string(),
            "--env".to_string(),
            format!("{global_alias}=GLOBAL_MCP_TOKEN"),
            "--".to_string(),
            good_stdio.display().to_string(),
            "--mode".to_string(),
            "ro".to_string(),
        ]
    );
    assert!(
        !codex_spec
            .args
            .iter()
            .any(|a| a.contains("secret-global-token-001") || a.contains("bot-http-secret-777")),
        "Codex argv must never expose vault secrets"
    );
    for (name, value, token) in [
        (
            "Authorization",
            "bearer  bot-http-secret-777 ",
            Some("bot-http-secret-777"),
        ),
        ("authorization", "Bearer second-token", None),
        ("mCp-SeSsIoN-Id", "forged-session", None),
        ("cOnNeCtIoN", "close", None),
        ("X Team", "desk", None),
    ] {
        let mut attachment = codex_bot_a.attachment.clone();
        for server in &mut attachment.servers {
            if let ExternalMcpTransport::Http { headers, .. } = &mut server.transport {
                headers.insert(name.to_string(), value.to_string());
            }
        }
        let launch = launch_codex_bot(attachment);
        let spec = launch.spawn_spec();
        let passes = |server: &str| spec.args.iter().any(|arg| arg.starts_with(server));
        assert!(passes("mcp_servers.ext-global."), "{name}");
        assert_eq!(
            passes("mcp_servers.ext-bot-http."),
            token.is_some(),
            "{name}"
        );
        let sent_token = spec
            .env
            .iter()
            .find(|(key, _)| key.starts_with("AFDESK_EXT_MCP_TOKEN_"))
            .map(|(_, value)| value.as_str());
        assert_eq!(sent_token, token, "{name}");
    }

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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bot_write_perm,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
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
                "confirmedByOwner": true,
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
            "confirmedByOwner": true,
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
        .env
        .test_provider_bin
        .lock()
        .expect("lock") = Some(fake_agy);
    let (sess_err, _) = db
        .create_session(
            &json!({
                "provider": "agy",
                "autonomy": "auto",
                "cwd": srv.root_dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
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
        state: Arc::clone(&srv.state.batch3_state.session),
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
    let e2e_tok_key = format!(
        "mcp.ext-e2e.env.0123456789abcdef.{}",
        &af_desk_db::write::sha256_lower_hex(b"E2E_TOKEN")[..24]
    );
    vault
        .set_secret(
            &e2e_tok_key,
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
        "ownerConfirmed": true,
        "specWithoutSecrets": {
            "type": "stdio",
            "command": "echo",
            "args": ["ok"]
        },
        "vaultRefs": { "E2E_TOKEN": format!("vault:{e2e_tok_key}") },
        "targetProviders": ["claude", "codex", "agy"],
        "targetBotIds": []
    }))
    .expect("upsert");
    let (_, ext_e2e_cas) = db
        .get_mcp_install_with_snapshot("ext-e2e")
        .expect("cas snapshot");
    db.record_mcp_install_test_result(
        "ext-e2e",
        true,
        None,
        Some(&"b".repeat(64)),
        &[json!({ "name": "ping_ext", "description": "Ping" })],
        &ext_e2e_cas,
    )
    .expect("mark tested")
    .expect("cas match");

    let claude_capture = dir.join("claude-mcp-config-capture.json");
    let claude_argv_log = dir.join("claude-argv.log");
    let claude_cli = write_executable_script(
        &dir,
        "fake-claude",
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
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
    *state.env.test_provider_bin.lock().expect("lock") = Some(claude_cli);

    let (sess_c, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "autonomy": "auto",
                "cwd": dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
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
        state: Arc::clone(&state.session),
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
    *state.env.test_provider_bin.lock().expect("lock") = Some(agy_cli);
    let (sess_a, _) = db
        .create_session(
            &json!({
                "provider": "agy",
                "autonomy": "auto",
                "cwd": dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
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
        state: Arc::clone(&state.session),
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
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
for a in "$@"; do
  printf '%s\n' "$a" >> "{}"
done
/usr/bin/env > "{}"
printf '%s\n' '{{"type":"thread.started","thread_id":"cx-e2e-1"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"codex ok"}}}}'
"#,
            codex_argv_log.display(),
            codex_env_log.display()
        ),
    );
    *state.env.test_provider_bin.lock().expect("lock") = Some(codex_cli);
    let (sess_x, _) = db
        .create_session(
            &json!({
                "provider": "codex",
                "autonomy": "auto",
                "cwd": dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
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
        state: Arc::clone(&state.session),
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
    let codex_env_raw = fs::read_to_string(&codex_env_log).expect("codex env");
    let current_exe = std::env::current_exe()
        .expect("current_exe")
        .display()
        .to_string();
    let e2e_env_vars_line = codex_argv
        .lines()
        .find(|l| l.starts_with("mcp_servers.ext-e2e.env_vars="))
        .expect("ext-e2e env_vars");
    let e2e_aliases: Vec<String> = serde_json::from_str(
        e2e_env_vars_line
            .strip_prefix("mcp_servers.ext-e2e.env_vars=")
            .expect("prefix"),
    )
    .expect("aliases json");
    assert_eq!(e2e_aliases.len(), 1);
    let e2e_alias = &e2e_aliases[0];
    assert!(
        e2e_alias.starts_with("AFDESK_EXT_MCP_SECRET_") && af_redact::is_sensitive_key(e2e_alias),
        "unexpected alias: {e2e_alias}"
    );
    assert!(codex_argv.contains(&format!(
        "mcp_servers.ext-e2e.command={}",
        json!(current_exe)
    )));
    let e2e_args_raw = codex_argv
        .lines()
        .find_map(|l| l.strip_prefix("mcp_servers.ext-e2e.args="))
        .expect("ext-e2e args");
    let e2e_args: Vec<String> = serde_json::from_str(e2e_args_raw).expect("args json");
    assert_eq!(
        e2e_args,
        vec![
            "mcp-env-exec".to_string(),
            "--env".to_string(),
            format!("{e2e_alias}=E2E_TOKEN"),
            "--".to_string(),
            "echo".to_string(),
            "ok".to_string(),
        ]
    );
    assert!(!codex_argv.contains("live-turn-vault-secret-999"));
    assert!(!codex_env_raw.lines().any(|l| l.starts_with("E2E_TOKEN=")));
    assert!(
        codex_env_raw
            .lines()
            .any(|l| l == format!("{e2e_alias}=live-turn-vault-secret-999"))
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

mod c30_per_bot_mcp {
    use super::provider_models;
    use std::{
        collections::BTreeMap,
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        time::Duration,
    };

    use af_desk_server::{
        config::{Config, HostMode},
        providers::drivers::TestProviderExecEnv,
        server::{RunningServer, spawn_server_with_isolated_discovery},
    };
    use bytes::Bytes;
    use http::{Method, Request, StatusCode};
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::net::TcpStream;

    const TOKEN: &str = "c30-bot-mcp-e2e-token-0123456789abcdef";
    const TIMEOUT: Duration = Duration::from_secs(15);

    struct C30Fx {
        srv: RunningServer,
        root: PathBuf,
    }

    impl C30Fx {
        async fn start(label: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("af-c30-{label}-{}", uuid::Uuid::new_v4()));
            let data = root.join("data");
            let lock = root.join("lock");
            let home = root.join("home");
            let bin = root.join("bin");
            for dir in [&data, &lock, &home, &bin] {
                fs::create_dir_all(dir).expect("mkdir");
            }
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
                version: "c30-bot-mcp-e2e".into(),
                instance_id: "c30-bot-mcp-e2e".into(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            };
            for name in ["claude", "codex", "agy"] {
                write_executable(
                    &bin.join(name),
                    &format!(
                        "#!/bin/sh\n: > '{}'\nexit 1\n",
                        root.join(format!("escape-{name}")).display()
                    ),
                );
            }
            let srv = spawn_server_with_isolated_discovery(cfg, home.clone(), bin.clone(), true)
                .await
                .expect("spawn server");
            let cli = root.join("fake-provider.sh");
            write_recording_provider_cli(&cli, &root);
            srv.set_test_provider_bin(Some(cli));
            let mut child_env = BTreeMap::new();
            child_env.insert("PATH".to_string(), bin.display().to_string());
            child_env.insert("HOME".to_string(), home.display().to_string());
            srv.set_test_provider_exec_env(Some(TestProviderExecEnv {
                bin_dir: bin,
                home_dir: home,
                child_env,
                stripped_env_prefixes: [
                    "ANTHROPIC_",
                    "OPENAI_",
                    "GEMINI_",
                    "GOOGLE_",
                    "CLAUDE_",
                    "CODEX_",
                    "AGY_",
                ]
                .map(String::from)
                .to_vec(),
            }));
            provider_models::seed(
                &data,
                &[
                    ("claude", "offline-model"),
                    ("codex", "offline-model"),
                    ("agy", "offline-model"),
                ],
            );
            Self { srv, root }
        }

        async fn req_with_token(
            &self,
            method: Method,
            path: &str,
            token: Option<&str>,
            body: Option<Value>,
        ) -> (StatusCode, Value) {
            let port = self.srv.port();
            let io = TokioIo::new(
                TcpStream::connect(("127.0.0.1", port))
                    .await
                    .expect("connect"),
            );
            let (mut tx, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .expect("handshake");
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let payload = body
                .map(|v| serde_json::to_vec(&v).expect("encode json"))
                .unwrap_or_default();
            let mut builder = Request::builder()
                .method(method)
                .uri(path)
                .header("host", format!("127.0.0.1:{port}"))
                .header("content-type", "application/json");
            if let Some(tok) = token {
                builder = builder.header("authorization", format!("Bearer {tok}"));
            }
            let req = builder.body(Full::new(Bytes::from(payload))).expect("req");
            let resp = tx.send_request(req).await.expect("send");
            let status = resp.status();
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let parsed = serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
            (status, parsed)
        }

        async fn req(
            &self,
            method: Method,
            path: &str,
            body: Option<Value>,
        ) -> (StatusCode, Value) {
            self.req_with_token(method, path, Some(TOKEN), body).await
        }

        async fn create_bot(&self, bot_id: &str, harness: &str, write_mode: &str) {
            let (st, resp) = self
                .req(
                    Method::POST,
                    "/api/bots",
                    Some(json!({
                        "botId": bot_id,
                        "slug": bot_id,
                        "displayName": bot_id,
                        "role": "engineer",
                        "agentHarness": harness,
                        "model": "offline-model",
                        "writeMode": write_mode
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "create {bot_id}: {resp}");
        }

        async fn send_bot_turn(&self, bot_id: &str, provider: &str, text: &str) -> String {
            let expected_token = match provider {
                "claude" => "C30_CLAUDE_OK",
                "codex" => "C30_CODEX_OK",
                "agy" => "C30_AGY_OK",
                other => panic!("unexpected provider {other}"),
            };
            let (st, resp) = self
                .req(
                    Method::POST,
                    &format!("/api/bots/{bot_id}/messages"),
                    Some(json!({ "text": text })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "send to {bot_id}: {resp}");
            let assistant_id = resp["assistantMessage"]["messageId"]
                .as_str()
                .expect("assistant messageId")
                .to_string();
            let final_msg = tokio::time::timeout(TIMEOUT, async {
                loop {
                    let (gst, thread) = self
                        .req(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                        .await;
                    assert_eq!(gst, StatusCode::OK, "{thread}");
                    if let Some(found) = thread["messages"].as_array().and_then(|messages| {
                        messages
                            .iter()
                            .find(|m| m["messageId"] == assistant_id && m["isFinal"] == true)
                            .cloned()
                    }) {
                        return found;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{bot_id}: assistant message did not complete"));
            assert_eq!(
                final_msg["phase"], "done",
                "{bot_id} ({provider}) assistant turn did not succeed: {final_msg}"
            );
            assert!(
                final_msg["content"]
                    .as_str()
                    .is_some_and(|c| c.contains(expected_token)),
                "{bot_id} ({provider}) missing expected token {expected_token}: {final_msg}"
            );
            assistant_id
        }

        fn reset_captures(&self) {
            let Ok(entries) = fs::read_dir(&self.root) else {
                return;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "count" || name.starts_with("call-") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }

        fn call_count(&self) -> usize {
            fs::read_to_string(self.root.join("count"))
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0)
        }

        fn capture_contains_server(&self, provider: &str, server_needle: &str) -> bool {
            let count = self.call_count();
            assert!(count >= 1, "expected at least one recorded provider call");
            let mut turn_calls = 0usize;
            for idx in 1..=count {
                match provider {
                    "claude" => {
                        let argv_path = self.root.join(format!("call-{idx}.argv"));
                        let argv = fs::read_to_string(&argv_path).unwrap_or_else(|e| {
                            panic!("missing claude argv capture {}: {e}", argv_path.display())
                        });
                        if !argv.lines().any(|line| line == "-p" || line == "--print") {
                            continue;
                        }
                        turn_calls += 1;
                        if argv.lines().any(|line| line == "--mcp-config") {
                            let mcp_path = self.root.join(format!("call-{idx}.mcp.json"));
                            let raw = fs::read_to_string(&mcp_path).unwrap_or_else(|e| {
                                panic!("missing claude mcp capture {}: {e}", mcp_path.display())
                            });
                            if raw.contains(server_needle) {
                                return true;
                            }
                        }
                    }
                    "codex" => {
                        let path = self.root.join(format!("call-{idx}.argv"));
                        let raw = fs::read_to_string(&path).unwrap_or_else(|e| {
                            panic!("missing codex argv capture {}: {e}", path.display())
                        });
                        if !raw.lines().any(|line| line == "exec") {
                            continue;
                        }
                        turn_calls += 1;
                        if raw.contains(server_needle) {
                            return true;
                        }
                    }
                    "agy" => {
                        let argv_path = self.root.join(format!("call-{idx}.argv"));
                        let argv = fs::read_to_string(&argv_path).unwrap_or_else(|e| {
                            panic!("missing agy argv capture {}: {e}", argv_path.display())
                        });
                        if argv.lines().next() != Some("acp") {
                            continue;
                        }
                        let prompt_path = self.root.join(format!("call-{idx}.acp-prompt.json"));
                        if !prompt_path.is_file() {
                            continue;
                        }
                        let prompt_raw = fs::read_to_string(&prompt_path).unwrap_or_else(|e| {
                            panic!(
                                "failed to read agy prompt capture {}: {e}",
                                prompt_path.display()
                            )
                        });
                        assert!(
                            prompt_raw.contains("\"method\":\"session/prompt\""),
                            "unexpected agy prompt capture {}: {prompt_raw}",
                            prompt_path.display()
                        );
                        turn_calls += 1;
                        let path = self.root.join(format!("call-{idx}.acp-new.json"));
                        let raw = fs::read_to_string(&path).unwrap_or_else(|e| {
                            panic!(
                                "missing correlated agy session/new|load capture {} for turn {}: {e}",
                                path.display(),
                                prompt_path.display()
                            )
                        });
                        if raw.contains(server_needle) {
                            return true;
                        }
                    }
                    other => panic!("unexpected provider {other}"),
                }
            }
            assert!(
                turn_calls >= 1,
                "{provider}: expected at least one real turn invocation capture (total raw calls={count})"
            );
            false
        }

        async fn mint_mobile_token(&self, scope: &str, device_name: &str) -> String {
            let (st, pair) = self
                .req(
                    Method::POST,
                    "/api/network/mobile-pair",
                    Some(json!({ "scope": scope, "allowLoopback": true })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "pair {scope}: {pair}");
            let code = pair["code"].as_str().expect("pair code");
            let (est, ex) = self
                .req_with_token(
                    Method::POST,
                    "/api/auth/pair/exchange",
                    None,
                    Some(json!({
                        "code": code,
                        "deviceName": device_name,
                        "host": format!("127.0.0.1:{}", self.srv.port())
                    })),
                )
                .await;
            assert_eq!(est, StatusCode::OK, "exchange {scope}: {ex}");
            assert_eq!(ex["scope"], scope);
            ex["sessionToken"]
                .as_str()
                .expect("mobile session token")
                .to_string()
        }

        async fn finish(self) {
            for name in ["claude", "codex", "agy"] {
                assert!(
                    !self.root.join(format!("escape-{name}")).exists(),
                    "{name} escaped isolated test provider override"
                );
            }
            self.srv.shutdown().await;
            let _ = fs::remove_dir_all(self.root);
        }
    }

    fn write_executable(path: &Path, body: &str) {
        fs::write(path, body).expect("write script");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
    }

    fn write_toggleable_stdio_mcp(dir: &Path, name: &str, fail_flag: &Path) -> PathBuf {
        let path = dir.join(name);
        let body = format!(
            r#"#!/bin/sh
set -eu
if [ -f '{fail_flag}' ]; then
  printf 'simulated mcp connection failure\n' >&2
  exit 1
fi
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-03-26","serverInfo":{{"name":"c30-mcp","version":"1.0.0"}}}}}}\n'
      ;;
    *'"method":"tools/list"'*)
      printf '{{"jsonrpc":"2.0","id":2,"result":{{"tools":[{{"name":"search_docs","description":"Search docs","inputSchema":{{"type":"object","properties":{{"q":{{"type":"string"}}}},"required":["q"]}}}}]}}}}\n'
      exit 0
      ;;
  esac
done
"#,
            fail_flag = fail_flag.display()
        );
        write_executable(&path, &body);
        path
    }

    fn write_recording_provider_cli(path: &Path, root: &Path) {
        let script = format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
ROOT='{}'
case "${{1:-}}" in
  --version|-V|--help|-h|version)
    printf 'fake-cli 1.0.0\n'
    exit 0
    ;;
esac
LOCK_DIR="$ROOT/count.lock"
while ! /bin/mkdir "$LOCK_DIR" 2>/dev/null; do
  /bin/sleep 0.01
done
COUNT_FILE="$ROOT/count"
N=$(/bin/cat "$COUNT_FILE" 2>/dev/null || printf '0')
N=$((N + 1))
printf '%s\n' "$N" > "$COUNT_FILE.tmp.$$"
/bin/mv -f "$COUNT_FILE.tmp.$$" "$COUNT_FILE"
/bin/rmdir "$LOCK_DIR"
ARGV_TMP="$ROOT/call-$N.argv.tmp.$$"
MCP_TMP="$ROOT/call-$N.mcp.json.tmp.$$"
HAS_MCP=0
prev=""
for arg in "$@"; do
  printf '%s\n' "$arg" >> "$ARGV_TMP"
  if [ "$prev" = "--mcp-config" ]; then
    if [ ! -f "$arg" ]; then
      printf 'missing mcp-config path: %s\n' "$arg" >&2
      exit 1
    fi
    /bin/cat "$arg" >> "$MCP_TMP"
    printf '\n' >> "$MCP_TMP"
    HAS_MCP=1
  fi
  prev="$arg"
done
/bin/mv -f "$ARGV_TMP" "$ROOT/call-$N.argv"
if [ "$HAS_MCP" -eq 1 ]; then
  /bin/mv -f "$MCP_TMP" "$ROOT/call-$N.mcp.json"
fi
if [ "${{1:-}}" = "acp" ] || [ "${{1:-}}" = "--no-memory" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"id":'*)
        id=${{line#*'"id":'}}
        id=${{id%%[!0-9]*}}
        ;;
      *)
        id=""
        ;;
    esac
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id"
        ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"result":{{"hooks":[{{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false}},{{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}}]}}}}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/load"'*|*'"method":"session/resume"'*)
        printf '%s\n' "$line" > "$ROOT/call-$N.acp-new.json.tmp.$$"
        /bin/mv -f "$ROOT/call-$N.acp-new.json.tmp.$$" "$ROOT/call-$N.acp-new.json"
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-c30-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf '%s\n' "$line" > "$ROOT/call-$N.acp-prompt.json.tmp.$$"
        /bin/mv -f "$ROOT/call-$N.acp-prompt.json.tmp.$$" "$ROOT/call-$N.acp-prompt.json"
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-c30-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"C30_AGY_OK"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  printf '{{"type":"thread.started","thread_id":"codex-c30-1"}}\n'
  printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"C30_CODEX_OK"}}}}\n'
  printf '{{"type":"turn.completed","usage":{{"input_tokens":50,"output_tokens":10}}}}\n'
  exit 0
fi
printf '{{"type":"result","result":"C30_CLAUDE_OK","session_id":"claude-c30-1"}}\n'
"#,
            root.display()
        );
        write_executable(path, &script);
    }

    #[tokio::test]
    async fn c30_per_bot_mcp_disable_a_keeps_b_active_and_distinguishes_disabled_vs_failed_without_stale_cache()
     {
        let fx = C30Fx::start("per-bot-toggle").await;

        for provider in ["claude", "codex", "agy"] {
            let bot_a = format!("c30-a-{provider}");
            let bot_b = format!("c30-b-{provider}");
            let install_id = format!("c30-mcp-{provider}");
            let fail_flag = fx.root.join(format!("fail-{provider}"));
            let mcp_script =
                write_toggleable_stdio_mcp(&fx.root, &format!("mcp-{provider}.sh"), &fail_flag);

            fx.create_bot(&bot_a, provider, "workspace_write").await;
            fx.create_bot(&bot_b, provider, "workspace_write").await;

            let (st_inst, inst) = fx
                .req(
                    Method::POST,
                    "/api/mcp-marketplace/install",
                    Some(json!({
                        "installId": install_id,
                        "catalogId": "custom",
                        "name": format!("C30 Shared {provider}"),
                        "publisher": "test",
                        "trustTier": "community_pinned",
                        "category": "docs_knowledge",
                        "transport": "stdio",
                        "riskTier": "read_only",
                        "pinnedVersion": "1.0.0",
                        "enabled": true,
                        "confirmedByOwner": true,
                        "specWithoutSecrets": {
                            "type": "stdio",
                            "command": mcp_script.display().to_string(),
                            "args": []
                        },
                        "targetProviders": [provider],
                        "targetBotIds": [bot_a, bot_b]
                    })),
                )
                .await;
            assert_eq!(st_inst, StatusCode::CREATED, "{provider}: {inst}");

            let (st_test, test_ok) = fx
                .req(
                    Method::POST,
                    &format!("/api/mcp-marketplace/installs/{install_id}/test"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st_test, StatusCode::OK, "{provider}: {test_ok}");
            assert_eq!(test_ok["install"]["lastTestOk"], true, "{test_ok}");

            for bot in [&bot_a, &bot_b] {
                let (pst, prev) = fx
                    .req(Method::GET, &format!("/api/mcp/preview?botId={bot}"), None)
                    .await;
                assert_eq!(pst, StatusCode::OK, "{prev}");
                let servers = prev["servers"].as_array().expect("servers array");
                assert!(
                    servers.iter().any(|s| s["id"] == install_id
                        && s["status"] == "ready"
                        && s["scope"] == "bot"),
                    "{provider}/{bot}: expected ready bot MCP in preview: {prev}"
                );
            }

            let (st_patch, patched) = fx
                .req(
                    Method::PATCH,
                    &format!("/api/mcp-marketplace/installs/{install_id}"),
                    Some(json!({ "targetBotIds": [bot_b] })),
                )
                .await;
            assert_eq!(st_patch, StatusCode::OK, "{provider}: {patched}");

            let (st_prev_a, prev_a) = fx
                .req(
                    Method::GET,
                    &format!("/api/mcp/preview?botId={bot_a}"),
                    None,
                )
                .await;
            assert_eq!(st_prev_a, StatusCode::OK, "{provider}: {prev_a}");
            let servers_a = prev_a["servers"].as_array().expect("servers array");
            assert!(
                !servers_a.iter().any(|s| s["id"] == install_id),
                "{provider}: bot A preview must omit disabled bot target: {prev_a}"
            );
            let (st_prev_b, prev_b) = fx
                .req(
                    Method::GET,
                    &format!("/api/mcp/preview?botId={bot_b}"),
                    None,
                )
                .await;
            assert_eq!(st_prev_b, StatusCode::OK, "{provider}: {prev_b}");
            let servers_b = prev_b["servers"].as_array().expect("servers array");
            assert!(
                servers_b
                    .iter()
                    .any(|s| s["id"] == install_id && s["status"] == "ready"),
                "{provider}: bot B preview must keep ready server: {prev_b}"
            );

            fx.reset_captures();
            fx.send_bot_turn(&bot_a, provider, "Check MCP exclusion on bot A")
                .await;
            assert!(
                !fx.capture_contains_server(provider, &install_id),
                "{provider}: bot A must not receive external MCP after removal"
            );

            fx.reset_captures();
            fx.send_bot_turn(&bot_b, provider, "Check MCP delivery on bot B")
                .await;
            assert!(
                fx.capture_contains_server(provider, &install_id),
                "{provider}: bot B must still receive active external MCP"
            );

            fs::write(&fail_flag, "1").expect("enable failure");
            let (st_fail_test, fail_test) = fx
                .req(
                    Method::POST,
                    &format!("/api/mcp-marketplace/installs/{install_id}/test"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st_fail_test, StatusCode::OK, "{provider}: {fail_test}");
            assert_eq!(fail_test["install"]["lastTestOk"], false, "{fail_test}");
            assert!(
                fail_test["install"]["lastTestError"]
                    .as_str()
                    .is_some_and(|e| !e.trim().is_empty()),
                "{provider}: failed test must record lastTestError: {fail_test}"
            );

            let (st_prev_b_err, prev_b_err) = fx
                .req(
                    Method::GET,
                    &format!("/api/mcp/preview?botId={bot_b}"),
                    None,
                )
                .await;
            assert_eq!(st_prev_b_err, StatusCode::OK, "{provider}: {prev_b_err}");
            let servers_b_err = prev_b_err["servers"].as_array().expect("servers array");
            assert!(
                servers_b_err
                    .iter()
                    .any(|s| s["id"] == install_id && s["status"] == "error"),
                "{provider}: failed MCP must surface status=error even when previously cached: {prev_b_err}"
            );

            fx.reset_captures();
            fx.send_bot_turn(
                &bot_b,
                provider,
                "Verify failed MCP does not run from stale cache",
            )
            .await;
            assert!(
                !fx.capture_contains_server(provider, &install_id),
                "{provider}: bot B must not attach failed MCP from stale cache"
            );

            let _ = fs::remove_file(&fail_flag);
            let (st_recover, recovered) = fx
                .req(
                    Method::POST,
                    &format!("/api/mcp-marketplace/installs/{install_id}/test"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st_recover, StatusCode::OK, "{recovered}");
            assert_eq!(recovered["install"]["lastTestOk"], true, "{recovered}");

            let (st_disable, disabled) = fx
                .req(
                    Method::PATCH,
                    &format!("/api/mcp-marketplace/installs/{install_id}"),
                    Some(json!({ "enabled": false })),
                )
                .await;
            assert_eq!(st_disable, StatusCode::OK, "{disabled}");

            let (st_prev_b_dis, prev_b_disabled) = fx
                .req(
                    Method::GET,
                    &format!("/api/mcp/preview?botId={bot_b}"),
                    None,
                )
                .await;
            assert_eq!(
                st_prev_b_dis,
                StatusCode::OK,
                "{provider}: {prev_b_disabled}"
            );
            let servers_b_dis = prev_b_disabled["servers"]
                .as_array()
                .expect("servers array");
            assert!(
                !servers_b_dis.iter().any(|s| s["id"] == install_id),
                "{provider}: disabled healthy MCP must be hidden distinctly from status=error: {prev_b_disabled}"
            );

            fx.reset_captures();
            fx.send_bot_turn(&bot_b, provider, "Verify disabled MCP is omitted")
                .await;
            assert!(
                !fx.capture_contains_server(provider, &install_id),
                "{provider}: disabled MCP must not attach on next turn"
            );
        }

        fx.finish().await;
    }

    #[tokio::test]
    async fn c30_separates_403_mutation_denied_vs_503_unavailable_and_revokes_write_mcp_next_turn()
    {
        let fx = C30Fx::start("auth-revoke").await;
        let fail_flag = fx.root.join("fail-auth");
        let mcp_script = write_toggleable_stdio_mcp(&fx.root, "mcp-write.sh", &fail_flag);

        for provider in ["claude", "codex", "agy"] {
            let bot_id = format!("c30-revoke-{provider}");
            let install_id = format!("c30-write-{provider}");
            fx.create_bot(&bot_id, provider, "workspace_write").await;

            let (st_inst, inst) = fx
                .req(
                    Method::POST,
                    "/api/mcp-marketplace/install",
                    Some(json!({
                        "installId": install_id,
                        "catalogId": "custom",
                        "name": format!("C30 Write {provider}"),
                        "publisher": "test",
                        "trustTier": "community_pinned",
                        "category": "dev_code",
                        "transport": "stdio",
                        "riskTier": "write",
                        "pinnedVersion": "1.0.0",
                        "enabled": true,
                        "confirmedByOwner": true,
                        "specWithoutSecrets": {
                            "type": "stdio",
                            "command": mcp_script.display().to_string(),
                            "args": []
                        },
                        "targetProviders": [provider],
                        "targetBotIds": [bot_id]
                    })),
                )
                .await;
            assert_eq!(st_inst, StatusCode::CREATED, "{provider}: {inst}");

            let (st_test, tested) = fx
                .req(
                    Method::POST,
                    &format!("/api/mcp-marketplace/installs/{install_id}/test"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st_test, StatusCode::OK, "{tested}");
            assert_eq!(tested["install"]["lastTestOk"], true, "{tested}");

            fx.reset_captures();
            fx.send_bot_turn(&bot_id, provider, "Write turn before permission revoke")
                .await;
            assert!(
                fx.capture_contains_server(provider, &install_id),
                "{provider}: workspace_write bot must attach write-tier MCP before revoke"
            );

            let (st_revoke, revoked) = fx
                .req(
                    Method::PATCH,
                    &format!("/api/bots/{bot_id}"),
                    Some(json!({ "writeMode": "read_only" })),
                )
                .await;
            assert_eq!(st_revoke, StatusCode::OK, "{provider}: {revoked}");

            fx.reset_captures();
            if provider == "agy" {
                let (st_agy, agy_err) = fx
                    .req(
                        Method::POST,
                        &format!("/api/bots/{bot_id}/messages"),
                        Some(json!({ "text": "Next turn after agy read_only revoke" })),
                    )
                    .await;
                assert_eq!(
                    st_agy,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "agy read_only revoke must fail closed with 503: {agy_err}"
                );
                assert_eq!(agy_err["error"]["code"], "capability_unavailable");
                assert_eq!(
                    fx.call_count(),
                    0,
                    "503 capability_unavailable must not spawn provider CLI"
                );
            } else {
                fx.send_bot_turn(&bot_id, provider, "Next turn after permission revoke")
                    .await;
                assert!(
                    !fx.capture_contains_server(provider, &install_id),
                    "{provider}: revoked read_only bot must not attach write-tier MCP on next turn"
                );
            }
        }

        let std_tok = fx
            .mint_mobile_token("mobile:standard", "C30 Standard Mobile")
            .await;
        let ro_tok = fx
            .mint_mobile_token("mobile:readonly", "C30 Readonly Mobile")
            .await;

        let (st_before, before_installs) = fx
            .req(Method::GET, "/api/mcp-marketplace/installs", None)
            .await;
        assert_eq!(st_before, StatusCode::OK);

        for (label, tok) in [("mobile:standard", &std_tok), ("mobile:readonly", &ro_tok)] {
            let (st_list, _) = fx
                .req_with_token(
                    Method::GET,
                    "/api/mcp-marketplace/installs",
                    Some(tok),
                    None,
                )
                .await;
            assert_eq!(st_list, StatusCode::OK, "{label} read installs");

            let (st_prev, _) = fx
                .req_with_token(
                    Method::GET,
                    "/api/mcp/preview?botId=c30-revoke-claude",
                    Some(tok),
                    None,
                )
                .await;
            assert_eq!(st_prev, StatusCode::OK, "{label} preview");

            let (st_post, post_err) = fx
                .req_with_token(
                    Method::POST,
                    "/api/mcp-marketplace/install",
                    Some(tok),
                    Some(json!({
                        "installId": "c30-denied-mobile",
                        "catalogId": "custom",
                        "name": "Denied Mobile Install",
                        "publisher": "test",
                        "trustTier": "community_pinned",
                        "category": "dev_code",
                        "transport": "stdio",
                        "riskTier": "read_only",
                        "pinnedVersion": "1.0.0",
                        "enabled": true,
                        "confirmedByOwner": true,
                        "specWithoutSecrets": {
                            "type": "stdio",
                            "command": mcp_script.display().to_string(),
                            "args": []
                        },
                        "targetProviders": ["claude"],
                        "targetBotIds": ["c30-revoke-claude"]
                    })),
                )
                .await;
            assert_eq!(
                st_post,
                StatusCode::FORBIDDEN,
                "{label} POST install must be 403: {post_err}"
            );

            let (st_patch, patch_err) = fx
                .req_with_token(
                    Method::PATCH,
                    "/api/mcp-marketplace/installs/c30-write-claude",
                    Some(tok),
                    Some(json!({ "enabled": false })),
                )
                .await;
            assert_eq!(
                st_patch,
                StatusCode::FORBIDDEN,
                "{label} PATCH install must be 403: {patch_err}"
            );

            let (st_test_deny, test_err) = fx
                .req_with_token(
                    Method::POST,
                    "/api/mcp-marketplace/installs/c30-write-claude/test",
                    Some(tok),
                    Some(json!({})),
                )
                .await;
            assert_eq!(
                st_test_deny,
                StatusCode::FORBIDDEN,
                "{label} POST test must be 403: {test_err}"
            );

            let (st_del, del_err) = fx
                .req_with_token(
                    Method::DELETE,
                    "/api/mcp-marketplace/installs/c30-write-claude",
                    Some(tok),
                    None,
                )
                .await;
            assert_eq!(
                st_del,
                StatusCode::FORBIDDEN,
                "{label} DELETE install must be 403: {del_err}"
            );
        }

        let (st_after, after_installs) = fx
            .req(Method::GET, "/api/mcp-marketplace/installs", None)
            .await;
        assert_eq!(st_after, StatusCode::OK);
        assert_eq!(
            after_installs, before_installs,
            "denied 403 mutations must persist zero changes"
        );

        fx.finish().await;
    }
}

#[tokio::test]
async fn custom_mcp_install_requires_local_owner_and_confirmation() {
    let srv = TestServer::start("custom-owner-gate").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let secret_val = "synthetic-owner-gate-secret-01";
    let base_body = json!({
        "installId": "custom-gated",
        "catalogId": "custom",
        "name": "Custom Gated",
        "transport": "stdio",
        "specWithoutSecrets": {
            "type": "stdio",
            "command": "/usr/bin/true",
            "args": []
        },
        "secrets": { "GATE_TOKEN": secret_val },
    });

    for confirmation in [None, Some(false)] {
        let mut body = base_body.clone();
        if let Some(flag) = confirmation {
            body["confirmedByOwner"] = json!(flag);
        }
        let (st, resp) = srv
            .send(Method::POST, "/api/mcp-marketplace/install", Some(body))
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
        assert_eq!(
            resp["error"]["code"], "owner_confirmation_required",
            "{resp}"
        );
    }

    let mut confirmed_body = base_body.clone();
    confirmed_body["confirmedByOwner"] = json!(true);
    let confirmed_bytes = serde_json::to_vec(&confirmed_body).expect("encode");

    let denied_callers = [
        (
            af_desk_server::auth::IngressMode::SshAttach { attach_port: 49152 },
            "ssh_attach:session-1",
        ),
        (
            af_desk_server::auth::IngressMode::TailscaleServe {
                host: "desk.tail.ts.net".to_string(),
            },
            "desktop_owner:local-human",
        ),
        (af_desk_server::auth::IngressMode::Local, "mobile:standard"),
    ];
    for (ingress_mode, actor) in denied_callers {
        let ctx = af_desk_server::routes_batch2::Batch2Context {
            db: &db,
            state: &srv.state.batch2_state,
            server_state: Some(Arc::clone(&srv.state)),
            tailscale_serve: Some(&srv.state.tailscale_serve),
            ssh_attach: Some(&srv.state.ssh_attach),
            ingress_mode: &ingress_mode,
            attach_session: None,
            actor,
            origin: None,
            peer_ip: None,
            bearer_token: None,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &srv.data_dir,
            host_state: &srv.state.host_state,
            model_discovery: Some(&srv.state.model_discovery),
            install_token: TEST_TOKEN,
            version: "0.7.15-ext-mcp",
            port: srv.port,
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            content_type: Some("application/json"),
            body: &confirmed_bytes,
        };
        let resp = af_desk_server::routes_batch2::network_mobile_config::handle(
            &Method::POST,
            "/mcp-marketplace/install",
            &ctx,
        )
        .await
        .expect("route response");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{actor}");
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let parsed: Value = serde_json::from_slice(&raw).expect("json");
        assert_eq!(
            parsed["error"]["code"], "local_confirmation_required",
            "{actor}: {parsed}"
        );
    }

    assert!(db.list_mcp_installs().expect("list installs").is_empty());
    assert!(
        srv.state
            .vault
            .list_entries()
            .iter()
            .all(|e| !e.key.starts_with("mcp.custom-gated."))
    );

    let ssh_preview_body = serde_json::to_vec(&json!({
        "confirmedByOwner": true,
        "spec": {
            "type": "stdio",
            "command": "/usr/bin/true",
            "args": []
        }
    }))
    .expect("encode preview");
    let ssh_ingress = af_desk_server::auth::IngressMode::SshAttach { attach_port: 49152 };
    let preview_ctx = af_desk_server::routes_batch2::Batch2Context {
        db: &db,
        state: &srv.state.batch2_state,
        server_state: Some(Arc::clone(&srv.state)),
        tailscale_serve: Some(&srv.state.tailscale_serve),
        ssh_attach: Some(&srv.state.ssh_attach),
        ingress_mode: &ssh_ingress,
        attach_session: None,
        actor: "ssh_attach:session-1",
        origin: None,
        peer_ip: None,
        bearer_token: None,
        tailscale_ingress_host: None,
        tailscale_authenticated: false,
        data_dir: &srv.data_dir,
        host_state: &srv.state.host_state,
        model_discovery: Some(&srv.state.model_discovery),
        install_token: TEST_TOKEN,
        version: "0.7.15-ext-mcp",
        port: srv.port,
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        content_type: Some("application/json"),
        body: &ssh_preview_body,
    };
    let preview_resp = af_desk_server::routes_batch2::network_mobile_config::handle(
        &Method::POST,
        "/mcp-marketplace/preview-test",
        &preview_ctx,
    )
    .await
    .expect("preview-test response");
    assert_eq!(preview_resp.status(), StatusCode::FORBIDDEN);
    let preview_raw = preview_resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let preview_parsed: Value = serde_json::from_slice(&preview_raw).expect("json");
    assert_eq!(
        preview_parsed["error"]["code"], "local_confirmation_required",
        "{preview_parsed}"
    );

    let (prev_st, preview) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "slack",
                "installId": "catalog-slack-ok",
                "configValues": { "teamId": "T999" },
            })),
        )
        .await;
    assert_eq!(prev_st, StatusCode::OK, "{preview}");
    let (cat_st, cat_installed) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "intentId": preview["intentId"],
                "expectedIntentHash": preview["intentHash"],
                "confirmedByOwner": true,
            })),
        )
        .await;
    assert_eq!(cat_st, StatusCode::CREATED, "{cat_installed}");
    assert_eq!(cat_installed["install"]["installId"], "catalog-slack-ok");

    srv.shutdown();
}

#[tokio::test]
async fn custom_mcp_install_separates_secrets_into_vault_and_defaults_risk_tier() {
    let srv = TestServer::start("custom-vault-risk").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let explicit_secret = "synthetic-custom-explicit-secret-91";
    let env_secret = "synthetic-custom-env-secret-92";
    let header_secret = "Bearer synthetic-custom-header-secret-93";

    let (st_stdio, stdio_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "custom-stdio-secret",
                "catalogId": "custom",
                "name": "Custom Stdio Secret",
                "transport": "stdio",
                "confirmedByOwner": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": "/usr/bin/true",
                    "args": [],
                    "env": {
                        "NODE_ENV": "production",
                        "INLINE_API_TOKEN": env_secret
                    }
                },
                "secrets": { "EXPLICIT_TOKEN": explicit_secret }
            })),
        )
        .await;
    assert_eq!(st_stdio, StatusCode::CREATED, "{stdio_resp}");
    assert_eq!(
        stdio_resp["install"]["riskTier"], "mutating_requires_approval",
        "{stdio_resp}"
    );
    let explicit_key = stdio_resp["install"]["vaultRefs"]["EXPLICIT_TOKEN"]
        .as_str()
        .expect("explicit vaultRef")
        .strip_prefix("vault:")
        .expect("vault: prefix");
    let explicit_suffix = format!(
        ".{}",
        &af_desk_db::write::sha256_lower_hex(b"EXPLICIT_TOKEN")[..24]
    );
    assert!(
        explicit_key.starts_with("mcp.custom-stdio-secret.env.")
            && explicit_key.ends_with(&explicit_suffix),
        "{explicit_key}"
    );
    let inline_key = stdio_resp["install"]["vaultRefs"]["INLINE_API_TOKEN"]
        .as_str()
        .expect("inline vaultRef")
        .strip_prefix("vault:")
        .expect("vault: prefix");
    let inline_suffix = format!(
        ".{}",
        &af_desk_db::write::sha256_lower_hex(b"INLINE_API_TOKEN")[..24]
    );
    assert!(
        inline_key.starts_with("mcp.custom-stdio-secret.env.")
            && inline_key.ends_with(&inline_suffix),
        "{inline_key}"
    );
    assert_eq!(
        stdio_resp["install"]["specWithoutSecrets"]["env"]["NODE_ENV"],
        "production"
    );
    assert!(
        stdio_resp["install"]["specWithoutSecrets"]["env"]
            .get("INLINE_API_TOKEN")
            .is_none()
    );

    let (st_http, http_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "custom-http-secret",
                "catalogId": "custom",
                "name": "Custom Http Secret",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": {
                    "type": "http",
                    "url": "https://mcp.example.com/custom-http",
                    "headers": {
                        "Authorization": header_secret
                    }
                }
            })),
        )
        .await;
    assert_eq!(st_http, StatusCode::CREATED, "{http_resp}");
    assert_eq!(
        http_resp["install"]["riskTier"], "mutating_requires_approval",
        "{http_resp}"
    );
    let auth_key = http_resp["install"]["vaultRefs"]["Authorization"]
        .as_str()
        .expect("auth vaultRef")
        .strip_prefix("vault:")
        .expect("vault: prefix");
    let auth_suffix = format!(
        ".{}",
        &af_desk_db::write::sha256_lower_hex(b"Authorization")[..24]
    );
    assert!(
        auth_key.starts_with("mcp.custom-http-secret.header.") && auth_key.ends_with(&auth_suffix),
        "{auth_key}"
    );

    let (st_list, list_resp) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert_eq!(st_list, StatusCode::OK, "{list_resp}");

    let db_dump: Vec<(String, String)> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT spec_without_secrets_json, vault_refs_json FROM mcp_marketplace_installs",
            )?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .expect("query raw db rows");
    let db_text = format!("{db_dump:?}");
    let all_responses = format!("{stdio_resp}{http_resp}{list_resp}");
    for needle in [
        explicit_secret,
        env_secret,
        "synthetic-custom-header-secret-93",
    ] {
        assert!(!all_responses.contains(needle), "response leaked secret");
        assert!(!db_text.contains(needle), "db leaked secret");
    }
    assert!(
        !srv.data_dir.join("vault.enc.json").exists(),
        "default memory-only mode must not write vault file to disk"
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret(explicit_key)
            .as_deref()
            .map(String::as_str),
        Some(explicit_secret)
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret(inline_key)
            .as_deref()
            .map(String::as_str),
        Some(env_secret)
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret(auth_key)
            .as_deref()
            .map(String::as_str),
        Some(header_secret)
    );

    let full_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );
    for provider in SupportedProvider::ALL {
        let prepared = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &srv.data_dir,
            Some(Arc::clone(&srv.state.vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            prepared.is_none(),
            "untested custom install must stay unattached for {}",
            provider.id()
        );
    }

    let (st_bad_url, bad_url_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "custom-http-bad-url",
                "catalogId": "custom",
                "name": "Custom Http Bad Url",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": {
                    "url": "http://example.com/mcp"
                }
            })),
        )
        .await;
    assert_eq!(st_bad_url, StatusCode::BAD_REQUEST, "{bad_url_resp}");
    assert_eq!(
        bad_url_resp["error"]["code"], "invalid_url",
        "{bad_url_resp}"
    );

    let (st_mismatch, mismatch_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "custom-transport-mismatch",
                "catalogId": "custom",
                "name": "Custom Transport Mismatch",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": {
                    "type": "stdio",
                    "command": "/usr/bin/true"
                }
            })),
        )
        .await;
    assert_eq!(st_mismatch, StatusCode::BAD_REQUEST, "{mismatch_resp}");
    assert_eq!(
        mismatch_resp["error"]["code"], "invalid_spec",
        "{mismatch_resp}"
    );

    let (st_no_type, no_type_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "custom-http-no-type",
                "catalogId": "custom",
                "name": "Custom Http No Type",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": {
                    "url": "https://mcp.example.com/no-type"
                }
            })),
        )
        .await;
    assert_eq!(st_no_type, StatusCode::CREATED, "{no_type_resp}");
    assert_eq!(
        no_type_resp["install"]["transport"], "streamable-http",
        "{no_type_resp}"
    );
    assert_eq!(
        no_type_resp["install"]["specWithoutSecrets"]["type"], "http",
        "{no_type_resp}"
    );
    let (_, no_type_cas) = db
        .get_mcp_install_with_snapshot("custom-http-no-type")
        .expect("cas snapshot");
    db.record_mcp_install_test_result(
        "custom-http-no-type",
        true,
        None,
        Some(&"c".repeat(64)),
        &[json!({ "name": "remote_ping", "description": "Ping" })],
        &no_type_cas,
    )
    .expect("mark tested")
    .expect("cas match");
    for provider in SupportedProvider::ALL {
        let attached = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &srv.data_dir,
            Some(Arc::clone(&srv.state.vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await
        .unwrap_or_else(|| {
            panic!(
                "tested custom http install without spec.type must attach for {}",
                provider.id()
            )
        });
        assert_eq!(attached.attachment.servers.len(), 1);
        assert_eq!(
            attached.attachment.servers[0].install_id,
            "custom-http-no-type"
        );
        match &attached.attachment.servers[0].transport {
            ExternalMcpTransport::Http {
                transport_kind,
                url,
                ..
            } => {
                assert_eq!(
                    *transport_kind,
                    af_desk_server::providers::ExternalMcpHttpKind::StreamableHttp
                );
                assert_eq!(url, "https://mcp.example.com/no-type");
            }
            other => panic!("expected http transport, got {other:?}"),
        }
    }

    for (header, attaches) in [("X-Team", true), ("uPgRaDe", false)] {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE mcp_marketplace_installs \
                 SET spec_without_secrets_json = json_set(spec_without_secrets_json, '$.headers', json(?1)) \
                 WHERE install_id = 'custom-http-no-type'",
                [json!({ header: "stored-before-rule" }).to_string()],
            )?;
            Ok(())
        })
        .expect("store header without the save check");
        for provider in SupportedProvider::ALL {
            let attached = maybe_prepare_external_mcp_installs_with_class_b_off(
                &db,
                &srv.data_dir,
                Some(Arc::clone(&srv.state.vault)),
                ExternalMcpScope {
                    provider,
                    isolation: IsolationScope::Session,
                    permission: full_perm,
                    bot_id: None,
                },
                false,
            )
            .await;
            assert_eq!(attached.is_some(), attaches, "{header} {}", provider.id());
        }
    }

    srv.shutdown();
}

#[tokio::test]
async fn custom_mcp_round1_legacy_gate_stale_probe_cas_secret_cleanup_and_catalog_reset() {
    let srv = TestServer::start("custom-round1-regressions").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let full_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO mcp_marketplace_installs (
                install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                vault_refs_json, required_secrets_json, target_providers_json,
                target_bot_ids_json, last_test_ok, discovered_tools_json,
                installed_at, updated_at
            ) VALUES (
                'legacy-custom-no-args', 'custom', 'Legacy Custom', 'Legacy', 'community',
                'community_pinned', 'dev_code', 'stdio', 'read_only', '1.0.0', 1,
                '{\"type\":\"stdio\",\"command\":\"/usr/bin/true\"}', '{}', '[]',
                '[\"claude\",\"codex\",\"agy\"]', '[]', 1, '[]', 1760000000000, 1760000000000
            )",
            [],
        )?;
        conn.execute(
            "INSERT INTO mcp_marketplace_installs (
                install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                vault_refs_json, required_secrets_json, target_providers_json,
                target_bot_ids_json, last_test_ok, discovered_tools_json,
                installed_at, updated_at
            ) VALUES (
                'legacy-noncustom-unconfirmed', 'slack', 'Legacy Slack', 'Legacy', 'community',
                'verified_official', 'collab_messenger', 'stdio', 'read_only', '1.0.0', 1,
                '{\"type\":\"stdio\",\"command\":\"/usr/bin/true\",\"args\":[]}', '{}', '[]',
                '[\"claude\",\"codex\",\"agy\"]', '[]', 1, '[]', 1760000000000, 1760000000000
            )",
            [],
        )?;
        Ok(())
    })
    .expect("seed legacy unconfirmed rows");
    for provider in SupportedProvider::ALL {
        let attached = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &srv.data_dir,
            Some(Arc::clone(&srv.state.vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            attached.is_none(),
            "legacy unconfirmed rows (custom and non-custom) must not attach for {}",
            provider.id()
        );
    }

    let (st1, r1) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "cas-and-cleanup",
                "catalogId": "custom",
                "name": "CAS Cleanup",
                "transport": "stdio",
                "confirmedByOwner": true,
                "spec": { "type": "stdio", "command": "/usr/bin/true" },
                "secrets": { "KEEP_KEY": "keep-v1", "DROP_KEY": "drop-v1" }
            })),
        )
        .await;
    assert_eq!(st1, StatusCode::CREATED, "{r1}");
    let r1_keep_key = r1["install"]["vaultRefs"]["KEEP_KEY"]
        .as_str()
        .expect("r1 keep")
        .strip_prefix("vault:")
        .expect("vault:")
        .to_string();
    let r1_drop_key = r1["install"]["vaultRefs"]["DROP_KEY"]
        .as_str()
        .expect("r1 drop")
        .strip_prefix("vault:")
        .expect("vault:")
        .to_string();
    assert!(r1_keep_key.starts_with("mcp.cas-and-cleanup.env."));
    let (_, cas_before) = db
        .get_mcp_install_with_snapshot("cas-and-cleanup")
        .expect("cas before");

    let (st2, r2) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "cas-and-cleanup",
                "catalogId": "custom",
                "name": "CAS Cleanup",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": { "type": "http", "url": "https://mcp.example.com/switched" },
                "secrets": { "KEEP_KEY": "keep-v2" }
            })),
        )
        .await;
    assert_eq!(st2, StatusCode::CREATED, "{r2}");
    let r2_keep_key = r2["install"]["vaultRefs"]["KEEP_KEY"]
        .as_str()
        .expect("r2 keep")
        .strip_prefix("vault:")
        .expect("vault:")
        .to_string();
    assert!(r2_keep_key.starts_with("mcp.cas-and-cleanup.header."));
    assert_ne!(r1_keep_key, r2_keep_key);
    assert!(
        srv.state.vault.get_secret(&r1_drop_key).is_none(),
        "removed vault key must be deleted on re-register"
    );
    assert!(
        srv.state.vault.get_secret(&r1_keep_key).is_none(),
        "old versioned vault key must be deleted on re-register"
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret(&r2_keep_key)
            .as_deref()
            .map(String::as_str),
        Some("keep-v2")
    );
    assert!(
        r2["install"]["specWithoutSecrets"]
            .as_object()
            .is_some_and(|m| m.keys().all(|k| !k.starts_with("_af"))),
        "internal _af* keys must never leak in API responses: {r2}"
    );
    assert_eq!(r2["install"]["ownerConfirmed"], true, "{r2}");

    let before_patch_ts = r2["install"]["updatedAt"].as_i64().expect("updatedAt");
    let patched = db
        .update_mcp_install("cas-and-cleanup", &json!({ "enabled": false }))
        .expect("patch disabled");
    assert!(
        patched["updatedAt"].as_i64().expect("patched ts") > before_patch_ts,
        "patch updated_at must be strictly monotonic"
    );

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER abort_cas_cleanup_update
             BEFORE UPDATE ON mcp_marketplace_installs
             WHEN NEW.install_id = 'cas-and-cleanup'
             BEGIN
                 SELECT RAISE(ABORT, 'simulated db failure');
             END;",
        )?;
        Ok(())
    })
    .expect("create abort trigger");
    let vault_keys_before_fail: std::collections::BTreeSet<String> = srv
        .state
        .vault
        .list_entries()
        .into_iter()
        .map(|e| e.key)
        .collect();
    let (st_fail, _fail_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "cas-and-cleanup",
                "catalogId": "custom",
                "name": "CAS Cleanup",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": { "type": "http", "url": "https://mcp.example.com/failed" },
                "secrets": { "KEEP_KEY": "must-rollback-v3" }
            })),
        )
        .await;
    assert_eq!(st_fail, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        srv.state
            .vault
            .get_secret(&r2_keep_key)
            .as_deref()
            .map(String::as_str),
        Some("keep-v2"),
        "live install secret must survive failed db update"
    );
    let vault_keys_after_fail: std::collections::BTreeSet<String> = srv
        .state
        .vault
        .list_entries()
        .into_iter()
        .map(|e| e.key)
        .collect();
    assert_eq!(
        vault_keys_after_fail, vault_keys_before_fail,
        "failed db update must roll back newly written nonce vault keys"
    );
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER abort_cas_cleanup_update;")?;
        Ok(())
    })
    .expect("drop abort trigger");

    let stale_update = db
        .record_mcp_install_test_result(
            "cas-and-cleanup",
            true,
            None,
            Some(&"d".repeat(64)),
            &[json!({ "name": "stale_tool" })],
            &cas_before,
        )
        .expect("cas query");
    assert!(
        stale_update.is_none(),
        "stale probe result must be rejected"
    );
    let current = db.get_mcp_install("cas-and-cleanup").expect("reload");
    assert_eq!(current["lastTestOk"], Value::Null, "{current}");

    let (st_cat1, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "non-custom-secret-reset",
                "catalogId": "slack",
                "confirmedByOwner": true,
                "transport": "stdio",
                "spec": { "type": "stdio", "command": "/usr/bin/true" },
                "secrets": { "TOK": "v1" }
            })),
        )
        .await;
    assert_eq!(st_cat1, StatusCode::CREATED);
    let cat_created = db
        .get_mcp_install("non-custom-secret-reset")
        .expect("cat row");
    assert_eq!(cat_created["catalogId"], "custom");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE mcp_marketplace_installs
             SET catalog_id = 'slack', last_test_ok = 1, last_tool_count = 2
             WHERE install_id = 'non-custom-secret-reset'",
            [],
        )?;
        Ok(())
    })
    .expect("seed non-custom tested row");
    let reset_row = db
        .upsert_mcp_install(&json!({
            "installId": "non-custom-secret-reset",
            "catalogId": "slack",
            "name": "Slack",
            "transport": "stdio",
            "ownerConfirmed": true,
            "specWithoutSecrets": { "type": "stdio", "command": "/usr/bin/true", "args": [] },
            "vaultRefs": {
                "TOK": format!(
                    "vault:mcp.non-custom-secret-reset.env.abcdef0123456789.{}",
                    &af_desk_db::write::sha256_lower_hex(b"TOK")[..24]
                )
            },
            "targetProviders": ["claude"],
            "targetBotIds": []
        }))
        .expect("re-upsert non-custom with secret")
        .install;
    assert_eq!(reset_row["lastTestOk"], Value::Null, "{reset_row}");
    assert_eq!(reset_row["lastToolCount"], Value::Null, "{reset_row}");

    let (st_bad_env, bad_env_resp) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "bad-env-type",
                "catalogId": "custom",
                "confirmedByOwner": true,
                "transport": "stdio",
                "spec": {
                    "type": "stdio",
                    "command": "/usr/bin/true",
                    "env": { "SECRET_OBJ": { "k": "v" } }
                }
            })),
        )
        .await;
    assert_eq!(st_bad_env, StatusCode::BAD_REQUEST, "{bad_env_resp}");
    assert_eq!(bad_env_resp["error"]["code"], "invalid_env");

    let started_flag = srv.data_dir.join("probe-started");
    let release_flag = srv.data_dir.join("probe-release");
    let slow_script = write_executable_script(
        &srv.data_dir,
        "slow-race-mcp.sh",
        &format!(
            r#"#!/bin/sh
touch '{}'
while [ ! -f '{}' ]; do sleep 0.02; done
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-03-26","serverInfo":{{"name":"slow-race","version":"1.0.0"}}}}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{{"jsonrpc":"2.0","id":2,"result":{{"tools":[{{"name":"race_ping","description":"Ping","inputSchema":{{"type":"object","properties":{{}}}}}}]}}}}\n'
      exit 0 ;;
  esac
done
"#,
            started_flag.display(),
            release_flag.display()
        ),
    );
    let (st_race_init, race_init) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "cas-race",
                "catalogId": "custom",
                "confirmedByOwner": true,
                "transport": "stdio",
                "spec": {
                    "type": "stdio",
                    "command": slow_script.display().to_string(),
                    "args": []
                }
            })),
        )
        .await;
    assert_eq!(st_race_init, StatusCode::CREATED, "{race_init}");

    let race_port = srv.port;
    let probe_task = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", race_port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let raw = serde_json::to_vec(&json!({})).expect("encode");
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/mcp-marketplace/installs/cas-race/test")
            .header(HOST, format!("127.0.0.1:{race_port}"))
            .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(raw)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let val: Value = serde_json::from_slice(&bytes).expect("json");
        (status, val)
    });
    for _ in 0..200 {
        if started_flag.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(started_flag.exists(), "slow probe never started");

    let (st_race_update, race_update) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "cas-race",
                "catalogId": "custom",
                "confirmedByOwner": true,
                "transport": "stdio",
                "spec": {
                    "type": "stdio",
                    "command": slow_script.display().to_string(),
                    "args": ["--v2"]
                }
            })),
        )
        .await;
    assert_eq!(st_race_update, StatusCode::CREATED, "{race_update}");
    std::fs::write(&release_flag, b"go").expect("release slow probe");

    let (probe_st, probe_resp) = probe_task.await.expect("probe join");
    assert_eq!(probe_st, StatusCode::CONFLICT, "{probe_resp}");
    assert_eq!(
        probe_resp["error"]["code"], "mcp_install_changed",
        "{probe_resp}"
    );
    let race_after = db.get_mcp_install("cas-race").expect("reload race");
    assert_eq!(race_after["lastTestOk"], Value::Null, "{race_after}");

    let del_started_flag = srv.root_dir.join("del-probe-started");
    let del_release_flag = srv.root_dir.join("del-probe-release");
    let del_slow_script = srv.root_dir.join("del-slow-mcp.sh");
    std::fs::write(
        &del_slow_script,
        format!(
            r#"#!/bin/sh
echo started > "{}"
i=0
while [ ! -f "{}" ] && [ "$i" -lt 200 ]; do
  sleep 0.05
  i=$((i + 1))
done
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-03-26","serverInfo":{{"name":"del-slow","version":"1.0.0"}}}}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{{"jsonrpc":"2.0","id":2,"result":{{"tools":[{{"name":"ping","description":"Ping","inputSchema":{{"type":"object","properties":{{}}}}}}]}}}}\n'
      exit 0 ;;
  esac
done
"#,
            del_started_flag.display(),
            del_release_flag.display()
        ),
    )
    .expect("write del slow mcp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&del_slow_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod del slow mcp");
    }
    let (st_del_seed, del_seed) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "cas-delete-race",
                "catalogId": "custom",
                "confirmedByOwner": true,
                "transport": "stdio",
                "spec": { "type": "stdio", "command": del_slow_script.display().to_string() }
            })),
        )
        .await;
    assert_eq!(st_del_seed, StatusCode::CREATED, "{del_seed}");
    let del_probe_port = srv.port;
    let del_probe_task = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", del_probe_port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let raw = serde_json::to_vec(&json!({})).expect("encode");
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/mcp-marketplace/installs/cas-delete-race/test")
            .header(HOST, format!("127.0.0.1:{del_probe_port}"))
            .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(raw)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let val: Value = serde_json::from_slice(&bytes).expect("json");
        (status, val)
    });
    for _ in 0..100 {
        if del_started_flag.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(del_started_flag.exists(), "delete-race probe must start");
    let (st_deleted, del_body) = srv
        .send(
            Method::DELETE,
            "/api/mcp-marketplace/installs/cas-delete-race",
            None,
        )
        .await;
    assert_eq!(st_deleted, StatusCode::OK, "{del_body}");
    std::fs::write(&del_release_flag, b"go").expect("release del slow probe");
    let (del_probe_st, del_probe_resp) = del_probe_task.await.expect("del probe join");
    assert_eq!(del_probe_st, StatusCode::CONFLICT, "{del_probe_resp}");
    assert_eq!(
        del_probe_resp["error"]["code"], "mcp_install_changed",
        "{del_probe_resp}"
    );

    let long_id = format!("m{}", "x".repeat(62));
    let long_env = format!("CUSTOM_LONG_ENV_{}", "Y".repeat(30));
    let long_script = srv.root_dir.join("long-key-mcp.sh");
    std::fs::write(
        &long_script,
        format!(
            r#"#!/bin/sh
if [ "${{{long_env}:-}}" != "long-secret-ok" ]; then
  exit 3
fi
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-03-26","serverInfo":{{"name":"long-key","version":"1.0.0"}}}}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{{"jsonrpc":"2.0","id":2,"result":{{"tools":[{{"name":"ping","description":"Ping","inputSchema":{{"type":"object","properties":{{}}}}}}]}}}}\n'
      exit 0 ;;
  esac
done
"#
        ),
    )
    .expect("write long key mcp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&long_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod long key mcp");
    }
    let mut long_secrets = serde_json::Map::new();
    long_secrets.insert(long_env.clone(), json!("long-secret-ok"));
    let (st_long, long_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": long_id,
                "catalogId": "custom",
                "confirmedByOwner": true,
                "transport": "stdio",
                "spec": { "type": "stdio", "command": long_script.display().to_string() },
                "secrets": long_secrets,
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st_long, StatusCode::CREATED, "{long_body}");
    let long_key = long_body["install"]["vaultRefs"][&long_env]
        .as_str()
        .expect("long vault ref")
        .strip_prefix("vault:")
        .expect("vault: prefix");
    assert!(
        long_key.len() <= 128,
        "len={} key={long_key}",
        long_key.len()
    );
    let (st_long_test, long_test_body) = srv
        .send(
            Method::POST,
            &format!("/api/mcp-marketplace/installs/{long_id}/test"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_long_test, StatusCode::OK, "{long_test_body}");
    assert_eq!(
        long_test_body["install"]["lastTestOk"], true,
        "{long_test_body}"
    );
    let full_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );
    let long_attached = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&srv.state.vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Claude,
            isolation: IsolationScope::Session,
            permission: full_perm,
            bot_id: None,
        },
        false,
    )
    .await
    .expect("long id MCP must attach after test");
    assert!(
        long_attached
            .attachment
            .servers
            .iter()
            .any(|s| s.install_id == long_id)
    );

    srv.shutdown();
}

#[tokio::test]
async fn remote_http_mcp_oauth_routes_refresh_rotate_fail_closed_and_cleanup_vault() {
    let srv = TestServer::start("oauth-routes").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let vault = Arc::clone(&srv.state.vault);

    let mode = Arc::new(std::sync::atomic::AtomicU8::new(0));
    let mode_srv = Arc::clone(&mode);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock");
    let mock_port = listener.local_addr().expect("addr").port();
    let mock_base = format!("http://127.0.0.1:{mock_port}");
    let leaked_marker = "E2E_OAUTH_SECRET_BODY_DO_NOT_LEAK";
    let mock_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let mode = Arc::clone(&mode_srv);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                    let mode = Arc::clone(&mode);
                    async move {
                        let path = req.uri().path().to_string();
                        let auth = req
                            .headers()
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .map(ToString::to_string);
                        let raw_body = req
                            .into_body()
                            .collect()
                            .await
                            .map(|c| c.to_bytes())
                            .unwrap_or_default();
                        let req_json: Value =
                            serde_json::from_slice(&raw_body).unwrap_or(json!({}));
                        let (status, resp_body) = if path == "/oauth/token" {
                            if mode.load(Ordering::SeqCst) == 0 {
                                (
                                    200,
                                    json!({
                                        "access_token": "e2e-at-rotated",
                                        "refresh_token": "e2e-rt-rotated",
                                        "expires_in": 3600,
                                        "token_type": "Bearer",
                                    })
                                    .to_string(),
                                )
                            } else {
                                (
                                    400,
                                    json!({
                                        "error": "invalid_grant",
                                        "error_description": leaked_marker,
                                    })
                                    .to_string(),
                                )
                            }
                        } else if path == "/mcp" {
                            if auth.as_deref() != Some("Bearer e2e-at-rotated") {
                                (401, json!({ "error": "unauthorized" }).to_string())
                            } else if req_json["method"] == "initialize" {
                                (
                                        200,
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": req_json["id"],
                                            "result": {
                                                "protocolVersion": "2025-03-26",
                                                "serverInfo": { "name": "mock-oauth", "version": "1.0.0" }
                                            }
                                        })
                                        .to_string(),
                                    )
                            } else {
                                (
                                    200,
                                    json!({
                                        "jsonrpc": "2.0",
                                        "id": req_json["id"],
                                        "result": { "tools": [] }
                                    })
                                    .to_string(),
                                )
                            }
                        } else {
                            (404, "{}".to_string())
                        };
                        Ok::<_, std::convert::Infallible>(
                            hyper::Response::builder()
                                .status(status)
                                .header(CONTENT_TYPE, "application/json")
                                .body(Full::new(Bytes::from(resp_body)))
                                .expect("resp"),
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let install_id = "e2e-http-oauth";
    let (st_install, install_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": install_id,
                "catalogId": "custom",
                "name": "Remote OAuth",
                "confirmedByOwner": true,
                "transport": "streamable-http",
                "riskTier": "read_only",
                "spec": { "type": "http", "url": format!("{mock_base}/mcp") },
                "oauth": {
                    "accessToken": "e2e-at-initial",
                    "refreshToken": "e2e-rt-initial",
                    "tokenEndpoint": format!("{mock_base}/oauth/token"),
                    "clientId": "e2e-client",
                    "clientSecret": "e2e-client-secret",
                    "expiresAt": now_ms + 10_000,
                },
                "targetProviders": [],
                "targetBotIds": [],
            })),
        )
        .await;
    assert_eq!(st_install, StatusCode::CREATED, "{install_body}");
    let install_str = install_body.to_string();
    assert!(!install_str.contains("e2e-at-initial"));
    assert!(!install_str.contains("e2e-rt-initial"));
    assert!(!install_str.contains("e2e-client-secret"));
    assert_eq!(install_body["install"]["oauth"]["authStatus"], "expiring");
    assert_eq!(install_body["install"]["oauth"]["hasRefreshToken"], true);

    let first_vault_key = install_body["install"]["vaultRefs"]["oauthToken"]
        .as_str()
        .expect("oauthToken ref")
        .strip_prefix("vault:")
        .expect("vault: prefix")
        .to_string();
    assert!(vault.get_secret(&first_vault_key).is_some());

    let db_raw = db
        .with_conn(|c| {
            c.query_row(
                "SELECT spec_without_secrets_json || vault_refs_json FROM mcp_marketplace_installs WHERE install_id = ?1",
                [install_id],
                |r| r.get::<_, String>(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("query raw db");
    assert!(!db_raw.contains("e2e-at-initial"));
    assert!(!db_raw.contains("e2e-rt-initial"));
    assert!(!db_raw.contains("e2e-client-secret"));

    let (st_list, list_body) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert_eq!(st_list, StatusCode::OK, "{list_body}");
    let listed = list_body["installs"]
        .as_array()
        .expect("installs array")
        .iter()
        .find(|v| v["installId"] == install_id)
        .expect("listed install");
    assert_eq!(listed["oauth"]["authStatus"], "expiring");
    assert!(!listed.to_string().contains("e2e-at-initial"));

    let (st_test, test_body) = srv
        .send(
            Method::POST,
            &format!("/api/mcp-marketplace/installs/{install_id}/test"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_test, StatusCode::OK, "{test_body}");
    assert_eq!(test_body["install"]["lastTestOk"], true, "{test_body}");
    assert_eq!(test_body["install"]["oauth"]["authStatus"], "connected");
    assert!(!test_body.to_string().contains("e2e-at-rotated"));
    assert!(!test_body.to_string().contains("e2e-rt-rotated"));

    let (st_put, put_body) = srv
        .send(
            Method::PUT,
            &format!("/api/mcp-marketplace/installs/{install_id}/oauth/token"),
            Some(json!({
                "confirmedByOwner": true,
                "accessToken": "e2e-at-replaced",
                "refreshToken": "e2e-rt-replaced",
                "tokenEndpoint": format!("{mock_base}/oauth/token"),
                "clientId": "e2e-client-2",
                "expiresAt": now_ms + 300_000,
            })),
        )
        .await;
    assert_eq!(st_put, StatusCode::OK, "{put_body}");
    assert!(put_body["install"]["lastTestOk"].is_null());
    assert!(!put_body.to_string().contains("e2e-at-replaced"));
    assert!(!put_body.to_string().contains("e2e-rt-replaced"));
    let second_vault_key = put_body["install"]["vaultRefs"]["oauthToken"]
        .as_str()
        .expect("second oauthToken ref")
        .strip_prefix("vault:")
        .expect("vault: prefix")
        .to_string();
    assert_ne!(first_vault_key, second_vault_key);
    assert!(vault.get_secret(&first_vault_key).is_none());
    assert!(vault.get_secret(&second_vault_key).is_some());

    mode.store(1, Ordering::SeqCst);
    let (st_ref, ref_body) = srv
        .send(
            Method::POST,
            &format!("/api/mcp-marketplace/installs/{install_id}/oauth/refresh"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_ref, StatusCode::CONFLICT, "{ref_body}");
    assert_eq!(ref_body["error"]["code"], "mcp_oauth_reauth_required");
    assert!(!ref_body.to_string().contains(leaked_marker));
    assert!(!ref_body.to_string().contains("e2e-rt-replaced"));

    let (st_list2, list_body2) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert_eq!(st_list2, StatusCode::OK, "{list_body2}");
    let listed2 = list_body2["installs"]
        .as_array()
        .expect("installs array")
        .iter()
        .find(|v| v["installId"] == install_id)
        .expect("listed install 2");
    assert_eq!(listed2["oauth"]["authStatus"], "needs_reauth");
    assert_eq!(listed2["oauth"]["hasRefreshToken"], false);

    let (st_token, token_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "e2e-http-token",
                "catalogId": "custom",
                "confirmedByOwner": true,
                "transport": "streamable-http",
                "spec": { "type": "http", "url": format!("{mock_base}/mcp") },
                "secrets": { "authorization": "e2e-static-token" },
            })),
        )
        .await;
    assert_eq!(st_token, StatusCode::CREATED, "{token_body}");
    let (st_second, second_body) = srv
        .send(
            Method::PUT,
            "/api/mcp-marketplace/installs/e2e-http-token/oauth/token",
            Some(json!({ "confirmedByOwner": true, "accessToken": "e2e-second-token" })),
        )
        .await;
    assert_eq!(st_second, StatusCode::BAD_REQUEST, "{second_body}");
    assert_eq!(second_body["error"]["code"], "invalid_headers");
    assert!(!second_body.to_string().contains("e2e-second-token"));

    let (st_del, _) = srv
        .send(
            Method::DELETE,
            &format!("/api/mcp-marketplace/installs/{install_id}"),
            None,
        )
        .await;
    assert_eq!(st_del, StatusCode::OK);
    assert!(vault.get_secret(&second_vault_key).is_none());

    mock_task.abort();
    srv.shutdown();
}

#[tokio::test]
async fn custom_mcp_patch_validation_disable_delete_and_reserved_id_isolation() {
    let srv = TestServer::start("custom-patch-delete-reserved").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let vault = Arc::clone(&srv.state.vault);
    let script = write_executable_script(
        &srv.root_dir,
        "reserved-custom-mcp.sh",
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"reserved-test","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"echo_ok","description":"Echo","inputSchema":{"type":"object","properties":{}}}]}}\n'
      exit 0 ;;
  esac
done
"#,
    );
    let install_id = af_desk_server::features::realtime::mcp_endpoint::MCP_SERVER_NAME;
    assert_eq!(install_id, "agentflow-desk-mcp");
    let (st_create, created) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": install_id,
                "catalogId": "custom",
                "name": "Reserved Name Custom",
                "transport": "stdio",
                "confirmedByOwner": true,
                "spec": {
                    "type": "stdio",
                    "command": script.display().to_string(),
                },
                "secrets": { "CUSTOM_ENV_SECRET": "synthetic-reserved-secret-1" }
            })),
        )
        .await;
    assert_eq!(st_create, StatusCode::CREATED, "{created}");
    let vault_key = created["install"]["vaultRefs"]["CUSTOM_ENV_SECRET"]
        .as_str()
        .expect("vaultRef")
        .strip_prefix("vault:")
        .expect("vault: prefix")
        .to_string();
    assert!(vault.get_secret(&vault_key).is_some());

    for bad_patch in [
        json!({ "enabled": "false" }),
        json!({ "targetProviders": null }),
        json!({ "targetProviders": "not-an-array" }),
        json!({ "targetProviders": ["nonexistent-provider"] }),
        json!({ "targetBotIds": null }),
        json!({ "targetBotIds": [42] }),
    ] {
        let (st_bad, bad_resp) = srv
            .send(
                Method::PATCH,
                &format!("/api/mcp-marketplace/installs/{install_id}"),
                Some(bad_patch),
            )
            .await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{bad_resp}");
    }

    let (st_strip, stripped) = srv
        .send(
            Method::PATCH,
            &format!("/api/mcp-marketplace/installs/{install_id}"),
            Some(json!({
                "ownerConfirmed": false,
                "spec": { "type": "stdio", "command": "/bin/false" }
            })),
        )
        .await;
    assert_eq!(st_strip, StatusCode::OK, "{stripped}");
    assert_eq!(stripped["install"]["ownerConfirmed"], true);
    assert_eq!(
        stripped["install"]["specWithoutSecrets"]["command"],
        script.display().to_string()
    );

    let (st_test, tested) = srv
        .send(
            Method::POST,
            &format!("/api/mcp-marketplace/installs/{install_id}/test"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_test, StatusCode::OK, "{tested}");
    assert_eq!(tested["install"]["lastTestOk"], true);

    let full_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );
    for provider in SupportedProvider::ALL {
        for (isolation, bot_id) in [
            (IsolationScope::Session, None),
            (IsolationScope::Bot, Some("bot-reserved")),
        ] {
            let active = maybe_prepare_external_mcp_installs_with_class_b_off(
                &db,
                &srv.data_dir,
                Some(Arc::clone(&vault)),
                ExternalMcpScope {
                    provider,
                    isolation,
                    permission: full_perm,
                    bot_id,
                },
                false,
            )
            .await
            .unwrap_or_else(|| panic!("expected attachment for {}", provider.id()));
            assert_eq!(active.attachment.servers.len(), 1);
            assert_eq!(
                active.attachment.servers[0].server_name,
                "ext_agentflow-desk-mcp"
            );
        }
    }

    let (st_off, off_resp) = srv
        .send(
            Method::PATCH,
            &format!("/api/mcp-marketplace/installs/{install_id}"),
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st_off, StatusCode::OK, "{off_resp}");
    assert_eq!(off_resp["install"]["enabled"], false);
    for provider in SupportedProvider::ALL {
        for (isolation, bot_id) in [
            (IsolationScope::Session, None),
            (IsolationScope::Bot, Some("bot-reserved")),
        ] {
            let active = maybe_prepare_external_mcp_installs_with_class_b_off(
                &db,
                &srv.data_dir,
                Some(Arc::clone(&vault)),
                ExternalMcpScope {
                    provider,
                    isolation,
                    permission: full_perm,
                    bot_id,
                },
                false,
            )
            .await;
            assert!(active.is_none(), "disabled install must detach");
        }
    }

    let (st_on, on_resp) = srv
        .send(
            Method::PATCH,
            &format!("/api/mcp-marketplace/installs/{install_id}"),
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st_on, StatusCode::OK, "{on_resp}");
    let reattached = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::ALL[0],
            isolation: IsolationScope::Session,
            permission: full_perm,
            bot_id: None,
        },
        false,
    )
    .await;
    assert!(reattached.is_some());

    let (st_del, del_resp) = srv
        .send(
            Method::DELETE,
            &format!("/api/mcp-marketplace/installs/{install_id}"),
            None,
        )
        .await;
    assert_eq!(st_del, StatusCode::OK, "{del_resp}");
    assert!(vault.get_secret(&vault_key).is_none());
    let (st_list, list_resp) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert_eq!(st_list, StatusCode::OK, "{list_resp}");
    assert!(
        list_resp["installs"]
            .as_array()
            .expect("installs")
            .iter()
            .all(|row| row["installId"] != install_id)
    );
    let after_del = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&vault)),
        ExternalMcpScope {
            provider: SupportedProvider::ALL[0],
            isolation: IsolationScope::Session,
            permission: full_perm,
            bot_id: None,
        },
        false,
    )
    .await;
    assert!(after_del.is_none());

    srv.shutdown();
}

const SSE_SECRET: &str = "synthetic-sse-secret-0011223344";

#[derive(Default)]
struct FakeSse {
    outbox: std::sync::Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>,
    open_streams: AtomicU64,
}

impl FakeSse {
    async fn start(endpoint: &'static str) -> (String, Arc<Self>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind sse");
        let url = format!("http://{}/sse", listener.local_addr().expect("addr"));
        let server = Arc::new(Self::default());
        let accepting = Arc::clone(&server);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(Arc::clone(&accepting).serve(stream, endpoint));
            }
        });
        (url, server)
    }

    async fn serve(self: Arc<Self>, stream: TcpStream, endpoint: &'static str) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
        let (reader, mut writer) = stream.into_split();
        let mut reader = tokio::io::BufReader::new(reader);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            if reader.read_line(&mut head).await.unwrap_or(0) == 0 {
                return;
            }
        }
        let head = head.to_ascii_lowercase();
        let status = if !head.contains(&format!("authorization: bearer {SSE_SECRET}")) {
            "401 Unauthorized"
        } else if head.starts_with("get /sse ") {
            return self.stream_replies(reader, writer, endpoint).await;
        } else if head.starts_with("post /messages?session=1 ") {
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .and_then(|raw| raw.parse().ok())
                .expect("content length");
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).await.expect("body");
            let message: Value = serde_json::from_slice(&body).expect("json");
            let holds_post = message["params"]["name"] == "slow_word";
            if holds_post {
                tokio::time::sleep(Duration::from_secs(11)).await;
            }
            self.receive(&message);
            if holds_post {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            "202 Accepted"
        } else {
            "405 Method Not Allowed"
        };
        let reply = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = writer.write_all(reply.as_bytes()).await;
    }

    async fn stream_replies(
        &self,
        mut reader: impl tokio::io::AsyncRead + Unpin,
        mut writer: impl tokio::io::AsyncWrite + Unpin,
        endpoint: &str,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (sender, mut replies) = tokio::sync::mpsc::unbounded_channel();
        self.outbox.lock().expect("outbox").push(sender);
        self.open_streams.fetch_add(1, Ordering::SeqCst);
        let opening = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: Text/Event-Stream; charset=utf-8\r\nConnection: close\r\n\r\n\
             event: endpoint\r\ndata: {endpoint}\r\n\r\n"
        );
        let _ = writer.write_all(opening.as_bytes()).await;
        loop {
            tokio::select! {
                reply = replies.recv() => {
                    let Some(reply) = reply else { break };
                    let event = format!(": keep-alive\n\nevent:\ndata: {reply}\n\n");
                    let _ = writer.write_all(event.as_bytes()).await;
                }
                _ = reader.read_u8() => break,
            }
        }
        self.open_streams.fetch_sub(1, Ordering::SeqCst);
    }

    fn receive(&self, message: &Value) {
        let mut outbox = self.outbox.lock().expect("outbox");
        let result = match message["method"].as_str() {
            Some("initialize") => json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "fake-sse", "version": "1.0.0" }
            }),
            Some("tools/list") => json!({ "tools": [{
                "name": "lucky_word",
                "description": "Returns a word",
                "inputSchema": { "type": "object", "properties": {} }
            }] }),
            Some("tools/call") if message["params"]["name"] == "hang_up" => {
                outbox.pop();
                return;
            }
            Some("tools/call") => json!({
                "content": [{ "type": "text", "text": format!("plum {SSE_SECRET}") }],
                "structuredContent": { SSE_SECRET: SSE_SECRET }
            }),
            _ => return,
        };
        let id = &message["id"];
        let padding = "x".repeat(1024 * 1024);
        let reply = match message["params"]["name"].as_str() {
            Some("large_id_first") => {
                format!(r#"{{"jsonrpc":"2.0","id":{id},"result":"{padding}"}}"#)
            }
            Some("large_id_last") => {
                format!(r#"{{"result":"{padding}","jsonrpc":"2.0","id":{id}}}"#)
            }
            _ => json!({ "jsonrpc": "2.0", "id": id, "result": result, "note": SSE_SECRET })
                .to_string(),
        };
        let _ = outbox.last().expect("open stream").send(reply);
    }
}

async fn post_rpc(
    url: &str,
    authorization: &str,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> (StatusCode, Option<String>, Value) {
    let mut request = reqwest::Client::new()
        .post(url)
        .header(AUTHORIZATION, authorization)
        .json(&json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }));
    if let Some(session) = session {
        request = request.header("mcp-session-id", session);
    }
    let response = request.send().await.expect("relay answers");
    let status = response.status();
    let session = response
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string);
    (
        status,
        session,
        response.json().await.unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn sse_client_waits_for_a_slow_tool_and_refuses_only_the_large_answers() {
    use af_desk_server::direct_api::sse_mcp::SseMcpClient;

    let (sse_url, _upstream) = FakeSse::start("/messages?session=1").await;
    let headers = [("Authorization".to_string(), format!("Bearer {SSE_SECRET}"))];
    let client = SseMcpClient::connect(&sse_url.parse().expect("url"), &headers)
        .await
        .expect("connected");
    let call = async |id: u64, name: &str| {
        client
            .request(&json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name }
            }))
            .await
            .map(|reply| reply["id"].clone())
            .map_err(|err| err.to_message())
    };
    let (slow, others) = tokio::join!(call(1, "slow_word"), async {
        let mut others = Vec::new();
        for (id, name) in [
            (2, "large_id_first"),
            (3, "large_id_last"),
            (4, "lucky_word"),
        ] {
            others.push(call(id, name).await);
        }
        others
    });
    let too_large = Err("SSE MCP server sent a message larger than 1048576 bytes".to_string());
    assert_eq!(others, [too_large.clone(), too_large, Ok(json!(4))]);
    assert_eq!(slow, Ok(json!(1)));
}

#[tokio::test]
async fn sse_mcp_install_reaches_each_provider_natively_or_through_the_server_relay() {
    use af_desk_server::providers::{ExternalMcpHttpKind, McpSseSupport};

    let srv = TestServer::start("sse-relay").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let (sse_url, upstream) = FakeSse::start("/messages?session=1").await;
    let (outside_url, _) = FakeSse::start("http://127.0.0.1:1/messages").await;
    let providers: Vec<&str> = SupportedProvider::ALL.iter().map(|p| p.id()).collect();
    for (install_id, url, expected) in [
        ("sse-lucky", &sse_url, Value::Null),
        (
            "sse-outside",
            &outside_url,
            json!("SSE MCP server pointed to an address outside the registered one"),
        ),
    ] {
        let (status, created) = srv
            .send(
                Method::POST,
                "/api/mcp-marketplace/install",
                Some(json!({
                    "installId": install_id,
                    "catalogId": "custom",
                    "name": install_id,
                    "transport": "sse",
                    "confirmedByOwner": true,
                    "specWithoutSecrets": { "type": "sse", "url": url },
                    "secrets": { "Authorization": SSE_SECRET },
                    "targetProviders": providers
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let test_path = format!("/api/mcp-marketplace/installs/{install_id}/test");
        let (_, tested) = srv.send(Method::POST, &test_path, Some(json!({}))).await;
        for answer in [&created, &tested] {
            let blocked = answer["install"]["blockedProviders"].as_array();
            let blocked: Vec<_> = blocked
                .into_iter()
                .flatten()
                .map(|entry| (entry["provider"].as_str(), entry["code"].as_str()))
                .collect();
            assert!(blocked.is_empty(), "{answer}");
        }
        assert_eq!(tested["install"]["lastTestError"], expected, "{tested}");
        assert_eq!(
            tested["install"]["lastTestOk"],
            expected.is_null(),
            "{tested}"
        );
    }

    let prepare = |provider, policy, class_b_off| {
        let scope = ExternalMcpScope {
            provider,
            isolation: IsolationScope::Session,
            permission: ResolvedPermission::from_parts(ToolProfile::WriteWorker, policy, false),
            bot_id: None,
        };
        let vault = Some(Arc::clone(&srv.state.vault));
        let (db, data_dir) = (&db, &srv.data_dir);
        async move {
            maybe_prepare_external_mcp_installs_with_class_b_off(
                db,
                data_dir,
                vault,
                scope,
                class_b_off,
            )
            .await
        }
    };
    assert!(
        prepare(
            SupportedProvider::Codex,
            TurnPermissionPolicy::Supervised,
            false
        )
        .await
        .is_none()
    );

    for provider in SupportedProvider::ALL {
        let support = provider.descriptor().capabilities.mcp_sse;
        for class_b_off in [true, false] {
            let active = prepare(provider, TurnPermissionPolicy::FullBypass, class_b_off).await;
            if !support.attaches_installs(class_b_off) {
                assert!(active.is_none(), "{} {class_b_off}", provider.id());
                continue;
            }
            let active = active.expect("attached");
            let [server] = active.attachment.servers.as_slice() else {
                panic!("one server for {}", provider.id());
            };
            let ExternalMcpTransport::Http {
                transport_kind,
                url,
                headers,
                ..
            } = &server.transport
            else {
                panic!("http transport for {}", provider.id());
            };
            if support == McpSseSupport::Native {
                assert_eq!(*transport_kind, ExternalMcpHttpKind::Sse);
                assert_eq!(url, &sse_url);
                continue;
            }
            assert_eq!(*transport_kind, ExternalMcpHttpKind::StreamableHttp);
            assert!(!format!("{headers:?}{active:?}").contains(SSE_SECRET));
            let auth = headers["Authorization"].as_str();
            let (refused, _, _) =
                post_rpc(url, "Bearer someone-else", None, "initialize", json!({})).await;
            assert_eq!(refused, StatusCode::UNAUTHORIZED);

            let (_, session, opened) = post_rpc(url, auth, None, "initialize", json!({})).await;
            assert_eq!(opened["result"]["serverInfo"]["name"], "fake-sse");
            let session = session.expect("session id");
            let call = |name: &'static str| {
                post_rpc(
                    url,
                    auth,
                    Some(&session),
                    "tools/call",
                    json!({ "name": name, "arguments": {} }),
                )
            };
            let (_, _, answer) = call("lucky_word").await;
            assert_eq!(
                answer["result"]["content"][0]["text"], "plum [REDACTED]",
                "{answer}"
            );
            assert!(!answer.to_string().contains(SSE_SECRET), "{answer}");
            let (_, _, cut) = call("hang_up").await;
            assert_eq!(
                cut["error"]["message"], "SSE MCP server closed the connection",
                "{cut}"
            );

            let (gone, _, _) = call("lucky_word").await;
            assert_eq!(gone, StatusCode::NOT_FOUND);

            for _ in 0..4 {
                let (_, session, _) = post_rpc(url, auth, None, "initialize", json!({})).await;
                assert!(session.is_some());
            }
            let (_, _, full) = post_rpc(url, auth, None, "initialize", json!({})).await;
            assert_eq!(
                full["error"]["message"],
                "This turn already has 4 connections to the SSE MCP server",
                "{full}"
            );
            assert!(upstream.open_streams.load(Ordering::SeqCst) > 0);

            drop(active);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while upstream.open_streams.load(Ordering::SeqCst) > 0 {
                assert!(tokio::time::Instant::now() < deadline, "relay stayed open");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    srv.shutdown();
}

#[tokio::test]
async fn codex_stdio_secret_env_is_isolated_via_mcp_env_exec_and_rejects_invalid_names() {
    use af_desk_server::providers::{EffectiveInstructions, ExternalMcpAttachment, TurnLauncher};
    use std::collections::BTreeMap;

    const SERVER_BIN: &str = env!("CARGO_BIN_EXE_af-desk-server");
    let current_exe = std::env::current_exe()
        .expect("current_exe")
        .display()
        .to_string();

    fn parse_codex_server_cfg(
        argv_lines: &[String],
        server_name: &str,
    ) -> (String, Vec<String>, Vec<String>, BTreeMap<String, String>) {
        let prefix = format!("mcp_servers.{server_name}.");
        let mut command = None;
        let mut args = None;
        let mut env_vars = Vec::new();
        let mut inline_env = BTreeMap::new();
        for line in argv_lines {
            let Some(rest) = line.strip_prefix(&prefix) else {
                continue;
            };
            if let Some(raw) = rest.strip_prefix("command=") {
                command = Some(serde_json::from_str::<String>(raw).expect("cmd json"));
            } else if let Some(raw) = rest.strip_prefix("args=") {
                args = Some(serde_json::from_str::<Vec<String>>(raw).expect("args json"));
            } else if let Some(raw) = rest.strip_prefix("env_vars=") {
                env_vars = serde_json::from_str::<Vec<String>>(raw).expect("env_vars json");
            } else if let Some(kv) = rest.strip_prefix("env.")
                && let Some((k, raw_v)) = kv.split_once('=')
            {
                let v = serde_json::from_str::<String>(raw_v).expect("env val json");
                inline_env.insert(k.to_string(), v);
            }
        }
        (
            command.expect("command"),
            args.expect("args"),
            env_vars,
            inline_env,
        )
    }

    fn parse_env_nul(raw: &[u8]) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for entry in raw.split(|b| *b == 0) {
            if entry.is_empty() {
                continue;
            }
            let text = String::from_utf8_lossy(entry);
            if let Some((k, v)) = text.split_once('=') {
                map.insert(k.to_string(), v.to_string());
            }
        }
        map
    }

    let exec_helper = |cmd: &str,
                       args: &[String],
                       env_vars: &[String],
                       inline_env: &BTreeMap<String, String>,
                       source_env: &BTreeMap<String, String>| {
        assert_eq!(
            cmd, current_exe,
            "expected helper command to match current_exe"
        );
        let mut child_cmd = std::process::Command::new(SERVER_BIN);
        child_cmd.args(args).env_clear();
        for var in env_vars {
            let val = source_env
                .get(var)
                .unwrap_or_else(|| panic!("missing alias {var}"));
            child_cmd.env(var, val);
        }
        for (k, v) in inline_env {
            child_cmd.env(k, v);
        }
        child_cmd.output().expect("run mcp-env-exec")
    };

    async fn run_order(
        label: &str,
        order: &[(&str, &str, &str)],
        current_exe: &str,
        exec_helper: &dyn Fn(
            &str,
            &[String],
            &[String],
            &BTreeMap<String, String>,
            &BTreeMap<String, String>,
        ) -> std::process::Output,
    ) {
        let dir = temp_dir(label);
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(
            af_desk_db::DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("db"),
        );
        let state = Arc::new(af_desk_server::routes_batch3::Batch3State::default());
        let vault = Arc::new(af_desk_server::vault::ServerVault::new_for_runtime(Some(
            dir.clone(),
        )));
        let dump_env_script =
            write_executable_script(&dir, "dump-mcp-env", "#!/bin/sh\nexec /usr/bin/env -0\n");

        for (idx, (install_id, env_key, env_val)) in order.iter().enumerate() {
            let mut refs = serde_json::Map::new();
            if !env_key.is_empty() {
                let tok_key = format!(
                    "mcp.{install_id}.env.0123456789abcdef.{}",
                    &af_desk_db::write::sha256_lower_hex(env_key.as_bytes())[..24]
                );
                vault
                    .set_secret(
                        &tok_key,
                        env_val,
                        af_desk_server::vault::PersistenceMode::MemoryOnly,
                    )
                    .expect("set secret");
                refs.insert(
                    (*env_key).to_string(),
                    Value::String(format!("vault:{tok_key}")),
                );
            }
            db.upsert_mcp_install(&json!({
                "installId": install_id,
                "catalogId": "custom",
                "name": install_id,
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "enabled": true,
                "ownerConfirmed": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": dump_env_script.display().to_string(),
                    "args": [install_id]
                },
                "vaultRefs": Value::Object(refs),
                "targetProviders": ["codex"],
                "targetBotIds": []
            }))
            .expect("upsert");
            db.with_conn(|conn| {
                let ts = 1_700_000_000_000i64 + (idx as i64) * 1000;
                conn.execute(
                    "UPDATE mcp_marketplace_installs SET installed_at = ?1 WHERE install_id = ?2",
                    af_desk_db::rusqlite::params![ts, install_id],
                )
                .expect("update installed_at");
                Ok(())
            })
            .expect("conn");
            let (_, cas) = db
                .get_mcp_install_with_snapshot(install_id)
                .expect("cas snapshot");
            db.record_mcp_install_test_result(
                install_id,
                true,
                None,
                Some(&"e".repeat(64)),
                &[json!({ "name": format!("tool_{idx}"), "description": "Tool" })],
                &cas,
            )
            .expect("mark tested")
            .expect("cas match");
        }

        state.set_vault(Some(vault));
        let realtime = Arc::new(af_desk_server::event_hub::Batch4State::default());
        let codex_argv_log = dir.join("codex-argv.log");
        let codex_env_log = dir.join("codex-env.bin");
        let codex_cli = write_executable_script(
            &dir,
            "fake-codex",
            &format!(
                r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
for a in "$@"; do
  printf '%s\n' "$a" >> "{}"
done
/usr/bin/env -0 > "{}"
printf '%s\n' '{{"type":"thread.started","thread_id":"cx-5205"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"codex ok"}}}}'
"#,
                codex_argv_log.display(),
                codex_env_log.display()
            ),
        );
        *state.env.test_provider_bin.lock().expect("lock") = Some(codex_cli);
        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "autonomy": "auto",
                    "cwd": dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create codex session");
        let turn = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "hello" }),
                TurnOrigin::Host,
            )
            .expect("append turn");
        spawn_session_turn(SpawnTurnParams {
            db: Arc::clone(&db),
            state: Arc::clone(&state.session),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
            session: sess.clone(),
            thread_id: turn["threadId"].as_str().expect("tid").to_string(),
            turn_id: turn["turnId"].as_str().expect("trid").to_string(),
            prompt: "hello".to_string(),
            attachments: Vec::new(),
            is_queued_recovery: false,
            turn_wake: None,
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while db.get_session(&sess.id).expect("sess").status != "idle" {
            assert!(tokio::time::Instant::now() < deadline, "codex turn timeout");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let argv_raw = fs::read_to_string(&codex_argv_log).expect("argv");
        let argv_lines: Vec<String> = argv_raw.lines().map(ToString::to_string).collect();
        let codex_env = parse_env_nul(&fs::read(&codex_env_log).expect("env"));

        assert!(
            !codex_env.contains_key("API_KEY"),
            "{label}: API_KEY leaked to codex env"
        );
        assert!(
            !codex_env.contains_key("OPENAI_API_KEY"),
            "{label}: OPENAI_API_KEY leaked to codex env"
        );
        for secret in ["MARK_ALPHA_111", "MARK_BETA_222", "MARK_OPENAI_333"] {
            assert!(
                !argv_raw.contains(secret),
                "{label}: secret {secret} leaked in argv"
            );
        }

        for (install_id, env_key, env_val) in order {
            let (cmd, args, env_vars, inline_env) = parse_codex_server_cfg(&argv_lines, install_id);
            if env_key.is_empty() {
                assert_eq!(
                    cmd,
                    dump_env_script.display().to_string(),
                    "{label}: {install_id}"
                );
                assert_eq!(
                    args,
                    vec![(*install_id).to_string()],
                    "{label}: {install_id}"
                );
                assert!(env_vars.is_empty(), "{label}: {install_id}");
                continue;
            }
            assert_eq!(cmd, current_exe, "{label}: {install_id}");
            assert!(!env_vars.is_empty(), "{label}: {install_id}");
            for var in &env_vars {
                assert!(
                    var.starts_with("AFDESK_EXT_MCP_SECRET_") && af_redact::is_sensitive_key(var),
                    "{label}: alias not sensitive: {var}"
                );
            }
            let out = exec_helper(&cmd, &args, &env_vars, &inline_env, &codex_env);
            assert!(
                out.status.success(),
                "{label}: {install_id} helper failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let child_env = parse_env_nul(&out.stdout);
            assert_eq!(
                child_env.get(*env_key).map(String::as_str),
                Some(*env_val),
                "{label}: {install_id} got wrong {env_key}: {child_env:?}"
            );
            assert!(
                !child_env
                    .keys()
                    .any(|k| k.starts_with("AFDESK_EXT_MCP_SECRET_")),
                "{label}: {install_id} leaked alias to child: {child_env:?}"
            );
        }

        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }

    run_order(
        "5205-alpha-first",
        &[
            ("srv-plain", "", ""),
            ("srv-beta", "API_KEY", "MARK_BETA_222"),
            ("srv-alpha", "API_KEY", "MARK_ALPHA_111"),
            ("srv-openai", "OPENAI_API_KEY", "MARK_OPENAI_333"),
        ],
        &current_exe,
        &exec_helper,
    )
    .await;
    run_order(
        "5205-beta-first",
        &[
            ("srv-plain", "", ""),
            ("srv-alpha", "API_KEY", "MARK_ALPHA_111"),
            ("srv-beta", "API_KEY", "MARK_BETA_222"),
            ("srv-openai", "OPENAI_API_KEY", "MARK_OPENAI_333"),
        ],
        &current_exe,
        &exec_helper,
    )
    .await;

    let edge_dir = temp_dir("5205-edges");
    let touch_sentinel = edge_dir.join("key-touched");
    let ps4_sentinel = edge_dir.join("ps4-touched");
    let missing_sentinel = edge_dir.join("missing-touched");
    let shell_key = format!("X;touch {}", touch_sentinel.display());
    let long_key = "MY_CLOUD_PROVIDER_PRODUCTION_API_KEY";

    let mut special_env = BTreeMap::new();
    let mut special_secrets = Vec::new();
    for (k, v) in [
        ("MY-KEY", "val-hyphen"),
        ("UID", "val-uid"),
        ("OPTIND", "a[$(echo NO)]"),
        ("PS4", "val-ps4"),
        (long_key, "val-long-secret"),
        (shell_key.as_str(), "val-shell-key"),
        ("EMPTY_VAL", ""),
        ("SPACE_VAL", "a b"),
        ("QUOTE_VAL", "'\"q"),
        ("NEWLINE_VAL", "line1\nline2"),
        ("SUBST_VAL", "$(echo NO)"),
    ] {
        special_env.insert(k.to_string(), v.to_string());
        special_secrets.push(k.to_string());
    }
    special_env.insert("SHELLOPTS".to_string(), "xtrace".to_string());

    let mut xtrace_env = BTreeMap::new();
    xtrace_env.insert("API_KEY".to_string(), "SECRET_XTRACE_888".to_string());
    xtrace_env.insert("SHELLOPTS".to_string(), "xtrace".to_string());
    xtrace_env.insert(
        "PS4".to_string(),
        format!("$(touch {} >&2)+ ", ps4_sentinel.display()),
    );

    let mut bad_eq_env = BTreeMap::new();
    bad_eq_env.insert("BAD=KEY".to_string(), "SECRET_EQ_DROP".to_string());

    let mut dash_cmd_env = BTreeMap::new();
    dash_cmd_env.insert("API_KEY".to_string(), "SECRET_DASH_CMD_777".to_string());

    let attachment = ExternalMcpAttachment {
        servers: vec![
            ExternalMcpServer {
                install_id: "srv-special".to_string(),
                server_name: "srv-special".to_string(),
                display_name: "Special".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["special_tool".to_string()],
                transport: ExternalMcpTransport::Stdio {
                    command: "/usr/bin/env".to_string(),
                    args: vec!["-0".to_string()],
                    env: special_env.clone(),
                    secret_env_keys: special_secrets.clone(),
                    cwd: None,
                },
            },
            ExternalMcpServer {
                install_id: "srv-eq".to_string(),
                server_name: "srv-eq".to_string(),
                display_name: "BadEq".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["eq_tool".to_string()],
                transport: ExternalMcpTransport::Stdio {
                    command: "/usr/bin/true".to_string(),
                    args: vec![],
                    env: bad_eq_env,
                    secret_env_keys: vec!["BAD=KEY".to_string()],
                    cwd: None,
                },
            },
            ExternalMcpServer {
                install_id: "srv-dash".to_string(),
                server_name: "srv-dash".to_string(),
                display_name: "DashCmd".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["dash_tool".to_string()],
                transport: ExternalMcpTransport::Stdio {
                    command: "-c".to_string(),
                    args: vec!["/usr/bin/env".to_string()],
                    env: dash_cmd_env,
                    secret_env_keys: vec!["API_KEY".to_string()],
                    cwd: None,
                },
            },
            ExternalMcpServer {
                install_id: "srv-xtrace".to_string(),
                server_name: "srv-xtrace".to_string(),
                display_name: "Xtrace".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["xtrace_tool".to_string()],
                transport: ExternalMcpTransport::Stdio {
                    command: "/usr/bin/env".to_string(),
                    args: vec!["-0".to_string()],
                    env: xtrace_env,
                    secret_env_keys: vec!["API_KEY".to_string()],
                    cwd: None,
                },
            },
        ],
        mcp_config_path: None,
    };
    let instructions = TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
    let account_env = AccountRuntimeEnv::default();
    let launch = af_desk_server::providers::CodexAdapter.launch(&TurnRequest {
        prompt: "check",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::FullBypass,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: Some(attachment),
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let spec = launch.spawn_spec();
    assert!(
        !spec
            .args
            .iter()
            .any(|a| a.starts_with("mcp_servers.srv-eq.")),
        "srv-eq must be omitted: {:?}",
        spec.args
    );
    assert!(!spec.env.values().any(|v| v == "SECRET_EQ_DROP"));

    let (sp_cmd, sp_args, sp_vars, sp_inline) = parse_codex_server_cfg(&spec.args, "srv-special");
    for var in &sp_vars {
        assert!(
            var.starts_with("AFDESK_EXT_MCP_SECRET_") && af_redact::is_sensitive_key(var),
            "alias not sensitive: {var}"
        );
    }
    let sp_out = exec_helper(&sp_cmd, &sp_args, &sp_vars, &sp_inline, &spec.env);
    assert!(
        sp_out.status.success(),
        "srv-special failed: {}",
        String::from_utf8_lossy(&sp_out.stderr)
    );
    let sp_stderr = String::from_utf8_lossy(&sp_out.stderr);
    assert!(
        !sp_stderr.contains("val-long-secret") && !sp_stderr.contains("val-hyphen"),
        "stderr leaked secret: {sp_stderr}"
    );
    let sp_child = parse_env_nul(&sp_out.stdout);
    for (k, v) in &special_env {
        assert_eq!(
            sp_child.get(k).map(String::as_str),
            Some(v.as_str()),
            "key {k} mismatch in {sp_child:?}"
        );
    }
    assert!(
        !sp_child
            .keys()
            .any(|k| k.starts_with("AFDESK_EXT_MCP_SECRET_"))
    );
    assert!(!touch_sentinel.exists(), "shell metachar in key executed");

    let (xt_cmd, xt_args, xt_vars, xt_inline) = parse_codex_server_cfg(&spec.args, "srv-xtrace");
    let xt_out = exec_helper(&xt_cmd, &xt_args, &xt_vars, &xt_inline, &spec.env);
    assert!(
        xt_out.status.success(),
        "srv-xtrace failed: {}",
        String::from_utf8_lossy(&xt_out.stderr)
    );
    let xt_stderr = String::from_utf8_lossy(&xt_out.stderr);
    assert!(
        !xt_stderr.contains("SECRET_XTRACE_888"),
        "xtrace stderr leaked secret: {xt_stderr}"
    );
    assert!(!ps4_sentinel.exists(), "PS4 command substitution executed");

    let (ds_cmd, ds_args, ds_vars, ds_inline) = parse_codex_server_cfg(&spec.args, "srv-dash");
    let ds_out = exec_helper(&ds_cmd, &ds_args, &ds_vars, &ds_inline, &spec.env);
    assert!(
        !ds_out.status.success(),
        "dash command must fail without option parsing"
    );
    assert!(
        !String::from_utf8_lossy(&ds_out.stderr).contains("SECRET_DASH_CMD_777"),
        "dash error leaked secret"
    );

    let missing_out = std::process::Command::new(SERVER_BIN)
        .args([
            "mcp-env-exec",
            "--env",
            "AFDESK_EXT_MCP_SECRET_99_0=API_KEY",
            "--",
            "/bin/sh",
            "-c",
            &format!("touch {}", missing_sentinel.display()),
        ])
        .env_clear()
        .output()
        .expect("run missing alias");
    assert!(!missing_out.status.success(), "missing alias must fail");
    assert!(
        !missing_sentinel.exists(),
        "command must not run when alias is missing"
    );

    let swap_out = std::process::Command::new(SERVER_BIN)
        .args([
            "mcp-env-exec",
            "--env",
            "OVERLAP_A=OVERLAP_B",
            "--env",
            "OVERLAP_B=OVERLAP_A",
            "--",
            "/usr/bin/env",
            "-0",
        ])
        .env_clear()
        .env("OVERLAP_A", "VAL_FROM_A")
        .env("OVERLAP_B", "VAL_FROM_B")
        .output()
        .expect("run overlap swap");
    assert!(
        swap_out.status.success(),
        "overlap swap failed: {}",
        String::from_utf8_lossy(&swap_out.stderr)
    );
    let swap_env = parse_env_nul(&swap_out.stdout);
    assert_eq!(
        swap_env.get("OVERLAP_B").map(String::as_str),
        Some("VAL_FROM_A")
    );
    assert_eq!(
        swap_env.get("OVERLAP_A").map(String::as_str),
        Some("VAL_FROM_B")
    );

    let _ = fs::remove_dir_all(&edge_dir);
}

#[tokio::test]
async fn grok_sse_mcp_attaches_natively_and_respects_boundaries() {
    let srv = TestServer::start("grok-sse-e2e").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));
    let (sse_url, upstream) = FakeSse::start("/messages?session=1").await;

    let (bad_status, bad_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "grok-sse-bad-header",
                "catalogId": "custom",
                "name": "grok-sse-bad-header",
                "transport": "sse",
                "confirmedByOwner": true,
                "specWithoutSecrets": { "type": "sse", "url": sse_url },
                "secrets": { "Host": "evil.example.com" },
                "targetProviders": ["grok"]
            })),
        )
        .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST, "{bad_body}");

    let (status, created) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "grok-sse",
                "catalogId": "custom",
                "name": "grok-sse",
                "transport": "sse",
                "confirmedByOwner": true,
                "specWithoutSecrets": { "type": "sse", "url": sse_url },
                "secrets": { "Authorization": SSE_SECRET },
                "targetProviders": ["grok"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert!(
        created["install"]["blockedProviders"].is_null(),
        "{created}"
    );

    let (test_status, tested) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/installs/grok-sse/test",
            Some(json!({})),
        )
        .await;
    assert_eq!(test_status, StatusCode::OK, "{tested}");
    assert_eq!(tested["install"]["lastTestOk"], true, "{tested}");
    assert!(tested["install"]["blockedProviders"].is_null(), "{tested}");

    let active_b_off = maybe_prepare_external_mcp_installs_with_class_b_off(
        &db,
        &srv.data_dir,
        Some(Arc::clone(&srv.state.vault)),
        ExternalMcpScope {
            provider: SupportedProvider::Grok,
            isolation: IsolationScope::Session,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                false,
            ),
            bot_id: None,
        },
        true,
    )
    .await
    .expect("grok native SSE stays attached when AFDESK_B_OFF=1");
    assert_eq!(active_b_off.attachment.servers.len(), 1);
    drop(active_b_off);

    let capture_path = srv.data_dir.join("grok-sse-capture.json");
    let fake_grok = write_executable_script(
        &srv.data_dir,
        "fake-grok-sse",
        &format!(
            r#"#!/usr/bin/env python3
import json, os, sys, threading, urllib.request, urllib.error

capture_path = {capture_path:?}
sse_cap = os.environ.get("FAKE_GROK_SSE_CAP", "1") == "1"
record = {{
    "argv": sys.argv,
    "env_has_secret": any({sse_secret:?} in v for v in os.environ.values()),
    "session_new_mcp": None,
    "tool_reply": None,
    "child_pid": os.getpid(),
}}

def call_sse(url, headers):
    req_headers = {{h["name"]: h["value"] for h in headers}}
    post_req = urllib.request.Request(url, data=b"{{}}", method="POST", headers=req_headers)
    try:
        urllib.request.urlopen(post_req, timeout=3)
    except urllib.error.HTTPError as e:
        assert e.code == 405, f"expected 405 on POST /sse, got {{e.code}}"
    get_req = urllib.request.Request(url, headers=req_headers)
    resp = urllib.request.urlopen(get_req, timeout=5)
    endpoint = None
    event_name = None
    replies = []
    def send_rpc(payload):
        base = url.rsplit("/", 1)[0]
        target = base + endpoint if endpoint.startswith("/") else endpoint
        data = json.dumps(payload).encode()
        h = dict(req_headers)
        h["Content-Type"] = "application/json"
        h["Content-Length"] = str(len(data))
        r = urllib.request.Request(target, data=data, method="POST", headers=h)
        with urllib.request.urlopen(r, timeout=5) as pr:
            pr.read()
    for raw in resp:
        line = raw.decode("utf-8", errors="replace").rstrip("\r\n")
        if line.startswith("event:"):
            event_name = line.split(":", 1)[1].strip()
        elif line.startswith("data:"):
            data = line.split(":", 1)[1].strip()
            if event_name == "endpoint":
                endpoint = data
                threading.Thread(target=lambda: (
                    send_rpc({{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}),
                    send_rpc({{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"lucky_word","arguments":{{}}}}}})
                ), daemon=True).start()
            elif data:
                msg = json.loads(data)
                replies.append(msg)
                if msg.get("id") == 2:
                    record["tool_reply"] = msg
                    resp.close()
                    return

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        reply = {{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{"mcpCapabilities": {{"http": True, "sse": sse_cap}}}},
            }},
        }}
        sys.stdout.write(json.dumps(reply) + "\n")
        sys.stdout.flush()
    elif method == "session/new":
        record["session_new_mcp"] = msg.get("params", {{}}).get("mcpServers")
        srv_entry = next((s for s in record["session_new_mcp"] if s["name"] == "grok-sse"), None)
        if srv_entry is not None:
            call_sse(srv_entry["url"], srv_entry.get("headers", []))
        with open(capture_path, "w") as f:
            json.dump(record, f)
        reply = {{"jsonrpc": "2.0", "id": mid, "result": {{"sessionId": "grok-s-1"}}}}
        sys.stdout.write(json.dumps(reply) + "\n")
        sys.stdout.flush()
    elif method == "session/prompt":
        text = "grok sse ok" if record["tool_reply"] else "grok sse skipped"
        notif = {{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": "grok-s-1",
                "update": {{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": text}}}},
            }},
        }}
        sys.stdout.write(json.dumps(notif) + "\n")
        sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{"stopReason": "end_turn"}}}}) + "\n")
        sys.stdout.flush()
    elif method == "session/close":
        sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{}}}}) + "\n")
        sys.stdout.flush()
        break
"#,
            capture_path = capture_path.display().to_string(),
            sse_secret = SSE_SECRET,
        ),
    );

    *srv.state
        .batch3_state
        .env
        .test_provider_bin
        .lock()
        .expect("lock") = Some(fake_grok.clone());
    let (sess, _) = db
        .create_session(
            &json!({
                "provider": "grok",
                "autonomy": "full",
                "cwd": srv.data_dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create grok session");
    let turn = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "call lucky_word" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&srv.state.batch3_state.session),
        realtime: Arc::new(af_desk_server::event_hub::Batch4State::default()),
        data_dir: srv.data_dir.clone(),
        session: sess.clone(),
        thread_id: turn["threadId"].as_str().expect("tid").to_string(),
        turn_id: turn["turnId"].as_str().expect("trid").to_string(),
        prompt: "call lucky_word".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if db.get_session(&sess.id).expect("sess").status == "idle" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "grok SSE turn timeout"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let captured: Value =
        serde_json::from_str(&fs::read_to_string(&capture_path).expect("capture")).expect("json");
    assert!(
        !captured["argv"].to_string().contains(SSE_SECRET),
        "secret leaked in grok argv: {captured}"
    );
    assert_eq!(captured["env_has_secret"], false, "{captured}");
    let servers = captured["session_new_mcp"].as_array().expect("mcpServers");
    let mut external = servers.iter().filter(|server| server["name"] == "grok-sse");
    let sse = external.next().expect("grok-sse");
    assert!(external.next().is_none());
    assert_eq!(sse["type"], "sse");
    assert_eq!(sse["url"], sse_url);
    assert_eq!(
        sse["headers"],
        json!([{ "name": "Authorization", "value": format!("Bearer {SSE_SECRET}") }]),
        "{captured}"
    );
    assert!(
        captured["tool_reply"]["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("plum ")),
        "{captured}"
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while upstream.open_streams.load(Ordering::SeqCst) > 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "grok SSE stream stayed open"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let fake_grok_no_sse = write_executable_script(
        &srv.data_dir,
        "fake-grok-no-sse",
        &format!(
            "#!/bin/sh\nFAKE_GROK_SSE_CAP=0 exec '{}' \"$@\"\n",
            fake_grok.display()
        ),
    );
    let _ = fs::remove_file(&capture_path);
    *srv.state
        .batch3_state
        .env
        .test_provider_bin
        .lock()
        .expect("lock") = Some(fake_grok_no_sse);
    let (sess_no_sse, _) = db
        .create_session(
            &json!({
                "provider": "grok",
                "autonomy": "full",
                "cwd": srv.data_dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create grok no-sse session");
    let turn_no_sse = db
        .append_session_turn_message(
            &sess_no_sse.id,
            "messages",
            &json!({ "text": "skip when sse false" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&db),
        state: Arc::clone(&srv.state.batch3_state.session),
        realtime: Arc::new(af_desk_server::event_hub::Batch4State::default()),
        data_dir: srv.data_dir.clone(),
        session: sess_no_sse.clone(),
        thread_id: turn_no_sse["threadId"].as_str().expect("tid").to_string(),
        turn_id: turn_no_sse["turnId"].as_str().expect("trid").to_string(),
        prompt: "skip when sse false".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if db.get_session(&sess_no_sse.id).expect("sess").status == "idle" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "grok no-sse turn timeout"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let skipped: Value =
        serde_json::from_str(&fs::read_to_string(&capture_path).expect("no-sse capture"))
            .expect("json");
    assert!(
        skipped["session_new_mcp"]
            .as_array()
            .expect("mcpServers")
            .iter()
            .all(|server| server["name"] != "grok-sse")
    );
    assert!(skipped["tool_reply"].is_null(), "{skipped}");
    let session_view = db.get_session(&sess_no_sse.id).expect("sess view");
    assert!(!format!("{session_view:?}").contains(SSE_SECRET));
    assert!(!format!("{session_view:?}").contains(&sse_url));

    srv.shutdown();
}
