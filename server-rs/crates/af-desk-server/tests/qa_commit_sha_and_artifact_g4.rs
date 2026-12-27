#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "g22-g74-server-e2e-token-0123456789abcdef0123456789abcdef";
const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\x0bIDATx\x9cc`\x00\x02\x00\x00\x05\x00\x01\r\n-\xb4\x00\x00\x00\x00IEND\xaeB`\x82";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

async fn send_raw_with_headers(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect server");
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
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(ct) = content_type {
        builder = builder.header("content-type", ct);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(body)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, headers, raw)
}

async fn send_raw(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Vec<u8>) {
    let (status, _, raw) =
        send_raw_with_headers(port, method, path, bearer, content_type, body).await;
    (status, raw)
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let (ct, bytes) = match body {
        Some(v) => (
            Some("application/json"),
            serde_json::to_vec(v).expect("encode json"),
        ),
        None => (None, Vec::new()),
    };
    let (status, raw) = send_raw(port, method, path, bearer, ct, bytes).await;
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test]
async fn real_server_rejects_invalid_commit_sha_and_serves_qa_artifact_bytes() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-qa-g22-g74-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let fake_home = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let _tmp_guard = TempDirGuard(root.clone());

    run_git(&repo_dir, &["init", "-b", "main"]);
    run_git(&repo_dir, &["config", "user.name", "QA Verifier"]);
    run_git(&repo_dir, &["config", "user.email", "qa@example.com"]);
    fs::write(repo_dir.join("app.txt"), "hello qa\n").expect("write app.txt");
    run_git(&repo_dir, &["add", "."]);
    run_git(&repo_dir, &["commit", "-m", "initial commit"]);
    let head_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    assert_eq!(head_sha.len(), 40);

    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = af_desk_server::git_env::command_std_without_git_env(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
        ])
        .env("AFDESK_TOKEN", TEST_TOKEN)
        .env("AFDESK_HOME", &root)
        .env("AF_DESK_HOME", &root)
        .env("HOME", &fake_home)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let _srv_guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let n = reader.read_line(&mut ready_line).expect("read ready");
    assert!(n > 0, "server exited before ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready");
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "name": "QaG22Proj", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create project: {proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    for bad_payload in [
        json!({ "requestId": "bad-zero-7", "projectId": pid, "afRun": "run-bad-3", "commitSha": "0000000", "requiredPlatforms": ["android"] }),
        json!({ "requestId": "bad-zero-40", "projectId": pid, "afRun": "run-bad-4", "commitSha": "0".repeat(40), "requiredPlatforms": ["android"] }),
        json!({ "requestId": "bad-nonhex", "projectId": pid, "afRun": "run-bad-5", "commitSha": "not-a-git-sha", "requiredPlatforms": ["android"] }),
        json!({ "requestId": "bad-flag", "projectId": pid, "afRun": "run-bad-6", "commitSha": "--verify", "requiredPlatforms": ["android"] }),
        json!({ "requestId": "bad-type", "projectId": pid, "afRun": "run-bad-7", "commitSha": 1234567, "requiredPlatforms": ["android"] }),
    ] {
        let (st, err_body) = send_json(
            port,
            "POST",
            "/api/qa/requests",
            Some(TEST_TOKEN),
            Some(&bad_payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_payload}: {err_body}"
        );
        assert_eq!(err_body["error"]["code"], "invalid_request");
    }

    let (st, list_empty) = send_json(port, "GET", "/api/qa/requests", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        list_empty["requests"]
            .as_array()
            .expect("requests array")
            .is_empty(),
        "invalid commitSha requests must not persist"
    );

    let (st, created) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-real-sha",
            "projectId": pid,
            "afRun": "run-real-1",
            "commitSha": head_sha.to_ascii_uppercase(),
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create real sha: {created}");
    assert_eq!(created["commitSha"], head_sha);
    assert_ne!(created["commitSha"], "0000000");

    let (st, _) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-real-sha/approve",
        Some(TEST_TOKEN),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, pair_code) = send_json(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({
            "scope": "qa:node",
            "nodeId": "node-g74-1",
            "projectIds": [pid],
            "platforms": ["android"],
            "allowLoopback": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair code: {pair_code}");
    let code = pair_code["code"].as_str().expect("code");
    let (st, exchanged) = send_json(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": "G74Node",
            "scope": "qa:node"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "exchange: {exchanged}");
    let node_token = exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string();

    let (st, claimed) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&node_token),
        Some(&json!({ "platforms": ["android"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "claim: {claimed}");
    assert_eq!(claimed["job"]["requestId"], "req-real-sha");

    let summary_bytes = br#"{"status":"PASS","smoke":true}"#.to_vec();
    let (st, put_summary) = send_raw(
        port,
        "PUT",
        "/api/qa-node/jobs/req-real-sha/android/1/artifacts/summary.json",
        Some(&node_token),
        Some("application/json"),
        summary_bytes.clone(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "put summary: {}",
        String::from_utf8_lossy(&put_summary)
    );

    let (st, put_png) = send_raw(
        port,
        "PUT",
        "/api/qa-node/jobs/req-real-sha/android/1/artifacts/launch.png",
        Some(&node_token),
        Some("image/png"),
        VALID_PNG.to_vec(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "put png: {}",
        String::from_utf8_lossy(&put_png)
    );

    let (st, summary_headers, got_summary) = send_raw_with_headers(
        port,
        "GET",
        "/api/qa/requests/req-real-sha/jobs/android/1/artifacts/summary.json",
        Some(TEST_TOKEN),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        summary_headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(
        summary_headers
            .get("x-content-sha256")
            .and_then(|v| v.to_str().ok()),
        Some(af_desk_db::write::sha256_lower_hex(&summary_bytes).as_str())
    );
    assert_eq!(got_summary, summary_bytes);

    let (st, png_headers, got_png) = send_raw_with_headers(
        port,
        "GET",
        "/api/qa/requests/req-real-sha/jobs/android/1/artifacts/launch.png",
        Some(TEST_TOKEN),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        png_headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        png_headers
            .get("x-content-sha256")
            .and_then(|v| v.to_str().ok()),
        Some(af_desk_db::write::sha256_lower_hex(VALID_PNG).as_str())
    );
    assert_eq!(got_png, VALID_PNG);
}

async fn pair_mobile_token(
    port: u16,
    scope: &str,
    device_name: &str,
    project_ids: &[&str],
) -> String {
    let mut pair_body = json!({
        "scope": scope,
        "allowLoopback": true
    });
    if !project_ids.is_empty() {
        pair_body["projectIds"] = json!(project_ids);
    }
    let (st, pair_code) = send_json(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&pair_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair mobile ({scope}): {pair_code}");
    let code = pair_code["code"].as_str().expect("pair code");
    let (st, exchanged) = send_json(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": device_name,
            "scope": scope
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "exchange mobile ({scope}): {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("mobile sessionToken")
        .to_string()
}

fn seed_projection_for_qa(data_dir: &Path, proj_id: &str, repo_dir: &Path, pr_sha: &str) {
    let db_path = data_dir.join("projection.db");
    let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open projection.db");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS runs (project TEXT NOT NULL, run TEXT NOT NULL, PRIMARY KEY (project, run));
         CREATE TABLE IF NOT EXISTS cards (project TEXT NOT NULL, key TEXT NOT NULL, PRIMARY KEY (project, key));
         CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )
    .expect("init projection schema");
    conn.execute(
        "INSERT OR REPLACE INTO projects (id, path) VALUES (?1, ?2)",
        af_desk_db::rusqlite::params![proj_id, repo_dir.display().to_string()],
    )
    .expect("insert project");
    let board = json!({
        "prs": [
            { "run": "run-with-pr", "sha": pr_sha }
        ]
    });
    conn.execute(
        "INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)",
        af_desk_db::rusqlite::params![format!("project_board:{proj_id}"), board.to_string()],
    )
    .expect("insert board");
}

#[tokio::test]
async fn real_server_resolves_commit_sha_from_repo_and_enforces_errors_and_mobile_scope() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-qa-3220-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let fake_home = root.join("home");
    let git_repo = root.join("git-repo");
    let secret_repo = root.join("secret-repo");
    let plain_dir = root.join("plain-dir");
    let unborn_repo = root.join("unborn-repo");
    let missing_dir = root.join("will-delete");
    let archived_repo = root.join("archived-repo");
    let tracked_repo = root.join("tracked-repo");
    let outer_repo = root.join("outer-repo");
    let outer_plain_sub = outer_repo.join("plain-subdir");
    for d in [
        &data_dir,
        &lock_home,
        &fake_home,
        &git_repo,
        &secret_repo,
        &plain_dir,
        &unborn_repo,
        &missing_dir,
        &archived_repo,
        &tracked_repo,
        &outer_repo,
        &outer_plain_sub,
    ] {
        fs::create_dir_all(d).expect("mkdir");
    }
    let _tmp_guard = TempDirGuard(root.clone());

    let init_commit = |dir: &Path, msg: &str| -> String {
        run_git(dir, &["init", "-b", "main"]);
        run_git(dir, &["config", "user.name", "QA 3220"]);
        run_git(dir, &["config", "user.email", "qa3220@example.com"]);
        fs::write(dir.join("file.txt"), format!("{msg}\n")).expect("write file");
        run_git(dir, &["add", "."]);
        run_git(dir, &["commit", "-m", msg]);
        run_git(dir, &["rev-parse", "HEAD"])
    };
    let head_sha = init_commit(&git_repo, "main head");
    fs::write(git_repo.join("uncommitted.txt"), "dirty\n").expect("dirty file");
    let _secret_sha = init_commit(&secret_repo, "secret head");
    let _archived_sha = init_commit(&archived_repo, "archived head");
    let _tracked_head_sha = init_commit(&tracked_repo, "tracked git head");
    let _outer_head_sha = init_commit(&outer_repo, "outer head");
    run_git(&unborn_repo, &["init", "-b", "main"]);

    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = af_desk_server::git_env::command_std_without_git_env(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
        ])
        .env("AFDESK_TOKEN", TEST_TOKEN)
        .env("AFDESK_HOME", &root)
        .env("AF_DESK_HOME", &root)
        .env("HOME", &fake_home)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("GIT_DIR", "/nonexistent-git-dir")
        .env("GIT_WORK_TREE", "/nonexistent-git-work-tree")
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let _srv_guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    assert!(reader.read_line(&mut ready_line).expect("read ready") > 0);
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready");
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let create_project = async |name: &str, dir: &Path| -> String {
        let (st, proj) = send_json(
            port,
            "POST",
            "/api/projects",
            Some(TEST_TOKEN),
            Some(&json!({ "name": name, "path": dir.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create {name}: {proj}");
        proj["project"]["id"].as_str().expect("pid").to_string()
    };

    let pid_git = create_project("GitProj3220", &git_repo).await;
    let pid_secret = create_project("SecretProj3220", &secret_repo).await;
    let pid_plain = create_project("PlainProj3220", &plain_dir).await;
    let pid_unborn = create_project("UnbornProj3220", &unborn_repo).await;
    let pid_missing = create_project("MissingProj3220", &missing_dir).await;
    let pid_archived = create_project("ArchivedProj3220", &archived_repo).await;
    let pid_tracked = create_project("TrackedProj3220", &tracked_repo).await;
    let pid_outer_sub = create_project("OuterSubProj3220", &outer_plain_sub).await;

    fs::remove_dir_all(&missing_dir).expect("remove missing_dir");
    let (st, archived_res) = send_json(
        port,
        "DELETE",
        &format!("/api/projects/{pid_archived}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "archive project: {archived_res}");

    for (req_id, run_id, payload) in [
        (
            "req-omit-sha",
            "run-omit",
            json!({ "requestId": "req-omit-sha", "projectId": pid_git, "afRun": "run-omit", "requiredPlatforms": ["android"] }),
        ),
        (
            "req-null-sha",
            "run-null",
            json!({ "requestId": "req-null-sha", "projectId": pid_git, "afRun": "run-null", "commitSha": Value::Null, "requiredPlatforms": ["android"] }),
        ),
        (
            "req-empty-sha",
            "run-empty",
            json!({ "requestId": "req-empty-sha", "projectId": pid_git, "afRun": "run-empty", "commitSha": "", "requiredPlatforms": ["android"] }),
        ),
        (
            "req-ws-sha",
            "run-ws",
            json!({ "requestId": "req-ws-sha", "projectId": pid_git, "afRun": "run-ws", "commitSha": "   ", "requiredPlatforms": ["android"] }),
        ),
    ] {
        let (st, created) = send_json(
            port,
            "POST",
            "/api/qa/requests",
            Some(TEST_TOKEN),
            Some(&payload),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{req_id} ({run_id}): {created}");
        assert_eq!(created["commitSha"], head_sha, "{req_id}");
    }

    for (label, project_id, expected_status, expected_code) in [
        (
            "non-git",
            pid_plain.as_str(),
            StatusCode::CONFLICT,
            "commit_sha_unavailable",
        ),
        (
            "outer-subdir",
            pid_outer_sub.as_str(),
            StatusCode::CONFLICT,
            "commit_sha_unavailable",
        ),
        (
            "unborn-head",
            pid_unborn.as_str(),
            StatusCode::CONFLICT,
            "commit_sha_unavailable",
        ),
        (
            "missing-dir",
            pid_missing.as_str(),
            StatusCode::CONFLICT,
            "commit_sha_unavailable",
        ),
        (
            "archived",
            pid_archived.as_str(),
            StatusCode::CONFLICT,
            "project_archived",
        ),
        (
            "unknown",
            "proj-does-not-exist",
            StatusCode::NOT_FOUND,
            "project_not_found",
        ),
    ] {
        let (st, err) = send_json(
            port,
            "POST",
            "/api/qa/requests",
            Some(TEST_TOKEN),
            Some(&json!({
                "requestId": format!("req-fail-{label}"),
                "projectId": project_id,
                "afRun": format!("run-fail-{label}"),
                "commitSha": "",
                "requiredPlatforms": ["android"]
            })),
        )
        .await;
        assert_eq!(st, expected_status, "{label}: {err}");
        assert_eq!(err["error"]["code"], expected_code, "{label}: {err}");
        let msg = err["error"]["message"].as_str().unwrap_or("");
        assert!(!msg.is_empty(), "{label}: missing message");
        assert!(
            !msg.contains(&root.display().to_string()),
            "{label}: message must not expose server absolute path: {msg}"
        );
    }

    let mobile_std = pair_mobile_token(
        port,
        "mobile:standard",
        "PhoneStd3220",
        &[pid_git.as_str(), pid_plain.as_str()],
    )
    .await;
    let mobile_ro = pair_mobile_token(port, "mobile:readonly", "PhoneRo3220", &[]).await;

    let (st, mobile_created) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&mobile_std),
        Some(&json!({
            "requestId": "req-mobile-git",
            "projectId": pid_git,
            "afRun": "run-mobile-git",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "mobile allowed git: {mobile_created}"
    );
    assert_eq!(mobile_created["commitSha"], head_sha);

    let (st, mobile_plain_err) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&mobile_std),
        Some(&json!({
            "requestId": "req-mobile-plain",
            "projectId": pid_plain,
            "afRun": "run-mobile-plain",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "mobile allowed non-git: {mobile_plain_err}"
    );
    assert_eq!(mobile_plain_err["error"]["code"], "commit_sha_unavailable");

    let (st_secret, secret_err) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&mobile_std),
        Some(&json!({
            "requestId": "req-mobile-secret",
            "projectId": pid_secret,
            "afRun": "run-mobile-secret",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    let (st_unknown, unknown_err) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&mobile_std),
        Some(&json!({
            "requestId": "req-mobile-unknown",
            "projectId": "proj-unknown-3220",
            "afRun": "run-mobile-unknown",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st_secret, StatusCode::FORBIDDEN, "{secret_err}");
    assert_eq!(st_unknown, StatusCode::FORBIDDEN, "{unknown_err}");
    assert_eq!(secret_err, unknown_err);

    let (st_ro, ro_err) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&mobile_ro),
        Some(&json!({
            "requestId": "req-mobile-ro",
            "projectId": pid_git,
            "afRun": "run-mobile-ro",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st_ro, StatusCode::FORBIDDEN, "mobile readonly: {ro_err}");

    let (st, list_body) = send_json(port, "GET", "/api/qa/requests", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    let listed = list_body["requests"].as_array().expect("requests array");
    assert_eq!(
        listed.len(),
        5,
        "only valid resolved requests must persist: {list_body}"
    );

    let proj_pr_sha = "11223344556677889900aabbccddeeff00112233";
    seed_projection_for_qa(&data_dir, "af-tracked-3220", &tracked_repo, proj_pr_sha);

    let (st, tracked_empty_ok) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-tracked-empty",
            "projectId": pid_tracked,
            "afRun": "run-with-pr",
            "commitSha": "",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "tracked empty commitSha: {tracked_empty_ok}"
    );
    assert_eq!(tracked_empty_ok["commitSha"], proj_pr_sha);

    let (st, tracked_no_pr) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-tracked-nopr",
            "projectId": pid_tracked,
            "afRun": "run-without-pr",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "tracked no-pr must not fall back to git HEAD: {tracked_no_pr}"
    );
    assert_eq!(tracked_no_pr["error"]["code"], "pr_required");

    fs::write(data_dir.join("projection.db"), b"corrupt-projection-bytes")
        .expect("corrupt projection.db");
    let (st, corrupt_proj_err) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(TEST_TOKEN),
        Some(&json!({
            "requestId": "req-corrupt-proj-omit",
            "projectId": pid_tracked,
            "afRun": "run-corrupt-omit",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::INTERNAL_SERVER_ERROR,
        "corrupt projection.db with omitted commitSha must fail closed 500: {corrupt_proj_err}"
    );
}
