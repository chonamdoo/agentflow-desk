use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::rusqlite::Connection;
use af_desk_db::test_support::migrations_dir;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach::AfAttachConfig;
use af_desk_server::publish_credential::{
    PublishCredentialError, PublishCredentialErrorCode, PublishCredentialOptions,
};
use af_desk_server::server::{
    spawn_server, spawn_server_with_attach_and_projection_poll,
    spawn_server_with_publish_credential,
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "common/wait_overdue_inbox.rs"]
mod wait_overdue_inbox;

const TEST_TOKEN: &str = "proj-recovery-token-0123456789abcdef";
const SYNTHETIC_PUBLISH_TOKEN: &str = "ghp_synthetic_projection_recovery_0123456789";

struct TempGuard(PathBuf);

impl TempGuard {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "af-proj-rec-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp root");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.7.10-proj-recovery".to_string(),
        instance_id: format!("inst-proj-{}", uuid::Uuid::new_v4()),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

#[path = "common/af_board.rs"]
mod af_board;
use af_board::install_fake_af;

fn write_credential_file(path: &Path, content: &str, mode: u32) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create cred parent");
    }
    fs::write(path, content).expect("write cred");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod cred");
    path.to_path_buf()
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

    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");

    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let val = serde_json::from_slice::<Value>(&raw)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
    (status, val)
}

async fn wait_until_async<F, Fut>(label: &str, timeout: Duration, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for: {label}");
}

#[tokio::test]
async fn publish_credential_rejects_worktree_and_project_reported_by_live_af_without_seeded_projection_db()
 {
    let guard = TempGuard::new("pubcred-live");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let data_vol = root.join("data-vol");
    let repo_dir = root.join("af-repo");
    let wt_dir = root.join("af-worktree-r1");
    let etc_dir = root.join("etc-secrets");
    for d in [
        &data_dir,
        &lock_dir,
        &state_root,
        &data_vol,
        &repo_dir,
        &wt_dir,
        &etc_dir,
    ] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let board_file = root.join("board.json");
    let board_json = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "af-live-proj-1",
                "path": repo_dir.display().to_string(),
                "kit": { "version": "1.0.0" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-live-wt-1",
                            "origin": "card:c1",
                            "desired": "live",
                            "card_state": "WORKING",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "requests": [],
                    "cards": [
                        {
                            "key": "card:c1",
                            "origin": "card:c1",
                            "title": "Live WT",
                            "provider": "claude",
                            "host": "host-1",
                            "request_id": "req-1",
                            "run": "run-live-wt-1",
                            "card_state": "WORKING"
                        }
                    ],
                    "prs": [],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "af-live-proj-1" },
                    "capacity": { "max_live_runs": 2, "counted": 1 }
                }
            }
        ]
    });
    fs::write(&board_file, board_json.to_string()).expect("write board.json");
    install_fake_af(&root.join("bin"), &data_dir, &state_root, &board_file, None);

    assert!(
        !data_dir.join("projection.db").exists(),
        "test must not seed projection.db manually"
    );

    let cred_in_wt =
        write_credential_file(&wt_dir.join("pub.token"), SYNTHETIC_PUBLISH_TOKEN, 0o400);
    let wt_opts = PublishCredentialOptions {
        file: Some(cred_in_wt),
        data_volume_root: Some(data_vol.clone()),
        forbidden_roots: vec![],
        env_override: Some(BTreeMap::new()),
        ..PublishCredentialOptions::default()
    };
    let wt_err = match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(wt_opts),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!("startup must reject publish credential inside fake af run worktree");
        }
        Err(err) => err.to_string(),
    };
    assert!(
        wt_err.to_ascii_lowercase().contains("forbidden")
            || wt_err.to_ascii_lowercase().contains("prohibited")
            || wt_err.to_ascii_lowercase().contains("inside"),
        "unexpected startup error for worktree credential: {wt_err}"
    );

    let _ = fs::remove_file(data_dir.join("projection.db"));
    let cred_in_repo =
        write_credential_file(&repo_dir.join("pub.token"), SYNTHETIC_PUBLISH_TOKEN, 0o400);
    let repo_opts = PublishCredentialOptions {
        file: Some(cred_in_repo),
        data_volume_root: Some(data_vol.clone()),
        forbidden_roots: vec![],
        env_override: Some(BTreeMap::new()),
        ..PublishCredentialOptions::default()
    };
    let repo_err = match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(repo_opts),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!("startup must reject publish credential inside fake af project path");
        }
        Err(err) => err.to_string(),
    };
    assert!(
        repo_err.to_ascii_lowercase().contains("forbidden")
            || repo_err.to_ascii_lowercase().contains("prohibited")
            || repo_err.to_ascii_lowercase().contains("inside"),
        "unexpected startup error for project path credential: {repo_err}"
    );

    let cred_outside =
        write_credential_file(&etc_dir.join("pub.token"), SYNTHETIC_PUBLISH_TOKEN, 0o400);
    let ok_opts = PublishCredentialOptions {
        file: Some(cred_outside.clone()),
        data_volume_root: Some(data_vol.clone()),
        forbidden_roots: vec![],
        env_override: Some(BTreeMap::new()),
        ..PublishCredentialOptions::default()
    };
    let srv = spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(ok_opts),
    )
    .await
    .expect("valid outside publish credential must start");
    assert!(
        data_dir.join("projection.db").is_file(),
        "live af startup must materialize projection.db"
    );
    srv.shutdown().await;

    fs::write(data_dir.join("projection.db"), b"corrupt-not-sqlite").expect("corrupt db");
    let corrupt_opts = PublishCredentialOptions {
        file: Some(cred_outside),
        data_volume_root: Some(data_vol),
        forbidden_roots: vec![],
        env_override: Some(BTreeMap::new()),
        ..PublishCredentialOptions::default()
    };
    match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(corrupt_opts),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!(
                "corrupt existing projection.db must fail closed before publish credential validation"
            );
        }
        Err(err) => {
            let msg = format!("{err:?}");
            assert!(
                msg.contains("projection") || msg.contains("Unreadable") || msg.contains("corrupt"),
                "unexpected corrupt projection.db error: {msg}"
            );
        }
    }
}

#[tokio::test]
async fn qa_request_commit_sha_enforced_from_live_af_projection_and_web_body_without_sha() {
    let guard = TempGuard::new("qa-live");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let repo_dir = root.join("qa-repo");
    let wt_dir = root.join("qa-wt");
    for d in [&data_dir, &lock_dir, &state_root, &repo_dir, &wt_dir] {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");

    let pr_sha = "1234567890abcdef1234567890abcdef12345678";
    let spoof_sha = "ffffffffffffffffffffffffffffffffffffffff";
    let board_file = root.join("board.json");
    let board_json = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "af-qa-proj",
                "path": repo_dir.display().to_string(),
                "kit": { "version": "1.0.0" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-with-pr",
                            "origin": "card:qa1",
                            "desired": "done",
                            "card_state": "PR_OPEN",
                            "worktree": wt_dir.display().to_string()
                        },
                        {
                            "run": "run-no-pr",
                            "origin": "card:qa2",
                            "desired": "live",
                            "card_state": "WORKING",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "requests": [],
                    "cards": [],
                    "prs": [
                        {
                            "run": "run-with-pr",
                            "sha": pr_sha,
                            "url": "https://example.invalid/pr/42",
                            "number": 42,
                            "merged": false
                        }
                    ],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "af-qa-proj" },
                    "capacity": { "max_live_runs": 2, "counted": 1 }
                }
            }
        ]
    });
    fs::write(&board_file, board_json.to_string()).expect("write board");
    install_fake_af(&root.join("bin"), &data_dir, &state_root, &board_file, None);

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "QaLiveProj",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_proj}");
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    wait_until_async(
        "projection.db initialized by live af",
        Duration::from_secs(5),
        || async {
            let (_, af_state) = http_req(port, Method::GET, "/api/af/state", None).await;
            af_state["projects"]
                .as_array()
                .is_some_and(|p| p.iter().any(|item| item["id"] == "af-qa-proj"))
        },
    )
    .await;

    let (st, web_created) = http_req(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(json!({
            "requestId": "req-live-web-1",
            "projectId": pid,
            "afRun": "run-with-pr",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "web body without commitSha must resolve from live projection: {web_created}"
    );
    assert_eq!(web_created["commitSha"], pr_sha);

    let (st, spoofed) = http_req(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(json!({
            "requestId": "req-live-spoof-1",
            "projectId": pid,
            "afRun": "run-with-pr",
            "commitSha": spoof_sha,
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{spoofed}");
    assert_eq!(spoofed["error"]["code"], "commit_sha_mismatch");

    let (st, no_pr) = http_req(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(json!({
            "requestId": "req-live-nopr-1",
            "projectId": pid,
            "afRun": "run-no-pr",
            "commitSha": pr_sha,
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_pr}");
    assert_eq!(no_pr["error"]["code"], "pr_required");

    let (st, missing_run) = http_req(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(json!({
            "requestId": "req-live-norun-1",
            "projectId": pid,
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_run}");
    assert_eq!(missing_run["error"]["code"], "invalid_request");

    srv.shutdown().await;
}

#[tokio::test]
async fn snapshot_and_af_state_populated_from_live_af_projection_and_updates_on_watch_event() {
    let guard = TempGuard::new("snap-watch");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let repo_dir = root.join("snap-repo");
    let wt_dir = root.join("snap-wt");
    for d in [&data_dir, &lock_dir, &state_root, &repo_dir, &wt_dir] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let board_file = root.join("board.json");
    let watch_trigger = root.join("watch-event.jsonl");
    let initial_board = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "af-snap-proj",
                "path": repo_dir.display().to_string(),
                "kit": { "version": "1.2.3" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-snap-1",
                            "origin": "card:s1",
                            "desired": "live",
                            "card_state": "WORKING",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "requests": [],
                    "cards": [
                        {
                            "key": "card:s1",
                            "origin": "card:s1",
                            "title": "Snap Card 1",
                            "provider": "claude",
                            "host": "host-1",
                            "request_id": "req-s1",
                            "run": "run-snap-1",
                            "card_state": "WORKING",
                            "exec_args": ["--permission-mode", "auto"]
                        }
                    ],
                    "prs": [],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "af-snap-proj" },
                    "capacity": { "max_live_runs": 2, "counted": 1 }
                }
            }
        ]
    });
    fs::write(&board_file, initial_board.to_string()).expect("write initial board");
    install_fake_af(
        &root.join("bin"),
        &data_dir,
        &state_root,
        &board_file,
        Some(&watch_trigger),
    );

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    wait_until_async(
        "snapshot contains af projection",
        Duration::from_secs(5),
        || async {
            let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
            st == StatusCode::OK
                && snap["af"]["projects"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|item| item["id"] == "af-snap-proj"))
        },
    )
    .await;

    let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(snap["af"]["runs"][0]["run"], "run-snap-1");
    assert_eq!(snap["af"]["cards"][0]["key"], "card:s1");
    assert_eq!(
        snap["af"]["cards"][0]["exec_args"],
        json!(["--permission-mode", "auto"])
    );

    let updated_board = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "af-snap-proj",
                "path": repo_dir.display().to_string(),
                "kit": { "version": "1.2.3" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-snap-1",
                            "origin": "card:s1",
                            "desired": "done",
                            "card_state": "PR_OPEN",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "requests": [],
                    "cards": [
                        {
                            "key": "card:s1",
                            "origin": "card:s1",
                            "title": "Snap Card 1",
                            "provider": "claude",
                            "host": "host-1",
                            "request_id": "req-s1",
                            "run": "run-snap-1",
                            "card_state": "PR_OPEN"
                        }
                    ],
                    "prs": [
                        {
                            "run": "run-snap-1",
                            "sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                            "url": "https://example.invalid/pr/99",
                            "number": 99,
                            "merged": false
                        }
                    ],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "af-snap-proj" },
                    "capacity": { "max_live_runs": 2, "counted": 0 }
                }
            }
        ]
    });
    fs::write(&board_file, updated_board.to_string()).expect("write updated board");
    fs::write(
        &watch_trigger,
        json!({ "seq": 1, "event": "pr.opened", "run": "run-snap-1" }).to_string(),
    )
    .expect("trigger watch event");

    wait_until_async(
        "watch event refreshes projection",
        Duration::from_secs(5),
        || async {
            let (_, af_state) = http_req(port, Method::GET, "/api/af/state", None).await;
            af_state["projects"][0]["prs"][0]["sha"]
                == json!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        },
    )
    .await;

    srv.shutdown().await;
}

#[tokio::test]
async fn harness_progress_includes_live_af_runs_without_seeded_projection_db() {
    let guard = TempGuard::new("harness-live");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let repo_dir = root.join("harness-repo");
    let wt_dir = root.join("harness-wt");
    for d in [&data_dir, &lock_dir, &state_root, &repo_dir, &wt_dir] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let board_file = root.join("board.json");
    let board_json = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "af-harness-proj",
                "path": repo_dir.display().to_string(),
                "kit": { "version": "1.0.0" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-harness-live-1",
                            "origin": "card:h1",
                            "desired": "live",
                            "card_state": "WORKING",
                            "provider": "claude",
                            "card_key": "card:h1",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "requests": [],
                    "cards": [],
                    "prs": [],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "af-harness-proj" },
                    "capacity": { "max_live_runs": 2, "counted": 1 }
                }
            }
        ]
    });
    fs::write(&board_file, board_json.to_string()).expect("write board");
    install_fake_af(&root.join("bin"), &data_dir, &state_root, &board_file, None);

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    wait_until_async(
        "harness-progress includes live af run",
        Duration::from_secs(5),
        || async {
            let (st, body) = http_req(port, Method::GET, "/api/harness-progress", None).await;
            st == StatusCode::OK
                && body["runs"].as_array().is_some_and(|runs| {
                    runs.iter().any(|r| {
                        r["runId"] == "run-harness-live-1"
                            && r["projectId"] == "af-harness-proj"
                            && r["state"] == "WORKING"
                    })
                })
        },
    )
    .await;

    srv.shutdown().await;
}

#[tokio::test]
async fn ts_era_stale_and_corrupt_projection_db_recovered_by_live_af_projector() {
    let guard = TempGuard::new("ts-legacy");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let repo_dir = root.join("current-repo");
    let wt_dir = root.join("current-wt");
    for d in [&data_dir, &lock_dir, &state_root, &repo_dir, &wt_dir] {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");

    {
        let conn = Connection::open(data_dir.join("projection.db")).expect("open legacy db");
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
             CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
             CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
             CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);",
        )
        .expect("create ts schema");
        conn.execute(
            "INSERT INTO projects (id, path, kit_json) VALUES ('proj-legacy-gone', '/tmp/gone', 'null')",
            [],
        )
        .expect("seed old project");
        conn.execute(
            "INSERT INTO projects (id, path, kit_json) VALUES ('proj-current', ?1, 'null')",
            [repo_dir.display().to_string()],
        )
        .expect("seed stale current project");
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('board_schema', 'af-board/1'), ('project_board:proj-legacy-gone', '{\"prs\":[]}'), ('github_display:proj-legacy-gone', '{}'), ('project_board:proj-current', '{\"prs\":[]}')",
            [],
        )
        .expect("seed stale meta");
    }

    let fresh_sha = "9876543210fedcba9876543210fedcba98765432";
    let board_file = root.join("board.json");
    let board_json = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "proj-current",
                "path": repo_dir.display().to_string(),
                "kit": { "version": "2.0.0" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [
                        {
                            "run": "run-fresh-1",
                            "origin": "card:f1",
                            "desired": "done",
                            "card_state": "PR_OPEN",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "requests": [],
                    "cards": [],
                    "prs": [
                        {
                            "run": "run-fresh-1",
                            "sha": fresh_sha,
                            "url": "https://example.invalid/pr/7",
                            "number": 7,
                            "merged": false
                        }
                    ],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "proj-current" },
                    "capacity": { "max_live_runs": 2, "counted": 0 }
                }
            }
        ]
    });
    fs::write(&board_file, board_json.to_string()).expect("write board");
    install_fake_af(&root.join("bin"), &data_dir, &state_root, &board_file, None);

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server over ts-era projection.db");
    let port = srv.port();

    wait_until_async(
        "stale ts projection overwritten and pruned",
        Duration::from_secs(5),
        || async {
            let (_, af_state) = http_req(port, Method::GET, "/api/af/state", None).await;
            let projects = af_state["projects"].as_array();
            projects.is_some_and(|p| {
                p.len() == 1 && p[0]["id"] == "proj-current" && p[0]["prs"][0]["sha"] == fresh_sha
            })
        },
    )
    .await;

    let (st, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "CurrentProj", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_proj}");
    let pid = created_proj["project"]["id"].as_str().expect("pid");

    let (st, qa_created) = http_req(
        port,
        Method::POST,
        "/api/qa/requests",
        Some(json!({
            "requestId": "req-ts-refresh-1",
            "projectId": pid,
            "afRun": "run-fresh-1",
            "suiteId": "p0-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "refreshed ts-era projection must not 409 pr_required: {qa_created}"
    );
    assert_eq!(qa_created["commitSha"], fresh_sha);
    srv.shutdown().await;

    fs::write(data_dir.join("projection.db"), b"corrupt-legacy-bytes").expect("corrupt db");
    fs::write(data_dir.join("projection.db-wal"), b"corrupt-wal").expect("corrupt wal");
    let srv2 = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server recovers corrupt projection.db when no publish credential");
    let port2 = srv2.port();
    wait_until_async(
        "corrupt projection.db rebuilt by live af",
        Duration::from_secs(5),
        || async {
            let (_, af_state) = http_req(port2, Method::GET, "/api/af/state", None).await;
            af_state["projects"]
                .as_array()
                .is_some_and(|p| p.len() == 1 && p[0]["id"] == "proj-current")
        },
    )
    .await;
    srv2.shutdown().await;
}

#[tokio::test]
async fn publish_credential_fails_closed_when_locked_af_fails_or_returns_incomplete_snapshot() {
    let guard = TempGuard::new("pubcred-fail-closed");
    let root = guard.path();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let data_vol = root.join("data-vol");
    let etc_dir = root.join("etc-secrets");
    let bin_dir = root.join("bin");
    for d in [
        &data_dir,
        &lock_dir,
        &state_root,
        &data_vol,
        &etc_dir,
        &bin_dir,
    ] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let cred_file =
        write_credential_file(&etc_dir.join("pub.token"), SYNTHETIC_PUBLISH_TOKEN, 0o400);
    let make_opts = || PublishCredentialOptions {
        file: Some(cred_file.clone()),
        data_volume_root: Some(data_vol.clone()),
        forbidden_roots: vec![],
        env_override: Some(BTreeMap::new()),
        ..PublishCredentialOptions::default()
    };

    let failing_af = bin_dir.join("af-fail");
    fs::write(&failing_af, "#!/bin/sh\necho 'boom' >&2\nexit 1\n").expect("write failing af");
    fs::set_permissions(&failing_af, fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": failing_af.display().to_string(), "version": "0.1.0" } })
            .to_string(),
    )
    .expect("write lock");

    let err_exit = match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(make_opts()),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!("startup must fail closed when locked af exits non-zero");
        }
        Err(err) => err,
    };
    let cred_err = err_exit
        .downcast_ref::<PublishCredentialError>()
        .unwrap_or_else(|| panic!("expected PublishCredentialError, got {err_exit}"));
    assert_eq!(cred_err.code, PublishCredentialErrorCode::Unreadable);

    let board_file = root.join("err-board.json");
    fs::write(
        &board_file,
        json!({
            "schema": "af-board/1",
            "state_root": state_root.display().to_string(),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "0.1.0" },
            "projects": [
                { "id": "proj-broken", "path": "/tmp/repo-broken", "error": "cannot read repo" }
            ]
        })
        .to_string(),
    )
    .expect("write error board");
    install_fake_af(&bin_dir, &data_dir, &state_root, &board_file, None);

    let err_incomplete = match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(make_opts()),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!("startup must fail closed when snapshot contains project error");
        }
        Err(err) => err,
    };
    let cred_err2 = err_incomplete
        .downcast_ref::<PublishCredentialError>()
        .unwrap_or_else(|| panic!("expected PublishCredentialError, got {err_incomplete}"));
    assert_eq!(cred_err2.code, PublishCredentialErrorCode::Unreadable);

    fs::write(data_dir.join("tools.lock.json"), b"{not-valid-json").expect("corrupt lock");
    let err_tampered = match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(make_opts()),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!("startup must fail closed when tools.lock.json is invalid");
        }
        Err(err) => err,
    };
    let cred_err3 = err_tampered
        .downcast_ref::<PublishCredentialError>()
        .unwrap_or_else(|| panic!("expected PublishCredentialError, got {err_tampered}"));
    assert_eq!(cred_err3.code, PublishCredentialErrorCode::Unreadable);
}

#[tokio::test]
async fn watch_loop_records_af_calls_jsonl_via_single_spawner() {
    let guard = TempGuard::new("watch-audit");
    let root = guard.path();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let bin_dir = root.join("bin");
    for d in [&data_dir, &lock_dir, &state_root, &bin_dir] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let board_file = root.join("board.json");
    fs::write(
        &board_file,
        json!({
            "schema": "af-board/1",
            "state_root": state_root.display().to_string(),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "0.1.0" },
            "projects": []
        })
        .to_string(),
    )
    .expect("write board");
    let watch_trigger = root.join("watch.trigger");
    fs::write(&watch_trigger, "{\"watch_seq\":1,\"type\":\"run.state\"}\n").expect("write trigger");
    install_fake_af(
        &bin_dir,
        &data_dir,
        &state_root,
        &board_file,
        Some(&watch_trigger),
    );

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    wait_until_async(
        "watch invocation recorded in af-calls.jsonl",
        Duration::from_secs(5),
        || async {
            let Ok(raw) = fs::read_to_string(data_dir.join("af-calls.jsonl")) else {
                return false;
            };
            raw.lines().filter(|l| !l.trim().is_empty()).any(|line| {
                serde_json::from_str::<Value>(line).is_ok_and(|v| {
                    v["kind"] == "read"
                        && v["human"] == false
                        && v["argv"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|x| x == "--watch"))
                })
            })
        },
    )
    .await;
    srv.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn publish_credential_fails_closed_when_only_cards_page_is_corrupt() {
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;

    let guard = TempGuard::new("cards-page-corrupt");
    let root = guard.path();
    let etc_dir = root.join("etc-afdesk");
    let data_vol = root.join("data-vol");
    let data_dir = data_vol.join("desk-home");
    let lock_dir = root.join("lock-home");
    let state_root = data_vol.join("af-state");
    let bin_dir = root.join("bin");
    let repo_dir = data_vol.join("repos").join("demo");
    let wt_dir = data_vol.join("repos").join("wt-1");
    for d in [
        &etc_dir,
        &data_dir,
        &lock_dir,
        &state_root,
        &bin_dir,
        &repo_dir,
        &wt_dir,
    ] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let cred_file = etc_dir.join("git-credential");
    fs::write(&cred_file, "ghp_SyntheticP1CardsCorruptToken0001\n").expect("write cred");
    fs::set_permissions(&cred_file, fs::Permissions::from_mode(0o400)).expect("chmod cred");

    let board_file = root.join("board.json");
    let cards: Vec<Value> = (0..40)
        .map(|i| {
            json!({
                "key": format!("card-{i:03}"),
                "origin": format!("issue:{i}"),
                "title": format!("Card title {i} {}", "x".repeat(120)),
                "provider": "claude",
                "host": "host-1",
                "request_id": format!("req-{i}"),
                "run": "run-1",
                "card_state": "WORKING"
            })
        })
        .collect();
    let board_json = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [
            {
                "id": "proj-1",
                "path": repo_dir.display().to_string(),
                "board": {
                    "runs": [
                        {
                            "run": "run-1",
                            "origin": "issue:1",
                            "card_state": "WORKING",
                            "desired": "run",
                            "worktree": wt_dir.display().to_string()
                        }
                    ],
                    "cards": cards,
                    "prs": []
                }
            }
        ]
    });
    fs::write(&board_file, board_json.to_string()).expect("write board");
    install_fake_af(&bin_dir, &data_dir, &state_root, &board_file, None);

    let writer = af_desk_db::ProjectionWriter::for_data_dir(&data_dir);
    let init_report = writer
        .apply_snapshot_value(&board_json)
        .expect("seed valid 4-table projection.db");
    assert!(init_report.is_complete());

    let db_path = data_dir.join("projection.db");
    let (page_size, cards_rootpage) = {
        let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open seeded db");
        let ps: i64 = conn
            .query_row("PRAGMA page_size;", [], |r| r.get(0))
            .expect("page_size");
        let rp: i64 = conn
            .query_row(
                "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'cards'",
                [],
                |r| r.get(0),
            )
            .expect("cards rootpage");
        (ps as usize, rp as usize)
    };
    assert!(
        cards_rootpage > 1,
        "cards rootpage must be separate from page 1"
    );

    let mut raw = fs::read(&db_path).expect("read db bytes");
    let start = (cards_rootpage - 1) * page_size;
    let end = start + page_size;
    assert!(end <= raw.len(), "cards page must be within db file");
    for byte in &mut raw[start..end] {
        *byte = 0xFF;
    }
    fs::write(&db_path, &raw).expect("write cards-corrupted db");

    {
        let verify_conn = af_desk_db::rusqlite::Connection::open_with_flags(
            &db_path,
            af_desk_db::rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open cards-corrupted db read-only");
        let proj_count: i64 = verify_conn
            .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
            .expect("projects table must still be readable");
        let run_count: i64 = verify_conn
            .query_row("SELECT count(*) FROM runs", [], |r| r.get(0))
            .expect("runs table must still be readable");
        assert_eq!(proj_count, 1);
        assert_eq!(run_count, 1);
        let qc: String = verify_conn
            .query_row("PRAGMA quick_check(1);", [], |r| r.get(0))
            .unwrap_or_else(|e| e.to_string());
        assert_ne!(
            qc, "ok",
            "precondition: quick_check must detect cards page corruption"
        );
    }

    let opts = PublishCredentialOptions {
        file: Some(cred_file),
        data_volume_root: Some(data_vol),
        env_override: Some(BTreeMap::new()),
        ..PublishCredentialOptions::default()
    };
    let err = match spawn_server_with_publish_credential(
        test_config(&data_dir, &lock_dir),
        None,
        Some(opts),
    )
    .await
    {
        Ok(srv) => {
            srv.shutdown().await;
            panic!(
                "publish_credential startup must fail closed without rebuilding when cards page of projection.db is corrupt"
            );
        }
        Err(err) => err,
    };
    let cred_err = err
        .downcast_ref::<PublishCredentialError>()
        .unwrap_or_else(|| panic!("expected PublishCredentialError, got {err}"));
    assert_eq!(cred_err.code, PublishCredentialErrorCode::Unreadable);
    assert_eq!(
        fs::read(&db_path).expect("read db after refusal"),
        raw,
        "corrupt projection.db must not be overwritten or rebuilt during fail-closed startup"
    );
}

#[tokio::test]
async fn post_af_cost_does_not_trigger_projector_refresh() {
    let root = TempGuard::new("af-cost-no-refresh");
    let data_dir = root.path().join("data");
    let lock_dir = root.path().join("lock");
    let bin_dir = root.path().join("bin");
    let state_root = root.path().join("state-root");
    let repo_dir = root.path().join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir repo");

    let board_file = root.path().join("board.json");
    let board_doc = json!({
        "schema": "af-board/1",
        "global": {},
        "self": { "version": "2.6.0" },
        "projects": [{
            "project": { "id": "proj-cost", "root": repo_dir.display().to_string(), "state_root": state_root.display().to_string() },
            "runs": [],
            "cards": [],
            "prs": []
        }]
    });
    fs::write(&board_file, board_doc.to_string()).expect("write board");
    install_fake_af(&bin_dir, &data_dir, &state_root, &board_file, None);

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server with projector");
    let calls_path = data_dir.join("af-calls.jsonl");
    let count_board_calls = || -> usize {
        fs::read_to_string(&calls_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| {
                v["argv"]
                    .as_array()
                    .is_some_and(|a| a.contains(&json!("--board")))
            })
            .count()
    };

    wait_until_async(
        "initial projector board sync",
        Duration::from_secs(5),
        || async { count_board_calls() >= 1 },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let board_before = count_board_calls();

    let (st, res) = http_req(
        srv.port(),
        Method::POST,
        "/api/af/cost",
        Some(json!({
            "project": repo_dir.display().to_string(),
            "run": "run-cost-e2e-700"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{res}");
    assert_eq!(res["code"], 0, "{res}");

    tokio::time::sleep(Duration::from_millis(400)).await;
    let board_after = count_board_calls();
    assert_eq!(
        board_after, board_before,
        "read-only POST /api/af/cost must not trigger AfProjector notify_refresh()"
    );

    let cost_logged = fs::read_to_string(&calls_path)
        .expect("af-calls.jsonl")
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|v| {
            v["kind"] == "read"
                && v["human"] == false
                && v["argv"] == json!(["cost", "--run", "run-cost-e2e-700", "--by", "task"])
        });
    assert!(
        cost_logged,
        "af-calls.jsonl must log read-only af cost call"
    );
    srv.shutdown().await;
}

#[tokio::test]
async fn af_act_board_revalidation_and_computed_inbox_e2e() {
    let guard = TempGuard::new("af-act-e2e");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let repo_dir = root.join("act-repo");
    for d in [&data_dir, &lock_dir, &state_root, &repo_dir] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let approve_argv = json!(["continue", "--run", "run-act-e2e", "--approve", "tok-e2e"]);
    let approve_action = json!({
        "op": "approve",
        "label": "Approve E2E",
        "approval_id": "tok-e2e",
        "question": "Approve this run",
        "argv": approve_argv
    });
    let approve_key =
        af_desk_server::features::af_cli::attach_inbox::af_action_key(&approve_action)
            .expect("action key");

    let decide_choice_argv = json!([
        "decision",
        "answer",
        "--worktree",
        "int-run-act-e2e",
        "--run",
        "run-act-e2e",
        "--option",
        "1",
        "--if-unanswered",
        "--",
        "dec-e2e-1"
    ]);
    let decide_choice = json!({
        "label": "Safe path",
        "argv": decide_choice_argv
    });
    let decide_choice_key =
        af_desk_server::features::af_cli::attach_inbox::af_action_choice_key(&decide_choice)
            .expect("choice key");
    let decide_action = json!({
        "op": "decide",
        "label": "Choose rollout",
        "decision": "dec-e2e-1",
        "question": "Which rollout?",
        "choices": [decide_choice]
    });
    let decide_key = af_desk_server::features::af_cli::attach_inbox::af_action_key(&decide_action)
        .expect("decide key");

    let board_file = root.join("board.json");
    let board_json = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [{
            "id": "proj-act-e2e",
            "path": repo_dir.display().to_string(),
            "kit": { "version": "2.0.0-alpha.2" },
            "board": {
                "schema": "af-board/1",
                "runs": [{
                    "run": "run-act-e2e",
                    "origin": "card:act-1",
                    "desired": "live",
                    "card_state": "NEEDS_YOU",
                    "actions": [approve_action, decide_action]
                }],
                "requests": [],
                "cards": [{
                    "key": "act-1",
                    "origin": "card:act-1",
                    "title": "Act Card",
                    "provider": "claude",
                    "host": "host-1",
                    "request_id": "req-act-1",
                    "run": "run-act-e2e",
                    "card_state": "NEEDS_YOU"
                }],
                "prs": [],
                "roles": [],
                "scope": null,
                "control": { "hold": null },
                "project": { "id": "proj-act-e2e" },
                "capacity": { "max_live_runs": 2, "counted": 1 }
            }
        }]
    });
    fs::write(&board_file, board_json.to_string()).expect("write board");
    install_fake_af(&root.join("bin"), &data_dir, &state_root, &board_file, None);

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    wait_until_async(
        "computed af approval inbox item appears from live projection",
        Duration::from_secs(5),
        || async {
            let (st, inbox) = http_req(port, Method::GET, "/api/inbox", None).await;
            st == StatusCode::OK
                && inbox.as_array().is_some_and(|items| {
                    items
                        .iter()
                        .any(|i| i["id"] == "af:proj-act-e2e:act-1:approval:0")
                })
        },
    )
    .await;

    let (st, stale) = http_req(
        port,
        Method::POST,
        "/api/af/act",
        Some(json!({
            "project": "proj-act-e2e",
            "run": "run-act-e2e",
            "op": "approve",
            "index": 0,
            "action_key": "stale-key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "action_unavailable");

    let (st, ok_act) = http_req(
        port,
        Method::POST,
        "/api/af/act",
        Some(json!({
            "project": "proj-act-e2e",
            "run": "run-act-e2e",
            "op": "approve",
            "index": 0,
            "action_key": approve_key
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_act}");

    let (st, ok_decide) = http_req(
        port,
        Method::POST,
        "/api/af/act",
        Some(json!({
            "project": "proj-act-e2e",
            "run": "run-act-e2e",
            "op": "decide",
            "index": 1,
            "action_key": decide_key,
            "choice": "Safe path",
            "choice_key": decide_choice_key
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_decide}");

    let calls = fs::read_to_string(data_dir.join("af-calls.jsonl")).expect("af-calls.jsonl");
    let count_writes = |raw: &str| {
        raw.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| v["kind"] == "write")
            .count()
    };
    let matched_approve = calls
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|v| v["kind"] == "write" && v["human"] == true && v["argv"] == approve_argv);
    assert!(
        matched_approve,
        "af-calls.jsonl must log original approve argv with human:true"
    );
    let matched_decide = calls
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|v| v["kind"] == "write" && v["human"] == true && v["argv"] == decide_choice_argv);
    assert!(
        matched_decide,
        "af-calls.jsonl must log original decide argv with human:true"
    );
    let writes_after_ok = count_writes(&calls);

    fs::remove_file(&board_file).expect("break live board refresh");
    let (st, refresh_fail_resp) = http_req(
        port,
        Method::POST,
        "/api/af/act",
        Some(json!({
            "project": "proj-act-e2e",
            "run": "run-act-e2e",
            "op": "approve",
            "index": 0,
            "action_key": approve_key
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refresh_fail_resp}");
    assert_eq!(refresh_fail_resp["error"]["code"], "action_unavailable");

    let revoked_board = json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [{
            "id": "proj-act-e2e",
            "path": repo_dir.display().to_string(),
            "kit": { "version": "2.0.0-alpha.2" },
            "board": {
                "schema": "af-board/1",
                "runs": [{
                    "run": "run-act-e2e",
                    "origin": "card:act-1",
                    "desired": "live",
                    "card_state": "NEEDS_YOU",
                    "actions": [approve_action]
                }],
                "requests": [],
                "cards": [{
                    "key": "act-1",
                    "origin": "card:act-1",
                    "title": "Act Card",
                    "provider": "claude",
                    "host": "host-1",
                    "request_id": "req-act-1",
                    "run": "run-act-e2e",
                    "card_state": "WORKING"
                }],
                "prs": [],
                "roles": [],
                "scope": null,
                "control": { "hold": null },
                "project": { "id": "proj-act-e2e" },
                "capacity": { "max_live_runs": 2, "counted": 1 }
            }
        }]
    });
    fs::write(&board_file, revoked_board.to_string()).expect("write revoked board");
    let (st, revoked_resp) = http_req(
        port,
        Method::POST,
        "/api/af/act",
        Some(json!({
            "project": "proj-act-e2e",
            "run": "run-act-e2e",
            "op": "approve",
            "index": 0,
            "action_key": approve_key
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{revoked_resp}");
    assert_eq!(revoked_resp["error"]["code"], "action_unavailable");

    let calls_after = fs::read_to_string(data_dir.join("af-calls.jsonl")).expect("af-calls.jsonl");
    assert_eq!(
        count_writes(&calls_after),
        writes_after_ok,
        "revoked live card and failed live refresh must produce 0 write CLI calls"
    );
    srv.shutdown().await;
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

type InboxWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn inbox_frame(ws: &mut InboxWs, want: impl Fn(&[&str]) -> bool) -> Value {
    use futures_util::StreamExt;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let msg = ws.next().await.expect("ws open").expect("ws message");
            let tokio_tungstenite::tungstenite::Message::Text(text) = msg else {
                continue;
            };
            let frame: Value = serde_json::from_str(text.as_str()).expect("frame json");
            if frame["type"] != "inbox" {
                continue;
            }
            let ids: Vec<&str> = frame["items"]
                .as_array()
                .expect("items")
                .iter()
                .filter_map(|item| item["id"].as_str())
                .collect();
            if want(&ids) {
                return frame;
            }
        }
    })
    .await
    .expect("inbox frame before timeout")
}

fn conflict_board(state_root: &Path, repo: &Path, runs: &[(&str, &Path, &str)]) -> String {
    json!({
        "schema": "af-board/1",
        "state_root": state_root.display().to_string(),
        "global": { "hold": null, "roles": [] },
        "self": { "version": "0.1.0" },
        "projects": [{
            "id": "proj-conflict",
            "path": repo.display().to_string(),
            "kit": { "version": "2.0.0-alpha.2" },
            "board": {
                "schema": "af-board/1",
                "runs": runs.iter().map(|(run, worktree, state)| json!({
                    "run": run,
                    "origin": format!("card:{run}"),
                    "desired": "live",
                    "card_state": state,
                    "provider": "never-seen-cli",
                    "worktree": worktree.display().to_string()
                })).collect::<Vec<_>>(),
                "requests": [],
                "cards": runs.iter().map(|(run, _, state)| json!({
                    "key": format!("card:{run}"),
                    "origin": format!("card:{run}"),
                    "title": run,
                    "provider": "never-seen-cli",
                    "host": "another-host",
                    "request_id": format!("req-{run}"),
                    "run": run,
                    "card_state": state
                })).collect::<Vec<_>>(),
                "prs": [],
                "roles": [],
                "scope": null,
                "control": { "hold": null },
                "project": { "id": "proj-conflict" },
                "capacity": { "max_live_runs": 2, "counted": 2 }
            }
        }]
    })
    .to_string()
}

#[tokio::test]
async fn two_runs_changing_one_file_reach_the_inbox_with_class_b_off_and_leave_after_merge() {
    let guard = TempGuard::new("conflict-inbox");
    let root = guard.path().to_path_buf();
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let state_root = root.join("state");
    let repo = root.join("repo");
    for d in [&data_dir, &lock_dir, &state_root, &repo] {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::write(repo.join("shared.txt"), "base\n").expect("write shared");
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.name", "Test"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "init"]);
    let worktrees = ["run-a", "run-b"].map(|run| {
        let path = root.join(run);
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &format!("int-{run}"),
                &path.display().to_string(),
            ],
        );
        fs::write(path.join("shared.txt"), format!("{run}\n")).expect("edit shared");
        path
    });

    let board_file = root.join("board.json");
    fs::write(
        &board_file,
        conflict_board(&state_root, &repo, &[("run-a", &worktrees[0], "WORKING")]),
    )
    .expect("write board");
    install_fake_af(&root.join("bin"), &data_dir, &state_root, &board_file, None);

    let srv = spawn_server_with_attach_and_projection_poll(
        test_config(&data_dir, &lock_dir),
        None,
        Some(AfAttachConfig {
            class_b_off_override: Some(true),
            ..AfAttachConfig::default()
        }),
        Duration::from_millis(50),
    )
    .await
    .expect("spawn server");
    let port = srv.port();
    let (st, ticket) = http_req(port, Method::POST, "/api/auth/ws-ticket", Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{ticket}");
    let ticket = ticket["ticket"].as_str().expect("ticket");
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws?ticket={ticket}"))
            .await
            .expect("ws connect");

    let id_a = "af:proj-conflict:card:run-a:conflict";
    let id_b = "af:proj-conflict:card:run-b:conflict";
    fs::write(
        &board_file,
        conflict_board(
            &state_root,
            &repo,
            &[
                ("run-a", &worktrees[0], "WORKING"),
                ("run-b", &worktrees[1], "WORKING"),
            ],
        ),
    )
    .expect("write board with two runs");
    let frame = inbox_frame(&mut ws, |ids| ids.contains(&id_a) && ids.contains(&id_b)).await;
    assert!(frame["afInboxVersion"]["revision"].is_u64(), "{frame}");

    let (st, listed) = http_req(
        port,
        Method::GET,
        "/api/inbox?projectId=proj-conflict",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let conflicts: Vec<&Value> = listed
        .as_array()
        .expect("inbox list")
        .iter()
        .filter(|item| item["kind"] == "conflict")
        .collect();
    assert_eq!(conflicts.len(), 2, "{listed}");
    assert_eq!(conflicts[0]["id"], id_a);
    assert_eq!(conflicts[0]["notify"], "needs_you");
    assert_eq!(
        conflicts[0]["resolution"]["af"],
        json!({
            "project": "proj-conflict",
            "cardKey": "card:run-a",
            "run": "run-a",
            "overlappingRuns": ["run-b"],
            "overlappingPaths": ["shared.txt"]
        })
    );

    let (_, other) = http_req(port, Method::GET, "/api/inbox?projectId=proj-other", None).await;
    assert_eq!(other, json!([]));

    let (st, refused) = http_req(
        port,
        Method::POST,
        &format!("/api/inbox/{id_a}/resolve"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "af_inbox_read_only");
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("overlapping paths")),
        "{refused}"
    );

    let writes = fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|call| call["kind"] == "write")
        .count();
    assert_eq!(writes, 0, "a conflict must not change any run");
    for (run, worktree) in ["run-a", "run-b"].iter().zip(&worktrees) {
        assert_eq!(
            fs::read_to_string(worktree.join("shared.txt")).expect("read shared"),
            format!("{run}\n")
        );
    }

    fs::write(
        &board_file,
        conflict_board(
            &state_root,
            &repo,
            &[
                ("run-a", &worktrees[0], "WORKING"),
                ("run-b", &worktrees[1], "MERGED"),
            ],
        ),
    )
    .expect("write merged board");
    inbox_frame(&mut ws, |ids| !ids.contains(&id_a) && !ids.contains(&id_b)).await;
    let (_, after) = http_req(port, Method::GET, "/api/inbox", None).await;
    assert!(
        after
            .as_array()
            .expect("inbox list")
            .iter()
            .all(|item| item["kind"] != "conflict"),
        "{after}"
    );
    srv.shutdown().await;
}
