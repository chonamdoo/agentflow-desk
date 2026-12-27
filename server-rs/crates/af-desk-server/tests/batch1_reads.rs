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
    af_desk_db::test_support::migrations_dir()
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
    let icons = [
        "favicon-16x16.png",
        "favicon-32x32.png",
        "favicon-48x48.png",
        "favicon-180x180.png",
    ];
    for icon in icons {
        fs::write(web_dir.join(icon), "png").expect("write icon");
    }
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
        attach_port: None,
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

    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("fixture server");
    let port = server.port();
    let state = server.state();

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

    let (st, _, body) = send_get(port, "/.well-known/afdesk/environment", false).await;
    assert_eq!(st, StatusCode::OK);
    let env_json: Value = serde_json::from_slice(&body).expect("env json");
    assert_eq!(env_json.get("ok").and_then(Value::as_bool), Some(true));

    let (st, _, _) = send_get(port, "/manifest.webmanifest", false).await;
    assert_eq!(st, StatusCode::OK);

    for path in [
        "/favicon-16x16.png",
        "/favicon-32x32.png",
        "/favicon-48x48.png",
        "/favicon-180x180.png",
    ] {
        let (st, _, _) = send_get(port, path, false).await;
        assert_eq!(st, StatusCode::OK, "{path}");
    }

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

    check_search_scope(port, state.db.as_ref().expect("fixture db")).await;
    check_transcript_windows(port, state.db.as_ref().expect("fixture db")).await;

    let commands = proj_dir.join(".claude/commands");
    fs::create_dir_all(&commands).expect("project commands");
    fs::write(commands.join("repo-check.md"), "Check this project").expect("project command");
    af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&serde_json::json!({
            "schema": "af-board/1",
            "projects": [{
                "id": "registered",
                "path": proj_dir,
                "board": {"runs": [], "cards": []}
            }]
        }))
        .expect("register existing project");
    check_project_review_outcomes(port, &data_dir, &proj_dir).await;
    let (status, _, body) = send_get(port, "/api/commands?projectId=registered", true).await;
    assert_eq!(status, StatusCode::OK);
    let commands: Vec<Value> = serde_json::from_slice(&body).unwrap();
    assert!(
        commands
            .iter()
            .any(|command| command["name"] == "repo-check")
    );
    let (status, _, body) = send_get(
        port,
        "/api/files?root=project&projectId=registered&path=src/main.rs",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["content"],
        "fn main() {}\n"
    );
    let (status, _, _) = send_get(
        port,
        "/api/files?root=project&projectId=registered&path=.git/config",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    fs::write(data_dir.join("projection.db"), b"broken projection").unwrap();
    for path in ["/api/projects", "/api/snapshot"] {
        let (status, _, body) = send_get(port, path, true).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!String::from_utf8_lossy(&body).contains(&proj_dir.display().to_string()));
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

async fn check_transcript_windows(port: u16, db: &af_desk_db::DeskDb) {
    db.with_conn(|conn| {
        conn.execute_batch(r#"
            INSERT INTO threads (session_id,id,parent_thread_id,parent_item_id,created_at)
            VALUES ('s1','child','th1','it1','now'),
                   ('s1','nested','child','stale-parent','now'),
                   ('s1','orphan','missing-root',NULL,'now'),
                   ('s1','fallback-child',NULL,NULL,'now'),
                   ('s1','cyc-a','cyc-b','cyc-b-it','now'),
                   ('s1','cyc-b','cyc-a','cyc-a-it','now'),
                   ('s1','cyc-self',NULL,'cyc-self-it','now');
            INSERT INTO turns (session_id,id,thread_id,status,started_at)
            SELECT 's1','tu2','th1',status,started_at FROM turns WHERE session_id='s1' AND id='tu1';
            INSERT INTO turns (session_id,id,thread_id,status,started_at)
            VALUES ('s1','tu3','th1','completed','2026-11-28T00:01:03Z'),
                   ('s1','child-turn','child','completed','now'),
                   ('s1','nested-turn','nested','completed','now'),
                   ('s1','orphan-turn','orphan','completed','now'),
                   ('s1','fallback-turn','fallback-child','completed','now'),
                   ('s1','cyc-a-turn','cyc-a','completed','now'),
                   ('s1','cyc-b-turn','cyc-b','completed','now'),
                   ('s1','cyc-self-turn','cyc-self','completed','now');
            INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at)
            VALUES ('s1','bridge','child','child-turn',0,'subagent','completed','{"id":"bridge","kind":"subagent","childThreadId":"nested"}','now','now'),
                   ('s1','deep','nested','nested-turn',0,'assistant_message','completed','{"id":"deep","kind":"assistant_message","text":"deep-match-988"}','now','now'),
                   ('s1','orphan-sub','orphan','orphan-turn',0,'subagent','completed','{"id":"orphan-sub","kind":"subagent","childThreadId":"fallback-child"}','now','now'),
                   ('s1','cyc-sub','cyc-a','cyc-a-turn',1,'subagent','completed','{"id":"cyc-sub","kind":"subagent","childThreadId":"fallback-child"}','now','now'),
                   ('s1','fallback-root-early','th1','tu1',1,'subagent','completed','{"id":"fallback-root-early","kind":"subagent","childThreadId":"fallback-child"}','now','now'),
                   ('s1','fallback-root-late','th1','tu3',52,'subagent','completed','{"id":"fallback-root-late","kind":"subagent","childThreadId":"fallback-child"}','now','now'),
                   ('s1','fallback-deep','fallback-child','fallback-turn',0,'assistant_message','completed','{"id":"fallback-deep","kind":"assistant_message","text":"fallback-match-988"}','now','now'),
                   ('s1','repeat','th1','tu3',51,'subagent','completed','{"id":"repeat","kind":"subagent","childThreadId":"child"}','now','now'),
                   ('s1','latest','th1','tu3',50,'agent_message','completed','{"id":"latest","kind":"agent_message"}','now','now'),
                   ('s1','cyc-a-it','cyc-a','cyc-a-turn',0,'assistant_message','completed','{"id":"cyc-a-it","kind":"assistant_message","text":"cyc-match-988"}','now','now'),
                   ('s1','cyc-b-it','cyc-b','cyc-b-turn',0,'assistant_message','completed','{"id":"cyc-b-it","kind":"assistant_message"}','now','now'),
                   ('s1','cyc-self-it','cyc-self','cyc-self-turn',0,'assistant_message','completed','{"id":"cyc-self-it","kind":"assistant_message"}','now','now');
        "#)?;
        Ok(())
    }).expect("seed transcript windows");
    let (status, _, body) = send_get(
        port,
        "/api/search/transcripts?q=deep-match-988&includeArchived=true",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let hits = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(hits["hits"][0]["itemId"], "deep");
    assert_eq!(hits["hits"][0]["anchorItemId"], "it1");
    let (status, _, body) = send_get(
        port,
        "/api/search/transcripts?q=fallback-match-988&includeArchived=true",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let fallback_hits = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(fallback_hits["hits"][0]["itemId"], "fallback-deep");
    assert_eq!(
        fallback_hits["hits"][0]["anchorItemId"],
        "fallback-root-early"
    );
    let (status, _, body) = send_get(
        port,
        "/api/search/transcripts?q=cyc-match-988&includeArchived=true",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cyc_hits = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(cyc_hits["hits"][0]["itemId"], "cyc-a-it");
    assert_eq!(cyc_hits["hits"][0]["anchorItemId"], "cyc-a-it");
    let snapshot = |sid: &'static str, query: &'static str| async move {
        let path = format!("/api/sessions/{sid}/snapshot?turns=1{query}");
        let (status, _, body) = send_get(port, &path, true).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()
    };
    for q in [
        "&item=deep&countEarlier=false",
        "&item=it1&countEarlier=false",
        "&item=fallback-deep&countEarlier=false",
    ] {
        let page = snapshot("s1", q).await;
        assert_eq!(page["earlierTurns"], 0);
        assert_eq!(page["hasMoreTurns"], true);
        assert_eq!(page["turns"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["item"]["id"], "latest");
        assert_eq!(page["threads"].as_array().unwrap().len(), 1);
        assert_eq!(page["threads"][0]["id"], "th1");
        assert_eq!(page["items"].as_array().unwrap().len(), 3);
        let focus = &page["focused"];
        let mut focus_threads: Vec<&str> = focus["threads"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["id"].as_str())
            .collect();
        focus_threads.sort_unstable();
        assert_eq!(
            focus_threads,
            vec!["child", "fallback-child", "nested", "th1"]
        );
        assert_eq!(focus["turns"].as_array().unwrap().len(), 4);
        assert_eq!(focus["turns"][0]["id"], "tu1");
        assert!(
            focus["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["item"]["id"] == "deep")
        );
        assert!(
            focus["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["item"]["id"] == "fallback-deep")
        );
    }
    for (session, q) in [
        ("s1", "&item=latest"),
        ("s2", "&item=deep"),
        ("s1", "&item=missing"),
        ("s1", "&item=cyc-a-it"),
        ("s1", "&item=cyc-self-it"),
    ] {
        let snap = snapshot(session, q).await;
        assert!(snap.get("focused").is_none());
        assert!(
            !snap["threads"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["id"].as_str().is_some_and(|id| id.starts_with("cyc-")))
        );
    }
    let (status, _, body) =
        send_get(port, "/api/sessions/s1/snapshot?turns=3&item=deep", true).await;
    assert_eq!(status, StatusCode::OK);
    let full_window = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(full_window["hasMoreTurns"], false);
    assert_eq!(full_window["earlierTurns"], 0);
    assert!(full_window.get("focused").is_none());
    let (status, _, body) =
        send_get(port, "/api/sessions/s1/snapshot?turns=2&before=tu3", true).await;
    assert_eq!(status, StatusCode::OK);
    let exact_prev = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(exact_prev["hasMoreTurns"], false);
    assert_eq!(exact_prev["earlierTurns"], 0);
    assert_eq!(exact_prev["turns"][0]["id"], "tu1");
    assert_eq!(exact_prev["turns"][1]["id"], "tu2");
    let second = snapshot("s1", "&before=tu3").await;
    assert_eq!(second["turns"][0]["id"], "tu2");
    assert_eq!(second["earlierTurns"], 1);
    let first = snapshot("s1", "&before=tu2").await;
    assert_eq!(first["turns"][0]["id"], "tu1");
    assert_eq!(first["hasMoreTurns"], false);
    assert!(
        first["threads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "fallback-child")
    );
    assert!(
        first["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["item"]["id"] == "fallback-deep")
    );
    assert_eq!(
        snapshot("s1", "&before=tu1").await["turns"],
        serde_json::json!([])
    );
    assert_eq!(
        send_get(port, "/api/sessions/s2/snapshot?turns=1&before=tu2", true)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    for q in [
        "turns=-1",
        "turns=0",
        "turns=501",
        "turns=x",
        "before=tu2",
        "item=deep",
        "turns=1&before=",
        "turns=1&item=",
        "turns=1&before=%20",
        "turns=1&item=%20",
        "turns=1&item=deep&before=tu2",
        "turns=1&before=child-turn",
        "turns=1&before=missing",
        "countEarlier=null",
    ] {
        let path = format!("/api/sessions/s1/snapshot?{q}");
        assert_eq!(
            send_get(port, &path, true).await.0,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }

    db.with_conn(|conn| {
        let mut sql = String::from(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
             SELECT 's51', project_id, role, started_by, 'Turns51', 'wk51', scope, provider, autonomy, status, cwd, 'th51', created_at, updated_at
             FROM sessions WHERE id = 's1';
             INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
             VALUES ('s51', 'th51', NULL, NULL, '2026-11-28T00:00:00Z');",
        );
        for i in 1..=51usize {
            let turn_id = format!("s51-t{i:02}");
            let item_id = format!("s51-it{i:02}");
            let ts = format!("2026-11-28T01:{:02}:{:02}Z", i / 60, i % 60);
            let text = if i == 1 {
                "needle-51-turn-oldest"
            } else {
                "turn-body"
            };
            sql.push_str(&format!(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s51', '{turn_id}', 'th51', 'completed', '{ts}');
                 INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('s51', '{item_id}', 'th51', '{turn_id}', 0, 'assistant_message', 'completed', '{{\"id\":\"{item_id}\",\"kind\":\"assistant_message\",\"text\":\"{text}\"}}', '{ts}', '{ts}');"
            ));
        }
        conn.execute_batch(&sql)?;
        Ok(())
    })
    .expect("seed 51-turn http session");

    let (status, _, body) = send_get(
        port,
        "/api/search/transcripts?q=needle-51-turn-oldest&includeArchived=true",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let hits51 = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(hits51["hits"][0]["itemId"], "s51-it01");
    assert_eq!(hits51["hits"][0]["anchorItemId"], "s51-it01");

    let (status, _, body) = send_get(
        port,
        "/api/sessions/s51/snapshot?turns=20&item=s51-it01&countEarlier=false",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snap51 = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(snap51["earlierTurns"], 0);
    assert_eq!(snap51["hasMoreTurns"], true);
    let turns51 = snap51["turns"].as_array().unwrap();
    assert_eq!(turns51.len(), 20);
    assert_eq!(turns51[0]["id"], "s51-t32");
    assert_eq!(turns51[19]["id"], "s51-t51");
    let focused51 = &snap51["focused"];
    assert_eq!(focused51["turns"].as_array().unwrap().len(), 1);
    assert_eq!(focused51["turns"][0]["id"], "s51-t01");
    assert_eq!(focused51["items"][0]["item"]["id"], "s51-it01");

    let (status, _, body) = send_get(
        port,
        "/api/sessions/s51/snapshot?turns=20&before=s51-t32",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page2 = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(page2["turns"].as_array().unwrap().len(), 20);
    assert_eq!(page2["turns"][0]["id"], "s51-t12");
    assert_eq!(page2["turns"][19]["id"], "s51-t31");
    assert_eq!(page2["hasMoreTurns"], true);
    assert_eq!(page2["earlierTurns"], 11);

    let (status, _, body) = send_get(
        port,
        "/api/sessions/s51/snapshot?turns=20&before=s51-t12",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page3 = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(page3["turns"].as_array().unwrap().len(), 11);
    assert_eq!(page3["turns"][0]["id"], "s51-t01");
    assert_eq!(page3["turns"][10]["id"], "s51-t11");
    assert_eq!(page3["hasMoreTurns"], false);
    assert_eq!(page3["earlierTurns"], 0);
}

async fn check_search_scope(port: u16, db: &af_desk_db::DeskDb) {
    db.with_conn(|conn| {
        conn.execute_batch(
            r#"INSERT INTO threads (session_id, id, created_at) SELECT 's2',id,created_at FROM threads WHERE session_id='s1';
               INSERT INTO turns (session_id,id,thread_id,status,started_at) SELECT 's2',id,thread_id,status,started_at FROM turns WHERE session_id='s1';"#,
        )?;
        for n in 1..=22 {
            conn.execute(
                "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at)
                 SELECT ?1,?2,thread_id,turn_id,?3,kind,status,data,created_at,updated_at FROM items WHERE session_id='s1' AND id='it1'",
                (if n % 2 == 0 { "s2" } else { "s1" }, format!("hit{n}"), n),
            )?;
        }
        Ok(())
    }).expect("seed equal times");
    let search = |suffix: String| async move {
        let path = format!("/api/search/transcripts?q=unique-b1-match&projectId=p1{suffix}");
        let (status, _, body) = send_get(port, &path, true).await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<Value>(&body).expect("search response")
    };
    db.update_session("s1", &serde_json::json!({"title":"renamed"}))
        .expect("rename");
    db.with_conn(|conn| {
        conn.execute("UPDATE projects SET pinned=1 WHERE id='p1'", [])?;
        Ok(())
    })
    .expect("pin");
    let (status, _, body) = send_get(port, "/api/snapshot", true).await;
    assert_eq!(status, StatusCode::OK);
    let snapshot: Value = serde_json::from_slice(&body).unwrap();
    assert!(
        snapshot["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "p1" && p["pinned"] == true)
    );
    assert!(
        snapshot["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "s1" && s["title"] == "renamed")
    );
    let all = search(String::new()).await;
    assert_eq!(all["hits"].as_array().unwrap().len(), 20);
    assert_eq!(all["hits"][0]["sessionId"], "s2");
    let filter = "&role=agent&includeArchived=false&limit=2";
    let first = search(filter.to_string()).await;
    assert_eq!(first["hits"][0]["itemId"], "hit21");
    assert_eq!(first["hits"][1]["itemId"], "hit19");
    let cursor = first["nextCursor"].as_str().expect("more active rows");
    let next = format!("{filter}&cursor={cursor}");
    assert_eq!(search(next.clone()).await["hits"][0]["itemId"], "hit17");
    assert_eq!(
        search("&role=pm".into()).await["hits"],
        serde_json::json!([])
    );
    assert_eq!(
        search("&sessionId=s2&includeArchived=false".into()).await["hits"],
        serde_json::json!([])
    );
    db.set_session_archived("s1", true).expect("archive");
    db.set_session_archived("s2", false).expect("restore");
    let mut page = search(next).await;
    let mut seen = Vec::new();
    for expected in [2, 2, 2, 2, 1] {
        let hits = page["hits"].as_array().unwrap();
        assert_eq!(hits.len(), expected);
        for hit in hits {
            assert_eq!(hit["sessionId"], "s2");
            seen.push(hit["itemId"].as_str().unwrap().to_owned());
        }
        if expected == 1 {
            assert_eq!(page.get("nextCursor"), Some(&Value::Null));
            break;
        }
        let cursor = page["nextCursor"].as_str().expect("next page required");
        page = search(format!("{filter}&cursor={cursor}")).await;
    }
    assert_eq!(
        seen,
        (1..=9)
            .rev()
            .map(|n| format!("hit{}", 2 * n))
            .collect::<Vec<_>>()
    );
    let restored = search("&includeArchived=false".into()).await;
    assert_eq!(
        restored["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["itemId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        (1..=11)
            .rev()
            .map(|n| format!("hit{}", 2 * n))
            .collect::<Vec<_>>()
    );
    db.with_conn(|conn| {
        conn.execute("DELETE FROM items WHERE session_id='s2' AND id='hit22'", [])?;
        Ok(())
    })
    .expect("remove latest hit");
    assert_eq!(search(filter.into()).await["hits"][0]["itemId"], "hit20");
    let (status, _, _) = send_get(
        port,
        &format!("/api/search/transcripts?q={}a", "+".repeat(10_000)),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for invalid in [
        "cursor=",
        "cursor=-1",
        "cursor=1x",
        "cursor=11111111111111111",
        "role=unknown",
        "includeArchived=0",
        "limit=0",
        "limit=101",
        "projectId=",
        "role=pm&role=agent",
    ] {
        let (status, _, _) = send_get(
            port,
            &format!("/api/search/transcripts?q=unique-b1-match&{invalid}"),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    }
}

#[tokio::test]
async fn usage_limits_and_report_satisfy_web_ios_android_and_gpui_contracts() {
    let root = temp_dir("usage-contracts");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    fs::write(
        data_dir.join("usage-settings.json"),
        r#"{"prices":[],"budgets":[],"rateLimitWarnPercent":82,"timezone":"Asia/Seoul"}"#,
    )
    .expect("write usage settings");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-usage".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-usage".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };

    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );

    let future_reset = (chrono::Utc::now() + chrono::Duration::hours(3))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let past_reset = (chrono::Utc::now() - chrono::Duration::minutes(20))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let obs_ts = (chrono::Utc::now() - chrono::Duration::minutes(5))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    if let Some(db) = state.db.as_ref() {
        let proj_str = proj_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-usage', 'local', 'Usage Demo', 'usage-demo', ?1, '2026-11-20T00:00:00Z', '2026-11-20T00:00:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, created_at, updated_at)
                 VALUES ('acc-work', 'claude', 'work@corp.example', 'subscription_cli', 'isolated_dir', 'profiles/work', 1, 0, '2026-11-20T00:00:00Z', '2026-11-20T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, vault_secret_ref, enabled, priority, created_at, updated_at)
                 VALUES ('acc-api', 'codex', 'codex-api-key', 'api_key', 'host_default', NULL, 'vault:codex-api', 1, 0, '2026-11-20T00:00:00Z', '2026-11-20T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, created_at, updated_at)
                 VALUES ('acc-agy', 'agy', 'agy-disabled', 'subscription_cli', 'host_default', NULL, 0, 0, '2026-11-20T00:00:00Z', '2026-11-20T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-u1', 'p-usage', 'agent', '{\"kind\":\"user\"}', 'Fix usage', 'Fix usage report', 'wk-u1', '{\"kind\":\"repo\"}', 'claude', 'auto', 'idle', ?1, '2026-11-28T01:00:00Z', '2026-11-28T01:05:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
                 VALUES ('s-u1', 't-cur-1', 'th1', 'p-usage', 'claude', 'acc-work', 'claude-sonnet-5-5', 'agent', 'user', 1000, 200, 500, 100, 0, 0.25, '2026-11-28T01:00:00Z', '2026-11-28T01:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
                 VALUES ('bot:helper', 't-cur-2', 'th2', NULL, 'codex', 'acc-api', 'gpt-5.4', 'bot', 'bot', 1000, 500, 0, 0, 0, NULL, '2026-11-29T02:00:00Z', '2026-11-29T02:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
                 VALUES ('s-u1', 't-cur-3', 'th1', 'p-usage', 'claude', 'acc-work', 'unlisted-custom-model', 'agent', 'automation', 500, 100, 0, 0, 0, NULL, '2026-11-29T03:00:00Z', '2026-11-29T03:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
                 VALUES ('s-prev', 't-prev-1', 'th0', 'p-usage', 'claude', 'acc-work', 'claude-sonnet-5-5', 'agent', 'user', 400, 100, 0, 0, 0, 0.10, '2026-11-26T01:00:00Z', '2026-11-26T01:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed usage db");
        for (account, provider, auth_gen, window, status, used_percent, resets_at, session_id) in [
            (
                "acc-work",
                "claude",
                1,
                "5h",
                "ok",
                Some(42.0),
                Some(future_reset.clone()),
                Some("s-u1".to_string()),
            ),
            (
                "acc-work",
                "claude",
                1,
                "weekly",
                "limited",
                None,
                Some(future_reset.clone()),
                Some("s-u1".to_string()),
            ),
            (
                "default:codex",
                "codex",
                0,
                "5h",
                "warning",
                Some(88.0),
                Some(past_reset.clone()),
                None,
            ),
            (
                "acc-agy",
                "Antigravity",
                1,
                "5h",
                "limited",
                Some(142.5),
                Some(future_reset.clone()),
                None,
            ),
        ] {
            let applied = db
                .upsert_rate_limit_window_scoped(
                    &af_desk_db::RateLimitWriteScope {
                        provider: provider.to_string(),
                        account_id: account.to_string(),
                        auth_generation: auth_gen,
                    },
                    af_desk_db::RecordRateLimitWindowInput {
                        account_id: account.to_string(),
                        provider: provider.to_string(),
                        window_id: window.to_string(),
                        status: status.to_string(),
                        used_percent,
                        resets_at,
                        observed_at: Some(obs_ts.clone()),
                        session_id,
                    },
                )
                .expect("scoped seed window");
            assert!(
                applied,
                "expected scoped seed window applied for {account}:{window}"
            );
        }
    }

    let signals = af_desk_server::server::ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = af_desk_server::server::serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, _, raw_limits) = send_get(port, "/api/usage/limits", true).await;
    assert_eq!(st, StatusCode::OK);
    let limits: Value = serde_json::from_slice(&raw_limits).expect("limits json");
    assert_eq!(limits["warnPercent"], 82, "limits={limits}");
    assert_eq!(
        limits["billing"]["claude"], "subscription",
        "limits={limits}"
    );
    assert_eq!(limits["billing"]["codex"], "api", "limits={limits}");
    let summary = &limits["summary"];
    assert_eq!(summary["refreshAfterSeconds"], 60);
    let entries = summary["entries"].as_array().expect("summary entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["accountId"], "acc-work");
    assert_eq!(entries[0]["state"], "limited");
    assert!(entries[0]["windowId"].is_null());
    assert!(entries[0]["remainingPercent"].is_null());
    assert!(entries[0]["limitingWindowId"].is_null());
    assert!(entries[0]["limitingRemainingPercent"].is_null());
    assert!(entries[0]["limitingResetsAt"].is_null());
    assert!(entries[0]["limitingUsedPercentAt"].is_null());
    assert_eq!(entries[0]["earliestResetsAt"], future_reset);
    assert_eq!(entries[0]["authGeneration"], 1);
    assert!(entries[0]["fetchedAt"].is_null());
    assert!(entries[0]["nextFetchAllowedAt"].is_null());
    assert_eq!(entries[1]["source"], "host");
    assert_eq!(entries[1]["accountId"], "default:codex");
    assert_eq!(entries[1]["state"], "expired");
    assert!(entries[1]["remainingPercent"].is_null());
    assert!(entries[1]["limitingWindowId"].is_null());
    assert!(entries[1]["limitingRemainingPercent"].is_null());
    assert!(entries[1]["earliestResetsAt"].is_null());
    assert_eq!(entries[1]["authGeneration"], 0);
    assert!(entries[1]["fetchedAt"].is_null());
    assert!(!summary.to_string().contains("profiles/work"));
    assert!(!summary.to_string().contains("vault:"));
    let windows = limits["windows"].as_array().expect("windows array");
    assert_eq!(windows.len(), 4);

    let claude_5h = windows
        .iter()
        .find(|w| w["accountId"] == "acc-work" && w["windowId"] == "5h")
        .expect("claude 5h");
    assert_eq!(claude_5h["label"], "5-hour window");
    assert_eq!(claude_5h["stale"], false);
    assert_eq!(claude_5h["accountLabel"], "work@corp.example");
    assert_eq!(claude_5h["usedPercent"], 42.0);
    assert_eq!(claude_5h["status"], "ok");

    let claude_weekly = windows
        .iter()
        .find(|w| w["accountId"] == "acc-work" && w["windowId"] == "weekly")
        .expect("claude weekly");
    assert_eq!(claude_weekly["label"], "Weekly");
    assert_eq!(claude_weekly["stale"], false);
    assert_eq!(claude_weekly["accountLabel"], "work@corp.example");
    assert!(claude_weekly["usedPercent"].is_null());

    let codex_5h = windows
        .iter()
        .find(|w| w["accountId"] == "default:codex" && w["windowId"] == "5h")
        .expect("codex 5h");
    assert_eq!(codex_5h["label"], "5-hour window");
    assert_eq!(codex_5h["stale"], true);
    assert!(codex_5h.get("accountLabel").is_none());

    let agy_5h = windows
        .iter()
        .find(|w| w["accountId"] == "acc-agy" && w["windowId"] == "5h")
        .expect("agy 5h");
    assert_eq!(agy_5h["provider"], "agy");
    assert_eq!(agy_5h["usedPercent"], 100.0);
    assert_eq!(limits["billing"]["agy"], "unknown");

    let (st, _, raw_report) = send_get(
        port,
        "/api/usage/report?from=2026-11-28&to=2026-11-29",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let report: Value = serde_json::from_slice(&raw_report).expect("report json");

    assert_eq!(report["from"], "2026-11-28");
    assert_eq!(report["to"], "2026-11-29");
    assert_eq!(report["query"]["from"], "2026-11-28");
    assert_eq!(report["query"]["to"], "2026-11-29");
    assert_eq!(report["timezone"], "Asia/Seoul");
    assert_eq!(
        report["days"],
        serde_json::json!(["2026-11-28", "2026-11-29"])
    );

    assert_eq!(report["totals"]["turns"], 3);
    assert_eq!(report["totals"]["sessions"], 2);
    assert_eq!(report["totals"]["unpricedTurns"], 1);
    assert!(report["totals"]["estimatedCostUsd"].as_f64().unwrap_or(0.0) > 0.0);
    assert!(report["totals"]["costUsd"].as_f64().unwrap_or(0.0) > 0.25);
    assert!(report["totals"]["cacheHitRate"].as_f64().is_some());

    assert_eq!(report["previousTotals"]["turns"], 1);
    assert_eq!(report["previousTotals"]["sessions"], 1);
    assert_eq!(report["previousTotals"]["costUsd"], 0.1);

    for dim in ["provider", "model", "project", "role", "source"] {
        let arr = report["series"][dim]
            .as_array()
            .unwrap_or_else(|| panic!("missing series.{dim} in {report}"));
        assert!(!arr.is_empty(), "expected non-empty series.{dim}");
        for entry in arr {
            assert_eq!(
                entry["dailyCostUsd"]
                    .as_array()
                    .expect("dailyCostUsd")
                    .len(),
                2
            );
            assert_eq!(
                entry["dailyTokens"].as_array().expect("dailyTokens").len(),
                2
            );
            assert!(entry["key"].is_string());
            assert!(entry["label"].is_string());
            assert!(entry["estimatedCostUsd"].is_number());
            assert!(entry["sessions"].is_i64());
        }
    }

    assert!(report["byDay"].as_array().is_some_and(|a| a.len() == 2));
    assert!(
        report["byProvider"]
            .as_array()
            .is_some_and(|a| a.len() == 2)
    );
    assert!(report["byModel"].as_array().is_some_and(|a| a.len() == 3));
    assert!(report["byProject"].as_array().is_some_and(|a| a.len() == 2));

    let top_sessions = report["topSessions"].as_array().expect("topSessions");
    assert_eq!(top_sessions.len(), 2);
    for row in top_sessions {
        let role = row["role"].as_str().expect("role");
        assert!(
            matches!(role, "agent" | "pm" | "orchestrator"),
            "bad role={role}"
        );
        let source = row["source"].as_str().expect("source");
        assert!(
            matches!(
                source,
                "user" | "orchestrator" | "pm" | "automation" | "factory"
            ),
            "bad source={source}"
        );
        assert!(row["lastAt"].as_str().is_some());
        assert!(row.get("pr").is_some());
    }

    assert!(report["automations"]["manualCostUsd"].is_number());
    assert!(report["automations"]["automationCostUsd"].is_number());
    assert!(report["automations"]["factoryCostUsd"].is_number());
    assert!(report["automations"]["byAutomation"].is_array());
    assert_eq!(
        report["averages"].get("perSessionUsd"),
        Some(&serde_json::Value::Null)
    );
    assert!(report["averages"]["mergedPrs"].is_i64());
    assert_eq!(report["billing"]["claude"], "subscription");
    assert_eq!(report["billing"]["codex"], "api");

    let (st_invalid_filter, _, raw_invalid_filter) = send_get(
        port,
        "/api/usage/report?from=2026-11-28&to=2026-11-29&role=invalid_role&source=invalid_source",
        true,
    )
    .await;
    assert_eq!(st_invalid_filter, StatusCode::OK);
    let invalid_filter_report: Value =
        serde_json::from_slice(&raw_invalid_filter).expect("invalid filter report json");
    assert!(invalid_filter_report["query"].get("role").is_none());
    assert!(invalid_filter_report["query"].get("source").is_none());
    assert_eq!(invalid_filter_report["totals"]["turns"], 3);

    let db = state.db.as_ref().expect("usage db");
    db.create_provider_account(&serde_json::json!({
        "id": "local-demo", "providerKind": "local-demo", "authMode": "local_none"
    }))
    .expect("local account");
    for (account, provider, auth_gen, window, percent) in [
        ("default:future", "future", 0, "weekly", 63.0),
        ("default:future", "future", 0, "5h", 25.0),
    ] {
        let applied = db
            .upsert_rate_limit_window_scoped(
                &af_desk_db::RateLimitWriteScope {
                    provider: provider.into(),
                    account_id: account.into(),
                    auth_generation: auth_gen,
                },
                af_desk_db::RecordRateLimitWindowInput {
                    account_id: account.into(),
                    provider: provider.into(),
                    window_id: window.into(),
                    status: "ok".into(),
                    used_percent: Some(percent),
                    resets_at: Some(future_reset.clone()),
                    observed_at: Some(obs_ts.clone()),
                    session_id: None,
                },
            )
            .expect("observation");
        assert!(
            applied,
            "expected observation applied for {account}:{window}"
        );
    }
    for (account, provider, auth_gen, window, percent) in [
        ("default:unknown", "other", 0, "daily", 30.0),
        ("acc-work", "other", 1, "foreign", 85.0),
    ] {
        let mismatch = db.upsert_rate_limit_window_scoped(
            &af_desk_db::RateLimitWriteScope {
                provider: provider.into(),
                account_id: account.into(),
                auth_generation: auth_gen,
            },
            af_desk_db::RecordRateLimitWindowInput {
                account_id: account.into(),
                provider: provider.into(),
                window_id: window.into(),
                status: "ok".into(),
                used_percent: Some(percent),
                resets_at: Some(future_reset.clone()),
                observed_at: Some(obs_ts.clone()),
                session_id: None,
            },
        );
        assert!(matches!(
            mismatch,
            Err(af_desk_db::DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            })
        ));
    }
    db.update_provider_account("acc-work", &serde_json::json!({"enabled": false}))
        .expect("disable");
    let (status, _, refreshed) = send_get(port, "/api/usage/limits", true).await;
    assert_eq!(status, StatusCode::OK);
    let refreshed: Value = serde_json::from_slice(&refreshed).expect("updated summary");
    let rows = refreshed["summary"]["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows.iter().all(|e| e["accountId"] != "acc-work"));
    let future = rows
        .iter()
        .find(|e| e["provider"] == "future")
        .expect("new provider");
    assert_eq!(future["remainingPercent"], 37);
    assert_eq!(future["windowId"], "weekly");
    let local = rows
        .iter()
        .find(|e| e["provider"] == "local-demo")
        .expect("local");
    assert_eq!(local["state"], "unmetered");
    assert!(local["remainingPercent"].is_null());

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn session_commands_reads_session_working_directory_and_worktree() {
    let root = temp_dir("session-commands");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    let sub_cwd = proj_dir.join("packages").join("app");
    let wt_dir = root.join("worktree-s-wt");
    let empty_cwd = root.join("empty-cwd");
    let missing_wt_dir = root.join("missing-worktree");
    let outside_secret = root.join("outside-command.md");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(proj_dir.join(".claude/commands")).expect("mkdir proj commands");
    fs::create_dir_all(sub_cwd.join(".claude/commands/frontend")).expect("mkdir sub commands");
    fs::create_dir_all(wt_dir.join(".claude/commands")).expect("mkdir wt commands");
    fs::create_dir_all(&empty_cwd).expect("mkdir empty cwd");

    fs::write(
        proj_dir.join(".claude/commands/proj-only.md"),
        "---\ndescription: \"Project root command\"\n---\nBody line\n",
    )
    .expect("write proj cmd");
    fs::write(
        sub_cwd.join(".claude/commands/sub-only.md"),
        "# Subdir heading description\nDetails here\n",
    )
    .expect("write sub cmd");
    fs::write(
        sub_cwd.join(".claude/commands/frontend/fix-issue.md"),
        "---\ndescription: Fix UI issue\nargument-hint: \"[issue-number]\"\n---\nPrompt body\n",
    )
    .expect("write nested sub cmd");
    fs::write(
        sub_cwd.join(".claude/commands/bad name.md"),
        "Should be skipped because name contains whitespace\n",
    )
    .expect("write bad name cmd");
    fs::write(
        wt_dir.join(".claude/commands/wt-only.md"),
        "Worktree command description\n",
    )
    .expect("write wt cmd");
    fs::write(&outside_secret, "Leaked outside command\n").expect("write outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        &outside_secret,
        wt_dir.join(".claude/commands/escaped-link.md"),
    )
    .expect("symlink outside");

    let home_dir = root.join("home");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-sc".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-sc".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };

    let server =
        af_desk_server::server::spawn_server_with_isolated_discovery(cfg, home_dir, bin_dir, true)
            .await
            .expect("spawn isolated sc server");
    let port = server.port();
    let state = server.state();

    if let Some(db) = state.db.as_ref() {
        let proj_str = proj_dir.display().to_string();
        let sub_str = sub_cwd.display().to_string();
        let wt_str = wt_dir.display().to_string();
        let empty_str = empty_cwd.display().to_string();
        let missing_wt_str = missing_wt_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-sc', 'local', 'Cmd Demo', 'cmd-demo', ?1, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-sub', 'p-sc', 'agent', '{\"kind\":\"human\"}', 'Subdir', 'wk-sub', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'idle', ?1, '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
                [&sub_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, created_at, updated_at)
                 VALUES ('s-wt', 'p-sc', 'agent', '{\"kind\":\"human\"}', 'Worktree', 'wk-wt', '{\"kind\":\"worktree\"}', 'claude', 'assisted', 'idle', ?1, ?2, '2026-11-28T00:02:00Z', '2026-11-28T00:02:00Z')",
                [&proj_str, &wt_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-empty', 'p-sc', 'agent', '{\"kind\":\"human\"}', 'Empty', 'wk-empty', '{\"kind\":\"repo\"}', 'codex', 'assisted', 'idle', ?1, '2026-11-28T00:03:00Z', '2026-11-28T00:03:00Z')",
                [&empty_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, created_at, updated_at)
                 VALUES ('s-missing-wt', 'p-sc', 'agent', '{\"kind\":\"human\"}', 'MissingWt', 'wk-miss', '{\"kind\":\"worktree\"}', 'claude', 'assisted', 'idle', ?1, ?2, '2026-11-28T00:04:00Z', '2026-11-28T00:04:00Z')",
                [&proj_str, &missing_wt_str],
            )?;
            Ok(())
        })
        .expect("seed session commands db");
    }

    let (st, _, raw_sub) = send_get(port, "/api/sessions/s-sub/commands", true).await;
    assert_eq!(st, StatusCode::OK);
    let sub_cmds: Value = serde_json::from_slice(&raw_sub).expect("sub commands json");
    let sub_arr = sub_cmds.as_array().expect("SlashCommandList array");
    let sub_names: Vec<&str> = sub_arr
        .iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(sub_names, vec!["frontend:fix-issue", "sub-only"]);
    assert_eq!(sub_arr[0]["description"], "Fix UI issue");
    assert_eq!(sub_arr[0]["kind"], "command");
    assert_eq!(sub_arr[0]["provider"], "claude");
    assert_eq!(sub_arr[0]["argumentHint"], "[issue-number]");
    assert_eq!(sub_arr[1]["description"], "Subdir heading description");
    assert_eq!(sub_arr[1]["kind"], "command");
    assert_eq!(sub_arr[1]["provider"], "claude");
    assert!(sub_arr[1].get("argumentHint").is_none());

    let (st, _, raw_wt) = send_get(port, "/api/sessions/s-wt/commands", true).await;
    assert_eq!(st, StatusCode::OK);
    let wt_cmds: Value = serde_json::from_slice(&raw_wt).expect("wt commands json");
    let wt_arr = wt_cmds.as_array().expect("SlashCommandList array");
    let wt_names: Vec<&str> = wt_arr
        .iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(wt_names, vec!["wt-only"]);
    assert_eq!(wt_arr[0]["description"], "Worktree command description");
    assert_eq!(wt_arr[0]["kind"], "command");
    assert_eq!(wt_arr[0]["provider"], "claude");

    let (st, _, raw_empty) = send_get(port, "/api/sessions/s-empty/commands", true).await;
    assert_eq!(st, StatusCode::OK);
    let empty_cmds: Value = serde_json::from_slice(&raw_empty).expect("empty commands json");
    assert_eq!(empty_cmds, serde_json::json!([]));

    let (st, _, raw_proj) =
        send_get(port, "/api/projects/p-sc/commands?provider=claude", true).await;
    assert_eq!(st, StatusCode::OK);
    let proj_cmds: Value = serde_json::from_slice(&raw_proj).expect("proj commands json");
    let proj_arr = proj_cmds.as_array().expect("SlashCommandList array");
    let proj_names: Vec<&str> = proj_arr
        .iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(proj_names, vec!["proj-only"]);
    assert_eq!(proj_arr[0]["description"], "Project root command");
    assert_eq!(proj_arr[0]["kind"], "command");
    assert_eq!(proj_arr[0]["provider"], "claude");

    let (st, _, raw_missing_wt) = send_get(port, "/api/sessions/s-missing-wt/commands", true).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let missing_wt_err: Value = serde_json::from_slice(&raw_missing_wt).expect("missing wt err");
    assert_eq!(missing_wt_err["error"]["code"], "worktree_missing");

    let (st, _, _) = send_get(port, "/api/sessions/no-such-session/commands", true).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _, _) = send_get(port, "/api/sessions/s-sub/commands", false).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn session_commands_provider_quotes_and_one_line_description() {
    let root = temp_dir("session-commands-r1");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    let cmd_dir = proj_dir.join(".claude/commands");

    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&cmd_dir).expect("mkdir commands");

    let long_x = "x".repeat(250);
    let exact_200 = "y".repeat(200);
    let space_cut_src = format!("{}   tail", "a".repeat(198));
    let long_body_line = "z".repeat(220);

    fs::write(
        cmd_dir.join("inner-quote.md"),
        "---\ndescription: Run \"build\"\n---\nBody\n",
    )
    .expect("write inner-quote");
    fs::write(
        cmd_dir.join("quoted.md"),
        "---\ndescription: \"quoted\"\n---\nBody\n",
    )
    .expect("write quoted");
    fs::write(
        cmd_dir.join("single-quoted.md"),
        "---\ndescription: 'single quoted'\n---\nBody\n",
    )
    .expect("write single-quoted");
    fs::write(
        cmd_dir.join("mismatched-quote.md"),
        "---\ndescription: \"mismatched'\n---\nBody\n",
    )
    .expect("write mismatched-quote");
    fs::write(
        cmd_dir.join("multiline-fm.md"),
        "---\ndescription: |\n  First multiline line\n  Second multiline line\nargument-hint: \"<target>\"\n---\nBody ignored\n",
    )
    .expect("write multiline-fm");
    fs::write(
        cmd_dir.join("long-desc.md"),
        format!("---\ndescription: {long_x}\n---\nBody\n"),
    )
    .expect("write long-desc");
    fs::write(
        cmd_dir.join("long-space-cut.md"),
        format!("---\ndescription: {space_cut_src}\n---\nBody\n"),
    )
    .expect("write long-space-cut");
    fs::write(
        cmd_dir.join("exact-200.md"),
        format!("---\ndescription: {exact_200}\n---\nBody\n"),
    )
    .expect("write exact-200");
    fs::write(
        cmd_dir.join("multiline-body-long.md"),
        format!("# {long_body_line}\nSecond body line\n"),
    )
    .expect("write multiline-body-long");

    let home_dir = root.join("home");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-sc-r1".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-sc-r1".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };

    let server =
        af_desk_server::server::spawn_server_with_isolated_discovery(cfg, home_dir, bin_dir, true)
            .await
            .expect("spawn isolated sc-r1 server");
    let port = server.port();
    let state = server.state();

    if let Some(db) = state.db.as_ref() {
        let proj_str = proj_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-r1', 'local', 'Cmd R1', 'cmd-r1', ?1, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-codex', 'p-r1', 'agent', '{\"kind\":\"human\"}', 'Codex', 'wk-codex', '{\"kind\":\"repo\"}', 'codex', 'assisted', 'idle', ?1, '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
                [&proj_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-agy', 'p-r1', 'agent', '{\"kind\":\"human\"}', 'Agy', 'wk-agy', '{\"kind\":\"repo\"}', 'agy', 'assisted', 'idle', ?1, '2026-11-28T00:02:00Z', '2026-11-28T00:02:00Z')",
                [&proj_str],
            )?;
            Ok(())
        })
        .expect("seed r1 session commands db");
    }

    for path in [
        "/api/sessions/s-codex/commands",
        "/api/sessions/s-agy/commands",
        "/api/projects/p-r1/commands?provider=codex",
    ] {
        let (st, _, raw) = send_get(port, path, true).await;
        assert_eq!(st, StatusCode::OK, "path={path}");
        let parsed: Value = serde_json::from_slice(&raw).expect("commands json");
        let arr = parsed.as_array().expect("SlashCommandList array");
        assert!(
            arr.is_empty(),
            "path={path} must not leak other providers' commands: {parsed}"
        );
    }

    for path in [
        "/api/projects/p-r1/commands?provider=claude",
        "/api/projects/p-r1/commands",
    ] {
        let (st, _, raw) = send_get(port, path, true).await;
        assert_eq!(st, StatusCode::OK, "path={path}");
        let parsed: Value = serde_json::from_slice(&raw).expect("commands json");
        let arr = parsed.as_array().expect("SlashCommandList array");
        assert_eq!(arr.len(), 9, "path={path}");
        for entry in arr {
            assert_eq!(entry["kind"], "command", "path={path}");
            assert_eq!(entry["provider"], "claude", "path={path}");
            let desc = entry["description"].as_str().expect("description string");
            assert!(!desc.contains('\n'), "multiline description for {entry}");
            assert!(!desc.contains('\r'), "cr in description for {entry}");
            assert!(
                desc.chars().count() <= 200,
                "description exceeds 200 chars for {entry}"
            );
        }

        let by_name = |name: &str| -> &Value {
            arr.iter()
                .find(|v| v["name"] == name)
                .unwrap_or_else(|| panic!("missing command {name}"))
        };

        assert_eq!(by_name("inner-quote")["description"], "Run \"build\"");
        assert_eq!(by_name("quoted")["description"], "quoted");
        assert_eq!(by_name("single-quoted")["description"], "single quoted");
        assert_eq!(by_name("mismatched-quote")["description"], "\"mismatched'");
        assert_eq!(
            by_name("multiline-fm")["description"],
            "First multiline line"
        );
        assert_eq!(by_name("multiline-fm")["argumentHint"], "<target>");
        assert_eq!(
            by_name("long-desc")["description"],
            format!("{}…", "x".repeat(199))
        );
        assert_eq!(
            by_name("long-space-cut")["description"],
            format!("{}…", "a".repeat(198))
        );
        assert_eq!(by_name("exact-200")["description"], exact_200);
        assert_eq!(
            by_name("multiline-body-long")["description"],
            format!("{}…", "z".repeat(199))
        );
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn slash_commands_filter_by_provider_scan_user_dirs_and_reject_symlinks() {
    let root = temp_dir("slash-provider-parity");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let bin_dir = root.join("bin");
    let proj_dir = root.join("proj");
    let sub_cwd = proj_dir.join("packages").join("sub");
    let outside_dir = root.join("outside");
    for dir in [
        &data_dir,
        &lock_dir,
        &home_dir,
        &bin_dir,
        &proj_dir,
        &sub_cwd,
        &outside_dir,
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let write_skill = |base: &std::path::Path, rel: &str, name: &str, desc: &str| {
        let dir = base.join(rel).join(name);
        fs::create_dir_all(&dir).expect("mkdir skill");
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {desc}\n---\nBody of {name}\n"),
        )
        .expect("write SKILL.md");
    };
    let write_cmd = |base: &std::path::Path, rel: &str, name: &str, desc: &str| {
        let file = base.join(rel).join(format!("{name}.md"));
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).expect("mkdir cmd");
        }
        fs::write(
            file,
            format!("---\ndescription: {desc}\n---\nBody of {name}\n"),
        )
        .expect("write cmd");
    };

    write_skill(&home_dir, ".claude/skills", "u-claude-skill", "user claude");
    write_cmd(
        &home_dir,
        ".claude/commands",
        "u-claude-cmd",
        "user claude cmd",
    );
    write_skill(&home_dir, ".codex/skills", "u-codex-skill", "user codex");
    write_skill(
        &home_dir,
        ".agents/skills",
        "u-agents-skill",
        "user shared agents",
    );
    write_skill(
        &home_dir,
        ".gemini/antigravity-cli/skills",
        "u-agy-cli-skill",
        "user agy cli",
    );
    write_skill(
        &home_dir,
        ".gemini/config/skills",
        "u-agy-cfg-skill",
        "user agy cfg",
    );
    write_skill(&home_dir, ".claude/skills", "dual-skill", "claude dual");
    write_skill(&home_dir, ".codex/skills", "dual-skill", "codex dual");
    write_skill(
        &proj_dir,
        ".claude/skills",
        "p-claude-skill",
        "project claude",
    );
    write_skill(
        &proj_dir,
        ".agents/skills",
        "p-agents-skill",
        "project shared agents",
    );
    write_skill(
        &proj_dir,
        ".agent-flow/skills",
        "p-af-skill",
        "project af shared",
    );
    write_skill(
        &proj_dir,
        ".agent-flow/skills",
        "root-shared-skill",
        "project root shared",
    );
    write_cmd(
        &proj_dir,
        ".claude/commands",
        "root-check",
        "project root command",
    );
    write_skill(
        &sub_cwd,
        ".agent-flow/skills",
        "sub-shared-skill",
        "session subdir shared",
    );
    write_cmd(
        &sub_cwd,
        ".claude/commands",
        "sub-check",
        "session subdir command",
    );
    write_skill(&home_dir, ".claude/skills", "override-skill", "user desc");
    write_skill(
        &proj_dir,
        ".claude/skills",
        "override-skill",
        "project desc",
    );
    write_skill(&data_dir, "skills", "data-shared-skill", "data shared");
    write_skill(
        &data_dir,
        "skills-cache/releases/cached-release",
        "9.0.0",
        "unverified cached release",
    );
    write_cmd(&proj_dir, ".claude/commands", "compact", "hijack compact");
    write_cmd(&proj_dir, ".claude/commands", "btw", "hijack btw");
    write_cmd(
        &home_dir,
        ".claude/commands",
        "empty-override",
        "user valid",
    );
    fs::create_dir_all(proj_dir.join(".claude/commands")).expect("mkdir proj commands");
    fs::write(
        proj_dir.join(".claude/commands/empty-override.md"),
        "---\ndescription: empty\n---\n   \n",
    )
    .expect("write empty override cmd");
    fs::write(
        proj_dir.join(".claude/skills/single-file.md"),
        "---\ndescription: single file skill\n---\nbody\n",
    )
    .expect("write single file skill");
    write_skill(&home_dir, ".claude/skills", "prec-user-vs-af", "user desc");
    write_skill(
        &proj_dir,
        ".agent-flow/skills",
        "prec-user-vs-af",
        "af desc",
    );
    write_skill(
        &home_dir,
        ".gemini/antigravity-cli/skills",
        "agy-user-dup",
        "agy primary desc",
    );
    write_skill(
        &home_dir,
        ".agents/skills",
        "agy-user-dup",
        "agents extra desc",
    );
    fs::write(
        proj_dir.join(".claude/commands/bad-utf8-cmd.md"),
        [0xff, 0xfe, 0x61],
    )
    .expect("write bad utf8 cmd");
    let empty_skill_dir = proj_dir.join(".claude/skills/empty-body-skill");
    fs::create_dir_all(&empty_skill_dir).expect("mkdir empty skill");
    fs::write(
        empty_skill_dir.join("SKILL.md"),
        "---\ndescription: empty body\n---\n   \n",
    )
    .expect("write empty skill");
    let bad_utf8_skill_dir = proj_dir.join(".claude/skills/bad-utf8-skill");
    fs::create_dir_all(&bad_utf8_skill_dir).expect("mkdir bad utf8 skill");
    fs::write(bad_utf8_skill_dir.join("SKILL.md"), [0xff, 0xfe, 0x62])
        .expect("write bad utf8 skill");

    write_skill(
        &outside_dir,
        "skills",
        "escaped-user-skill",
        "must not leak",
    );
    write_cmd(
        &outside_dir,
        "commands",
        "escaped-user-cmd",
        "must not leak",
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            outside_dir.join("skills/escaped-user-skill"),
            home_dir.join(".codex/skills/escaped-user-skill"),
        )
        .expect("symlink codex skill");
        std::os::unix::fs::symlink(
            outside_dir.join("commands/escaped-user-cmd.md"),
            home_dir.join(".claude/commands/escaped-user-cmd.md"),
        )
        .expect("symlink claude cmd");
        let link_skill_dir = home_dir.join(".gemini/config/skills/linked-leaf");
        fs::create_dir_all(&link_skill_dir).expect("mkdir linked leaf");
        fs::write(
            outside_dir.join("evil.md"),
            "---\ndescription: leak\n---\nbody\n",
        )
        .expect("write evil");
        std::os::unix::fs::symlink(outside_dir.join("evil.md"), link_skill_dir.join("SKILL.md"))
            .expect("symlink SKILL.md");
    }

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-parity".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-parity".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };

    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        home_dir.clone(),
        bin_dir,
        true,
    )
    .await
    .expect("spawn parity server");
    let port = server.port();
    let state = server.state();
    let proj_str = proj_dir.display().to_string();
    let sub_str = sub_cwd.display().to_string();
    let base_session_provider = af_desk_server::providers::SupportedProvider::ALL[0];
    let other_session_provider = af_desk_server::providers::SupportedProvider::ALL[1];
    state
        .db
        .as_ref()
        .expect("db")
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-par', 'local', 'Parity', 'parity', ?1, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
                [&proj_str],
            )?;
            for provider in af_desk_server::providers::SupportedProvider::ALL {
                let id = provider.id();
                conn.execute(
                    "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                     VALUES (?1, 'p-par', 'agent', '{\"kind\":\"human\"}', 'Parity', ?2, '{\"kind\":\"repo\"}', ?3, 'assisted', 'idle', ?4, '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
                    af_desk_db::rusqlite::params![format!("s-{id}"), format!("wk-{id}"), id, &proj_str],
                )?;
            }
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-sub-override', 'p-par', 'agent', '{\"kind\":\"human\"}', 'Subdir', 'wk-sub-ovr', '{\"kind\":\"repo\"}', ?1, 'assisted', 'idle', ?2, '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
                af_desk_db::rusqlite::params![base_session_provider.id(), &sub_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-unknown', 'p-par', 'agent', '{\"kind\":\"human\"}', 'Unknown', 'wk-unk', '{\"kind\":\"repo\"}', 'future-unknown', 'assisted', 'idle', ?1, '2026-11-28T00:01:00Z', '2026-11-28T00:01:00Z')",
                [&proj_str],
            )?;
            Ok(())
        })
        .expect("seed parity db");

    let fetch = |path: String| async move {
        let (st, _, raw) = send_get(port, &path, true).await;
        (
            st,
            serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null),
        )
    };
    let find = |arr: &[Value], name: &str| -> Option<Value> {
        arr.iter().find(|v| v["name"] == name).cloned()
    };

    for provider in af_desk_server::providers::SupportedProvider::ALL {
        let id = provider.id();
        let desc = provider.descriptor();
        for url in [
            format!("/api/projects/p-par/commands?provider={id}"),
            format!("/api/sessions/s-{id}/commands"),
            format!("/api/commands?projectId=p-par&provider={id}"),
        ] {
            let (st, body) = fetch(url.clone()).await;
            assert_eq!(st, StatusCode::OK, "url={url}");
            let arr = body.as_array().expect("array");
            assert!(find(arr, "p-af-skill").is_some(), "url={url}");
            assert!(find(arr, "data-shared-skill").is_some(), "url={url}");
            assert!(find(arr, "cached-release").is_none(), "url={url}");
            assert!(find(arr, "compact").is_none(), "url={url}");
            assert!(find(arr, "btw").is_none(), "url={url}");
            assert!(find(arr, "single-file").is_none(), "url={url}");
            assert!(find(arr, "empty-override").is_none(), "url={url}");
            assert!(find(arr, "bad-utf8-cmd").is_none(), "url={url}");
            assert!(find(arr, "empty-body-skill").is_none(), "url={url}");
            assert!(find(arr, "bad-utf8-skill").is_none(), "url={url}");
            assert!(find(arr, "escaped-user-skill").is_none(), "url={url}");
            assert!(find(arr, "escaped-user-cmd").is_none(), "url={url}");
            assert!(find(arr, "linked-leaf").is_none(), "url={url}");

            let has_claude_cmd = desc.skills.reads_project_command_dir(".claude/commands");
            assert_eq!(
                find(arr, "u-claude-cmd").is_some(),
                has_claude_cmd,
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-claude-skill").is_some(),
                desc.skills.reads_user_skill_dir(".claude/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-codex-skill").is_some(),
                desc.skills.reads_user_skill_dir(".codex/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-agents-skill").is_some(),
                desc.skills.reads_user_skill_dir(".agents/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-agy-cli-skill").is_some(),
                desc.skills
                    .reads_user_skill_dir(".gemini/antigravity-cli/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-agy-cfg-skill").is_some(),
                desc.skills.reads_user_skill_dir(".gemini/config/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "p-agents-skill").is_some(),
                desc.skills.project_dir == Some(".agents/skills"),
                "url={url}"
            );
            if desc.skills.reads_user_skill_dir(".claude/skills") {
                assert_eq!(
                    find(arr, "override-skill").expect("override")["description"],
                    "project desc",
                    "url={url}"
                );
                assert_eq!(
                    find(arr, "prec-user-vs-af").expect("prec")["description"],
                    "user desc",
                    "url={url}"
                );
            }
            if desc.skills.user_dir == Some(".gemini/antigravity-cli/skills") {
                assert_eq!(
                    find(arr, "agy-user-dup").expect("agy dup")["description"],
                    "agy primary desc",
                    "url={url}"
                );
            }
        }
    }

    let (st, union_body) = fetch("/api/projects/p-par/commands".to_string()).await;
    assert_eq!(st, StatusCode::OK);
    let union_arr = union_body.as_array().expect("union array");
    for name in [
        "u-claude-skill",
        "u-claude-cmd",
        "u-codex-skill",
        "u-agents-skill",
        "u-agy-cli-skill",
        "u-agy-cfg-skill",
        "p-claude-skill",
        "p-agents-skill",
        "p-af-skill",
    ] {
        assert!(find(union_arr, name).is_some(), "missing {name} in union");
    }
    let dual_matches: Vec<&Value> = union_arr
        .iter()
        .filter(|v| v["name"] == "dual-skill")
        .collect();
    assert_eq!(dual_matches.len(), 1);
    assert!(dual_matches[0].get("provider").is_none());

    for provider in af_desk_server::providers::SupportedProvider::ALL {
        let id = provider.id();
        let upper_id = id.to_ascii_uppercase();
        let desc = provider.descriptor();
        for url in [
            format!("/api/sessions/s-sub-override/commands?provider={id}"),
            format!("/api/sessions/s-sub-override/commands?provider={upper_id}"),
        ] {
            let (st, body) = fetch(url.clone()).await;
            assert_eq!(st, StatusCode::OK, "url={url}");
            let arr = body.as_array().expect("array");
            assert!(find(arr, "sub-shared-skill").is_some(), "url={url}");
            assert!(find(arr, "root-shared-skill").is_none(), "url={url}");
            assert_eq!(
                find(arr, "sub-check").is_some(),
                desc.skills.reads_project_command_dir(".claude/commands"),
                "url={url}"
            );
            assert!(find(arr, "root-check").is_none(), "url={url}");
            assert_eq!(
                find(arr, "u-claude-cmd").is_some(),
                desc.skills.reads_project_command_dir(".claude/commands"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-claude-skill").is_some(),
                desc.skills.reads_user_skill_dir(".claude/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-codex-skill").is_some(),
                desc.skills.reads_user_skill_dir(".codex/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-agents-skill").is_some(),
                desc.skills.reads_user_skill_dir(".agents/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-agy-cli-skill").is_some(),
                desc.skills
                    .reads_user_skill_dir(".gemini/antigravity-cli/skills"),
                "url={url}"
            );
            assert_eq!(
                find(arr, "u-agy-cfg-skill").is_some(),
                desc.skills.reads_user_skill_dir(".gemini/config/skills"),
                "url={url}"
            );
        }
    }

    let (st, fallback_ref) = fetch(format!(
        "/api/sessions/s-sub-override/commands?provider={}",
        base_session_provider.id()
    ))
    .await;
    assert_eq!(st, StatusCode::OK);
    for url in [
        "/api/sessions/s-sub-override/commands",
        "/api/sessions/s-sub-override/commands?provider=",
        "/api/sessions/s-sub-override/commands?provider=%20%09",
    ] {
        let (st, body) = fetch(url.to_string()).await;
        assert_eq!(st, StatusCode::OK, "url={url}");
        assert_eq!(body, fallback_ref, "url={url}");
    }

    let (st, dup_sess) = fetch(format!(
        "/api/sessions/s-sub-override/commands?provider={}&provider={}",
        base_session_provider.id(),
        other_session_provider.id()
    ))
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, dup_expected) = fetch(format!(
        "/api/sessions/s-sub-override/commands?provider={}",
        other_session_provider.id()
    ))
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dup_sess, dup_expected);

    let (st, unk_body) = fetch("/api/sessions/s-unknown/commands".to_string()).await;
    assert_eq!(st, StatusCode::OK);
    let unk_arr = unk_body.as_array().expect("unknown array");
    assert!(find(unk_arr, "p-af-skill").is_some());
    assert!(find(unk_arr, "data-shared-skill").is_some());
    assert!(find(unk_arr, "u-claude-skill").is_none());
    assert!(find(unk_arr, "u-codex-skill").is_none());
    assert!(find(unk_arr, "u-agy-cli-skill").is_none());
    for url in [
        "/api/sessions/s-unknown/commands?provider=",
        "/api/sessions/s-unknown/commands?provider=%20%09",
    ] {
        let (st, body) = fetch(url.to_string()).await;
        assert_eq!(st, StatusCode::OK, "url={url}");
        assert_eq!(body, unk_body, "url={url}");
    }

    for invalid_value in ["not-a-provider", "all"] {
        let (proj_st, proj_err) = fetch(format!(
            "/api/projects/p-par/commands?provider={invalid_value}"
        ))
        .await;
        assert_eq!(proj_st, StatusCode::BAD_REQUEST);
        assert_eq!(proj_err["error"]["code"], "invalid_request");
        for bad_url in [
            format!("/api/commands?provider={invalid_value}"),
            format!("/api/sessions/s-sub-override/commands?provider={invalid_value}"),
            format!("/api/sessions/no-such-session/commands?provider={invalid_value}"),
        ] {
            let (st, err_body) = fetch(bad_url.clone()).await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "url={bad_url}");
            assert_eq!(err_body, proj_err, "url={bad_url}");
        }
    }

    #[cfg(unix)]
    {
        fs::remove_dir_all(home_dir.join(".gemini/antigravity-cli")).expect("rm agy cli dir");
        std::os::unix::fs::symlink(
            outside_dir.join("skills"),
            home_dir.join(".gemini/antigravity-cli"),
        )
        .expect("symlink agy root");
        let (st, after_sym) = fetch("/api/commands?provider=agy".to_string()).await;
        assert_eq!(st, StatusCode::OK);
        let arr = after_sym.as_array().expect("array");
        assert!(find(arr, "u-agy-cli-skill").is_none());
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn csv_cost_cells(csv: &str, turn_id: &str) -> (String, String) {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().expect("csv header").split(',').collect();
    let column = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .unwrap_or_else(|| panic!("missing csv column {name}"))
    };
    let (turn_idx, cost_idx, source_idx) =
        (column("turnId"), column("costUsd"), column("costSource"));
    let cells: Vec<&str> = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .find(|cells| cells.get(turn_idx) == Some(&turn_id))
        .unwrap_or_else(|| panic!("missing csv row for {turn_id}"));
    (cells[cost_idx].to_string(), cells[source_idx].to_string())
}

#[tokio::test]
async fn usage_routes_leave_unpriced_turn_cost_null_and_sum_known_cost_only() {
    let root = temp_dir("usage-unpriced");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::write(
        data_dir.join("usage-settings.json"),
        r#"{"prices":[],"budgets":[],"rateLimitWarnPercent":85,"timezone":"UTC"}"#,
    )
    .expect("write usage settings");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-usage-unpriced".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-usage-unpriced".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );

    if let Some(db) = state.db.as_ref() {
        db.with_conn(|conn| {
            for (turn_id, provider, model) in [
                ("t-known", "codex", "gpt-5.4"),
                ("t-default", "codex", "default"),
                ("t-unknown", "agy", "mystery-model-9"),
            ] {
                conn.execute(
                    "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
                     VALUES ('s-mixed', ?1, 'th-mixed', NULL, ?2, NULL, ?3, 'agent', 'user', 100000, 10000, 0, 0, 0, NULL, '2026-12-10T10:00:00Z', '2026-12-10T10:00:00Z')",
                    [turn_id, provider, model],
                )?;
            }
            Ok(())
        })
        .expect("seed usage db");
    }

    let signals = af_desk_server::server::ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = af_desk_server::server::serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, _, raw_report) = send_get(
        port,
        "/api/usage/report?from=2026-12-10&to=2026-12-10",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let report: Value = serde_json::from_slice(&raw_report).expect("report json");
    assert_eq!(report["totals"]["turns"], 3, "{report}");
    assert_eq!(report["totals"]["unpricedTurns"], 2, "{report}");
    assert_eq!(report["totals"]["costUsd"], 0.4, "{report}");
    assert_eq!(report["totals"]["estimatedCostUsd"], 0.4, "{report}");

    let (st, _, raw_session) = send_get(port, "/api/usage/sessions/s-mixed", true).await;
    assert_eq!(st, StatusCode::OK);
    let session: Value = serde_json::from_slice(&raw_session).expect("session json");
    assert_eq!(session["totals"]["turns"], 3, "{session}");
    assert_eq!(session["totals"]["unpricedTurns"], 2, "{session}");
    assert_eq!(session["totals"]["costUsd"], 0.4, "{session}");

    let (st, _, raw_csv) = send_get(
        port,
        "/api/usage/export.csv?from=2026-12-10&to=2026-12-10",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let csv = String::from_utf8(raw_csv).expect("csv utf8");
    assert_eq!(
        csv_cost_cells(&csv, "t-known"),
        ("0.400000".to_string(), "estimated".to_string())
    );
    for turn_id in ["t-default", "t-unknown"] {
        assert_eq!(
            csv_cost_cells(&csv, turn_id),
            (String::new(), "unpriced".to_string()),
            "{turn_id}"
        );
    }

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

async fn check_project_review_outcomes(port: u16, data: &std::path::Path, root: &std::path::Path) {
    let route = "/api/projects/registered/review-outcomes";
    assert_eq!(
        send_get(port, route, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, body) = send_get(port, route, true).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let missing: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(missing["error"]["code"], "review_not_connected");
    let canonical = root.canonicalize().unwrap();
    let project = af_review_gate::sha256_hex(canonical.to_str().unwrap().as_bytes());
    let out = data.join("OuterLoop").join(&project[..16]).join("results");
    fs::create_dir_all(&out).unwrap();
    let at = af_review_gate::outcomes::now().unwrap();
    let head = "0".repeat(40);
    let bucket = serde_json::json!({"eligible":2,"direct":1,"upper":1});
    let mut report = serde_json::json!({"at":at,"head":head,"schema":"outer-loop/1","project":project,
      "stats":{"pending":7,"small":bucket,"large":bucket},"needs_case":0,
      "feedback":{"true_defect":0,"false_positive":0,"non_reviewable_escape":0,"unclear":0},
      "candidates":[],"private_field":"not returned"});
    fs::write(out.join("latest.json"), report.to_string()).unwrap();
    fs::write(
        out.join("status.json"),
        serde_json::json!({"state":"ok","at":at,"head":head}).to_string(),
    )
    .unwrap();
    fs::write(out.join("project"), &project).unwrap();
    let (status, _, body) = send_get(port, route, true).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["stats"]["pending"], 7);
    assert!(payload.get("private_field").is_none());
    assert_eq!(
        payload,
        af_review_gate::outcomes::tool_view(
            &out,
            &project,
            &serde_json::json!({"name":"review_candidates"})
        )
        .unwrap()
    );
    assert_eq!(
        send_get(port, "/api/projects/unknown/review-outcomes", true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send_get(port, "/api/projects/p1/review-outcomes", true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let small = report["stats"]["small"].take();
    fs::write(out.join("latest.json"), report.to_string()).unwrap();
    assert_eq!(
        send_get(port, route, true).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    report["stats"]["small"] = small;
    fs::write(out.join("latest.json"), report.to_string()).unwrap();
    fs::write(out.join("project"), "different").unwrap();
    assert_eq!(
        send_get(port, route, true).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

async fn send_method_with_bearer(
    port: u16,
    method: &str,
    path_and_query: &str,
    bearer: &str,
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
    let req = Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {bearer}"))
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

async fn send_get_with_etag(
    port: u16,
    path_and_query: &str,
    bearer: &str,
    if_none_match: &str,
) -> StatusCode {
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
    let req = Request::builder()
        .method("GET")
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {bearer}"))
        .header("if-none-match", if_none_match)
        .body(Empty::<bytes::Bytes>::new())
        .expect("build req");
    sender.send_request(req).await.expect("send req").status()
}

struct ChildProcessGuard(tokio::process::Child);

impl Drop for ChildProcessGuard {
    fn drop(&mut self) {
        let _ = self.0.start_kill();
    }
}

#[tokio::test]
async fn cd_g6_turn_timing_and_readonly_harness_diagnostics_enforce_scope_and_kill_switch() {
    use af_desk_server::routes_batch2::{
        PairExchangeInput, QaNodeGrantScope, SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD,
        SCOPE_QA_NODE,
    };

    let root = temp_dir("cd-g6");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-cd-g6".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-cd-g6".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };

    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn test server");
    let port = server.port();
    let state = server.state();
    let db = state.db.as_ref().expect("db handle");
    let proj_str = proj_dir.display().to_string();
    let queued_at = "2026-12-27T00:00:00Z";
    let exec_started_at = "2026-12-27T00:55:00Z";
    let exec_started_ms = chrono::DateTime::parse_from_rfc3339(exec_started_at)
        .expect("parse exec started")
        .timestamp_millis();
    let provider_id = af_desk_server::providers::SupportedProvider::ALL[0].id();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Demo', 'demo', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
            [&proj_str],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'TimingCheck', 'wk1', '{\"kind\":\"repo\"}', ?2, 'assisted', 'running', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
            af_desk_db::rusqlite::params![&proj_str, provider_id],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-27T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 'tu1', 'th1', 'running', ?1)",
            [queued_at],
        )?;
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES ('s1', 'agent.turn.started', ?1, ?2)",
            [
                serde_json::json!({
                    "type": "turn.started",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "tu1",
                    "turn": { "id": "tu1", "startedAt": exec_started_at }
                })
                .to_string(),
                exec_started_at.to_string(),
            ],
        )?;
        Ok(())
    })
    .expect("seed active turn");

    let counts_before: (i64, i64, i64) = db
        .with_conn(|conn| {
            Ok((
                conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
            ))
        })
        .expect("counts before");

    let (st_unauth, _, _) = send_get(port, "/api/diagnostics/harness", false).await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let host_authority = format!("127.0.0.1:{port}");
    for scope in [SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE] {
        let qa_grant = if scope == SCOPE_QA_NODE {
            QaNodeGrantScope {
                node_id: Some("qa-node-1".to_string()),
                ..QaNodeGrantScope::default()
            }
        } else {
            QaNodeGrantScope::default()
        };
        let code = state.batch2_state.issue_pair_code_with_qa_grant(
            host_authority.clone(),
            "env-test".to_string(),
            scope.to_string(),
            qa_grant,
        );
        let exchanged = state
            .batch2_state
            .exchange_pair_code(PairExchangeInput {
                code: code.code,
                device_name: "Device".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(scope.to_string()),
                env: Some("env-test".to_string()),
                host: Some(host_authority.clone()),
                biometric_public_key: None,
                node_id: (scope == SCOPE_QA_NODE).then(|| "qa-node-1".to_string()),
                requested_project_ids: None,
                requested_platforms: None,
            })
            .expect("exchange pair code");
        for method in ["GET", "HEAD"] {
            let (st_denied, _, body_denied) = send_method_with_bearer(
                port,
                method,
                "/api/diagnostics/harness",
                &exchanged.session_token,
            )
            .await;
            assert_eq!(
                st_denied,
                StatusCode::FORBIDDEN,
                "method={method} scope={scope} body={}",
                String::from_utf8_lossy(&body_denied)
            );
        }
    }

    let (st_head, head_headers, head_body) =
        send_method_with_bearer(port, "HEAD", "/api/diagnostics/harness", TEST_TOKEN).await;
    assert_eq!(st_head, StatusCode::OK);
    assert!(head_body.is_empty());
    assert!(
        head_headers
            .iter()
            .any(|(k, v)| k == "cache-control" && v.contains("no-store"))
    );

    let (st_diag, diag_headers, diag_body) = send_get(port, "/api/diagnostics/harness", true).await;
    assert_eq!(
        st_diag,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&diag_body)
    );
    assert!(
        diag_headers
            .iter()
            .any(|(k, v)| k == "cache-control" && v.contains("no-store"))
    );
    let diag_text = String::from_utf8_lossy(&diag_body);
    assert!(!diag_text.contains(TEST_TOKEN));
    assert!(!diag_text.contains(&data_dir.display().to_string()));
    let diag: Value = serde_json::from_slice(&diag_body).expect("diag json");
    assert_eq!(diag["schema"], "afdesk.harness-diagnostics.v1");
    assert_eq!(diag["readOnly"], true);
    assert_eq!(diag["isRunDoneTruth"], false);
    assert_eq!(diag["classBDisabled"], false);
    assert_eq!(
        diag["storage"]["diskLowThresholdBytes"],
        2 * 1024 * 1024 * 1024_u64
    );
    assert_eq!(diag["turnBudget"]["turnTimingEnabled"], true);
    assert_eq!(diag["turnBudget"]["activeTurnCount"], 1);
    assert_eq!(diag["turnBudget"]["activeTurns"][0]["turnId"], "tu1");
    assert_eq!(
        diag["turnBudget"]["activeTurns"][0]["timing"]["startedAtMs"],
        exec_started_ms
    );
    assert_eq!(
        diag["turnBudget"]["activeTurns"][0]["timing"]["startedAtSource"],
        "agent.turn.started"
    );
    assert_eq!(
        diag["turnBudget"]["activeTurns"][0]["timing"]["isRunDoneTruth"],
        false
    );
    let expected_providers: Vec<&str> = af_desk_server::providers::SupportedProvider::ALL
        .into_iter()
        .map(|p| p.descriptor().id)
        .collect();
    let actual_providers: Vec<&str> = diag["providers"]
        .as_array()
        .expect("providers array")
        .iter()
        .filter_map(|v| v["id"].as_str())
        .collect();
    assert_eq!(actual_providers, expected_providers);

    let (st_det, det_headers, det_body) = send_get(port, "/api/sessions/s1", true).await;
    assert_eq!(st_det, StatusCode::OK);
    let etag = det_headers
        .iter()
        .find(|(k, _)| k == "etag")
        .map(|(_, v)| v.clone())
        .expect("session detail must preserve ETag");
    assert_eq!(
        send_get_with_etag(port, "/api/sessions/s1", TEST_TOKEN, &etag).await,
        StatusCode::NOT_MODIFIED
    );
    let detail_payload: Value = serde_json::from_slice(&det_body).expect("detail payload");
    let detail_timing = &detail_payload["turnTiming"];
    assert_eq!(detail_timing["turnId"], "tu1");
    assert_eq!(detail_timing["startedAtMs"], exec_started_ms);
    assert_eq!(detail_timing["startedAtSource"], "agent.turn.started");
    assert_eq!(detail_timing["isRunDoneTruth"], false);
    assert!(detail_timing["budgetMs"].as_u64().unwrap_or(0) > 0);
    assert!(detail_timing["inactivityBudgetMs"].as_u64().unwrap_or(0) > 0);
    assert!(detail_timing.get("elapsedMs").is_none());
    assert!(detail_timing.get("remainingMs").is_none());
    assert!(detail_timing.get("nearingBudget").is_none());

    let (st_snap, _, snap_body) = send_get(port, "/api/sessions/s1/snapshot", true).await;
    assert_eq!(st_snap, StatusCode::OK);
    let snap_payload: Value = serde_json::from_slice(&snap_body).expect("snap payload");
    let snap_timing = &snap_payload["turnTiming"];
    assert_eq!(snap_timing["turnId"], "tu1");
    assert_eq!(snap_timing["startedAtMs"], exec_started_ms);
    assert!(snap_timing.get("elapsedMs").is_none());
    assert!(snap_timing.get("remainingMs").is_none());
    assert!(snap_timing.get("nearingBudget").is_none());

    let counts_after: (i64, i64, i64) = db
        .with_conn(|conn| {
            Ok((
                conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
            ))
        })
        .expect("counts after");
    assert_eq!(counts_before, counts_after);

    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cd_g6_class_b_off_subprocess_omits_turn_timing_and_reports_disabled() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let root = temp_dir("cd-g6-off");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let proj_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("HOME", &home_dir)
        .env("AFDESK_B_OFF", "1")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env_remove("AF_BIN")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_dir.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut guard = ChildProcessGuard(cmd.spawn().expect("spawn server"));
    let stdout = guard.0.stdout.take().expect("stdout");
    let mut line = String::new();
    let read_res = tokio::time::timeout(
        Duration::from_secs(10),
        BufReader::new(stdout).read_line(&mut line),
    )
    .await
    .expect("ready line timeout")
    .expect("read ready");
    assert!(read_res > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let port = ready["port"].as_u64().expect("port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
            drop(stream);
            if send_get(port, "/api/health", false).await.0 == StatusCode::OK {
                break;
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "server unhealthy");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let db_path = data_dir.join("agentflow.db");
    let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open db");
    let proj_str = proj_dir.display().to_string();
    let started_at = chrono::Utc::now().to_rfc3339();
    let provider_id = af_desk_server::providers::SupportedProvider::ALL[0].id();
    conn.execute(
        "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
         VALUES ('p1', 'local', 'Demo', 'demo', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
        [&proj_str],
    )
    .expect("seed project");
    conn.execute(
        "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
         VALUES ('s1', 'p1', 'agent', '{\"kind\":\"human\"}', 'OffCheck', 'wk1', '{\"kind\":\"repo\"}', ?2, 'assisted', 'running', ?1, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
        af_desk_db::rusqlite::params![&proj_str, provider_id],
    )
    .expect("seed session");
    conn.execute(
        "INSERT INTO threads (session_id, id, created_at) VALUES ('s1', 'th1', '2026-12-27T00:00:00Z')",
        [],
    )
    .expect("seed thread");
    conn.execute(
        "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s1', 'tu1', 'th1', 'running', ?1)",
        [&started_at],
    )
    .expect("seed turn");
    drop(conn);

    let (st_diag, _, body_diag) = send_get(port, "/api/diagnostics/harness", true).await;
    assert_eq!(st_diag, StatusCode::OK);
    let diag: Value = serde_json::from_slice(&body_diag).expect("diag json");
    assert_eq!(diag["classBDisabled"], true);
    assert_eq!(diag["turnBudget"]["turnTimingEnabled"], false);
    assert_eq!(diag["turnBudget"]["activeTurnCount"], 0);
    assert_eq!(diag["turnBudget"]["activeTurns"], serde_json::json!([]));

    for session_route in ["/api/sessions/s1", "/api/sessions/s1/snapshot"] {
        let (st, _, body) = send_get(port, session_route, true).await;
        assert_eq!(st, StatusCode::OK, "{session_route}");
        let payload: Value = serde_json::from_slice(&body).expect("session json");
        assert!(payload.get("turnTiming").is_none(), "{session_route}");
    }

    let _ = guard.0.kill().await;
    let _ = guard.0.wait().await;
    let _ = fs::remove_dir_all(&root);
}
