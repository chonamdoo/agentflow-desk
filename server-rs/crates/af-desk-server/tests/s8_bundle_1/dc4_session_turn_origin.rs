#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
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

const TEST_TOKEN: &str = "dc4-turn-origin-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    server: Option<RunningServer>,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-dc4-origin-{label}-{}-{seq}-{nanos}",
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
            version: "0.0.0-dc4-origin".to_string(),
            instance_id: "dc4-origin".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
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
        let harness = Self {
            root,
            data_dir,
            repo_dir,
            server: Some(server),
        };
        harness.install_provider(&bin_dir, SupportedProvider::Codex);
        harness.install_provider(&bin_dir, SupportedProvider::Claude);
        harness
    }

    fn install_provider(&self, bin_dir: &Path, provider: SupportedProvider) {
        let bin_path = bin_dir.join(provider.descriptor().binary_name);
        let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
if [ "${1:-}" = "exec" ] || [ "${2:-}" = "exec" ]; then
  printf '%s\n' '{"type":"thread.started","thread_id":"codex-th-1"}'
  printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"origin test ok"}}'
  exit 0
fi
printf '%s\n' '{"type":"result","result":"origin test ok","session_id":"claude-s-1"}'
"#;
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

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), None).expect("open db")
    }

    async fn wait_idle(&self, session_id: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let (status, snap) = self.call(Method::GET, "/api/snapshot", None).await;
            assert_eq!(status, StatusCode::OK);
            if let Some(sess) = snap["sessions"]
                .as_array()
                .and_then(|arr| arr.iter().find(|s| s["id"] == session_id))
                && matches!(
                    sess["status"].as_str().unwrap_or(""),
                    "idle" | "completed" | "failed" | "interrupted"
                )
            {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for session {session_id}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn shutdown(mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(self.root.join("data-workspaces"));
    }
}

fn run_git(dir: &Path, args: &[&str]) {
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
    assert!(out.status.success(), "git {args:?} failed");
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").expect("write lib.rs");
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-m", "initial"]);
}

fn user_items(db: &DeskDb, session_id: &str) -> Vec<(String, Option<String>)> {
    db.list_items(session_id)
        .expect("items")
        .into_iter()
        .filter(|it| it.item.get("kind").and_then(Value::as_str) == Some("user_message"))
        .map(|it| {
            (
                it.item["input"]["text"].as_str().unwrap_or("").to_string(),
                it.item["input"]
                    .get("origin")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
            )
        })
        .collect()
}

fn origin_of(items: &[(String, Option<String>)], needle: &str) -> Option<String> {
    let found: Vec<_> = items.iter().filter(|(t, _)| t.contains(needle)).collect();
    assert_eq!(
        found.len(),
        1,
        "exactly one item contains {needle:?}: {items:?}"
    );
    found[0].1.clone()
}

async fn create_project(harness: &Harness) -> String {
    init_git_repo(&harness.repo_dir);
    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "origin-demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string()
}

#[tokio::test]
async fn owner_http_entrypoints_mark_owner_and_host_entrypoints_do_not() {
    let harness = Harness::start("owner-host").await;
    let project_id = create_project(&harness).await;

    let (st, created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "origin check",
                "cwd": harness.repo_dir,
                "input": { "text": "OWNER-CREATE first turn" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();
    harness.wait_idle(&sid).await;

    let (st, body) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "OWNER-MESSAGE second turn" })),
        )
        .await;
    assert!(st.is_success(), "{body}");
    harness.wait_idle(&sid).await;

    let (st, body) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/steer"),
            Some(json!({ "text": "OWNER-STEER third turn" })),
        )
        .await;
    assert!(st.is_success(), "{body}");
    harness.wait_idle(&sid).await;

    let (st, queued) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/queue"),
            Some(json!({ "text": "OWNER-QUEUE sent now", "sender": "pm" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{queued}");
    let mid = queued["message"]["id"]
        .as_str()
        .expect("queued id")
        .to_string();
    let (st, sent) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/queue/{mid}/send-now"),
            Some(json!({})),
        )
        .await;
    assert!(st.is_success(), "{sent}");
    harness.wait_idle(&sid).await;

    let (st, side) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/side-chat"),
            Some(json!({ "question": "OWNER-SIDECHAT question" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{side}");
    let side_id = side["sessionId"].as_str().expect("side id").to_string();
    harness.wait_idle(&side_id).await;

    let (st, wake) = harness
        .call(
            Method::POST,
            "/api/orchestration/orchestrator/messages",
            Some(json!({ "text": "OWNER-WAKE orchestrator" })),
        )
        .await;
    assert!(st.is_success(), "{wake}");
    let orch_id = wake["sessionId"]
        .as_str()
        .or_else(|| wake["session"]["id"].as_str())
        .expect("orchestrator session id")
        .to_string();
    harness.wait_idle(&orch_id).await;

    let (st, handoff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "HOST-BRIEF note" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{handoff}");
    let handoff_id = handoff["sessionId"]
        .as_str()
        .expect("handoff id")
        .to_string();
    harness.wait_idle(&handoff_id).await;

    let (st, imported) = harness
        .call(
            Method::POST,
            "/api/automations/import",
            Some(json!({
                "automations": [{
                    "name": "origin automation",
                    "enabled": true,
                    "trigger": { "type": "cron", "cron": "* * * * *" },
                    "action": { "type": "prompt", "prompt": "HOST-AUTOMATION prompt" },
                    "target": { "projectId": project_id }
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{imported}");
    let auto_id = imported["imported"][0]["id"]
        .as_str()
        .expect("automation id")
        .to_string();
    let (st, run) = harness
        .call(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({ "projectId": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run}");
    let auto_sid = run["sessionId"]
        .as_str()
        .expect("automation session")
        .to_string();
    harness.wait_idle(&auto_sid).await;

    let db = harness.db();
    let main_items = user_items(&db, &sid);
    assert_eq!(
        origin_of(&main_items, "OWNER-CREATE").as_deref(),
        Some("owner")
    );
    assert_eq!(
        origin_of(&main_items, "OWNER-MESSAGE").as_deref(),
        Some("owner")
    );
    assert_eq!(
        origin_of(&main_items, "OWNER-STEER").as_deref(),
        Some("owner")
    );
    assert_eq!(
        origin_of(&main_items, "OWNER-QUEUE").as_deref(),
        Some("owner"),
        "queue rows are made by the owner HTTP endpoint and consumed by send-now"
    );
    assert_eq!(
        origin_of(&user_items(&db, &side_id), "OWNER-SIDECHAT").as_deref(),
        Some("owner")
    );
    assert_eq!(
        origin_of(&user_items(&db, &orch_id), "OWNER-WAKE").as_deref(),
        Some("owner"),
        "a user-provenance wake from the HTTP endpoint is owner input"
    );

    let handoff_items = user_items(&db, &handoff_id);
    assert!(
        handoff_items
            .iter()
            .any(|(t, _)| t.contains("HOST-BRIEF note")),
        "{handoff_items:?}"
    );
    assert!(
        handoff_items.iter().all(|(_, origin)| origin.is_none()),
        "the derived session brief is never marked as owner input: {handoff_items:?}"
    );
    assert_eq!(
        origin_of(&user_items(&db, &auto_sid), "HOST-AUTOMATION").as_deref(),
        None,
        "automation prompts are host input"
    );

    let corpus = db
        .session_owner_messages(&handoff_id)
        .expect("handoff corpus");
    assert!(corpus.is_empty());
    let main_corpus = db.session_owner_messages(&sid).expect("main corpus");
    assert_eq!(main_corpus.len(), 4);
    assert!(
        db.session_owner_messages(&auto_sid)
            .expect("automation corpus")
            .is_empty()
    );

    harness.shutdown().await;
}
