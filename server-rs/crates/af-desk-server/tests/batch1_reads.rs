#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::ServerState;
use http::StatusCode;
use http_body_util::{BodyExt, Empty};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::Value;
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
        "af-desk-b1-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

async fn send_get(
    port: u16,
    path_and_query: &str,
    auth: bool,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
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
        .method("GET")
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{port}"));
    if auth {
        builder = builder.header("authorization", format!("Bearer {TEST_TOKEN}"));
    }
    let req = builder
        .body(Empty::<bytes::Bytes>::new())
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, headers, body)
}

#[tokio::test]
async fn batch1_serves_standalone_reads_static_web_and_containment_guards() {
    let root = temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let web_dir = root.join("web");
    let proj_dir = root.join("proj");
    fs::create_dir_all(data_dir.join("artifacts/s1")).expect("mkdir artifacts");
    fs::create_dir_all(web_dir.join("assets")).expect("mkdir assets");
    fs::create_dir_all(proj_dir.join(".codeden")).expect("mkdir proj config");
    fs::create_dir_all(proj_dir.join("src")).expect("mkdir proj src");

    fs::write(web_dir.join("index.html"), "<!doctype html><h1>SPA</h1>").expect("write index");
    fs::write(
        web_dir.join("manifest.webmanifest"),
        r#"{"name":"AgentFlow"}"#,
    )
    .expect("write pwa");
    fs::write(web_dir.join("assets/app.js"), "console.log('ok');").expect("write js");
    fs::write(
        proj_dir.join(".codeden/config.json"),
        r#"{"checks":[{"id":"c1","cmd":"true"}]}"#,
    )
    .expect("write checks");
    fs::write(proj_dir.join("src/main.rs"), "fn main() {}\n").expect("write src");
    fs::write(
        data_dir.join("artifacts/s1/shot.png"),
        [0x89, 0x50, 0x4E, 0x47],
    )
    .expect("write png");
    fs::write(
        data_dir.join("settings.json"),
        r#"{"locale":"ko","theme":"dark"}"#,
    )
    .expect("write settings");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b1".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-b1".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: Some(web_dir.clone()),
        migrations_dir: Some(migrations_dir()),
    };

    let state = Arc::new(
        ServerState::from_config(cfg, 0, None)
            .await
            .expect("from_config"),
    );

    if let Some(db) = state.db.as_ref() {
        let proj_str = proj_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'project.created', '{}', '2026-11-28T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p1', 'local', 'Demo', 'demo', ?1, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'Task1', 'wk1', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', ?1, '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at, archived_at)
                 VALUES ('s2', 'p1', 'agent', '{\"kind\":\"human\"}', 'OldTask', 'wk2', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'idle', ?1, '2026-11-27T00:01:00Z', '2026-11-27T00:01:00Z', '2026-11-28T00:02:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-11-28T00:01:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 'tu1', 'th1', 'completed', '2026-11-28T00:01:01Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s1', 'it1', 'th1', 'tu1', 0, 'tool_call', 'completed', '{\"id\":\"it1\",\"kind\":\"tool_call\",\"toolKind\":\"bash\",\"output\":{\"text\":\"unique-b1-match\",\"truncated\":false}}', '2026-11-28T00:01:02Z', '2026-11-28T00:01:02Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, title, project_id, session_id, created_at, updated_at)
                 VALUES ('in1', 'question', 'open', 'Confirm', 'p1', 's1', '2026-11-28T00:01:03Z', '2026-11-28T00:01:03Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art1', 'image', 'shot.png', 'image/png', 'artifacts/s1/shot.png', 4, 'p1', 's1', '2026-11-28T00:01:04Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, input_tokens, output_tokens, reported_cost_usd, ts, updated_at)
                 VALUES ('s1', 'tu1', 'th1', 'p1', 'claude', 'claude-sonnet-5-5', 'agent', 'turn', 200, 80, 0.5, '2026-11-28T00:01:05Z', '2026-11-28T00:01:05Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed b1");
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let mut cfg2 = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b1".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-b1".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: root.join("lock2"),
        data_dir: Some(data_dir.clone()),
        web_dir: Some(web_dir.clone()),
        migrations_dir: Some(migrations_dir()),
    };
    cfg2.port = port;
    let state2 = Arc::new(
        ServerState::from_config(cfg2, port, None)
            .await
            .expect("from_config 2"),
    );
    let signals = af_desk_server::server::ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state2);
    let srv_task = tokio::spawn(async move {
        let _ = af_desk_server::server::serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, _, body) = send_get(port, "/.well-known/afdesk/environment", false).await;
    assert_eq!(st, StatusCode::OK);
    let env_json: Value = serde_json::from_slice(&body).expect("env json");
    assert_eq!(env_json.get("ok").and_then(Value::as_bool), Some(true));

    let (st, _, _) = send_get(port, "/manifest.webmanifest", false).await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = send_get(port, "/api/snapshot", false).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, _, body) = send_get(port, "/api/snapshot", true).await;
    assert_eq!(st, StatusCode::OK);
    let snap: Value = serde_json::from_slice(&body).expect("snapshot json");
    assert_eq!(snap.get("seq").and_then(Value::as_i64), Some(1));
    assert_eq!(
        snap.get("runner")
            .and_then(|r| r.get("state"))
            .and_then(Value::as_str),
        Some("disconnected")
    );
    assert!(
        snap.get("runner")
            .and_then(|r| r.get("providers"))
            .and_then(Value::as_array)
            .is_some()
    );
    assert_eq!(
        snap.get("archivedSessionCounts")
            .and_then(|c| c.get("p1"))
            .and_then(Value::as_i64),
        Some(1)
    );

    let (st, _, body) = send_get(port, "/api/activity", true).await;
    assert_eq!(st, StatusCode::OK);
    let act: Value = serde_json::from_slice(&body).expect("activity json");
    assert_eq!(act.get("running").and_then(Value::as_i64), Some(1));

    let (st, _, body) = send_get(port, "/api/settings", true).await;
    assert_eq!(st, StatusCode::OK);
    let settings: Value = serde_json::from_slice(&body).expect("settings json");
    assert_eq!(settings.get("theme").and_then(Value::as_str), Some("dark"));

    let (st, _, body) = send_get(port, "/api/af/state", true).await;
    assert_eq!(st, StatusCode::OK);
    assert!(serde_json::from_slice::<Value>(&body).is_ok());

    for ep in [
        "/api/projects",
        "/api/projects/p1",
        "/api/projects/p1/sessions/archived",
        "/api/projects/p1/files",
        "/api/projects/p1/checks",
        "/api/projects/p1/commands",
        "/api/sessions",
        "/api/sessions/s1",
        "/api/sessions/s1/snapshot?turns=1",
        "/api/sessions/s1/queue",
        "/api/sessions/s1/threads/th1/items",
        "/api/sessions/s1/items/it1/output",
        "/api/sessions/s1/export",
        "/api/sessions/s1/files",
        "/api/sessions/s1/files/content?path=src/main.rs",
        "/api/inbox",
        "/api/inbox/counts",
        "/api/inbox/in1",
        "/api/search/transcripts?q=unique-b1-match",
        "/api/usage/report?from=2026-11-28&to=2026-11-28",
        "/api/usage/export.csv?from=2026-11-28&to=2026-11-28",
        "/api/usage/sessions/s1",
        "/api/usage/projects/p1",
        "/api/usage/limits",
        "/api/usage/budgets",
        "/api/usage/settings",
        "/api/execution/backends",
        "/api/images/engines",
        "/api/artifacts",
        "/api/artifacts/art1/meta",
        "/api/af/diagnostics",
        "/api/af/retro/incidents",
        "/api/fs/list",
        "/api/files?root=project&projectId=p1&path=src/main.rs",
    ] {
        let (code, _, _) = send_get(port, ep, true).await;
        assert_eq!(code, StatusCode::OK, "expected 200 for {ep}");
    }

    let (st, headers, body) = send_get(port, "/api/artifacts/art1", true).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body, vec![0x89, 0x50, 0x4E, 0x47]);
    assert!(
        headers
            .iter()
            .any(|(k, v)| k == "content-security-policy" && v.contains("sandbox"))
    );

    let (st, _, _) = send_get(
        port,
        "/api/sessions/s1/files/content?path=..%2F..%2Fetc%2Fpasswd",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = send_get(port, "/api/files?root=claude&path=.credentials.json", true).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _, body) = send_get(port, "/", true).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("SPA"));

    let (st, _, body) = send_get(port, "/assets/app.js", true).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("console.log"));

    let (st, _, body) = send_get(port, "/dashboard/projects", true).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("SPA"));

    srv_task.abort();
    state2.release_lock();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}
