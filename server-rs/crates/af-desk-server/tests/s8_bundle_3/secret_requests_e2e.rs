#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::secret_requests::{
    CreateSecretRequestInput, SECRET_REQUEST_EVENT_UPDATED, SECRET_REQUEST_STATUS_CANCELLED,
    SECRET_REQUEST_STATUS_DECLINED, SECRET_REQUEST_STATUS_PENDING, SECRET_REQUEST_STATUS_SAVED,
    SECRET_REQUEST_STATUS_TIMED_OUT, SecretRequestFieldSpec, SecretRequestRecord,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::mcp_call_deadline::CallDeadlineFitting;
use af_desk_server::providers::{McpCallDeadline, SupportedProvider};
use af_desk_server::secret_requests::{
    AF_SECRET_REQUEST_TEMPLATE_ID, CreateAndWaitSecretRequestParams,
    cleanup_session_secret_request_files, compile_secret_request_card,
    execute_materialize_secret_ref_mcp_tool, execute_request_secret_mcp_tool,
    request_secret_tool_descriptor_with_class_b, resolve_secret_ref, session_call_deadline,
    sweep_expired_secret_requests, validate_secret_request_url,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{
    InMemoryKeyStore, MapEnvLookup, SECRET_REQUESTS_VAULT_FILE_NAME, ServerVault,
};
use af_desk_server::work_items::SessionMcpScope;
use af_protocol::a2ui_express::{A2UiCompileOptions, A2UiRejectionCode, compile_a2ui_express};
use bytes::Bytes;
use chrono::Utc;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use uuid::Uuid;

const OWNER_TOKEN: &str = "secret-req-e2e-owner-token-0123456789abcdef";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn send_http(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(Full::new(Bytes::from(payload))).expect("req");
    let resp = tokio::time::timeout(REQ_TIMEOUT, sender.send_request(req))
        .await
        .expect("timeout")
        .expect("send");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn spawn_test_server(data_dir: &Path) -> RunningServer {
    let lock = data_dir.join("lock");
    let home = data_dir.join("home");
    let bin = data_dir.join("bin");
    fs::create_dir_all(&lock).expect("lock dir");
    fs::create_dir_all(&home).expect("home dir");
    fs::create_dir_all(&bin).expect("bin dir");
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: OWNER_TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock,
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "secret-req-e2e-test".into(),
        instance_id: format!("inst-secret-req-{}", Uuid::new_v4()),
        attach_port: Some(0),
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, home, bin, true)
        .await
        .expect("spawn server");
    let vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.to_path_buf()),
        Arc::new(InMemoryKeyStore::new()),
        Arc::new(MapEnvLookup::empty()),
    ));
    srv.replace_test_vault(vault);
    srv
}

async fn pair_mobile_token(port: u16, scope: &str, project_ids: &[&str]) -> String {
    let owner_auth = format!("Bearer {OWNER_TOKEN}");
    let (st_code, code_body) = send_http(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        &[("authorization", &owner_auth)],
        Some(json!({
            "scope": scope,
            "allowLoopback": true,
            "projectIds": project_ids,
        })),
    )
    .await;
    assert_eq!(st_code, StatusCode::OK, "issue body={code_body}");
    let code = code_body["code"].as_str().expect("pairing code");
    let (st_ex, ex_body) = send_http(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        &[],
        Some(json!({
            "code": code,
            "deviceName": "test-phone",
            "host": format!("127.0.0.1:{port}"),
        })),
    )
    .await;
    assert_eq!(st_ex, StatusCode::OK, "exchange body={ex_body}");
    ex_body["sessionToken"]
        .as_str()
        .expect("mobile token")
        .to_string()
}

fn create_project_and_session(db: &DeskDb, project_id: &str, session_id: &str, root_dir: &Path) {
    let proj_dir = root_dir.join(project_id);
    fs::create_dir_all(&proj_dir).expect("create proj dir");
    let proj_str = proj_dir.to_string_lossy().to_string();
    let now_rfc = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO projects (id, name, path, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?4)",
            af_desk_db::rusqlite::params![project_id, project_id, proj_str, now_rfc],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, title, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 'agent', '{\"kind\":\"human\"}', 'secret-req-test', ?1, '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', ?4, ?5, ?5)",
            af_desk_db::rusqlite::params![session_id, project_id, session_id, proj_str, now_rfc],
        )?;
        Ok(())
    })
    .expect("seed project and session");
}

struct SeedSecretRequest<'a> {
    request_id: &'a str,
    session_id: &'a str,
    project_id: &'a str,
    turn_id: &'a str,
    delivery: &'a str,
    fields: Vec<SecretRequestFieldSpec>,
    expires_at_ms: i64,
}

fn seed_secret_request(db: &DeskDb, spec: SeedSecretRequest<'_>) {
    let (surface_id, card_json) = compile_secret_request_card(
        spec.request_id,
        "API Key",
        "Needed to call staging API",
        Some("https://example.com/tokens"),
        &spec.fields,
    )
    .expect("compile host card");
    db.create_secret_request(&CreateSecretRequestInput {
        request_id: spec.request_id.to_string(),
        session_id: spec.session_id.to_string(),
        project_id: Some(spec.project_id.to_string()),
        turn_id: spec.turn_id.to_string(),
        client_request_id: None,
        label: "API Key".to_string(),
        reason: "Needed to call staging API".to_string(),
        url: Some("https://example.com/tokens".to_string()),
        placeholder: Some("sk-...".to_string()),
        delivery: spec.delivery.to_string(),
        fields: spec.fields,
        card_json,
        surface_id,
        template_id: AF_SECRET_REQUEST_TEMPLATE_ID.to_string(),
        expires_at_ms: spec.expires_at_ms,
        now_rfc3339: Utc::now().to_rfc3339(),
    })
    .expect("create secret request");
}

#[tokio::test]
async fn secret_request_end_to_end_encryption_cas_permissions_file_and_single_use() {
    let dir = TempDirGuard::new("af-secret-req-e2e");
    let srv = spawn_test_server(dir.path()).await;
    let port = srv.port();
    let (db_opt, realtime, vault_opt) = srv.test_secret_request_deps();
    let db = db_opt.expect("db");
    let vault = vault_opt.expect("vault");
    let owner_auth = format!("Bearer {OWNER_TOKEN}");

    create_project_and_session(&db, "proj-a", "sess-a", dir.path());
    create_project_and_session(&db, "proj-b", "sess-b", dir.path());

    let now_ms = Utc::now().timestamp_millis();
    let future_ms = now_ms + 300_000;
    let secret_plaintext = "super-secret-value-never-leak-9f8e7d6c";
    let multi_a = "multi-secret-client-id-112233";
    let multi_b = "multi-secret-client-secret-445566";

    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_single",
            session_id: "sess-a",
            project_id: "proj-a",
            turn_id: "turn-1",
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "API Token".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_multi",
            session_id: "sess-a",
            project_id: "proj-a",
            turn_id: "turn-1",
            delivery: "secretRef",
            fields: vec![
                SecretRequestFieldSpec {
                    name: "clientId".to_string(),
                    label: "Client ID".to_string(),
                    placeholder: None,
                    secret: false,
                    optional: false,
                },
                SecretRequestFieldSpec {
                    name: "clientSecret".to_string(),
                    label: "Client Secret".to_string(),
                    placeholder: None,
                    secret: true,
                    optional: false,
                },
            ],
            expires_at_ms: future_ms,
        },
    );
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_decline",
            session_id: "sess-a",
            project_id: "proj-a",
            turn_id: "turn-1",
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "Decline Me".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_stopped",
            session_id: "sess-a",
            project_id: "proj-a",
            turn_id: "turn-1",
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "Stopped Turn".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_expired",
            session_id: "sess-a",
            project_id: "proj-a",
            turn_id: "turn-exp",
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "Expired".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: now_ms - 1_000,
        },
    );
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_proj_b",
            session_id: "sess-b",
            project_id: "proj-b",
            turn_id: "turn-b",
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "Project B".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );

    let (st_bad_multi, bad_multi_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_multi/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "wrong" } })),
    )
    .await;
    assert_eq!(st_bad_multi, StatusCode::BAD_REQUEST);
    assert_eq!(bad_multi_body["error"]["code"], "fields_mismatch");

    let (st_empty, empty_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_single/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "   " } })),
    )
    .await;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);
    assert_eq!(empty_body["error"]["code"], "invalid_value");

    let (st_save, save_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_single/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": secret_plaintext } })),
    )
    .await;
    assert_eq!(st_save, StatusCode::OK, "save={save_body}");
    assert_eq!(save_body["status"], SECRET_REQUEST_STATUS_SAVED);
    assert!(save_body["answeredAt"].as_str().is_some());

    let (st_dup, dup_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_single/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "second-attempt" } })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::CONFLICT);
    assert_eq!(dup_body["error"]["code"], "already_answered");

    let (st_multi, multi_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_multi/answer",
        &[("authorization", &owner_auth)],
        Some(json!({
            "answer": {
                "type": "save",
                "values": {
                    "clientId": multi_a,
                    "clientSecret": multi_b
                }
            }
        })),
    )
    .await;
    assert_eq!(st_multi, StatusCode::OK, "multi={multi_body}");
    assert_eq!(multi_body["status"], SECRET_REQUEST_STATUS_SAVED);

    let (st_dec, dec_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_decline/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "decline" } })),
    )
    .await;
    assert_eq!(st_dec, StatusCode::OK);
    assert_eq!(dec_body["status"], SECRET_REQUEST_STATUS_DECLINED);

    db.cancel_pending_secret_requests_for_turn(
        "sess-a",
        "turn-1",
        "agent_stopped",
        &Utc::now().to_rfc3339(),
    )
    .expect("cancel");
    let (st_stopped, stopped_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_stopped/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "too-late" } })),
    )
    .await;
    assert_eq!(st_stopped, StatusCode::CONFLICT);
    assert_eq!(stopped_body["error"]["code"], "agent_stopped");

    let (st_exp, exp_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_expired/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "too-late" } })),
    )
    .await;
    assert_eq!(st_exp, StatusCode::CONFLICT);
    assert_eq!(exp_body["error"]["code"], "expired");

    let enc_path = dir.path().join(SECRET_REQUESTS_VAULT_FILE_NAME);
    let enc_raw = fs::read_to_string(&enc_path).expect("encrypted vault file exists");
    for needle in [secret_plaintext, multi_a, multi_b] {
        assert!(
            !enc_raw.contains(needle),
            "plaintext leaked into vault file"
        );
    }

    let (st_list, list_body) = send_http(
        port,
        Method::GET,
        "/api/sessions/sess-a/secret-requests",
        &[("authorization", &owner_auth)],
        None,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK, "list={list_body}");
    let list_raw = list_body.to_string();
    for needle in [secret_plaintext, multi_a, multi_b] {
        assert!(!list_raw.contains(needle), "plaintext leaked into GET list");
    }

    let events = db
        .list_events_in_range(0, db.head_seq().expect("head"), 500)
        .expect("events");
    let sr_events: Vec<_> = events
        .iter()
        .filter(|e| e.event_type == SECRET_REQUEST_EVENT_UPDATED)
        .collect();
    assert!(!sr_events.is_empty());
    for ev in sr_events {
        let raw = ev.payload.to_string();
        for needle in [secret_plaintext, multi_a, multi_b] {
            assert!(!raw.contains(needle), "plaintext leaked into WS event");
        }
    }

    let mobile_ro = pair_mobile_token(port, "mobile:readonly", &[]).await;
    let mobile_ro_auth = format!("Bearer {mobile_ro}");
    let (st_ro_get, _) = send_http(
        port,
        Method::GET,
        "/api/sessions/sess-a/secret-requests",
        &[("authorization", &mobile_ro_auth)],
        None,
    )
    .await;
    assert_eq!(st_ro_get, StatusCode::FORBIDDEN);
    let (st_ro_post, _) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-a/secret-requests/sr_proj_b/answer",
        &[("authorization", &mobile_ro_auth)],
        Some(json!({ "answer": { "type": "decline" } })),
    )
    .await;
    assert_eq!(st_ro_post, StatusCode::FORBIDDEN);

    let mobile_std = pair_mobile_token(port, "mobile:standard", &["proj-a"]).await;
    let mobile_std_auth = format!("Bearer {mobile_std}");
    let (st_def, def_body) = send_http(
        port,
        Method::GET,
        "/api/sessions/sess-a/secret-requests",
        &[("authorization", &mobile_std_auth)],
        None,
    )
    .await;
    assert_eq!(st_def, StatusCode::FORBIDDEN, "default={def_body}");
    assert_eq!(def_body["error"]["code"], "owner_required");

    let (st_patch, patch_body) = send_http(
        port,
        Method::PATCH,
        "/api/settings",
        &[("authorization", &owner_auth)],
        Some(json!({ "mobile": { "allowSecretRequests": true } })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK, "patch={patch_body}");

    let (st_std_a, _) = send_http(
        port,
        Method::GET,
        "/api/sessions/sess-a/secret-requests",
        &[("authorization", &mobile_std_auth)],
        None,
    )
    .await;
    assert_eq!(st_std_a, StatusCode::OK);

    let (st_std_b, std_b_body) = send_http(
        port,
        Method::GET,
        "/api/sessions/sess-b/secret-requests",
        &[("authorization", &mobile_std_auth)],
        None,
    )
    .await;
    assert_eq!(st_std_b, StatusCode::FORBIDDEN);
    assert_eq!(std_b_body["error"]["code"], "forbidden");

    let (st_std_b_post, std_b_post_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-b/secret-requests/sr_proj_b/answer",
        &[("authorization", &mobile_std_auth)],
        Some(json!({ "answer": { "type": "decline" } })),
    )
    .await;
    assert_eq!(st_std_b_post, StatusCode::FORBIDDEN);
    assert_eq!(std_b_post_body["error"]["code"], "forbidden");

    let (st_api_secrets, _) = send_http(
        port,
        Method::GET,
        "/api/secrets",
        &[("authorization", &mobile_std_auth)],
        None,
    )
    .await;
    assert_eq!(st_api_secrets, StatusCode::FORBIDDEN);

    let handle: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT handle FROM session_secret_refs WHERE request_id = 'sr_single' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("single ref handle");
    assert!(handle.starts_with("secret-ref:"));
    assert_eq!(handle.len(), "secret-ref:".len() + 32);

    let now_u64 = u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0);
    let wrong_session = resolve_secret_ref(&db, &vault, &handle, "sess-b", Some("proj-b"), now_u64)
        .expect("wrong session call");
    assert!(wrong_session.is_none());

    let consumed = resolve_secret_ref(&db, &vault, &handle, "sess-a", Some("proj-a"), now_u64)
        .expect("consume ok")
        .expect("value present");
    assert_eq!(consumed.as_str(), secret_plaintext);

    let replayed = resolve_secret_ref(&db, &vault, &handle, "sess-a", Some("proj-a"), now_u64)
        .expect("replay call");
    assert!(replayed.is_none());

    let mcp_args = json!({
        "label": "Deploy Secret",
        "reason": "Write temporary credential file",
        "delivery": "file",
        "url": "https://example.com/deploy",
        "timeoutMs": 5000
    });
    let db_wait = Arc::clone(&db);
    let rt_wait = Arc::clone(&realtime);
    let broker_wait = Arc::clone(&srv.batch3_state().session.secret_requests);
    let waiter = tokio::spawn(async move {
        execute_request_secret_mcp_tool(CreateAndWaitSecretRequestParams {
            db: &db_wait,
            realtime: &rt_wait,
            broker: &broker_wait,
            session_id: "sess-a",
            turn_id: "turn-file",
            deadline: None,
            args: &mcp_args,
        })
        .await
    });

    let mut file_req_id = None;
    for _ in 0..50 {
        let items = db.list_secret_requests("sess-a").expect("list");
        if let Some(found) = items.iter().find(|r| r.turn_id == "turn-file") {
            file_req_id = Some(found.request_id.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let file_req_id = file_req_id.expect("file request created");
    let file_secret = "file-delivery-secret-value-778899";
    let (st_file_ans, file_ans_body) = send_http(
        port,
        Method::POST,
        &format!("/api/sessions/sess-a/secret-requests/{file_req_id}/answer"),
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": file_secret } })),
    )
    .await;
    assert_eq!(st_file_ans, StatusCode::OK, "file ans={file_ans_body}");

    let mcp_result = waiter.await.expect("waiter finished");
    assert_eq!(mcp_result["structuredContent"]["ok"], true);
    assert_eq!(mcp_result["structuredContent"]["data"]["delivery"], "file");
    let file_path = mcp_result["structuredContent"]["data"]["refs"][0]["filePath"]
        .as_str()
        .expect("file path");
    let content = fs::read_to_string(file_path).expect("read secret file");
    assert_eq!(content, file_secret);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(file_path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let parent_mode = fs::metadata(Path::new(file_path).parent().expect("parent"))
            .expect("parent meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(parent_mode, 0o700);
    }

    let cleaned = cleanup_session_secret_request_files(&db, "sess-a");
    assert_eq!(cleaned, 1);
    assert!(!Path::new(file_path).exists());

    let _ = sweep_expired_secret_requests(&db, Some(&vault), now_u64 + 90_000_000);
    let stopped_row = db
        .get_secret_request("sess-a", "sr_stopped")
        .expect("get")
        .expect("row");
    assert_eq!(stopped_row.status, SECRET_REQUEST_STATUS_CANCELLED);

    let live_secrets = srv.batch3_state().env.runtime_secrets_handle();
    {
        let guard = live_secrets.lock().expect("lock runtime secrets");
        assert!(
            guard.iter().any(|v| v.as_str() == multi_b),
            "secret:true field must be registered in runtime redaction"
        );
        assert!(
            !guard.iter().any(|v| v.as_str() == multi_a),
            "secret:false field must NOT be registered in runtime redaction"
        );
    }

    let idemp_args = json!({
        "label": "Materialize Key",
        "reason": "Test secretRef production consumer and idempotency",
        "delivery": "secretRef",
        "clientRequestId": "cid-r2-001",
        "timeoutMs": 5000
    });
    let db_i1 = Arc::clone(&db);
    let rt_i1 = Arc::clone(&realtime);
    let br_i1 = Arc::clone(&srv.batch3_state().session.secret_requests);
    let idemp_args_1 = idemp_args.clone();
    let w1 = tokio::spawn(async move {
        execute_request_secret_mcp_tool(CreateAndWaitSecretRequestParams {
            db: &db_i1,
            realtime: &rt_i1,
            broker: &br_i1,
            session_id: "sess-a",
            turn_id: "turn-idemp",
            deadline: None,
            args: &idemp_args_1,
        })
        .await
    });
    let mut idemp_req_id = None;
    for _ in 0..50 {
        let items = db.list_secret_requests("sess-a").expect("list");
        if let Some(found) = items
            .iter()
            .find(|r| r.client_request_id.as_deref() == Some("cid-r2-001"))
        {
            idemp_req_id = Some(found.request_id.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let idemp_req_id = idemp_req_id.expect("idemp req created");
    let mat_secret = "materialize-via-mcp-secret-334455";
    let (st_mat_ans, mat_ans_body) = send_http(
        port,
        Method::POST,
        &format!("/api/sessions/sess-a/secret-requests/{idemp_req_id}/answer"),
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": mat_secret } })),
    )
    .await;
    assert_eq!(st_mat_ans, StatusCode::OK, "mat ans={mat_ans_body}");
    let w1_res = w1.await.expect("w1");
    assert_eq!(w1_res["structuredContent"]["data"]["status"], "saved");
    let mat_handle = w1_res["structuredContent"]["data"]["refs"][0]["secretRef"]
        .as_str()
        .expect("secretRef handle")
        .to_string();

    let w2_res = execute_request_secret_mcp_tool(CreateAndWaitSecretRequestParams {
        db: &db,
        realtime: &realtime,
        broker: &srv.batch3_state().session.secret_requests,
        session_id: "sess-a",
        turn_id: "turn-idemp",
        deadline: None,
        args: &idemp_args,
    })
    .await;
    assert_eq!(w2_res["structuredContent"]["data"]["status"], "saved");
    assert_eq!(
        w2_res["structuredContent"]["data"]["refs"][0]["secretRef"],
        mat_handle
    );

    let mat_res = execute_materialize_secret_ref_mcp_tool(
        &db,
        Some(&vault),
        &srv.batch3_state().env,
        dir.path(),
        "sess-a",
        &json!({ "secretRef": mat_handle }),
    )
    .await;
    assert_eq!(mat_res["structuredContent"]["ok"], true, "{mat_res}");
    let mat_path = mat_res["structuredContent"]["data"]["filePath"]
        .as_str()
        .expect("materialized path");
    assert_eq!(fs::read_to_string(mat_path).expect("read"), mat_secret);

    let mat_replay = execute_materialize_secret_ref_mcp_tool(
        &db,
        Some(&vault),
        &srv.batch3_state().env,
        dir.path(),
        "sess-a",
        &json!({ "secretRef": mat_handle }),
    )
    .await;
    assert_eq!(mat_replay["structuredContent"]["ok"], false);
    assert_eq!(cleanup_session_secret_request_files(&db, "sess-a"), 1);
    assert!(!Path::new(mat_path).exists());

    let perm = af_desk_server::providers::ResolvedPermission::from_parts(
        af_desk_server::session_runner::ToolProfile::WriteWorker,
        af_desk_server::session_runner::TurnPermissionPolicy::FullBypass,
        false,
    );
    assert!(perm.allows_session_work_items_mcp());
    assert!(perm.allows_secret_request_mcp(af_desk_server::providers::IsolationScope::Session));
    let wi_active = af_desk_server::work_items::test_prepare_session_work_items_mcp(
        &db,
        dir.path(),
        &srv.batch3_state().session,
        "sess-a",
        Some("proj-a"),
        af_desk_server::providers::SupportedProvider::Claude,
        af_desk_server::work_items::SessionMcpScope::WorkItems,
    )
    .await;
    let sr_active = af_desk_server::work_items::test_prepare_session_work_items_mcp(
        &db,
        dir.path(),
        &srv.batch3_state().session,
        "sess-a",
        Some("proj-a"),
        af_desk_server::providers::SupportedProvider::Claude,
        af_desk_server::work_items::SessionMcpScope::SecretRequest,
    )
    .await;
    let wi = wi_active.expect("work_items MCP attached");
    let sr = sr_active.expect("secret_request MCP attached");
    assert_ne!(wi.attachment.server_name, sr.attachment.server_name);
    assert!(
        sr.attachment
            .allowed_tool_names
            .iter()
            .any(|t| t == "request_secret")
    );
    assert!(
        sr.attachment
            .allowed_tool_names
            .iter()
            .any(|t| t == "materialize_secret_ref")
    );
    wi.close().await;
    sr.close().await;

    assert!(validate_secret_request_url("https://example.com/key").is_ok());
    for bad in [
        "http://example.com/key",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://127.0.0.1/key",
        "https://localhost/key",
    ] {
        assert!(validate_secret_request_url(bad).is_err(), "url={bad}");
    }

    let model_secret_src = r#"
<a2ui>
  root = Card(Column([
    TextField("API Key", "sk-...", "password")
  ]))
</a2ui>
"#;
    let err = compile_a2ui_express(
        model_secret_src,
        &A2UiCompileOptions::for_untrusted_model("untrusted-secret-card"),
    )
    .expect_err("model A2UI secret field must remain forbidden");
    assert_eq!(err.code, A2UiRejectionCode::SecretFieldForbidden);

    srv.shutdown().await;
}

async fn send_http_url(
    url_str: &str,
    method: Method,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let parsed = url::Url::parse(url_str).expect("parse url");
    let host = parsed.host_str().expect("host").to_string();
    let port = parsed.port_or_known_default().expect("port");
    let mut path = parsed.path().to_string();
    if let Some(q) = parsed.query() {
        path.push('?');
        path.push_str(q);
    }
    let stream = TcpStream::connect((host.as_str(), port))
        .await
        .expect("connect mcp");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake mcp");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(&path)
        .header("host", format!("{host}:{port}"))
        .header("content-type", "application/json");
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(Full::new(Bytes::from(payload))).expect("req");
    let resp = tokio::time::timeout(Duration::from_secs(15), sender.send_request(req))
        .await
        .expect("timeout mcp")
        .expect("send mcp");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed_body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
    (status, parsed_body)
}

#[tokio::test]
async fn secret_request_r3_http_mcp_restart_redaction_stop_delete_and_class_b() {
    let dir = TempDirGuard::new("af-secret-req-r3");
    let srv = spawn_test_server(dir.path()).await;
    let port = srv.port();
    let (db_opt, realtime, vault_opt) = srv.test_secret_request_deps();
    let db = db_opt.expect("db");
    let vault = vault_opt.expect("vault");
    let owner_auth = format!("Bearer {OWNER_TOKEN}");

    let off_desc = request_secret_tool_descriptor_with_class_b(true)["description"]
        .as_str()
        .expect("off desc")
        .to_string();
    let on_desc = request_secret_tool_descriptor_with_class_b(false)["description"]
        .as_str()
        .expect("on desc")
        .to_string();
    assert!(!off_desc.contains("Never ask the user to paste secrets"));
    assert!(on_desc.contains("Never ask the user to paste secrets"));

    create_project_and_session(&db, "proj-a", "sess-a", dir.path());
    create_project_and_session(&db, "proj-a", "sess-del", dir.path());
    create_project_and_session(&db, "proj-a", "sess-stop", dir.path());
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'idle' WHERE id IN ('sess-del', 'sess-stop')",
            [],
        )?;
        Ok(())
    })
    .expect("set idle");

    let (st_patch, patch_body) = send_http(
        port,
        Method::PATCH,
        "/api/settings",
        &[("authorization", &owner_auth)],
        Some(json!({ "mobile": { "allowSecretRequests": true } })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK, "patch={patch_body}");
    let mobile_std_tok = pair_mobile_token(port, "mobile:standard", &["proj-a"]).await;
    let mobile_std_auth = format!("Bearer {mobile_std_tok}");

    let sr_active = af_desk_server::work_items::test_prepare_session_work_items_mcp(
        &db,
        dir.path(),
        &srv.batch3_state().session,
        "sess-a",
        Some("proj-a"),
        af_desk_server::providers::SupportedProvider::Claude,
        af_desk_server::work_items::SessionMcpScope::SecretRequest,
    )
    .await
    .expect("secret request MCP attached");
    let mcp_url = sr_active.attachment.url.clone();
    let mcp_auth = format!("Bearer {}", sr_active.attachment.token);

    let (st_bad_tok, _) = send_http_url(
        &mcp_url,
        Method::POST,
        &[("authorization", "Bearer wrong-token-0000")],
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })),
    )
    .await;
    assert_eq!(st_bad_tok, StatusCode::UNAUTHORIZED);

    let (st_list, list_body) = send_http_url(
        &mcp_url,
        Method::POST,
        &[("authorization", &mcp_auth)],
        Some(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} })),
    )
    .await;
    assert_eq!(st_list, StatusCode::OK, "list={list_body}");
    let tool_names: Vec<&str> = list_body["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(tool_names.contains(&"request_secret"), "{tool_names:?}");
    assert!(
        tool_names.contains(&"materialize_secret_ref"),
        "{tool_names:?}"
    );

    let mcp_url_call = mcp_url.clone();
    let mcp_auth_call = mcp_auth.clone();
    let call_task = tokio::spawn(async move {
        send_http_url(
            &mcp_url_call,
            Method::POST,
            &[("authorization", &mcp_auth_call)],
            Some(json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "request_secret",
                    "arguments": {
                        "label": "HTTP MCP Key",
                        "reason": "Verify real HTTP MCP round-trip",
                        "delivery": "secretRef",
                        "clientRequestId": "cid-r3-http-mcp",
                        "timeoutMs": 5000
                    }
                }
            })),
        )
        .await
    });
    let mut http_req_id = None;
    for _ in 0..100 {
        let items = db.list_secret_requests("sess-a").expect("list");
        if let Some(found) = items
            .iter()
            .find(|r| r.client_request_id.as_deref() == Some("cid-r3-http-mcp"))
        {
            http_req_id = Some(found.request_id.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let http_req_id = http_req_id.expect("http mcp request created");
    let http_secret = "http-mcp-restart-redact-secret-77665544";
    let (st_mob_save, mob_save_body) = send_http(
        port,
        Method::POST,
        &format!("/api/sessions/sess-a/secret-requests/{http_req_id}/answer"),
        &[("authorization", &mobile_std_auth)],
        Some(json!({ "answer": { "type": "save", "secret": http_secret } })),
    )
    .await;
    assert_eq!(st_mob_save, StatusCode::OK, "mob save={mob_save_body}");
    assert_eq!(mob_save_body["status"], "saved");

    let (st_call, call_body) = call_task.await.expect("call task");
    assert_eq!(st_call, StatusCode::OK, "call={call_body}");
    assert_eq!(call_body["result"]["structuredContent"]["ok"], true);
    let http_handle = call_body["result"]["structuredContent"]["data"]["refs"][0]["secretRef"]
        .as_str()
        .expect("secretRef")
        .to_string();

    {
        let live = srv.batch3_state().env.runtime_secrets_handle();
        let mut guard = live.lock().expect("lock live");
        guard.clear();
        assert!(guard.is_empty());
    }
    let (st_mat, mat_body) = send_http_url(
        &mcp_url,
        Method::POST,
        &[("authorization", &mcp_auth)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "materialize_secret_ref",
                "arguments": { "secretRef": http_handle }
            }
        })),
    )
    .await;
    assert_eq!(st_mat, StatusCode::OK, "mat={mat_body}");
    assert_eq!(
        mat_body["result"]["structuredContent"]["ok"], true,
        "{mat_body}"
    );
    let mat_file = mat_body["result"]["structuredContent"]["data"]["filePath"]
        .as_str()
        .expect("filePath");
    assert_eq!(fs::read_to_string(mat_file).expect("read"), http_secret);
    {
        let live = srv.batch3_state().env.runtime_secrets_handle();
        let guard = live.lock().expect("lock live");
        assert!(
            guard.iter().any(|v| v.as_str() == http_secret),
            "materialize_secret_ref must re-register secret:true value after restart"
        );
    }
    sr_active.close().await;

    let now_ms = Utc::now().timestamp_millis();
    let future_ms = now_ms + 300_000;
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_del_file",
            session_id: "sess-del",
            project_id: "proj-a",
            turn_id: "turn-del-1",
            delivery: "file",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "File Token".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );
    let (st_df, df_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-del/secret-requests/sr_del_file/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "delete-me-file-secret-111222" } })),
    )
    .await;
    assert_eq!(st_df, StatusCode::OK, "df={df_body}");
    let del_file_path = db
        .list_secret_refs_for_request("sess-del", "sr_del_file")
        .expect("list file refs")[0]
        .file_path
        .clone()
        .expect("del file path");
    assert!(Path::new(&del_file_path).exists());

    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_del_ref",
            session_id: "sess-del",
            project_id: "proj-a",
            turn_id: "turn-del-2",
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "Vault Token".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );
    let (st_dr, dr_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-del/secret-requests/sr_del_ref/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "delete-me-vault-secret-333444" } })),
    )
    .await;
    assert_eq!(st_dr, StatusCode::OK, "dr={dr_body}");
    let del_vault_key = db
        .list_secret_refs_for_request("sess-del", "sr_del_ref")
        .expect("list vault refs")[0]
        .vault_key
        .clone();

    let (st_del, del_body) = send_http(
        port,
        Method::DELETE,
        "/api/sessions/sess-del",
        &[("authorization", &owner_auth)],
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK, "del={del_body}");
    assert!(
        !Path::new(&del_file_path).exists(),
        "DELETE /api/sessions/:id must remove 0600 file immediately"
    );
    let now_u64 = u64::try_from(now_ms).unwrap_or(0);
    assert_eq!(
        vault
            .consume_secret_request(
                &del_vault_key,
                "sess-del",
                Some("proj-a"),
                "sr_del_ref",
                now_u64 + 1000
            )
            .expect("consume"),
        None,
        "DELETE /api/sessions/:id must remove unconsumed vault entry immediately"
    );

    let slow_cli = dir.path().join("slow-secret-stop");
    super::fake_provider::build_universal_fake_cli(
        &slow_cli,
        &super::fake_provider::FakeCliSpec {
            mode: super::fake_provider::FakeCliMode::Slow,
            ..super::fake_provider::FakeCliSpec::default()
        },
    );
    srv.set_test_provider_bin(Some(slow_cli));
    let (st_msg, msg_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-stop/messages",
        &[("authorization", &owner_auth)],
        Some(json!({ "text": "Wait for stop" })),
    )
    .await;
    assert!(st_msg.is_success(), "msg={st_msg} {msg_body}");
    let mut active_turn_id = None;
    for _ in 0..100 {
        let tid: Option<String> = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT id FROM turns WHERE session_id = 'sess-stop' AND status IN ('running', 'starting') ORDER BY rowid DESC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .ok())
            })
            .expect("query turn");
        if tid.is_some() {
            active_turn_id = tid;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let active_turn_id = active_turn_id.expect("running turn started");
    seed_secret_request(
        &db,
        SeedSecretRequest {
            request_id: "sr_live_stop",
            session_id: "sess-stop",
            project_id: "proj-a",
            turn_id: &active_turn_id,
            delivery: "secretRef",
            fields: vec![SecretRequestFieldSpec {
                name: "secret".to_string(),
                label: "Stop Token".to_string(),
                placeholder: None,
                secret: true,
                optional: false,
            }],
            expires_at_ms: future_ms,
        },
    );
    let (st_stop, stop_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-stop/stop",
        &[("authorization", &owner_auth)],
        Some(json!({})),
    )
    .await;
    assert!(st_stop.is_success(), "stop={st_stop} {stop_body}");
    let mut cancelled_seen = false;
    for _ in 0..150 {
        let rec = db
            .get_secret_request("sess-stop", "sr_live_stop")
            .expect("get")
            .expect("row");
        if rec.status == SECRET_REQUEST_STATUS_CANCELLED {
            cancelled_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let turn_dbg: Option<(String, Option<String>)> = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT status, stop_reason FROM turns WHERE id = ?1",
                    [&active_turn_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok())
        })
        .expect("turn dbg");
    let sr_dbg = db
        .get_secret_request("sess-stop", "sr_live_stop")
        .expect("get")
        .expect("row");
    assert!(
        cancelled_seen,
        "stop must cancel pending secret request: stop={stop_body} turn={active_turn_id} turn_dbg={turn_dbg:?} sr_status={} sr_close={:?}",
        sr_dbg.status, sr_dbg.close_reason
    );
    let (st_stopped_ans, stopped_ans_body) = send_http(
        port,
        Method::POST,
        "/api/sessions/sess-stop/secret-requests/sr_live_stop/answer",
        &[("authorization", &owner_auth)],
        Some(json!({ "answer": { "type": "save", "secret": "too-late-secret-999" } })),
    )
    .await;
    assert_eq!(st_stopped_ans, StatusCode::CONFLICT, "{stopped_ans_body}");
    assert_eq!(stopped_ans_body["error"]["code"], "agent_stopped");

    let timeout_args = json!({
        "label": "Timeout Broadcast",
        "reason": "Verify duplicate clientRequestId waiters both wake on timeout",
        "delivery": "secretRef",
        "clientRequestId": "cid-r3-timeout",
        "timeoutMs": 250
    });
    let db_t1 = Arc::clone(&db);
    let rt_t1 = Arc::clone(&realtime);
    let br_t1 = Arc::clone(&srv.batch3_state().session.secret_requests);
    let t1_args = timeout_args.clone();
    let t1 = tokio::spawn(async move {
        execute_request_secret_mcp_tool(CreateAndWaitSecretRequestParams {
            db: &db_t1,
            realtime: &rt_t1,
            broker: &br_t1,
            session_id: "sess-a",
            turn_id: "turn-to",
            deadline: None,
            args: &t1_args,
        })
        .await
    });
    let db_t2 = Arc::clone(&db);
    let rt_t2 = Arc::clone(&realtime);
    let br_t2 = Arc::clone(&srv.batch3_state().session.secret_requests);
    let t2 = tokio::spawn(async move {
        execute_request_secret_mcp_tool(CreateAndWaitSecretRequestParams {
            db: &db_t2,
            realtime: &rt_t2,
            broker: &br_t2,
            session_id: "sess-a",
            turn_id: "turn-to",
            deadline: None,
            args: &timeout_args,
        })
        .await
    });
    let (r1, r2) = tokio::time::timeout(Duration::from_secs(5), async {
        (t1.await.expect("t1"), t2.await.expect("t2"))
    })
    .await
    .expect("both duplicate waiters wake promptly on timeout");
    assert_eq!(r1["structuredContent"]["data"]["status"], "timed_out");
    assert_eq!(r2["structuredContent"]["data"]["status"], "timed_out");

    srv.shutdown().await;
}

async fn open_secret_call(url_str: &str, token: &str, rpc_id: u64, arguments: Value) -> TcpStream {
    let url = url::Url::parse(url_str).expect("parse url");
    let host = url.host_str().expect("host");
    let port = url.port().expect("port");
    let body = json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "method": "tools/call",
        "params": {
            "name": "request_secret",
            "arguments": arguments,
            "_meta": { "progressToken": 0 }
        }
    })
    .to_string();
    let mut stream = TcpStream::connect((host, port)).await.expect("connect");
    stream
        .write_all(
            format!(
                "POST {} HTTP/1.1\r\nhost: {host}:{port}\r\nauthorization: Bearer {token}\r\ncontent-type: application/json\r\naccept: application/json, text/event-stream\r\ncontent-length: {}\r\n\r\n{body}",
                url.path(),
                body.len()
            )
            .as_bytes(),
        )
        .await
        .expect("write call");
    stream
}

async fn cancel_rpc_call(url: &str, token: &str, rpc_id: u64) {
    let (status, body) = send_http_url(
        url,
        Method::POST,
        &[("authorization", &format!("Bearer {token}"))],
        Some(json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": rpc_id, "reason": "timed out" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
}

async fn wait_for_card(
    db: &DeskDb,
    session_id: &str,
    client_request_id: &str,
    ready: impl Fn(&SecretRequestRecord) -> bool,
) -> SecretRequestRecord {
    let mut last = None;
    for _ in 0..250 {
        last = db
            .list_secret_requests(session_id)
            .expect("list")
            .into_iter()
            .find(|r| r.client_request_id.as_deref() == Some(client_request_id));
        if last.as_ref().is_some_and(&ready) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    last.filter(|rec| ready(rec))
        .unwrap_or_else(|| panic!("card {client_request_id} never reached the expected state"))
}

fn card_lifetime_ms(rec: &SecretRequestRecord) -> i64 {
    let created = chrono::DateTime::parse_from_rfc3339(&rec.created_at).expect("created_at");
    rec.expires_at_ms - created.timestamp_millis()
}

async fn assert_late_save_is_refused(
    srv: &RunningServer,
    db: &DeskDb,
    rec: &SecretRequestRecord,
    code: &str,
) {
    let (status, body) = send_http(
        srv.port(),
        Method::POST,
        &format!(
            "/api/sessions/{}/secret-requests/{}/answer",
            rec.session_id, rec.request_id
        ),
        &[("authorization", &format!("Bearer {OWNER_TOKEN}"))],
        Some(json!({ "answer": { "type": "save", "secret": "late-secret-5109-value" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
    assert!(
        db.list_secret_refs_for_request(&rec.session_id, &rec.request_id)
            .expect("refs")
            .is_empty()
    );
}

#[tokio::test]
async fn secret_request_card_closes_with_its_transport_and_refuses_late_saves() {
    let dir = TempDirGuard::new("af-secret-req-transport");
    let srv = spawn_test_server(dir.path()).await;
    let (db_opt, realtime, _) = srv.test_secret_request_deps();
    let db = db_opt.expect("db");
    create_project_and_session(&db, "proj-a", "sess-agy", dir.path());
    create_project_and_session(&db, "proj-a", "sess-direct", dir.path());
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET provider = 'agy' WHERE id = 'sess-agy'",
            [],
        )?;
        Ok(())
    })
    .expect("set provider");
    let is_pending = |r: &SecretRequestRecord| r.status == SECRET_REQUEST_STATUS_PENDING;
    let is_closed = |r: &SecretRequestRecord| r.status != SECRET_REQUEST_STATUS_PENDING;

    let active = af_desk_server::work_items::test_prepare_session_work_items_mcp(
        &db,
        dir.path(),
        &srv.batch3_state().session,
        "sess-agy",
        Some("proj-a"),
        SupportedProvider::Agy,
        SessionMcpScope::SecretRequest,
    )
    .await
    .expect("secret request MCP attached");
    let url = active.attachment.url.clone();
    let token = active.attachment.token.clone();
    let args = |cid: &str| json!({ "label": "Key", "reason": "Transport", "clientRequestId": cid });

    let dropped = open_secret_call(&url, &token, 1, args("cid-dropped")).await;
    let open = wait_for_card(&db, "sess-agy", "cid-dropped", is_pending).await;
    let lifetime = card_lifetime_ms(&open);
    assert!((164_000..=165_500).contains(&lifetime), "{lifetime}");
    drop(dropped);
    let closed = wait_for_card(&db, "sess-agy", "cid-dropped", is_closed).await;
    assert_eq!(closed.status, SECRET_REQUEST_STATUS_CANCELLED);
    assert_eq!(closed.close_reason.as_deref(), Some("transport_closed"));
    assert_late_save_is_refused(&srv, &db, &closed, "agent_stopped").await;

    let _kept_open = open_secret_call(&url, &token, 2, args("cid-cancelled")).await;
    let _unrelated = open_secret_call(&url, &token, 3, args("cid-turn-end")).await;
    wait_for_card(&db, "sess-agy", "cid-cancelled", is_pending).await;
    wait_for_card(&db, "sess-agy", "cid-turn-end", is_pending).await;
    let _same_id = [
        open_secret_call(&url, &token, 4, args("cid-same-id-a")).await,
        open_secret_call(&url, &token, 4, args("cid-same-id-b")).await,
    ];
    wait_for_card(&db, "sess-agy", "cid-same-id-a", is_pending).await;
    wait_for_card(&db, "sess-agy", "cid-same-id-b", is_pending).await;
    let attach = |session_id: &'static str, scope: SessionMcpScope| {
        af_desk_server::work_items::test_prepare_session_work_items_mcp(
            &db,
            dir.path(),
            &srv.batch3_state().session,
            session_id,
            Some("proj-a"),
            SupportedProvider::Agy,
            scope,
        )
    };
    let other_session = attach("sess-direct", SessionMcpScope::SecretRequest)
        .await
        .expect("other session MCP attached");
    let other_scope = attach("sess-agy", SessionMcpScope::WorkItems)
        .await
        .expect("work items MCP attached");
    let desk_url = format!("http://127.0.0.1:{}/mcp", srv.port());
    for (from_url, from_token) in [
        (
            &other_session.attachment.url,
            other_session.attachment.token.as_str(),
        ),
        (&desk_url, other_session.attachment.token.as_str()),
        (
            &other_scope.attachment.url,
            other_scope.attachment.token.as_str(),
        ),
        (&desk_url, OWNER_TOKEN),
    ] {
        cancel_rpc_call(from_url, from_token, 2).await;
    }
    cancel_rpc_call(&url, &token, 4).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    for cid in ["cid-cancelled", "cid-same-id-a", "cid-same-id-b"] {
        let held = db
            .list_secret_requests("sess-agy")
            .expect("list")
            .into_iter()
            .find(|r| r.client_request_id.as_deref() == Some(cid))
            .expect("card");
        assert_eq!(held.status, SECRET_REQUEST_STATUS_PENDING, "{cid}");
    }
    other_session.close().await;
    other_scope.close().await;
    cancel_rpc_call(&url, &token, 2).await;
    let closed = wait_for_card(&db, "sess-agy", "cid-cancelled", is_closed).await;
    assert_eq!(closed.close_reason.as_deref(), Some("transport_closed"));
    assert_late_save_is_refused(&srv, &db, &closed, "agent_stopped").await;
    wait_for_card(&db, "sess-agy", "cid-turn-end", is_pending).await;
    active.close().await;
    let closed = wait_for_card(&db, "sess-agy", "cid-turn-end", is_closed).await;
    assert_eq!(closed.close_reason.as_deref(), Some("transport_closed"));
    assert_late_save_is_refused(&srv, &db, &closed, "agent_stopped").await;

    let call = |cid: &'static str, timeout_ms: u64, deadline: Option<McpCallDeadline>| {
        let db = Arc::clone(&db);
        let realtime = Arc::clone(&realtime);
        let broker = Arc::clone(&srv.batch3_state().session.secret_requests);
        async move {
            execute_request_secret_mcp_tool(CreateAndWaitSecretRequestParams {
                db: &db,
                realtime: &realtime,
                broker: &broker,
                session_id: "sess-direct",
                turn_id: "turn-direct",
                deadline,
                args: &json!({
                    "label": "Key",
                    "reason": "Transport",
                    "clientRequestId": cid,
                    "timeoutMs": timeout_ms
                }),
            })
            .await
        }
    };
    let secs = Duration::from_secs;
    let unknown = "sess-without-provider";
    assert_eq!(
        session_call_deadline(&db, unknown, CallDeadlineFitting::Active).await,
        Some(McpCallDeadline::Unverified)
    );
    let fitting_off = session_call_deadline(&db, unknown, CallDeadlineFitting::Off).await;
    for (cid, timeout_ms, deadline, expected_ms) in [
        (
            "cid-configured",
            600_000,
            Some(McpCallDeadline::Configured(secs(630))),
            600_000,
        ),
        (
            "cid-fixed-180",
            300_000,
            Some(McpCallDeadline::Fixed(secs(180))),
            165_000,
        ),
        (
            "cid-idle-120",
            300_000,
            Some(McpCallDeadline::Idle(secs(120))),
            110_000,
        ),
        (
            "cid-unverified",
            300_000,
            Some(McpCallDeadline::Unverified),
            55_000,
        ),
        ("cid-class-b-off", 300_000, fitting_off, 300_000),
    ] {
        let waiting = tokio::spawn(call(cid, timeout_ms, deadline));
        let open = wait_for_card(&db, "sess-direct", cid, is_pending).await;
        let lifetime = card_lifetime_ms(&open);
        assert!(
            (expected_ms - 1_000..=expected_ms + 500).contains(&lifetime),
            "{cid}: {lifetime}"
        );
        waiting.abort();
        let closed = wait_for_card(&db, "sess-direct", cid, is_closed).await;
        assert_eq!(closed.close_reason.as_deref(), Some("transport_closed"));
    }

    let cut_off_after = |cid: &'static str, limit: Duration, deadline: McpCallDeadline| {
        tokio::time::timeout(limit, call(cid, 300_000, Some(deadline)))
    };
    let rejoined = async {
        let first = tokio::spawn(call("cid-rejoin", 3_000, None));
        let original = wait_for_card(&db, "sess-direct", "cid-rejoin", is_pending).await;
        let second = tokio::spawn(call("cid-rejoin", 300_000, None));
        tokio::time::sleep(Duration::from_millis(500)).await;
        first.abort();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let held = wait_for_card(&db, "sess-direct", "cid-rejoin", is_pending).await;
        assert_eq!(held.expires_at_ms, original.expires_at_ms);
        tokio::time::timeout(secs(10), second)
            .await
            .expect("rejoin keeps the original expiry")
            .expect("rejoin task")
    };
    let (fixed, idle, rejoined) = tokio::join!(
        cut_off_after("cid-fixed", secs(6), McpCallDeadline::Fixed(secs(6))),
        cut_off_after("cid-idle", secs(5), McpCallDeadline::Idle(secs(5))),
        rejoined,
    );
    for (cid, result) in [
        ("cid-fixed", fixed.expect("answered before the fixed limit")),
        ("cid-idle", idle.expect("answered before the idle limit")),
        ("cid-rejoin", rejoined),
    ] {
        assert_eq!(
            result["structuredContent"]["data"]["status"],
            SECRET_REQUEST_STATUS_TIMED_OUT
        );
        let closed = wait_for_card(&db, "sess-direct", cid, is_closed).await;
        assert_eq!(closed.close_reason.as_deref(), Some("expired"));
        assert_late_save_is_refused(&srv, &db, &closed, "expired").await;
    }

    srv.shutdown().await;
}
