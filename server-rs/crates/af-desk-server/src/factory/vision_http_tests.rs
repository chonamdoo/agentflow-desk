use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use http::HeaderMap;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use crate::config::{Config, HostMode};
use crate::server::spawn_server;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-vision-occ-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn test_config(root: &Path, token: &str) -> Config {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "vision-occ-inst".to_string(),
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
        attach_port: None,
    }
}

async fn http_req_with_headers(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, headers, parsed)
}

#[tokio::test]
async fn vision_conditional_save_enforces_if_match_and_returns_conflict_snapshot() {
    let root = unique_temp_dir("if-match");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");

    let token = "vision-occ-token-0123456789abcdef";
    let srv = spawn_server(test_config(&root, token), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _, created) = http_req_with_headers(
        port,
        token,
        Method::POST,
        "/api/projects",
        &[],
        Some(json!({ "name": "Vision OCC", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let vision_path = format!("/api/projects/{pid}/vision");

    let (st, headers, initial) =
        http_req_with_headers(port, token, Method::GET, &vision_path, &[], None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(initial["exists"], false);
    let rev0 = initial["rev"].as_str().expect("initial rev").to_string();
    assert_eq!(
        headers.get("etag").and_then(|v| v.to_str().ok()),
        Some(format!("\"{rev0}\"").as_str())
    );
    assert_eq!(
        headers.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let (st, headers_a, saved_a) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[("if-match", &format!("\"{rev0}\""))],
        Some(json!({ "vision": "# Version A\n", "expectedRev": rev0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(saved_a["ok"], true);
    assert_eq!(saved_a["vision"], "# Version A\n");
    let rev_a = saved_a["rev"].as_str().expect("rev_a").to_string();
    assert_ne!(rev_a, rev0);
    assert_eq!(
        headers_a.get("etag").and_then(|v| v.to_str().ok()),
        Some(format!("\"{rev_a}\"").as_str())
    );

    let (st, headers_conflict, conflict) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[("if-match", &format!("\"{rev0}\""))],
        Some(json!({ "vision": "# Stale Overwrite\n", "expectedRev": rev0 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "vision_conflict");
    assert_eq!(conflict["projectId"], pid);
    assert_eq!(conflict["exists"], true);
    assert_eq!(conflict["vision"], "# Version A\n");
    assert_eq!(conflict["rev"], rev_a);
    assert_eq!(
        headers_conflict.get("etag").and_then(|v| v.to_str().ok()),
        Some(format!("\"{rev_a}\"").as_str())
    );
    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("disk intact"),
        "# Version A\n"
    );

    let (st_wild, _, err_wild) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[("if-match", "*")],
        Some(json!({ "vision": "# Wildcard\n" })),
    )
    .await;
    assert_eq!(st_wild, StatusCode::BAD_REQUEST);
    assert_eq!(err_wild["error"]["code"], "invalid_expected_rev");

    let (st_weak, _, err_weak) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[("if-match", &format!("W/\"{rev_a}\""))],
        Some(json!({ "vision": "# Weak\n" })),
    )
    .await;
    assert_eq!(st_weak, StatusCode::BAD_REQUEST);
    assert_eq!(err_weak["error"]["code"], "invalid_expected_rev");

    let (st_mismatch, _, err_mismatch) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[("if-match", &format!("\"{rev_a}\""))],
        Some(json!({ "vision": "# Mismatch\n", "expectedRev": rev0 })),
    )
    .await;
    assert_eq!(st_mismatch, StatusCode::BAD_REQUEST);
    assert_eq!(err_mismatch["error"]["code"], "invalid_expected_rev");

    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("disk still intact"),
        "# Version A\n"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn vision_concurrent_puts_accept_exactly_one_and_reject_losers_with_409() {
    let root = unique_temp_dir("concurrent-put");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");

    let token = "vision-race-token-0123456789abcdef";
    let srv = spawn_server(test_config(&root, token), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _, created) = http_req_with_headers(
        port,
        token,
        Method::POST,
        "/api/projects",
        &[],
        Some(json!({ "name": "Vision Race", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let vision_path = format!("/api/projects/{pid}/vision");

    let (st, _, initial) =
        http_req_with_headers(port, token, Method::GET, &vision_path, &[], None).await;
    assert_eq!(st, StatusCode::OK);
    let rev0 = initial["rev"].as_str().expect("rev0").to_string();

    let (st, _, seeded) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[("if-match", &format!("\"{rev0}\""))],
        Some(json!({ "vision": "# Initial A\n", "expectedRev": rev0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let base_rev = seeded["rev"].as_str().expect("base_rev").to_string();

    let mut tasks = Vec::new();
    for idx in 0..8usize {
        let path_clone = vision_path.clone();
        let rev_clone = base_rev.clone();
        tasks.push(tokio::spawn(async move {
            let text = format!("# Concurrent Contender {idx}\n");
            http_req_with_headers(
                port,
                token,
                Method::PUT,
                &path_clone,
                &[("if-match", &format!("\"{rev_clone}\""))],
                Some(json!({ "vision": text, "expectedRev": rev_clone })),
            )
            .await
        }));
    }

    let mut winners = Vec::new();
    let mut conflicts = Vec::new();
    for task in tasks {
        let (status, headers, body) = task.await.expect("join");
        match status {
            StatusCode::OK => winners.push((headers, body)),
            StatusCode::CONFLICT => conflicts.push((headers, body)),
            other => panic!("unexpected status {other}: {body}"),
        }
    }

    assert_eq!(winners.len(), 1);
    assert_eq!(conflicts.len(), 7);
    let winner_vision = winners[0].1["vision"].as_str().expect("winner vision");
    let winner_rev = winners[0].1["rev"].as_str().expect("winner rev");
    assert_ne!(winner_rev, base_rev);

    for (headers, body) in &conflicts {
        assert_eq!(body["error"]["code"], "vision_conflict");
        assert_eq!(body["vision"], winner_vision);
        assert_eq!(body["rev"], winner_rev);
        assert_eq!(
            headers.get("etag").and_then(|v| v.to_str().ok()),
            Some(format!("\"{winner_rev}\"").as_str())
        );
    }

    let disk = fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("disk");
    assert_eq!(disk, winner_vision);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn vision_conditional_put_preserves_registered_alias_public_id_on_ok_and_409() {
    let root = unique_temp_dir("alias-vision-409");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");

    let token = "vision-alias-token-0123456789abcdef";
    let srv = crate::server::spawn_server_without_af_projector(test_config(&root, token), None)
        .await
        .expect("spawn server");
    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    db.create_project(&json!({"id": "stored-vis", "path": repo}))
        .expect("create stored project");
    af_desk_db::ProjectionWriter::for_data_dir(&root.join("data"))
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [{"id": "registered-vis", "path": repo, "board": {"runs": []}}]
        }))
        .expect("apply projection alias");

    let port = srv.port();
    let path = "/api/projects/registered-vis/vision";

    let (st, _, initial) = http_req_with_headers(port, token, Method::GET, path, &[], None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    assert_eq!(initial["projectId"], "registered-vis");
    let rev0 = initial["rev"].as_str().expect("rev0").to_string();

    let (st, _, saved) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        path,
        &[("if-match", &format!("\"{rev0}\""))],
        Some(json!({"vision": "# Aliased V1\n", "expectedRev": rev0})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(saved["projectId"], "registered-vis");
    let rev1 = saved["rev"].as_str().expect("rev1").to_string();

    let (st, headers, conflict) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        path,
        &[("if-match", &format!("\"{rev0}\""))],
        Some(json!({"vision": "# Stale Overwrite\n", "expectedRev": rev0})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["code"], "vision_conflict");
    assert_eq!(conflict["projectId"], "registered-vis");
    assert_eq!(conflict["rev"], rev1);
    assert_eq!(conflict["vision"], "# Aliased V1\n");
    assert_eq!(
        headers.get("etag").and_then(|v| v.to_str().ok()),
        Some(format!("\"{rev1}\"").as_str())
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn archived_project_rejects_factory_writes_with_project_archived() {
    let root = unique_temp_dir("archived-writes");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");

    let token = "factory-archived-token-0123456789abcdef";
    let srv = spawn_server(test_config(&root, token), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, _, created) = http_req_with_headers(
        port,
        token,
        Method::POST,
        "/api/projects",
        &[],
        Some(json!({ "name": "Archived Factory", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, _, settings_resp) = http_req_with_headers(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        &[],
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{settings_resp}");

    let vision_path = format!("/api/projects/{pid}/vision");
    let (st, _, initial_vision) = http_req_with_headers(
        port,
        token,
        Method::PUT,
        &vision_path,
        &[],
        Some(json!({ "vision": "# Initial\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{initial_vision}");
    let rev0 = initial_vision["rev"].as_str().expect("rev0").to_string();

    let (st, _, admitted) = http_req_with_headers(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        &[],
        Some(json!({ "workKey": "issue:1", "title": "Active item" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    let item_id = admitted["id"].as_str().expect("item id").to_string();

    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    db.archive_project(&pid).expect("archive project");

    let cases: Vec<(Method, String, &[(&str, &str)], Option<Value>)> = vec![
        (
            Method::PUT,
            format!("/api/projects/{pid}/autonomy"),
            &[],
            Some(json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 5 } })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/resume"),
            &[],
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/tick"),
            &[],
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/scout"),
            &[],
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/admit"),
            &[],
            Some(json!({ "workKey": "issue:2", "title": "Blocked item" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/retry"),
            &[],
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/dismiss"),
            &[],
            Some(json!({ "reason": "nope" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/spec"),
            &[],
            Some(json!({ "decision": "approve" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/spot-check"),
            &[],
            Some(json!({ "verdict": "looks_good" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/follow-ups/file"),
            &[],
            Some(json!({ "index": 0 })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/follow-ups/dismiss"),
            &[],
            Some(json!({ "index": 0 })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/spot-check/file-issue"),
            &[],
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/set-type"),
            &[],
            Some(json!({ "itemId": item_id, "type": "bug" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/digest"),
            &[],
            Some(json!({})),
        ),
        (
            Method::DELETE,
            format!("/api/projects/{pid}/factory/lessons/lesson-1"),
            &[],
            None,
        ),
        (
            Method::PUT,
            vision_path.clone(),
            &[],
            Some(json!({
                "vision": "# After Archive\n",
                "expectedRev": rev0,
                "path": "ALT_VISION.md"
            })),
        ),
    ];

    for (method, path, extra_headers, body) in cases {
        let (status, _, resp) =
            http_req_with_headers(port, token, method.clone(), &path, extra_headers, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {path}: {resp}");
        assert_eq!(
            resp["error"]["code"], "project_archived",
            "{method} {path}: {resp}"
        );
    }

    let (stop_st, _, stop_resp) = http_req_with_headers(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/kill-switch"),
        &[],
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(stop_st, StatusCode::OK, "{stop_resp}");

    let unstop_err = db
        .set_project_kill_switch(&pid, false)
        .expect_err("re-enable kill switch on archived project");
    assert!(matches!(
        unstop_err,
        af_desk_db::DbError::Conflict {
            code: "project_archived",
            ..
        }
    ));

    let vision_path_err = db
        .set_project_vision_path(&pid, "ALT_VISION.md")
        .expect_err("set vision path on archived project");
    assert!(matches!(
        vision_path_err,
        af_desk_db::DbError::Conflict {
            code: "project_archived",
            ..
        }
    ));

    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("vision intact"),
        "# Initial\n"
    );
    assert!(!repo.join("ALT_VISION.md").exists());

    let (st, _, factory_state) = http_req_with_headers(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        &[],
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{factory_state}");
    let items = factory_state["items"].as_array().expect("items array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], item_id);
    assert_eq!(items[0]["stage"], "queued");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
