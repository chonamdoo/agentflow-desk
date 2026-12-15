#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-g16-{label}-{}-{seq}-{nanos}",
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
    srv_task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    async fn start(label: &str, prepare_data_dir: impl FnOnce(&Path)) -> Self {
        let root_dir = temp_dir(label);
        let data_dir = root_dir.join("data");
        let lock_dir = root_dir.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        prepare_data_dir(&data_dir);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.7.14-g16".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            instance_id: format!("inst-g16-{label}"),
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
        let srv_task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });

        Self {
            port,
            data_dir,
            root_dir,
            state,
            srv_task,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = match json_body {
            Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
            None => bytes::Bytes::new(),
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"));
        if json_body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder.body(Full::new(bytes)).expect("req");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes()
            .to_vec();
        let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    fn shutdown(self) {
        self.srv_task.abort();
        self.state.release_lock();
        let _ = fs::remove_dir_all(&self.root_dir);
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn assert_secret_absent_outside_secrets_json(dir: &Path, secret: &[u8]) {
    let entries = fs::read_dir(dir).expect("read_dir");
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            assert_secret_absent_outside_secrets_json(&path, secret);
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some("secrets.json") {
            continue;
        }
        let raw = fs::read(&path).expect("read file for leak check");
        assert!(
            !contains_subslice(&raw, secret),
            "secret leaked into {}",
            path.display()
        );
    }
}

#[tokio::test]
async fn post_provider_account_api_key_persists_secret_0600_and_returns_ready() {
    let srv = TestServer::start("ready", |_| {}).await;
    let synthetic_key = "sk-test-g16-synthetic-secret-001";

    let (status, created) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "claude",
                "label": "API Key Test",
                "authMode": "api_key",
                "apiKey": synthetic_key,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["status"]["authState"], "ready");
    assert!(!created.to_string().contains(synthetic_key));

    let vault_ref = created["account"]["vaultSecretRef"]
        .as_str()
        .expect("vaultSecretRef");
    assert!(vault_ref.starts_with("vault:provider_account_"));
    let secret_key = vault_ref.strip_prefix("vault:").expect("vault prefix");

    let (list_status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_status, StatusCode::OK);
    assert!(!listed.to_string().contains(synthetic_key));
    let accounts = listed["accounts"].as_array().expect("accounts array");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["status"]["authState"], "ready");

    let (secrets_status, secrets_resp) = srv.send("GET", "/api/secrets", None).await;
    assert_eq!(secrets_status, StatusCode::OK);
    assert!(!secrets_resp.to_string().contains(synthetic_key));
    let secret_entries = secrets_resp["secrets"].as_array().expect("secrets array");
    assert!(secret_entries.iter().any(|item| {
        item["key"].as_str() == Some(secret_key) && item["configured"].as_bool() == Some(true)
    }));

    let secrets_path = srv.data_dir.join("secrets.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&secrets_path)
            .expect("secrets.json metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let raw_secrets = fs::read_to_string(&secrets_path).expect("read secrets.json");
    let map: BTreeMap<String, String> =
        serde_json::from_str(&raw_secrets).expect("parse secrets.json");
    assert_eq!(map.get(secret_key).map(String::as_str), Some(synthetic_key));

    assert_secret_absent_outside_secrets_json(&srv.data_dir, synthetic_key.as_bytes());

    srv.shutdown();
}

#[tokio::test]
async fn post_provider_account_api_key_rolls_back_db_when_secret_write_fails() {
    let srv = TestServer::start("rollback", |data_dir| {
        fs::create_dir_all(data_dir.join("secrets.json")).expect("create blocking secrets dir");
    })
    .await;
    let synthetic_key = "sk-test-g16-rollback-secret-002";

    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "claude",
                "label": "Rollback Test",
                "authMode": "api_key",
                "apiKey": synthetic_key,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(resp["error"]["code"], "write_failed");
    assert!(!resp.to_string().contains(synthetic_key));

    let (list_status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_status, StatusCode::OK);
    let accounts = listed["accounts"].as_array().expect("accounts array");
    assert!(accounts.is_empty());

    srv.shutdown();
}

#[tokio::test]
async fn post_provider_account_api_key_writes_no_orphan_secret_when_db_creation_fails() {
    let srv = TestServer::start("no-orphan", |_| {}).await;
    let orphan_key = "sk-test-g16-orphan-secret-003";

    let (bad_status, bad_resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "",
                "label": "Invalid Provider",
                "authMode": "api_key",
                "apiKey": orphan_key,
            })),
        )
        .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);
    assert!(!bad_resp.to_string().contains(orphan_key));
    assert!(!srv.data_dir.join("secrets.json").exists());

    let original_key = "sk-test-g16-original-003";
    let (ok_status, _) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "dup-acc",
                "providerKind": "claude",
                "label": "Original Account",
                "authMode": "api_key",
                "apiKey": original_key,
            })),
        )
        .await;
    assert_eq!(ok_status, StatusCode::CREATED);

    let overwrite_key = "sk-test-g16-overwrite-003";
    let (dup_status, dup_resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "dup-acc",
                "providerKind": "claude",
                "label": "Duplicate Account",
                "authMode": "api_key",
                "apiKey": overwrite_key,
            })),
        )
        .await;
    assert!(!dup_status.is_success());
    assert!(!dup_resp.to_string().contains(overwrite_key));

    let raw_secrets =
        fs::read_to_string(srv.data_dir.join("secrets.json")).expect("read secrets.json");
    let map: BTreeMap<String, String> =
        serde_json::from_str(&raw_secrets).expect("parse secrets.json");
    assert_eq!(
        map.get("provider_account_dup-acc").map(String::as_str),
        Some(original_key)
    );
    assert!(!raw_secrets.contains(overwrite_key));

    srv.shutdown();
}

#[tokio::test]
async fn post_provider_account_api_key_whitespace_keeps_missing_key_without_storing_secret() {
    let srv = TestServer::start("whitespace", |_| {}).await;

    let (status, created) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "claude",
                "label": "Whitespace Key",
                "authMode": "api_key",
                "apiKey": "   ",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["status"]["authState"], "missing_key");
    assert!(!srv.data_dir.join("secrets.json").exists());

    srv.shutdown();
}

#[tokio::test]
async fn patch_provider_account_api_key_rotates_secret_and_transitions_to_ready() {
    let srv = TestServer::start("patch-rotate", |_| {}).await;

    let (create_status, created) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "claude",
                "label": "Missing Initially",
                "authMode": "api_key",
            })),
        )
        .await;
    assert_eq!(create_status, StatusCode::CREATED);
    assert_eq!(created["status"]["authState"], "missing_key");
    let acc_id = created["account"]["id"].as_str().expect("account id");
    let vault_ref = created["account"]["vaultSecretRef"]
        .as_str()
        .expect("vaultSecretRef");
    let secret_key = vault_ref.strip_prefix("vault:").expect("vault prefix");

    let rotated_key = "sk-test-g16-rotated-secret-005";
    let (patch_status, patched) = srv
        .send(
            "PATCH",
            &format!("/api/provider-accounts/{acc_id}"),
            Some(&json!({
                "apiKey": rotated_key,
            })),
        )
        .await;
    assert_eq!(patch_status, StatusCode::OK);
    assert_eq!(patched["status"]["authState"], "ready");
    assert!(!patched.to_string().contains(rotated_key));

    let secrets_path = srv.data_dir.join("secrets.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&secrets_path)
            .expect("secrets.json metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let raw_secrets = fs::read_to_string(&secrets_path).expect("read secrets.json");
    let map: BTreeMap<String, String> =
        serde_json::from_str(&raw_secrets).expect("parse secrets.json");
    assert_eq!(map.get(secret_key).map(String::as_str), Some(rotated_key));
    assert_secret_absent_outside_secrets_json(&srv.data_dir, rotated_key.as_bytes());

    srv.shutdown();
}

#[tokio::test]
async fn post_provider_account_api_key_rejects_invalid_vault_secret_ref() {
    let srv = TestServer::start("invalid-ref", |_| {}).await;
    let synthetic_key = "sk-test-g16-invalid-ref-006";

    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "claude",
                "label": "Invalid Vault Ref",
                "authMode": "api_key",
                "vaultSecretRef": "vault:../escape",
                "apiKey": synthetic_key,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(resp["error"]["code"], "invalid_secret_key");
    assert!(!resp.to_string().contains(synthetic_key));
    assert!(!srv.data_dir.join("secrets.json").exists());

    let (list_status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_status, StatusCode::OK);
    let accounts = listed["accounts"].as_array().expect("accounts array");
    assert!(accounts.is_empty());

    srv.shutdown();
}

#[tokio::test]
async fn post_provider_account_api_key_rejects_invalid_vault_secret_ref_without_api_key() {
    let srv = TestServer::start("invalid-ref-no-key", |_| {}).await;

    for bad_ref in ["vault:../escape", "vault:"] {
        let (status, resp) = srv
            .send(
                "POST",
                "/api/provider-accounts",
                Some(&json!({
                    "providerKind": "claude",
                    "label": "Invalid Vault Ref No Key",
                    "authMode": "api_key",
                    "vaultSecretRef": bad_ref,
                })),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "bad_ref={bad_ref}: {resp}");
        assert_eq!(resp["error"]["code"], "invalid_secret_key");
    }

    assert!(!srv.data_dir.join("secrets.json").exists());
    let (list_status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_status, StatusCode::OK);
    assert!(listed["accounts"].as_array().expect("accounts").is_empty());

    srv.shutdown();
}

#[tokio::test]
async fn put_secret_and_patch_api_key_reject_whitespace_only_values() {
    let srv = TestServer::start("whitespace-reject", |_| {}).await;

    for bad_val in ["   ", "\t\n ", ""] {
        let (st, resp) = srv
            .send(
                "PUT",
                "/api/secrets/ws_secret_key",
                Some(&json!({ "value": bad_val })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "resp={resp}");
        assert_eq!(resp["error"]["code"], "invalid_request");
    }
    assert!(!srv.data_dir.join("secrets.json").exists());

    let (ok_put_st, _) = srv
        .send(
            "PUT",
            "/api/secrets/ws_secret_key",
            Some(&json!({ "value": "  sk-trimmed-secret-007  " })),
        )
        .await;
    assert_eq!(ok_put_st, StatusCode::OK);

    let (create_st, _) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "acc-ws-patch",
                "providerKind": "claude",
                "label": "Original Label",
                "authMode": "api_key",
                "apiKey": "sk-valid-007",
            })),
        )
        .await;
    assert_eq!(create_st, StatusCode::CREATED);

    for bad_key in ["   ", "\n\t", ""] {
        let (st, resp) = srv
            .send(
                "PATCH",
                "/api/provider-accounts/acc-ws-patch",
                Some(&json!({
                    "apiKey": bad_key,
                    "label": "Should Not Rename",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "resp={resp}");
        assert_eq!(resp["error"]["code"], "invalid_request");
    }

    let (list_st, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_st, StatusCode::OK);
    let accounts = listed["accounts"].as_array().expect("accounts");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["account"]["label"], "Original Label");

    let raw_secrets =
        fs::read_to_string(srv.data_dir.join("secrets.json")).expect("read secrets.json");
    let map: BTreeMap<String, String> = serde_json::from_str(&raw_secrets).expect("parse secrets");
    assert_eq!(
        map.get("ws_secret_key").map(String::as_str),
        Some("sk-trimmed-secret-007")
    );
    assert_eq!(
        map.get("provider_account_acc-ws-patch").map(String::as_str),
        Some("sk-valid-007")
    );

    srv.shutdown();
}

#[tokio::test]
async fn delete_provider_account_cleans_orphan_secret_respects_shared_refs_and_skips_absent() {
    let srv = TestServer::start("delete-cleanup", |_| {}).await;
    let secrets_path = srv.data_dir.join("secrets.json");

    let (st_no_secret, _) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "acc-no-secret",
                "providerKind": "claude",
                "label": "No Secret Yet",
                "authMode": "api_key",
            })),
        )
        .await;
    assert_eq!(st_no_secret, StatusCode::CREATED);
    let (del_no_secret, _) = srv
        .send("DELETE", "/api/provider-accounts/acc-no-secret", None)
        .await;
    assert_eq!(del_no_secret, StatusCode::OK);
    assert!(!secrets_path.exists());

    let (st_unrelated, _) = srv
        .send(
            "PUT",
            "/api/secrets/unrelated_keep",
            Some(&json!({ "value": "sk-unrelated-keep" })),
        )
        .await;
    assert_eq!(st_unrelated, StatusCode::OK);

    #[cfg(unix)]
    let inode_before_absent_delete = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&secrets_path).expect("meta").ino()
    };

    let (st_missing_key, _) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "acc-missing-key",
                "providerKind": "claude",
                "label": "Missing Key",
                "authMode": "api_key",
            })),
        )
        .await;
    assert_eq!(st_missing_key, StatusCode::CREATED);
    let (del_missing_key, _) = srv
        .send("DELETE", "/api/provider-accounts/acc-missing-key", None)
        .await;
    assert_eq!(del_missing_key, StatusCode::OK);

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let inode_after_absent_delete = fs::metadata(&secrets_path).expect("meta").ino();
        assert_eq!(inode_after_absent_delete, inode_before_absent_delete);
    }

    for id in ["acc-shared-a", "acc-shared-b"] {
        let (st, _) = srv
            .send(
                "POST",
                "/api/provider-accounts",
                Some(&json!({
                    "id": id,
                    "providerKind": "claude",
                    "label": id,
                    "authMode": "api_key",
                    "vaultSecretRef": "vault:shared_ref_key",
                    "apiKey": "sk-shared-008",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED);
    }

    let (del_a, _) = srv
        .send("DELETE", "/api/provider-accounts/acc-shared-a", None)
        .await;
    assert_eq!(del_a, StatusCode::OK);
    let map_after_a: BTreeMap<String, String> =
        serde_json::from_str(&fs::read_to_string(&secrets_path).expect("read")).expect("parse");
    assert_eq!(
        map_after_a.get("shared_ref_key").map(String::as_str),
        Some("sk-shared-008")
    );

    let (del_b, _) = srv
        .send("DELETE", "/api/provider-accounts/acc-shared-b", None)
        .await;
    assert_eq!(del_b, StatusCode::OK);
    let map_after_b: BTreeMap<String, String> =
        serde_json::from_str(&fs::read_to_string(&secrets_path).expect("read")).expect("parse");
    assert!(!map_after_b.contains_key("shared_ref_key"));
    assert_eq!(
        map_after_b.get("unrelated_keep").map(String::as_str),
        Some("sk-unrelated-keep")
    );

    srv.shutdown();
}

async fn setup_open_channel_bound_api_key_account(
    srv: &TestServer,
    account_id: &str,
    api_key: Option<&str>,
) {
    let mut acc_payload = json!({
        "id": account_id,
        "providerKind": "codex",
        "label": "Open Channel Bound API Key",
        "authMode": "api_key",
    });
    if let Some(key) = api_key {
        acc_payload["apiKey"] = json!(key);
    }
    let (st_acc, body_acc) = srv
        .send("POST", "/api/provider-accounts", Some(&acc_payload))
        .await;
    assert_eq!(st_acc, StatusCode::CREATED, "acc={body_acc}");

    let conn_id = format!("conn-{account_id}");
    let (st_conn, body_conn) = srv
        .send(
            "POST",
            "/api/connectors",
            Some(&json!({ "id": conn_id, "kind": "slack", "label": "Slack" })),
        )
        .await;
    assert_eq!(st_conn, StatusCode::CREATED, "conn={body_conn}");

    let binding_id = format!("bind-{account_id}");
    let vault_ref = format!("vault:provider_account_{account_id}");
    let (st_bind, body_bind) = srv
        .send(
            "PUT",
            &format!("/api/bots/provider-bindings/{binding_id}"),
            Some(&json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": vault_ref,
                "accountId": account_id,
            })),
        )
        .await;
    assert_eq!(st_bind, StatusCode::OK, "bind={body_bind}");

    let bot_id = format!("bot-{account_id}");
    let (st_bot, body_bot) = srv
        .send(
            "POST",
            "/api/bots",
            Some(&json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "bindingId": binding_id,
                "agentHarness": "codex",
                "accountId": account_id,
                "subagentConfig": { "mode": "off" },
            })),
        )
        .await;
    assert_eq!(st_bot, StatusCode::CREATED, "bot={body_bot}");

    let (st_cb, body_cb) = srv
        .send(
            "PUT",
            &format!("/api/connectors/bots/{bot_id}/bindings/{conn_id}"),
            Some(&json!({ "mode": "owner_chat", "ownerOnlyChat": false })),
        )
        .await;
    assert_eq!(st_cb, StatusCode::OK, "channel binding={body_cb}");
}

#[tokio::test]
async fn delete_provider_account_failed_delete_preserves_secret() {
    let srv = TestServer::start("failed-delete-preserve", |_| {}).await;
    let bound_key = "sk-test-g16-bound-preserve-009";
    let (st_acc, body_acc) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "acc-bound-del",
                "providerKind": "codex",
                "label": "Open Channel Bound API Key",
                "authMode": "api_key",
                "apiKey": bound_key,
            })),
        )
        .await;
    assert_eq!(st_acc, StatusCode::CREATED, "acc={body_acc}");

    let (st_conn, body_conn) = srv
        .send(
            "POST",
            "/api/connectors",
            Some(&json!({ "id": "conn-del-test", "kind": "slack", "label": "Slack" })),
        )
        .await;
    assert_eq!(st_conn, StatusCode::CREATED, "conn={body_conn}");

    let (st_bot, body_bot) = srv
        .send(
            "POST",
            "/api/bots",
            Some(&json!({
                "botId": "bot-bound-del",
                "slug": "bot-bound-del",
                "displayName": "bot-bound-del",
                "agentHarness": "codex",
                "accountId": "acc-bound-del",
                "subagentConfig": { "mode": "off" },
            })),
        )
        .await;
    assert_eq!(st_bot, StatusCode::CREATED, "bot={body_bot}");

    let (st_cb, body_cb) = srv
        .send(
            "PUT",
            "/api/connectors/bots/bot-bound-del/bindings/conn-del-test",
            Some(&json!({ "mode": "owner_chat", "ownerOnlyChat": false })),
        )
        .await;
    assert_eq!(st_cb, StatusCode::OK, "channel binding={body_cb}");

    let (del_st, del_body) = srv
        .send("DELETE", "/api/provider-accounts/acc-bound-del", None)
        .await;
    assert_eq!(del_st, StatusCode::FORBIDDEN, "del={del_body}");
    assert_eq!(
        del_body["error"]["code"],
        "subscription_owner_only_required"
    );

    let raw_secrets =
        fs::read_to_string(srv.data_dir.join("secrets.json")).expect("read secrets.json");
    let map: BTreeMap<String, String> = serde_json::from_str(&raw_secrets).expect("parse secrets");
    assert_eq!(
        map.get("provider_account_acc-bound-del")
            .map(String::as_str),
        Some(bound_key)
    );

    srv.shutdown();
}

#[tokio::test]
async fn patch_provider_account_db_failure_rolls_back_secret_in_store() {
    let srv = TestServer::start("patch-db-fail-rollback", |_| {}).await;
    let orig_key = "sk-test-g16-orig-bound-010";
    setup_open_channel_bound_api_key_account(&srv, "acc-bound-patch", Some(orig_key)).await;

    let rotated_key = "sk-test-g16-rotated-rollback-010";
    let (patch_st, patch_body) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/acc-bound-patch",
            Some(&json!({
                "enabled": false,
                "apiKey": rotated_key,
            })),
        )
        .await;
    assert_eq!(patch_st, StatusCode::FORBIDDEN, "patch={patch_body}");
    assert_eq!(
        patch_body["error"]["code"],
        "subscription_owner_only_required"
    );
    assert!(!patch_body.to_string().contains(rotated_key));

    let secrets_path = srv.data_dir.join("secrets.json");
    let map_after: BTreeMap<String, String> =
        serde_json::from_str(&fs::read_to_string(&secrets_path).expect("read")).expect("parse");
    assert_eq!(
        map_after
            .get("provider_account_acc-bound-patch")
            .map(String::as_str),
        Some(orig_key)
    );

    setup_open_channel_bound_api_key_account(&srv, "acc-bound-empty", None).await;
    let added_key = "sk-test-g16-added-rollback-010";
    let (patch_empty_st, patch_empty_body) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/acc-bound-empty",
            Some(&json!({
                "enabled": false,
                "apiKey": added_key,
            })),
        )
        .await;
    assert_eq!(
        patch_empty_st,
        StatusCode::FORBIDDEN,
        "patch_empty={patch_empty_body}"
    );
    assert_eq!(
        patch_empty_body["error"]["code"],
        "subscription_owner_only_required"
    );

    let map_after_empty: BTreeMap<String, String> =
        serde_json::from_str(&fs::read_to_string(&secrets_path).expect("read")).expect("parse");
    assert!(!map_after_empty.contains_key("provider_account_acc-bound-empty"));
    assert_eq!(
        map_after_empty
            .get("provider_account_acc-bound-patch")
            .map(String::as_str),
        Some(orig_key)
    );

    srv.shutdown();
}

#[tokio::test]
async fn malformed_secrets_json_fails_closed_without_overwriting_and_rolls_back_db() {
    let srv = TestServer::start("malformed-secrets", |_| {}).await;
    let (create_st, _) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "acc-existing-before-corrupt",
                "providerKind": "claude",
                "label": "Existing Account",
                "authMode": "api_key",
            })),
        )
        .await;
    assert_eq!(create_st, StatusCode::CREATED);

    let secrets_path = srv.data_dir.join("secrets.json");
    let malformed_bytes = br#"{"existing_other_key":"sk-keep-me-intact", malformed"#;
    fs::write(&secrets_path, malformed_bytes).expect("write malformed secrets.json");

    let new_secret = "sk-test-g16-malformed-post-011";
    let (post_st, post_body) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": "acc-should-rollback",
                "providerKind": "claude",
                "label": "Should Rollback",
                "authMode": "api_key",
                "apiKey": new_secret,
            })),
        )
        .await;
    assert_eq!(post_st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(post_body["error"]["code"], "write_failed");
    assert!(!post_body.to_string().contains(new_secret));
    assert_eq!(fs::read(&secrets_path).expect("read"), malformed_bytes);

    let (list_st, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_st, StatusCode::OK);
    let accounts = listed["accounts"].as_array().expect("accounts");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["id"], "acc-existing-before-corrupt");

    let patch_secret = "sk-test-g16-malformed-patch-011";
    let (patch_st, patch_body) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/acc-existing-before-corrupt",
            Some(&json!({
                "label": "Should Not Apply",
                "apiKey": patch_secret,
            })),
        )
        .await;
    assert_eq!(patch_st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(patch_body["error"]["code"], "write_failed");
    assert!(!patch_body.to_string().contains(patch_secret));
    assert_eq!(fs::read(&secrets_path).expect("read"), malformed_bytes);

    let (list_st_2, listed_2) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(list_st_2, StatusCode::OK);
    assert_eq!(
        listed_2["accounts"][0]["account"]["label"],
        "Existing Account"
    );

    let (put_st, put_body) = srv
        .send(
            "PUT",
            "/api/secrets/another_key",
            Some(&json!({ "value": "sk-test-g16-malformed-put-011" })),
        )
        .await;
    assert_eq!(put_st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(put_body["error"]["code"], "write_failed");
    assert_eq!(fs::read(&secrets_path).expect("read"), malformed_bytes);

    let (del_st, del_body) = srv
        .send("DELETE", "/api/secrets/existing_other_key", None)
        .await;
    assert_eq!(del_st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(del_body["error"]["code"], "write_failed");
    assert_eq!(fs::read(&secrets_path).expect("read"), malformed_bytes);

    srv.shutdown();
}

const DIRECT_API_KINDS: [(&str, &str); 3] = [
    ("anthropic-messages", "providers.anthropic_messages"),
    (" OpenAI-Responses ", "providers.openai_responses"),
    (
        "google-generate-content",
        "providers.google_generate_content",
    ),
];

fn secrets_snapshot(data_dir: &Path) -> Option<Vec<u8>> {
    fs::read(data_dir.join("secrets.json")).ok()
}

async fn account_rows(srv: &TestServer) -> Vec<Value> {
    let (status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["accounts"]
        .as_array()
        .expect("accounts array")
        .iter()
        .map(|row| row["account"].clone())
        .collect()
}

#[tokio::test]
async fn post_provider_account_for_direct_api_kind_is_closed_without_writes() {
    let srv = TestServer::start("direct-post", |_| {}).await;
    let before = account_rows(&srv).await;
    let secrets_before = secrets_snapshot(&srv.data_dir);
    for (kind, capability) in DIRECT_API_KINDS {
        for auth_mode in ["api_key", "subscription_cli"] {
            let (status, resp) = srv
                .send(
                    "POST",
                    "/api/provider-accounts",
                    Some(&json!({
                        "providerKind": kind,
                        "label": "Direct API",
                        "authMode": auth_mode,
                        "apiKey": "sk-test-direct-api-closed-003",
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{kind}: {resp}");
            assert_eq!(resp["error"]["code"], "capability_unavailable", "{resp}");
            assert_eq!(resp["error"]["capability"], capability, "{resp}");
            assert_eq!(resp["error"]["reason"], "disabled", "{resp}");
            assert!(!resp.to_string().contains("sk-test-direct-api-closed-003"));
        }
    }
    assert_eq!(secrets_snapshot(&srv.data_dir), secrets_before);
    assert_eq!(account_rows(&srv).await, before);
    let (status, created) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({"providerKind": "claude", "label": "Still works"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    srv.shutdown();
}

#[tokio::test]
async fn patch_provider_account_body_kind_of_direct_api_is_closed_before_any_write() {
    let srv = TestServer::start("direct-patch-body", |_| {}).await;
    let (status, created) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({"providerKind": "claude", "label": "Plain", "authMode": "api_key", "apiKey": "sk-test-direct-api-patch-004"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["account"]["id"].as_str().expect("id").to_string();
    let before = account_rows(&srv).await;
    let secrets_before = secrets_snapshot(&srv.data_dir);
    for (kind, capability) in DIRECT_API_KINDS {
        let (status, resp) = srv
            .send(
                "PATCH",
                &format!("/api/provider-accounts/{id}"),
                Some(&json!({"providerKind": kind, "label": "Moved", "apiKey": "sk-test-direct-api-patch-005"})),
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{kind}: {resp}");
        assert_eq!(resp["error"]["capability"], capability, "{resp}");
    }
    assert_eq!(secrets_snapshot(&srv.data_dir), secrets_before);
    assert_eq!(account_rows(&srv).await, before);
    srv.shutdown();
}

#[tokio::test]
async fn patch_missing_provider_account_is_not_found_without_writes() {
    let srv = TestServer::start("patch-missing", |_| {}).await;
    let secrets_before = secrets_snapshot(&srv.data_dir);
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/no-such-account",
            Some(&json!({"label": "x", "apiKey": "sk-test-missing-006"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{resp}");
    assert_eq!(
        resp["error"]["code"], "provider_account_not_found",
        "{resp}"
    );
    assert_eq!(secrets_snapshot(&srv.data_dir), secrets_before);
    srv.shutdown();
}

#[tokio::test]
async fn patch_missing_provider_account_with_blank_api_key_is_not_found() {
    let srv = TestServer::start("patch-missing-blank", |_| {}).await;
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/no-such-account",
            Some(&json!({"apiKey": "   "})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{resp}");
    assert_eq!(
        resp["error"]["code"], "provider_account_not_found",
        "{resp}"
    );
    srv.shutdown();
}
