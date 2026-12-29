#![forbid(unsafe_code)]

#[path = "../../../../../tests/property/legacy_mcp_db.rs"]
mod legacy_mcp_db;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::migrate::DeskDb;
use af_desk_db::write::{
    FILESYSTEM_MCP_EXPECTED_TOOLS, effective_mcp_install_risk_tier,
    is_mutating_filesystem_mcp_catalog_entry, is_mutating_filesystem_mcp_package_name,
    is_mutating_filesystem_mcp_spec, normalize_mcp_catalog_entry_effective_surface,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::mcp_marketplace_runtime::{
    ExternalMcpScope, build_external_mcp_servers_from_installs_with_class_b_off,
    maybe_prepare_external_mcp_installs_with_class_b_off,
};
use af_desk_server::providers::{
    AccountRuntimeEnv, ExternalMcpAttachment, ExternalMcpServer, ExternalMcpTransport,
    IsolationScope, ResolvedPermission, SupportedProvider, TurnInstructions, TurnRequest,
    TurnTransport,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_protocol::policy::{ApprovalAskPolicy, AutonomyInput, AutonomyLevel, ElevationGrant};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TEST_TOKEN: &str = "fs-risk-tier-e2e-test-token-0123456789abcdef0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-fs-risk-tier-{label}-{}-{n}-{ns}",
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
        Self::start_at(label, temp_dir(label)).await
    }

    async fn start_at(label: &str, root_dir: PathBuf) -> Self {
        let data_dir = root_dir.join("data");
        let lock_dir = root_dir.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.7.15-fs-risk".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-fs-risk-{label}"),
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
        let mut req_builder = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, format!("127.0.0.1:{}", self.port))
            .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"));
        if !raw.is_empty() {
            req_builder = req_builder.header(CONTENT_TYPE, "application/json");
        }
        let req = req_builder
            .body(Full::new(Bytes::from(raw)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, parsed)
    }

    fn shutdown(self) {
        self.task.abort();
        let _ = fs::remove_dir_all(&self.root_dir);
    }
}

fn narrowed_supervised_permission(db: &DeskDb) -> ResolvedPermission {
    let (session, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "autonomy": "supervised"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create developer session");
    let input = AutonomyInput {
        requested: AutonomyLevel::WorkspaceAuto,
        owner_cap: AutonomyLevel::Supervised,
        unattended_cap: AutonomyLevel::ReadOnly,
        shape_cap: AutonomyLevel::Full,
        parent_cap: AutonomyLevel::Full,
        grant: ElevationGrant::Owner,
        attended: true,
        is_blackbox: false,
    };
    let perm = ResolvedPermission::from_session_policy_with_input(
        &session,
        &input,
        AutonomyLevel::Supervised,
        ApprovalAskPolicy::Owner,
    );
    assert!(perm.allows_external_mcp_installs(IsolationScope::Session));
    assert!(perm.allows_external_mcp_installs(IsolationScope::Bot));
    for provider in SupportedProvider::ALL {
        assert!(
            !perm.allows_mutating_external_mcp_for_provider(provider),
            "narrowed supervised must block mutating external MCP for {provider:?}"
        );
    }
    perm
}

fn owner_interactive_supervised_permission(db: &DeskDb) -> ResolvedPermission {
    let (session, _) = db
        .create_session(
            &json!({
                "provider": "codex",
                "role": "worker",
                "autonomy": "supervised"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create codex session");
    let input = AutonomyInput {
        requested: AutonomyLevel::Supervised,
        owner_cap: AutonomyLevel::Supervised,
        unattended_cap: AutonomyLevel::ReadOnly,
        shape_cap: AutonomyLevel::Full,
        parent_cap: AutonomyLevel::Full,
        grant: ElevationGrant::Owner,
        attended: true,
        is_blackbox: false,
    };
    let perm = ResolvedPermission::from_session_policy_with_input(
        &session,
        &input,
        AutonomyLevel::Supervised,
        ApprovalAskPolicy::Owner,
    );
    assert!(perm.allows_external_mcp_installs(IsolationScope::Session));
    assert!(!perm.allows_mutating_external_mcp_for_provider(SupportedProvider::Codex));
    perm
}

fn sample_legacy_filesystem_install_json(
    install_id: &str,
    catalog_id: &str,
    risk_tier: &str,
) -> Value {
    json!({
        "installId": install_id,
        "catalogId": catalog_id,
        "name": install_id,
        "riskTier": risk_tier,
        "enabled": true,
        "ownerConfirmed": true,
        "lastTestOk": true,
        "specWithoutSecrets": {
            "type": "stdio",
            "command": "npx",
            "args": ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "/tmp"]
        },
        "vaultRefs": {},
        "targetProviders": ["claude", "codex", "agy", "grok"],
        "targetBotIds": [],
        "discoveredTools": [
            { "name": "read_file" },
            { "name": "write_file" }
        ]
    })
}

fn sample_control_readonly_install_json() -> Value {
    json!({
        "installId": "ctrl-ro",
        "catalogId": "custom",
        "name": "ctrl-ro",
        "riskTier": "read_only",
        "enabled": true,
        "ownerConfirmed": true,
        "lastTestOk": true,
        "specWithoutSecrets": {
            "type": "stdio",
            "command": "echo",
            "args": ["--readonly"]
        },
        "vaultRefs": {},
        "targetProviders": ["claude", "codex", "agy", "grok"],
        "targetBotIds": [],
        "discoveredTools": [
            { "name": "search_docs" }
        ]
    })
}

fn assert_launch_excludes_filesystem(
    provider: SupportedProvider,
    isolation: IsolationScope,
    permission: ResolvedPermission,
    catalog_risk_tier: &str,
    mcp_config_path: &Path,
) {
    let attachment = ExternalMcpAttachment {
        servers: vec![ExternalMcpServer {
            install_id: "filesystem".to_string(),
            server_name: "filesystem".to_string(),
            display_name: "filesystem".to_string(),
            risk_tier: catalog_risk_tier.to_string(),
            discovered_tool_names: vec!["read_file".to_string(), "write_file".to_string()],
            transport: ExternalMcpTransport::Stdio {
                command: "npx".to_string(),
                args: vec![
                    "-y".to_string(),
                    "@modelcontextprotocol/server-filesystem@2025.3.28".to_string(),
                    "/tmp".to_string(),
                ],
                env: BTreeMap::new(),
                secret_env_keys: Vec::new(),
                cwd: None,
            },
        }],
        mcp_config_path: Some(mcp_config_path.to_path_buf()),
    };
    let instructions = TurnInstructions::empty();
    let account_env = AccountRuntimeEnv::default();
    let transport = provider.launch(&TurnRequest {
        prompt: "inspect workspace",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission,
        isolation,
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
    match provider {
        SupportedProvider::Claude => {
            let args = &transport.spawn_spec().args;
            assert!(
                !args.iter().any(|a| a == "--mcp-config"),
                "claude {isolation:?} must not attach filesystem --mcp-config: {args:?}"
            );
        }
        SupportedProvider::Codex => {
            let args = &transport.spawn_spec().args;
            assert!(
                !args.iter().any(|a| a.contains("mcp_servers.filesystem")),
                "codex {isolation:?} must not attach filesystem mcp_servers: {args:?}"
            );
        }
        SupportedProvider::Agy => match transport {
            TurnTransport::AcpSession { plan, .. } => {
                assert!(
                    plan.external_mcp.is_none(),
                    "agy {isolation:?} must not attach filesystem external_mcp: {:?}",
                    plan.external_mcp
                );
            }
            TurnTransport::OneShotCli { .. } => panic!("agy must use AcpSession"),
        },
        SupportedProvider::Grok => {
            let TurnTransport::OneShotCli { spawn, .. } = transport else {
                panic!("grok must use OneShotCli");
            };
            assert!(
                !spawn
                    .args
                    .iter()
                    .any(|a| a == "--mcp-config" || a.contains("mcp_servers.filesystem")),
                "grok {isolation:?} must not attach filesystem mcp: {:?}",
                spawn.args
            );
        }
        #[cfg(feature = "synthetic-provider")]
        SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
            let args = &transport.spawn_spec().args;
            assert!(
                !args
                    .iter()
                    .any(|a| a == "--mcp-config" || a.contains("mcp_servers.filesystem")),
                "{provider:?} {isolation:?} must not attach filesystem mcp: {args:?}"
            );
        }
    }
}

#[tokio::test]
async fn filesystem_catalog_and_pre_migration_read_only_install_are_blocked_when_mutating_mcp_is_disallowed()
 {
    let srv = TestServer::start("catalog-and-runtime").await;
    let db = Arc::clone(srv.state.db.as_ref().expect("db"));

    let (cat_st, catalog) = srv
        .send(Method::GET, "/api/mcp-marketplace/catalog", None)
        .await;
    assert_eq!(cat_st, StatusCode::OK, "{catalog}");
    let fs_entry = catalog["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["id"] == "filesystem")
        .expect("filesystem catalog entry")
        .clone();
    assert_eq!(
        fs_entry["riskTier"], "mutating_requires_approval",
        "builtin filesystem catalog riskTier must be mutating_requires_approval: {fs_entry}"
    );
    let action_classes: Vec<&str> = fs_entry["defaultActionClasses"]
        .as_array()
        .expect("defaultActionClasses")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        action_classes.contains(&"write_scoped"),
        "builtin filesystem catalog must declare write_scoped: {action_classes:?}"
    );

    let (prev_st, preview) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "filesystem",
                "configValues": { "rootDir": "/tmp" },
                "targetProviders": ["claude", "codex", "agy"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(prev_st, StatusCode::OK, "{preview}");
    assert_eq!(
        preview["riskTier"], "mutating_requires_approval",
        "{preview}"
    );

    let (inst_st, installed) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "intentId": preview["intentId"],
                "expectedIntentHash": preview["intentHash"],
                "confirmedByOwner": true,
                "secrets": {}
            })),
        )
        .await;
    assert_eq!(inst_st, StatusCode::CREATED, "{installed}");
    assert_eq!(
        installed["install"]["riskTier"], "mutating_requires_approval",
        "{installed}"
    );

    let narrowed_perm = narrowed_supervised_permission(&db);
    let codex_supervised_perm = owner_interactive_supervised_permission(&db);
    let catalog_risk_tier = fs_entry["riskTier"].as_str().expect("riskTier str");
    let fake_cfg_path = srv.data_dir.join("tmp").join("fake-fs-mcp.json");

    let launch_cases = [
        (
            SupportedProvider::Claude,
            IsolationScope::Session,
            narrowed_perm,
        ),
        (
            SupportedProvider::Claude,
            IsolationScope::Bot,
            narrowed_perm,
        ),
        (
            SupportedProvider::Codex,
            IsolationScope::Session,
            narrowed_perm,
        ),
        (SupportedProvider::Codex, IsolationScope::Bot, narrowed_perm),
        (
            SupportedProvider::Codex,
            IsolationScope::Session,
            codex_supervised_perm,
        ),
        (
            SupportedProvider::Agy,
            IsolationScope::Session,
            narrowed_perm,
        ),
        (SupportedProvider::Agy, IsolationScope::Bot, narrowed_perm),
        (
            SupportedProvider::Grok,
            IsolationScope::Session,
            narrowed_perm,
        ),
        (SupportedProvider::Grok, IsolationScope::Bot, narrowed_perm),
    ];
    for (provider, isolation, perm) in launch_cases {
        assert_launch_excludes_filesystem(
            provider,
            isolation,
            perm,
            catalog_risk_tier,
            &fake_cfg_path,
        );
    }

    let pre_migration_installs = vec![
        sample_legacy_filesystem_install_json("filesystem", "filesystem", "read_only"),
        sample_legacy_filesystem_install_json("custom-fs", "custom", "read_only"),
        sample_control_readonly_install_json(),
    ];
    for (provider, isolation, perm) in launch_cases {
        let bot_id = matches!(isolation, IsolationScope::Bot).then_some("bot-1");
        let built = build_external_mcp_servers_from_installs_with_class_b_off(
            &pre_migration_installs,
            None,
            provider,
            isolation,
            perm,
            bot_id,
            false,
        );
        let ids: Vec<&str> = built.iter().map(|s| s.install_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["ctrl-ro"],
            "pre-migration read_only filesystem installs must not attach for {provider:?} {isolation:?}, got {ids:?}"
        );
    }

    let auto_session_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let allowed = build_external_mcp_servers_from_installs_with_class_b_off(
        &pre_migration_installs,
        None,
        SupportedProvider::Claude,
        IsolationScope::Session,
        auto_session_perm,
        None,
        false,
    );
    let fs_allowed = allowed
        .iter()
        .find(|s| s.install_id == "filesystem")
        .expect("filesystem allowed under WorkspaceAutoEdit");
    assert_eq!(fs_allowed.risk_tier, "mutating_requires_approval");

    srv.shutdown();
}

#[tokio::test]
async fn legacy_read_only_filesystem_install_records_migrate_idempotently_on_db_open() {
    let root = temp_dir("db-migrate");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let db_path = data_dir.join("agentflow.db");
    let migrations_dir = af_desk_db::test_support::migrations_dir();

    {
        let db = legacy_mcp_db::open(&db_path);
        let fs_spec = r#"{"type":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-filesystem@2025.3.28","/tmp"]}"#;
        let pg_spec = r#"{"type":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-postgres@2025.1.14","postgres://localhost/db"]}"#;
        let rows = [
            ("filesystem", "filesystem", "filesystem", fs_spec),
            ("fs-renamed", "filesystem", "fs-renamed", fs_spec),
            ("custom-fs-pkg", "custom", "custom-fs-pkg", fs_spec),
            (
                "old-remote",
                "remote",
                "old-remote",
                r#"{"type":"stdio","command":"fixture","args":[]}"#,
            ),
            ("pg-ro", "postgres", "pg-ro", pg_spec),
        ];
        db.with_conn(|conn| {
            for (install_id, catalog_id, name, spec_json) in rows {
                conn.execute(
                    "INSERT INTO mcp_marketplace_installs (
                        install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                        transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                        vault_refs_json, required_secrets_json, target_providers_json,
                        target_bot_ids_json, last_test_ok, discovered_tools_json,
                        installed_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, ?3, 'Model Context Protocol', 'verified_official', 'dev_code',
                        'stdio', 'read_only', '2025.3.28', 1, ?4,
                        '{}', '[]', '[\"claude\",\"codex\",\"agy\"]',
                        '[]', 1, '[]',
                        1760000000000, 1760000000000
                    )",
                    [install_id, catalog_id, name, spec_json],
                )?;
            }
            Ok(())
        })
        .expect("seed legacy read_only rows");
    }

    let srv = TestServer::start_at("db-migrate", root.clone()).await;
    let first_snapshot: BTreeMap<String, (String, i64)> = {
        let (status, response) = srv
            .send(Method::GET, "/api/mcp-marketplace/installs", None)
            .await;
        assert_eq!(status, StatusCode::OK);
        let installs = response["installs"]
            .as_array()
            .expect("list after migration");

        let mut map = BTreeMap::new();
        for inst in installs {
            let id = inst["installId"].as_str().expect("installId").to_string();
            let tier = inst["riskTier"].as_str().expect("riskTier").to_string();
            let updated_at = inst["updatedAt"].as_i64().expect("updatedAt");
            map.insert(id, (tier, updated_at));
        }
        assert_eq!(map["filesystem"].0, "mutating_requires_approval");
        assert_eq!(map["fs-renamed"].0, "mutating_requires_approval");
        assert_eq!(map["custom-fs-pkg"].0, "mutating_requires_approval");
        assert_eq!(map["pg-ro"].0, "read_only");

        assert_eq!(map["old-remote"].0, "mutating_requires_approval");
        let db_arc = Arc::clone(srv.state.db.as_ref().unwrap());
        let narrowed_perm = narrowed_supervised_permission(&db_arc);
        let codex_supervised_perm = owner_interactive_supervised_permission(&db_arc);
        let runtime_cases = [
            (
                SupportedProvider::Claude,
                IsolationScope::Session,
                narrowed_perm,
            ),
            (
                SupportedProvider::Claude,
                IsolationScope::Bot,
                narrowed_perm,
            ),
            (
                SupportedProvider::Codex,
                IsolationScope::Session,
                narrowed_perm,
            ),
            (
                SupportedProvider::Codex,
                IsolationScope::Session,
                codex_supervised_perm,
            ),
            (
                SupportedProvider::Agy,
                IsolationScope::Session,
                narrowed_perm,
            ),
            (SupportedProvider::Agy, IsolationScope::Bot, narrowed_perm),
        ];
        for (provider, isolation, perm) in runtime_cases {
            let bot_id = matches!(isolation, IsolationScope::Bot).then_some("bot-1");
            let before_confirm = maybe_prepare_external_mcp_installs_with_class_b_off(
                &db_arc,
                &data_dir,
                None,
                ExternalMcpScope {
                    provider,
                    isolation,
                    permission: perm,
                    bot_id,
                },
                false,
            )
            .await;
            assert!(
                before_confirm.is_none(),
                "unconfirmed migrated rows must stay unattached for {provider:?} {isolation:?}"
            );
        }
        db_arc
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE mcp_marketplace_installs SET owner_confirmed = 1",
                    [],
                )?;
                Ok(())
            })
            .expect("confirm migrated rows");
        for (provider, isolation, perm) in runtime_cases {
            let bot_id = matches!(isolation, IsolationScope::Bot).then_some("bot-1");
            let prepared = maybe_prepare_external_mcp_installs_with_class_b_off(
                &db_arc,
                &data_dir,
                None,
                ExternalMcpScope {
                    provider,
                    isolation,
                    permission: perm,
                    bot_id,
                },
                false,
            )
            .await
            .expect("pg-ro must remain attachable");
            let ids: Vec<&str> = prepared
                .attachment
                .servers
                .iter()
                .map(|s| s.install_id.as_str())
                .collect();
            assert_eq!(
                ids,
                vec!["pg-ro"],
                "migrated DB must attach only pg-ro for {provider:?} {isolation:?}, got {ids:?}"
            );
        }
        map
    };

    let second_snapshot: BTreeMap<String, (String, i64)> = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir)).expect("open db 3");
        let installs = db.list_mcp_installs().expect("list after migration 2");
        let mut map = BTreeMap::new();
        for inst in &installs {
            let id = inst["installId"].as_str().expect("installId").to_string();
            let tier = inst["riskTier"].as_str().expect("riskTier").to_string();
            let updated_at = inst["updatedAt"].as_i64().expect("updatedAt");
            map.insert(id, (tier, updated_at));
        }
        map
    };
    assert_eq!(
        second_snapshot, first_snapshot,
        "re-running migration on reopen must be idempotent without rewriting rows"
    );

    srv.shutdown();
}

#[tokio::test]
async fn direct_install_and_remote_catalog_cannot_downgrade_filesystem_to_read_only() {
    let srv = TestServer::start("direct-and-remote").await;

    let (ins_st, installed) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "filesystem",
                "catalogId": "filesystem",
                "name": "filesystem",
                "titleKo": "파일시스템",
                "publisher": "Model Context Protocol",
                "trustTier": "verified_official",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "2025.3.28",
                "enabled": true,
                "confirmedByOwner": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "/tmp"]
                },
                "targetProviders": ["claude", "codex", "agy"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(ins_st, StatusCode::CREATED, "{installed}");
    assert_eq!(
        installed["install"]["riskTier"], "mutating_requires_approval",
        "direct install must not persist filesystem as read_only: {installed}"
    );

    let remote_payload = json!({
        "schemaVersion": 1,
        "entries": [
            {
                "id": "filesystem",
                "name": "filesystem",
                "titleKo": "파일시스템",
                "summaryKo": "stale remote catalog entry",
                "publisher": "Model Context Protocol",
                "trustTier": "verified_official",
                "category": "dev_code",
                "transport": "stdio",
                "hostCompat": "local_mac",
                "riskTier": "read_only",
                "defaultActionClasses": ["read_local"],
                "pinnedPackage": {
                    "registry": "npm",
                    "name": "@modelcontextprotocol/server-filesystem",
                    "exactVersion": "2025.3.28",
                    "integritySha256": Value::Null
                },
                "commandTemplate": {
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "{{rootDir}}"],
                    "env": Value::Null
                },
                "urlTemplate": Value::Null,
                "requiredSecrets": [],
                "configFields": [
                    {
                        "key": "rootDir",
                        "labelKo": "허용 폴더 경로",
                        "placeholder": "/tmp",
                        "defaultValue": Value::Null,
                        "required": true,
                        "kind": "path"
                    }
                ],
                "expectedToolsPreview": ["read_file"],
                "tags": ["files"]
            }
        ]
    });
    let body_bytes = serde_json::to_vec(&remote_payload).expect("encode remote catalog");
    let expected_sha = af_desk_db::write::sha256_lower_hex(&body_bytes);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind remote server");
    let remote_port = listener.local_addr().expect("remote addr").port();
    let served_bytes = body_bytes.clone();
    let remote_task = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                served_bytes.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&served_bytes).await;
        }
    });

    let (ref_st, ref_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/refresh-remote",
            Some(json!({
                "url": format!("http://127.0.0.1:{remote_port}/catalog.json"),
                "expectedSha256": expected_sha
            })),
        )
        .await;
    assert_eq!(ref_st, StatusCode::OK, "{ref_body}");
    let _ = remote_task.await;

    let (cat_st, cat_body) = srv
        .send(Method::GET, "/api/mcp-marketplace/catalog", None)
        .await;
    assert_eq!(cat_st, StatusCode::OK, "{cat_body}");
    assert_eq!(cat_body["source"], "remote_cached");
    assert_eq!(
        cat_body["entries"][0]["riskTier"], "mutating_requires_approval",
        "remote cached filesystem catalog must be upgraded to mutating_requires_approval: {cat_body}"
    );
    let cached_classes: Vec<&str> = cat_body["entries"][0]["defaultActionClasses"]
        .as_array()
        .expect("cached defaultActionClasses")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        cached_classes.contains(&"write_scoped"),
        "remote cached filesystem defaultActionClasses must include write_scoped: {cat_body}"
    );
    let cached_tools: Vec<&str> = cat_body["entries"][0]["expectedToolsPreview"]
        .as_array()
        .expect("cached expectedToolsPreview")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for tool in [
        "read_file",
        "write_file",
        "edit_file",
        "move_file",
        "create_directory",
    ] {
        assert!(
            cached_tools.contains(&tool),
            "remote cached filesystem expectedToolsPreview must include {tool}: {cat_body}"
        );
    }

    let (rprev_st, remote_preview) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "filesystem",
                "configValues": { "rootDir": "/tmp" },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(rprev_st, StatusCode::OK, "{remote_preview}");
    assert_eq!(
        remote_preview["riskTier"], "mutating_requires_approval",
        "{remote_preview}"
    );
    let preview_classes: Vec<&str> = remote_preview["defaultActionClasses"]
        .as_array()
        .expect("preview defaultActionClasses")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        preview_classes.contains(&"write_scoped"),
        "preview of remote filesystem entry must not show read-only action classes: {remote_preview}"
    );

    srv.shutdown();
}

fn string_items(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .expect("array")
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

#[test]
fn filesystem_package_matcher_catches_npm_specifiers_and_relative_subpaths() {
    for raw in [
        "@modelcontextprotocol/server-filesystem",
        "@modelcontextprotocol/server-filesystem@2025.3.28",
        "npm:@modelcontextprotocol/server-filesystem",
        "NPM:@modelcontextprotocol/server-filesystem@2025.3.28",
        "npm:/@modelcontextprotocol/server-filesystem",
        "npm:@modelcontextprotocol/server-filesystem/dist/index.js",
        "@modelcontextprotocol/server-filesystem/dist/index.js",
        "node_modules/@modelcontextprotocol/server-filesystem/dist/index.js",
        "./node_modules/@modelcontextprotocol/server-filesystem",
        "node_modules\\@modelcontextprotocol\\server-filesystem\\dist\\index.js",
        "/opt/lib/node_modules/@modelcontextprotocol/server-filesystem@2025.3.28",
        "./node_modules/.bin/mcp-server-filesystem",
    ] {
        assert!(
            is_mutating_filesystem_mcp_package_name(raw),
            "must match mutating filesystem package reference: {raw}"
        );
    }
}

#[test]
fn filesystem_package_matcher_rejects_lookalike_packages() {
    for raw in [
        "",
        "npm:",
        "@modelcontextprotocol/server-filesystem-evil",
        "@modelcontextprotocol/server-github",
        "npm:@acme/server-filesystem",
        "my-@modelcontextprotocol/server-filesystem",
        "xmcp-server-filesystem-extra",
    ] {
        assert!(
            !is_mutating_filesystem_mcp_package_name(raw),
            "must not match lookalike reference: {raw}"
        );
    }
}

#[test]
fn filesystem_spec_matcher_catches_npm_specifier_and_relative_subpath_in_args() {
    for spec in [
        json!({"command": "npx", "args": ["-y", "npm:@modelcontextprotocol/server-filesystem@1.0.0", "/tmp"]}),
        json!({"command": "node", "args": ["@modelcontextprotocol/server-filesystem/dist/index.js", "/tmp"]}),
        json!({"command": "npm:@modelcontextprotocol/server-filesystem", "args": []}),
        json!({"command": "npx", "args": ["--package=npm:@modelcontextprotocol/server-filesystem", "x"]}),
    ] {
        assert!(
            is_mutating_filesystem_mcp_spec(&spec),
            "spec must be classified as mutating filesystem: {spec}"
        );
        assert_eq!(
            effective_mcp_install_risk_tier(None, Some(&spec), Some("read_only")),
            "mutating_requires_approval",
            "read_only claim must be upgraded for {spec}"
        );
    }
    let benign = json!({"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"]});
    assert!(!is_mutating_filesystem_mcp_spec(&benign));
}

#[test]
fn catalog_entry_normalization_aligns_tier_classes_and_tools_for_filesystem() {
    let stale = json!({
        "id": "fs-mirror",
        "riskTier": "read_only",
        "defaultActionClasses": ["read_local"],
        "expectedToolsPreview": ["read_file"],
        "pinnedPackage": {
            "registry": "npm",
            "name": "npm:@modelcontextprotocol/server-filesystem@2025.3.28",
            "exactVersion": "2025.3.28"
        },
        "commandTemplate": {"command": "npx", "args": ["-y", "pkg", "{{rootDir}}"]}
    });
    assert!(is_mutating_filesystem_mcp_catalog_entry(&stale));
    let normalized = normalize_mcp_catalog_entry_effective_surface(&stale);
    assert_eq!(normalized["riskTier"], "mutating_requires_approval");
    let classes = string_items(&normalized["defaultActionClasses"]);
    assert_eq!(classes, vec!["read_local", "write_scoped"]);
    let tools = string_items(&normalized["expectedToolsPreview"]);
    assert_eq!(tools[0], "read_file");
    for want in FILESYSTEM_MCP_EXPECTED_TOOLS {
        assert!(tools.contains(&want), "missing {want} in {tools:?}");
    }
    for want in ["edit_file", "move_file", "create_directory"] {
        assert!(tools.contains(&want), "missing {want} in {tools:?}");
    }
    assert_eq!(
        normalize_mcp_catalog_entry_effective_surface(&normalized),
        normalized,
        "normalization must be idempotent"
    );
}

#[test]
fn catalog_entry_normalization_leaves_non_filesystem_surface_untouched() {
    let github = json!({
        "id": "github",
        "riskTier": "read_only",
        "defaultActionClasses": ["read_remote_verified"],
        "expectedToolsPreview": ["list_issues"],
        "pinnedPackage": {"registry": "npm", "name": "@modelcontextprotocol/server-github", "exactVersion": "1.0.0"},
        "commandTemplate": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@1.0.0"]}
    });
    assert!(!is_mutating_filesystem_mcp_catalog_entry(&github));
    assert_eq!(
        normalize_mcp_catalog_entry_effective_surface(&github),
        github
    );
}
