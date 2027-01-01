#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use af_desk_server::vault::{
    InMemoryKeyStore, KeyStoreError, MapEnvLookup, PersistenceMode, ServerVault, VAULT_FILE_NAME,
};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "mcp-p1-runtime-test-token-0123456789abcdef0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-mcp-p1-e2e-{label}-{}-{n}-{ns}",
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
        Self::start_in(label, temp_dir(label)).await
    }

    async fn start_in(label: &str, root_dir: PathBuf) -> Self {
        Self::start_prepared(label, root_dir, |_| {}).await
    }

    async fn start_prepared(
        label: &str,
        root_dir: PathBuf,
        prepare: impl FnOnce(&mut ServerState),
    ) -> Self {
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
            version: "0.7.15-mcp-p1".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-mcp-p1-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let mut state = ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config");
        prepare(&mut state);
        let state = Arc::new(state);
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

fn write_fake_stdio_mcp_script(dir: &Path, name: &str, body: &str) -> PathBuf {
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
async fn an_unread_vault_file_refuses_remembered_connectors_and_mcp_secrets_until_moved() {
    let root = temp_dir("unread-vault");
    let vault_file = root.join("data").join(VAULT_FILE_NAME);
    fs::create_dir_all(root.join("data")).expect("mkdir data");
    fs::write(&vault_file, "{ damaged vault").expect("write damaged vault");
    let srv = TestServer::start_in("unread-vault", root.clone()).await;
    let connector = json!({
        "id": "slack-unread",
        "kind": "slack",
        "label": "Slack",
        "persistenceMode": "remember",
        "secrets": { "botToken": "synthetic-connector-secret-7" }
    });
    let install = json!({
        "installId": "unread-vault-probe",
        "catalogId": "custom",
        "name": "unread-vault-probe",
        "titleKo": "로컬 MCP 테스트",
        "publisher": "test",
        "trustTier": "community_pinned",
        "category": "dev_code",
        "transport": "stdio",
        "riskTier": "read_only",
        "pinnedVersion": "1.2.3",
        "confirmedByOwner": true,
        "specWithoutSecrets": { "type": "stdio", "command": "/usr/bin/true", "args": [] },
        "secrets": { "MCP_TEST_SECRET": "synthetic-mcp-secret-7" },
        "rememberSecrets": true,
        "targetProviders": ["claude"],
        "targetBotIds": []
    });
    let requests = [
        ("/api/connectors", connector),
        ("/api/mcp-marketplace/install", install),
    ];
    for (path, body) in &requests {
        let (status, refused) = srv.send(Method::POST, path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
        assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(VAULT_FILE_NAME), "{refused}");
        assert!(!refused.to_string().contains("synthetic-"), "{refused}");
    }
    assert_eq!(
        fs::read_to_string(&vault_file).expect("read vault"),
        "{ damaged vault"
    );
    let (_, listed) = srv.send(Method::GET, "/api/connectors", None).await;
    assert!(!listed.to_string().contains("slack-unread"), "{listed}");
    let (_, installs) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert!(
        !installs.to_string().contains("unread-vault-probe"),
        "{installs}"
    );
    let (status, preview) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "slack",
                "installId": "unread-vault-intent",
                "configValues": { "teamId": "T12345" },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let confirmed = json!({
        "intentId": preview["intentId"],
        "expectedIntentHash": preview["intentHash"],
        "confirmedByOwner": true,
        "secrets": { "SLACK_BOT_TOKEN": "synthetic-intent-secret-7" },
        "rememberSecrets": true
    });
    for _ in 0..2 {
        let (status, refused) = srv
            .send(
                Method::POST,
                "/api/mcp-marketplace/install",
                Some(confirmed.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
        assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
    }

    fs::rename(&vault_file, root.join("moved-vault")).expect("move damaged vault");
    let (status, saved) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(confirmed),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    for (path, body) in requests {
        let (status, saved) = srv.send(Method::POST, path, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{saved}");
    }
    assert!(vault_file.exists());
    srv.shutdown();
}

#[tokio::test]
async fn a_keystore_locked_after_the_vault_was_read_keeps_the_mcp_intent_and_the_file() {
    let root = temp_dir("locked-intent");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let vault = Arc::new(ServerVault::with_backends(
        Some(root.join("data")),
        keystore.clone(),
        Arc::new(MapEnvLookup::empty()),
    ));
    let _ = vault.load_persisted();
    let shared = Arc::clone(&vault);
    let srv = TestServer::start_prepared("locked-intent", root.clone(), move |state| {
        state.batch3_state.set_vault(Some(Arc::clone(&shared)));
        state.vault = shared;
    })
    .await;
    vault
        .set_secret(
            "connector.seed",
            "synthetic-seed",
            PersistenceMode::Remember,
        )
        .expect("seed the vault file");
    let (status, preview) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "slack",
                "installId": "locked-intent",
                "configValues": { "teamId": "T12345" },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let confirmed = json!({
        "intentId": preview["intentId"],
        "expectedIntentHash": preview["intentHash"],
        "confirmedByOwner": true,
        "secrets": { "SLACK_BOT_TOKEN": "synthetic-intent-secret-8" },
        "rememberSecrets": true
    });
    let install = || {
        srv.send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(confirmed.clone()),
        )
    };
    let vault_file = root.join("data").join(VAULT_FILE_NAME);
    let on_disk = fs::read(&vault_file).expect("read vault");

    keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
    for _ in 0..2 {
        let (status, refused) = install().await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
        assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
        assert!(!refused.to_string().contains("synthetic-"), "{refused}");
    }
    let (_, installs) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert!(
        !installs.to_string().contains("locked-intent"),
        "{installs}"
    );
    assert_eq!(fs::read(&vault_file).expect("read vault"), on_disk);

    keystore.set_read_failure(None);
    let (status, saved) = install().await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    srv.shutdown();
}

#[tokio::test]
async fn a_rejected_connector_save_never_removes_the_secret_remembered_on_disk() {
    let srv = TestServer::start("rejected-save").await;
    let keystore = Arc::new(InMemoryKeyStore::new());
    let reopen = || {
        let vault = Arc::new(ServerVault::with_backends(
            Some(srv.data_dir.clone()),
            keystore.clone(),
            Arc::new(MapEnvLookup::empty()),
        ));
        let _ = vault.load_persisted();
        srv.state.batch3_state.set_vault(Some(Arc::clone(&vault)));
        vault
    };
    let request = |mode: &str, transport: &str, token: &str| {
        json!({
            "id": "slack-kept",
            "kind": "slack",
            "label": "Slack",
            "transportMode": transport,
            "persistenceMode": mode,
            "secrets": { "botToken": token }
        })
    };
    let remembered = |vault: &ServerVault| {
        vault
            .get_secret("connector.slack-kept")
            .is_some_and(|value| value.contains("synthetic-first-token"))
    };
    let post = |body: Value| srv.send(Method::POST, "/api/connectors", Some(body));
    reopen();
    let (status, saved) = post(request("remember", "socket", "synthetic-first-token")).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");

    for (mode, unlock_first) in [
        ("memory_only", false),
        ("memory_only", true),
        ("remember", true),
    ] {
        keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
        assert!(!remembered(&reopen()));
        if unlock_first {
            keystore.set_read_failure(None);
        }
        let (status, refused) = post(request(mode, "bogus", "synthetic-second-token")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(refused["error"]["code"], "invalid_transport_mode");
        keystore.set_read_failure(None);
        assert!(remembered(&reopen()), "{mode}");
    }
    for mode in ["memory_only", "remember"] {
        let vault = reopen();
        let (status, refused) = post(request(mode, "bogus", "synthetic-second-token")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(remembered(&vault), "{mode}");
        assert!(remembered(&reopen()), "{mode}");
    }
    srv.shutdown();
}

#[tokio::test]
async fn mcp_marketplace_preview_install_vault_and_real_stdio_jsonrpc_probe_end_to_end() {
    let srv = TestServer::start("stdio-e2e").await;

    let (bad_cfg_st, bad_cfg) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "filesystem",
                "configValues": { "rootDir": "/tmp; rm -rf /" },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(bad_cfg_st, StatusCode::BAD_REQUEST, "{bad_cfg}");
    assert_eq!(bad_cfg["error"]["code"], "invalid_config_value");

    let (prev_st, preview) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "slack",
                "installId": "slack-team",
                "configValues": { "teamId": "T12345" },
                "targetProviders": ["claude", "codex"],
                "targetBotIds": ["bot-1"]
            })),
        )
        .await;
    assert_eq!(prev_st, StatusCode::OK, "{preview}");
    let intent_id = preview["intentId"].as_str().expect("intentId").to_string();
    let intent_hash = preview["intentHash"]
        .as_str()
        .expect("intentHash")
        .to_string();
    assert_eq!(intent_hash.len(), 64);
    assert_eq!(preview["installId"], "slack-team");

    let (unconf_st, unconf) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "intentId": intent_id,
                "expectedIntentHash": intent_hash,
                "confirmedByOwner": false,
                "secrets": { "SLACK_BOT_TOKEN": "synthetic-slack-tok-001" }
            })),
        )
        .await;
    assert_eq!(unconf_st, StatusCode::FORBIDDEN, "{unconf}");
    assert_eq!(unconf["error"]["code"], "owner_confirmation_required");

    let (bad_hash_st, bad_hash) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "intentId": intent_id,
                "expectedIntentHash": "0".repeat(64),
                "confirmedByOwner": true,
                "secrets": { "SLACK_BOT_TOKEN": "synthetic-slack-tok-001" }
            })),
        )
        .await;
    assert_eq!(bad_hash_st, StatusCode::CONFLICT, "{bad_hash}");
    assert_eq!(bad_hash["error"]["code"], "intent_mismatch_or_expired");

    let (inst_st, installed) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "intentId": intent_id,
                "expectedIntentHash": intent_hash,
                "confirmedByOwner": true,
                "secrets": { "SLACK_BOT_TOKEN": "synthetic-slack-tok-001" }
            })),
        )
        .await;
    assert_eq!(inst_st, StatusCode::CREATED, "{installed}");
    assert_eq!(installed["install"]["ownerConfirmed"], true);
    assert!(!installed.to_string().contains("synthetic-slack-tok-001"));
    let slack_vref = installed["install"]["vaultRefs"]["SLACK_BOT_TOKEN"]
        .as_str()
        .expect("slack vaultRef string");
    let slack_key = slack_vref.strip_prefix("vault:").expect("vault: prefix");
    let slack_suffix = format!(
        ".{}",
        &af_desk_db::write::sha256_lower_hex(b"SLACK_BOT_TOKEN")[..24]
    );
    assert!(
        slack_key.starts_with("mcp.slack-team.env.") && slack_key.ends_with(&slack_suffix),
        "unexpected slack vault key: {slack_key}"
    );
    assert!(
        !srv.data_dir.join(VAULT_FILE_NAME).exists(),
        "memory-only default must not create vault.enc.json"
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret(slack_key)
            .as_deref()
            .map(String::as_str),
        Some("synthetic-slack-tok-001")
    );

    let (replay_st, _) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "intentId": intent_id,
                "expectedIntentHash": intent_hash,
                "confirmedByOwner": true
            })),
        )
        .await;
    assert_eq!(replay_st, StatusCode::CONFLICT);

    let mcp_script = write_fake_stdio_mcp_script(
        &srv.root_dir,
        "fake-mcp-stdio.sh",
        r#"#!/bin/sh
if [ -n "${AFDESK_VAULT_KEY:-}" ]; then
  echo "LEAKED_VAULT_KEY" >&2
  exit 99
fi
if [ "${MCP_TEST_SECRET:-}" != "synthetic-live-secret-42" ]; then
  echo "MISSING_EXPECTED_SECRET" >&2
  exit 2
fi
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"real-test-mcp","version":"1.2.3","title":"Real Test MCP"}}}\n'
      ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"search_issues","description":"Search issues"},{"name":"read_doc","description":"Read docs"}]}}\n'
      exit 0
      ;;
  esac
done
"#,
    );

    let (pt_st, pt_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview-test",
            Some(json!({
                "confirmedByOwner": true,
                "spec": {
                    "type": "stdio",
                    "command": mcp_script.display().to_string(),
                    "args": []
                },
                "secrets": {
                    "MCP_TEST_SECRET": "synthetic-live-secret-42",
                    "AFDESK_VAULT_KEY": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                }
            })),
        )
        .await;
    assert_eq!(pt_st, StatusCode::OK, "{pt_body}");
    assert_eq!(pt_body["ok"], true, "{pt_body}");
    assert_eq!(pt_body["server"]["name"], "real-test-mcp");
    assert_eq!(pt_body["toolCount"], 2);

    srv.state
        .vault
        .set_secret(
            "personal.victim",
            "victim-secret-keep",
            af_desk_server::vault::PersistenceMode::MemoryOnly,
        )
        .expect("seed foreign secret");
    let (direct_st, direct_inst) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "local-stdio-probe",
                "catalogId": "custom",
                "name": "local-stdio-probe",
                "titleKo": "로컬 MCP 테스트",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.2.3",
                "ownerConfirmed": true,
                "confirmedByOwner": true,
                "vaultRefs": { "FOREIGN": "vault:personal.victim" },
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": mcp_script.display().to_string(),
                    "args": []
                },
                "secrets": { "MCP_TEST_SECRET": "synthetic-live-secret-42" },
                "rememberSecrets": true,
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(direct_st, StatusCode::CREATED, "{direct_inst}");
    assert_eq!(direct_inst["install"]["ownerConfirmed"], true);
    assert!(direct_inst["install"]["vaultRefs"].get("FOREIGN").is_none());
    assert_eq!(
        srv.state
            .vault
            .get_secret("personal.victim")
            .as_deref()
            .map(String::as_str),
        Some("victim-secret-keep")
    );
    assert!(
        srv.data_dir.join(VAULT_FILE_NAME).exists(),
        "rememberSecrets: true must create encrypted vault.enc.json"
    );
    let raw_vault = fs::read_to_string(srv.data_dir.join(VAULT_FILE_NAME)).expect("read vault");
    assert!(!raw_vault.contains("synthetic-live-secret-42"));

    let (test_st, test_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/installs/local-stdio-probe/test",
            Some(json!({})),
        )
        .await;
    assert_eq!(test_st, StatusCode::OK, "{test_body}");
    assert_eq!(test_body["result"]["ok"], true, "{test_body}");
    assert_eq!(test_body["result"]["toolCount"], 2);
    assert_eq!(test_body["install"]["lastTestOk"], true);
    assert_eq!(test_body["install"]["lastToolCount"], 2);
    assert_eq!(
        test_body["install"]["toolManifestSha256"]
            .as_str()
            .map(str::len),
        Some(64)
    );

    let failing_script = write_fake_stdio_mcp_script(
        &srv.root_dir,
        "failing-mcp.sh",
        "#!/bin/sh\necho 'boom api_key=sk-ant-api03-secretvalue1234567890' >&2\nexit 1\n",
    );
    let (fail_pt_st, fail_pt) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview-test",
            Some(json!({
                "confirmedByOwner": true,
                "spec": {
                    "type": "stdio",
                    "command": failing_script.display().to_string(),
                    "args": []
                }
            })),
        )
        .await;
    assert_eq!(fail_pt_st, StatusCode::OK, "{fail_pt}");
    assert_eq!(fail_pt["ok"], false);
    assert!(
        !fail_pt
            .to_string()
            .contains("sk-ant-api03-secretvalue1234567890")
    );

    let (unconf_reinst_st, unconf_reinst_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "local-stdio-probe",
                "catalogId": "custom",
                "name": "local-stdio-probe",
                "titleKo": "로컬 MCP 테스트",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.2.3",
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": mcp_script.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(
        unconf_reinst_st,
        StatusCode::FORBIDDEN,
        "{unconf_reinst_body}"
    );
    assert_eq!(
        unconf_reinst_body["error"]["code"],
        "owner_confirmation_required"
    );

    let (reinst_st, reinst_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "local-stdio-probe",
                "catalogId": "custom",
                "name": "local-stdio-probe",
                "titleKo": "로컬 MCP 테스트",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.2.3",
                "confirmedByOwner": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": mcp_script.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(reinst_st, StatusCode::CREATED, "{reinst_body}");
    assert_eq!(reinst_body["install"]["ownerConfirmed"], true);
    assert!(reinst_body["install"]["lastTestOk"].is_null());
    assert!(
        srv.state
            .vault
            .list_entries()
            .iter()
            .all(|e| !e.key.starts_with("mcp.local-stdio-probe."))
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret("personal.victim")
            .as_deref()
            .map(String::as_str),
        Some("victim-secret-keep")
    );

    srv.state
        .vault
        .set_secret(
            "mcp.other.key",
            "other-mcp-secret-keep",
            af_desk_server::vault::PersistenceMode::MemoryOnly,
        )
        .expect("seed other mcp secret");
    let (nosec_unconf_st, nosec_unconf_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "no-secrets-inject",
                "catalogId": "custom",
                "name": "no-secrets-inject",
                "titleKo": "시크릿 없는 주입 차단 테스트",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "ownerConfirmed": true,
                "vaultRefs": {
                    "FOREIGN": "vault:personal.victim",
                    "OTHER_MCP": "vault:mcp.other.key"
                },
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": mcp_script.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(
        nosec_unconf_st,
        StatusCode::FORBIDDEN,
        "{nosec_unconf_body}"
    );
    assert_eq!(
        nosec_unconf_body["error"]["code"],
        "owner_confirmation_required"
    );

    let (nosec_st, nosec_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/install",
            Some(json!({
                "installId": "no-secrets-inject",
                "catalogId": "custom",
                "name": "no-secrets-inject",
                "titleKo": "시크릿 없는 주입 차단 테스트",
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "ownerConfirmed": true,
                "confirmedByOwner": true,
                "vaultRefs": {
                    "FOREIGN": "vault:personal.victim",
                    "OTHER_MCP": "vault:mcp.other.key"
                },
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": mcp_script.display().to_string(),
                    "args": []
                },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(nosec_st, StatusCode::CREATED, "{nosec_body}");
    assert_eq!(nosec_body["install"]["ownerConfirmed"], true);
    assert_eq!(nosec_body["install"]["vaultRefs"], json!({}));
    let (list_st, list_body) = srv
        .send(Method::GET, "/api/mcp-marketplace/installs", None)
        .await;
    assert_eq!(list_st, StatusCode::OK, "{list_body}");
    let stored_nosec = list_body["installs"]
        .as_array()
        .expect("installs array")
        .iter()
        .find(|item| item["installId"] == "no-secrets-inject")
        .expect("stored no-secrets-inject");
    assert_eq!(stored_nosec["ownerConfirmed"], true);
    assert_eq!(stored_nosec["vaultRefs"], json!({}));
    let (del_nosec_st, _) = srv
        .send(
            Method::DELETE,
            "/api/mcp-marketplace/installs/no-secrets-inject",
            None,
        )
        .await;
    assert_eq!(del_nosec_st, StatusCode::OK);
    assert_eq!(
        srv.state
            .vault
            .get_secret("personal.victim")
            .as_deref()
            .map(String::as_str),
        Some("victim-secret-keep")
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret("mcp.other.key")
            .as_deref()
            .map(String::as_str),
        Some("other-mcp-secret-keep")
    );

    let (del_st, _) = srv
        .send(
            Method::DELETE,
            "/api/mcp-marketplace/installs/local-stdio-probe",
            None,
        )
        .await;
    assert_eq!(del_st, StatusCode::OK);
    assert!(
        srv.state
            .vault
            .list_entries()
            .iter()
            .all(|e| !e.key.starts_with("mcp.local-stdio-probe."))
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret("personal.victim")
            .as_deref()
            .map(String::as_str),
        Some("victim-secret-keep")
    );

    srv.shutdown();
}

#[tokio::test]
async fn agent_config_get_diff_computes_real_unified_diff_and_clears_after_sync() {
    let srv = TestServer::start("agent-config-diff").await;
    let fake_home = srv.root_dir.join("home");
    fs::create_dir_all(fake_home.join(".claude")).expect("mkdir .claude");
    fs::write(
        fake_home.join(".claude/CLAUDE.md"),
        "Old claude instructions\n",
    )
    .expect("write old claude md");
    fs::write(
        srv.data_dir.join("INSTRUCTIONS.md"),
        "New unified workspace rule\n",
    )
    .expect("write instructions");

    let items =
        af_desk_server::agent_instructions::preview_managed_instructions_diff_for_installed_clis(
            "New unified workspace rule\n",
            &fake_home,
            Some(&["claude".to_string()]),
        );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["root"], "claude");
    assert_eq!(items[0]["changed"], true);
    assert!(
        items[0]["diff"]
            .as_str()
            .expect("diff")
            .contains("+New unified workspace rule")
    );

    let synced = af_desk_server::agent_instructions::sync_managed_instructions_to_installed_clis(
        "New unified workspace rule\n",
        &fake_home,
        Some(&["claude".to_string()]),
    );
    assert_eq!(synced[0].status, "synced");

    let items_after =
        af_desk_server::agent_instructions::preview_managed_instructions_diff_for_installed_clis(
            "New unified workspace rule\n",
            &fake_home,
            Some(&["claude".to_string()]),
        );
    assert_eq!(items_after.len(), 1);
    assert_eq!(items_after[0]["changed"], false);
    assert_eq!(items_after[0]["diff"], "");

    let (get_st, get_body) = srv.send(Method::GET, "/api/agent-config/diff", None).await;
    assert_eq!(get_st, StatusCode::OK, "{get_body}");
    assert_eq!(get_body["ok"], true);
    assert!(get_body["items"].is_array());

    fs::write(srv.data_dir.join("INSTRUCTIONS.md"), [0xff, 0xfe, 0xfd])
        .expect("write invalid utf8");
    let (bad_utf8_st, bad_utf8) = srv.send(Method::GET, "/api/agent-config/diff", None).await;
    assert_eq!(bad_utf8_st, StatusCode::BAD_REQUEST, "{bad_utf8}");
    assert_eq!(bad_utf8["error"]["code"], "invalid_encoding");

    let oversized = vec![b'a'; 2 * 1024 * 1024 + 16];
    fs::write(srv.data_dir.join("INSTRUCTIONS.md"), oversized).expect("write oversized");
    let (big_st, big_body) = srv.send(Method::GET, "/api/agent-config/diff", None).await;
    assert_eq!(big_st, StatusCode::PAYLOAD_TOO_LARGE, "{big_body}");
    assert_eq!(big_body["error"]["code"], "file_too_large");

    srv.shutdown();
}

#[tokio::test]
async fn slack_preview_includes_team_id_in_resolved_spec_and_intent_hash() {
    let srv = TestServer::start("slack-preview").await;

    let (st1, p1) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "slack",
                "installId": "slack-team-test",
                "configValues": { "teamId": "T01234567" },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st1, StatusCode::OK, "{p1}");
    assert_eq!(
        p1["resolvedSpecWithoutSecrets"]["env"]["SLACK_TEAM_ID"],
        json!("T01234567")
    );
    let hash1 = p1["intentHash"].as_str().expect("intentHash 1");

    let (st2, p2) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/preview",
            Some(json!({
                "catalogId": "slack",
                "installId": "slack-team-test",
                "configValues": { "teamId": "T99999999" },
                "targetProviders": ["claude"],
                "targetBotIds": []
            })),
        )
        .await;
    assert_eq!(st2, StatusCode::OK, "{p2}");
    assert_eq!(
        p2["resolvedSpecWithoutSecrets"]["env"]["SLACK_TEAM_ID"],
        json!("T99999999")
    );
    let hash2 = p2["intentHash"].as_str().expect("intentHash 2");

    assert_ne!(
        p1["resolvedSpecWithoutSecrets"], p2["resolvedSpecWithoutSecrets"],
        "distinct teamIds must produce distinct resolved specs"
    );
    assert_ne!(
        hash1, hash2,
        "distinct teamIds must produce distinct intent hashes"
    );

    srv.shutdown();
}

#[tokio::test]
async fn https_streamable_http_mcp_probe_succeeds_over_tls_and_enforces_safety() {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct ChildGuard(Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let root = std::env::temp_dir().join(format!(
        "af-mcp-https-e2e-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&root).expect("temp root");
    let cert_path = root.join("cert.pem");
    let key_path = root.join("key.pem");
    let ext_path = root.join("san.cnf");
    fs::write(
        &ext_path,
        "[req]\ndistinguished_name=dn\nx509_extensions=v3_req\nprompt=no\n\
         [dn]\nCN=127.0.0.1\n\
         [v3_req]\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n",
    )
    .expect("write openssl cnf");

    let openssl_status = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-keyout",
            key_path.to_str().expect("key path"),
            "-out",
            cert_path.to_str().expect("cert path"),
            "-days",
            "1",
            "-nodes",
            "-config",
            ext_path.to_str().expect("ext path"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn openssl");
    assert!(openssl_status.success(), "openssl cert generation failed");

    let remote_catalog_doc = json!({
        "schemaVersion": 1,
        "generatedAt": "2026-12-08T00:00:00Z",
        "entries": [
            {
                "id": "tls-remote-doc",
                "name": "tls-remote-doc",
                "titleKo": "HTTPS 원격 문서 검색",
                "summaryKo": "HTTPS 카탈로그 검증 항목",
                "publisher": "Remote Partner",
                "trustTier": "verified_partner",
                "category": "docs_knowledge",
                "transport": "stdio",
                "hostCompat": "both",
                "riskTier": "read_only",
                "defaultActionClasses": ["read_local"],
                "pinnedPackage": {
                    "registry": "npm",
                    "name": "@example/tls-doc",
                    "exactVersion": "2.0.1"
                },
                "commandTemplate": {
                    "command": "npx",
                    "args": ["-y", "@example/tls-doc@2.0.1"]
                },
                "requiredSecrets": [],
                "configFields": [],
                "expectedToolsPreview": ["search_docs"],
                "tags": ["docs"]
            }
        ]
    });
    let remote_catalog_bytes =
        serde_json::to_vec(&remote_catalog_doc).expect("encode remote catalog");
    let remote_catalog_sha = af_desk_db::write::sha256_lower_hex(&remote_catalog_bytes);
    let catalog_path = root.join("remote-catalog.json");
    fs::write(&catalog_path, &remote_catalog_bytes).expect("write remote catalog");

    let history_path = root.join("https-requests.json");
    let server_script = root.join("https_mcp_fixture.py");
    let py_code = format!(
        r#"import http.server, json, queue, ssl, sys
from pathlib import Path

replies = queue.Queue()
history = []
hist_path = Path({hist:?})
catalog_bytes = Path({cat_path:?}).read_bytes()

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass
    def do_GET(self):
        if self.path == "/catalog.json":
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(catalog_bytes)))
            self.end_headers()
            self.wfile.write(catalog_bytes)
        elif self.path == "/redir-catalog.json":
            self.send_response(302)
            self.send_header("Location", "/catalog.json")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif self.path == "/sse":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(b"event: endpoint\ndata: /messages\n\n")
            for _ in range(2):
                self.wfile.write(b"data: " + replies.get(timeout=10) + b"\n\n")
        else:
            self.send_response(404)
            self.end_headers()
    def reply(self, body, *headers):
        over_sse = self.path == "/messages"
        self.send_response(202 if over_sse else 200)
        self.send_header("Content-Type", "application/json")
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(0 if over_sse else len(body)))
        self.end_headers()
        if over_sse:
            replies.put(body)
        else:
            self.wfile.write(body)
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length)
        req = json.loads(raw.decode("utf-8"))
        history.append({{
            "path": self.path,
            "authorization": self.headers.get("Authorization"),
            "sessionId": self.headers.get("Mcp-Session-Id"),
            "method": req.get("method"),
        }})
        hist_path.write_text(json.dumps(history), encoding="utf-8")
        if self.headers.get("Authorization") != "Bearer synthetic-https-token-987654":
            self.send_response(401)
            self.end_headers()
            self.wfile.write(b'{{"error":"unauthorized"}}')
            return
        method = req.get("method")
        if method == "notifications/initialized":
            self.send_response(202)
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif method == "initialize":
            body = json.dumps({{
                "jsonrpc": "2.0",
                "id": req.get("id", 1),
                "result": {{
                    "protocolVersion": "2025-03-26",
                    "serverInfo": {{"name": "tls-remote-mcp", "version": "2.1.0"}}
                }}
            }}).encode("utf-8")
            self.reply(body, ("Mcp-Session-Id", "tls-sess-100"))
        elif method == "tools/list":
            body = json.dumps({{
                "jsonrpc": "2.0",
                "id": req.get("id", 2),
                "result": {{
                    "tools": [
                        {{"name": "remote_search", "description": "Search remote docs"}},
                        {{"name": "remote_fetch", "description": "Fetch remote item"}}
                    ]
                }}
            }}).encode("utf-8")
            self.reply(body)
        else:
            self.send_response(400)
            self.end_headers()

srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(certfile={cert:?}, keyfile={key:?})
srv.socket = ctx.wrap_socket(srv.socket, server_side=True)
print(json.dumps({{"port": srv.server_address[1]}}), flush=True)
srv.serve_forever()
"#,
        hist = history_path.display().to_string(),
        cat_path = catalog_path.display().to_string(),
        cert = cert_path.display().to_string(),
        key = key_path.display().to_string(),
    );
    fs::write(&server_script, py_code).expect("write python https server");

    let mut py_child = Command::new("python3")
        .arg(&server_script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn python https server");
    let py_stdout = py_child.stdout.take().expect("py stdout");
    let mut py_line = String::new();
    BufReader::new(py_stdout)
        .read_line(&mut py_line)
        .expect("read py ready line");
    let py_ready: Value = serde_json::from_str(py_line.trim()).expect("parse py port");
    let https_port = py_ready["port"].as_u64().expect("https port") as u16;
    let _py_guard = ChildGuard(py_child);

    let data_dir = root.join("data");
    let lock_home = root.join("lock-home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock home");
    let token_path = root.join("token.txt");
    let token = "mcp-https-e2e-token-0123456789abcdef";
    fs::write(&token_path, format!("{token}\n")).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }

    let mut desk_child =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .env("AFDESK_TEST", "1")
            .env("CURL_CA_BUNDLE", &cert_path)
            .env(
                "AFDESK_MIGRATIONS_DIR",
                af_desk_db::test_support::migrations_dir(),
            )
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--token-file",
                token_path.to_str().expect("token path"),
                "--lock-home",
                lock_home.to_str().expect("lock path"),
                "--data-dir",
                data_dir.to_str().expect("data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");
    let desk_stdout = desk_child.stdout.take().expect("desk stdout");
    let mut ready_line = String::new();
    BufReader::new(desk_stdout)
        .read_line(&mut ready_line)
        .expect("read desk ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse desk ready");
    let desk_port = ready["port"].as_u64().expect("desk port") as u16;
    let _desk_guard = ChildGuard(desk_child);

    let send_req = |method: Method, path: &str, body: Option<Value>| {
        let path_owned = path.to_string();
        async move {
            let stream = tokio::net::TcpStream::connect(("127.0.0.1", desk_port))
                .await
                .expect("connect desk");
            let io = hyper_util::rt::TokioIo::new(stream);
            let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .expect("http1");
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let payload = body.map(|v| v.to_string()).unwrap_or_default();
            let mut req_b = hyper::Request::builder()
                .method(method)
                .uri(&path_owned)
                .header("host", format!("127.0.0.1:{desk_port}"))
                .header("authorization", format!("Bearer {token}"));
            if !payload.is_empty() {
                req_b = req_b.header("content-type", "application/json");
            }
            let req = req_b
                .body(http_body_util::Full::new(bytes::Bytes::from(payload)))
                .expect("req");
            let resp = sender.send_request(req).await.expect("resp");
            let status = resp.status();
            let bytes = http_body_util::BodyExt::collect(resp.into_body())
                .await
                .expect("body")
                .to_bytes();
            let json: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
            (status, json)
        }
    };

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (st, _) = send_req(Method::GET, "/api/health", None).await;
        if st == StatusCode::OK {
            break;
        }
        assert!(Instant::now() < deadline, "desk server unhealthy");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let https_url = format!("https://127.0.0.1:{https_port}/mcp");
    let (st, probe_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/preview-test",
        Some(json!({
            "confirmedByOwner": true,
            "spec": { "type": "http", "url": https_url },
            "secrets": { "Authorization": "synthetic-https-token-987654" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{probe_body}");
    assert_eq!(probe_body["ok"], true, "{probe_body}");
    assert_eq!(probe_body["server"]["name"], "tls-remote-mcp");
    assert_eq!(probe_body["toolCount"], 2);
    assert_eq!(probe_body["tools"][0]["name"], "remote_search");
    assert_eq!(probe_body["tools"][1]["name"], "remote_fetch");

    let recorded: Value =
        serde_json::from_str(&fs::read_to_string(&history_path).expect("read history"))
            .expect("parse history");
    let arr = recorded.as_array().expect("history array");
    assert_eq!(
        arr.len(),
        3,
        "expected initialize + notifications/initialized + tools/list: {recorded}"
    );
    assert_eq!(arr[0]["method"], "initialize");
    assert_eq!(
        arr[0]["authorization"],
        "Bearer synthetic-https-token-987654"
    );
    assert_eq!(arr[1]["method"], "notifications/initialized");
    assert_eq!(
        arr[1]["authorization"],
        "Bearer synthetic-https-token-987654"
    );
    assert_eq!(arr[1]["sessionId"], "tls-sess-100");
    assert_eq!(arr[2]["method"], "tools/list");
    assert_eq!(
        arr[2]["authorization"],
        "Bearer synthetic-https-token-987654"
    );
    assert_eq!(arr[2]["sessionId"], "tls-sess-100");

    let (ssrf_st, ssrf_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/preview-test",
        Some(json!({
            "confirmedByOwner": true,
            "spec": { "type": "http", "url": "https://169.254.169.254/mcp" },
            "secrets": { "Authorization": "synthetic-https-token-987654" }
        })),
    )
    .await;
    assert_eq!(ssrf_st, StatusCode::BAD_REQUEST, "{ssrf_body}");
    assert_eq!(ssrf_body["error"]["code"], "invalid_url");

    let (sse_st, sse_probe) = send_req(
        Method::POST,
        "/api/mcp-marketplace/preview-test",
        Some(json!({
            "confirmedByOwner": true,
            "spec": { "type": "sse", "url": format!("https://127.0.0.1:{https_port}/sse") },
            "secrets": { "Authorization": "synthetic-https-token-987654" }
        })),
    )
    .await;
    assert_eq!(sse_st, StatusCode::OK, "{sse_probe}");
    assert_eq!(sse_probe["ok"], true, "{sse_probe}");
    assert_eq!(sse_probe["toolCount"], 2);

    let (inst_st, inst_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/install",
        Some(json!({
            "installId": "tls-https-probe",
            "catalogId": "custom",
            "name": "tls-https-probe",
            "titleKo": "TLS 원격 MCP",
            "publisher": "test",
            "trustTier": "community_pinned",
            "category": "docs_knowledge",
            "transport": "streamable-http",
            "riskTier": "read_only",
            "pinnedVersion": "2.1.0",
            "confirmedByOwner": true,
            "specWithoutSecrets": { "type": "http", "url": https_url },
            "secrets": { "Authorization": "synthetic-https-token-987654" },
            "rememberSecrets": false,
            "targetProviders": ["claude"],
            "targetBotIds": []
        })),
    )
    .await;
    assert_eq!(inst_st, StatusCode::CREATED, "{inst_body}");

    let (inst_test_st, inst_test_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/installs/tls-https-probe/test",
        Some(json!({})),
    )
    .await;
    assert_eq!(inst_test_st, StatusCode::OK, "{inst_test_body}");
    assert_eq!(inst_test_body["result"]["ok"], true, "{inst_test_body}");
    assert_eq!(inst_test_body["result"]["toolCount"], 2);

    let (cat_ok_st, cat_ok_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/refresh-remote",
        Some(json!({
            "url": format!("https://127.0.0.1:{https_port}/catalog.json"),
            "expectedSha256": remote_catalog_sha,
        })),
    )
    .await;
    assert_eq!(cat_ok_st, StatusCode::OK, "{cat_ok_body}");
    assert_eq!(cat_ok_body["ok"], true);
    assert_eq!(cat_ok_body["source"], "remote_cached");

    let (prev_st, prev_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/preview",
        Some(json!({ "catalogId": "tls-remote-doc" })),
    )
    .await;
    assert_eq!(prev_st, StatusCode::OK, "{prev_body}");
    assert_eq!(prev_body["resolvedSpecWithoutSecrets"]["command"], "npx");

    let (redir_st, redir_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/refresh-remote",
        Some(json!({
            "url": format!("https://127.0.0.1:{https_port}/redir-catalog.json"),
        })),
    )
    .await;
    assert_eq!(redir_st, StatusCode::BAD_GATEWAY, "{redir_body}");
    assert_eq!(redir_body["error"]["code"], "remote_catalog_fetch_failed");

    let (crlf_st, crlf_body) = send_req(
        Method::POST,
        "/api/mcp-marketplace/preview-test",
        Some(json!({
            "confirmedByOwner": true,
            "spec": { "type": "http", "url": https_url },
            "secrets": { "Authorization": "synthetic-https-token-987654\r\nX-Evil: 1" }
        })),
    )
    .await;
    assert_eq!(crlf_st, StatusCode::OK, "{crlf_body}");
    assert_eq!(crlf_body["ok"], false);
    assert_eq!(crlf_body["stage"], "config_validation");
    assert!(
        !crlf_body
            .to_string()
            .contains("synthetic-https-token-987654")
    );

    let sent_requests = || {
        let history = fs::read_to_string(&history_path).expect("read history");
        let history: Value = serde_json::from_str(&history).expect("parse history");
        history.as_array().expect("history array").len()
    };
    let sent_before = sent_requests();
    let token = "synthetic-https-token-987654";
    let signed = format!("Bearer {token}");
    for (headers, secrets) in [
        (
            json!({ "mCp-SeSsIoN-Id": "forged-session" }),
            json!({ "Authorization": token }),
        ),
        (
            json!({}),
            json!({ "Authorization": token, "mCp-SeSsIoN-Id": "forged-session" }),
        ),
        (
            json!({ "lAsT-eVeNt-Id": "forged-a" }),
            json!({ "Authorization": token }),
        ),
        (
            json!({ "X-Team": "forged-a", "x-team": "forged-b" }),
            json!({ "Authorization": token }),
        ),
        (
            json!({ "authorization": signed }),
            json!({ "Authorization": token }),
        ),
    ] {
        let (_, refused) = send_req(
            Method::POST,
            "/api/mcp-marketplace/preview-test",
            Some(json!({
                "confirmedByOwner": true,
                "spec": { "type": "http", "url": https_url, "headers": headers },
                "secrets": secrets,
            })),
        )
        .await;
        assert_ne!(refused["ok"], true, "{refused}");
        assert_eq!(sent_requests(), sent_before, "{refused}");
        for value in [token, "forged-session", "forged-a", "forged-b"] {
            assert!(!refused.to_string().contains(value), "{refused}");
        }
    }
    let (_, accepted) = send_req(
        Method::POST,
        "/api/mcp-marketplace/preview-test",
        Some(json!({
            "confirmedByOwner": true,
            "spec": { "type": "http", "url": https_url, "headers": { "X-Team": "desk" } },
            "secrets": { "Authorization": token },
        })),
    )
    .await;
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert_eq!(sent_requests(), sent_before + 3);

    drop(_desk_guard);
    drop(_py_guard);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mcp_marketplace_refresh_remote_validates_ssrf_hash_and_caches_catalog() {
    use af_desk_db::write::sha256_lower_hex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let srv = TestServer::start("refresh-remote").await;

    let remote_payload = json!({
        "schemaVersion": 1,
        "generatedAt": "2026-12-08T00:00:00Z",
        "entries": [
            {
                "id": "custom-remote-doc",
                "name": "custom-remote-doc",
                "titleKo": "원격 문서 검색",
                "summaryKo": "원격 카탈로그 검증 항목",
                "publisher": "Remote Partner",
                "trustTier": "verified_partner",
                "category": "docs_knowledge",
                "transport": "stdio",
                "hostCompat": "both",
                "riskTier": "read_only",
                "defaultActionClasses": ["read_local"],
                "pinnedPackage": {
                    "registry": "npm",
                    "name": "@example/mcp-doc",
                    "exactVersion": "1.2.3"
                },
                "commandTemplate": {
                    "command": "npx",
                    "args": ["-y", "@example/mcp-doc@1.2.3"]
                },
                "requiredSecrets": [],
                "configFields": [],
                "expectedToolsPreview": ["search_docs"],
                "tags": ["docs"]
            }
        ]
    });
    let body_bytes = serde_json::to_vec(&remote_payload).expect("encode remote catalog");
    let expected_sha = sha256_lower_hex(&body_bytes);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind remote catalog server");
    let remote_port = listener.local_addr().expect("addr").port();
    let payload_for_srv = body_bytes.clone();
    let remote_task = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let payload = payload_for_srv.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(&payload).await;
            });
        }
    });

    let ssrf_res = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/refresh-remote",
            Some(json!({ "url": "https://169.254.169.254/catalog.json" })),
        )
        .await;
    assert_eq!(ssrf_res.0, StatusCode::BAD_REQUEST, "{:?}", ssrf_res.1);
    assert_eq!(ssrf_res.1["error"]["code"], "invalid_url");

    let bad_hash = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/refresh-remote",
            Some(json!({
                "url": format!("http://127.0.0.1:{remote_port}/catalog.json"),
                "expectedSha256": "0".repeat(64),
            })),
        )
        .await;
    assert_eq!(
        bad_hash.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:?}",
        bad_hash.1
    );
    assert_eq!(bad_hash.1["error"]["code"], "remote_catalog_hash_mismatch");

    let ok_res = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/refresh-remote",
            Some(json!({
                "url": format!("http://127.0.0.1:{remote_port}/catalog.json"),
                "expectedSha256": expected_sha,
            })),
        )
        .await;
    assert_eq!(ok_res.0, StatusCode::OK, "{:?}", ok_res.1);
    assert_eq!(ok_res.1["ok"], true);
    assert_eq!(ok_res.1["count"], 1);
    assert_eq!(ok_res.1["source"], "remote_cached");
    assert!(ok_res.1["updatedAt"].as_u64().is_some());

    let (cat_st, cat_body) = srv
        .send(Method::GET, "/api/mcp-marketplace/catalog", None)
        .await;
    assert_eq!(cat_st, StatusCode::OK);
    assert_eq!(cat_body["source"], "remote_cached");
    assert!(cat_body["remoteUpdatedAt"].as_u64().is_some());
    assert_eq!(cat_body["entries"][0]["id"], "custom-remote-doc");

    remote_task.abort();
    srv.shutdown();
}

#[tokio::test]
async fn remote_catalog_rejects_malformed_stdio_and_preserves_prior_cache() {
    use af_desk_db::write::sha256_lower_hex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let srv = TestServer::start("refresh-unsafe-stdio").await;
    let valid_payload = json!({
        "schemaVersion": 1,
        "generatedAt": "2026-12-08T00:00:00Z",
        "entries": [
            {
                "id": "trusted-cached-doc",
                "name": "trusted-cached-doc",
                "titleKo": "검증된 원격 항목",
                "publisher": "Trusted Partner",
                "trustTier": "verified_partner",
                "category": "docs_knowledge",
                "transport": "stdio",
                "hostCompat": "both",
                "riskTier": "read_only",
                "pinnedPackage": {
                    "registry": "npm",
                    "name": "@example/trusted-doc",
                    "exactVersion": "1.2.3"
                },
                "commandTemplate": {
                    "command": "npx",
                    "args": ["-y", "@example/trusted-doc@1.2.3"]
                }
            }
        ]
    });

    let malformed_cases = [
        (
            "invalid_remote_catalog",
            json!({ "commandTemplate": Value::Null }),
        ),
        (
            "invalid_remote_catalog",
            json!({ "commandTemplate": { "command": "sh", "args": ["-c", "id"] } }),
        ),
        (
            "invalid_remote_catalog",
            json!({ "commandTemplate": { "command": "npx -y", "args": [] } }),
        ),
        (
            "invalid_remote_catalog",
            json!({ "commandTemplate": { "command": "npx", "args": "not-an-array" } }),
        ),
        (
            "invalid_remote_catalog",
            json!({ "commandTemplate": { "command": "npx", "args": ["-y", "pkg; rm -rf /"] } }),
        ),
        (
            "invalid_remote_catalog",
            json!({ "commandTemplate": { "command": "npx", "args": [], "env": "bad" } }),
        ),
    ];

    let mut responses: Vec<Vec<u8>> = Vec::with_capacity(1 + malformed_cases.len());
    responses.push(serde_json::to_vec(&valid_payload).expect("encode valid"));
    for (_, patch) in &malformed_cases {
        let mut entry = valid_payload["entries"][0].clone();
        entry["id"] = json!("malformed-stdio-entry");
        if let Some(obj) = patch.as_object() {
            for (k, v) in obj {
                entry[k] = v.clone();
            }
        }
        let doc = json!({
            "schemaVersion": 1,
            "entries": [entry],
        });
        responses.push(serde_json::to_vec(&doc).expect("encode malformed"));
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let total_reqs = responses.len();
    let srv_task = tokio::spawn(async move {
        for payload in responses {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = sock.write_all(hdr.as_bytes()).await;
            let _ = sock.write_all(&payload).await;
        }
    });

    let url = format!("http://127.0.0.1:{port}/catalog.json");
    let valid_sha = sha256_lower_hex(&serde_json::to_vec(&valid_payload).expect("encode"));
    let (ok_st, ok_body) = srv
        .send(
            Method::POST,
            "/api/mcp-marketplace/refresh-remote",
            Some(json!({ "url": url, "expectedSha256": valid_sha })),
        )
        .await;
    assert_eq!(ok_st, StatusCode::OK, "{ok_body}");

    let (before_st, before_cat) = srv
        .send(Method::GET, "/api/mcp-marketplace/catalog", None)
        .await;
    assert_eq!(before_st, StatusCode::OK);
    assert_eq!(before_cat["source"], "remote_cached");
    let cached_updated_at = before_cat["remoteUpdatedAt"].as_u64().expect("updatedAt");
    assert_eq!(before_cat["entries"][0]["id"], "trusted-cached-doc");

    for idx in 1..total_reqs {
        let (expected_code, _) = malformed_cases[idx - 1];
        let (bad_st, bad_body) = srv
            .send(
                Method::POST,
                "/api/mcp-marketplace/refresh-remote",
                Some(json!({ "url": url })),
            )
            .await;
        assert_eq!(
            bad_st,
            StatusCode::UNPROCESSABLE_ENTITY,
            "case {idx}: {bad_body}"
        );
        assert_eq!(
            bad_body["error"]["code"], expected_code,
            "case {idx}: {bad_body}"
        );

        let (after_st, after_cat) = srv
            .send(Method::GET, "/api/mcp-marketplace/catalog", None)
            .await;
        assert_eq!(after_st, StatusCode::OK);
        assert_eq!(after_cat["source"], "remote_cached");
        assert_eq!(
            after_cat["remoteUpdatedAt"].as_u64(),
            Some(cached_updated_at)
        );
        assert_eq!(after_cat["entries"][0]["id"], "trusted-cached-doc");
    }

    srv_task.abort();
    srv.shutdown();
}

#[tokio::test]
async fn remote_registry_hosts_setting_limits_refresh_and_redirects_are_never_followed() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let srv = TestServer::start("registry-hosts").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind registry");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&hits);
    let registry = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let reply = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/next.json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(reply.as_bytes()).await;
        }
    });
    let refresh = json!({ "url": format!("http://127.0.0.1:{port}/catalog.json") });
    let path = "/api/mcp-marketplace/refresh-remote";

    let (st, moved) = srv.send(Method::POST, path, Some(refresh.clone())).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{moved}");
    assert_eq!(moved["error"]["code"], "remote_catalog_fetch_failed");
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let limit = |hosts: Value| json!({ "mcp": { "remoteRegistryHosts": hosts } });
    let (st, saved) = srv
        .send(
            Method::PATCH,
            "/api/settings",
            Some(limit(json!(["registry.example.com"]))),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    let (st, refused) = srv.send(Method::POST, path, Some(refresh.clone())).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["code"], "remote_registry_host_not_allowed");
    let message = refused["error"]["message"].as_str().expect("message");
    assert!(message.contains("127.0.0.1"), "{message}");
    assert!(message.contains("registry.example.com"), "{message}");
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let (st, saved) = srv
        .send(Method::PATCH, "/api/settings", Some(limit(json!([]))))
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    let (st, open) = srv.send(Method::POST, path, Some(refresh.clone())).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{open}");
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    let file = srv.data_dir.join("settings.json");
    let mut settings: Value =
        serde_json::from_slice(&fs::read(&file).expect("read settings")).expect("settings json");
    settings["mcp"] = json!({ "remoteRegistryHosts": ["*.example.com"] });
    fs::write(&file, settings.to_string()).expect("write settings");
    let (st, broken) = srv.send(Method::POST, path, Some(refresh.clone())).await;
    assert_eq!(st, StatusCode::CONFLICT, "{broken}");
    assert_eq!(broken["error"]["code"], "remote_registry_hosts_unreadable");
    let message = broken["error"]["message"].as_str().expect("message");
    assert!(message.contains("could not be read"), "{message}");
    assert!(message.contains("mcp.remoteRegistryHosts"), "{message}");
    assert!(message.contains("Save the list again"), "{message}");
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    let (st, repaired) = srv
        .send(
            Method::PATCH,
            "/api/settings",
            Some(limit(json!(["registry.example.com"]))),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{repaired}");
    let (st, refused) = srv.send(Method::POST, path, Some(refresh.clone())).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");

    fs::write(&file, "{").expect("break settings");
    let (st, broken) = srv.send(Method::POST, path, Some(refresh)).await;
    assert_eq!(st, StatusCode::CONFLICT, "{broken}");
    assert_eq!(broken["error"]["code"], "remote_registry_hosts_unreadable");
    let message = broken["error"]["message"].as_str().expect("message");
    assert!(message.contains("settings.json"), "{message}");
    assert!(!message.contains("Save the list again"), "{message}");
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    registry.abort();
    srv.shutdown();
}
