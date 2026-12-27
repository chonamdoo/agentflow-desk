#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use af_vault::keychain_file::KeychainOnlyFile;
use af_vault::keystore::{InMemoryKeyStore, KeyStoreError};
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
    keystore: Arc<InMemoryKeyStore>,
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
            enable_ssh_attach: false,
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
        let keystore = Arc::new(InMemoryKeyStore::new());
        state
            .batch2_state
            .set_test_direct_api_keystore(keystore.clone());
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
            keystore,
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

const DIRECT_KEY_A: &str = "sk-test-direct-file-key-a-7301";
const DIRECT_KEY_B: &str = "sk-test-direct-file-key-b-7302";

fn key_file_of(srv: &TestServer) -> KeychainOnlyFile {
    KeychainOnlyFile::new(&srv.data_dir, srv.keystore.clone())
}

fn db_of(srv: &TestServer) -> DeskDb {
    DeskDb::open(
        &srv.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

fn generation(srv: &TestServer, id: &str) -> i64 {
    db_of(srv)
        .provider_account_key_generation(id)
        .expect("generation")
}

fn stored_key(srv: &TestServer, id: &str) -> Option<String> {
    key_file_of(srv)
        .get(&format!("provider.{id}.apiKey"))
        .expect("read key file")
        .map(|entry| entry.value.to_string())
}

fn assert_key_is_plaintext_nowhere(srv: &TestServer, key: &str) {
    assert_secret_absent_outside_secrets_json(&srv.data_dir, key.as_bytes());
    if let Some(raw) = secrets_snapshot(&srv.data_dir) {
        assert!(!contains_subslice(&raw, key.as_bytes()));
    }
}

fn direct_body(kind: &str, id: Option<&str>, key: &str) -> Value {
    let mut body = json!({
        "providerKind": kind,
        "label": "Direct API",
        "authMode": "api_key",
        "apiKey": key,
    });
    if let Some(id) = id {
        body["id"] = json!(id);
    }
    body
}

async fn create_direct(srv: &TestServer, id: &str, key: &str) -> (StatusCode, Value) {
    srv.send(
        "POST",
        "/api/provider-accounts",
        Some(&direct_body("openai-responses", Some(id), key)),
    )
    .await
}

async fn listed_auth_state(srv: &TestServer, id: &str) -> String {
    let (status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|row| row["account"]["id"] == id)
        .expect("listed account")["status"]["authState"]
        .as_str()
        .expect("authState")
        .to_string()
}

#[tokio::test]
async fn owner_creates_direct_api_account_with_key_file_entry_and_generation_one() {
    let srv = TestServer::start("direct-create", |_| {}).await;
    let secrets_before = secrets_snapshot(&srv.data_dir);
    for (index, (kind, _)) in DIRECT_API_KINDS.iter().enumerate() {
        let id = format!("direct-{index}");
        let (status, resp) = srv
            .send(
                "POST",
                "/api/provider-accounts",
                Some(&direct_body(kind, Some(&id), DIRECT_KEY_A)),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {resp}");
        assert_eq!(resp["account"]["id"], id, "{resp}");
        assert_eq!(
            resp["account"]["vaultSecretRef"],
            format!("vault:provider.{id}.apiKey"),
            "{resp}"
        );
        assert_eq!(resp["status"]["authState"], "ready", "{resp}");
        assert!(!resp.to_string().contains(DIRECT_KEY_A));
        assert!(resp["account"].get("keyGeneration").is_none(), "{resp}");
        assert_eq!(stored_key(&srv, &id).as_deref(), Some(DIRECT_KEY_A));
        assert_eq!(generation(&srv, &id), 1);
        assert_eq!(listed_auth_state(&srv, &id).await, "ready");
    }
    assert_eq!(
        key_file_of(&srv)
            .registrations()
            .expect("registrations")
            .len(),
        3
    );
    assert_eq!(secrets_snapshot(&srv.data_dir), secrets_before);
    assert_key_is_plaintext_nowhere(&srv, DIRECT_KEY_A);
    let (status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(!listed.to_string().contains(DIRECT_KEY_A));
    srv.shutdown();
}

#[tokio::test]
async fn owner_creates_direct_api_account_with_server_generated_id() {
    let srv = TestServer::start("direct-create-uuid", |_| {}).await;
    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&direct_body("anthropic-messages", None, DIRECT_KEY_A)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let id = resp["account"]["id"].as_str().expect("id");
    assert!(id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    assert_eq!(
        key_file_of(&srv)
            .registrations()
            .expect("registrations")
            .into_keys()
            .collect::<Vec<_>>(),
        vec![format!("provider.{id}.apiKey")]
    );
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_account_create_rejects_bad_input_without_writes() {
    let srv = TestServer::start("direct-create-invalid", |_| {}).await;
    let before = account_rows(&srv).await;
    let cases = [
        direct_body("anthropic-messages", Some("Upper"), DIRECT_KEY_A),
        direct_body("anthropic-messages", Some("-lead"), DIRECT_KEY_A),
        direct_body("anthropic-messages", Some("has_underscore"), DIRECT_KEY_A),
        direct_body("anthropic-messages", Some("has.dot"), DIRECT_KEY_A),
        direct_body("anthropic-messages", Some("../escape"), DIRECT_KEY_A),
        direct_body("anthropic-messages", Some(&"a".repeat(64)), DIRECT_KEY_A),
        direct_body("anthropic-messages", Some(""), DIRECT_KEY_A),
        json!({"providerKind": "openai-responses", "id": 7, "authMode": "api_key", "apiKey": DIRECT_KEY_A}),
        json!({"providerKind": "openai-responses", "authMode": "api_key"}),
        json!({"providerKind": "openai-responses", "authMode": "api_key", "apiKey": "   "}),
        json!({"providerKind": "openai-responses", "authMode": "subscription_cli", "apiKey": DIRECT_KEY_A}),
        json!({"providerKind": "openai-responses", "apiKey": DIRECT_KEY_A}),
        json!({"providerKind": "openai-responses", "authMode": "api_key", "apiKey": DIRECT_KEY_A, "vaultSecretRef": "vault:other"}),
        json!({"providerKind": "openai-responses", "authMode": "api_key", "apiKey": DIRECT_KEY_A, "endpointUrl": "https://example.test"}),
    ];
    for body in cases {
        let (status, resp) = srv
            .send("POST", "/api/provider-accounts", Some(&body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {resp}");
        assert_eq!(resp["error"]["code"], "invalid_request", "{resp}");
        assert!(!resp.to_string().contains(DIRECT_KEY_A));
    }
    assert_eq!(account_rows(&srv).await, before);
    assert!(!srv.data_dir.join("direct-api-keys.vault").exists());
    let boundary = "a".repeat(63);
    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&direct_body(
                "google-generate-content",
                Some(&boundary),
                DIRECT_KEY_A,
            )),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_account_create_with_existing_id_keeps_existing_key() {
    let srv = TestServer::start("direct-create-dup", |_| {}).await;
    let (status, resp) = create_direct(&srv, "dup", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let (status, resp) = create_direct(&srv, "dup", DIRECT_KEY_B).await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "provider_account_exists", "{resp}");
    assert_eq!(stored_key(&srv, "dup").as_deref(), Some(DIRECT_KEY_A));
    assert_eq!(generation(&srv, "dup"), 1);
    srv.shutdown();
}

#[tokio::test]
async fn owner_rotates_direct_api_key_bumps_generation_and_replaces_the_value() {
    let srv = TestServer::start("direct-rotate", |_| {}).await;
    let (status, resp) = create_direct(&srv, "rot", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/rot",
            Some(&json!({"label": "Renamed", "enabled": false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(generation(&srv, "rot"), 1);
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/rot",
            Some(&json!({"apiKey": DIRECT_KEY_B})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"]["authState"], "ready", "{resp}");
    assert!(!resp.to_string().contains(DIRECT_KEY_B));
    assert_eq!(stored_key(&srv, "rot").as_deref(), Some(DIRECT_KEY_B));
    assert_eq!(generation(&srv, "rot"), 2);
    assert_key_is_plaintext_nowhere(&srv, DIRECT_KEY_A);
    assert_key_is_plaintext_nowhere(&srv, DIRECT_KEY_B);
    srv.shutdown();
}

#[tokio::test]
async fn owner_deletes_direct_api_account_and_key_generation_survives_reregistration() {
    let srv = TestServer::start("direct-delete", |_| {}).await;
    let (status, resp) = create_direct(&srv, "gone", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let (status, resp) = srv
        .send("DELETE", "/api/provider-accounts/gone", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert!(db_of(&srv).get_provider_account("gone").is_err());
    assert_eq!(stored_key(&srv, "gone"), None);
    assert_eq!(generation(&srv, "gone"), 2);
    let (status, resp) = create_direct(&srv, "gone", DIRECT_KEY_B).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    assert_eq!(generation(&srv, "gone"), 3);
    let (status, resp) = srv
        .send("DELETE", "/api/provider-accounts/missing", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{resp}");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_keys_survive_a_new_key_file_handle() {
    let srv = TestServer::start("direct-restart", |_| {}).await;
    let (status, resp) = create_direct(&srv, "persist", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let reopened = KeychainOnlyFile::new(&srv.data_dir, srv.keystore.clone());
    assert_eq!(
        reopened
            .get("provider.persist.apiKey")
            .expect("read")
            .expect("entry")
            .value
            .as_str(),
        DIRECT_KEY_A
    );
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_patch_accepts_only_known_fields_and_the_stored_kind() {
    let srv = TestServer::start("direct-patch-fields", |_| {}).await;
    let (status, resp) = create_direct(&srv, "fields", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let bad_bodies = [
        json!({"vaultSecretRef": "vault:other"}),
        json!({"endpointUrl": "https://example.test"}),
        json!({"authMode": "none"}),
        json!({"providerKind": "claude", "apiKey": DIRECT_KEY_B}),
        json!({"providerKind": 123, "apiKey": DIRECT_KEY_B}),
        json!({"providerKind": null, "apiKey": DIRECT_KEY_B}),
        json!({"providerKind": "anthropic-messages", "apiKey": DIRECT_KEY_B}),
        json!({"apiKey": "   "}),
    ];
    for body in bad_bodies {
        let (status, resp) = srv
            .send("PATCH", "/api/provider-accounts/fields", Some(&body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {resp}");
    }
    assert_eq!(stored_key(&srv, "fields").as_deref(), Some(DIRECT_KEY_A));
    assert_eq!(generation(&srv, "fields"), 1);
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/fields",
            Some(&json!({"providerKind": " OpenAI_Responses ", "label": "Same"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_status_follows_the_key_file_on_every_surface() {
    let srv = TestServer::start("direct-status", |_| {}).await;
    let (status, created) = create_direct(&srv, "state", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["status"]["authState"], "ready");
    let (status, patched) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/state",
            Some(&json!({"label": "Again"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["status"]["authState"], "ready");
    assert_eq!(listed_auth_state(&srv, "state").await, "ready");

    key_file_of(&srv)
        .remove("provider.state.apiKey")
        .expect("remove entry");
    let (status, patched) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/state",
            Some(&json!({"label": "Third"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["status"]["authState"], "missing_key");
    assert_eq!(listed_auth_state(&srv, "state").await, "missing_key");
    srv.shutdown();
}

#[tokio::test]
async fn without_a_usable_keychain_direct_api_writes_are_closed_and_change_nothing() {
    let srv = TestServer::start("direct-nokeychain", |_| {}).await;
    let (status, resp) = create_direct(&srv, "kept", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let file_before = fs::read(srv.data_dir.join("direct-api-keys.vault")).expect("key file");
    let rows_before = account_rows(&srv).await;
    srv.keystore
        .set_read_failure(Some(KeyStoreError::AccessFailed(
            "synthetic keychain failure".to_string(),
        )));

    let (status, resp) = create_direct(&srv, "blocked", DIRECT_KEY_B).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["code"], "capability_unavailable", "{resp}");
    assert_eq!(resp["error"]["reason"], "missing_dependency", "{resp}");
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/kept",
            Some(&json!({"apiKey": DIRECT_KEY_B})),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], "missing_dependency", "{resp}");
    let (status, resp) = srv
        .send("DELETE", "/api/provider-accounts/kept", None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], "missing_dependency", "{resp}");
    assert_eq!(listed_auth_state(&srv, "kept").await, "missing_key");

    assert_eq!(
        fs::read(srv.data_dir.join("direct-api-keys.vault")).expect("key file"),
        file_before
    );
    assert_eq!(account_rows(&srv).await.len(), rows_before.len());
    assert_eq!(generation(&srv, "kept"), 1);
    assert_eq!(generation(&srv, "blocked"), 0);
    srv.keystore.set_read_failure(None);
    assert_eq!(stored_key(&srv, "kept").as_deref(), Some(DIRECT_KEY_A));
    srv.shutdown();
}

#[tokio::test]
async fn unreadable_key_file_blocks_direct_api_writes_and_is_never_overwritten() {
    let srv = TestServer::start("direct-badfile", |_| {}).await;
    let (status, resp) = create_direct(&srv, "first", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let path = srv.data_dir.join("direct-api-keys.vault");
    fs::write(&path, b"{ not an envelope").expect("corrupt");
    let (status, resp) = create_direct(&srv, "second", DIRECT_KEY_B).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], "missing_dependency", "{resp}");
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/first",
            Some(&json!({"apiKey": DIRECT_KEY_B})),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(fs::read(&path).expect("read"), b"{ not an envelope");
    assert!(db_of(&srv).get_provider_account("second").is_err());
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_account_delete_blocked_by_a_binding_restores_the_key() {
    let srv = TestServer::start("direct-delete-fk", |_| {}).await;
    let (status, resp) = create_direct(&srv, "bound", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    db_of(&srv)
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter, account_id) VALUES ('bind-1', 'openai-responses', 'model-x', 'vault_ref', 'vault:provider.bound.apiKey', NULL, NULL, 'bound')",
                [],
            )?;
            Ok(())
        })
        .expect("seed binding");
    let (status, resp) = srv
        .send("DELETE", "/api/provider-accounts/bound", None)
        .await;
    assert!(!status.is_success(), "{resp}");
    assert!(db_of(&srv).get_provider_account("bound").is_ok());
    assert_eq!(stored_key(&srv, "bound").as_deref(), Some(DIRECT_KEY_A));
    assert_eq!(generation(&srv, "bound"), 1);
    srv.shutdown();
}

#[tokio::test]
async fn concurrent_direct_api_creates_with_one_id_leave_the_winners_key() {
    let srv = TestServer::start("direct-create-race", |_| {}).await;
    let keys: Vec<String> = (0..6)
        .map(|n| format!("sk-test-race-key-{n}-7303"))
        .collect();
    let results =
        futures_util::future::join_all(keys.iter().map(|key| create_direct(&srv, "race", key)))
            .await;
    let created: Vec<usize> = results
        .iter()
        .enumerate()
        .filter(|(_, (status, _))| *status == StatusCode::CREATED)
        .map(|(index, _)| index)
        .collect();
    assert_eq!(created.len(), 1, "{results:?}");
    assert!(
        results
            .iter()
            .filter(|(status, _)| *status != StatusCode::CREATED)
            .all(|(status, _)| *status == StatusCode::CONFLICT),
        "{results:?}"
    );
    assert_eq!(
        stored_key(&srv, "race").as_deref(),
        Some(keys[created[0]].as_str())
    );
    assert_eq!(generation(&srv, "race"), 1);
    srv.shutdown();
}

#[tokio::test]
async fn racing_create_and_delete_of_one_id_end_with_account_and_key_together_or_neither() {
    let srv = TestServer::start("direct-create-delete-race", |_| {}).await;
    for round in 0..8 {
        let id = format!("cd-{round}");
        let path = format!("/api/provider-accounts/{id}");
        let ((create_status, create_resp), (delete_status, delete_resp)) = tokio::join!(
            create_direct(&srv, &id, DIRECT_KEY_A),
            srv.send("DELETE", &path, None)
        );
        assert_eq!(create_status, StatusCode::CREATED, "{create_resp}");
        assert!(
            delete_status == StatusCode::OK || delete_status == StatusCode::NOT_FOUND,
            "{delete_status}: {delete_resp}"
        );
        let account_exists = db_of(&srv).get_provider_account(&id).is_ok();
        assert_eq!(
            account_exists,
            stored_key(&srv, &id).is_some(),
            "round {round}"
        );
        assert_eq!(account_exists, delete_status == StatusCode::NOT_FOUND);
        assert_eq!(generation(&srv, &id), if account_exists { 1 } else { 2 });
    }
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_labels_follow_the_web_contract_on_create_and_patch() {
    let srv = TestServer::start("direct-label", |_| {}).await;
    let long = "x".repeat(61);
    for label in [json!("   "), json!(""), json!(long), json!(7), Value::Null] {
        let mut body = direct_body("openai-responses", Some("labelled"), DIRECT_KEY_A);
        body["label"] = label.clone();
        let (status, resp) = srv
            .send("POST", "/api/provider-accounts", Some(&body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {resp}");
    }
    assert!(!srv.data_dir.join("direct-api-keys.vault").exists());
    let mut body = direct_body("openai-responses", Some("labelled"), DIRECT_KEY_A);
    body["label"] = json!(format!("  {}  ", "y".repeat(60)));
    let (status, resp) = srv
        .send("POST", "/api/provider-accounts", Some(&body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    for label in [json!("   "), json!("z".repeat(61)), json!(false)] {
        let (status, resp) = srv
            .send(
                "PATCH",
                "/api/provider-accounts/labelled",
                Some(&json!({"label": label})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {resp}");
    }
    let (_, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    let stored = listed["accounts"][0]["account"]["label"]
        .as_str()
        .expect("label");
    assert_eq!(stored.trim().chars().count(), 60);
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_status_ignores_leftover_probe_results() {
    let srv = TestServer::start("direct-probe-cache", |_| {}).await;
    fs::write(
        srv.data_dir.join("provider-account-probes.json"),
        serde_json::to_vec(&json!({
            "stale": {
                "authState": "needs_login",
                "accountEmail": "old@example.test",
                "lastCheckedAt": "2026-01-01T00:00:00.000Z"
            }
        }))
        .expect("encode"),
    )
    .expect("seed probe cache");
    let (status, created) = create_direct(&srv, "stale", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["status"]["authState"], "ready", "{created}");
    assert!(created["status"]["accountEmail"].is_null(), "{created}");
    assert_eq!(listed_auth_state(&srv, "stale").await, "ready");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_key_with_a_different_registration_is_missing_until_rekeyed() {
    let srv = TestServer::start("direct-registration", |_| {}).await;
    let (status, resp) = create_direct(&srv, "swap", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    key_file_of(&srv)
        .put(
            "provider.swap.apiKey",
            DIRECT_KEY_B,
            "registration-from-another-life",
        )
        .expect("simulate a key registered for a different account row");
    assert_eq!(listed_auth_state(&srv, "swap").await, "missing_key");
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/swap",
            Some(&json!({"label": "Still missing"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"]["authState"], "missing_key", "{resp}");
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/swap",
            Some(&json!({"apiKey": DIRECT_KEY_A})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"]["authState"], "ready", "{resp}");
    assert_eq!(listed_auth_state(&srv, "swap").await, "ready");
    srv.shutdown();
}

#[tokio::test]
async fn shared_reference_names_do_not_mix_the_two_key_stores() {
    let srv = TestServer::start("direct-shared-ref", |_| {}).await;
    let (status, plain) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "providerKind": "claude",
                "label": "Plain",
                "authMode": "api_key",
                "apiKey": "sk-test-plain-shared-7304",
                "vaultSecretRef": "vault:provider.shared.apiKey",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{plain}");
    let plain_id = plain["account"]["id"].as_str().expect("id").to_string();
    let (status, resp) = create_direct(&srv, "shared", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let (status, resp) = srv
        .send(
            "DELETE",
            &format!("/api/provider-accounts/{plain_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let secrets = secrets_snapshot(&srv.data_dir).unwrap_or_default();
    assert!(!contains_subslice(&secrets, b"sk-test-plain-shared-7304"));
    assert_eq!(stored_key(&srv, "shared").as_deref(), Some(DIRECT_KEY_A));
    srv.shutdown();
}

#[tokio::test]
async fn account_listing_never_touches_the_keychain_without_direct_accounts() {
    let srv = TestServer::start("direct-no-keychain-reads", |_| {}).await;
    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({"providerKind": "claude", "label": "Plain"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    key_file_of(&srv)
        .put(
            "provider.orphan.apiKey",
            DIRECT_KEY_A,
            "orphan-registration",
        )
        .expect("seed an entry without an account");
    let counts_before = srv.keystore.operation_counts();
    let (status, listed) = srv.send("GET", "/api/provider-accounts", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(srv.keystore.operation_counts(), counts_before);
    srv.shutdown();
}

#[tokio::test]
async fn dropping_the_connection_mid_delete_still_restores_the_key_after_a_db_failure() {
    let srv = TestServer::start("direct-cancel", |_| {}).await;
    let (status, resp) = create_direct(&srv, "dropped", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    db_of(&srv)
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter, account_id) VALUES ('bind-drop', 'openai-responses', 'model-x', 'vault_ref', 'vault:provider.dropped.apiKey', NULL, NULL, 'dropped')",
                [],
            )?;
            Ok(())
        })
        .expect("seed binding");
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let blocker_db = db_of(&srv);
    let blocker = std::thread::spawn(move || {
        blocker_db
            .with_conn(|conn| {
                conn.execute_batch("BEGIN IMMEDIATE")?;
                let _ = held_tx.send(());
                let _ = release_rx.recv();
                conn.execute_batch("ROLLBACK")?;
                Ok(())
            })
            .expect("hold write lock");
    });
    held_rx.recv().expect("write lock held");
    {
        let request = srv.send("DELETE", "/api/provider-accounts/dropped", None);
        tokio::pin!(request);
        let mut key_removed = false;
        for _ in 0..100 {
            tokio::select! {
                _ = &mut request => panic!("the request must still be waiting on the database"),
                _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
            }
            if stored_key(&srv, "dropped").is_none() {
                key_removed = true;
                break;
            }
        }
        assert!(
            key_removed,
            "the key must be removed before the client leaves"
        );
    }
    release_tx.send(()).expect("release write lock");
    blocker.join().expect("blocker thread");
    let mut restored = false;
    for _ in 0..100 {
        if stored_key(&srv, "dropped").as_deref() == Some(DIRECT_KEY_A) {
            restored = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(restored, "key must be restored even though the client left");
    assert!(db_of(&srv).get_provider_account("dropped").is_ok());
    assert_eq!(generation(&srv, "dropped"), 1);
    srv.shutdown();
}

#[tokio::test]
async fn deleting_without_a_key_file_still_needs_a_usable_keychain() {
    let srv = TestServer::start("direct-delete-nofile", |_| {}).await;
    let (status, resp) = create_direct(&srv, "nofile", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    fs::remove_file(srv.data_dir.join("direct-api-keys.vault")).expect("drop key file");
    srv.keystore
        .set_read_failure(Some(KeyStoreError::AccessFailed(
            "synthetic keychain failure".to_string(),
        )));
    let (status, resp) = srv
        .send("DELETE", "/api/provider-accounts/nofile", None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], "missing_dependency", "{resp}");
    assert!(db_of(&srv).get_provider_account("nofile").is_ok());
    assert_eq!(generation(&srv, "nofile"), 1);
    srv.keystore.set_read_failure(None);
    let (status, resp) = srv
        .send("DELETE", "/api/provider-accounts/nofile", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_account_outside_the_key_file_is_missing_key_and_reads_the_file_once() {
    let srv = TestServer::start("direct-outside-file", |_| {}).await;
    let seeded = db_of(&srv)
        .create_provider_account(&json!({
            "providerKind": "openai-responses",
            "label": "Before the key file",
            "authMode": "api_key",
        }))
        .expect("seed direct account without the key file");
    let seeded_id = seeded["id"].as_str().expect("id").to_string();
    fs::write(
        srv.data_dir.join("secrets.json"),
        serde_json::to_vec(&json!({
            seeded["vaultSecretRef"]
                .as_str()
                .and_then(|r| r.strip_prefix("vault:"))
                .expect("ref"): DIRECT_KEY_A
        }))
        .expect("encode"),
    )
    .expect("seed secrets");
    assert_eq!(listed_auth_state(&srv, &seeded_id).await, "missing_key");

    let (status, resp) = create_direct(&srv, "inside", DIRECT_KEY_B).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let reads_before = srv.keystore.operation_counts().0;
    let (status, resp) = srv
        .send(
            "PATCH",
            "/api/provider-accounts/inside",
            Some(&json!({"label": "Renamed"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"]["authState"], "ready", "{resp}");
    assert_eq!(srv.keystore.operation_counts().0 - reads_before, 1);
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_accounts_probe_checks_only_keystore_readiness() {
    let srv = TestServer::start("direct-probe-ready", |_| {}).await;
    srv.state.direct_api.set_test_runtime_enabled(
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        false,
    );
    let (status, resp) = create_direct(&srv, "ready-probe", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts/ready-probe/probe",
            Some(&json!({"refresh": true})),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["code"], "capability_unavailable", "{resp}");
    assert_eq!(
        resp["error"]["capability"], "providers.openai_responses",
        "{resp}"
    );
    assert_eq!(resp["error"]["reason"], "disabled", "{resp}");
    srv.state.direct_api.set_test_runtime_enabled(
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        true,
    );
    let reads_before = srv.keystore.operation_counts().0;
    let (status, resp) = srv
        .send(
            "POST",
            "/api/provider-accounts/ready-probe/probe",
            Some(&json!({"refresh": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(resp["status"]["authState"], "ready", "{resp}");
    assert!(srv.keystore.operation_counts().0 > reads_before);
    assert_key_is_plaintext_nowhere(&srv, DIRECT_KEY_A);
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

fn seed_open_direct_api_bot(srv: &TestServer, bot_id: &str, account_id: &str) {
    let db = db_of(srv);
    db.upsert_connector(&json!({ "id": "conn-owner-only", "kind": "slack", "label": "Slack" }))
        .expect("connector");
    db.create_bot(&json!({
        "botId": bot_id,
        "slug": bot_id,
        "displayName": bot_id,
        "agentHarness": "codex",
        "subagentConfig": {
            "mode": "manual",
            "failoverOnLimit": false,
            "subAgents": [{ "harness": "codex", "accountId": account_id }]
        }
    }))
    .expect("bot referencing the direct api account");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_channel_bindings \
             (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES (?1, 'conn-owner-only', 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
            [bot_id],
        )?;
        Ok(())
    })
    .expect("seed open channel binding");
}

fn key_file_bytes(srv: &TestServer) -> Option<Vec<u8>> {
    fs::read(srv.data_dir.join("direct-api-keys.vault")).ok()
}

#[tokio::test]
async fn direct_api_owner_only_rejection_happens_before_any_key_file_change() {
    let srv = TestServer::start("direct-owner-only-first", |_| {}).await;
    let db = db_of(&srv);
    db.create_provider_account(&json!({
        "id": "fresh",
        "providerKind": "openai-responses",
        "label": "Fresh",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.fresh.apiKey"
    }))
    .expect("account to recreate");
    seed_open_direct_api_bot(&srv, "bot-fresh", "fresh");
    db.with_conn(|conn| {
        conn.execute("DELETE FROM provider_accounts WHERE id = 'fresh'", [])?;
        Ok(())
    })
    .expect("account removed before this release");
    drop(db);
    let counts_before = srv.keystore.operation_counts();

    let (status, resp) = create_direct(&srv, "fresh", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(
        resp["error"]["code"], "direct_api_owner_only_chat_required",
        "{resp}"
    );
    assert_eq!(key_file_bytes(&srv), None);
    assert_eq!(srv.keystore.operation_counts().1, counts_before.1);
    assert_eq!(srv.keystore.operation_counts().2, counts_before.2);
    assert!(db_of(&srv).get_provider_account("fresh").is_err());
    assert_eq!(generation(&srv, "fresh"), 0);
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_owner_only_rejection_leaves_existing_key_file_untouched() {
    let srv = TestServer::start("direct-owner-only-existing", |_| {}).await;
    let (status, resp) = create_direct(&srv, "kept", DIRECT_KEY_A).await;
    assert_eq!(status, StatusCode::CREATED, "{resp}");
    seed_open_direct_api_bot(&srv, "bot-kept", "kept");
    let file_before = key_file_bytes(&srv).expect("key file");
    let counts_before = srv.keystore.operation_counts();

    for (method, body) in [
        ("PATCH", Some(json!({ "apiKey": DIRECT_KEY_B }))),
        ("PATCH", Some(json!({ "enabled": false }))),
        ("DELETE", None),
    ] {
        let (status, resp) = srv
            .send(method, "/api/provider-accounts/kept", body.as_ref())
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}: {resp}");
        assert_eq!(
            resp["error"]["code"], "direct_api_owner_only_chat_required",
            "{method}: {resp}"
        );
        assert_eq!(
            key_file_bytes(&srv).as_deref(),
            Some(file_before.as_slice())
        );
        assert_eq!(srv.keystore.operation_counts().1, counts_before.1);
        assert_eq!(srv.keystore.operation_counts().2, counts_before.2);
    }
    assert_eq!(stored_key(&srv, "kept").as_deref(), Some(DIRECT_KEY_A));
    assert_eq!(generation(&srv, "kept"), 1);
    assert_eq!(
        db_of(&srv).get_provider_account("kept").expect("kept")["enabled"],
        true
    );
    srv.shutdown();
}
