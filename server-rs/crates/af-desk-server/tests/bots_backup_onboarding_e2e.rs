#![forbid(unsafe_code)]

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_db::write_bots::AppendMemoryNoteInput;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::host_adopt::{OfflineBackupRestoreOptions, restore_backup_offline};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "bots-w7a2-backup-onboarding-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-w7a2-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp root");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
}

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
    root: PathBuf,
}

impl Harness {
    async fn start_with_mode(root: PathBuf, host_mode: HostMode) -> Self {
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
            migrations_dir: Some(migrations_dir()),
            version: "0.7.14-w7a2".to_string(),
            instance_id: "w7a2-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn test server");
        server.set_test_disk_free_bytes(Some(4u64 * 1024 * 1024 * 1024));
        Self {
            server,
            data_dir,
            root,
        }
    }

    async fn start_at(root: PathBuf) -> Self {
        Self::start_with_mode(root, HostMode::Normal).await
    }

    async fn start(label: &str) -> Self {
        Self::start_at(temp_root(label)).await
    }

    fn port(&self) -> u16 {
        self.server.local_addr.port()
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
    }

    async fn shutdown_and_release_db(self) {
        let db_path = self.data_dir.join("agentflow.db");
        self.server.shutdown().await;
        wait_for_db_release(&db_path).await;
    }

    async fn shutdown_and_cleanup(self) {
        let root = self.root.clone();
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(root);
    }
}

async fn wait_for_db_release(db_path: &std::path::Path) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let probe = af_desk_db::rusqlite::Connection::open(db_path).expect("open release probe");
        probe.busy_timeout(Duration::ZERO).expect("probe timeout");
        let Err(err) =
            probe.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT;")
        else {
            return;
        };
        drop(probe);
        assert!(
            tokio::time::Instant::now() < deadline,
            "server still holds {} after shutdown: {err}",
            db_path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn req_json_with_token(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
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

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Bytes::from(v.to_string())
        }
        None => Bytes::new(),
    };
    let req = builder.body(Full::new(bytes)).expect("request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn req_json_with_headers(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    req_json_with_token(port, method, path, Some(TOKEN), headers, body).await
}

async fn req_json(port: u16, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    req_json_with_headers(port, method, path, &[], body).await
}

async fn spawn_mock_mcp_server(fail_mode: bool) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock mcp");
    let addr = listener.local_addr().expect("mock mcp addr");
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let svc = hyper::service::service_fn(
                    move |req: Request<hyper::body::Incoming>| async move {
                        let body_bytes = req
                            .into_body()
                            .collect()
                            .await
                            .map(|b| b.to_bytes())
                            .unwrap_or_default();
                        let text = String::from_utf8_lossy(&body_bytes);
                        if fail_mode {
                            return Ok::<_, hyper::Error>(
                                Response::builder()
                                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                                    .header("content-type", "text/plain")
                                    .body(Full::new(Bytes::from(format!(
                                        "upstream error body={text}"
                                    ))))
                                    .expect("err resp"),
                            );
                        }
                        let resp_json = json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "result": {
                                "protocolVersion": "2025-03-26",
                                "capabilities": {
                                    "tools": { "listChanged": true }
                                },
                                "serverInfo": { "name": "mock-mcp", "version": "0.1.0" }
                            }
                        });
                        Ok::<_, hyper::Error>(
                            Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "application/json")
                                .body(Full::new(Bytes::from(resp_json.to_string())))
                                .expect("ok resp"),
                        )
                    },
                );
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });
    addr
}

async fn pair_readonly(h: &Harness) -> String {
    let (st, pair_code) = req_json(
        h.port(),
        "POST",
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, auth) = req_json_with_token(
        h.port(),
        "POST",
        "/api/auth/pair/exchange",
        None,
        &[],
        Some(json!({
            "code": pair_code["code"],
            "env": pair_code["environmentId"],
            "deviceId": "dev-ro-onb",
            "deviceName": "dev-ro-onb",
            "platform": "ios"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    auth["sessionToken"].as_str().expect("ro token").to_string()
}

fn live_restore_state(h: &Harness, ids: [&str; 2]) -> Value {
    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open live state");
    let records = ids.map(|id| {
        let chat = db.list_bot_chat_messages(id, Some(id)).expect("chat");
        let memory = db.list_bot_memory_notes(id, true).expect("all memory");
        let content = format!("chat-{id}");
        let body = format!("note-{id}");
        assert!(chat.iter().any(|row| row["content"] == content));
        assert!(memory.iter().any(|row| row["body"] == body));
        json!([chat, memory])
    });
    json!([db.get_estop_state().expect("estop"), records])
}

#[tokio::test]
async fn backup_restore_persists_lists_validates_and_sanitizes_per_contract() {
    let root = temp_root("backup-restore");
    let h = Harness::start_at(root.clone()).await;

    let (st, created_bot) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Backup Alpha",
            "slug": "backup-alpha",
            "role": "Researcher",
            "originTemplateId": "pr_review"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, routine) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(json!({
            "routineId": "daily-check",
            "title": "Daily Check",
            "cron": "0 9 * * *",
            "paused": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{routine}");
    let routine_id = routine["routineId"]
        .as_str()
        .expect("routineId")
        .to_string();
    assert_eq!(routine["routine"]["state"], "enabled");

    let (run_id, step_id) = {
        let db = DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open pre-backup db");
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "backup probe" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create bot run");
        let rid = run["runId"].as_str().expect("runId").to_string();
        let sid = "step-side-effect-1".to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_run_steps \
                 (step_id, run_id, seq, kind, side_effect, state, started_at) \
                 VALUES (?1, ?2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_run_steps WHERE run_id = ?2), 'tool', 1, 'executing', 1000)",
                params![sid, rid],
            )?;
            Ok(())
        })
        .expect("insert executing side-effect step");
        (rid, sid)
    };

    let (st, approval) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/approvals"),
        Some(json!({
            "runId": run_id,
            "stepId": step_id,
            "actionClass": "send",
            "payload": { "msg": "hello" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{approval}");
    let approval_id = approval["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let (st, backup_res) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{backup_res}");
    let file_name = backup_res["fileName"]
        .as_str()
        .expect("fileName")
        .to_string();

    h.shutdown().await;

    let h2 = Harness::start_at(root.clone()).await;
    let (st, listed) = req_json(h2.port(), "GET", "/api/bots/backups", None).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let backups = listed["backups"].as_array().expect("backups array");
    assert!(
        backups
            .iter()
            .any(|b| b["fileName"].as_str() == Some(&file_name)),
        "disk backup should survive restart: {listed}"
    );

    let (st, bot2) = req_json(
        h2.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Post Backup Beta",
            "slug": "post-backup-beta",
            "role": "Ephemeral"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot2}");
    let bot2_id = bot2["bot"]["botId"].as_str().expect("bot2 id").to_string();

    let (st, estop_res) = req_json(
        h2.port(),
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_res}");

    {
        let db = DeskDb::open(&h2.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open live db");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET policy_epoch = 7 WHERE bot_id = ?1",
                params![bot_id],
            )?;
            Ok(())
        })
        .expect("bump live epoch");
    }

    let (st, empty_req_err) = req_json(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{empty_req_err}");
    assert_eq!(empty_req_err["error"]["code"], "invalid_restore_request");

    let (st, trav_err) = req_json(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": "../agentflow.db" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{trav_err}");
    assert_eq!(trav_err["error"]["code"], "invalid_restore_request");

    let (st, missing_err) = req_json(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": "backup-does-not-exist.db" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_err}");
    assert_eq!(missing_err["error"]["code"], "backup_not_found");

    let corrupt_name = "backup-corrupt.db";
    fs::write(
        h2.data_dir.join("backups").join(corrupt_name),
        b"not sqlite",
    )
    .expect("write corrupt backup");
    let (st, corrupt_err) = req_json(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": corrupt_name })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{corrupt_err}");
    assert_eq!(corrupt_err["error"]["code"], "invalid_backup_file");

    h2.server.set_test_disk_free_bytes(Some(1024 * 1024));
    let (st, disk_err) = req_json(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": file_name })),
    )
    .await;
    assert_eq!(st, StatusCode::INSUFFICIENT_STORAGE, "{disk_err}");
    assert_eq!(disk_err["error"]["code"], "insufficient_storage");
    h2.server
        .set_test_disk_free_bytes(Some(4u64 * 1024 * 1024 * 1024));

    let (st, remote_err) = req_json_with_headers(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        &[("tailscale-user-login", "alice@tailnet.ts.net")],
        Some(json!({ "fileName": file_name })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{remote_err}");

    let ids = [bot_id.as_str(), bot2_id.as_str()];
    {
        let db = DeskDb::open(&h2.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open live db");
        for id in ids {
            db.append_bot_chat_notice_message(id, Some(id), &format!("chat-{id}"), None, None)
                .expect("post-backup message");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: id,
                note_id: id,
                title: "Restore check",
                body: &format!("note-{id}"),
                pinned: false,
                priority: 1,
                expires_at: None,
                scope_ref: None,
            })
            .expect("post-backup memory");
        }
    }
    let token = pair_readonly(&h2).await;
    let before = live_restore_state(&h2, ids);
    for (route, request) in [
        ("/api/bots/backups/restore", json!({ "botId": bot_id })),
        ("/api/bots/backups/restore", json!({ "scope": "bot" })),
        ("/api/bots/backups/restore", json!({})),
        ("/api/bots/backups/restore", json!([])),
        ("/api/bots/backups/restore", Value::Null),
        (
            "/api/bots/backups/restore",
            json!({ "fileName": file_name, "backupId": file_name }),
        ),
        (
            "/api/bots/backups/restore",
            json!({ "fileName": file_name, "backupId": "different" }),
        ),
        (
            "/api/bots/backups/restore",
            json!({ "fileName": file_name, "botId": bot_id }),
        ),
        (
            "/api/bots/backups/restore",
            json!({ "backupId": "absent", "scope": { "botId": bot_id } }),
        ),
        (
            "/api/bots/backups/restore?botId=backup-alpha",
            json!({ "fileName": file_name }),
        ),
    ] {
        let (st, rejected) = req_json(h2.port(), "POST", route, Some(request)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{rejected}");
        assert_eq!(rejected["error"]["code"], "invalid_restore_request");
        assert_eq!(live_restore_state(&h2, ids), before);
        let (status, _) =
            req_json_with_token(h2.port(), "GET", "/api/snapshot", Some(&token), &[], None).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (st, retained) = req_json(h2.port(), "GET", &format!("/api/bots/{bot2_id}"), None).await;
    assert_eq!(st, StatusCode::OK, "{retained}");
    assert_eq!(retained["bot"]["botId"], bot2_id);
    let (st, original) = req_json(h2.port(), "GET", &format!("/api/bots/{bot_id}"), None).await;
    assert_eq!(st, StatusCode::OK, "{original}");
    assert_eq!(original["bot"]["policyEpoch"], 7);

    let (st, online_rejected) = req_json(
        h2.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": file_name })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{online_rejected}");
    assert_eq!(online_rejected["error"]["code"], "offline_restore_required");
    assert_eq!(live_restore_state(&h2, ids), before);

    let root = h2.root.clone();
    let data_dir = h2.data_dir.clone();
    let lock_home = root.join("home");
    h2.shutdown_and_release_db().await;

    let mut restore_opts = OfflineBackupRestoreOptions::new(
        data_dir.clone(),
        data_dir.join("backups").join(&file_name),
    );
    restore_opts.lock_home = Some(lock_home);
    restore_opts.migrations_dir = Some(migrations_dir());
    let restored = restore_backup_offline(restore_opts).expect("offline restore must succeed");
    assert!(restored.ok);
    assert!(restored.restored);
    assert!(restored.sqlite_sanitization.sanitized_desk_db);
    assert!(restored.estop_active);
    assert!(restored.estop_epoch >= 2);

    let h3 = Harness::start_at(root).await;

    let (st, bot1_after) = req_json(h3.port(), "GET", &format!("/api/bots/{bot_id}"), None).await;
    assert_eq!(st, StatusCode::OK, "{bot1_after}");
    assert_eq!(bot1_after["bot"]["policyEpoch"], 8);
    let routines_after = bot1_after["routines"].as_array().expect("routines");
    let target_routine = routines_after
        .iter()
        .find(|r| r["routineId"].as_str() == Some(&routine_id))
        .expect("restored routine");
    assert_eq!(target_routine["state"], "paused");
    assert_eq!(target_routine["paused"], true);

    let (st, bot2_after) = req_json(h3.port(), "GET", &format!("/api/bots/{bot2_id}"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{bot2_after}");

    let (st, approvals_after) = req_json(
        h3.port(),
        "GET",
        &format!("/api/bots/{bot_id}/approvals"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approvals_after}");
    let app_row = approvals_after["approvals"]
        .as_array()
        .expect("approvals")
        .iter()
        .find(|a| a["approvalId"].as_str() == Some(&approval_id))
        .expect("restored approval");
    assert_eq!(app_row["status"], "void");

    {
        let db = DeskDb::open(&h3.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open post-restore db");
        db.with_conn(|conn| {
            let step_state: String = conn.query_row(
                "SELECT state FROM bot_run_steps WHERE step_id = ?1",
                params![step_id],
                |r| r.get(0),
            )?;
            assert_eq!(step_state, "uncertain");
            let run_state: String = conn.query_row(
                "SELECT state FROM bot_runs WHERE run_id = ?1",
                params![run_id],
                |r| r.get(0),
            )?;
            assert_eq!(run_state, "ESTOPPED");
            Ok(())
        })
        .expect("verify sanitized step and run");
    }

    h3.shutdown_and_cleanup().await;

    let h_quarantine =
        Harness::start_with_mode(temp_root("quarantine"), HostMode::Quarantine).await;
    let (st, q_err) = req_json(
        h_quarantine.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": file_name })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{q_err}");
    assert_eq!(q_err["error"]["code"], "host_mode_blocked");
    h_quarantine.shutdown_and_cleanup().await;
}

#[tokio::test]
async fn a_rejected_bot_mcp_save_restores_the_remembered_secret() {
    let h = Harness::start("mcp-rollback").await;
    let keystore = std::sync::Arc::new(InMemoryKeyStore::new());
    let reopen = || {
        let vault = std::sync::Arc::new(ServerVault::with_backends(
            Some(h.data_dir.clone()),
            keystore.clone(),
            std::sync::Arc::new(MapEnvLookup::empty()),
        ));
        let _ = vault.load_persisted();
        h.server.replace_test_vault(std::sync::Arc::clone(&vault));
        vault
    };
    let (st, created) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({ "displayName": "Kept Bot", "slug": "kept-bot", "role": "Reviewer" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();
    let path = format!("/api/bots/{bot_id}/mcp-connectors");
    let vault_key = format!("mcp.{bot_id}.linear-kept");
    let mock = spawn_mock_mcp_server(false).await;
    h.server
        .set_connector_egress_override("mcp-kept.test:80", mock);
    let request = |mode: &str, token: &str| {
        json!({
            "connectorId": "linear-kept",
            "url": "http://mcp-kept.test/mcp",
            "headers": { "Authorization": format!("Bearer {token}") },
            "persistenceMode": mode
        })
    };
    let kept = |vault: &ServerVault| {
        vault
            .get_secret(&vault_key)
            .is_some_and(|value| value.contains("synthetic-first-token"))
    };

    reopen();
    let (st, saved) = req_json(
        h.port(),
        "POST",
        &path,
        Some(request("remember", "synthetic-first-token")),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{saved}");

    let db =
        DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_mcp_insert BEFORE INSERT ON bot_connections \
             BEGIN SELECT RAISE(ABORT, 'injected_upsert_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install upsert fail trigger");
    for mode in ["remember", "memory_only"] {
        let vault = reopen();
        let (st, refused) = req_json(
            h.port(),
            "POST",
            &path,
            Some(request(mode, "synthetic-second-token")),
        )
        .await;
        assert!(st.is_server_error(), "{refused}");
        assert!(kept(&vault), "{mode}");
        assert!(kept(&reopen()), "{mode}");
    }
    h.shutdown_and_cleanup().await;
}

#[tokio::test]
async fn onboarding_first_chat_accept_and_mcp_connectors_persist_and_enforce_guards() {
    let h = Harness::start("onboarding").await;

    let (st, created_bot) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Onboarding PR Bot",
            "slug": "onboarding-pr-bot",
            "role": "Reviewer",
            "originTemplateId": "pr_review"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, plain_bot) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Plain Bot",
            "slug": "plain-bot",
            "role": "Helper"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{plain_bot}");
    let plain_bot_id = plain_bot["bot"]["botId"]
        .as_str()
        .expect("plainBotId")
        .to_string();

    let (st, detail_before) = req_json(h.port(), "GET", &format!("/api/bots/{bot_id}"), None).await;
    assert_eq!(st, StatusCode::OK, "{detail_before}");
    assert_eq!(
        detail_before["firstChatProposal"]["templateId"],
        "pr_review"
    );
    assert_eq!(detail_before["firstChatProposal"]["accepted"], false);

    let (st, no_proposal) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{plain_bot_id}/onboarding/first-chat/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{no_proposal}");
    assert_eq!(no_proposal["error"]["code"], "proposal_not_found");

    let (st, estop_on) = req_json(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_on}");

    let (st, estop_accept) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/onboarding/first-chat/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{estop_accept}");
    assert_eq!(estop_accept["error"]["code"], "E_ESTOP");

    let (st, estop_mcp) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/mcp-connectors"),
        Some(json!({
            "connectorId": "linear-mcp",
            "url": "https://mcp.linear.app/sse"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{estop_mcp}");
    assert_eq!(estop_mcp["error"]["code"], "E_ESTOP");

    let (st, estop_off) = req_json(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_off}");

    let (st, accepted) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/onboarding/first-chat/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{accepted}");
    assert_eq!(accepted["accepted"], true);
    assert_eq!(accepted["botId"], bot_id);
    assert_eq!(
        accepted["routineId"],
        format!("{bot_id}:pr_review_follow_up")
    );
    assert_eq!(accepted["paused"], true);
    assert_eq!(accepted["state"], "paused");
    assert_eq!(accepted["cron"], "0 9 * * 1-5");

    let (st, repeat_accept) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/onboarding/first-chat/accept"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{repeat_accept}");
    assert_eq!(repeat_accept["routineId"], accepted["routineId"]);

    let (st, detail_after) = req_json(h.port(), "GET", &format!("/api/bots/{bot_id}"), None).await;
    assert_eq!(st, StatusCode::OK, "{detail_after}");
    assert_eq!(detail_after["firstChatProposal"]["accepted"], true);
    let routines = detail_after["routines"].as_array().expect("routines");
    assert_eq!(routines.len(), 1);
    assert_eq!(routines[0]["state"], "paused");

    let (st, reserved_err) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/mcp-connectors"),
        Some(json!({
            "connectorId": "desk",
            "url": "https://mcp.example.com/mcp"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{reserved_err}");
    assert_eq!(reserved_err["error"]["code"], "reserved_connector_id");

    let (st, ssrf_err) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/mcp-connectors"),
        Some(json!({
            "connectorId": "bad-ssrf",
            "url": "http://169.254.169.254/latest/meta-data"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ssrf_err}");
    assert_eq!(ssrf_err["error"]["code"], "ssrf_blocked");

    let ok_addr = spawn_mock_mcp_server(false).await;
    h.server
        .set_connector_egress_override("mcp-onboarding.test:80", ok_addr);
    let (st, ok_mcp) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/mcp-connectors"),
        Some(json!({
            "connectorId": "linear-ro",
            "url": "http://mcp-onboarding.test/mcp",
            "headers": { "Authorization": "Bearer secret-onboarding-token-xyz" },
            "verifiedReadOnly": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ok_mcp}");
    assert_eq!(ok_mcp["ok"], true);
    assert_eq!(ok_mcp["botId"], bot_id);
    assert_eq!(ok_mcp["connectorId"], "linear-ro");
    assert_eq!(ok_mcp["verifiedReadOnly"], true);
    assert_eq!(ok_mcp["discovered"], true);
    assert_eq!(ok_mcp["capabilities"]["tools"]["listChanged"], true);

    let err_addr = spawn_mock_mcp_server(true).await;
    h.server
        .set_connector_egress_override("mcp-broken.test:80", err_addr);
    let (st, fail_mcp) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/mcp-connectors"),
        Some(json!({
            "connectorId": "broken-mcp",
            "url": "http://mcp-broken.test/mcp",
            "headers": { "X-Api-Key": "custom-secret-value-9999" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{fail_mcp}");
    assert_eq!(fail_mcp["ok"], true);
    assert_eq!(fail_mcp["discovered"], false);
    let disc_err = fail_mcp["discoveryError"].as_str().unwrap_or("");
    assert!(!disc_err.contains("custom-secret-value-9999"));

    let (st, integrations) = req_json(
        h.port(),
        "GET",
        &format!("/api/bots/{bot_id}/integrations"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{integrations}");
    let connectors = integrations["connectors"].as_array().expect("connectors");
    assert!(
        connectors
            .iter()
            .any(|c| c["connectorId"] == "linear-ro" && c["verifiedReadOnly"] == true),
        "{integrations}"
    );

    let (st, channels) = req_json(h.port(), "GET", "/api/connectors", None).await;
    assert_eq!(st, StatusCode::OK, "{channels}");
    let summaries = channels["mcpConnectors"].as_array().expect("mcpConnectors");
    assert!(
        summaries
            .iter()
            .any(|c| c["botId"] == bot_id && c["connectorId"] == "linear-ro"),
        "{channels}"
    );

    let ro_token = pair_readonly(&h).await;
    let (st, ro_accept_err) = req_json_with_token(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/onboarding/first-chat/accept"),
        Some(&ro_token),
        &[],
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_accept_err}");
    assert_eq!(ro_accept_err["error"]["code"], "forbidden");

    h.shutdown_and_cleanup().await;
}

fn c38_credential_state(data_dir: &std::path::Path) -> Value {
    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open c38 live db");
    db.with_conn(|conn| {
        let mut accounts = conn.prepare(
            "SELECT id, enabled, archived_at FROM provider_accounts ORDER BY id",
        )?;
        let accounts = accounts
            .query_map([], |r| {
                Ok(json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?
                ]))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut generations = conn.prepare(
            "SELECT account_id, generation, registration_id FROM provider_account_key_generations ORDER BY account_id",
        )?;
        let generations = generations
            .query_map([], |r| {
                Ok(json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?
                ]))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut tokens =
            conn.prepare("SELECT id, token_hash, revoked_at FROM mcp_tokens ORDER BY id")?;
        let tokens = tokens
            .query_map([], |r| {
                Ok(json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?
                ]))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut bots =
            conn.prepare("SELECT bot_id, policy_epoch, state FROM bots ORDER BY bot_id")?;
        let bots = bots
            .query_map([], |r| {
                Ok(json!([
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?
                ]))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({
            "accounts": accounts,
            "generations": generations,
            "tokens": tokens,
            "bots": bots,
        }))
    })
    .expect("read c38 credential state")
}

fn c38_restore_leftovers(dir: &std::path::Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_str().map(ToString::to_string))
                .filter(|name| name.contains(".restore-"))
                .collect()
        })
        .unwrap_or_default()
}

fn c38_journal_header(path: &std::path::Path) -> [u8; 2] {
    let raw = fs::read(path).expect("read db header");
    assert!(raw.len() >= 100, "db header too short");
    [raw[18], raw[19]]
}

fn c38_file_sha(path: &std::path::Path) -> String {
    af_desk_db::write::sha256_lower_hex(&fs::read(path).expect("read file for sha"))
}

async fn c38_seed_backup(label: &str) -> (PathBuf, PathBuf, String, String, PathBuf) {
    let root = temp_root(label);
    let h = Harness::start_at(root.clone()).await;
    let (st, created_bot) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "C38 Keeper",
            "slug": "c38-keeper",
            "role": "Researcher"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let (kept_id, revoked_id) = {
        let db = DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open c38 seed db");
        let kept = db
            .create_provider_account(&json!({
                "providerKind": "claude",
                "label": "c38-kept",
                "authMode": "subscription_cli"
            }))
            .expect("create kept account");
        let revoked = db
            .create_provider_account(&json!({
                "providerKind": "codex",
                "label": "c38-revoked",
                "authMode": "subscription_cli"
            }))
            .expect("create revoked account");
        db.issue_mcp_token("c38-token-revoked-after-backup", "agent", "c38-s1", None)
            .expect("issue token one");
        db.issue_mcp_token("c38-token-still-active", "agent", "c38-s2", None)
            .expect("issue token two");
        (
            kept["id"].as_str().expect("kept id").to_string(),
            revoked["id"].as_str().expect("revoked id").to_string(),
        )
    };
    let (st, backup_res) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{backup_res}");
    let file_name = backup_res["fileName"]
        .as_str()
        .expect("fileName")
        .to_string();
    {
        let db = DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open c38 post-backup db");
        db.delete_provider_account_revoking_key(&revoked_id)
            .expect("revoke account after backup");
        assert!(
            db.revoke_mcp_token("c38-token-revoked-after-backup")
                .expect("revoke token after backup")
        );
    }
    let data_dir = h.data_dir.clone();
    h.shutdown_and_release_db().await;
    (
        root,
        data_dir.join("backups").join(file_name),
        kept_id,
        revoked_id,
        data_dir,
    )
}

#[tokio::test]
async fn c38_offline_restore_does_not_revive_revoked_accounts_keys_or_mcp_tokens() {
    let (root, backup_path, kept_id, revoked_id, data_dir) =
        c38_seed_backup("c38-credentials").await;
    let lock_home = root.join("home");

    let mut opts = OfflineBackupRestoreOptions::new(data_dir.clone(), backup_path.clone());
    opts.lock_home = Some(lock_home.clone());
    opts.migrations_dir = Some(migrations_dir());
    let restored = restore_backup_offline(opts).expect("c38 offline restore must succeed");
    assert!(restored.ok && restored.restored);
    assert_eq!(
        restored
            .sqlite_sanitization
            .archived_restored_provider_accounts,
        1
    );
    assert!(restored.sqlite_sanitization.revoked_restored_mcp_tokens >= 2);
    assert!(restored.sqlite_sanitization.carried_forward_key_generations >= 1);
    assert!(c38_restore_leftovers(&data_dir).is_empty());

    let h = Harness::start_at(root.clone()).await;
    {
        let db = DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open c38 restored db");
        let revoked = db
            .get_provider_account(&revoked_id)
            .expect("revoked account row stays for audit");
        assert_eq!(revoked["enabled"], false, "{revoked}");
        assert!(revoked["archivedAt"].is_string(), "{revoked}");
        let kept = db
            .get_provider_account(&kept_id)
            .expect("kept account restored");
        assert!(kept["archivedAt"].is_null(), "{kept}");
        let active_ids: Vec<String> = db
            .list_provider_accounts()
            .expect("list accounts")
            .iter()
            .filter_map(|a| a["id"].as_str().map(ToString::to_string))
            .collect();
        assert!(active_ids.contains(&kept_id));
        assert!(!active_ids.contains(&revoked_id));
        assert!(
            db.provider_account_key_generation(&revoked_id)
                .expect("revoked generation")
                >= 2
        );
        assert!(
            !db.provider_account_key_registrations()
                .expect("registrations")
                .contains_key(&revoked_id)
        );
        assert_eq!(
            db.verify_mcp_token("c38-token-revoked-after-backup")
                .expect("verify revoked token"),
            None
        );
        assert_eq!(
            db.verify_mcp_token("c38-token-still-active")
                .expect("verify pre-restore token"),
            None
        );
    }
    let (st, bots) = req_json(h.port(), "GET", "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{bots}");
    h.shutdown_and_release_db().await;

    let mut replay = OfflineBackupRestoreOptions::new(data_dir.clone(), backup_path);
    replay.lock_home = Some(lock_home);
    replay.migrations_dir = Some(migrations_dir());
    let replayed = restore_backup_offline(replay).expect("c38 second restore must succeed");
    assert_eq!(
        replayed
            .sqlite_sanitization
            .archived_restored_provider_accounts,
        1
    );
    let after_replay = c38_credential_state(&data_dir);
    let tokens = after_replay["tokens"].as_array().expect("tokens");
    assert!(tokens.iter().all(|t| t[2].is_string()), "{after_replay}");
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn c38_failed_offline_restore_preserves_live_data_and_reports_failure() {
    let (root, backup_path, kept_id, revoked_id, data_dir) = c38_seed_backup("c38-atomic").await;
    let lock_home = root.join("home");
    let live_db = data_dir.join("agentflow.db");
    let before = c38_credential_state(&data_dir);
    assert!(
        before["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .all(|a| a[0] != revoked_id.as_str())
    );
    assert!(
        before["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .any(|a| a[0] == kept_id.as_str())
    );

    let scratch = root.join("c38-scratch");
    fs::create_dir_all(&scratch).expect("scratch dir");
    let garbage = scratch.join("backup-garbage.db");
    fs::write(&garbage, b"definitely not a sqlite database").expect("write garbage");
    let foreign = scratch.join("backup-foreign.db");
    {
        let conn = af_desk_db::rusqlite::Connection::open(&foreign).expect("open foreign db");
        conn.execute_batch("CREATE TABLE unrelated (x INTEGER); INSERT INTO unrelated VALUES (1);")
            .expect("seed foreign db");
    }
    let tampered = scratch.join("backup-tampered.db");
    fs::copy(&backup_path, &tampered).expect("copy backup for tamper");
    {
        let conn = af_desk_db::rusqlite::Connection::open(&tampered).expect("open tampered");
        conn.execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             UPDATE bots SET policy_epoch = -5;",
        )
        .expect("tamper policy epochs");
    }
    let truncated = scratch.join("backup-truncated.db");
    let backup_bytes = fs::read(&backup_path).expect("read backup bytes");
    fs::write(&truncated, &backup_bytes[..backup_bytes.len() / 3]).expect("write truncated");
    let missing = scratch.join("backup-missing.db");
    let mut cases = vec![garbage, foreign, tampered, truncated, missing];
    #[cfg(unix)]
    {
        let link = scratch.join("backup-link.db");
        std::os::unix::fs::symlink(&backup_path, &link).expect("symlink backup");
        cases.push(link);
    }

    let wal_header = c38_journal_header(&live_db);
    assert_eq!(wal_header, [2, 2], "live db must start in WAL mode");
    for bad in cases {
        let mut opts = OfflineBackupRestoreOptions::new(data_dir.clone(), bad.clone());
        opts.lock_home = Some(lock_home.clone());
        opts.migrations_dir = Some(migrations_dir());
        let err = restore_backup_offline(opts).expect_err("bad backup must fail restore");
        assert!(!err.message.is_empty(), "{}", bad.display());
        assert_eq!(
            c38_journal_header(&live_db),
            wal_header,
            "live db journal mode changed after failed restore from {}",
            bad.display()
        );
        assert!(
            c38_restore_leftovers(&data_dir).is_empty(),
            "staging leftovers after {}: {:?}",
            bad.display(),
            c38_restore_leftovers(&data_dir)
        );
        assert_eq!(c38_credential_state(&data_dir), before, "{}", bad.display());
    }

    let h = Harness::start_at(root.clone()).await;
    let mut locked = OfflineBackupRestoreOptions::new(data_dir.clone(), backup_path.clone());
    locked.lock_home = Some(lock_home.clone());
    locked.migrations_dir = Some(migrations_dir());
    let lock_err = restore_backup_offline(locked).expect_err("restore under live server must fail");
    assert_eq!(
        lock_err.code,
        af_desk_server::host_adopt::HostAdoptErrorCode::ServerLockHeld
    );
    let (st, bots) = req_json(h.port(), "GET", "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{bots}");
    h.shutdown_and_release_db().await;
    let before_moved = c38_credential_state(&data_dir);

    let moved_root = temp_root("c38-moved-home");
    let moved_home = moved_root.join("data");
    let moved_lock = moved_root.join("home");
    fs::create_dir_all(&moved_home).expect("moved home");
    let original_sha = c38_file_sha(&live_db);
    let mut moved = OfflineBackupRestoreOptions::new(moved_home.clone(), backup_path.clone());
    moved.lock_home = Some(moved_lock);
    moved.migrations_dir = Some(migrations_dir());
    let moved_res = restore_backup_offline(moved).expect("restore into moved home");
    assert!(moved_res.ok && moved_res.restored);
    assert!(moved_res.sqlite_sanitization.revoked_restored_mcp_tokens >= 2);
    assert_eq!(c38_file_sha(&live_db), original_sha);
    assert_eq!(c38_credential_state(&data_dir), before_moved);
    let moved_state = c38_credential_state(&moved_home);
    assert!(
        moved_state["tokens"]
            .as_array()
            .expect("moved tokens")
            .iter()
            .all(|t| t[2].is_string()),
        "{moved_state}"
    );
    assert!(c38_restore_leftovers(&moved_home).is_empty());
    c38_assert_fresh_host_unbound(
        &moved_res,
        &moved_state,
        &[kept_id.as_str(), revoked_id.as_str()],
    );

    let empty_root = temp_root("c38-empty-live-home");
    let empty_home = empty_root.join("data");
    fs::create_dir_all(&empty_home).expect("empty live home");
    DeskDb::open(&empty_home.join("agentflow.db"), Some(&migrations_dir()))
        .expect("create empty live db")
        .close()
        .expect("close empty live db");
    let mut empty = OfflineBackupRestoreOptions::new(empty_home.clone(), backup_path.clone());
    empty.lock_home = Some(empty_root.join("home"));
    empty.migrations_dir = Some(migrations_dir());
    let empty_res = restore_backup_offline(empty).expect("restore into empty live db");
    assert!(empty_res.ok && empty_res.restored);
    let empty_state = c38_credential_state(&empty_home);
    c38_assert_fresh_host_unbound(
        &empty_res,
        &empty_state,
        &[kept_id.as_str(), revoked_id.as_str()],
    );
    assert_eq!(empty_state["accounts"], moved_state["accounts"]);
    assert_eq!(empty_state["generations"], moved_state["generations"]);

    let _ = fs::remove_dir_all(empty_root);
    let _ = fs::remove_dir_all(moved_root);
    let _ = fs::remove_dir_all(root);
}

fn c38_assert_fresh_host_unbound(
    res: &af_desk_server::host_adopt::OfflineBackupRestoreResult,
    state: &Value,
    account_ids: &[&str],
) {
    assert!(res.sqlite_sanitization.revoked_restored_mcp_tokens >= 2);
    assert_eq!(
        res.sqlite_sanitization.archived_restored_provider_accounts,
        0
    );
    assert!(
        res.sqlite_sanitization.reset_restored_key_registrations >= account_ids.len() as u64,
        "{state}"
    );
    let accounts = state["accounts"].as_array().expect("accounts");
    let generations = state["generations"].as_array().expect("generations");
    for id in account_ids {
        assert!(accounts.iter().any(|a| a[0] == *id), "{id}: {state}");
        let row = generations
            .iter()
            .find(|g| g[0] == *id)
            .unwrap_or_else(|| panic!("{id} has no bumped key generation: {state}"));
        assert!(row[1].as_i64().expect("generation") >= 1, "{state}");
        assert!(row[2].is_null(), "{id} kept key binding: {state}");
    }
    assert!(generations.iter().all(|g| g[2].is_null()), "{state}");
    assert!(
        state["tokens"]
            .as_array()
            .expect("tokens")
            .iter()
            .all(|t| t[2].is_string()),
        "{state}"
    );
}
