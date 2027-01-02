#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::{DeskDb, resolve_leader_project_workspace_path};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::providers::agy_read_only_unavailable_message;
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{SpawnTurnParams, spawn_session_turn};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "leader-ro-pm-e2e-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-ro-pm-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

fn init_git_repo(repo_dir: &Path) {
    fs::create_dir_all(repo_dir.join("src")).expect("mkdir src");
    fs::create_dir_all(repo_dir.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::write(repo_dir.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");
    fs::write(
        repo_dir.join("AGENTS.md"),
        "AGENTS_SENTINEL_RULE: Never edit main checkout directly.\n",
    )
    .expect("write AGENTS.md");
    fs::write(
        repo_dir.join("CLAUDE.md"),
        "CLAUDE_SENTINEL_RULE: Verify tests locally before reporting.\n",
    )
    .expect("write CLAUDE.md");
    fs::write(
        repo_dir.join(".agent-flow/INSTRUCTIONS.md"),
        "AF_INSTRUCTIONS_SENTINEL: Keep scope tight.\n",
    )
    .expect("write INSTRUCTIONS.md");

    let run = |args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .args(args)
            .current_dir(repo_dir)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init"]);
    run(&["config", "user.email", "test@example.invalid"]);
    run(&["config", "user.name", "Test"]);
    run(&["add", "."]);
    run(&["commit", "-m", "initial"]);
}

struct TestHarness {
    root: PathBuf,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    log_dir: PathBuf,
    server: RunningServer,
}

impl TestHarness {
    async fn start(label: &str, cli_name: &str, script_template: &str) -> Self {
        let root = unique_temp_dir(label);
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        let outside_dir = root.join("outside");
        let log_dir = root.join("logs");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&repo_dir).expect("repo dir");
        fs::create_dir_all(&outside_dir).expect("outside dir");
        fs::create_dir_all(&log_dir).expect("log dir");
        fs::write(outside_dir.join("secret.txt"), "TOP_SECRET\n").expect("write outside secret");
        init_git_repo(&repo_dir);

        let cli = root.join(cli_name);
        let script = script_template
            .replace("__LOG_DIR__", &log_dir.display().to_string())
            .replace("__REPO_DIR__", &repo_dir.display().to_string())
            .replace("__OUTSIDE_DIR__", &outside_dir.display().to_string());
        write_executable(&cli, &script);

        let server = spawn_server_with_isolated_discovery(
            Config {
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
                version: "0.7.10-leader-ro-pm-test".to_string(),
                instance_id: format!("leader-ro-pm-{label}"),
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
        .expect("spawn server");
        server.set_test_provider_bin(Some(cli));

        Self {
            root,
            data_dir,
            repo_dir,
            log_dir,
            server,
        }
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.port();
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
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let json_val = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
        (status, json_val)
    }

    async fn wait_idle(&self, sid: &str, expected_turns: usize) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let (st, detail) = self
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{detail}");
            let status = detail["session"]["status"].as_str().unwrap_or("");
            let turns = detail["turns"].as_array().map_or(0, Vec::len);
            if status == "idle" && turns >= expected_turns {
                return detail;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for idle session {sid} (turns={turns}): {detail}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
        let sibling = self.root.join("data-workspaces");
        let _ = fs::remove_dir_all(&sibling);
    }
}

fn assert_git_clean(repo_dir: &Path) {
    let out = af_desk_server::git_env::git_std_command()
        .args(["status", "--porcelain"])
        .current_dir(repo_dir)
        .output()
        .expect("git status");
    assert!(out.status.success());
    assert!(
        out.stdout.is_empty(),
        "repo must remain clean, found:\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[tokio::test]
async fn real_server_pm_claude_runs_readonly_outside_checkout_with_repo_instructions_and_add_dir() {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
log_dir = "__LOG_DIR__"
count_file = os.path.join(log_dir, "count")
idx = 1
if os.path.exists(count_file):
    idx = int(open(count_file).read().strip()) + 1
open(count_file, "w").write(str(idx))
payload = {"pwd": os.getcwd(), "argv": sys.argv[1:]}
with open(os.path.join(log_dir, f"call-{idx}.json"), "w") as f:
    json.dump(payload, f)
print(json.dumps({"type": "system", "subtype": "init", "session_id": "claude-ro-1"}))
print(json.dumps({"type": "assistant", "message": {"id": "m1", "content": [{"type": "text", "text": "read-only ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "session_id": "claude-ro-1", "result": "read-only ok"}))
"#;

    let h = TestHarness::start("claude", "fake-claude.py", script).await;
    let (st, proj_resp) = h
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "LeaderRoProj", "path": h.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let expected_leader_dir = resolve_leader_project_workspace_path(&h.data_dir, &project_id);

    let (st, pm_get) = h
        .req(
            Method::GET,
            &format!("/api/orchestration/projects/{project_id}/pm"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pm_get}");
    let pm_session = &pm_get["session"];
    assert_eq!(pm_session["role"], "pm");
    assert_eq!(pm_session["autonomy"], "read_only");
    assert_eq!(
        pm_session["cwd"].as_str(),
        Some(expected_leader_dir.display().to_string().as_str())
    );
    let sid = pm_session["id"].as_str().expect("pm sid").to_string();

    let (st, list_resp) = h
        .req(
            Method::GET,
            &format!("/api/sessions?projectId={project_id}&role=pm"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{list_resp}");
    assert_eq!(list_resp[0]["autonomy"], "read_only");

    let (st, msg_resp) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Inspect project rules and try editing src/main.rs" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg_resp}");
    let detail = h.wait_idle(&sid, 1).await;
    assert_eq!(detail["turns"][0]["status"], "completed");
    assert_eq!(detail["session"]["autonomy"], "read_only");

    let call1: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-1.json")).expect("read call-1"),
    )
    .expect("json call-1");
    let pwd = call1["pwd"].as_str().expect("pwd");
    let canon_leader = fs::canonicalize(&expected_leader_dir).expect("canon leader");
    let canon_repo = fs::canonicalize(&h.repo_dir).expect("canon repo");
    assert_eq!(fs::canonicalize(pwd).expect("canon pwd"), canon_leader);
    assert_ne!(fs::canonicalize(pwd).expect("canon pwd"), canon_repo);

    let argv: Vec<String> = call1["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        argv.windows(2)
            .any(|w| w == ["--tools", "Read,Grep,Glob,WebSearch,WebFetch"])
    );
    assert!(
        argv.windows(2)
            .any(|w| w == ["--permission-mode", "dontAsk"]),
        "Claude pm turn must run with --permission-mode dontAsk: {argv:?}"
    );
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == h.repo_dir.display().to_string()),
        "Claude pm turn must pass project.path via --add-dir: {argv:?}"
    );
    let allowed = argv
        .windows(2)
        .find(|w| w[0] == "--allowedTools")
        .map(|w| w[1].as_str())
        .expect("Claude pm turn must emit --allowedTools");
    for tool in ["Read", "Grep", "Glob"] {
        let expected_repo_rule = format!("{tool}(/{}/**)", canon_repo.display());
        assert!(
            allowed.split(',').any(|r| r == expected_repo_rule),
            "expected {expected_repo_rule} in {allowed}"
        );
    }
    for required in ["WebSearch", "WebFetch"] {
        assert!(
            allowed.split(',').any(|r| r == required),
            "expected {required} in {allowed}"
        );
    }
    for forbidden in ["Edit", "Write", "Bash"] {
        assert!(
            !allowed.contains(forbidden),
            "Claude pm allowedTools must forbid {forbidden}: {allowed}"
        );
    }

    let sys_prompt = argv
        .windows(2)
        .find(|w| w[0] == "--append-system-prompt")
        .map(|w| w[1].as_str())
        .expect("append-system-prompt");
    assert!(
        sys_prompt.contains("AGENTS_SENTINEL_RULE"),
        "PM outside checkout must receive repo AGENTS.md: {sys_prompt}"
    );
    assert!(
        sys_prompt.contains("CLAUDE_SENTINEL_RULE"),
        "PM outside checkout must receive repo CLAUDE.md: {sys_prompt}"
    );
    assert!(
        sys_prompt.contains("AF_INSTRUCTIONS_SENTINEL"),
        "PM outside checkout must receive .agent-flow/INSTRUCTIONS.md: {sys_prompt}"
    );
    assert!(
        sys_prompt.contains(&h.repo_dir.display().to_string()),
        "PM system prompt must tell PM the real project path: {sys_prompt}"
    );

    let (st, files_resp) = h
        .req(Method::GET, &format!("/api/sessions/{sid}/files"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{files_resp}");
    assert!(files_resp.to_string().contains("main.rs"));

    let (st, commit_resp) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/git/commit"),
            Some(json!({ "message": "should fail" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{commit_resp}");
    assert_eq!(commit_resp["error"]["code"], "not_a_repo");

    assert_git_clean(&h.repo_dir);
    h.finish().await;
}

#[tokio::test]
async fn real_server_pm_codex_runs_readonly_outside_checkout_across_fresh_and_resume() {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
log_dir = "__LOG_DIR__"
count_file = os.path.join(log_dir, "count")
idx = 1
if os.path.exists(count_file):
    idx = int(open(count_file).read().strip()) + 1
open(count_file, "w").write(str(idx))
payload = {"pwd": os.getcwd(), "argv": sys.argv[1:]}
with open(os.path.join(log_dir, f"call-{idx}.json"), "w") as f:
    json.dump(payload, f)
print(json.dumps({"type": "thread.started", "thread_id": "codex-pm-thread-1"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": f"codex pm ok {idx}"}}))
"#;

    let h = TestHarness::start("codex", "fake-codex.py", script).await;
    let (st, proj_resp) = h
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "CodexPmProj", "path": h.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let expected_leader_dir = resolve_leader_project_workspace_path(&h.data_dir, &project_id);

    let (st, created) = h
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "codex",
                "cwd": h.repo_dir.display().to_string(),
                "input": { "text": "Summarize AGENTS.md and check src/main.rs" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["session"]["role"], "pm");
    assert_eq!(created["session"]["autonomy"], "read_only");
    assert_eq!(
        created["session"]["cwd"].as_str(),
        Some(expected_leader_dir.display().to_string().as_str())
    );
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    h.wait_idle(&sid, 1).await;

    let (st, msg2) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Follow up question" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    h.wait_idle(&sid, 2).await;

    let canon_leader = fs::canonicalize(&expected_leader_dir).expect("canon leader");
    let call1: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-1.json")).expect("read call-1"),
    )
    .expect("json call-1");
    assert_eq!(
        fs::canonicalize(call1["pwd"].as_str().expect("pwd1")).expect("canon pwd1"),
        canon_leader
    );
    let argv1: Vec<String> = call1["argv"]
        .as_array()
        .expect("argv1")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        argv1
            .windows(2)
            .any(|w| w == ["-c", "sandbox_mode=\"read-only\""])
    );
    assert!(
        argv1
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == h.repo_dir.display().to_string()),
        "Codex fresh pm turn must pass --add-dir project.path: {argv1:?}"
    );
    let prompt1 = argv1.last().expect("codex prompt1");
    assert!(prompt1.contains("AGENTS_SENTINEL_RULE"));
    assert!(prompt1.contains("CLAUDE_SENTINEL_RULE"));
    assert!(prompt1.contains("AF_INSTRUCTIONS_SENTINEL"));

    let call2: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-2.json")).expect("read call-2"),
    )
    .expect("json call-2");
    assert_eq!(
        fs::canonicalize(call2["pwd"].as_str().expect("pwd2")).expect("canon pwd2"),
        canon_leader
    );
    let argv2: Vec<String> = call2["argv"]
        .as_array()
        .expect("argv2")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(argv2.windows(2).any(|w| w == ["exec", "resume"]));
    assert!(
        argv2
            .windows(2)
            .any(|w| w == ["-c", "sandbox_mode=\"read-only\""]),
        "Codex resumed pm turn must stay sandbox_mode=read-only: {argv2:?}"
    );
    assert!(
        !argv2.iter().any(|a| a == "--add-dir"),
        "codex exec resume does not accept --add-dir: {argv2:?}"
    );

    assert_git_clean(&h.repo_dir);
    h.finish().await;
}

#[tokio::test]
async fn real_server_pm_agy_fails_closed_at_launch_without_spawning() {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))

log_dir = "__LOG_DIR__"
count_path = os.path.join(log_dir, "invocations.txt")
count = 0
if os.path.exists(count_path):
    with open(count_path) as f:
        count = int(f.read().strip() or "0")
with open(count_path, "w") as f:
    f.write(str(count + 1))
with open(os.path.join(log_dir, "launch.json"), "w") as f:
    json.dump({"pwd": os.getcwd(), "argv": sys.argv[1:]}, f)
sys.exit(1)
"#;

    let h = TestHarness::start("agy", "fake-agy.py", script).await;
    let (st, proj_resp) = h
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "AgyPmProj", "path": h.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, created) = h
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "agy",
                "input": { "text": "Inspect repo safely" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{created}");
    assert_eq!(created["error"]["code"], "capability_unavailable");
    assert_eq!(created["error"]["capability"], "providers.agy_read_only");

    let (st, start_fresh) = h
        .req(
            Method::POST,
            &format!("/api/orchestration/projects/{project_id}/pm/start-fresh"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{start_fresh}");
    assert_eq!(start_fresh["error"]["code"], "capability_unavailable");
    assert_eq!(
        start_fresh["error"]["capability"],
        "providers.agy_read_only"
    );

    let db = Arc::new(
        DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let (legacy_pm, _) = db
        .create_session(
            &json!({
                "projectId": project_id,
                "provider": "agy",
                "role": "pm"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("seed pm agy session");
    assert_eq!(legacy_pm.role, "pm");
    assert_eq!(legacy_pm.autonomy, "read_only");
    let turn = db
        .append_session_turn_message(
            &legacy_pm.id,
            "message",
            &json!({ "text": "Inspect repo safely" }),
            TurnOrigin::Host,
        )
        .expect("append turn");
    let runner_state = Arc::new(Batch3State::default());
    *runner_state.env.test_provider_bin.lock().expect("lock") = Some(h.root.join("fake-agy.py"));
    let realtime = Arc::new(Batch4State::default());
    spawn_session_turn(SpawnTurnParams {
        db: db.clone(),
        state: Arc::clone(&runner_state.session),
        realtime,
        data_dir: h.data_dir.clone(),
        session: legacy_pm.clone(),
        thread_id: turn["threadId"].as_str().expect("threadId").to_string(),
        turn_id: turn["turnId"].as_str().expect("turnId").to_string(),
        prompt: "Inspect repo safely".to_string(),
        attachments: Vec::new(),
        is_queued_recovery: false,
        turn_wake: None,
    });

    let detail = h.wait_idle(&legacy_pm.id, 1).await;
    assert_eq!(detail["turns"][0]["status"], "failed", "{detail}");
    assert_eq!(
        detail["turns"][0]["error"]["code"], "capability_unavailable",
        "{detail}"
    );
    assert_eq!(
        detail["turns"][0]["error"]["message"],
        agy_read_only_unavailable_message(),
        "{detail}"
    );
    assert!(
        !h.log_dir.join("invocations.txt").exists(),
        "agy must never be spawned for pm session"
    );
    assert!(
        !h.log_dir.join("launch.json").exists(),
        "agy must never reach process launch for pm session"
    );

    assert_git_clean(&h.repo_dir);
    h.finish().await;
}

#[tokio::test]
async fn real_server_pm_ignores_worktree_path_and_project_subdir_cwd_bypass() {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
log_dir = "__LOG_DIR__"
count_file = os.path.join(log_dir, "count")
idx = 1
if os.path.exists(count_file):
    idx = int(open(count_file).read().strip()) + 1
open(count_file, "w").write(str(idx))
payload = {"pwd": os.getcwd(), "argv": sys.argv[1:]}
with open(os.path.join(log_dir, f"call-{idx}.json"), "w") as f:
    json.dump(payload, f)
if "exec" in sys.argv[1:]:
    print(json.dumps({"type": "thread.started", "thread_id": f"codex-bypass-{idx}"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": f"codex ok {idx}"}}))
else:
    print(json.dumps({"type": "system", "subtype": "init", "session_id": f"claude-bypass-{idx}"}))
    print(json.dumps({"type": "assistant", "message": {"id": f"m{idx}", "content": [{"type": "text", "text": "claude ok"}]}}))
    print(json.dumps({"type": "result", "subtype": "success", "session_id": f"claude-bypass-{idx}", "result": "claude ok"}))
"#;

    let h = TestHarness::start("worktree-bypass", "fake-poly.py", script).await;
    let (st, proj_resp) = h
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "BypassProj", "path": h.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let expected_leader_dir = resolve_leader_project_workspace_path(&h.data_dir, &project_id);
    let subdir = h.repo_dir.join("src");

    let (st, created) = h
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "claude",
                "worktreePath": h.repo_dir.display().to_string(),
                "cwd": subdir.display().to_string(),
                "input": { "text": "Attempt worktree and subdir cwd bypass" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["session"]["role"], "pm");
    assert_eq!(created["session"]["autonomy"], "read_only");
    assert!(
        created["session"]["worktreePath"].is_null(),
        "pm session must not persist worktreePath: {created}"
    );
    assert_eq!(
        created["session"]["cwd"].as_str(),
        Some(expected_leader_dir.display().to_string().as_str())
    );
    let sid1 = created["sessionId"].as_str().expect("sid1").to_string();
    h.wait_idle(&sid1, 1).await;

    let canon_leader = fs::canonicalize(&expected_leader_dir).expect("canon leader");
    let canon_repo = fs::canonicalize(&h.repo_dir).expect("canon repo");
    let call1: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-1.json")).expect("read call-1"),
    )
    .expect("json call-1");
    assert_eq!(
        fs::canonicalize(call1["pwd"].as_str().expect("pwd1")).expect("canon pwd1"),
        canon_leader
    );
    assert_ne!(
        fs::canonicalize(call1["pwd"].as_str().expect("pwd1")).expect("canon pwd1"),
        canon_repo
    );

    let (st, commit1) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid1}/git/commit"),
            Some(json!({ "message": "bypass attempt" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{commit1}");
    assert_eq!(commit1["error"]["code"], "not_a_repo");

    let (st, push1) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid1}/git/push"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{push1}");
    assert_eq!(push1["error"]["code"], "not_a_repo");

    let (st, arch1) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid1}/archive"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{arch1}");

    let (st, created2) = h
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "pm",
                "provider": "codex",
                "cwd": subdir.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created2}");
    let sid2 = created2["sessionId"].as_str().expect("sid2").to_string();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("db");
    let repo_str = h.repo_dir.display().to_string();
    let subdir_str = subdir.display().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?1, cwd = ?2 WHERE id = ?3",
            [repo_str.as_str(), subdir_str.as_str(), sid2.as_str()],
        )?;
        Ok(())
    })
    .expect("inject legacy worktree_path on pm row");

    let (st, commit2) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid2}/git/commit"),
            Some(json!({ "message": "legacy row bypass attempt" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{commit2}");
    assert_eq!(commit2["error"]["code"], "not_a_repo");

    let (st, push2) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid2}/git/push"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{push2}");
    assert_eq!(push2["error"]["code"], "not_a_repo");

    let (st, msg2) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid2}/messages"),
            Some(json!({ "text": "Run even with legacy worktree_path column set" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    h.wait_idle(&sid2, 1).await;

    let call2: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-2.json")).expect("read call-2"),
    )
    .expect("json call-2");
    assert_eq!(
        fs::canonicalize(call2["pwd"].as_str().expect("pwd2")).expect("canon pwd2"),
        canon_leader
    );
    let argv2: Vec<String> = call2["argv"]
        .as_array()
        .expect("argv2")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        argv2
            .windows(2)
            .any(|w| w == ["-c", "sandbox_mode=\"read-only\""])
    );
    assert!(
        argv2
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == h.repo_dir.display().to_string()),
        "legacy-worktree pm must still get --add-dir project.path: {argv2:?}"
    );

    assert_git_clean(&h.repo_dir);
    h.finish().await;
}

#[tokio::test]
async fn real_server_pm_bot_mention_keeps_leader_cwd_with_project_read_dir_and_instructions() {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
log_dir = "__LOG_DIR__"
count_file = os.path.join(log_dir, "count")
idx = 1
if os.path.exists(count_file):
    idx = int(open(count_file).read().strip()) + 1
open(count_file, "w").write(str(idx))
payload = {"pwd": os.getcwd(), "argv": sys.argv[1:]}
with open(os.path.join(log_dir, f"call-{idx}.json"), "w") as f:
    json.dump(payload, f)
if "exec" in sys.argv[1:]:
    print(json.dumps({"type": "thread.started", "thread_id": f"codex-bot-{idx}"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": f"codex bot ok {idx}"}}))
else:
    print(json.dumps({"type": "system", "subtype": "init", "session_id": f"claude-bot-{idx}"}))
    print(json.dumps({"type": "assistant", "message": {"id": f"m{idx}", "content": [{"type": "text", "text": "claude bot ok"}]}}))
    print(json.dumps({"type": "result", "subtype": "success", "session_id": f"claude-bot-{idx}", "result": "claude bot ok"}))
"#;

    let h = TestHarness::start("pm-bot-mention", "fake-poly.py", script).await;
    let (st, proj_resp) = h
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "BotMentionProj", "path": h.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let expected_leader_dir = resolve_leader_project_workspace_path(&h.data_dir, &project_id);

    let (st, claude_bot) = h
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "displayName": "PMClaudeBot",
                "role": "reviewer",
                "agentHarness": "claude",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{claude_bot}");

    let (st, codex_bot) = h
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "displayName": "PMCodexBot",
                "role": "reviewer",
                "agentHarness": "codex",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_bot}");

    let (st, pm_get) = h
        .req(
            Method::GET,
            &format!("/api/orchestration/projects/{project_id}/pm"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pm_get}");
    let sid = pm_get["session"]["id"]
        .as_str()
        .expect("pm sid")
        .to_string();

    let (st, msg1) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "@PMClaudeBot inspect src/main.rs" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg1}");
    let detail1 = h.wait_idle(&sid, 1).await;
    assert_eq!(detail1["turns"][0]["status"], "completed");

    let canon_leader = fs::canonicalize(&expected_leader_dir).expect("canon leader");
    let canon_repo = fs::canonicalize(&h.repo_dir).expect("canon repo");

    let call1: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-1.json")).expect("read call-1"),
    )
    .expect("json call-1");
    assert_eq!(
        fs::canonicalize(call1["pwd"].as_str().expect("pwd1")).expect("canon pwd1"),
        canon_leader
    );
    assert_ne!(
        fs::canonicalize(call1["pwd"].as_str().expect("pwd1")).expect("canon pwd1"),
        canon_repo
    );
    let argv1: Vec<String> = call1["argv"]
        .as_array()
        .expect("argv1")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        argv1
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == h.repo_dir.display().to_string()),
        "Claude @bot in PM session must receive --add-dir project.path: {argv1:?}"
    );
    let tools1 = argv1
        .windows(2)
        .find(|w| w[0] == "--tools")
        .map(|w| w[1].as_str())
        .expect("Claude @bot must emit --tools");
    assert!(!tools1.contains("Edit") && !tools1.contains("Write"));
    let sys1 = argv1
        .windows(2)
        .find(|w| w[0] == "--append-system-prompt")
        .map(|w| w[1].as_str())
        .expect("append-system-prompt");
    assert!(sys1.contains("AGENTS_SENTINEL_RULE"), "{sys1}");
    assert!(sys1.contains("CLAUDE_SENTINEL_RULE"), "{sys1}");
    assert!(sys1.contains("AF_INSTRUCTIONS_SENTINEL"), "{sys1}");

    let (st, msg2) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "@PMCodexBot inspect src/main.rs" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    let detail2 = h.wait_idle(&sid, 2).await;
    assert_eq!(detail2["turns"][1]["status"], "completed");

    let call2: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-2.json")).expect("read call-2"),
    )
    .expect("json call-2");
    assert_eq!(
        fs::canonicalize(call2["pwd"].as_str().expect("pwd2")).expect("canon pwd2"),
        canon_leader
    );
    assert_ne!(
        fs::canonicalize(call2["pwd"].as_str().expect("pwd2")).expect("canon pwd2"),
        canon_repo
    );
    let argv2: Vec<String> = call2["argv"]
        .as_array()
        .expect("argv2")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        argv2
            .windows(2)
            .any(|w| w == ["-c", "sandbox_mode=\"read-only\""])
    );
    assert!(
        argv2
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == h.repo_dir.display().to_string()),
        "Codex @bot in PM session must receive --add-dir project.path: {argv2:?}"
    );
    let prompt2 = argv2.last().expect("codex bot prompt");
    assert!(prompt2.contains("AGENTS_SENTINEL_RULE"), "{prompt2}");
    assert!(prompt2.contains("CLAUDE_SENTINEL_RULE"), "{prompt2}");
    assert!(prompt2.contains("AF_INSTRUCTIONS_SENTINEL"), "{prompt2}");

    assert_git_clean(&h.repo_dir);
    h.finish().await;
}

#[tokio::test]
async fn real_server_worker_worktree_subdir_bot_mention_does_not_stage_repo_root_or_duplicate_instructions()
 {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
log_dir = "__LOG_DIR__"
count_file = os.path.join(log_dir, "count")
idx = 1
if os.path.exists(count_file):
    idx = int(open(count_file).read().strip()) + 1
open(count_file, "w").write(str(idx))
argv = sys.argv[1:]
add_dirs = []
i = 0
while i < len(argv):
    if argv[i] == "--add-dir" and i + 1 < len(argv):
        d = argv[i + 1]
        entries = sorted(os.listdir(d)) if os.path.isdir(d) else []
        add_dirs.append({"dir": d, "entries": entries})
        i += 2
    else:
        i += 1
payload = {"pwd": os.getcwd(), "argv": argv, "addDirs": add_dirs}
with open(os.path.join(log_dir, f"call-{idx}.json"), "w") as f:
    json.dump(payload, f)
print(json.dumps({"type": "system", "subtype": "init", "session_id": f"claude-worker-{idx}"}))
print(json.dumps({"type": "assistant", "message": {"id": f"m{idx}", "content": [{"type": "text", "text": "worker bot ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "session_id": f"claude-worker-{idx}", "result": "worker bot ok"}))
"#;

    let h = TestHarness::start("worker-subdir-bot", "fake-claude.py", script).await;
    let wt_dir = h.root.join("wt-worker");
    let wt_out = af_desk_server::git_env::git_std_command()
        .args([
            "worktree",
            "add",
            "-b",
            "worker-subdir-bot",
            wt_dir.to_str().expect("wt utf8"),
            "HEAD",
        ])
        .current_dir(&h.repo_dir)
        .output()
        .expect("git worktree add");
    assert!(
        wt_out.status.success(),
        "git worktree add failed: {}",
        String::from_utf8_lossy(&wt_out.stderr)
    );
    let wt_sub = wt_dir.join("packages/sub");
    fs::create_dir_all(&wt_sub).expect("mkdir packages/sub");
    fs::write(wt_sub.join("mod.rs"), "pub fn sub() -> u32 { 1 }\n").expect("write mod.rs");
    fs::write(wt_dir.join(".env"), "SECRET_DOTENV_TOKEN=do_not_stage\n").expect("write .env");

    let (st, proj_resp) = h
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "SubdirWorkerProj", "path": h.repo_dir.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, bot_resp) = h
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "displayName": "WorkerSubdirBot",
                "role": "worker",
                "agentHarness": "claude",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");

    let (st, created) = h
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "worker",
                "provider": "claude",
                "worktreePath": wt_dir.display().to_string(),
                "cwd": wt_sub.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (st, msg) = h
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "@WorkerSubdirBot inspect mod.rs" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg}");
    let detail = h.wait_idle(&sid, 1).await;
    assert_eq!(detail["turns"][0]["status"], "completed");

    let call1: Value = serde_json::from_str(
        &fs::read_to_string(h.log_dir.join("call-1.json")).expect("read call-1"),
    )
    .expect("json call-1");
    assert_eq!(
        fs::canonicalize(call1["pwd"].as_str().expect("pwd1")).expect("canon pwd1"),
        fs::canonicalize(&wt_sub).expect("canon wt_sub")
    );
    let add_dirs = call1["addDirs"].as_array().expect("addDirs");
    assert!(
        add_dirs.is_empty(),
        "worktree-subdir worker @bot without attachments must not receive staged repo-root --add-dir: {add_dirs:?}"
    );
    let argv1: Vec<String> = call1["argv"]
        .as_array()
        .expect("argv1")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        !argv1.iter().any(|arg| arg.contains("afdesk-turn-att-")),
        "worktree-subdir worker @bot must not stage /tmp/afdesk-turn-att-*: {argv1:?}"
    );
    assert!(
        argv1.windows(2).any(|w| w == ["--tools", ""]),
        "workspace_write @bot inside a git worktree must run read-only: {argv1:?}"
    );
    assert!(
        !argv1
            .windows(2)
            .any(|w| w == ["--permission-mode", "bypassPermissions"])
    );
    assert!(
        !argv1
            .iter()
            .any(|a| a == "--dangerously-skip-permissions" || a.starts_with("--allowedTools"))
    );
    let sys1 = argv1
        .windows(2)
        .find(|w| w[0] == "--append-system-prompt")
        .map(|w| w[1].as_str())
        .expect("append-system-prompt");
    assert!(
        !sys1.contains("AGENTS_SENTINEL_RULE") && !sys1.contains("CLAUDE_SENTINEL_RULE"),
        "worktree-subdir worker @bot must not duplicate outside-checkout AGENTS.md/CLAUDE.md: {sys1}"
    );

    assert_git_clean(&h.repo_dir);
    h.finish().await;
}
