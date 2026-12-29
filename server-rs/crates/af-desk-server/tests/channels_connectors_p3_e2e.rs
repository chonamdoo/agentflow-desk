#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::outbound_send_outcomes::{DeliveryState, FailedOutboundSend};
use af_desk_db::{ClaimOutboundSendInput, DeskDb, EXTERNAL_CONNECTOR_KINDS};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::external_paired_bot::PairedBotConfig;
use af_desk_server::routes_batch3::channels_ops::hmac_sha256_lower_hex;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{
    InMemoryKeyStore, KeyStoreError, MapEnvLookup, ServerVault, UnavailableKeyStore,
    VAULT_FILE_NAME,
};
use chrono::DateTime;
use futures_util::StreamExt;
use http_body_util::{BodyExt, Full};
use hyper::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "channels-connectors-p3-token-0123456789abcdef";
const SLACK_TOKEN: &str = "xoxb-valid-slack-token-001";
const THREADS_TOKEN: &str = "threads-valid-access-token-001";
const LEAKED_HOST: &str = "hooks.internal.example";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-conn-p3-{label}-{}-{}-{nanos}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("mkdir temp root");
    root
}

async fn spawn_test_server(
    root: &Path,
    keystore: Arc<InMemoryKeyStore>,
) -> (RunningServer, Arc<ServerVault>, PathBuf) {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    let discovery_home = root.join("discovery-home");
    let discovery_bin = root.join("discovery-bin");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&discovery_home).expect("discovery home");
    fs::create_dir_all(&discovery_bin).expect("discovery bin");

    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.14-conn-p3".to_string(),
        instance_id: "conn-p3-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let server = spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
        .await
        .expect("spawn server");
    let vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        keystore,
        Arc::new(MapEnvLookup::empty()),
    ));
    let _ = vault.load_persisted();
    server.replace_test_vault(Arc::clone(&vault));
    (server, vault, data_dir)
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    http_as(port, TOKEN, method, path, body).await
}

async fn http_as(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let cache_ctrl = resp
        .headers()
        .get(CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, cache_ctrl, parsed)
}

struct SeenRequest {
    method: String,
    path: String,
    auth: String,
    body: String,
}

struct MockUpstream {
    addr: SocketAddr,
    sent_messages: Arc<AtomicUsize>,
    seen_requests: Arc<Mutex<Vec<SeenRequest>>>,
    later_stop_finished: Arc<AtomicBool>,
}

async fn spawn_mock_upstream() -> MockUpstream {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock upstream");
    let addr = listener.local_addr().expect("mock addr");
    let sent_messages = Arc::new(AtomicUsize::new(0));
    let seen_requests = Arc::new(Mutex::new(Vec::new()));
    let later_stop_finished = Arc::new(AtomicBool::new(false));
    let sent_clone = Arc::clone(&sent_messages);
    let seen_clone = Arc::clone(&seen_requests);
    let stop_clone = Arc::clone(&later_stop_finished);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let sent = Arc::clone(&sent_clone);
            let seen = Arc::clone(&seen_clone);
            let stop_finished = Arc::clone(&stop_clone);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let mut raw = Vec::new();
                loop {
                    let n = match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let header_str = String::from_utf8_lossy(&raw[..pos]).to_string();
                        let content_len: usize = header_str
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        let body_start = pos + 4;
                        if raw.len() >= body_start + content_len {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw).to_string();
                let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let first_line = head.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let auth_header = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("authorization")
                            .then(|| v.trim().to_string())
                    })
                    .unwrap_or_default();
                seen.lock().expect("seen").push(SeenRequest {
                    method: method.clone(),
                    path: path.clone(),
                    auth: auth_header.clone(),
                    body: body.to_string(),
                });

                let (status_line, resp_body) = match (method.as_str(), path.as_str()) {
                    ("POST", "/api/auth.test") => {
                        if auth_header == "Bearer xoxb-valid-slack-token-001" {
                            (
                                "200 OK",
                                json!({
                                    "ok": true,
                                    "team": "AcmeOps",
                                    "team_id": "T_ACME_E2E",
                                    "user": "opsbot",
                                    "bot_id": "B_ACME_E2E"
                                })
                                .to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                json!({ "ok": false, "error": "invalid_auth" }).to_string(),
                            )
                        }
                    }
                    ("GET", p) if p.starts_with("/api/conversations.list") => (
                        "200 OK",
                        json!({
                            "ok": true,
                            "channels": [
                                { "id": "C_ALLOWED", "name": "ops" },
                                { "id": "C_BLOCKED", "name": "random" }
                            ],
                            "response_metadata": { "next_cursor": "cur_page_2" }
                        })
                        .to_string(),
                    ),
                    ("POST", "/api/chat.postMessage") => {
                        sent.fetch_add(1, Ordering::SeqCst);
                        if body.contains("C_SLOW") {
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        }
                        if body.contains("C_LEAK") {
                            (
                                "200 OK",
                                json!({
                                    "ok": false,
                                    "error": format!("{SLACK_TOKEN} at https://{LEAKED_HOST}/api")
                                })
                                .to_string(),
                            )
                        } else if body.contains("C_MISSING") {
                            (
                                "200 OK",
                                json!({ "ok": false, "error": "channel_not_found" }).to_string(),
                            )
                        } else if body.contains("C_PAGE") {
                            ("200 OK", "<html>Welcome</html>".to_string())
                        } else if body.contains("C_FAIL_500") {
                            (
                                "500 Internal Server Error",
                                json!({ "ok": false, "error": "upstream_boom" }).to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                json!({ "ok": true, "ts": "1733600000.000100", "channel": "C_ALLOWED" })
                                    .to_string(),
                            )
                        }
                    }
                    ("POST", "/oauth/token") => {
                        if body.contains("code=authcode-123") && body.contains("code_verifier=") {
                            (
                                "200 OK",
                                json!({
                                    "access_token": "ya29.synthetic-oauth-access-token",
                                    "refresh_token": "1//synthetic-oauth-refresh-token",
                                    "token_type": "Bearer",
                                    "expires_in": 3600,
                                    "email": "owner@example.test"
                                })
                                .to_string(),
                            )
                        } else {
                            (
                                "400 Bad Request",
                                json!({ "error": "invalid_grant" }).to_string(),
                            )
                        }
                    }
                    ("GET", "/gmail/v1/users/me/profile") => {
                        if auth_header == "Bearer ya29.synthetic-oauth-access-token" {
                            (
                                "200 OK",
                                json!({ "emailAddress": "owner@example.test" }).to_string(),
                            )
                        } else {
                            (
                                "401 Unauthorized",
                                json!({ "error": "unauthorized" }).to_string(),
                            )
                        }
                    }
                    ("POST", "/v1.0/me/threads") => {
                        let case = body.rsplit("text=T_").next().unwrap_or_default();
                        ("200 OK", json!({ "id": format!("c_{case}") }).to_string())
                    }
                    ("GET", p) if p.starts_with("/v1.0/c_") => {
                        let checks = seen
                            .lock()
                            .expect("seen")
                            .iter()
                            .filter(|request| request.path == path)
                            .count();
                        let status = if p.starts_with("/v1.0/c_BROKEN") {
                            "ERROR"
                        } else if p.starts_with("/v1.0/c_NEVER") {
                            "IN_PROGRESS"
                        } else if p.starts_with("/v1.0/c_LATER_STOP") {
                            if stop_finished.load(Ordering::SeqCst) {
                                "FINISHED"
                            } else {
                                "IN_PROGRESS"
                            }
                        } else if p.starts_with("/v1.0/c_LATER") && checks == 1 {
                            "IN_PROGRESS"
                        } else {
                            "FINISHED"
                        };
                        (
                            "200 OK",
                            json!({ "status": status, "error_message": "FAILED_PROCESSING_TEXT" })
                                .to_string(),
                        )
                    }
                    ("POST", "/v1.0/me/threads_publish") => {
                        sent.fetch_add(1, Ordering::SeqCst);
                        match body.trim_start_matches("creation_id=c_") {
                            "REFUSED" => (
                                "400 Bad Request",
                                json!({ "error": { "message": "Invalid parameter" } }).to_string(),
                            ),
                            "LEAK" => (
                                "400 Bad Request",
                                json!({ "error": {
                                    "message": format!("{THREADS_TOKEN} at https://{LEAKED_HOST}/v1")
                                } })
                                .to_string(),
                            ),
                            "SILENT" => ("200 OK", json!({ "success": true }).to_string()),
                            "LOST" => {
                                let _ = sock.shutdown().await;
                                return;
                            }
                            case => ("200 OK", json!({ "id": format!("post_{case}") }).to_string()),
                        }
                    }
                    _ => ("404 Not Found", json!({ "error": "not_found" }).to_string()),
                };

                let response = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    MockUpstream {
        addr,
        sent_messages,
        seen_requests,
        later_stop_finished,
    }
}

#[tokio::test]
async fn g07_connectors_crud_envelope_iso_timestamps_vault_modes_and_delete_cleanup() {
    let root = temp_root("g07");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (srv1, vault1, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;

    let mem_bot_token = "xoxb-synthetic-memory-only-secret-111";
    let mem_app_token = "xapp-synthetic-memory-only-secret-222";
    let (st, cc, created_mem) = http_req(
        srv1.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-mem",
            "kind": "slack",
            "label": "Slack Memory",
            "transportMode": "socket",
            "accountLabel": "MemWorkspace",
            "scopes": ["chat:write"],
            "allowlist": {
                "allowlistedSenders": ["U_OWNER"],
                "allowlistedChannels": ["C_OPS"],
                "ownerOnlyChat": true
            },
            "secrets": {
                "botToken": mem_bot_token,
                "appToken": mem_app_token
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "created_mem={created_mem}");
    assert_eq!(cc.as_deref(), Some("no-store"));
    assert_eq!(created_mem["connector"]["id"], "slack-mem");
    assert_eq!(created_mem["connector"]["hasCredentials"], true);
    assert_eq!(created_mem["connector"]["accountLabel"], "MemWorkspace");
    assert_eq!(
        created_mem["connector"]["configuredSecretKeys"],
        json!(["appToken", "botToken"])
    );
    let updated_at = created_mem["connector"]["updatedAt"]
        .as_str()
        .expect("updatedAt must be ISO string");
    DateTime::parse_from_rfc3339(updated_at).expect("valid RFC3339 updatedAt");
    assert!(!created_mem.to_string().contains(mem_bot_token));
    assert!(!created_mem.to_string().contains(mem_app_token));
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());

    let rem_bot_token = "xoxb-synthetic-remembered-secret-333";
    let (st, _, created_rem) = http_req(
        srv1.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-rem",
            "kind": "slack",
            "label": "Slack Remember",
            "rememberSecrets": true,
            "secrets": { "botToken": rem_bot_token }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "created_rem={created_rem}");
    assert_eq!(created_rem["connector"]["hasCredentials"], true);
    let enc_path = data_dir.join(VAULT_FILE_NAME);
    assert!(enc_path.exists());
    let enc_raw = fs::read_to_string(&enc_path).expect("read encrypted vault");
    assert!(!enc_raw.contains(rem_bot_token));

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let raw_cfg: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT config_json_nonsecret FROM external_connectors WHERE id = 'slack-rem'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("query raw cfg");
    assert!(!raw_cfg.contains(rem_bot_token));

    let (st_bot, _, _) = http_req(
        srv1.port(),
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-conn-g07",
            "slug": "bot-conn-g07",
            "displayName": "Connector Bot",
            "agentHarness": "codex",
            "subagentConfig": { "mode": "off" }
        })),
    )
    .await;
    assert_eq!(st_bot, StatusCode::CREATED);

    let (st_bind, _, bind_resp) = http_req(
        srv1.port(),
        Method::PUT,
        "/api/connectors/bots/bot-conn-g07/bindings/slack-rem",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_bind, StatusCode::OK, "bind_resp={bind_resp}");
    assert_eq!(bind_resp["binding"]["connectorId"], "slack-rem");
    assert_eq!(bind_resp["binding"]["kind"], "slack");
    DateTime::parse_from_rfc3339(
        bind_resp["binding"]["updatedAt"]
            .as_str()
            .expect("binding updatedAt ISO"),
    )
    .expect("valid binding RFC3339");

    let (st_list, _, list_resp) = http_req(srv1.port(), Method::GET, "/api/connectors", None).await;
    assert_eq!(st_list, StatusCode::OK, "list_resp={list_resp}");
    assert_eq!(list_resp["gate"]["blocked"], false);
    assert_eq!(list_resp["gate"]["hostMode"], "normal");
    assert_eq!(list_resp["gate"]["estop"], false);
    assert!(list_resp["mcpConnectors"].is_array());
    assert!(list_resp["oauthConfiguredProviders"].is_array());
    let connectors = list_resp["connectors"]
        .as_array()
        .expect("connectors array");
    let rem_item = connectors
        .iter()
        .find(|c| c["id"] == "slack-rem")
        .expect("slack-rem in list");
    assert_eq!(rem_item["boundBotCount"], 1);
    assert_eq!(rem_item["hasCredentials"], true);

    for bad_url in [
        "http://127.0.0.1:9999/api",
        "http://169.254.169.254/latest/meta-data/",
        "https://desk.tailnet.ts.net/api",
        "https://[::1]/api",
        "https://[::ffff:127.0.0.1]/api",
        "http://public.example.com/api",
    ] {
        let (st_ssrf, _, err) = http_req(
            srv1.port(),
            Method::POST,
            "/api/connectors",
            Some(json!({
                "id": "ssrf-bad",
                "kind": "slack",
                "label": "Bad",
                "apiBaseUrl": bad_url
            })),
        )
        .await;
        assert_eq!(st_ssrf, StatusCode::FORBIDDEN);
        assert_eq!(err["error"]["code"], "ssrf_blocked");
    }

    let (st_bad_id, _, bad_id_err) = http_req(
        srv1.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "../escape", "kind": "slack", "label": "Bad ID" })),
    )
    .await;
    assert_eq!(st_bad_id, StatusCode::BAD_REQUEST);
    assert_eq!(bad_id_err["error"]["code"], "invalid_connector_id");

    assert!(vault1.get_secret("connector.slack-mem").is_some());
    assert!(vault1.get_secret("connector.slack-rem").is_some());
    srv1.shutdown().await;

    let (srv2, vault2, _) = spawn_test_server(&root, Arc::clone(&ks)).await;
    let (st_after, _, list_after) =
        http_req(srv2.port(), Method::GET, "/api/connectors", None).await;
    assert_eq!(st_after, StatusCode::OK, "list_after={list_after}");
    let after_arr = list_after["connectors"].as_array().expect("after array");
    let mem_after = after_arr
        .iter()
        .find(|c| c["id"] == "slack-mem")
        .expect("slack-mem after restart");
    assert_eq!(mem_after["hasCredentials"], false);
    assert!(mem_after["credentialFingerprint"].is_null());

    let rem_after = after_arr
        .iter()
        .find(|c| c["id"] == "slack-rem")
        .expect("slack-rem after restart");
    assert_eq!(rem_after["hasCredentials"], true);
    assert!(vault2.get_secret("connector.slack-rem").is_some());

    let (st_del, _, del_resp) = http_req(
        srv2.port(),
        Method::DELETE,
        "/api/connectors/slack-rem",
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK, "del_resp={del_resp}");
    assert_eq!(del_resp["ok"], true);
    assert!(vault2.get_secret("connector.slack-rem").is_none());

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g08_connector_test_sync_and_oauth_pkce_against_real_local_upstream() {
    let root = temp_root("g08-runtime");
    let ks = Arc::new(InMemoryKeyStore::new());
    let upstream = spawn_mock_upstream().await;
    let (srv, vault, _) = spawn_test_server(&root, Arc::clone(&ks)).await;
    srv.set_connector_egress_override("connector.test.example:80", upstream.addr);

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-live",
            "kind": "slack",
            "label": "Slack Live",
            "apiBaseUrl": "http://connector.test.example/api",
            "allowlist": {
                "allowlistedSenders": [],
                "allowlistedChannels": ["C_ALLOWED"],
                "ownerOnlyChat": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st_missing, _, missing_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-live/test",
        None,
    )
    .await;
    assert_eq!(st_missing, StatusCode::OK);
    assert_eq!(missing_res["ok"], false);

    let (st_upd, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-live",
            "kind": "slack",
            "label": "Slack Live",
            "apiBaseUrl": "http://connector.test.example/api",
            "secrets": { "botToken": "xoxb-valid-slack-token-001" }
        })),
    )
    .await;
    assert_eq!(st_upd, StatusCode::CREATED);

    let (st_test, _, test_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-live/test",
        None,
    )
    .await;
    assert_eq!(st_test, StatusCode::OK, "test_res={test_res}");
    assert_eq!(test_res["ok"], true);
    assert_eq!(test_res["accountLabel"], "AcmeOps");

    let (st_sync, _, sync_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-live/sync",
        None,
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK, "sync_res={sync_res}");
    assert_eq!(sync_res["ok"], true);
    assert_eq!(sync_res["fetchedCount"], 1);
    assert_eq!(sync_res["rejectedCount"], 1);
    assert_eq!(sync_res["cursor"]["nextPageToken"], "cur_page_2");

    let (st_bad_tok, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-live",
            "kind": "slack",
            "label": "Slack Live",
            "apiBaseUrl": "http://connector.test.example/api",
            "secrets": { "botToken": "xoxb-bad-secret-token-999" }
        })),
    )
    .await;
    assert_eq!(st_bad_tok, StatusCode::CREATED);
    let (st_fail_test, _, fail_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-live/test",
        None,
    )
    .await;
    assert_eq!(st_fail_test, StatusCode::OK);
    assert_eq!(fail_res["ok"], false);
    assert!(!fail_res.to_string().contains("xoxb-bad-secret-token-999"));

    let (st_oauth_start, cc_start, start_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-primary/oauth/start",
        Some(json!({
            "kind": "gmail",
            "label": "Gmail Primary",
            "clientId": "google-client-id-1234",
            "clientSecret": "google-client-secret-5678",
            "mode": "paste_code",
            "authorizeUrl": "http://connector.test.example/oauth/authorize",
            "tokenUrl": "http://connector.test.example/oauth/token"
        })),
    )
    .await;
    assert_eq!(st_oauth_start, StatusCode::OK, "start_res={start_res}");
    assert_eq!(cc_start.as_deref(), Some("no-store"));
    let oauth_state = start_res["state"]
        .as_str()
        .expect("oauth state")
        .to_string();
    let auth_url = start_res["authorizeUrl"].as_str().expect("authorizeUrl");
    assert!(auth_url.contains("code_challenge_method=S256"));
    assert!(auth_url.contains(&oauth_state));
    DateTime::parse_from_rfc3339(start_res["expiresAt"].as_str().expect("expiresAt"))
        .expect("valid expiresAt");
    assert_eq!(
        start_res["scopes"],
        json!(["https://www.googleapis.com/auth/gmail.readonly"])
    );

    let (st_mismatch, _, mismatch_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-primary/oauth/complete",
        Some(json!({
            "state": oauth_state,
            "redirectUrl": "http://127.0.0.1/oauth/callback?code=authcode-123&state=wrong-state"
        })),
    )
    .await;
    assert_eq!(st_mismatch, StatusCode::BAD_REQUEST);
    assert_eq!(mismatch_err["error"]["code"], "oauth_state_mismatch");

    let (st_complete, cc_comp, comp_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-primary/oauth/complete",
        Some(json!({
            "state": oauth_state,
            "redirectUrl": format!("http://127.0.0.1/oauth/callback?code=authcode-123&state={oauth_state}")
        })),
    )
    .await;
    assert_eq!(st_complete, StatusCode::OK, "comp_res={comp_res}");
    assert_eq!(cc_comp.as_deref(), Some("no-store"));
    assert_eq!(comp_res["connector"]["id"], "gmail-primary");
    assert_eq!(comp_res["connector"]["state"], "connected");
    assert_eq!(comp_res["connector"]["hasCredentials"], true);
    assert_eq!(comp_res["connector"]["accountLabel"], "owner@example.test");
    assert!(
        !comp_res
            .to_string()
            .contains("ya29.synthetic-oauth-access-token")
    );
    assert!(vault.get_secret("connector.gmail-primary").is_some());

    let (st_replay, _, replay_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-primary/oauth/complete",
        Some(json!({ "state": oauth_state, "code": "authcode-123" })),
    )
    .await;
    assert_eq!(st_replay, StatusCode::BAD_REQUEST);
    assert_eq!(replay_err["error"]["code"], "invalid_oauth_state");

    let (st_set_base, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "gmail-primary",
            "kind": "gmail",
            "label": "Gmail Primary",
            "apiBaseUrl": "http://connector.test.example"
        })),
    )
    .await;
    assert_eq!(st_set_base, StatusCode::CREATED);

    let (st_gmail_test, _, gmail_test_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-primary/test",
        None,
    )
    .await;
    assert_eq!(st_gmail_test, StatusCode::OK, "gmail_test={gmail_test_res}");
    assert_eq!(gmail_test_res["ok"], true);
    assert_eq!(gmail_test_res["accountLabel"], "owner@example.test");

    let saw_oauth_exchange = {
        let seen = upstream.seen_requests.lock().expect("seen");
        seen.iter().any(|r| {
            r.method == "POST"
                && r.path == "/oauth/token"
                && r.body.contains("code_verifier=")
                && r.auth.is_empty()
        })
    };
    assert!(saw_oauth_exchange);
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g08_outbound_send_request_and_send_execute_approval_tamper_and_estop_gates() {
    let root = temp_root("g08-send");
    let ks = Arc::new(InMemoryKeyStore::new());
    let upstream = spawn_mock_upstream().await;
    let (srv, _, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    srv.set_connector_egress_override("connector.test.example:80", upstream.addr);

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-send",
            "kind": "slack",
            "label": "Slack Outbound",
            "accountLabel": "AcmeOps",
            "apiBaseUrl": "http://connector.test.example/api",
            "secrets": { "botToken": "xoxb-valid-slack-token-001" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    for (bot_id, mode) in [
        ("bot-ro-send", "read_only"),
        ("bot-allow-send", "send_with_approval"),
    ] {
        let (st_b, _, _) = http_req(
            srv.port(),
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "agentHarness": "codex",
                "subagentConfig": { "mode": "off" }
            })),
        )
        .await;
        assert_eq!(st_b, StatusCode::CREATED);
        let (st_bind, _, _) = http_req(
            srv.port(),
            Method::PUT,
            &format!("/api/connectors/bots/{bot_id}/bindings/slack-send"),
            Some(json!({ "mode": mode, "ownerOnlyChat": true })),
        )
        .await;
        assert_eq!(st_bind, StatusCode::OK);
    }

    let preview_input = json!({
        "connectorId": "slack-send",
        "kind": "slack",
        "accountLabel": "AcmeOps",
        "recipientsOrTarget": ["C_ALLOWED"],
        "bodyPreview": "Deploy summary ready for review.",
        "attachmentCount": 0,
        "attachmentSha256s": []
    });

    let (st_ro, _, ro_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-request",
        Some(json!({
            "botId": "bot-ro-send",
            "runId": "run-ro-1",
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_ro, StatusCode::FORBIDDEN);
    assert_eq!(ro_err["error"]["code"], "binding_send_forbidden");

    let (st_req, _, req_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-request",
        Some(json!({
            "botId": "bot-allow-send",
            "runId": "run-send-1",
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_req, StatusCode::CREATED, "req_res={req_res}");
    let approval_id = req_res["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    let policy_epoch = req_res["policyEpoch"].as_i64().expect("policyEpoch");
    assert_eq!(
        req_res["preview"]["payloadSha256"].as_str().map(str::len),
        Some(64)
    );

    let (st_unapproved, _, unapproved_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-1",
            "policyEpoch": policy_epoch,
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_unapproved, StatusCode::FORBIDDEN);
    assert_eq!(unapproved_err["error"]["code"], "approval_not_approved");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&approval_id],
        )?;
        Ok(())
    })
    .expect("approve bot_approval");

    let mut tampered = preview_input.clone();
    tampered["bodyPreview"] = json!("TAMPERED PAYLOAD");
    let (st_tamper, _, tamper_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-1",
            "policyEpoch": policy_epoch,
            "preview": tampered
        })),
    )
    .await;
    assert_eq!(st_tamper, StatusCode::CONFLICT);
    assert_eq!(tamper_err["error"]["code"], "payload_hash_mismatch");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_epoch, _, epoch_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-1",
            "policyEpoch": policy_epoch + 1,
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_epoch, StatusCode::CONFLICT);
    assert_eq!(epoch_err["error"]["code"], "policy_epoch_mismatch");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_estop_on, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "reason": "test_gate" })),
    )
    .await;
    assert_eq!(st_estop_on, StatusCode::OK);

    let (st_gate_list, _, gate_list) =
        http_req(srv.port(), Method::GET, "/api/connectors", None).await;
    assert_eq!(st_gate_list, StatusCode::OK);
    assert_eq!(gate_list["gate"]["blocked"], true);
    assert_eq!(gate_list["gate"]["code"], "estop_active");
    assert_eq!(gate_list["gate"]["estop"], true);

    let (st_estop_blk, _, estop_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-1",
            "policyEpoch": policy_epoch,
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_estop_blk, StatusCode::CONFLICT);
    assert_eq!(estop_err["error"]["code"], "estop_active");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_estop_bind, _, estop_bind_err) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-allow-send/bindings/slack-send",
        Some(json!({ "mode": "read_only", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_estop_bind, StatusCode::CONFLICT);
    assert_eq!(estop_bind_err["error"]["code"], "estop_active");

    let (st_estop_off, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st_estop_off, StatusCode::OK);

    let (st_stale_exec, _, stale_exec_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-1",
            "policyEpoch": policy_epoch,
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(
        st_stale_exec,
        StatusCode::CONFLICT,
        "stale_exec_err={stale_exec_err}"
    );
    assert_eq!(stale_exec_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let mut pre_estop_statuses = BTreeMap::new();
    db.with_conn(|conn| {
        let o_st: String = conn.query_row(
            "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
            [&approval_id],
            |r| r.get(0),
        )?;
        let b_st: String = conn.query_row(
            "SELECT status FROM bot_approvals WHERE approval_id = ?1",
            [&approval_id],
            |r| r.get(0),
        )?;
        pre_estop_statuses.insert("outbound", o_st);
        pre_estop_statuses.insert("bot", b_st);
        Ok(())
    })
    .expect("read pre-estop statuses");
    assert_eq!(pre_estop_statuses["outbound"], "rejected");
    assert_eq!(pre_estop_statuses["bot"], "void");

    let (st_post_req, _, post_req_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-request",
        Some(json!({
            "botId": "bot-allow-send",
            "runId": "run-send-post-estop-1",
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(
        st_post_req,
        StatusCode::CREATED,
        "post_req_res={post_req_res}"
    );
    let post_estop_approval_id = post_req_res["approvalId"]
        .as_str()
        .expect("post_estop_approval_id")
        .to_string();
    let post_estop_policy_epoch = post_req_res["policyEpoch"]
        .as_i64()
        .expect("post_estop_policy_epoch");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&post_estop_approval_id],
        )?;
        Ok(())
    })
    .expect("approve post-estop bot_approval");

    let (st_exec, _, exec_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": post_estop_approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-post-estop-1",
            "policyEpoch": post_estop_policy_epoch,
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_exec, StatusCode::OK, "exec_res={exec_res}");
    assert_eq!(exec_res["ok"], true);
    assert_eq!(exec_res["externalMessageId"], "1733600000.000100");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 1);

    let (st_dup, _, dup_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": post_estop_approval_id,
            "botId": "bot-allow-send",
            "runId": "run-send-post-estop-1",
            "policyEpoch": post_estop_policy_epoch,
            "preview": preview_input
        })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::CONFLICT);
    assert_eq!(dup_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 1);

    let mut statuses = BTreeMap::new();
    db.with_conn(|conn| {
        let o_st: String = conn.query_row(
            "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
            [&post_estop_approval_id],
            |r| r.get(0),
        )?;
        let b_st: String = conn.query_row(
            "SELECT status FROM bot_approvals WHERE approval_id = ?1",
            [&post_estop_approval_id],
            |r| r.get(0),
        )?;
        statuses.insert("outbound", o_st);
        statuses.insert("bot", b_st);
        Ok(())
    })
    .expect("read statuses");
    assert_eq!(statuses["outbound"], "executed");
    assert_eq!(statuses["bot"], "consumed");

    let fail_preview = json!({
        "connectorId": "slack-send",
        "kind": "slack",
        "accountLabel": "AcmeOps",
        "recipientsOrTarget": ["C_FAIL_500"],
        "bodyPreview": "This fails upstream and must not replay.",
        "attachmentCount": 0,
        "attachmentSha256s": []
    });
    let (st_f_req, _, f_req) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-request",
        Some(json!({
            "botId": "bot-allow-send",
            "runId": "run-send-fail-1",
            "preview": fail_preview
        })),
    )
    .await;
    assert_eq!(st_f_req, StatusCode::CREATED);
    let fail_aid = f_req["approvalId"].as_str().expect("fail aid").to_string();
    let fail_epoch = f_req["policyEpoch"].as_i64().expect("fail epoch");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&fail_aid],
        )?;
        Ok(())
    })
    .expect("approve fail send");

    let (st_f_exec, _, f_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": fail_aid,
            "botId": "bot-allow-send",
            "runId": "run-send-fail-1",
            "policyEpoch": fail_epoch,
            "preview": fail_preview
        })),
    )
    .await;
    assert_eq!(st_f_exec, StatusCode::BAD_GATEWAY, "f_err={f_err}");
    assert_eq!(f_err["error"]["code"], "delivery_failed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 2);

    let (st_f_retry, _, f_retry_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-send/send-execute",
        Some(json!({
            "approvalId": fail_aid,
            "botId": "bot-allow-send",
            "runId": "run-send-fail-1",
            "policyEpoch": fail_epoch,
            "preview": fail_preview
        })),
    )
    .await;
    assert_eq!(st_f_retry, StatusCode::CONFLICT, "retry={f_retry_err}");
    assert_eq!(f_retry_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 2);

    let (void_st, bot_st): (String, String) = db
        .with_conn(|conn| {
            let o: String = conn.query_row(
                "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                [&fail_aid],
                |r| r.get(0),
            )?;
            let b: String = conn.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                [&fail_aid],
                |r| r.get(0),
            )?;
            Ok((o, b))
        })
        .expect("read void status");
    assert_eq!(void_st, "void");
    assert_eq!(bot_st, "consumed");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g07_g08_negative_rejection_codes_fail_closed() {
    let root = temp_root("g07-g08-neg");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (srv, _, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "neg-1",
            "kind": "slack",
            "label": "Neg",
            "persistenceMode": "bogus"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_persistence_mode");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "neg-1",
            "kind": "slack",
            "label": "Neg",
            "secrets": "not-an-object"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_secrets");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "neg-1",
            "kind": "slack",
            "label": "Neg",
            "secrets": { "botToken": "   " }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "empty_secrets");

    for path in [
        "/api/connectors/does-not-exist/test",
        "/api/connectors/does-not-exist/sync",
        "/api/connectors/does-not-exist/send-request",
    ] {
        let (st, _, err) = http_req(srv.port(), Method::POST, path, Some(json!({}))).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "path={path} err={err}");
        assert_eq!(err["error"]["code"], "connector_not_found");
    }

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({ "id": "slack-nocreds", "kind": "slack", "label": "No Creds" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "connector_credentials_missing");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/oauth/start",
        Some(json!({ "kind": "slack", "mode": "paste_code" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "unsupported_oauth_kind");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-neg/oauth/start",
        Some(json!({ "kind": "gmail", "mode": "invalid_mode", "clientId": "cid-1234" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_oauth_mode");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-neg/oauth/start",
        Some(json!({ "kind": "gmail", "mode": "paste_code", "clientId": "ab" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "oauth_client_not_configured");

    let (st, _, started) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-neg/oauth/start",
        Some(json!({ "kind": "gmail", "mode": "paste_code", "clientId": "cid-expire-1234" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let expired_state = started["state"].as_str().expect("state").to_string();
    srv.expire_test_oauth_sessions();
    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-neg/oauth/complete",
        Some(json!({ "state": expired_state, "code": "c1" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "oauth_state_expired");

    for i in 0..64 {
        let (st, _, _) = http_req(
            srv.port(),
            Method::POST,
            "/api/connectors/gmail-neg/oauth/start",
            Some(json!({
                "kind": "gmail",
                "mode": "paste_code",
                "clientId": format!("cid-cap-{i:04}")
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/gmail-neg/oauth/start",
        Some(json!({ "kind": "gmail", "mode": "paste_code", "clientId": "cid-cap-over" })),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(err["error"]["code"], "too_many_oauth_sessions");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/send-request",
        Some(json!({ "botId": "bot-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_run_id");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/send-request",
        Some(json!({ "botId": "bot-1", "runId": "run-1", "preview": { "bodyPreview": "hi" } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_send_preview");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/send-request",
        Some(json!({
            "botId": "bot-1",
            "runId": "run-1",
            "preview": {
                "connectorId": "other-conn",
                "kind": "slack",
                "accountLabel": "Ops",
                "recipientsOrTarget": ["C1"],
                "bodyPreview": "hi"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "connector_id_mismatch");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/send-execute",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_approval_id");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/send-execute",
        Some(json!({ "approvalId": "a1", "botId": "b1", "runId": "r1" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_policy_epoch");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-nocreds/send-execute",
        Some(json!({ "approvalId": "a1", "botId": "b1", "runId": "r1", "policyEpoch": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "missing_send_preview");

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-neg-send",
            "slug": "bot-neg-send",
            "displayName": "Bot Neg Send",
            "agentHarness": "codex",
            "subagentConfig": { "mode": "off" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-neg",
            "kind": "imap_smtp",
            "label": "IMAP Neg",
            "secrets": { "username": "u@example.test", "password": "pw", "imapHost": "imap.example.test" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-neg-send/bindings/imap-neg",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let imap_preview = json!({
        "connectorId": "imap-neg",
        "kind": "imap_smtp",
        "accountLabel": "IMAP Neg",
        "recipientsOrTarget": ["dest@example.test"],
        "bodyPreview": "hello",
        "attachmentCount": 0,
        "attachmentSha256s": []
    });
    let (st, _, req_imap) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/imap-neg/send-request",
        Some(json!({
            "botId": "bot-neg-send",
            "runId": "run-imap-1",
            "preview": imap_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aid_imap = req_imap["approvalId"].as_str().expect("aid").to_string();
    let epoch_imap = req_imap["policyEpoch"].as_i64().expect("epoch");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_imap],
        )?;
        Ok(())
    })
    .expect("approve imap");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/imap-neg/send-execute",
        Some(json!({
            "approvalId": aid_imap,
            "botId": "bot-neg-send",
            "runId": "run-imap-1",
            "policyEpoch": epoch_imap,
            "preview": imap_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "outbound_send_unsupported");

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-neg-send",
            "kind": "slack",
            "label": "Slack Neg",
            "secrets": { "botToken": "xoxb-neg-123" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-neg-send/bindings/slack-neg-send",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let slack_neg_preview = json!({
        "connectorId": "slack-neg-send",
        "kind": "slack",
        "accountLabel": "Slack Neg",
        "recipientsOrTarget": ["C1"],
        "bodyPreview": "hello",
        "attachmentCount": 0,
        "attachmentSha256s": []
    });
    let (st, _, req_slack) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-neg-send/send-request",
        Some(json!({
            "botId": "bot-neg-send",
            "runId": "run-slack-1",
            "preview": slack_neg_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aid_slack = req_slack["approvalId"].as_str().expect("aid").to_string();
    let epoch_slack = req_slack["policyEpoch"].as_i64().expect("epoch");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_slack],
        )?;
        Ok(())
    })
    .expect("approve slack");

    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-neg-send/send-execute",
        Some(json!({
            "approvalId": aid_slack,
            "botId": "bot-neg-send",
            "runId": "run-wrong",
            "policyEpoch": epoch_slack,
            "preview": slack_neg_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "approval_scope_mismatch");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = ?1",
            [&aid_slack],
        )?;
        Ok(())
    })
    .expect("expire approval");
    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-neg-send/send-execute",
        Some(json!({
            "approvalId": aid_slack,
            "botId": "bot-neg-send",
            "runId": "run-slack-1",
            "policyEpoch": epoch_slack,
            "preview": slack_neg_preview
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "approval_expired");

    for bad_preview in [
        json!({
            "connectorId": "slack-neg-send",
            "kind": "slack",
            "accountLabel": "Ops",
            "recipientsOrTarget": ["alice@example.test\r\nBcc: evil@example.test"],
            "bodyPreview": "hi",
            "attachmentCount": 0,
            "attachmentSha256s": []
        }),
        json!({
            "connectorId": "slack-neg-send",
            "kind": "slack",
            "accountLabel": "Ops",
            "recipientsOrTarget": ["alice@example.test"],
            "subject": "Quarterly\r\nBcc: evil@example.test",
            "bodyPreview": "hi",
            "attachmentCount": 0,
            "attachmentSha256s": []
        }),
    ] {
        let (st, _, err) = http_req(
            srv.port(),
            Method::POST,
            "/api/connectors/slack-neg-send/send-request",
            Some(json!({
                "botId": "bot-neg-send",
                "runId": "run-crlf-1",
                "preview": bad_preview
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "err={err}");
        assert_eq!(err["error"]["code"], "invalid_send_preview");
    }

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-crlf-hdr",
            "kind": "slack",
            "label": "Slack CRLF",
            "secrets": { "botToken": "xoxb-evil\r\nX-Injected: yes" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _, err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-crlf-hdr/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "crlf test err={err}");
    assert_eq!(err["error"]["code"], "invalid_header_value");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn c16_revocation_readonly_disconnect_and_offline_retry_zero_side_effects() {
    let root = temp_root("c16-send-gates");
    let ks = Arc::new(InMemoryKeyStore::new());
    let upstream = spawn_mock_upstream().await;
    let (srv, _, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    srv.set_connector_egress_override("connector.test.example:80", upstream.addr);

    let offline_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind offline port");
    let offline_addr = offline_listener.local_addr().expect("offline addr");
    drop(offline_listener);
    srv.set_connector_egress_override("offline.test.example:80", offline_addr);

    let (st, _, _) = http_req(
        srv.port(),
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-c16-send",
            "slug": "bot-c16-send",
            "displayName": "Bot C16 Send",
            "agentHarness": "codex",
            "subagentConfig": { "mode": "off" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let create_slack = |port: u16, id: &'static str, base_url: &'static str| async move {
        let (st, _, resp) = http_req(
            port,
            Method::POST,
            "/api/connectors",
            Some(json!({
                "id": id,
                "kind": "slack",
                "label": id,
                "accountLabel": "AcmeOps",
                "apiBaseUrl": base_url,
                "secrets": { "botToken": "xoxb-valid-slack-token-001" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create {id}: {resp}");
    };

    create_slack(srv.port(), "slack-c16", "http://connector.test.example/api").await;

    let (st_probe, _, probe_res) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/test",
        None,
    )
    .await;
    assert_eq!(st_probe, StatusCode::OK, "probe={probe_res}");
    assert_eq!(probe_res["ok"], true);
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_bind, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-send/bindings/slack-c16",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_bind, StatusCode::OK);

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let make_preview = |conn_id: &str, text: &str| {
        json!({
            "connectorId": conn_id,
            "kind": "slack",
            "accountLabel": "AcmeOps",
            "recipientsOrTarget": ["C_ALLOWED"],
            "bodyPreview": text,
            "attachmentCount": 0,
            "attachmentSha256s": []
        })
    };

    let p_ro = make_preview("slack-c16", "Publish before downgrade to read_only");
    let (st, _, req_ro) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-request",
        Some(json!({
            "botId": "bot-c16-send",
            "runId": "run-c16-ro",
            "preview": p_ro
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{req_ro}");
    let aid_ro = req_ro["approvalId"].as_str().expect("aid_ro").to_string();
    let ep_ro = req_ro["policyEpoch"].as_i64().expect("ep_ro");

    let (st_unappr, _, unappr_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_ro,
            "botId": "bot-c16-send",
            "runId": "run-c16-ro",
            "policyEpoch": ep_ro,
            "preview": p_ro
        })),
    )
    .await;
    assert_eq!(st_unappr, StatusCode::FORBIDDEN);
    assert_eq!(unappr_err["error"]["code"], "approval_not_approved");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_ro],
        )?;
        Ok(())
    })
    .expect("approve ro");

    let (st_down, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-send/bindings/slack-c16",
        Some(json!({ "mode": "read_only", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_down, StatusCode::OK);

    let (st_ro_blk, _, ro_blk_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_ro,
            "botId": "bot-c16-send",
            "runId": "run-c16-ro",
            "policyEpoch": ep_ro,
            "preview": p_ro
        })),
    )
    .await;
    assert_eq!(st_ro_blk, StatusCode::FORBIDDEN, "{ro_blk_err}");
    assert_eq!(ro_blk_err["error"]["code"], "binding_send_forbidden");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_regrant, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-send/bindings/slack-c16",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_regrant, StatusCode::OK);

    let (st_ro_stale, _, ro_stale_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_ro,
            "botId": "bot-c16-send",
            "runId": "run-c16-ro",
            "policyEpoch": ep_ro,
            "preview": p_ro
        })),
    )
    .await;
    assert_eq!(st_ro_stale, StatusCode::CONFLICT, "{ro_stale_err}");
    assert_eq!(ro_stale_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let p_unbind = make_preview("slack-c16", "Publish before unbinding");
    let (st, _, req_unbind) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-request",
        Some(json!({
            "botId": "bot-c16-send",
            "runId": "run-c16-unbind",
            "preview": p_unbind
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aid_unbind = req_unbind["approvalId"]
        .as_str()
        .expect("aid_unbind")
        .to_string();
    let ep_unbind = req_unbind["policyEpoch"].as_i64().expect("ep_unbind");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_unbind],
        )?;
        Ok(())
    })
    .expect("approve unbind");

    let (st_del_bind, _, _) = http_req(
        srv.port(),
        Method::DELETE,
        "/api/connectors/bots/bot-c16-send/bindings/slack-c16",
        None,
    )
    .await;
    assert_eq!(st_del_bind, StatusCode::OK);

    let (st_ub_blk, _, ub_blk_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_unbind,
            "botId": "bot-c16-send",
            "runId": "run-c16-unbind",
            "policyEpoch": ep_unbind,
            "preview": p_unbind
        })),
    )
    .await;
    assert_eq!(st_ub_blk, StatusCode::FORBIDDEN, "{ub_blk_err}");
    assert_eq!(ub_blk_err["error"]["code"], "binding_not_found");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_rebind, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-send/bindings/slack-c16",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_rebind, StatusCode::OK);

    let (st_ub_stale, _, ub_stale_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_unbind,
            "botId": "bot-c16-send",
            "runId": "run-c16-unbind",
            "policyEpoch": ep_unbind,
            "preview": p_unbind
        })),
    )
    .await;
    assert_eq!(st_ub_stale, StatusCode::CONFLICT, "{ub_stale_err}");
    assert_eq!(ub_stale_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let p_disc = make_preview("slack-c16", "Publish before connector disconnect");
    let (st, _, req_disc) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-request",
        Some(json!({
            "botId": "bot-c16-send",
            "runId": "run-c16-disc",
            "preview": p_disc
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aid_disc = req_disc["approvalId"]
        .as_str()
        .expect("aid_disc")
        .to_string();
    let ep_disc = req_disc["policyEpoch"].as_i64().expect("ep_disc");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_disc],
        )?;
        Ok(())
    })
    .expect("approve disc");

    let (st_del_conn, _, _) = http_req(
        srv.port(),
        Method::DELETE,
        "/api/connectors/slack-c16",
        None,
    )
    .await;
    assert_eq!(st_del_conn, StatusCode::OK);

    create_slack(srv.port(), "slack-c16", "http://connector.test.example/api").await;
    let (st_rebind2, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-send/bindings/slack-c16",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_rebind2, StatusCode::OK);

    let (st_disc_stale, _, disc_stale_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_disc,
            "botId": "bot-c16-send",
            "runId": "run-c16-disc",
            "policyEpoch": ep_disc,
            "preview": p_disc
        })),
    )
    .await;
    assert_eq!(st_disc_stale, StatusCode::CONFLICT, "{disc_stale_err}");
    assert_eq!(disc_stale_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    create_slack(
        srv.port(),
        "slack-offline",
        "http://offline.test.example/api",
    )
    .await;
    let (st_off_bind, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-send/bindings/slack-offline",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_off_bind, StatusCode::OK);

    let p_off = make_preview("slack-offline", "Offline publish attempt");
    let (st, _, req_off) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-offline/send-request",
        Some(json!({
            "botId": "bot-c16-send",
            "runId": "run-c16-off",
            "preview": p_off
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aid_off = req_off["approvalId"].as_str().expect("aid_off").to_string();
    let ep_off = req_off["policyEpoch"].as_i64().expect("ep_off");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_off],
        )?;
        Ok(())
    })
    .expect("approve off");

    let (st_off_exec, _, off_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-offline/send-execute",
        Some(json!({
            "approvalId": aid_off,
            "botId": "bot-c16-send",
            "runId": "run-c16-off",
            "policyEpoch": ep_off,
            "preview": p_off
        })),
    )
    .await;
    assert_eq!(st_off_exec, StatusCode::BAD_GATEWAY, "{off_err}");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    create_slack(
        srv.port(),
        "slack-offline",
        "http://connector.test.example/api",
    )
    .await;
    let (st_off_retry, _, off_retry_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-offline/send-execute",
        Some(json!({
            "approvalId": aid_off,
            "botId": "bot-c16-send",
            "runId": "run-c16-off",
            "policyEpoch": ep_off,
            "preview": p_off
        })),
    )
    .await;
    assert_eq!(st_off_retry, StatusCode::CONFLICT, "{off_retry_err}");
    assert_eq!(off_retry_err["error"]["code"], "approval_already_consumed");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_slug_bot, _, slug_bot_resp) = http_req(
        srv.port(),
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-c16-id-distinct",
            "slug": "bot-c16-slug-distinct",
            "displayName": "Bot C16 Distinct Slug",
            "agentHarness": "codex",
            "subagentConfig": { "mode": "off" }
        })),
    )
    .await;
    assert_eq!(st_slug_bot, StatusCode::CREATED, "{slug_bot_resp}");

    let (st_sb, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-slug-distinct/bindings/slack-c16",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_sb, StatusCode::OK);

    let p_atom = make_preview(
        "slack-c16",
        "Must survive failed downgrade and failed delete",
    );
    let (st_ar, _, req_atom) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-request",
        Some(json!({
            "botId": "bot-c16-id-distinct",
            "runId": "run-c16-atomic",
            "preview": p_atom
        })),
    )
    .await;
    assert_eq!(st_ar, StatusCode::CREATED, "{req_atom}");
    let aid_atom = req_atom["approvalId"]
        .as_str()
        .expect("aid_atom")
        .to_string();
    let ep_atom = req_atom["policyEpoch"].as_i64().expect("ep_atom");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved', approved_at = 1733600000000, approved_by = 'owner' \
             WHERE approval_id = ?1",
            [&aid_atom],
        )?;
        Ok(())
    })
    .expect("approve atomic");

    let (st_bad_down, _, bad_down_err) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-slug-distinct/bindings/slack-c16",
        Some(json!({
            "mode": "read_only",
            "ownerOnlyChat": true,
            "allowlist": { "ownerOnlyChat": false }
        })),
    )
    .await;
    assert_eq!(st_bad_down, StatusCode::FORBIDDEN, "{bad_down_err}");

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_void_on_downgrade BEFORE UPDATE ON outbound_send_approvals \
             WHEN NEW.status = 'void' \
             BEGIN SELECT RAISE(ABORT, 'injected_void_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install downgrade fail trigger");
    let (st_fail_down, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-slug-distinct/bindings/slack-c16",
        Some(json!({ "mode": "read_only", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_fail_down, StatusCode::INTERNAL_SERVER_ERROR);
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_void_on_downgrade;")?;
        Ok(())
    })
    .expect("drop downgrade fail trigger");

    let rolled_back_mode: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT mode FROM bot_channel_bindings \
                 WHERE bot_id = 'bot-c16-id-distinct' AND connector_id = 'slack-c16'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read binding mode after rolled back downgrade");
    assert_eq!(rolled_back_mode, "send_with_approval");

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_conn_del BEFORE DELETE ON external_connectors \
             WHEN OLD.id = 'slack-c16' \
             BEGIN SELECT RAISE(ABORT, 'injected_delete_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install delete fail trigger");
    let (st_fail_del, _, _) = http_req(
        srv.port(),
        Method::DELETE,
        "/api/connectors/slack-c16",
        None,
    )
    .await;
    assert_eq!(st_fail_del, StatusCode::INTERNAL_SERVER_ERROR);
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_conn_del;")?;
        Ok(())
    })
    .expect("drop delete fail trigger");

    let (atom_send_st, atom_bot_st): (String, String) = db
        .with_conn(|conn| {
            let o: String = conn.query_row(
                "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                [&aid_atom],
                |r| r.get(0),
            )?;
            let b: String = conn.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                [&aid_atom],
                |r| r.get(0),
            )?;
            Ok((o, b))
        })
        .expect("read atomic statuses");
    assert_eq!(atom_send_st, "pending");
    assert_eq!(atom_bot_st, "approved");

    let (st_slug_exec, _, slug_exec_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_atom,
            "botId": "bot-c16-slug-distinct",
            "runId": "run-c16-atomic",
            "policyEpoch": ep_atom,
            "preview": p_atom
        })),
    )
    .await;
    assert_eq!(st_slug_exec, StatusCode::FORBIDDEN, "{slug_exec_err}");
    assert_eq!(slug_exec_err["error"]["code"], "binding_not_found");
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    let (st_del_by_slug, _, del_by_slug_resp) = http_req(
        srv.port(),
        Method::DELETE,
        "/api/connectors/bots/bot-c16-slug-distinct/bindings/slack-c16",
        None,
    )
    .await;
    assert_eq!(st_del_by_slug, StatusCode::OK, "{del_by_slug_resp}");
    assert_eq!(del_by_slug_resp["ok"], true);

    let (after_del_send_st, after_del_bot_st): (String, String) = db
        .with_conn(|conn| {
            let o: String = conn.query_row(
                "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                [&aid_atom],
                |r| r.get(0),
            )?;
            let b: String = conn.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                [&aid_atom],
                |r| r.get(0),
            )?;
            Ok((o, b))
        })
        .expect("read voided statuses after slug delete");
    assert_eq!(after_del_send_st, "void");
    assert_eq!(after_del_bot_st, "void");

    let (st_rebind_slug, _, _) = http_req(
        srv.port(),
        Method::PUT,
        "/api/connectors/bots/bot-c16-slug-distinct/bindings/slack-c16",
        Some(json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
    )
    .await;
    assert_eq!(st_rebind_slug, StatusCode::OK);

    let (st_replay_slug, _, replay_slug_err) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-c16/send-execute",
        Some(json!({
            "approvalId": aid_atom,
            "botId": "bot-c16-id-distinct",
            "runId": "run-c16-atomic",
            "policyEpoch": ep_atom,
            "preview": p_atom
        })),
    )
    .await;
    assert_eq!(st_replay_slug, StatusCode::CONFLICT, "{replay_slug_err}");
    assert_eq!(
        replay_slug_err["error"]["code"],
        "approval_already_consumed"
    );
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pa09_slack_connector_sync_management_and_chat_read_e2e() {
    let root = temp_root("pa09-slack-e2e");
    let (srv, _vault, _data_dir) =
        spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let upstream = spawn_mock_upstream().await;
    srv.set_connector_egress_override("mock-upstream.example:80", upstream.addr);

    let (st_create, _, body_create) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-pa09-e2e",
            "kind": "slack",
            "label": "Slack PA09 E2E",
            "apiBaseUrl": "http://mock-upstream.example/api",
            "scopes": ["channels:read"],
            "allowlist": {
                "allowlistedSenders": [],
                "allowlistedChannels": ["C1"]
            },
            "secrets": {
                "botToken": "xoxb-valid-slack-token-001"
            }
        })),
    )
    .await;
    assert_eq!(st_create, StatusCode::CREATED, "{body_create}");

    let (st_test, _, body_test) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-pa09-e2e/test",
        None,
    )
    .await;
    assert_eq!(st_test, StatusCode::OK, "{body_test}");
    assert_eq!(body_test["ok"], true);

    let (st_sync, _, body_sync) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors/slack-pa09-e2e/sync",
        None,
    )
    .await;
    assert_eq!(st_sync, StatusCode::OK, "{body_sync}");
    assert_eq!(body_sync["ok"], true);

    let db = srv.state().db.clone().expect("db");
    db.create_bot(&json!({
        "botId": "bot-pa09-e2e",
        "slug": "bot-pa09-e2e",
        "displayName": "PA09 E2E Bot",
        "agentHarness": "codex",
        "subagentConfig": {"mode": "off"}
    }))
    .unwrap();

    let (st_link, _, body_link) = http_req(
        srv.port(),
        Method::POST,
        "/api/personal-connections/slack-link",
        Some(json!({ "connectorId": "slack-pa09-e2e" })),
    )
    .await;
    assert_eq!(st_link, StatusCode::OK, "{body_link}");
    assert_eq!(body_link["authMode"], "bot_token");
    let conn_id = body_link["connectionId"].as_str().unwrap().to_owned();

    let (st_grant, _, body_grant) = http_req(
        srv.port(),
        Method::PUT,
        "/api/personal-connections/chat-permission",
        Some(json!({
            "botId": "bot-pa09-e2e",
            "connectorId": conn_id,
            "conversationId": "conv-bot-pa09-e2e",
            "operation": "channel.history",
            "allow": true
        })),
    )
    .await;
    assert_eq!(st_grant, StatusCode::OK, "{body_grant}");

    let (st_mgmt, _, body_mgmt) = http_req(
        srv.port(),
        Method::GET,
        "/api/personal-connections/management",
        None,
    )
    .await;
    assert_eq!(st_mgmt, StatusCode::OK, "{body_mgmt}");
    let row = body_mgmt["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["connectionId"] == conn_id)
        .unwrap();
    assert_eq!(row["authMode"], "bot_token");
    assert_eq!(row["status"], "insufficient_scope");
    assert!(
        row["remediation"]
            .as_str()
            .unwrap()
            .contains("channels:history")
    );
    assert_eq!(upstream.sent_messages.load(Ordering::SeqCst), 0);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn outbound_send_request_announces_its_approval_once_without_the_message() {
    let root = temp_root("send-live");
    let (srv, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let port = srv.port();
    let upstream = TcpListener::bind(("127.0.0.1", 0)).await.expect("upstream");
    srv.set_connector_egress_override(
        "connector.test.example:80",
        upstream.local_addr().expect("upstream addr"),
    );
    let (status, _, created) = http_req(
        port,
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-live",
            "kind": "slack",
            "label": "Slack Live",
            "accountLabel": "AcmeOps",
            "apiBaseUrl": "http://connector.test.example/api",
            "secrets": { "botToken": "xoxb-valid-slack-token-001" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    for (bot_id, mode) in [
        ("bot-live", "send_with_approval"),
        ("bot-readonly", "read_only"),
    ] {
        let (status, _, bot) = http_req(
            port,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "agentHarness": "codex",
                "subagentConfig": { "mode": "off" }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{bot}");
        let (status, _, bound) = http_req(
            port,
            Method::PUT,
            &format!("/api/connectors/bots/{bot_id}/bindings/slack-live"),
            Some(json!({ "mode": mode, "ownerOnlyChat": true })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{bound}");
    }

    let mut upgrade = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws request");
    upgrade.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("auth header"),
    );
    let (mut screen, _) = tokio_tungstenite::connect_async(upgrade)
        .await
        .expect("connect ws");
    let wait = std::time::Duration::from_secs(10);
    tokio::time::timeout(wait, screen.next())
        .await
        .expect("first frame")
        .expect("open socket")
        .expect("readable frame");

    let request_send = |bot_id: &'static str| async move {
        http_req(
            port,
            Method::POST,
            "/api/connectors/slack-live/send-request",
            Some(json!({
                "botId": bot_id,
                "runId": format!("run-{bot_id}"),
                "preview": {
                    "connectorId": "slack-live",
                    "kind": "slack",
                    "accountLabel": "AcmeOps",
                    "recipientsOrTarget": ["C_PRIVATE_TARGET"],
                    "subject": "Private subject line",
                    "bodyPreview": "Private body text",
                    "attachmentCount": 0,
                    "attachmentSha256s": []
                }
            })),
        )
        .await
    };
    let (status, _, refused) = request_send("bot-readonly").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, _, asked) = request_send("bot-live").await;
    assert_eq!(status, StatusCode::CREATED, "{asked}");
    let approval_id = asked["approvalId"].as_str().expect("approvalId");

    let (status, _, listed) = http_req(port, Method::GET, "/api/bots/approvals", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let cards = listed["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 1, "{listed}");
    assert_eq!(cards[0]["approvalId"], approval_id);

    let (status, _, denied) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-live/approvals/{approval_id}/deny"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{denied}");

    let mut events: Vec<Value> = Vec::new();
    while !events.iter().any(|ev| ev["type"] == "bot.approval.denied") {
        let frame = tokio::time::timeout(wait, screen.next())
            .await
            .expect("the denial reaches the open screen")
            .expect("open socket")
            .expect("readable frame");
        if let Message::Text(text) = frame {
            let frame: Value = serde_json::from_str(&text).expect("json frame");
            if frame["type"] == "events" {
                events.extend(frame["events"].as_array().expect("events").iter().cloned());
            }
        }
    }
    let sent = |kind: &str| -> Vec<&Value> {
        events
            .iter()
            .filter(|ev| ev["type"] == kind)
            .map(|ev| &ev["payload"])
            .collect()
    };
    assert_eq!(
        sent("connector.send_requested"),
        [&json!({
            "approvalId": approval_id,
            "connectorId": "slack-live",
            "botId": "bot-live",
            "runId": "run-bot-live"
        })]
    );
    assert_eq!(
        sent("bot.approval.created"),
        [&json!({
            "approvalId": approval_id,
            "botId": "bot-live",
            "runId": "run-bot-live",
            "actionId": asked["actionId"]
        })]
    );
    let raw = json!(events).to_string();
    for private in [
        "C_PRIVATE_TARGET",
        "Private subject line",
        "Private body text",
    ] {
        assert!(!raw.contains(private), "{private} leaked: {raw}");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

async fn signed_webhook(port: u16, kind: &str, secret: &str) -> (StatusCode, Value) {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let body = format!(r#"{{"event":"ping","id":"resave-{kind}-{seq}"}}"#);
    let sent_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        .to_string();
    let signature =
        hmac_sha256_lower_hex(secret.as_bytes(), format!("{sent_at}.{body}").as_bytes());
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/webhooks/{kind}"))
        .header("host", format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(CONTENT_TYPE, "application/json")
        .header("x-agentflow-timestamp", sent_at)
        .header("x-agentflow-signature", format!("sha256={signature}"))
        .body(Full::new(bytes::Bytes::from(body)))
        .expect("build webhook");
    let resp = sender.send_request(req).await.expect("send webhook");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read webhook body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn save_channel(port: u16, kind: &str, body: Value) -> Value {
    let (st, _, saved) = http_req(
        port,
        Method::PUT,
        &format!("/api/channels/connectors/{kind}"),
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{kind}: {saved}");
    saved
}

fn saved_secrets(vault: &ServerVault, connector_id: &str) -> Value {
    vault
        .get_secret(&format!("connector.{connector_id}"))
        .map_or(Value::Null, |raw| {
            serde_json::from_str(&raw).expect("secrets JSON")
        })
}

fn assert_not_on_disk(dir: &Path, secrets: &[&str]) {
    for entry in fs::read_dir(dir).expect("read data dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            assert_not_on_disk(&path, secrets);
            continue;
        }
        let raw = fs::read(&path).unwrap_or_default();
        for secret in secrets {
            assert!(
                !raw.windows(secret.len())
                    .any(|part| part == secret.as_bytes()),
                "{secret} is readable in {}",
                path.display()
            );
        }
    }
}

#[tokio::test]
async fn resaving_a_messenger_keeps_the_signing_secret_that_was_not_sent() {
    let root = temp_root("resave-signing");
    let (srv, vault, data_dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let port = srv.port();
    for (kind, token_name, signing_name) in [
        ("slack", "botToken", "signingSecret"),
        ("telegram", "botToken", "webhookSecretToken"),
        ("discord", "botToken", "webhookSecret"),
        ("whatsapp", "accessToken", "appSecret"),
    ] {
        let first = format!("plain-{kind}-signing-one");
        let second = format!("plain-{kind}-signing-two");
        let token = format!("plain-{kind}-token-one");
        let next_token = format!("plain-{kind}-token-two");
        let created = save_channel(
            port,
            kind,
            json!({ "mode": "webhook", (token_name): token, (signing_name): first }),
        )
        .await;
        assert_eq!(
            created["connector"]["timestampHeader"],
            "x-agentflow-timestamp"
        );
        let id = created["connector"]["id"].as_str().expect("id").to_string();

        let resaved = save_channel(
            port,
            kind,
            json!({ "connectorId": id, (token_name): next_token, (signing_name): "  " }),
        )
        .await;
        assert_eq!(saved_secrets(&vault, &id)[token_name], json!(next_token));
        assert_eq!(saved_secrets(&vault, &id)[signing_name], json!(first));
        let (st, answer) = signed_webhook(port, kind, &first).await;
        assert_eq!(st, StatusCode::OK, "{kind}: {answer}");
        let (st, answer) = signed_webhook(port, kind, &second).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{kind}: {answer}");

        let changed = save_channel(
            port,
            kind,
            json!({ "connectorId": id, (signing_name): second }),
        )
        .await;
        assert_eq!(saved_secrets(&vault, &id)[token_name], json!(next_token));
        let (st, answer) = signed_webhook(port, kind, &second).await;
        assert_eq!(st, StatusCode::OK, "{kind}: {answer}");
        let (st, answer) = signed_webhook(port, kind, &first).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{kind}: {answer}");

        let removed = save_channel(
            port,
            kind,
            json!({ "connectorId": id, (signing_name): null }),
        )
        .await;
        assert_eq!(
            saved_secrets(&vault, &id),
            json!({ (token_name): next_token })
        );
        assert_eq!(
            removed["connector"]["configuredSecretKeys"],
            json!([token_name])
        );
        let (st, answer) = signed_webhook(port, kind, &second).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{kind}: {answer}");
        assert_eq!(answer["error"]["code"], "webhook_not_configured");

        let (st, _, listed) = http_req(port, Method::GET, "/api/channels/connectors", None).await;
        assert_eq!(st, StatusCode::OK, "{listed}");
        let secrets = [&first, &second, &token, &next_token].map(String::as_str);
        for answer in [&created, &resaved, &changed, &removed, &listed] {
            let text = answer.to_string();
            assert!(
                secrets.iter().all(|secret| !text.contains(secret)),
                "{kind}"
            );
        }
        assert_not_on_disk(&data_dir, &secrets);
    }
    let (st, _, ingress) = http_req(port, Method::GET, "/api/webhooks/status", None).await;
    assert_eq!(st, StatusCode::OK, "{ingress}");
    assert_eq!(
        ingress["webhookIngress"]["timestampHeader"],
        "x-agentflow-timestamp"
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_new_signing_secret_wins_over_one_saved_under_another_name() {
    let root = temp_root("resave-names");
    let (srv, vault, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let port = srv.port();
    let old = "plain-older-name-secret";
    let new = "plain-newer-name-secret";
    save_channel(
        port,
        "slack",
        json!({ "mode": "webhook", "botToken": "xoxb-names", "webhookSecret": old }),
    )
    .await;
    save_channel(port, "slack", json!({ "signingSecret": new })).await;
    let (st, answer) = signed_webhook(port, "slack", new).await;
    assert_eq!(st, StatusCode::OK, "{answer}");
    let (st, answer) = signed_webhook(port, "slack", old).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{answer}");

    save_channel(port, "slack", json!({ "webhookSecret": old })).await;
    let (st, answer) = signed_webhook(port, "slack", new).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{answer}");
    save_channel(port, "slack", json!({ "webhookSecret": null })).await;
    for replaced in [old, new] {
        let (st, answer) = signed_webhook(port, "slack", replaced).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{answer}");
        assert_eq!(answer["error"]["code"], "webhook_not_configured");
    }

    for body in [
        json!({ "mode": "webhook", "botToken": "111:names", "webhookSecretToken": old }),
        json!({ "webhookSecret": new }),
    ] {
        save_channel(port, "telegram", body).await;
    }
    assert_eq!(
        saved_secrets(&vault, "telegram"),
        json!({ "botToken": "111:names", "webhookSecret": new })
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn saved_secrets_stay_with_their_own_connector_for_every_kind() {
    let root = temp_root("resave-kinds");
    let (srv, vault, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let port = srv.port();
    let save = |body: Value| async move {
        let (st, _, saved) = http_req(port, Method::POST, "/api/connectors", Some(body)).await;
        assert_eq!(st, StatusCode::CREATED, "{saved}");
    };
    for kind in EXTERNAL_CONNECTOR_KINDS {
        let id = format!("{kind}-own");
        let other = format!("{kind}-other");
        save(json!({ "id": id, "kind": kind, "secrets": { "first": "own-1", "notSeenBefore": "own-2" } }))
            .await;
        save(json!({ "id": other, "kind": kind, "secrets": { "first": "other-1" } })).await;
        save(json!({ "id": id, "kind": kind, "secrets": { "first": "own-3" } })).await;
        assert_eq!(
            saved_secrets(&vault, &id),
            json!({ "first": "own-3", "notSeenBefore": "own-2" })
        );
        assert_eq!(saved_secrets(&vault, &other), json!({ "first": "other-1" }));

        let next_kind = if kind == "slack" { "discord" } else { "slack" };
        save(json!({ "id": id, "kind": next_kind, "secrets": { "first": "own-4" } })).await;
        assert_eq!(saved_secrets(&vault, &id), json!({ "first": "own-4" }));

        save(json!({ "id": id, "label": "renamed" })).await;
        assert_eq!(saved_secrets(&vault, &id), json!({ "first": "own-4" }));
        save(json!({ "id": id, "kind": kind })).await;
        assert_eq!(saved_secrets(&vault, &id), Value::Null);
        save(json!({ "id": id, "kind": kind, "secrets": { "notSeenBefore": "own-5" } })).await;
        assert_eq!(
            saved_secrets(&vault, &id),
            json!({ "notSeenBefore": "own-5" })
        );
    }
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_plain_setting_sent_outside_the_secrets_replaces_the_one_saved_inside() {
    let root = temp_root("resave-plain");
    let (srv, vault, data_dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let port = srv.port();
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    for (kind, name) in [
        ("whatsapp", "phoneNumberId"),
        ("imap_smtp", "username"),
        ("imap_smtp", "imapHost"),
    ] {
        let id = format!("{kind}-{name}");
        for (second, value) in [
            (
                json!({ (name): "new-1", "secrets": { "password": "p2" } }),
                "new-1",
            ),
            (json!({ (name): "new-2" }), "new-2"),
            (json!({ "config": { (name): "new-3" } }), "new-3"),
        ] {
            for mut body in [
                json!({ "secrets": { (name): "old", "password": "p1", "keep": "k" } }),
                second,
            ] {
                body["id"] = json!(id);
                body["kind"] = json!(kind);
                let (st, _, saved) =
                    http_req(port, Method::POST, "/api/connectors", Some(body)).await;
                assert_eq!(st, StatusCode::CREATED, "{saved}");
            }
            let secrets = saved_secrets(&vault, &id);
            assert_eq!(secrets.get(name), None, "{kind} {name}");
            assert_eq!(secrets["keep"], "k", "{kind} {name}");
            let config: String = db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT config_json_nonsecret FROM external_connectors WHERE id = ?1",
                        [&id],
                        |row| row.get(0),
                    )
                    .map_err(Into::into)
                })
                .expect("config");
            let config: Value = serde_json::from_str(&config).expect("config JSON");
            assert_eq!(config[name], value, "{kind} {name}");
            assert_eq!(config["configuredSecretKeys"], json!(["keep", "password"]));
        }
    }
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn resaving_without_a_storage_choice_keeps_the_choice_made_before() {
    let root = temp_root("resave-storage");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (srv, vault, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    let port = srv.port();
    let secrets = ["plain-token-one", "plain-token-two", "plain-signing-one"];

    save_channel(
        port,
        "slack",
        json!({ "mode": "webhook", "botToken": secrets[0], "signingSecret": secrets[2] }),
    )
    .await;
    save_channel(port, "slack", json!({ "botToken": secrets[1] })).await;
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());

    save_channel(
        port,
        "slack",
        json!({ "botToken": secrets[0], "persistenceMode": "remember" }),
    )
    .await;
    save_channel(port, "slack", json!({ "botToken": secrets[1] })).await;
    assert_not_on_disk(&data_dir, &secrets);

    ks.set_read_failure(Some(KeyStoreError::Unavailable("locked".to_string())));
    let on_disk = fs::read(data_dir.join(VAULT_FILE_NAME)).expect("vault file");
    for refused in [
        json!({ "botToken": secrets[0] }),
        json!({ "botToken": secrets[0], "persistenceMode": "remember" }),
    ] {
        let (st, _, answer) = http_req(
            port,
            Method::PUT,
            "/api/channels/connectors/slack",
            Some(refused),
        )
        .await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
        assert_eq!(answer["error"]["code"], "vault_write_failed");
        assert!(
            secrets
                .iter()
                .all(|secret| !answer.to_string().contains(secret))
        );
        assert_eq!(saved_secrets(&vault, "slack")["botToken"], secrets[1]);
    }
    assert_eq!(
        fs::read(data_dir.join(VAULT_FILE_NAME)).expect("vault file"),
        on_disk
    );
    for rejected in [
        json!({ "persistenceMode": "memory_only", "transportMode": "bogus" }),
        json!({ "botToken": secrets[0], "persistenceMode": "memory_only", "transportMode": "bogus" }),
    ] {
        let (st, _, answer) = http_req(
            port,
            Method::PUT,
            "/api/channels/connectors/slack",
            Some(rejected),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(answer["error"]["code"], "invalid_transport_mode");
        assert_eq!(saved_secrets(&vault, "slack")["botToken"], secrets[1]);
        assert_eq!(
            fs::read(data_dir.join(VAULT_FILE_NAME)).expect("vault file"),
            on_disk
        );
    }
    assert_not_on_disk(&data_dir, &secrets);
    ks.set_read_failure(None);
    srv.shutdown().await;

    let (srv, vault, _) = spawn_test_server(&root, Arc::clone(&ks)).await;
    assert_eq!(
        saved_secrets(&vault, "slack"),
        json!({ "botToken": secrets[1], "signingSecret": secrets[2] })
    );
    let (st, answer) = signed_webhook(srv.port(), "slack", secrets[2]).await;
    assert_eq!(st, StatusCode::OK, "{answer}");
    save_channel(
        srv.port(),
        "slack",
        json!({ "botToken": secrets[0], "persistenceMode": "memory_only" }),
    )
    .await;
    assert_eq!(
        saved_secrets(&vault, "slack"),
        json!({ "botToken": secrets[0], "signingSecret": secrets[2] })
    );
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());

    save_channel(
        srv.port(),
        "slack",
        json!({ "botToken": secrets[0], "persistenceMode": "remember" }),
    )
    .await;
    assert!(data_dir.join(VAULT_FILE_NAME).exists());
    save_channel(
        srv.port(),
        "slack",
        json!({ "persistenceMode": "memory_only" }),
    )
    .await;
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());
    assert_eq!(saved_secrets(&vault, "slack")["signingSecret"], secrets[2]);
    srv.shutdown().await;

    let (srv, vault, _) = spawn_test_server(&root, ks).await;
    assert_eq!(saved_secrets(&vault, "slack"), Value::Null);
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_save_that_cannot_remove_the_remembered_value_changes_nothing() {
    let root = temp_root("forget-refused");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (srv, vault, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let row = |id: &str| -> (String, String, Option<String>, i64) {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT kind, config_json_nonsecret, vault_ref, updated_at \
                 FROM external_connectors WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(Into::into)
        })
        .expect("connector row")
    };
    let file = || fs::read(data_dir.join(VAULT_FILE_NAME)).expect("vault file");
    let remember = |id: &str, token: &str| {
        json!({
            "id": id,
            "kind": "slack",
            "secrets": { "botToken": token },
            "persistenceMode": "remember",
        })
    };
    let post = |port: u16, body: Value| async move {
        let (st, _, answer) = http_req(port, Method::POST, "/api/connectors", Some(body)).await;
        (st, answer)
    };
    let kept = json!({ "botToken": "kept-token-one" });
    let port = srv.port();
    for body in [
        remember("first", "kept-token-one"),
        remember("second", "kept-token-two"),
    ] {
        let (st, answer) = post(port, body).await;
        assert_eq!(st, StatusCode::CREATED, "{answer}");
    }
    let removals = [
        json!({ "id": "first", "persistenceMode": "memory_only" }),
        json!({ "id": "first", "persistenceMode": "memory_only", "secrets": { "botToken": "new-token" } }),
        json!({ "id": "first", "kind": "discord" }),
        json!({ "id": "first", "kind": "discord", "secrets": { "botToken": "new-token" } }),
    ];
    let (before_file, before_row) = (file(), row("first"));

    ks.set_read_failure(Some(KeyStoreError::Unavailable("locked".to_string())));
    let replacing = json!({
        "id": "first",
        "kind": "discord",
        "secrets": { "botToken": "new-token" },
        "persistenceMode": "remember",
    });
    for body in removals.iter().cloned().chain([replacing]) {
        let (st, answer) = post(port, body.clone()).await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{body} {answer}");
        assert_eq!(answer["error"]["code"], "vault_write_failed", "{body}");
        let message = answer["error"]["message"].as_str().expect("message");
        assert!(message.contains("다시 저장해 주세요"), "{message}");
        assert!(message.contains("열쇠"), "{message}");
        assert!(!answer.to_string().contains("token"), "{answer}");
        assert_eq!(saved_secrets(&vault, "first"), kept, "{body}");
        assert_eq!(file(), before_file, "{body}");
        assert_eq!(row("first"), before_row, "{body}");
    }
    for body in [
        json!({ "id": "never", "kind": "slack", "secrets": { "botToken": "memory-token" } }),
        json!({ "id": "never", "persistenceMode": "memory_only" }),
        json!({ "id": "never", "kind": "discord" }),
    ] {
        let (st, answer) = post(port, body).await;
        assert_eq!(st, StatusCode::CREATED, "{answer}");
    }
    assert_eq!(file(), before_file);
    ks.set_read_failure(None);
    srv.shutdown().await;

    let (srv, vault, _) = spawn_test_server(&root, Arc::clone(&ks)).await;
    let port = srv.port();
    assert_eq!(saved_secrets(&vault, "first"), kept);
    assert_eq!(file(), before_file);
    assert_eq!(row("first"), before_row);

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_conn_save BEFORE UPDATE ON external_connectors \
             BEGIN SELECT RAISE(ABORT, 'injected_save_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install save fail trigger");
    for body in &removals {
        let (st, answer) = post(port, body.clone()).await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{body} {answer}");
        assert_ne!(answer["error"]["code"], "vault_write_failed", "{body}");
        assert_eq!(saved_secrets(&vault, "first"), kept, "{body}");
        assert_eq!(row("first"), before_row, "{body}");
        assert_remembered_on_disk(&ks, &data_dir, "first", &kept);
        assert_remembered_on_disk(
            &ks,
            &data_dir,
            "second",
            &json!({ "botToken": "kept-token-two" }),
        );
    }
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_conn_save;")?;
        Ok(())
    })
    .expect("drop save fail trigger");

    let (st, answer) = post(port, removals[0].clone()).await;
    assert_eq!(st, StatusCode::CREATED, "{answer}");
    srv.shutdown().await;
    let (srv, vault, _) = spawn_test_server(&root, Arc::clone(&ks)).await;
    let port = srv.port();
    assert_eq!(saved_secrets(&vault, "first"), Value::Null);
    assert_eq!(
        saved_secrets(&vault, "second"),
        json!({ "botToken": "kept-token-two" })
    );

    for body in [
        json!({ "id": "second", "persistenceMode": "memory_only" }),
        remember("first", "kept-token-one"),
    ] {
        let (st, answer) = post(port, body).await;
        assert_eq!(st, StatusCode::CREATED, "{answer}");
    }
    let only = file();
    ks.set_read_failure(Some(KeyStoreError::Unavailable("locked".to_string())));
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_conn_save BEFORE UPDATE ON external_connectors \
             BEGIN SELECT RAISE(ABORT, 'injected_save_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install save fail trigger");
    for body in &removals {
        let (st, answer) = post(port, body.clone()).await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{body} {answer}");
        assert_eq!(saved_secrets(&vault, "first"), kept, "{body}");
        assert_eq!(file(), only, "{body}");
    }
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_conn_save;")?;
        Ok(())
    })
    .expect("drop save fail trigger");
    ks.set_read_failure(None);
    let (st, answer) = post(port, removals[2].clone()).await;
    assert_eq!(st, StatusCode::CREATED, "{answer}");
    assert_eq!(saved_secrets(&vault, "first"), Value::Null);
    srv.shutdown().await;

    let (srv, vault, _) = spawn_test_server(&root, ks).await;
    assert_eq!(saved_secrets(&vault, "first"), Value::Null);
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn assert_remembered_on_disk(
    ks: &Arc<InMemoryKeyStore>,
    data_dir: &Path,
    id: &str,
    expected: &Value,
) {
    let reopened = ServerVault::with_backends(
        Some(data_dir.to_path_buf()),
        ks.clone(),
        Arc::new(MapEnvLookup::empty()),
    );
    reopened.load_persisted().expect("load vault file");
    assert_eq!(&saved_secrets(&reopened, id), expected, "{id} on disk");
}

fn reopen_vault(
    srv: &RunningServer,
    data_dir: &Path,
    keystore: &Arc<InMemoryKeyStore>,
) -> Arc<ServerVault> {
    let vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.to_path_buf()),
        keystore.clone(),
        Arc::new(MapEnvLookup::empty()),
    ));
    let _ = vault.load_persisted();
    srv.replace_test_vault(Arc::clone(&vault));
    vault
}

fn gmail_start(persistence: &str, client_secret: &str) -> Value {
    json!({
        "kind": "gmail",
        "label": "Gmail Kept",
        "clientId": "google-client-id-1234",
        "clientSecret": client_secret,
        "mode": "paste_code",
        "persistenceMode": persistence,
        "authorizeUrl": "http://connector.test.example/oauth/authorize",
        "tokenUrl": "http://connector.test.example/oauth/token"
    })
}

fn gmail_complete(started: &Value) -> Value {
    let state = started["state"].as_str().expect("oauth state");
    json!({
        "state": state,
        "redirectUrl": format!("http://127.0.0.1/oauth/callback?code=authcode-123&state={state}")
    })
}

#[tokio::test]
async fn oauth_keeps_remembered_secrets_when_the_save_or_the_vault_file_fails() {
    let root = temp_root("oauth-kept");
    let ks = Arc::new(InMemoryKeyStore::new());
    let upstream = spawn_mock_upstream().await;
    let (srv, _, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    srv.set_connector_egress_override("connector.test.example:80", upstream.addr);
    let start_path = "/api/connectors/gmail-kept/oauth/start";
    let complete_path = "/api/connectors/gmail-kept/oauth/complete";
    let post =
        |path: &'static str, body: Value| http_req(srv.port(), Method::POST, path, Some(body));
    let kept = |vault: &ServerVault, expected: &str| {
        vault
            .get_secret("connector.gmail-kept")
            .is_some_and(|value| value.contains(expected))
    };

    let (status, _, started) =
        post(start_path, gmail_start("remember", "first-client-secret")).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let (status, _, done) = post(complete_path, gmail_complete(&started)).await;
    assert_eq!(status, StatusCode::OK, "{done}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_oauth_insert BEFORE INSERT ON external_connectors \
             BEGIN SELECT RAISE(ABORT, 'injected_upsert_failure'); END; \
             CREATE TRIGGER fail_oauth_update BEFORE UPDATE ON external_connectors \
             BEGIN SELECT RAISE(ABORT, 'injected_upsert_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install upsert fail triggers");
    for mode in ["remember", "memory_only"] {
        let vault = reopen_vault(&srv, &data_dir, &ks);
        let (status, _, started) =
            post(start_path, gmail_start(mode, "rejected-client-secret")).await;
        assert_eq!(status, StatusCode::OK, "{started}");
        let (status, _, refused) = post(complete_path, gmail_complete(&started)).await;
        assert!(status.is_server_error(), "{refused}");
        assert!(kept(&vault, "first-client-secret"), "{mode}");
        assert!(
            kept(&reopen_vault(&srv, &data_dir, &ks), "first-client-secret"),
            "{mode}"
        );
    }
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_oauth_insert; DROP TRIGGER fail_oauth_update;")?;
        Ok(())
    })
    .expect("drop upsert fail triggers");

    reopen_vault(&srv, &data_dir, &ks);
    let (status, _, started) =
        post(start_path, gmail_start("remember", "second-client-secret")).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    ks.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
    reopen_vault(&srv, &data_dir, &ks);
    let (status, _, refused) =
        post(start_path, gmail_start("remember", "locked-client-secret")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
    let (status, _, in_memory) = post(
        start_path,
        gmail_start("memory_only", "memory-client-secret"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{in_memory}");
    let (status, _, refused) = post(complete_path, gmail_complete(&started)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
    ks.set_read_failure(None);
    let (status, _, done) = post(complete_path, gmail_complete(&started)).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(kept(
        &reopen_vault(&srv, &data_dir, &ks),
        "second-client-secret"
    ));
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_remembered_save_without_an_old_vault_file_or_keystore_still_warns_and_succeeds() {
    let root = temp_root("no-vault-file");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (srv, _, data_dir) = spawn_test_server(&root, ks).await;
    let vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        Arc::new(UnavailableKeyStore),
        Arc::new(MapEnvLookup::empty()),
    ));
    srv.replace_test_vault(Arc::clone(&vault));
    let (status, _, saved) = http_req(
        srv.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "slack-nofile",
            "kind": "slack",
            "label": "Slack",
            "persistenceMode": "remember",
            "secrets": { "botToken": "synthetic-no-file-token" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(
        saved["vaultWarning"]["code"], "protected_storage_unavailable",
        "{saved}"
    );
    assert!(vault.get_secret("connector.slack-nofile").is_some());
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_keystore_locked_after_the_vault_was_read_refuses_remembered_connector_saves() {
    let root = temp_root("locked-after-read");
    let ks = Arc::new(InMemoryKeyStore::new());
    let upstream = spawn_mock_upstream().await;
    let (srv, vault, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    srv.set_connector_egress_override("connector.test.example:80", upstream.addr);
    let start_path = "/api/connectors/gmail-late/oauth/start";
    let complete_path = "/api/connectors/gmail-late/oauth/complete";
    let post =
        |path: &'static str, body: Value| http_req(srv.port(), Method::POST, path, Some(body));
    let slack = |id: &str, mode: &str, token: &str| {
        json!({
            "id": id,
            "kind": "slack",
            "label": "Slack",
            "persistenceMode": mode,
            "secrets": { "botToken": token }
        })
    };
    let (status, _, saved) = post(
        "/api/connectors",
        slack("slack-before", "remember", "synthetic-before-token"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let (status, _, started) =
        post(start_path, gmail_start("remember", "late-client-secret")).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let on_disk = fs::read(data_dir.join(VAULT_FILE_NAME)).expect("vault file");

    ks.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
    for (path, body) in [
        (
            "/api/connectors",
            slack("slack-after", "remember", "synthetic-after-token"),
        ),
        (
            "/api/connectors",
            slack("slack-before", "remember", "synthetic-replaced-token"),
        ),
        (start_path, gmail_start("remember", "other-client-secret")),
        (complete_path, gmail_complete(&started)),
    ] {
        let (status, _, refused) = post(path, body).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
        assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("열쇠 보관함을 풀고"), "{refused}");
    }
    assert!(
        vault
            .get_secret("connector.slack-before")
            .is_some_and(|value| value.contains("synthetic-before-token"))
    );
    assert!(vault.get_secret("connector.slack-after").is_none());
    assert!(vault.get_secret("connector.gmail-late").is_none());
    let (_, _, listed) = http_req(srv.port(), Method::GET, "/api/connectors", None).await;
    let listed = listed.to_string();
    assert!(!listed.contains("slack-after"), "{listed}");
    assert!(!listed.contains("gmail-late"), "{listed}");
    let (status, _, in_memory) = post(
        "/api/connectors",
        slack("slack-memory", "memory_only", "synthetic-memory-token"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{in_memory}");
    assert_eq!(
        fs::read(data_dir.join(VAULT_FILE_NAME)).expect("vault file"),
        on_disk
    );

    ks.set_read_failure(None);
    let (status, _, done) = post(complete_path, gmail_complete(&started)).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let reopened = reopen_vault(&srv, &data_dir, &ks);
    assert!(
        reopened
            .get_secret("connector.slack-before")
            .is_some_and(|value| value.contains("synthetic-before-token"))
    );
    assert!(reopened.get_secret("connector.gmail-late").is_some());
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_refused_remembered_save_says_what_to_fix_without_showing_the_key_setting() {
    let root = temp_root("refusal-reasons");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (srv, _, data_dir) = spawn_test_server(&root, Arc::clone(&ks)).await;
    let slack = json!({
        "id": "slack-reason",
        "kind": "slack",
        "label": "Slack",
        "persistenceMode": "remember",
        "secrets": { "botToken": "synthetic-reason-token" }
    });
    let post = || {
        http_req(
            srv.port(),
            Method::POST,
            "/api/connectors",
            Some(slack.clone()),
        )
    };
    let (status, _, saved) = post().await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");

    ks.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
    srv.replace_test_vault(Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        ks.clone(),
        Arc::new(MapEnvLookup::from_pairs([(
            "AFDESK_VAULT_KEY",
            "synthetic-wrong-key-value-7Q",
        )])),
    )));
    let (status, _, refused) = post().await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("서버를 다시 켜고 저장해 주세요"),
        "{refused}"
    );
    assert!(!refused.to_string().contains("synthetic-"), "{refused}");

    ks.set_read_failure(None);
    reopen_vault(&srv, &data_dir, &ks);
    let vault_file = data_dir.join(VAULT_FILE_NAME);
    fs::rename(&vault_file, root.join("moved-vault")).expect("move the file away");
    fs::create_dir(&vault_file).expect("put a folder in its place");
    let (status, _, refused) = post().await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(refused["error"]["code"], "vault_write_failed", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains(VAULT_FILE_NAME), "{refused}");
    assert!(message.contains("다시 저장해 주세요"), "{refused}");
    assert!(!refused.to_string().contains("synthetic-"), "{refused}");
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

struct PhoneRig {
    root: PathBuf,
    srv: RunningServer,
    upstream: MockUpstream,
    db: DeskDb,
}

impl PhoneRig {
    async fn start(label: &str) -> Self {
        let root = temp_root(label);
        let upstream = spawn_mock_upstream().await;
        let (srv, _, data_dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
        srv.set_connector_egress_override("connector.test.example:80", upstream.addr);
        let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
        let rig = Self {
            root,
            srv,
            upstream,
            db,
        };
        for (kind, base, secrets) in [
            ("slack", "/api", json!({ "botToken": SLACK_TOKEN })),
            ("threads", "", json!({ "accessToken": THREADS_TOKEN })),
        ] {
            rig.owner(
                Method::POST,
                "/api/connectors",
                json!({
                    "id": format!("{kind}-phone"),
                    "kind": kind,
                    "label": format!("{kind}-phone"),
                    "accountLabel": "AcmeOps",
                    "apiBaseUrl": format!("http://connector.test.example{base}"),
                    "secrets": secrets
                }),
                StatusCode::CREATED,
            )
            .await;
        }
        rig
    }

    async fn stop(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }

    async fn post(&self, token: &str, path: &str, body: &Value) -> (StatusCode, Value) {
        let (st, _, payload) = http_as(
            self.srv.port(),
            token,
            Method::POST,
            path,
            Some(body.clone()),
        )
        .await;
        (st, payload)
    }

    async fn owner(&self, method: Method, path: &str, body: Value, expected: StatusCode) -> Value {
        let (st, _, payload) = http_req(self.srv.port(), method, path, Some(body)).await;
        assert_eq!(st, expected, "{path}: {payload}");
        payload
    }

    async fn project(&self, name: &str) -> String {
        let repo = self.root.join(name);
        fs::create_dir_all(repo.join(".git")).expect("create repo");
        let created = self
            .owner(
                Method::POST,
                "/api/projects",
                json!({ "path": repo.to_string_lossy() }),
                StatusCode::CREATED,
            )
            .await;
        created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string()
    }

    async fn bot(&self, bot: &str, provider: &str, project_id: Option<&str>) {
        let mut body = json!({
            "botId": bot, "slug": bot, "displayName": bot, "agentHarness": provider,
            "subagentConfig": { "mode": "off" }, "projectId": project_id
        });
        if provider == "agy" {
            body["model"] = json!("gemini-4-neon");
        }
        self.owner(Method::POST, "/api/bots", body, StatusCode::CREATED)
            .await;
        for kind in ["slack", "threads"] {
            self.owner(
                Method::PUT,
                &format!("/api/connectors/bots/{bot}/bindings/{kind}-phone"),
                json!({ "mode": "send_with_approval", "ownerOnlyChat": true }),
                StatusCode::OK,
            )
            .await;
        }
    }

    async fn phone(&self, scope: &str, project_ids: &[&str]) -> String {
        let mut request = json!({ "scope": scope, "allowLoopback": true });
        if !project_ids.is_empty() {
            request["projectIds"] = json!(project_ids);
        }
        let issued = self
            .owner(
                Method::POST,
                "/api/network/mobile-pair",
                request,
                StatusCode::OK,
            )
            .await;
        let (st, exchanged) = self
            .post(
                "",
                "/api/auth/pair/exchange",
                &json!({ "code": issued["code"], "deviceName": "test phone", "scope": scope }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("session token")
            .to_string()
    }

    async fn card(&self, token: &str, approval_id: &str) -> Value {
        let (st, _, list) = http_as(
            self.srv.port(),
            token,
            Method::GET,
            "/api/bots/approvals",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list}");
        list["cards"]
            .as_array()
            .expect("cards")
            .iter()
            .find(|card| card["approvalId"] == approval_id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    async fn requested(&self, bot: &str, target: &str, text: &str) -> Value {
        self.requested_on("slack", bot, target, text).await
    }

    async fn requested_on(&self, kind: &str, bot: &str, target: &str, text: &str) -> Value {
        let requested = self
            .owner(
                Method::POST,
                &format!("/api/connectors/{kind}-phone/send-request"),
                json!({
                    "botId": bot,
                    "runId": format!("run-{bot}"),
                    "preview": {
                        "connectorId": format!("{kind}-phone"),
                        "kind": kind,
                        "accountLabel": "AcmeOps",
                        "recipientsOrTarget": [target],
                        "bodyPreview": text,
                        "attachmentCount": 0,
                        "attachmentSha256s": []
                    }
                }),
                StatusCode::CREATED,
            )
            .await;
        let card = self
            .card(TOKEN, requested["approvalId"].as_str().expect("approvalId"))
            .await;
        assert_eq!(card["status"], "pending", "{card}");
        card
    }

    async fn approve(&self, token: &str, card: &Value) {
        let (st, issued) = self
            .post(
                token,
                "/api/bots/tickets/issue",
                &json!({
                    "approvalId": card["approvalId"],
                    "action": "approve",
                    "payloadSha256": card["payloadSha256"],
                    "policyEpoch": card["policyEpoch"],
                    "channel": "mobile"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{issued}");
        let (st, dispatched) = self
            .post(
                token,
                "/api/bots/tickets/dispatch",
                &json!({ "kind": "ticket", "ticket": issued["ticket"] }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{dispatched}");
    }

    async fn send(&self, token: &str, card: &Value) -> (StatusCode, Value) {
        let connector = card["sendPreview"]["connectorId"]
            .as_str()
            .expect("connectorId");
        let path = format!("/api/connectors/{connector}/send-execute");
        self.post(token, &path, &send_body(card)).await
    }

    async fn approved_on(&self, token: &str, kind: &str, bot: &str, text: &str) -> Value {
        let card = self.requested_on(kind, bot, "C_ALLOWED", text).await;
        self.approve(token, &card).await;
        card
    }

    fn claim(&self, card: &Value) {
        let said = |key: &str| card[key].as_str().expect("card text").to_string();
        self.db
            .claim_outbound_send_approval(&ClaimOutboundSendInput {
                approval_id: said("approvalId"),
                connector_id: "slack-phone".to_string(),
                bot_id: said("botId"),
                run_id: said("runId"),
                policy_epoch: card["policyEpoch"].as_i64().expect("policyEpoch"),
                estop_epoch: None,
                payload_sha256: said("payloadSha256"),
                effect_id: format!("eff_{}", said("approvalId")),
            })
            .expect("start to send");
    }

    async fn stop_everything(&self) {
        self.owner(
            Method::POST,
            "/api/bots/estop",
            json!({ "reason": "stop" }),
            StatusCode::OK,
        )
        .await;
    }

    fn waiting_cards(&self) -> i64 {
        self.db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_approvals WHERE status = 'pending'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("waiting cards")
    }

    fn stored_texts(&self) -> String {
        self.db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COALESCE((SELECT group_concat(payload) FROM events), '') || \
                     COALESCE((SELECT group_concat(last_error) FROM external_connectors), '')",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("stored texts")
    }

    fn sent(&self) -> usize {
        self.upstream.sent_messages.load(Ordering::SeqCst)
    }
}

const SEND_PATH: &str = "/api/connectors/slack-phone/send-execute";

fn send_body(card: &Value) -> Value {
    json!({
        "approvalId": card["approvalId"],
        "botId": card["botId"],
        "runId": card["runId"],
        "policyEpoch": card["policyEpoch"],
        "preview": card["sendPreview"],
        "requestAgainOnFailure": true
    })
}

#[tokio::test]
async fn a_phone_sends_an_approved_message_once_for_every_provider() {
    let rig = PhoneRig::start("phone-once").await;
    let phone = rig.phone("mobile:standard", &[]).await;
    for (sent_before, provider) in ["claude", "codex", "agy", "unseen-provider"]
        .into_iter()
        .enumerate()
    {
        let bot = format!("bot-{provider}");
        let known = if provider == "unseen-provider" {
            "codex"
        } else {
            provider
        };
        rig.bot(&bot, known, None).await;
        if provider != known {
            rig.db
                .with_conn(|conn| {
                    let changed = conn.execute(
                        "UPDATE desk_flags SET value = json_set(value, '$.harness', ?1) \
                         WHERE key = ?2",
                        [provider, &format!("bot_provider_pref:{bot}")],
                    )?;
                    assert_eq!(changed, 1);
                    Ok(())
                })
                .expect("set unseen provider");
        }
        let card = rig.requested(&bot, "C_ALLOWED", "Hello from the bot").await;
        let (st, early) = rig.send(&phone, &card).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{early}");
        assert_eq!(early["error"]["code"], "approval_not_approved", "{early}");
        rig.approve(&phone, &card).await;
        assert_eq!(rig.sent(), sent_before, "approving alone sends nothing");
        let waiting = rig
            .card(&phone, card["approvalId"].as_str().expect("approvalId"))
            .await;
        assert_eq!(waiting["status"], "approved", "{waiting}");

        let (first, second, from_mac) = tokio::join!(
            rig.send(&phone, &card),
            rig.send(&phone, &card),
            rig.send(TOKEN, &card)
        );
        let (sent, repeated): (Vec<_>, Vec<_>) = [first, second, from_mac]
            .into_iter()
            .partition(|(st, _)| *st == StatusCode::OK);
        assert_eq!(sent.len(), 1, "{provider}: {sent:?} {repeated:?}");
        let again = rig.send(&phone, &card).await;
        for (st, body) in repeated.into_iter().chain([again]) {
            assert_eq!(st, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["error"]["code"], "approval_already_consumed", "{body}");
            assert_eq!(body["delivery"]["state"], "sent", "{body}");
            assert_eq!(body["delivery"]["effectId"], sent[0].1["effectId"]);
            assert_eq!(body["delivery"]["deliveredAt"], sent[0].1["deliveredAt"]);
        }
        assert_eq!(rig.sent(), sent_before + 1, "{provider}");
        assert!(
            rig.card(&phone, card["approvalId"].as_str().expect("approvalId"))
                .await
                .is_null(),
            "{provider}: a sent card is gone"
        );
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_phone_cannot_send_anything_else() {
    let rig = PhoneRig::start("phone-gates").await;
    let allowed_project = rig.project("repo-allowed").await;
    let other_project = rig.project("repo-other").await;
    rig.bot("bot-allowed", "codex", Some(&allowed_project))
        .await;
    rig.bot("bot-other", "codex", Some(&other_project)).await;
    rig.bot("bot-free", "codex", None).await;
    let standard = rig.phone("mobile:standard", &[]).await;
    let limited = rig.phone("mobile:standard", &[&allowed_project]).await;
    let readonly = rig.phone("mobile:readonly", &[]).await;

    let allowed = rig.requested("bot-allowed", "C_ALLOWED", "Allowed").await;
    let other = rig.requested("bot-other", "C_ALLOWED", "Other").await;
    let free = rig.requested("bot-free", "C_ALLOWED", "Free").await;
    for card in [&allowed, &other, &free] {
        rig.approve(TOKEN, card).await;
    }

    let (st, refused) = rig.send(&readonly, &allowed).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");
    for path in [
        "/api/connectors",
        "/api/connectors/slack-phone/test",
        "/api/connectors/slack-phone/sync",
        "/api/connectors/slack-phone/send-request",
    ] {
        let (st, refused) = rig.post(&standard, path, &send_body(&allowed)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {refused}");
    }

    let mut missing = send_body(&allowed);
    missing["approvalId"] = json!("send_missing");
    let as_bot = |card: &Value, bot: &str| {
        let mut body = send_body(card);
        body["botId"] = json!(bot);
        body
    };
    let nowhere = rig.post(&limited, SEND_PATH, &missing).await;
    assert_eq!(nowhere.0, StatusCode::NOT_FOUND, "{}", nowhere.1);
    assert_eq!(nowhere.1["error"]["code"], "approval_not_found");
    for hidden in [
        send_body(&other),
        as_bot(&other, "bot-allowed"),
        as_bot(&other, "bot-missing"),
        as_bot(&allowed, "bot-other"),
        as_bot(&allowed, "bot-missing"),
        as_bot(&allowed, "bot-free"),
    ] {
        assert_eq!(rig.post(&limited, SEND_PATH, &hidden).await, nowhere);
    }

    for (pointer, value, code) in [
        ("/preview/bodyPreview", "Changed", "payload_hash_mismatch"),
        (
            "/preview/recipientsOrTarget/0",
            "C_ELSEWHERE",
            "payload_hash_mismatch",
        ),
        ("/runId", "run-elsewhere", "approval_scope_mismatch"),
    ] {
        let mut changed = send_body(&allowed);
        *changed.pointer_mut(pointer).expect("field") = json!(value);
        let (st, refused) = rig.post(&standard, SEND_PATH, &changed).await;
        assert_eq!(st, StatusCode::CONFLICT, "{pointer}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{pointer}: {refused}");
    }

    let denied = rig.requested("bot-allowed", "C_ALLOWED", "Denied").await;
    let (st, answer) = rig
        .post(
            &standard,
            &format!(
                "/api/bots/approvals/{}/deny",
                denied["approvalId"].as_str().expect("approvalId")
            ),
            &json!({}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{answer}");
    let (st, refused) = rig.send(&standard, &denied).await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["delivery"]["state"], "not_sent", "{refused}");
    assert_eq!(rig.sent(), 0, "nothing left while requests were refused");

    for (sent_before, card) in [&allowed, &free].into_iter().enumerate() {
        let (st, sent) = rig.send(&limited, card).await;
        assert_eq!(st, StatusCode::OK, "{sent}");
        assert_eq!(rig.sent(), sent_before + 1);
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_rejected_send_shows_the_reason_and_asks_again() {
    let rig = PhoneRig::start("phone-reject").await;
    rig.bot("bot-reject", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    let card = rig.requested("bot-reject", "C_MISSING", "Hello").await;
    rig.approve(&phone, &card).await;

    let (st, failed) = rig.send(&phone, &card).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{failed}");
    assert_eq!(failed["error"]["code"], "delivery_failed");
    assert_eq!(
        failed["error"]["message"],
        "slack API error: channel_not_found"
    );
    assert_eq!(failed["delivery"]["state"], "not_sent");
    assert_eq!(failed["delivery"]["reasonCode"], "channel_not_found");
    let retry_id = failed["delivery"]["retryApprovalId"]
        .as_str()
        .expect("retryApprovalId");
    assert_ne!(card["approvalId"], retry_id);
    let (st, repeated) = rig.send(&phone, &card).await;
    assert_eq!(st, StatusCode::CONFLICT, "{repeated}");
    assert_eq!(repeated["delivery"], failed["delivery"]);
    assert_eq!(rig.sent(), 1, "the same approval is tried once");

    let retry = rig.card(&phone, retry_id).await;
    assert_eq!(retry["status"], "pending", "{retry}");
    assert_eq!(retry["sendPreview"], card["sendPreview"]);
    let (st, early) = rig.send(&phone, &retry).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{early}");
    assert_eq!(early["error"]["code"], "approval_not_approved");
    assert_eq!(rig.sent(), 1, "a person approves the retry first");
    rig.approve(&phone, &retry).await;
    let mut plain = send_body(&retry);
    plain["requestAgainOnFailure"] = json!(false);
    let (st, failed) = rig.post(&phone, SEND_PATH, &plain).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{failed}");
    assert_eq!(failed["delivery"]["state"], "not_sent");
    assert!(
        failed["delivery"].get("retryApprovalId").is_none(),
        "{failed}"
    );
    assert_eq!(rig.sent(), 2);

    for (target, reason_code) in [
        ("C_FAIL_500", "http_500"),
        ("C_PAGE", "upstream_unconfirmed"),
    ] {
        let unclear = rig.requested("bot-reject", target, "Unclear").await;
        rig.approve(&phone, &unclear).await;
        let (st, failed) = rig.send(&phone, &unclear).await;
        assert_eq!(st, StatusCode::BAD_GATEWAY, "{failed}");
        assert_eq!(failed["delivery"]["state"], "unknown", "{failed}");
        assert_eq!(failed["delivery"]["reasonCode"], reason_code, "{failed}");
        assert!(
            failed["delivery"].get("retryApprovalId").is_none(),
            "an unclear result is not sent twice: {failed}"
        );
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_stopped_bot_gets_no_new_card_and_a_finished_send_keeps_its_answer() {
    let rig = PhoneRig::start("phone-stopped").await;
    rig.bot("bot-stopped", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    let sent_card = rig
        .approved_on(&phone, "slack", "bot-stopped", "Already sent")
        .await;
    let (st, sent) = rig.send(&phone, &sent_card).await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let mut started = Vec::new();
    for text in ["Active", "Paused", "Stopped"] {
        let card = rig.approved_on(&phone, "slack", "bot-stopped", text).await;
        rig.claim(&card);
        started.push(card);
    }
    let fail = |card: &Value| {
        let delivery = rig
            .db
            .fail_outbound_send(&FailedOutboundSend {
                approval_id: card["approvalId"].as_str().expect("approvalId").to_string(),
                connector_id: "slack-phone".to_string(),
                reason_code: "channel_not_found".to_string(),
                reason: "slack API error: channel_not_found".to_string(),
                nothing_was_sent: true,
                request_again: true,
            })
            .expect("record the failure");
        assert_eq!(delivery.state, DeliveryState::NotSent);
        delivery.retry_approval_id
    };
    let bot_state = |state: &str| {
        rig.db
            .with_conn(|conn| {
                let changed = conn.execute(
                    "UPDATE bots SET state = ?1 WHERE bot_id = 'bot-stopped'",
                    [state],
                )?;
                assert_eq!(changed, 1);
                Ok(())
            })
            .expect("set bot state");
    };
    assert!(fail(&started[0]).is_some(), "an active bot asks again");
    assert_eq!(rig.waiting_cards(), 1);
    bot_state("paused");
    assert_eq!(fail(&started[1]), None, "a paused bot does not ask");
    bot_state("active");
    rig.stop_everything().await;
    assert_eq!(fail(&started[2]), None, "nothing asks after the stop");
    assert_eq!(rig.waiting_cards(), 0);

    rig.owner(
        Method::PUT,
        "/api/connectors/bots/bot-stopped/bindings/slack-phone",
        json!({ "mode": "read_only", "ownerOnlyChat": true }),
        StatusCode::CONFLICT,
    )
    .await;
    rig.db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_channel_bindings SET mode = 'read_only' WHERE bot_id = 'bot-stopped'",
                [],
            )?;
            Ok(())
        })
        .expect("make the binding read only");
    for (card, state) in [(&sent_card, "sent"), (&started[2], "not_sent")] {
        let (st, answer) = rig.send(&phone, card).await;
        assert_eq!(st, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["error"]["code"], "approval_already_consumed");
        assert_eq!(answer["delivery"]["state"], state, "{answer}");
    }
    assert_eq!(rig.sent(), 1);
    rig.stop().await;
}

#[tokio::test]
async fn a_threads_post_that_is_never_ready_is_given_up_before_the_mac_stops_waiting() {
    let rig = PhoneRig::start("threads-never").await;
    rig.srv.set_test_outbound_delivery_timings(
        Some(std::time::Duration::from_millis(150)),
        Some(std::time::Duration::from_millis(20)),
    );
    rig.bot("bot-never", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    let card = rig
        .approved_on(&phone, "threads", "bot-never", "T_NEVER")
        .await;
    let started = tokio::time::Instant::now();
    let (st, answer) = rig.send(&phone, &card).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(28));
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{answer}");
    assert_eq!(answer["delivery"]["state"], "not_sent", "{answer}");
    assert_eq!(
        answer["delivery"]["reasonCode"],
        "threads_container_not_ready"
    );
    assert!(answer["delivery"].get("retryApprovalId").is_some());
    assert_eq!(rig.sent(), 0, "a post that is not ready is not published");
    rig.stop().await;
}

#[tokio::test]
async fn a_send_finishes_when_the_phone_loses_its_connection() {
    let rig = PhoneRig::start("phone-lost").await;
    rig.bot("bot-lost", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    let card = rig.requested("bot-lost", "C_SLOW", "Hello").await;
    rig.approve(&phone, &card).await;

    let body = send_body(&card).to_string();
    let mut lost = TcpStream::connect(("127.0.0.1", rig.srv.port()))
        .await
        .expect("connect");
    lost.write_all(
        format!(
            "POST {SEND_PATH} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {phone}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            rig.srv.port(),
            body.len()
        )
        .as_bytes(),
    )
    .await
    .expect("send request");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while rig.sent() == 0 {
        assert!(tokio::time::Instant::now() < deadline, "never dispatched");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    drop(lost);

    let (st, repeated) = rig.send(&phone, &card).await;
    assert_eq!(st, StatusCode::CONFLICT, "{repeated}");
    assert_eq!(repeated["delivery"]["state"], "sent", "{repeated}");
    assert_eq!(rig.sent(), 1);
    rig.stop().await;
}

#[tokio::test]
async fn a_threads_post_is_sent_only_when_it_is_published() {
    let rig = PhoneRig::start("threads-publish").await;
    rig.srv
        .set_test_outbound_delivery_timings(None, Some(std::time::Duration::from_millis(20)));
    rig.bot("bot-threads", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    for (published, (case, status, state, reason_code)) in [
        ("READY", StatusCode::OK, "sent", ""),
        ("LATER", StatusCode::OK, "sent", ""),
        ("REFUSED", StatusCode::BAD_GATEWAY, "not_sent", "http_400"),
        (
            "LOST",
            StatusCode::BAD_GATEWAY,
            "unknown",
            "upstream_unreachable",
        ),
        (
            "SILENT",
            StatusCode::BAD_GATEWAY,
            "unknown",
            "threads_post_id_missing",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let card = rig
            .approved_on(&phone, "threads", "bot-threads", &format!("T_{case}"))
            .await;
        let (st, answer) = rig.send(&phone, &card).await;
        assert_eq!(st, status, "{case}: {answer}");
        if state == "sent" {
            assert_eq!(answer["externalMessageId"], format!("post_{case}"));
        } else {
            assert_eq!(answer["delivery"]["state"], state, "{case}: {answer}");
            assert_eq!(answer["delivery"]["reasonCode"], reason_code, "{case}");
            assert_eq!(
                answer["delivery"].get("retryApprovalId").is_some(),
                state == "not_sent",
                "{case}: {answer}"
            );
        }
        let (st, repeated) = rig.send(&phone, &card).await;
        assert_eq!(st, StatusCode::CONFLICT, "{case}: {repeated}");
        assert_eq!(repeated["delivery"]["state"], state, "{case}: {repeated}");
        assert_eq!(rig.sent(), published + 1, "{case}: published once");
    }

    let broken = rig
        .approved_on(&phone, "threads", "bot-threads", "T_BROKEN")
        .await;
    let (st, answer) = rig.send(&phone, &broken).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{answer}");
    assert_eq!(answer["delivery"]["state"], "not_sent", "{answer}");
    assert_eq!(
        answer["delivery"]["reason"],
        "threads could not prepare the post: FAILED_PROCESSING_TEXT"
    );
    assert_eq!(rig.sent(), 5, "a post that was not ready is not published");

    let stopped = rig
        .approved_on(&phone, "threads", "bot-threads", "T_LATER_STOP")
        .await;
    let (stopped_answer, ()) = tokio::join!(rig.send(&phone, &stopped), async {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        while !rig
            .upstream
            .seen_requests
            .lock()
            .expect("seen")
            .iter()
            .any(|request| request.path.starts_with("/v1.0/c_LATER_STOP"))
        {
            assert!(tokio::time::Instant::now() < deadline, "never checked");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        rig.stop_everything().await;
        rig.upstream
            .later_stop_finished
            .store(true, Ordering::SeqCst);
    });
    assert_eq!(
        stopped_answer.1["delivery"]["reasonCode"], "gate_closed_before_dispatch",
        "{}",
        stopped_answer.1
    );
    assert_eq!(stopped_answer.1["delivery"]["state"], "not_sent");
    assert!(
        stopped_answer.1["delivery"]
            .get("retryApprovalId")
            .is_none()
    );
    assert_eq!(rig.waiting_cards(), 0, "a stop leaves no new card");
    let (st, repeated) = rig.send(&phone, &stopped).await;
    assert_eq!(st, StatusCode::CONFLICT, "{repeated}");
    assert_eq!(repeated["delivery"], stopped_answer.1["delivery"]);
    assert_eq!(rig.sent(), 5, "nothing is published after the stop");
    {
        let requests = rig.upstream.seen_requests.lock().expect("seen");
        assert!(
            requests
                .iter()
                .all(|request| request.auth == format!("Bearer {THREADS_TOKEN}"))
        );
        let created = requests
            .iter()
            .find(|request| request.path == "/v1.0/me/threads")
            .expect("container request");
        assert_eq!(created.body, "media_type=TEXT&text=T_READY");
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_messenger_error_never_shows_a_token_or_an_address() {
    let rig = PhoneRig::start("phone-leak").await;
    rig.bot("bot-leak", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    for (kind, target, text, reason) in [
        (
            "slack",
            "C_LEAK",
            "Hello",
            "slack API error: upstream_rejected",
        ),
        ("threads", "me", "T_LEAK", "Upstream returned HTTP 400"),
    ] {
        let card = rig.requested_on(kind, "bot-leak", target, text).await;
        rig.approve(&phone, &card).await;
        let (st, failed) = rig.send(&phone, &card).await;
        assert_eq!(st, StatusCode::BAD_GATEWAY, "{failed}");
        assert_eq!(failed["delivery"]["reason"], reason, "{failed}");
        assert_eq!(failed["error"]["message"], reason, "{failed}");
        let (_, repeated) = rig.send(&phone, &card).await;
        assert_eq!(repeated["delivery"]["reason"], reason, "{repeated}");
        let shown = format!("{failed}{repeated}{}", rig.stored_texts());
        for hidden in [SLACK_TOKEN, THREADS_TOKEN, LEAKED_HOST] {
            assert!(!shown.contains(hidden), "{kind} shows {hidden}");
        }
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_send_cut_off_by_a_restart_is_unknown_and_never_repeated() {
    let mut rig = PhoneRig::start("phone-restart").await;
    rig.bot("bot-restart", "codex", None).await;
    let phone = rig.phone("mobile:standard", &[]).await;
    let finished = rig
        .approved_on(&phone, "slack", "bot-restart", "Done")
        .await;
    let (st, sent) = rig.send(&phone, &finished).await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let cut_off = rig
        .approved_on(&phone, "slack", "bot-restart", "Cut off")
        .await;
    rig.claim(&cut_off);

    rig.srv.shutdown().await;
    let (srv, _, _) = spawn_test_server(&rig.root, Arc::new(InMemoryKeyStore::new())).await;
    srv.set_connector_egress_override("connector.test.example:80", rig.upstream.addr);
    rig.srv = srv;
    let phone = rig.phone("mobile:standard", &[]).await;
    for token in [phone.as_str(), TOKEN, phone.as_str()] {
        let (st, answer) = rig.send(token, &cut_off).await;
        assert_eq!(st, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["error"]["code"], "approval_already_consumed");
        assert_eq!(answer["delivery"]["state"], "unknown", "{answer}");
        assert_eq!(answer["delivery"]["reasonCode"], "result_not_recorded");
        assert!(answer["delivery"].get("retryApprovalId").is_none());
        let (st, answer) = rig.send(token, &finished).await;
        assert_eq!(st, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["delivery"]["state"], "sent", "{answer}");
        assert_eq!(answer["delivery"]["effectId"], sent["effectId"]);
    }
    assert_eq!(rig.sent(), 1, "a restart sends nothing again");
    rig.stop().await;
}

#[tokio::test]
async fn connections_capabilities_endpoint_enforces_auth_and_exposes_real_matrix() {
    let rig = PhoneRig::start("conn-caps").await;
    let port = rig.srv.port();

    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let unauth_req = Request::builder()
        .method(Method::GET)
        .uri("/api/connections/capabilities")
        .header("host", format!("127.0.0.1:{port}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("build req");
    let unauth_resp = sender.send_request(unauth_req).await.expect("send req");
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut post_sender, post_conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = post_conn.await;
    });
    let post_req = Request::builder()
        .method(Method::POST)
        .uri("/api/connections/capabilities")
        .header("host", format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(bytes::Bytes::from_static(b"{}")))
        .expect("build req");
    let post_resp = post_sender.send_request(post_req).await.expect("send req");
    assert_eq!(post_resp.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        post_resp
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        post_resp
            .headers()
            .get(http::header::ALLOW)
            .and_then(|v| v.to_str().ok()),
        Some("GET")
    );

    let project_id = rig.project("caps-proj").await;
    let standard = rig.phone("mobile:standard", &[]).await;
    let project_scoped = rig.phone("mobile:standard", &[project_id.as_str()]).await;
    let readonly = rig.phone("mobile:readonly", &[]).await;
    let project_readonly = rig.phone("mobile:readonly", &[project_id.as_str()]).await;

    for token in [
        TOKEN,
        standard.as_str(),
        project_scoped.as_str(),
        readonly.as_str(),
        project_readonly.as_str(),
    ] {
        let (st, cache_ctrl, body) = http_as(
            port,
            token,
            Method::GET,
            "/api/connections/capabilities",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(cache_ctrl.as_deref(), Some("no-store"));

        let channels = body["channels"].as_array().expect("channels array");
        let by_id = |id: &str| {
            channels
                .iter()
                .find(|entry| entry["id"] == id)
                .unwrap_or_else(|| panic!("missing channel {id}"))
        };

        assert_eq!(by_id("gmail")["canSendAfterApproval"], true);
        assert_eq!(by_id("gmail")["canDraft"], true);
        assert_eq!(by_id("imap")["canSendAfterApproval"], false);
        assert_eq!(by_id("imap")["supportsSmtp"], false);
        assert_eq!(by_id("imap")["readOnlyMode"], true);
        assert_eq!(by_id("threads")["canSendAfterApproval"], true);
        assert_eq!(by_id("threads")["readOnlyMode"], false);
        assert_eq!(by_id("threads")["canDraft"], false);
        assert_eq!(by_id("linkedin")["canReceive"], false);
        assert_eq!(by_id("x")["canReceive"], false);
        assert_eq!(by_id("telegram")["supportsAutoIngest"], true);
        assert_eq!(body["mcp"]["desktopOnlyInstall"], true);
        assert_eq!(
            body["mcp"]["scopeModes"],
            json!(["all_allowed_bots", "selected_bots_only"])
        );
        assert_eq!(body["externalBots"]["pairingSupported"], false);
        assert_eq!(body["externalBots"]["optInDefaultOff"], true);
        assert_eq!(
            body["externalBots"]["fixedSecurityLocks"],
            json!(["read_only", "no_tools", "no_host_access"])
        );
        assert_eq!(body["externalBots"]["oneClickRevoke"], true);
        assert_eq!(
            body["externalBots"]["catalog"],
            json!([
                { "id": "muse_ai", "status": "planned" },
                { "id": "pickle", "status": "planned" }
            ])
        );
    }

    rig.srv
        .set_test_external_paired_bots_config(PairedBotConfig {
            enabled: true,
            ..PairedBotConfig::default()
        })
        .expect("enable paired bots");

    for token in [
        TOKEN,
        standard.as_str(),
        project_scoped.as_str(),
        readonly.as_str(),
        project_readonly.as_str(),
    ] {
        let (st, cache_ctrl, body) = http_as(
            port,
            token,
            Method::GET,
            "/api/connections/capabilities",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(cache_ctrl.as_deref(), Some("no-store"));
        assert_eq!(body["externalBots"]["pairingSupported"], true);
        assert_eq!(body["externalBots"]["optInDefaultOff"], true);
    }

    rig.stop().await;
}
