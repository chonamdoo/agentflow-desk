#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use af_desk_server::vault::VAULT_FILE_NAME;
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
            version: "0.7.15-mcp-p1".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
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
    assert!(!installed.to_string().contains("synthetic-slack-tok-001"));
    assert_eq!(
        installed["install"]["vaultRefs"]["SLACK_BOT_TOKEN"],
        "vault:mcp.slack-team.SLACK_BOT_TOKEN"
    );
    assert!(
        !srv.data_dir.join(VAULT_FILE_NAME).exists(),
        "memory-only default must not create vault.enc.json"
    );
    assert_eq!(
        srv.state
            .vault
            .get_secret("mcp.slack-team.SLACK_BOT_TOKEN")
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
            .get_secret("mcp.local-stdio-probe.MCP_TEST_SECRET")
            .is_none()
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
