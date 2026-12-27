#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::test_support::migrations_dir;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "workbench-git-ahead-behind-turns-token-0123456789";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-wb-g36-g37-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_git_sync(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} in {} failed: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn configure_git_identity(dir: &Path) {
    run_git_sync(dir, &["config", "user.email", "test@example.invalid"]);
    run_git_sync(dir, &["config", "user.name", "Test User"]);
}

async fn start_test_server(root: &Path) -> RunningServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let cfg = Config {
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
        version: "0.7.10-test".to_string(),
        instance_id: "wb-g36-g37-test".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server(cfg, None).await.expect("spawn server")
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
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let val = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, val)
}

fn record_completed_turn(db: &DeskDb, session_id: &str, evidence: Option<&Value>) -> String {
    let turn = db
        .append_session_turn_message(
            session_id,
            "messages",
            &json!({"text": "Inspect repo"}),
            TurnOrigin::Host,
        )
        .expect("create turn");
    let turn_id = turn["turnId"].as_str().expect("turn id").to_string();
    let thread_id = turn["threadId"].as_str().expect("thread id");
    db.complete_session_turn(
        session_id,
        thread_id,
        &turn_id,
        "Done",
        None,
        evidence.cloned(),
    )
    .expect("complete turn");
    turn_id
}

#[tokio::test]
async fn workbench_git_status_preserves_ahead_behind_across_diverged_commit_and_push() {
    let root = unique_temp_dir("ahead-behind");
    let upstream = root.join("upstream.git");
    let seed = root.join("seed");
    let other = root.join("other");
    let work = root.join("work");

    fs::create_dir_all(&upstream).expect("mkdir upstream");
    run_git_sync(&upstream, &["init", "--bare"]);

    run_git_sync(
        &root,
        &["clone", upstream.to_str().expect("upstream"), "seed"],
    );
    configure_git_identity(&seed);
    run_git_sync(&seed, &["checkout", "-b", "main"]);
    fs::write(seed.join("README.md"), "base\n").expect("write readme");
    run_git_sync(&seed, &["add", "-A"]);
    run_git_sync(&seed, &["commit", "-m", "initial"]);
    run_git_sync(&seed, &["push", "-u", "origin", "main"]);
    run_git_sync(&upstream, &["symbolic-ref", "HEAD", "refs/heads/main"]);

    run_git_sync(
        &root,
        &["clone", upstream.to_str().expect("upstream"), "other"],
    );
    configure_git_identity(&other);
    fs::write(other.join("upstream.txt"), "from other\n").expect("write upstream");
    run_git_sync(&other, &["add", "-A"]);
    run_git_sync(&other, &["commit", "-m", "upstream advance"]);
    run_git_sync(&other, &["push", "origin", "main"]);

    run_git_sync(
        &root,
        &["clone", upstream.to_str().expect("upstream"), "work"],
    );
    configure_git_identity(&work);
    run_git_sync(&work, &["reset", "--hard", "HEAD~1"]);
    run_git_sync(&work, &["fetch", "origin"]);
    fs::write(work.join("local1.txt"), "one\n").expect("write local1");
    run_git_sync(&work, &["add", "-A"]);
    run_git_sync(&work, &["commit", "-m", "local 1"]);
    fs::write(work.join("local2.txt"), "two\n").expect("write local2");
    run_git_sync(&work, &["add", "-A"]);
    run_git_sync(&work, &["commit", "-m", "local 2"]);
    fs::write(work.join("dirty.txt"), "uncommitted\n").expect("write dirty");

    let server = start_test_server(&root).await;
    let (st, s_resp) = http_req(
        server.port(),
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "worker",
            "cwd": work.to_str().expect("work path")
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid_diverged = s_resp["session"]["id"].as_str().expect("sid").to_string();

    let (st, diverged_status) = http_req(
        server.port(),
        Method::GET,
        &format!("/api/sessions/{sid_diverged}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(diverged_status["branch"], "main");
    assert_eq!(diverged_status["clean"], false);
    assert_eq!(diverged_status["ahead"], 2);
    assert_eq!(diverged_status["behind"], 1);

    let push_repo = root.join("push-work");
    run_git_sync(
        &root,
        &["clone", upstream.to_str().expect("upstream"), "push-work"],
    );
    configure_git_identity(&push_repo);

    let (st, s_push_resp) = http_req(
        server.port(),
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "worker",
            "cwd": push_repo.to_str().expect("push repo path")
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid_push = s_push_resp["session"]["id"]
        .as_str()
        .expect("sid push")
        .to_string();

    fs::write(push_repo.join("committed.txt"), "hello\n").expect("write committed");
    let (st, _) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{sid_push}/git/commit"),
        Some(json!({ "message": "commit via workbench" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, after_commit) = http_req(
        server.port(),
        Method::GET,
        &format!("/api/sessions/{sid_push}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after_commit["clean"], true);
    assert_eq!(after_commit["ahead"], 1);
    assert_eq!(after_commit["behind"], 0);

    let (st, _) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{sid_push}/git/push"),
        Some(json!({ "remote": "origin", "branch": "main" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, after_push) = http_req(
        server.port(),
        Method::GET,
        &format!("/api/sessions/{sid_push}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after_push["ahead"], 0);
    assert_eq!(after_push["behind"], 0);

    let feat_repo = root.join("feat-work");
    run_git_sync(
        &root,
        &["clone", upstream.to_str().expect("upstream"), "feat-work"],
    );
    configure_git_identity(&feat_repo);
    run_git_sync(
        &feat_repo,
        &["checkout", "-b", "feat/upstream-fix", "origin/main"],
    );

    let (st, s_feat_resp) = http_req(
        server.port(),
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "worker",
            "cwd": feat_repo.to_str().expect("feat repo path")
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let sid_feat = s_feat_resp["session"]["id"]
        .as_str()
        .expect("sid feat")
        .to_string();

    fs::write(feat_repo.join("feat.txt"), "branch work\n").expect("write feat");
    let (st, _) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{sid_feat}/git/commit"),
        Some(json!({ "message": "commit on new branch" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, feat_before_push) = http_req(
        server.port(),
        Method::GET,
        &format!("/api/sessions/{sid_feat}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(feat_before_push["branch"], "feat/upstream-fix");
    assert_eq!(feat_before_push["ahead"], 1);
    assert_eq!(feat_before_push["behind"], 0);

    let (st, _) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{sid_feat}/git/push"),
        Some(json!({ "remote": "origin", "branch": "feat/upstream-fix" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, feat_after_push) = http_req(
        server.port(),
        Method::GET,
        &format!("/api/sessions/{sid_feat}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(feat_after_push["branch"], "feat/upstream-fix");
    assert_eq!(feat_after_push["ahead"], 0);
    assert_eq!(feat_after_push["behind"], 0);
    assert_eq!(
        run_git_sync(
            &feat_repo,
            &["config", "--get", "branch.feat/upstream-fix.merge"]
        )
        .trim(),
        "refs/heads/feat/upstream-fix"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn diff_endpoints_populate_per_turn_selector_turns_and_roundtrip_turn_diffs() {
    let root = unique_temp_dir("diff-turns");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    run_git_sync(&repo, &["init"]);
    configure_git_identity(&repo);
    fs::write(repo.join("shared.txt"), "base\n").expect("write base");
    run_git_sync(&repo, &["add", "-A"]);
    run_git_sync(&repo, &["commit", "-m", "init"]);

    let server = start_test_server(&root).await;
    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");
    let (session, _) = db
        .create_session(
            &json!({ "cwd": repo.to_str().expect("repo path") }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");

    let ev1 = json!({
        "files": [{
            "path": "first.txt",
            "action": "add",
            "state": "applied",
            "patch": "@@ -0,0 +1 @@\n+first\n"
        }],
        "truncated": false
    });
    let ev3 = json!({
        "files": [{
            "path": "shared.txt",
            "action": "edit",
            "state": "applied",
            "patch": "@@ -1 +1 @@\n-base\n+third\n"
        }],
        "truncated": false
    });
    let t1 = record_completed_turn(&db, &session.id, Some(&ev1));
    let t2_no_evidence = record_completed_turn(&db, &session.id, None);
    let t3 = record_completed_turn(&db, &session.id, Some(&ev3));
    drop(db);

    fs::write(repo.join("shared.txt"), "worktree edit\n").expect("dirty worktree");

    let (st, uncommitted) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{}/diff", session.id),
        Some(json!({ "kind": "uncommitted" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let unc_turns = uncommitted["turns"]
        .as_array()
        .expect("uncommitted diff must include turns");
    assert_eq!(unc_turns.len(), 2);
    assert_eq!(unc_turns[0]["id"], t1);
    assert_eq!(unc_turns[0]["index"], 1);
    assert_eq!(unc_turns[0]["label"], "1턴");
    assert!(unc_turns[0]["at"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(unc_turns[1]["id"], t3);
    assert_eq!(unc_turns[1]["index"], 3);
    assert_eq!(unc_turns[1]["label"], "3턴");
    assert!(unc_turns[1]["at"].as_str().is_some_and(|s| !s.is_empty()));

    let (st, sess_diff) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{}/diff", session.id),
        Some(json!({ "kind": "session" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sess_turns = sess_diff["turns"]
        .as_array()
        .expect("session diff must include turns");
    assert_eq!(sess_turns, unc_turns);
    assert_eq!(sess_diff["files"].as_array().unwrap().len(), 2);

    let (st, turn1_diff) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{}/diff", session.id),
        Some(json!({ "kind": "turn", "turnId": t1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(turn1_diff["files"].as_array().unwrap().len(), 1);
    assert_eq!(turn1_diff["files"][0]["path"], "first.txt");
    assert_eq!(turn1_diff["turns"].as_array().unwrap(), unc_turns);

    let (st, turn3_diff) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{}/diff", session.id),
        Some(json!({ "kind": "turn", "turnId": t3 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(turn3_diff["files"].as_array().unwrap().len(), 1);
    assert_eq!(turn3_diff["files"][0]["path"], "shared.txt");
    assert_eq!(turn3_diff["turns"].as_array().unwrap(), unc_turns);

    let (st, missing_turn_diff) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{}/diff", session.id),
        Some(json!({ "kind": "turn", "turnId": t2_no_evidence })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        missing_turn_diff["error"]["code"],
        "turn_file_evidence_unavailable"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
