#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "derived-sessions-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct DerivedHarness {
    root: PathBuf,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    server: Option<RunningServer>,
}

impl DerivedHarness {
    async fn start(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-derived-e2e-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        for d in [&bin_dir, &home_dir, &lock_home, &data_dir, &repo_dir] {
            fs::create_dir_all(d).expect("create dir");
        }
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-derived-e2e".to_string(),
            instance_id: "derived-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, home_dir.clone(), bin_dir.clone(), true)
                .await
                .expect("spawn server");
        let mut child_env = BTreeMap::new();
        child_env.insert("PATH".to_string(), bin_dir.display().to_string());
        child_env.insert("HOME".to_string(), home_dir.display().to_string());
        child_env.insert(
            "AFDESK_DATA_DIR".to_string(),
            data_dir.display().to_string(),
        );
        server.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_millis(600),
            )),
            Some(Duration::from_secs(60)),
        );
        server.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: bin_dir.clone(),
            home_dir,
            child_env,
            stripped_env_prefixes: vec![
                "ANTHROPIC_".to_string(),
                "OPENAI_".to_string(),
                "GEMINI_".to_string(),
                "GOOGLE_".to_string(),
                "CLAUDE_".to_string(),
                "CODEX_".to_string(),
                "AGY_".to_string(),
            ],
        }));
        Self {
            root,
            bin_dir,
            data_dir,
            repo_dir,
            server: Some(server),
        }
    }

    fn install_provider(&self, provider: SupportedProvider) {
        let bin_path = self.bin_dir.join(provider.descriptor().binary_name);
        let root_str = self.root.display();
        let script = format!(
            r#"#!/bin/sh
set -eu
printf '%s\n' "$@" >> "{root_str}/provider-args"
last=""
for arg do last="$arg"; done
case "$last" in
  *"HOLD_RESTORE_TEST"*)
    printf '%s\n' "holding" > "{root_str}/holding"
    i=0
    while [ ! -f "{root_str}/release" ] && [ "$i" -lt 80 ]; do
      /bin/sleep 0.05
      i=$((i + 1))
    done
    ;;
esac
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
  printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"conformance ok"}}}}'
  exit 0
fi
reply="conformance ok"
case "${{2:-}}" in
  *"fixture-failed-review"*) exit 1 ;;
  *"fixture-held-review"*)
    i=0
    while [ ! -f "{root_str}/release-review" ]; do
      [ "$i" -lt 300 ] || exit 1
      /bin/sleep 0.05
      i=$((i + 1))
    done
    ;;
esac
case "${{2:-}}" in
  *"fixture-no-verdict"*) reply="No structured verdict available" ;;
  *"fixture-approved-review"*) reply='approved fixture\nVERDICT: APPROVE' ;;
  *"Review instructions"*) reply='conformance ok\nVERDICT: REQUEST_CHANGES.' ;;
esac
printf '{{"type":"result","result":"%s","session_id":"claude-s-1"}}\n' "$reply"
"#
        );
        fs::write(&bin_path, script).expect("write fake cli");
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod cli");
    }

    fn server(&self) -> &RunningServer {
        self.server.as_ref().expect("server active")
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server().port();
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
            .map(|v| serde_json::to_vec(&v).expect("json body"))
            .unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TEST_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("bytes").to_bytes();
        let val = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
        (status, val)
    }

    async fn shutdown(mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }
}

impl Drop for DerivedHarness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let sibling_ws = self.root.join("data-workspaces");
        let _ = fs::remove_dir_all(sibling_ws);
    }
}

fn run_git_sync(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@localhost")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@localhost")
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

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").expect("write lib.rs");
    run_git_sync(dir, &["init", "-b", "main"]);
    run_git_sync(dir, &["add", "-A"]);
    run_git_sync(dir, &["commit", "-m", "initial"]);
}

async fn wait_for_session_idle(harness: &DerivedHarness, session_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (status, snap) = harness.call(Method::GET, "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK);
        if let Some(sess) = snap["sessions"]
            .as_array()
            .and_then(|arr| arr.iter().find(|s| s["id"] == session_id))
        {
            let st = sess["status"].as_str().unwrap_or("");
            if matches!(st, "idle" | "completed" | "failed" | "interrupted") {
                return sess.clone();
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id} to settle"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_checkpoint_count(
    harness: &DerivedHarness,
    session_id: &str,
    min_count: usize,
) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (status, body) = harness
            .call(
                Method::GET,
                &format!("/api/sessions/{session_id}/checkpoints"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if let Some(arr) = body["checkpoints"].as_array()
            && arr.len() >= min_count
        {
            return arr.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {min_count} checkpoints on {session_id}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn checkpoints_restore_handoff_and_review_real_server_journey() {
    let harness = DerivedHarness::start("git-flow").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let project_state = format!("/api/projects/{project_id}/self-improvement");
    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "selfImprovement": {"enabled": true, "captureReviewLessons": true}
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    for n in 1..=4 {
        let (st, _) = harness
            .call(
                Method::POST,
                &format!("{project_state}/lessons"),
                Some(json!({"text": format!("Check regression scenario {n}")})),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, sess_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "Implement feature X",
                "cwd": harness.repo_dir,
                "input": { "text": "Step 1 initial work" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();

    let settled_1 = wait_for_session_idle(&harness, &sid).await;
    assert_eq!(settled_1["status"], "idle", "{settled_1}");
    let cps_after_t1 = wait_for_checkpoint_count(&harness, &sid, 2).await;
    assert_eq!(cps_after_t1[0]["index"], 0);
    assert!(cps_after_t1[0]["turnId"].is_null());
    assert_eq!(cps_after_t1[1]["index"], 1);
    let t1_id = cps_after_t1[1]["turnId"]
        .as_str()
        .expect("turn1 id")
        .to_string();

    let delivered = fs::read_to_string(harness.root.join("provider-args")).expect("provider input");
    assert!(
        delivered.contains("[Project Learnings]")
            && delivered.contains("Check regression scenario 4")
    );
    let (_, before) = harness.call(Method::GET, &project_state, None).await;
    assert_eq!(before["slopMeter"]["recent7dLessonCount"], 4);
    assert_eq!(before["slopMeter"]["tightenVerificationRecommended"], false);

    let nested = harness.repo_dir.join("unborn");
    fs::create_dir(&nested).unwrap();
    run_git_sync(&nested, &["init", "-b", "main"]);
    let (status, failed) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({"index": 0})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{failed}");
    assert_eq!(failed["error"]["code"], "restore_failed");
    assert!(nested.join(".git").is_dir());
    fs::remove_dir_all(nested).unwrap();

    let (st, restore_t1) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": t1_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restore_t1}");

    fs::write(
        harness.repo_dir.join("src/lib.rs"),
        "pub fn v() -> i32 { 2 }\n",
    )
    .expect("modify lib.rs");
    fs::write(harness.repo_dir.join("added_after_t1.txt"), "new file\n").expect("create file");
    std::os::unix::fs::symlink("src/lib.rs", harness.repo_dir.join("added_symlink"))
        .expect("create symlink");

    let (st, msg2) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Step 2 follow-up" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    let t2_id = msg2["turnId"].as_str().expect("turn2 id").to_string();
    let _ = wait_for_session_idle(&harness, &sid).await;
    let cps_after_t2 = wait_for_checkpoint_count(&harness, &sid, 3).await;
    assert_eq!(cps_after_t2[2]["index"], 2);
    assert_eq!(cps_after_t2[2]["turnId"], t2_id);

    fs::write(
        harness.repo_dir.join("src/lib.rs"),
        "pub fn v() -> i32 { 999 }\n",
    )
    .expect("dirty lib.rs");
    fs::write(harness.repo_dir.join("should_be_deleted.txt"), "temp\n").expect("temp file");

    let (st, bad_restore) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": t1_id, "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_restore}");

    let (st, bad_path) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0, "paths": ["../escape.txt"] })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_path}");
    assert_eq!(bad_path["error"]["code"], "invalid_path");

    let (st, restored) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": t2_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    assert_eq!(restored["index"], 1);
    assert!(
        !harness.repo_dir.join("added_after_t1.txt").exists(),
        "file added before turn 2 should be deleted when restoring before turn 2"
    );
    assert!(
        !harness.repo_dir.join("should_be_deleted.txt").exists(),
        "dirty untracked file should be deleted"
    );
    assert!(
        fs::symlink_metadata(harness.repo_dir.join("added_symlink")).is_err(),
        "symlink added before turn 2 should be unlinked when restoring before turn 2"
    );
    let (_, after) = harness.call(Method::GET, &project_state, None).await;
    assert!(
        after["lessons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|lesson| lesson["text"].as_str().unwrap().starts_with("[rollback]"))
    );
    assert!(after["slopMeter"]["activeLessonCount"].as_u64().unwrap() >= 5);
    assert_eq!(after["slopMeter"]["tightenVerificationRecommended"], true);
    assert_eq!(after["slopMeter"]["weeklyThreshold"], 5);
    let (st, hold_msg) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "HOLD_RESTORE_TEST active guard" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_msg}");
    let hold_flag = harness.root.join("holding");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !hold_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("provider started holding");
    let (st, running_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{running_err}");
    assert_eq!(running_err["error"]["code"], "turn_running");
    fs::write(harness.root.join("release"), b"go").expect("release hold");
    let _ = wait_for_session_idle(&harness, &sid).await;
    assert_eq!(
        fs::read_to_string(harness.repo_dir.join("src/lib.rs")).expect("read lib.rs"),
        "pub fn v() -> i32 { 1 }\n"
    );

    let (st, restored_cp2) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 2 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored_cp2}");
    assert_eq!(restored_cp2["index"], 2);
    assert_eq!(
        fs::read_to_string(harness.repo_dir.join("src/lib.rs")).expect("read lib.rs"),
        "pub fn v() -> i32 { 2 }\n"
    );
    fs::write(
        harness.repo_dir.join("dirty_after_cp.txt"),
        "later dirty edit\n",
    )
    .expect("dirty file after cp3");

    let (st, blank_note) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "   \t\n  " })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{blank_note}");
    assert_eq!(blank_note["error"]["code"], "invalid_request");

    let (st, over_note) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "x".repeat(4_001) })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{over_note}");
    assert_eq!(over_note["error"]["code"], "invalid_request");

    let (st, handoff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "Add edge-case tests" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{handoff}");
    let handoff_id = handoff["sessionId"]
        .as_str()
        .expect("handoff id")
        .to_string();
    let handoff_sess = wait_for_session_idle(&harness, &handoff_id).await;
    assert_eq!(handoff_sess["provider"], "claude");
    assert_eq!(handoff_sess["forkedFrom"]["kind"], "handoff");
    assert_eq!(handoff_sess["forkedFrom"]["sessionId"], sid);
    assert_eq!(handoff_sess["forkedFrom"]["checkpoint"], 3);
    let handoff_prov = harness
        .server()
        .state()
        .db
        .as_ref()
        .expect("server db")
        .get_policy_flag(&format!("last_turn_prov:{handoff_id}"))
        .expect("read handoff provenance");
    assert_eq!(
        handoff_prov.as_deref(),
        Some("owner:1"),
        "a derived session records the provenance of its first turn"
    );
    let wt_path = PathBuf::from(
        handoff_sess["worktreePath"]
            .as_str()
            .expect("handoff worktree"),
    );
    assert!(wt_path.is_dir(), "handoff worktree exists");
    assert_eq!(
        fs::read_to_string(wt_path.join("src/lib.rs")).expect("wt lib.rs"),
        "pub fn v() -> i32 { 1 }\n"
    );
    assert!(!wt_path.join("dirty_after_cp.txt").exists());
    assert!(!wt_path.join("added_after_t1.txt").exists());

    let (st, blank_focus) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "claude", "focus": "   " })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{blank_focus}");
    assert_eq!(blank_focus["error"]["code"], "invalid_request");

    let (st, over_focus) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "claude", "focus": "y".repeat(4_001) })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{over_focus}");
    assert_eq!(over_focus["error"]["code"], "invalid_request");

    let (st, agy_review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{agy_review}");
    assert_eq!(agy_review["error"]["code"], "capability_unavailable");
    assert_eq!(agy_review["error"]["capability"], "providers.agy_read_only");

    let (st, review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "claude", "focus": "fixture-approved-review" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{review}");
    let review_id = review["sessionId"].as_str().expect("review id").to_string();
    let review_sess = wait_for_session_idle(&harness, &review_id).await;
    assert_eq!(review_sess["autonomy"], "read_only");
    assert_eq!(review_sess["planMode"], false);
    assert_eq!(review_sess["forkedFrom"]["kind"], "review");
    assert_eq!(review_sess["forkedFrom"]["sessionId"], sid);
    assert_eq!(review_sess["forkedFrom"]["checkpoint"], 3);
    let review_wt_path = PathBuf::from(
        review_sess["worktreePath"]
            .as_str()
            .expect("review worktree"),
    );
    assert_eq!(
        fs::read_to_string(review_wt_path.join("src/lib.rs")).expect("review wt lib.rs"),
        "pub fn v() -> i32 { 1 }\n"
    );
    assert!(!review_wt_path.join("dirty_after_cp.txt").exists());
    assert!(!review_wt_path.join("added_after_t1.txt").exists());
    let review_file = review_wt_path.join("src/lib.rs");
    let source_file = harness.repo_dir.join("src/lib.rs");
    let source_bytes = fs::read(&source_file).unwrap();
    let original_history = wait_for_checkpoint_count(&harness, &sid, 4).await;
    let review_history = wait_for_checkpoint_count(&harness, &review_id, 2).await;
    fs::write(&review_file, "external change\n").unwrap();
    for request in [
        json!({"index": 0, "paths": ["src/lib.rs"]}),
        json!({"turnId": review_history[1]["turnId"]}),
        json!({"index": 0}),
    ] {
        let (status, body) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{review_id}/restore"),
                Some(request),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "session_read_only");
        assert_eq!(fs::read(&review_file).unwrap(), b"external change\n");
        assert_eq!(fs::read(&source_file).unwrap(), source_bytes);
    }
    assert_eq!(
        wait_for_checkpoint_count(&harness, &sid, 4).await,
        original_history
    );
    assert_eq!(
        wait_for_checkpoint_count(&harness, &review_id, 2).await,
        review_history
    );

    let review_path = format!("/api/sessions/{sid}/review");
    let db = harness.server().state().db.clone().unwrap();
    let request_review = |focus: &str| {
        harness.call(
            Method::POST,
            &review_path,
            Some(json!({"provider":"claude", "focus":focus})),
        )
    };
    for (focus, round, outcome) in [
        ("Check concurrency", 1, "completed"),
        ("fixture-approved-review", 2, "completed"),
        ("fixture-no-verdict", 1, "completed"),
        ("fixture-failed-review", 1, "failed"),
        ("fixture-held-review", 1, "interrupted"),
    ] {
        let (st, review) = request_review(focus).await;
        assert_eq!(st, StatusCode::OK, "{review}");
        let rid = review["sessionId"].as_str().unwrap();
        if outcome == "interrupted" {
            let (st, result) = harness
                .call(
                    Method::POST,
                    &format!("/api/sessions/{rid}/interrupt"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{result}");
        }
        wait_for_session_idle(&harness, rid).await;
        let snapshot = db.load_derived_source_snapshot(rid).unwrap();
        assert_eq!(snapshot.last_turn.unwrap().status, outcome);
        let brief = snapshot
            .root_items
            .iter()
            .find(|i| i["kind"] == "user_message")
            .unwrap()["input"]["text"]
            .as_str()
            .unwrap();
        assert!(brief.contains(&format!("Round {round} of 3")), "{brief}");
        if outcome != "completed" {
            assert!(
                !snapshot
                    .root_items
                    .iter()
                    .any(|item| item["kind"] == "assistant_message"
                        && item["text"].as_str().is_some_and(|s| !s.is_empty()))
            );
        }
    }
    let mut previous_sha = String::new();
    for round in 1..=3 {
        if round == 2 {
            let (st, _) = harness
                .call(
                    Method::POST,
                    &format!("/api/sessions/{sid}/messages"),
                    Some(json!({"text":"Validate revised source"})),
                )
                .await;
            assert_eq!(st, StatusCode::OK);
            wait_for_session_idle(&harness, &sid).await;
            wait_for_checkpoint_count(&harness, &sid, 5).await;
        }
        let (status, result) = if round == 3 {
            let (first, second) = tokio::join!(
                request_review("fixture-held-review"),
                request_review("fixture-held-review")
            );
            let (accepted, blocked) = if first.0 == StatusCode::OK {
                (first, second)
            } else {
                (second, first)
            };
            assert_eq!(blocked.0, StatusCode::CONFLICT, "{}", blocked.1);
            assert_eq!(blocked.1["error"]["code"], "turn_running");
            let (status, ledger) = harness
                .call(Method::GET, &format!("{project_state}/impossible"), None)
                .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(ledger["proposals"], json!([]));
            fs::write(harness.root.join("release-review"), b"go").unwrap();
            accepted
        } else {
            request_review("Check revised source").await
        };
        assert_eq!(status, StatusCode::OK, "{result}");
        let rid = result["sessionId"].as_str().unwrap();
        let settled = wait_for_session_idle(&harness, rid).await;
        let head = settled["forkedFrom"]["reviewedSha"].as_str().unwrap();
        let snapshot = db.load_derived_source_snapshot(rid).unwrap();
        let brief = snapshot
            .root_items
            .iter()
            .find(|item| item["kind"] == "user_message")
            .unwrap()["input"]["text"]
            .as_str()
            .unwrap();
        for required in [
            format!("Round {round} of 3").as_str(),
            "BLOCKING: N | MAJOR: N | MINOR: N",
            "VERDICT: APPROVE | REQUEST_CHANGES",
            "[class:<name>]",
        ] {
            assert!(brief.contains(required), "{required} missing in {brief}");
        }
        assert_eq!(brief.contains("STEP_BACK_REQUIRED"), round == 3);
        if round == 3 {
            assert!(brief.contains("If BLOCKING or MAJOR defects remain"));
            assert!(
                brief.contains("stop incremental patching, step back and reconsider the approach")
            );
        }
        if round >= 2 {
            for required in [
                "diff-only",
                "Pre-existing",
                "conformance ok",
                "Do not repeat",
                &format!("git diff {previous_sha} {head}"),
            ] {
                assert!(brief.contains(required), "{required} missing in {brief}");
            }
        }
        if round == 1 {
            let (st, result) = harness
                .call(
                    Method::POST,
                    &format!("/api/sessions/{rid}/messages"),
                    Some(json!({"text":"fixture-no-verdict follow-up"})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{result}");
            wait_for_session_idle(&harness, rid).await;
            let follow_up = db.load_derived_source_snapshot(rid).unwrap();
            assert!(
                follow_up
                    .root_items
                    .iter()
                    .any(|item| item["text"] == "No structured verdict available")
            );
        }
        if round == 2 {
            assert_ne!(previous_sha, head);
        }
        previous_sha = head.to_owned();
    }
    db.with_conn(|conn| Ok(conn.execute_batch("CREATE TEMP TRIGGER fail_review_ledger BEFORE INSERT ON self_improvement_proposals BEGIN SELECT RAISE(ABORT, 'capture failure'); END;")?)).unwrap();
    let (status, cap) = harness
        .call(
            Method::POST,
            &review_path,
            Some(json!({"provider":"claude"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(cap["error"]["code"], "review_round_cap_reached");
    assert_eq!(cap["error"]["ledgerWriteFailed"], true);
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_review_ledger")?))
        .unwrap();
    for _ in 0..2 {
        let (status, cap) = harness
            .call(
                Method::POST,
                &review_path,
                Some(json!({"provider":"claude"})),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{cap}");
        assert_eq!(cap["error"]["code"], "review_round_cap_reached");
        assert_eq!(cap["error"]["roundCap"], 3);
        assert_eq!(cap["error"]["stepBackRequired"], true);
    }
    let (_, ledger) = harness
        .call(Method::GET, &format!("{project_state}/impossible"), None)
        .await;
    let proposals = ledger["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0]["payload"]["sourceSessionId"], sid);
    assert_eq!(
        proposals[0]["payload"]["reasonCategory"],
        "verification_gap"
    );
    assert_eq!(proposals[0]["payload"]["roundsAttempted"], 3);

    db.with_conn(|conn| Ok(conn.execute_batch("CREATE TEMP TRIGGER fail_rollback_lesson BEFORE INSERT ON self_improvement_lessons BEGIN SELECT RAISE(ABORT, 'lesson failure'); END;")?)).unwrap();
    fs::write(harness.repo_dir.join("capture_failure_case"), "discard me").unwrap();
    let (st, restored) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({"index":0})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(restored["lessonCaptureFailed"], true);
    assert!(!harness.repo_dir.join("capture_failure_case").exists());
    let (st, bad_promote) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/promote"),
            Some(json!({ "target": "note" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_promote}");
    assert_eq!(bad_promote["error"]["code"], "invalid_session_mode");

    let (st, missing_cp_idx) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 999 })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_cp_idx}");
    assert_eq!(missing_cp_idx["error"]["code"], "checkpoint_not_found");

    let (st, missing_cp_turn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": "no-such-turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_cp_turn}");
    assert_eq!(missing_cp_turn["error"]["code"], "checkpoint_not_found");

    harness.shutdown().await;
}

#[tokio::test]
async fn everyday_promote_and_guards_real_server_journey() {
    let harness = DerivedHarness::start("promote").await;
    harness.install_provider(SupportedProvider::Codex);
    let project_target = harness.root.join("promoted-proj");
    init_git_repo(&project_target);

    let fake_af = harness.bin_dir.join("af");
    let fake_af_body = r#"#!/bin/sh
set -eu
if [ "${1:-}" = "project" ] && [ "${2:-}" = "add" ]; then
  printf '{"project":{"id":"proj-promoted-1","path":"%s"}}\n' "$3"
  exit 0
fi
exit 1
"#;
    fs::write(&fake_af, fake_af_body).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    let lock_json = json!({
        "schema": 1,
        "af": { "path": fake_af }
    });
    fs::write(
        harness.data_dir.join("tools.lock.json"),
        serde_json::to_vec_pretty(&lock_json).expect("lock json"),
    )
    .expect("write tools.lock.json");

    let (st, ev_sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "role": "agent",
                "provider": "codex",
                "sessionMode": "ideation",
                "purpose": "Explore product ideas",
                "input": { "text": "Should we build offline sync?" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ev_sess}");
    let ev_id = ev_sess["sessionId"]
        .as_str()
        .expect("everyday id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &ev_id).await;

    let (st, no_git) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_git}");
    assert_eq!(no_git["error"]["code"], "everyday_session_no_git");

    let (st, note) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "note", "filename": "offline-sync-note" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{note}");
    assert_eq!(note["target"], "note");
    assert_eq!(note["fileName"], "offline-sync-note.md");
    let note_path = PathBuf::from(note["path"].as_str().expect("note path"));
    assert!(note_path.is_file());
    assert!(
        note["markdown"]
            .as_str()
            .unwrap_or("")
            .contains("Should we build offline sync?")
    );

    let (st, dup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "note", "filename": "offline-sync-note.md" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup}");
    assert_eq!(dup["error"]["code"], "file_already_exists");

    let (st, bad_fn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "note", "filename": "../escape.md" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_fn}");
    assert_eq!(bad_fn["error"]["code"], "invalid_filename");

    let (st, prd) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "prd" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{prd}");
    assert_eq!(prd["target"], "prd");
    assert!(PathBuf::from(prd["path"].as_str().expect("prd path")).is_file());

    let (st, proj_promote) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "project", "path": project_target })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_promote}");
    assert_eq!(proj_promote["target"], "project");
    assert_eq!(proj_promote["action"], "registered_project");
    assert_eq!(proj_promote["projectId"], "proj-promoted-1");
    assert_eq!(proj_promote["afStartDraft"]["projectId"], "proj-promoted-1");
    assert!(PathBuf::from(proj_promote["prdPath"].as_str().expect("prdPath")).is_file());

    let db_af = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let target_c = project_target.clone();
    let af_sess = tokio::task::spawn_blocking(move || {
        let (sess, _) = db_af.create_session(&json!({
            "role": "agent",
            "provider": "codex",
            "purpose": "Managed af run",
            "cwd": target_c,
        }))?;
        db_af.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET af_run = 'run-123' WHERE id = ?1",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })?;
        Ok::<_, af_desk_db::DbError>(sess)
    })
    .await
    .expect("join")
    .expect("create af session");
    let (st, af_refusal) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{}/restore", af_sess.id),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{af_refusal}");
    assert_eq!(af_refusal["error"]["code"], "af_session_unsupported");

    let (st, ev_restore_refusal) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ev_restore_refusal}");
    assert_eq!(
        ev_restore_refusal["error"]["code"],
        "everyday_session_no_git"
    );

    let non_git_dir = harness.root.join("plain-dir-restore");
    fs::create_dir_all(&non_git_dir).expect("create non-git dir");
    let db_solo = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let non_git_c = non_git_dir.clone();
    let solo_cp_sess = tokio::task::spawn_blocking(move || {
        let (s2, _) = db_solo.create_session(&json!({
            "role": "agent",
            "provider": "codex",
            "purpose": "Solo turn without baseline",
            "cwd": non_git_c,
        }))?;
        db_solo.insert_session_checkpoint(
            &s2.id,
            0,
            "refs/codeden/checkpoints/solo/0",
            "0000000000000000000000000000000000000000",
            Some("solo-turn-0"),
            "2026-01-01T00:00:00Z",
        )?;
        Ok::<_, af_desk_db::DbError>(s2)
    })
    .await
    .expect("join")
    .expect("create solo cp session");

    let (st, no_base_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{}/restore", solo_cp_sess.id),
            Some(json!({ "turnId": "solo-turn-0" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{no_base_err}");
    assert_eq!(no_base_err["error"]["code"], "no_baseline");

    let (st, bad_proj_path) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "project", "path": "relative/proj" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_proj_path}");
    assert_eq!(bad_proj_path["error"]["code"], "invalid_project_path");

    let empty_git_dir = harness.root.join("empty-git-repo");
    fs::create_dir_all(&empty_git_dir).expect("mkdir empty-git");
    run_git_sync(&empty_git_dir, &["init", "-q"]);
    let db_neg = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let empty_c = empty_git_dir.clone();
    let target_neg = project_target.clone();
    let (empty_sid, missing_br_sid, arch_pid) = tokio::task::spawn_blocking(move || {
        let (proj, _) = db_neg.create_project(&json!({ "id": "proj-arch-1", "path": target_neg }))?;
        db_neg.with_write_tx(|tx| {
            tx.execute(
                "UPDATE projects SET archived_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                af_desk_db::rusqlite::params![proj.id],
            )?;
            Ok(())
        })?;
        let (s1, _) = db_neg.create_session(&json!({
            "role": "agent",
            "provider": "codex",
            "purpose": "Empty repo",
            "cwd": empty_c,
        }))?;
        let (s2, _) = db_neg.create_session(&json!({
            "role": "agent",
            "provider": "codex",
            "purpose": "Missing branch",
            "cwd": target_neg,
            "branch": "nonexistent-branch-for-test",
        }))?;
        db_neg.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET branch = 'nonexistent-branch-for-test' WHERE id = ?1",
                af_desk_db::rusqlite::params![s2.id],
            )?;
            for sid in [&s1.id, &s2.id] {
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'completed', '2026-01-01T00:00:00Z', 'turn')",
                    af_desk_db::rusqlite::params![sid, format!("t-{sid}"), format!("th-{sid}")],
                )?;
            }
            Ok(())
        })?;
        Ok::<_, af_desk_db::DbError>((s1.id, s2.id, proj.id))
    })
    .await
    .expect("join")
    .expect("seed negative fixtures");

    let (st, arch_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "project", "projectId": arch_pid })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{arch_err}");
    assert_eq!(arch_err["error"]["code"], "project_archived");

    let (st, fork_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{empty_sid}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{fork_err}");
    assert_eq!(fork_err["error"]["code"], "fork_unsupported");

    let (st, wt_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{missing_br_sid}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{wt_err}");
    assert_eq!(wt_err["error"]["code"], "worktree_setup_failed");

    let cp1_repo = harness.root.join("cp1-materialization-repo");
    init_git_repo(&cp1_repo);
    fs::write(cp1_repo.join("src/lib.rs"), "pub fn v() -> i32 { 10 }\n").expect("write cp1 lib");
    fs::write(cp1_repo.join("cp1_only.txt"), "from checkpoint 1\n").expect("write cp1 file");
    let (st, cp1_proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "cp1-proj", "path": cp1_repo })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{cp1_proj}");
    let cp1_proj_id = cp1_proj["project"]["id"]
        .as_str()
        .expect("cp1 project id")
        .to_string();
    let (st, cp1_sess_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": cp1_proj_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "Verify checkpoint 1 materialization",
                "cwd": cp1_repo,
                "input": { "text": "Write checkpoint 1 state" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{cp1_sess_resp}");
    let cp1_sid = cp1_sess_resp["sessionId"]
        .as_str()
        .expect("cp1 session id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &cp1_sid).await;
    let cp1_cps = wait_for_checkpoint_count(&harness, &cp1_sid, 2).await;
    assert_eq!(cp1_cps.last().and_then(|c| c["index"].as_i64()), Some(1));

    fs::write(cp1_repo.join("src/lib.rs"), "pub fn v() -> i32 { 999 }\n").expect("dirty lib");
    fs::write(cp1_repo.join("cp1_only.txt"), "dirty overwrite\n").expect("dirty cp1 file");
    fs::write(cp1_repo.join("dirty_after_cp1.txt"), "dirty extra\n").expect("dirty extra");

    let (st, cp1_handoff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{cp1_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "n".repeat(4_000) })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cp1_handoff}");
    let cp1_ho_sess = wait_for_session_idle(
        &harness,
        cp1_handoff["sessionId"].as_str().expect("cp1 handoff id"),
    )
    .await;
    assert_eq!(cp1_ho_sess["forkedFrom"]["checkpoint"], 1);
    let cp1_ho_wt = PathBuf::from(cp1_ho_sess["worktreePath"].as_str().expect("cp1 ho wt"));
    assert_eq!(
        fs::read_to_string(cp1_ho_wt.join("src/lib.rs")).expect("cp1 ho lib"),
        "pub fn v() -> i32 { 10 }\n"
    );
    assert_eq!(
        fs::read_to_string(cp1_ho_wt.join("cp1_only.txt")).expect("cp1 ho file"),
        "from checkpoint 1\n"
    );
    assert!(!cp1_ho_wt.join("dirty_after_cp1.txt").exists());

    let (st, cp1_review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{cp1_sid}/review"),
            Some(json!({ "provider": "claude", "focus": "f".repeat(4_000) })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cp1_review}");
    let cp1_rv_sess = wait_for_session_idle(
        &harness,
        cp1_review["sessionId"].as_str().expect("cp1 review id"),
    )
    .await;
    assert_eq!(cp1_rv_sess["forkedFrom"]["checkpoint"], 1);
    let cp1_rv_wt = PathBuf::from(cp1_rv_sess["worktreePath"].as_str().expect("cp1 rv wt"));
    assert_eq!(
        fs::read_to_string(cp1_rv_wt.join("src/lib.rs")).expect("cp1 rv lib"),
        "pub fn v() -> i32 { 10 }\n"
    );
    assert_eq!(
        fs::read_to_string(cp1_rv_wt.join("cp1_only.txt")).expect("cp1 rv file"),
        "from checkpoint 1\n"
    );
    assert!(!cp1_rv_wt.join("dirty_after_cp1.txt").exists());

    harness.shutdown().await;
}

#[tokio::test]
async fn disabled_class_b_omits_project_learnings_at_provider_entry() {
    if std::env::var("AFDESK_B_OFF").as_deref() != Ok("1") {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "disabled_class_b_omits_project_learnings_at_provider_entry",
                "--nocapture",
            ])
            .env("AFDESK_B_OFF", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let harness = DerivedHarness::start("class-b-off").await;
    harness.install_provider(SupportedProvider::Codex);
    init_git_repo(&harness.repo_dir);
    let (st, project) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({"name":"Disabled loop","path":harness.repo_dir})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = project["project"]["id"].as_str().unwrap();
    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({"selfImprovement":{"enabled":true,"captureReviewLessons":true}})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let project_state = format!("/api/projects/{pid}/self-improvement");
    let (st, lesson) = harness
        .call(
            Method::POST,
            &format!("{project_state}/lessons"),
            Some(json!({"text":"Previously saved sentinel lesson"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{lesson}");
    let (st, state) = harness.call(Method::GET, &project_state, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(state["slopMeter"]["activeLessonCount"], 1);
    let path = format!("/api/projects/{pid}/self-improvement/impossible");
    let (st, err) = harness.call(Method::POST, &path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "class_b_disabled");
    let (st, err) = harness.call(Method::GET, &path, None).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "class_b_disabled");
    let (st, session) = harness.call(Method::POST, "/api/sessions", Some(json!({"provider":"codex","projectId":pid,"role":"agent","purpose":"Verify disabled context","cwd":harness.repo_dir,"input":{"text":"Confirm delivery sentinel"}}))).await;
    assert_eq!(st, StatusCode::CREATED, "{session}");
    let settled = wait_for_session_idle(&harness, session["sessionId"].as_str().unwrap()).await;
    assert_eq!(settled["status"], "idle");
    let args = fs::read_to_string(harness.root.join("provider-args")).unwrap();
    assert!(args.contains("Confirm delivery sentinel"));
    assert!(
        !args.contains("[Project Learnings]") && !args.contains("Previously saved sentinel lesson")
    );
    harness.shutdown().await;
}

fn count_derived_branches(repo_dir: &Path) -> usize {
    let out = run_git_sync(repo_dir, &["branch", "--list", "codeden/*"]);
    out.lines().filter(|line| !line.trim().is_empty()).count()
}

fn count_derived_worktrees(data_dir: &Path) -> usize {
    let derived_dir = data_dir
        .parent()
        .expect("data parent")
        .join(format!(
            "{}-workspaces",
            data_dir
                .file_name()
                .and_then(|n| n.to_str())
                .expect("data dir name")
        ))
        .join("derived");
    fs::read_dir(derived_dir)
        .map(|entries| entries.flatten().count())
        .unwrap_or(0)
}

fn install_fake_agy_acp_cli(harness: &DerivedHarness) {
    let bin_path = harness
        .bin_dir
        .join(SupportedProvider::Agy.descriptor().binary_name);
    let root_str = harness.root.display();
    let script = format!(
        r#"#!/bin/sh
set -eu
printf '%s\n' "$@" >> "{root_str}/agy-calls"
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-c56-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-c56-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY_C56_OK"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
printf '{{"type":"result","result":"AGY_C56_OK"}}\n'
"#
    );
    fs::write(&bin_path, script).expect("write fake agy");
    fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod fake agy");
}

#[tokio::test]
async fn c56_derived_handoff_and_review_enforce_permissions_lifecycle_and_zero_side_effects_across_providers()
 {
    let harness = DerivedHarness::start("c56-lifecycle").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    install_fake_agy_acp_cli(&harness);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "c56-demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, ro_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "read_only",
                "purpose": "Read-only investigation",
                "cwd": harness.repo_dir,
                "input": { "text": "Inspect repository read-only" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_resp}");
    let ro_sid = ro_resp["sessionId"]
        .as_str()
        .expect("ro session id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &ro_sid).await;

    for target in ["claude", "codex"] {
        let (st, ho) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{ro_sid}/handoff"),
                Some(json!({ "provider": target, "note": "Continue read-only audit" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{target}: {ho}");
        let child_id = ho["sessionId"].as_str().expect("child id");
        let child = wait_for_session_idle(&harness, child_id).await;
        assert_eq!(child["provider"], target);
        assert_eq!(child["autonomy"], "read_only");
    }

    let branches_before = count_derived_branches(&harness.repo_dir);
    let worktrees_before = count_derived_worktrees(&harness.data_dir);
    let (_, snap_before) = harness.call(Method::GET, "/api/snapshot", None).await;
    let sessions_before = snap_before["sessions"].as_array().expect("sessions").len();

    let (st, agy_ro_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ro_sid}/handoff"),
            Some(json!({ "provider": "agy", "note": "Must not escalate to supervised" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{agy_ro_ho}");
    assert_eq!(agy_ro_ho["error"]["code"], "capability_unavailable");
    assert_eq!(agy_ro_ho["error"]["capability"], "providers.agy_read_only");
    assert_eq!(count_derived_branches(&harness.repo_dir), branches_before);
    assert_eq!(count_derived_worktrees(&harness.data_dir), worktrees_before);
    assert!(!harness.root.join("agy-calls").exists());
    let (_, snap_after) = harness.call(Method::GET, "/api/snapshot", None).await;
    assert_eq!(
        snap_after["sessions"].as_array().expect("sessions").len(),
        sessions_before
    );

    let (st, plan_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "planMode": true,
                "purpose": "Plan-only design",
                "cwd": harness.repo_dir,
                "input": { "text": "Draft plan without writes" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{plan_resp}");
    let plan_sid = plan_resp["sessionId"]
        .as_str()
        .expect("plan session id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &plan_sid).await;

    let (st, plan_claude_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{plan_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "Keep plan read-only" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{plan_claude_ho}");
    let plan_child = wait_for_session_idle(
        &harness,
        plan_claude_ho["sessionId"].as_str().expect("plan child id"),
    )
    .await;
    assert_eq!(plan_child["autonomy"], "read_only");

    let branches_before_plan_agy = count_derived_branches(&harness.repo_dir);
    let worktrees_before_plan_agy = count_derived_worktrees(&harness.data_dir);
    let (st, plan_agy_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{plan_sid}/handoff"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{plan_agy_ho}");
    assert_eq!(plan_agy_ho["error"]["code"], "capability_unavailable");
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_before_plan_agy
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_before_plan_agy
    );
    assert!(!harness.root.join("agy-calls").exists());

    let (st, writable_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "purpose": "Writable parent work",
                "cwd": harness.repo_dir,
                "input": { "text": "Initial implementation turn" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{writable_resp}");
    let parent_sid = writable_resp["sessionId"]
        .as_str()
        .expect("parent sid")
        .to_string();
    let _ = wait_for_session_idle(&harness, &parent_sid).await;

    let (st, agy_writable_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "agy", "note": "Writable agy control handoff" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_writable_ho}");
    let agy_child = wait_for_session_idle(
        &harness,
        agy_writable_ho["sessionId"].as_str().expect("agy child id"),
    )
    .await;
    assert_eq!(agy_child["provider"], "agy");
    assert_eq!(agy_child["autonomy"], "supervised");
    assert!(harness.root.join("agy-calls").exists());

    let db = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    db.set_estop(true).expect("enable estop");
    let branches_before_estop = count_derived_branches(&harness.repo_dir);
    let worktrees_before_estop = count_derived_worktrees(&harness.data_dir);
    for target in ["claude", "codex", "agy"] {
        let (st, estop_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/handoff"),
                Some(json!({ "provider": target })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{target}: {estop_err}");
        assert_eq!(estop_err["error"]["code"], "estop_active");
    }
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_before_estop
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_before_estop
    );
    db.set_estop(false).expect("clear estop");

    let (st, detached_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "fixture-held-review detached job" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_resp}");
    let detached_id = detached_resp["sessionId"]
        .as_str()
        .expect("detached id")
        .to_string();

    let (st, parent_followup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/messages"),
            Some(json!({ "text": "HOLD_RESTORE_TEST parent follow-up" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_followup}");
    let hold_flag = harness.root.join("holding");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !hold_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("parent follow-up holding");

    let branches_during_parent = count_derived_branches(&harness.repo_dir);
    let worktrees_during_parent = count_derived_worktrees(&harness.data_dir);
    for action in ["handoff", "review"] {
        let (st, busy_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/{action}"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{action}: {busy_err}");
        assert_eq!(busy_err["error"]["code"], "turn_running");
    }
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_during_parent
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_during_parent
    );

    let (st, interrupted) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{interrupted}");
    let _ = wait_for_session_idle(&harness, &parent_sid).await;

    let (st, archived) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/archive"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{archived}");

    let branches_after_archive = count_derived_branches(&harness.repo_dir);
    let worktrees_after_archive = count_derived_worktrees(&harness.data_dir);
    for action in ["handoff", "review"] {
        let (st, arch_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/{action}"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{action}: {arch_err}");
        assert_eq!(arch_err["error"]["code"], "session_archived");
    }
    fs::write(
        harness.repo_dir.join("src/lib.rs"),
        "pub fn v() -> i32 { 77 }\n",
    )
    .expect("modify parent file");
    let (st, arch_restore) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{arch_restore}");
    assert_eq!(arch_restore["error"]["code"], "session_archived");
    assert_eq!(
        fs::read_to_string(harness.repo_dir.join("src/lib.rs")).expect("read parent file"),
        "pub fn v() -> i32 { 77 }\n"
    );
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_after_archive
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_after_archive
    );

    fs::write(harness.root.join("release-review"), b"go").expect("release detached handoff");
    let detached_settled = wait_for_session_idle(&harness, &detached_id).await;
    assert_eq!(detached_settled["status"], "idle");
    assert_eq!(detached_settled["autonomy"], "supervised");
    let detached_wt = PathBuf::from(
        detached_settled["worktreePath"]
            .as_str()
            .expect("detached worktree"),
    );
    assert!(detached_wt.is_dir());
    let detached_snap = db
        .load_derived_source_snapshot(&detached_id)
        .expect("detached snapshot");
    assert_eq!(
        detached_snap.last_turn.as_ref().map(|t| t.status.as_str()),
        Some("completed")
    );

    let detached_file = detached_wt.join("src/lib.rs");
    fs::write(&detached_file, "pub fn v() -> i32 { 88 }\n").expect("edit detached file");
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE sessions SET worktree_removed_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
            af_desk_db::rusqlite::params![detached_id],
        )?;
        Ok(())
    })
    .expect("mark worktree removed");
    let (st, removed_wt_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{detached_id}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{removed_wt_err}");
    assert_eq!(removed_wt_err["error"]["code"], "worktree_removed");
    assert_eq!(
        fs::read_to_string(&detached_file).expect("read detached file"),
        "pub fn v() -> i32 { 88 }\n"
    );

    let _ = fs::remove_file(harness.root.join("release-review"));
    let (st, rev_src_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "purpose": "Review continuity source",
                "cwd": harness.repo_dir,
                "input": { "text": "Prepare patch for review" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{rev_src_resp}");
    let rev_src_id = rev_src_resp["sessionId"]
        .as_str()
        .expect("rev src id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &rev_src_id).await;

    let (st, r1_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{rev_src_id}/review"),
            Some(json!({ "provider": "claude", "focus": "Round 1 check" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r1_resp}");
    let r1_id = r1_resp["sessionId"].as_str().expect("r1 id").to_string();
    let _ = wait_for_session_idle(&harness, &r1_id).await;

    let (st, r1_agy_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{r1_id}/handoff"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{r1_agy_ho}");
    assert_eq!(r1_agy_ho["error"]["code"], "capability_unavailable");

    let (st, r1_followup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{r1_id}/messages"),
            Some(json!({ "text": "fixture-held-review follow-up to abort" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r1_followup}");
    let (st, r1_int) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{r1_id}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r1_int}");
    let _ = wait_for_session_idle(&harness, &r1_id).await;

    let (st, r2_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{rev_src_id}/review"),
            Some(json!({ "provider": "claude", "focus": "Round 2 check" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r2_resp}");
    let r2_id = r2_resp["sessionId"].as_str().expect("r2 id").to_string();
    let _ = wait_for_session_idle(&harness, &r2_id).await;
    let r2_snap = db.load_derived_source_snapshot(&r2_id).expect("r2 snap");
    let r2_brief = r2_snap
        .root_items
        .iter()
        .find(|i| i["kind"] == "user_message")
        .expect("r2 brief")["input"]["text"]
        .as_str()
        .expect("r2 brief text");
    assert!(
        r2_brief.contains("Round 2 of 3"),
        "interrupted follow-up on R1 must not reset review round counter: {r2_brief}"
    );

    harness.shutdown().await;
}
