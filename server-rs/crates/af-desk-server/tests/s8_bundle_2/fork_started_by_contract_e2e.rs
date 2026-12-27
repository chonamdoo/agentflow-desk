#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use futures_util::{SinkExt, StreamExt};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-fork-contract-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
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

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn run_git_sync(cwd: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .current_dir(cwd)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("create repo dir");
    run_git_sync(dir, &["init"]);
    run_git_sync(dir, &["config", "user.email", "test@example.com"]);
    run_git_sync(dir, &["config", "user.name", "Test User"]);
    fs::write(dir.join("README.md"), "hello\n").expect("write readme");
    run_git_sync(dir, &["add", "."]);
    run_git_sync(dir, &["commit", "-m", "init"]);
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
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
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    let payload = match body {
        Some(val) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(&val).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let json = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, json)
}

async fn connect_ws(
    port: u16,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("header"),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    ws
}

async fn spawn_test_server(root: &Path) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock-home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock home");
    spawn_server_with_isolated_discovery(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "fork-contract-test".to_string(),
            instance_id: "fork-contract-test".to_string(),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server")
}

async fn wait_for_ws_session_created(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    expected_session_id: &str,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for realtime session.created for {expected_session_id}"
        );
        let frame = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("ws frame timeout")
            .expect("ws stream open")
            .expect("ws frame ok");
        let Message::Text(text) = frame else {
            continue;
        };
        let Ok(msg) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if msg["type"] != "events" {
            continue;
        }
        for ev in msg["events"].as_array().into_iter().flatten() {
            if ev["type"] == "session.created"
                && ev["payload"]["session"]["id"].as_str() == Some(expected_session_id)
            {
                return ev["payload"]["session"].clone();
            }
        }
    }
}

#[tokio::test]
async fn fork_session_http_snapshot_and_ws_match_contracts() {
    let guard = TempDirGuard::new("http-snapshot-ws");
    let repo_dir = guard.path().join("repo");
    init_git_repo(&repo_dir);

    let srv = spawn_test_server(guard.path()).await;
    srv.set_ws_reconcile_interval(Some(Duration::from_secs(30)));
    let port = srv.port();

    let mut ws = connect_ws(port).await;
    let _ = ws.next().await.expect("hello").expect("ok");
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe");

    let (st_proj, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Fork Contract Repo",
            "path": repo_dir.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj_body}");
    let project_id = proj_body["project"]["id"]
        .as_str()
        .or_else(|| proj_body["id"].as_str())
        .expect("project id")
        .to_string();

    let mut forked_pairs: Vec<(String, String, Option<String>)> = Vec::new();
    for (provider, turn_id) in [
        ("claude", None),
        ("codex", Some("turn-codex-1")),
        ("agy", None),
    ] {
        let (st_create, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": provider,
                "title": format!("Source {provider}"),
                "cwd": repo_dir.display().to_string(),
            })),
        )
        .await;
        assert_eq!(st_create, StatusCode::CREATED, "{created}");
        let source_id = created["sessionId"]
            .as_str()
            .expect("source sessionId")
            .to_string();

        let fork_req = match turn_id {
            Some(tid) => {
                let db = DeskDb::open(&guard.path().join("data").join("agentflow.db"), None)
                    .expect("open db");
                let head_sha = String::from_utf8_lossy(
                    &af_desk_server::git_env::git_std_command()
                        .current_dir(&repo_dir)
                        .args(["rev-parse", "HEAD"])
                        .output()
                        .expect("rev-parse HEAD")
                        .stdout,
                )
                .trim()
                .to_string();
                let source_rec = db.get_session(&source_id).expect("source rec");
                db.with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                         VALUES (?1, ?2, ?3, 'completed', '2026-12-13T00:00:00.000Z', '2026-12-13T00:00:01.000Z')",
                        af_desk_db::rusqlite::params![source_id, tid, source_rec.root_thread_id],
                    )?;
                    Ok(())
                })
                .expect("insert codex turn");
                let cp_ref =
                    af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&source_id, 0);
                run_git_sync(&repo_dir, &["update-ref", &cp_ref, &head_sha]);
                db.insert_session_checkpoint(
                    &source_id,
                    0,
                    &cp_ref,
                    &head_sha,
                    Some(tid),
                    "2026-12-13T00:00:01.000Z",
                )
                .expect("insert codex checkpoint");
                json!({ "title": format!("Fork {provider}"), "turnId": tid })
            }
            None => json!({}),
        };
        let (st_fork, fork_body) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{source_id}/fork"),
            Some(fork_req),
        )
        .await;
        assert_eq!(st_fork, StatusCode::CREATED, "{fork_body}");

        let forked_id = fork_body["sessionId"]
            .as_str()
            .expect("ForkSessionResponse top-level sessionId")
            .to_string();
        assert_eq!(
            fork_body["session"]["id"].as_str(),
            Some(forked_id.as_str())
        );
        assert_eq!(fork_body["session"]["startedBy"], json!({ "kind": "user" }));

        let mut expected_forked_from = json!({
            "sessionId": source_id,
            "checkpoint": if turn_id.is_some() { json!(0) } else { Value::Null },
            "kind": "fork",
        });
        if let Some(tid) = turn_id {
            expected_forked_from["turnId"] = Value::String(tid.to_string());
        }
        assert_eq!(fork_body["session"]["forkedFrom"], expected_forked_from);

        let ws_session = wait_for_ws_session_created(&mut ws, &forked_id).await;
        assert_eq!(ws_session["startedBy"], json!({ "kind": "user" }));
        assert_eq!(ws_session["forkedFrom"], expected_forked_from);

        forked_pairs.push((source_id, forked_id, turn_id.map(ToString::to_string)));
    }

    let db = DeskDb::open(&guard.path().join("data").join("agentflow.db"), None).expect("open db");
    let first_source_id = forked_pairs[0].0.clone();
    let legacy_raw_id = "legacy-fork-raw-row";
    let legacy_unquoted_id = "legacy-handoff-missing-cp";
    let legacy_schedule_id = "legacy-schedule-string-row";
    let cwd_str = repo_dir.display().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, forked_from, created_at, updated_at)
             VALUES (?1, ?2, 'agent', '\"human\"', 'Legacy fork', 'session:legacy-fork-raw-row', ?3, 'claude', 'auto', 'idle', ?4, ?5, '2026-12-13T00:00:00.000Z', '2026-12-13T00:00:00.000Z')",
            af_desk_db::rusqlite::params![
                legacy_raw_id,
                project_id,
                json!({ "projectId": project_id }).to_string(),
                cwd_str,
                first_source_id,
            ],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, forked_from, created_at, updated_at)
             VALUES (?1, ?2, 'agent', 'human', 'Legacy handoff', 'session:legacy-handoff-missing-cp', ?3, 'codex', 'auto', 'idle', ?4, ?5, '2026-12-13T00:00:01.000Z', '2026-12-13T00:00:01.000Z')",
            af_desk_db::rusqlite::params![
                legacy_unquoted_id,
                project_id,
                json!({ "projectId": project_id }).to_string(),
                cwd_str,
                json!({ "sessionId": first_source_id, "kind": "handoff" }).to_string(),
            ],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, forked_from, created_at, updated_at)
             VALUES (?1, ?2, 'agent', '\"schedule\"', 'Legacy schedule', 'session:legacy-schedule-string-row', ?3, 'claude', 'supervised', 'idle', ?4, NULL, '2026-12-13T00:00:02.000Z', '2026-12-13T00:00:02.000Z')",
            af_desk_db::rusqlite::params![
                legacy_schedule_id,
                project_id,
                json!({ "projectId": project_id }).to_string(),
                cwd_str,
            ],
        )?;
        Ok(())
    })
    .expect("insert legacy rows");
    drop(db);

    let (st_snap, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap, StatusCode::OK, "{snap}");
    let sessions = snap["sessions"].as_array().expect("snapshot sessions");

    for (source_id, forked_id, turn_id) in &forked_pairs {
        let found = sessions
            .iter()
            .find(|s| s["id"].as_str() == Some(forked_id.as_str()))
            .expect("forked session in snapshot");
        assert_eq!(found["startedBy"], json!({ "kind": "user" }));
        let mut expected_origin = json!({
            "sessionId": source_id,
            "checkpoint": if turn_id.is_some() { json!(0) } else { Value::Null },
            "kind": "fork",
        });
        if let Some(tid) = turn_id {
            expected_origin["turnId"] = Value::String(tid.clone());
        }
        assert_eq!(found["forkedFrom"], expected_origin);
    }

    let legacy_raw = sessions
        .iter()
        .find(|s| s["id"].as_str() == Some(legacy_raw_id))
        .expect("legacy raw row in snapshot");
    assert_eq!(legacy_raw["startedBy"], json!({ "kind": "user" }));
    assert_eq!(
        legacy_raw["forkedFrom"],
        json!({
            "sessionId": first_source_id,
            "checkpoint": Value::Null,
            "kind": "fork"
        })
    );

    let legacy_handoff = sessions
        .iter()
        .find(|s| s["id"].as_str() == Some(legacy_unquoted_id))
        .expect("legacy handoff row in snapshot");
    assert_eq!(legacy_handoff["startedBy"], json!({ "kind": "user" }));
    assert_eq!(
        legacy_handoff["forkedFrom"],
        json!({
            "sessionId": first_source_id,
            "checkpoint": Value::Null,
            "kind": "handoff"
        })
    );

    let legacy_sched = sessions
        .iter()
        .find(|s| s["id"].as_str() == Some(legacy_schedule_id))
        .expect("legacy schedule row in snapshot");
    assert_eq!(legacy_sched["startedBy"], json!({ "kind": "automation" }));
    assert_eq!(legacy_sched["forkedFrom"], Value::Null);

    let _ = ws.close(None).await;
    srv.shutdown().await;
}

#[tokio::test]
async fn fork_session_preserves_agy_read_only_fail_closed_guard() {
    let guard = TempDirGuard::new("agy-ro-guard");
    let repo_dir = guard.path().join("repo");
    init_git_repo(&repo_dir);

    let srv = spawn_test_server(guard.path()).await;
    let port = srv.port();

    let (st_proj, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Agy RO Guard Repo",
            "path": repo_dir.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj_body}");
    let project_id = proj_body["project"]["id"]
        .as_str()
        .or_else(|| proj_body["id"].as_str())
        .expect("project id")
        .to_string();

    let (st_create, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "autonomy": "read_only",
            "cwd": repo_dir.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st_create, StatusCode::CREATED, "{created}");
    let source_id = created["sessionId"].as_str().expect("source sessionId");

    let (st_fork, fork_err) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{source_id}/fork"),
        Some(json!({
            "provider": "agy",
            "autonomy": "read_only",
        })),
    )
    .await;
    assert_eq!(st_fork, StatusCode::SERVICE_UNAVAILABLE, "{fork_err}");
    assert_eq!(fork_err["error"]["code"], "capability_unavailable");
    assert_eq!(fork_err["error"]["capability"], "providers.agy_read_only");

    srv.shutdown().await;
}
