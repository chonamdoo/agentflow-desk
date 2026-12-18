#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::migrate::DbError;
use af_desk_db::write_sessions::is_resume_poisoning_failure_code;
use af_desk_db::{
    AF_DELEGATION_STATUS_DONE_VERIFIED, AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_RUNNING,
    CreateAfDelegationInput, DeskDb, UpdateAfDelegationStatusInput,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::features::af_cli::delegation::{
    AfDelegationPollContext, DelegationOrigin, poll_af_delegation_until_terminal,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{extract_cli_error, retry_queue_drain_db};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-audit-{label}-{}-{seq}-{nanos}",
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

const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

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

async fn spawn_test_server(root: &Path, fake_cli: Option<PathBuf>) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock-home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock home");
    let srv = spawn_server_with_isolated_discovery(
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
            version: "audit-test".to_string(),
            instance_id: "audit-test".to_string(),
            attach_port: None,
            headless_host: true,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(fake_cli);
    srv
}

async fn wait_for_session_status(port: u16, sid: &str, target: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, snap) = http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
        if snap["session"]["status"].as_str() == Some(target) {
            return snap;
        }
        assert!(
            Instant::now() < deadline,
            "session {sid} did not reach status {target}, last: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[test]
fn p0_1_poll_timeout_failed_delegation_stays_failed_and_rejects_late_done_verified() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let created = db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: Some("del-timeout-reconcile".to_string()),
            request_id: "33333333-3333-4333-8333-333333333333".to_string(),
            bot_id: "bot-coder".to_string(),
            run_id: "room:r1:c1".to_string(),
            step_id: "af_delegate:1".to_string(),
            repo_id: "proj-1".to_string(),
            task: "Long task".to_string(),
            taint: false,
            af_run_id: Some("af-run-1".to_string()),
            status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("create delegation");

    let (_, timed_out) = db
        .update_af_delegation_status(&UpdateAfDelegationStatusInput {
            delegation_id: created.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_FAILED.to_string(),
            af_run_id: Some("af-run-1".to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({
                "afRunId": "af-run-1",
                "terminalStatus": "failed",
                "reason": "delegation_poll_timeout"
            })),
        })
        .expect("mark poll timeout");
    assert!(timed_out);

    let done_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let late_done = db.update_af_delegation_status(&UpdateAfDelegationStatusInput {
        delegation_id: created.delegation_id.clone(),
        status: AF_DELEGATION_STATUS_DONE_VERIFIED.to_string(),
        af_run_id: Some("af-run-1".to_string()),
        run_done_event_sha256: Some(done_sha.to_string()),
        tamper_verdict_sha256: None,
        receipt_json: None,
    });
    assert!(late_done.is_err());
    assert_eq!(
        db.get_af_delegation(&created.delegation_id)
            .expect("reload")
            .status,
        AF_DELEGATION_STATUS_FAILED
    );

    let real_fail = db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: Some("del-real-fail".to_string()),
            request_id: "44444444-4444-4444-8444-444444444444".to_string(),
            bot_id: "bot-coder".to_string(),
            run_id: "room:r1:c2".to_string(),
            step_id: "af_delegate:2".to_string(),
            repo_id: "proj-1".to_string(),
            task: "Real fail".to_string(),
            taint: false,
            af_run_id: Some("af-run-2".to_string()),
            status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("create real fail delegation");
    let (_, failed_ok) = db
        .update_af_delegation_status(&UpdateAfDelegationStatusInput {
            delegation_id: real_fail.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_FAILED.to_string(),
            af_run_id: Some("af-run-2".to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "reason": "refused:dirty_leader" })),
        })
        .expect("mark real fail");
    assert!(failed_ok);
    let (still_failed, changed_after_real_fail) = db
        .update_af_delegation_status(&UpdateAfDelegationStatusInput {
            delegation_id: real_fail.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            af_run_id: Some("af-run-2".to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: None,
        })
        .expect("real fail stays immutable");
    assert!(!changed_after_real_fail);
    assert_eq!(still_failed.status, AF_DELEGATION_STATUS_FAILED);
}

#[tokio::test]
async fn p0_1_poller_pauses_clock_during_needs_you_and_keeps_tracking_live_run_past_max_wait() {
    let tmp = TempDirGuard::new("deleg-poller");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    db.create_project(&json!({
        "id": "proj-poller",
        "name": "Poller Repo",
        "path": repo.display().to_string(),
        "defaultBranch": "main"
    }))
    .expect("create project");
    db.create_bot(&json!({
        "botId": "bot-poller",
        "slug": "poller",
        "displayName": "폴러",
        "role": "coding"
    }))
    .expect("create bot");

    let run_done_line = r#"{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{"agent_flow.run_id":"af-run-live","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}"#;
    let done_sha = format!("{:x}", Sha256::digest(run_done_line.as_bytes()));
    let count_file = root.join("poll-count.txt");
    let fake_af = root.join("fake-af-poller.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
proj=""
prev=""
mode=board
for a in "$@"; do
  if [ "$prev" = "--project" ]; then proj="$a"; fi
  if [ "$a" = "--summary" ]; then mode=summary; fi
  if [ "$a" = "--watch" ]; then mode=watch; fi
  prev="$a"
done
if [ "$mode" = summary ]; then
  printf '{{"summary":{{"sha":"3a263970ff7ca79fac188e4886611690f2e6beaf","base_oid":"3a263970ff7ca79fac188e4886611690f2e6beaf","verify":[]}}}}\n'
  exit 0
fi
if [ "$mode" = watch ]; then
  printf '%s\n' '{1}'
  exit 0
fi
COUNT_FILE="{0}"
N=0
if [ -f "$COUNT_FILE" ]; then
  N=$(cat "$COUNT_FILE")
fi
N=$((N + 1))
printf '%s' "$N" > "$COUNT_FILE"
if [ "$N" -le 5 ]; then
  printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-live","desired":"live","card_state":"NEEDS_YOU","waiting_on":"user"}}]}}\n' "$proj"
elif [ "$N" -le 11 ]; then
  printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-live","desired":"live","card_state":"RUNNING","waiting_on":"none"}}]}}\n' "$proj"
else
  printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-live","desired":"done","branch":"af/live","worktree":"/tmp/wt-live"}}]}}\n' "$proj"
fi
"#,
        count_file.display(),
        run_done_line
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_string_pretty(&json!({
            "schema": 1,
            "af": { "path": fake_af.display().to_string() }
        }))
        .expect("lock json"),
    )
    .expect("write lock");

    let del = db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: Some("del-live-wait".to_string()),
            request_id: "55555555-5555-4555-8555-555555555555".to_string(),
            bot_id: "bot-poller".to_string(),
            run_id: "bot:bot-poller:run-1".to_string(),
            step_id: "af_delegate:1".to_string(),
            repo_id: "proj-poller".to_string(),
            task: "Survive NeedsYou and long run".to_string(),
            taint: false,
            af_run_id: Some("af-run-live".to_string()),
            status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("create delegation");

    let realtime = Arc::new(Batch4State::default());
    tokio::time::timeout(
        Duration::from_secs(10),
        poll_af_delegation_until_terminal(
            AfDelegationPollContext {
                db: Arc::clone(&db),
                realtime,
                data_dir,
                project_id: "proj-poller".to_string(),
                project_name: "Poller Repo".to_string(),
                project_path: repo,
                delegation_id: del.delegation_id.clone(),
                request_id: del.request_id.clone(),
                af_run_id: "af-run-live".to_string(),
                initial_status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                initial_branch: Some("af/live".to_string()),
                initial_worktree: Some("/tmp/wt-live".to_string()),
                origin: DelegationOrigin::Bot {
                    bot_id: "bot-poller".to_string(),
                    conversation_id: Some("conv-poller".to_string()),
                },
                shutdown_rx: None,
            },
            Duration::from_millis(20),
            Duration::from_millis(60),
            Duration::from_secs(120),
        ),
    )
    .await
    .expect("live poller must complete within timeout");

    let final_rec = db
        .get_af_delegation(&del.delegation_id)
        .expect("get final delegation");
    assert_eq!(final_rec.status, AF_DELEGATION_STATUS_DONE_VERIFIED);
    assert_eq!(
        final_rec.run_done_event_sha256.as_deref(),
        Some(done_sha.as_str())
    );
}

#[tokio::test]
async fn p0_1_poller_terminates_cleanly_when_af_run_is_permanently_missing() {
    let tmp = TempDirGuard::new("deleg-missing");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    db.create_project(&json!({
        "id": "proj-missing",
        "name": "Missing Repo",
        "path": repo.display().to_string(),
        "defaultBranch": "main"
    }))
    .expect("create project");
    db.create_bot(&json!({
        "botId": "bot-missing",
        "slug": "missing",
        "displayName": "미싱",
        "role": "coding"
    }))
    .expect("create bot");

    let fake_af = root.join("fake-af-missing.sh");
    fs::write(
        &fake_af,
        "#!/bin/sh\nprintf '{\"schema\":\"af-board/1\",\"runs\":[],\"requests\":[]}\\n'\n",
    )
    .expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_string_pretty(&json!({
            "schema": 1,
            "af": { "path": fake_af.display().to_string() }
        }))
        .expect("lock json"),
    )
    .expect("write lock");

    let del = db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: Some("del-missing-run".to_string()),
            request_id: "66666666-6666-4666-8666-666666666666".to_string(),
            bot_id: "bot-missing".to_string(),
            run_id: "bot:bot-missing:run-1".to_string(),
            step_id: "af_delegate:1".to_string(),
            repo_id: "proj-missing".to_string(),
            task: "Purged run".to_string(),
            taint: false,
            af_run_id: Some("af-run-purged".to_string()),
            status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("create delegation");

    let realtime = Arc::new(Batch4State::default());
    tokio::time::timeout(
        Duration::from_secs(10),
        poll_af_delegation_until_terminal(
            AfDelegationPollContext {
                db: Arc::clone(&db),
                realtime,
                data_dir,
                project_id: "proj-missing".to_string(),
                project_name: "Missing Repo".to_string(),
                project_path: repo,
                delegation_id: del.delegation_id.clone(),
                request_id: del.request_id.clone(),
                af_run_id: "af-run-purged".to_string(),
                initial_status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                initial_branch: None,
                initial_worktree: None,
                origin: DelegationOrigin::Bot {
                    bot_id: "bot-missing".to_string(),
                    conversation_id: Some("conv-missing".to_string()),
                },
                shutdown_rx: None,
            },
            Duration::from_millis(15),
            Duration::from_millis(40),
            Duration::from_secs(120),
        ),
    )
    .await
    .expect("missing run poller must terminate cleanly");

    let final_rec = db
        .get_af_delegation(&del.delegation_id)
        .expect("get final delegation");
    assert_eq!(final_rec.status, AF_DELEGATION_STATUS_FAILED);
    assert_eq!(
        final_rec
            .receipt_json
            .as_ref()
            .and_then(|v| v["reason"].as_str()),
        Some("af_run_missing")
    );
}

#[tokio::test]
async fn p0_1_poller_survives_brief_transient_outage_after_max_wait_and_completes_done_verified() {
    let tmp = TempDirGuard::new("deleg-blip");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    db.create_project(&json!({
        "id": "proj-blip",
        "name": "Blip Repo",
        "path": repo.display().to_string(),
        "defaultBranch": "main"
    }))
    .expect("create project");
    db.create_bot(&json!({
        "botId": "bot-blip",
        "slug": "blip",
        "displayName": "블립",
        "role": "coding"
    }))
    .expect("create bot");

    let run_done_line = r#"{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{"agent_flow.run_id":"af-run-blip","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}"#;
    let done_sha = format!("{:x}", Sha256::digest(run_done_line.as_bytes()));
    let count_file = root.join("blip-count.txt");
    let fake_af = root.join("fake-af-blip.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
proj=""
prev=""
mode=board
for a in "$@"; do
  if [ "$prev" = "--project" ]; then proj="$a"; fi
  if [ "$a" = "--summary" ]; then mode=summary; fi
  if [ "$a" = "--watch" ]; then mode=watch; fi
  prev="$a"
done
if [ "$mode" = summary ]; then
  printf '{{"summary":{{"sha":"3a263970ff7ca79fac188e4886611690f2e6beaf","base_oid":"3a263970ff7ca79fac188e4886611690f2e6beaf","verify":[]}}}}\n'
  exit 0
fi
if [ "$mode" = watch ]; then
  printf '%s\n' '{1}'
  exit 0
fi
COUNT_FILE="{0}"
N=0
if [ -f "$COUNT_FILE" ]; then
  N=$(cat "$COUNT_FILE")
fi
N=$((N + 1))
printf '%s' "$N" > "$COUNT_FILE"
if [ "$N" -le 30 ]; then
  printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-blip","desired":"live","card_state":"RUNNING","waiting_on":"none"}}]}}\n' "$proj"
elif [ "$N" -le 35 ]; then
  exit 1
else
  printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-blip","desired":"done","branch":"af/blip","worktree":"/tmp/wt-blip"}}]}}\n' "$proj"
fi
"#,
        count_file.display(),
        run_done_line
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_string_pretty(&json!({
            "schema": 1,
            "af": { "path": fake_af.display().to_string() }
        }))
        .expect("lock json"),
    )
    .expect("write lock");

    let del = db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: Some("del-blip-run".to_string()),
            request_id: "77777777-7777-4777-8777-777777777777".to_string(),
            bot_id: "bot-blip".to_string(),
            run_id: "bot:bot-blip:run-1".to_string(),
            step_id: "af_delegate:1".to_string(),
            repo_id: "proj-blip".to_string(),
            task: "Long run with brief transient status outage".to_string(),
            taint: false,
            af_run_id: Some("af-run-blip".to_string()),
            status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("create delegation");

    let realtime = Arc::new(Batch4State::default());
    tokio::time::timeout(
        Duration::from_secs(10),
        poll_af_delegation_until_terminal(
            AfDelegationPollContext {
                db: Arc::clone(&db),
                realtime,
                data_dir,
                project_id: "proj-blip".to_string(),
                project_name: "Blip Repo".to_string(),
                project_path: repo,
                delegation_id: del.delegation_id.clone(),
                request_id: del.request_id.clone(),
                af_run_id: "af-run-blip".to_string(),
                initial_status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                initial_branch: Some("af/blip".to_string()),
                initial_worktree: Some("/tmp/wt-blip".to_string()),
                origin: DelegationOrigin::Bot {
                    bot_id: "bot-blip".to_string(),
                    conversation_id: Some("conv-blip".to_string()),
                },
                shutdown_rx: None,
            },
            Duration::from_millis(10),
            Duration::from_millis(450),
            Duration::from_secs(120),
        ),
    )
    .await
    .expect("blip poller must complete within timeout");

    let final_rec = db
        .get_af_delegation(&del.delegation_id)
        .expect("get final delegation");
    assert_eq!(
        final_rec.status, AF_DELEGATION_STATUS_DONE_VERIFIED,
        "brief transient outage after max_wait must not falsely fail live run: {final_rec:?}"
    );
    assert_eq!(
        final_rec.run_done_event_sha256.as_deref(),
        Some(done_sha.as_str())
    );
}

#[tokio::test]
async fn repeated_archive_never_deletes_a_same_path_same_head_replacement() {
    let tmp = TempDirGuard::new("replacement");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let worktree = root.join("wt");
    let worktree_str = worktree.to_str().expect("wt path");
    let add_worktree = || {
        run_git_sync(
            &repo,
            &["worktree", "add", "--detach", worktree_str, "HEAD"],
        )
    };
    add_worktree();

    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "replacement", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj["project"]["id"],
            "role": "worker",
            "provider": "claude",
            "cwd": worktree_str
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let session_id = sess["sessionId"].as_str().expect("session id");
    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![session_id, worktree_str],
        )?;
        Ok(())
    })
    .expect("set worktree_path");

    let archive = format!("/api/sessions/{session_id}/archive");
    let (st_first, first) = http_req(port, Method::POST, &archive, None).await;
    assert_eq!(st_first, StatusCode::OK);
    assert_eq!(first["worktree"]["status"], "removed", "{first}");
    assert!(first["worktree"]["message"].is_null(), "{first}");
    assert!(!worktree.exists());

    add_worktree();
    let (st_second, second) = http_req(port, Method::POST, &archive, None).await;
    assert_eq!(st_second, StatusCode::OK);
    assert_eq!(second["worktree"]["status"], "none", "{second}");
    assert!(worktree.join("README.md").exists());
    srv.shutdown().await;
}

#[tokio::test]
async fn archive_preserves_legacy_and_replaced_worktrees() {
    let tmp = TempDirGuard::new("unproven");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "unproven", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");

    for legacy in [true, false] {
        let worktree = root.join(format!("wt-legacy-{legacy}"));
        let worktree_str = worktree.to_str().expect("wt path");
        let add = [
            "worktree",
            "add",
            "--force",
            "--detach",
            worktree_str,
            "HEAD",
        ];
        run_git_sync(&repo, &add);
        let mut body = json!({
            "projectId": proj["project"]["id"],
            "role": "worker",
            "provider": "claude",
            "cwd": repo.display().to_string()
        });
        if !legacy {
            body["cwd"] = json!(worktree_str);
            body["worktreePath"] = json!(worktree_str);
        }
        let (st_sess, sess) = http_req(port, Method::POST, "/api/sessions", Some(body)).await;
        assert_eq!(st_sess, StatusCode::CREATED);
        let session_id = sess["sessionId"].as_str().expect("session id");
        if legacy {
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
                    af_desk_db::rusqlite::params![session_id, worktree_str],
                )?;
                Ok(())
            })
            .expect("legacy worktree_path");
        } else {
            fs::rename(&worktree, root.join("original")).expect("move original");
            run_git_sync(&repo, &add);
        }

        let archive = format!("/api/sessions/{session_id}/archive");
        let (st_archive, archived) = http_req(port, Method::POST, &archive, None).await;

        assert_eq!(st_archive, StatusCode::OK);
        assert_eq!(
            archived["worktree"]["status"], "kept_changes",
            "legacy={legacy}: {archived}"
        );
        assert_eq!(
            archived["session"]["worktreeRemovedAt"].is_null(),
            legacy,
            "{archived}"
        );
        assert!(worktree.join("README.md").exists());
    }
    assert!(root.join("original/README.md").exists());
    srv.shutdown().await;
}

#[tokio::test]
async fn archive_preserves_hard_linked_and_open_handle_worktrees() {
    use std::io::{Seek, SeekFrom, Write};

    let tmp = TempDirGuard::new("open-hardlink");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let worktree = root.join("wt");
    let worktree_str = worktree.to_str().expect("wt path");
    run_git_sync(
        &repo,
        &["worktree", "add", "--detach", worktree_str, "HEAD"],
    );

    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "open-hardlink", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj["project"]["id"],
            "role": "worker",
            "provider": "claude",
            "cwd": worktree_str,
            "worktreePath": worktree_str
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let session_id = sess["sessionId"].as_str().expect("session id");
    let archive = format!("/api/sessions/{session_id}/archive");

    let alias = root.join("shared-alias.txt");
    fs::hard_link(worktree.join("README.md"), &alias).expect("hard link");
    let (st_link, res_link) = http_req(port, Method::POST, &archive, None).await;
    assert_eq!(st_link, StatusCode::OK);
    assert_eq!(res_link["worktree"]["status"], "kept_changes", "{res_link}");
    assert!(worktree.join("README.md").exists());
    assert!(alias.exists());
    fs::remove_file(&alias).expect("remove alias");

    let original_bytes = fs::read(worktree.join("README.md")).expect("original bytes");
    let mut open_handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(worktree.join("README.md"))
        .expect("open writable handle");
    let (st_open, res_open) = http_req(port, Method::POST, &archive, None).await;
    assert_eq!(st_open, StatusCode::OK);
    assert_eq!(res_open["worktree"]["status"], "kept_changes", "{res_open}");
    assert!(worktree.join("README.md").exists());
    open_handle.seek(SeekFrom::Start(0)).expect("seek");
    open_handle.set_len(0).expect("truncate");
    open_handle.write_all(b"preserved\n").expect("late write");
    open_handle.sync_all().expect("sync");
    drop(open_handle);
    assert_eq!(
        fs::read_to_string(worktree.join("README.md")).expect("preserved"),
        "preserved\n"
    );

    fs::write(worktree.join("README.md"), &original_bytes).expect("restore clean");
    let (st_clean, res_clean) = http_req(port, Method::POST, &archive, None).await;
    assert_eq!(st_clean, StatusCode::OK);
    assert_eq!(res_clean["worktree"]["status"], "removed", "{res_clean}");
    assert!(!worktree.exists());
    srv.shutdown().await;
}

#[tokio::test]
async fn p0_2_worktree_coownership_fork_and_removed_cwd() {
    let tmp = TempDirGuard::new("worktree");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let wt_shared = root.join("wt-shared");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "wt-shared-branch",
            wt_shared.to_str().expect("wt path"),
        ],
    );

    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "wt-proj",
            "path": repo.display().to_string(),
            "defaultBranch": "main"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_s1, s1) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_shared.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_s1, StatusCode::CREATED);
    let s1_id = s1["sessionId"].as_str().expect("s1 id").to_string();

    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![s1_id, wt_shared.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set worktree_path on s1");

    let (st_fork, forked) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{s1_id}/fork"),
        Some(json!({ "title": "forked co-owner" })),
    )
    .await;
    assert_eq!(st_fork, StatusCode::CREATED);
    let s2_id = forked["session"]["id"].as_str().expect("s2 id").to_string();
    assert_eq!(
        forked["session"]["worktreePath"].as_str(),
        Some(wt_shared.to_str().expect("wt str")),
        "fork_session must propagate worktree_path"
    );

    assert!(
        db.has_other_live_session_in_worktree(&s1_id, &format!("{}/", wt_shared.display()))
            .expect("check shared with trailing slash")
    );

    let wt_alias = root.join("wt-shared-alias");
    std::os::unix::fs::symlink(&wt_shared, &wt_alias).expect("symlink wt alias");
    let (st_alias, alias_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_alias.display().to_string(),
            "worktreePath": wt_alias.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_alias, StatusCode::CREATED);
    let alias_id = alias_sess["sessionId"]
        .as_str()
        .expect("alias id")
        .to_string();
    let (st_arch_alias, arch_alias) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{alias_id}/archive"),
        None,
    )
    .await;
    assert_eq!(st_arch_alias, StatusCode::OK);
    assert_eq!(arch_alias["worktree"]["status"], "kept_changes");

    let (st_arch2, arch2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{s2_id}/archive"),
        None,
    )
    .await;
    assert_eq!(st_arch2, StatusCode::OK);
    assert_eq!(arch2["worktree"]["status"], "kept_changes");
    assert!(wt_shared.is_dir());

    let (st_arch1, arch1) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{s1_id}/archive"),
        None,
    )
    .await;
    assert_eq!(st_arch1, StatusCode::OK);
    assert_eq!(
        arch1["worktree"]["status"], "removed",
        "archiving last live session must remove clean worktree without leaking: {arch1}"
    );
    assert!(!wt_shared.exists());
    assert!(
        db.get_session(&s1_id)
            .expect("s1 after removal")
            .worktree_removed_at
            .is_some()
    );
    assert!(
        db.get_session(&s2_id)
            .expect("archived s2 must also be marked worktree_removed_at")
            .worktree_removed_at
            .is_some()
    );
    assert!(
        db.get_session(&alias_id)
            .expect("symlink-aliased archived peer must also be marked worktree_removed_at")
            .worktree_removed_at
            .is_some()
    );

    let (st_unarch2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{s2_id}/unarchive"),
        None,
    )
    .await;
    assert_eq!(st_unarch2, StatusCode::OK);
    let (st_s2_files, s2_files) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{s2_id}/files"),
        None,
    )
    .await;
    assert_eq!(
        st_s2_files,
        StatusCode::OK,
        "unarchived s2 files: {s2_files}"
    );
    assert_eq!(
        s2_files["root"].as_str(),
        Some(repo.to_str().expect("repo str"))
    );

    let wt_cwd = root.join("wt-cwd-shared");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "wt-cwd-branch",
            wt_cwd.to_str().expect("wt cwd path"),
        ],
    );
    let (st_owner, owner_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_cwd.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_owner, StatusCode::CREATED);
    let owner_id = owner_sess["sessionId"]
        .as_str()
        .expect("owner id")
        .to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![owner_id, wt_cwd.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set worktree_path on owner");
    let (st_cwd_peer, cwd_peer) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": format!("{}/", wt_cwd.display())
        })),
    )
    .await;
    assert_eq!(st_cwd_peer, StatusCode::CREATED);
    assert!(
        !cwd_peer["sessionId"]
            .as_str()
            .expect("cwd peer id")
            .is_empty()
    );
    assert!(
        db.has_other_live_session_in_worktree(&owner_id, wt_cwd.to_str().expect("wt str"))
            .expect("check cwd-only live peer"),
        "live peer sharing normalized cwd must protect worktree"
    );

    let wt_removed = root.join("wt-removed");
    let (st_s3, s3) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_removed.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_s3, StatusCode::CREATED);
    let s3_id = s3["sessionId"].as_str().expect("s3 id").to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2, worktree_removed_at = '2026-12-01T00:00:00Z' WHERE id = ?1",
            af_desk_db::rusqlite::params![s3_id, wt_removed.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set removed worktree on s3");
    let (st_files, files_body) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{s3_id}/files"),
        None,
    )
    .await;
    assert_eq!(st_files, StatusCode::OK, "files response: {files_body}");
    assert_eq!(
        files_body["root"].as_str(),
        Some(repo.to_str().expect("repo str")),
        "removed worktree session must fall back to active project repo, got: {files_body}"
    );
    let entries = files_body["entries"].as_array().expect("entries array");
    assert!(
        entries.iter().any(|e| e["path"] == "README.md"),
        "removed worktree session must list active project repo files, got: {files_body}"
    );

    let wt_missing_on_disk = root.join("wt-missing-disk");
    let (st_s4, s4) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_missing_on_disk.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_s4, StatusCode::CREATED);
    let s4_id = s4["sessionId"].as_str().expect("s4 id").to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![s4_id, wt_missing_on_disk.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set missing-on-disk worktree on s4");
    let (st_files4, files_body4) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{s4_id}/files"),
        None,
    )
    .await;
    assert_eq!(
        st_files4,
        StatusCode::NOT_FOUND,
        "missing-on-disk active worktree must fail closed instead of falling back to main repo: {files_body4}"
    );
    assert_eq!(
        files_body4["error"]["code"].as_str(),
        Some("worktree_missing")
    );

    srv.shutdown().await;
}

#[test]
fn p0_4_context_full_classification_poisoning_and_compact_clears_resume() {
    let (claude_code, _) = extract_cli_error(
        "claude",
        r#"{"type":"result","is_error":true,"result":"Prompt is too long"}"#,
        "",
        Some(1),
    );
    assert_eq!(claude_code, "context_full");

    let (codex_code, _) = extract_cli_error(
        "codex",
        "",
        r#"{"error":{"code":"context_length_exceeded","message":"Your input exceeds the context window"}}"#,
        Some(1),
    );
    assert_eq!(codex_code, "context_full");

    let (blocking_code, _) = extract_cli_error(
        "claude",
        "",
        r#"{"type":"error","error":{"type":"blocking_limit","message":"Prompt exceeds blocking_limit"}}"#,
        Some(1),
    );
    assert_eq!(blocking_code, "context_full");

    assert!(is_resume_poisoning_failure_code(Some("context_full")));

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let (sess, _) = db
        .create_session(
            &json!({ "provider": "claude", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let t1 = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "hello" }),
            TurnOrigin::Host,
        )
        .expect("t1");
    db.complete_session_turn(
        &sess.id,
        t1["threadId"].as_str().expect("tid"),
        t1["turnId"].as_str().expect("trid"),
        "ok",
        Some("tok-initial"),
        None,
    )
    .expect("complete t1");
    assert_eq!(
        db.get_session(&sess.id)
            .expect("sess")
            .resume_token
            .as_deref(),
        Some("tok-initial")
    );

    let t2 = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "too big" }),
            TurnOrigin::Host,
        )
        .expect("t2");
    db.fail_session_turn(
        &sess.id,
        t2["threadId"].as_str().expect("tid2"),
        t2["turnId"].as_str().expect("trid2"),
        "context_full",
        "Prompt is too long",
        None,
    )
    .expect("fail t2");
    assert_eq!(
        db.get_session(&sess.id)
            .expect("sess after context_full")
            .resume_token,
        None
    );

    let t3 = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "reseed" }),
            TurnOrigin::Host,
        )
        .expect("t3");
    db.complete_session_turn(
        &sess.id,
        t3["threadId"].as_str().expect("tid3"),
        t3["turnId"].as_str().expect("trid3"),
        "ok2",
        Some("tok-stuck-loop"),
        None,
    )
    .expect("complete t3");
    assert_eq!(
        db.get_session(&sess.id)
            .expect("sess before compact")
            .resume_token
            .as_deref(),
        Some("tok-stuck-loop")
    );

    db.append_session_turn_message(&sess.id, "compact", &json!({}), TurnOrigin::Host)
        .expect("compact");
    assert_eq!(
        db.get_session(&sess.id)
            .expect("sess after compact")
            .resume_token,
        None
    );
}

#[tokio::test]
async fn p1_4_floating_session_account_switch_does_not_reuse_old_resume_token() {
    let tmp = TempDirGuard::new("worktree");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let calls_dir = root.join("calls");
    fs::create_dir_all(&calls_dir).expect("calls dir");

    let fake_claude = root.join("fake-claude.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
CALLS_DIR="{}"
N=$(ls "$CALLS_DIR" 2>/dev/null | grep -c '^call-[0-9]\+\.args$' || true)
N=$((N + 1))
printf '%s\n' "$@" > "$CALLS_DIR/call-$N.args"
printf '%s\n' "${{CLAUDE_CONFIG_DIR:-}}" > "$CALLS_DIR/call-$N.env"
TOK="tok-call-$N"
printf '{{"type":"system","subtype":"init","session_id":"%s"}}\n' "$TOK"
printf '{{"type":"result","subtype":"success","session_id":"%s","result":"reply-%s"}}\n' "$TOK" "$N"
"#,
        calls_dir.display()
    );
    fs::write(&fake_claude, script).expect("write fake claude");
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_test_server(root, Some(fake_claude)).await;
    let port = srv.port();

    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "float-proj",
            "path": repo.display().to_string(),
            "defaultBranch": "main"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = sess["sessionId"].as_str().expect("sid").to_string();
    assert!(db.get_session(&sid).expect("sess").account_id.is_none());

    let (status, acct_a) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "claude",
            "label": "Account A",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "acct-a",
            "isDefault": true,
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{acct_a}");
    let acct_a_id = acct_a["id"].as_str().expect("acct a id").to_string();
    let (status, acct_b) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "claude",
            "label": "Account B",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "acct-b",
            "isDefault": false,
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{acct_b}");
    let acct_b_id = acct_b["id"].as_str().expect("acct b id").to_string();

    let (st_m1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "FIRST_TURN_PROMPT" })),
    )
    .await;
    assert_eq!(st_m1, StatusCode::OK);
    let snap1 = wait_for_session_status(port, &sid, "idle").await;
    assert_eq!(snap1["session"]["resumeToken"].as_str(), Some("tok-call-1"));
    let env1 = fs::read_to_string(calls_dir.join("call-1.env")).expect("env1");
    assert!(env1.contains("acct-a"), "turn 1 must use acct-a: {env1}");

    db.update_provider_account(&acct_a_id, &json!({ "enabled": false }))
        .expect("disable acct a");
    let _ = acct_b_id;

    let (st_m2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "SECOND_TURN_PROMPT" })),
    )
    .await;
    assert_eq!(st_m2, StatusCode::OK);
    let snap2 = wait_for_session_status(port, &sid, "idle").await;
    assert_eq!(snap2["session"]["resumeToken"].as_str(), Some("tok-call-2"));

    let env2 = fs::read_to_string(calls_dir.join("call-2.env")).expect("env2");
    assert!(env2.contains("acct-b"), "turn 2 must use acct-b: {env2}");
    let args2 = fs::read_to_string(calls_dir.join("call-2.args")).expect("args2");
    assert!(
        !args2.contains("tok-call-1") && !args2.lines().any(|l| l == "--resume"),
        "turn 2 on acct-b must NOT reuse acct-a resume token: {args2}"
    );
    assert!(
        args2.contains("FIRST_TURN_PROMPT"),
        "turn 2 must include handoff context from turn 1: {args2}"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn p2_3_handoff_caps_giant_assistant_and_preserves_latest_user_and_prior_turns() {
    let tmp = TempDirGuard::new("worktree");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let calls_dir = root.join("calls");
    fs::create_dir_all(&calls_dir).expect("calls dir");

    let fake_claude = root.join("fake-claude-handoff.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
CALLS_DIR="{}"
N=$(ls "$CALLS_DIR" 2>/dev/null | grep -c '^call-[0-9]\+\.args$' || true)
N=$((N + 1))
printf '%s\n' "$@" > "$CALLS_DIR/call-$N.args"
printf '{{"type":"result","subtype":"success","result":"ok-%s"}}\n' "$N"
"#,
        calls_dir.display()
    );
    fs::write(&fake_claude, script).expect("write fake claude");
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_test_server(root, Some(fake_claude)).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "handoff-proj",
            "path": repo.display().to_string(),
            "defaultBranch": "main"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");
    let t1 = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": "PRIOR_USER_REQUIREMENT_ALPHA" }),
            TurnOrigin::Host,
        )
        .expect("t1");
    db.complete_session_turn(
        &sid,
        t1["threadId"].as_str().expect("tid1"),
        t1["turnId"].as_str().expect("trid1"),
        "PRIOR_ASSISTANT_ACK_ALPHA",
        None,
        None,
    )
    .expect("complete t1");

    let giant_reply = format!(
        "ASSISTANT_HEAD_MARKER {} ASSISTANT_TAIL_MARKER",
        "X".repeat(10_000)
    );
    let t2 = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": "LATEST_USER_REQUIREMENT_BETA" }),
            TurnOrigin::Host,
        )
        .expect("t2");
    db.complete_session_turn(
        &sid,
        t2["threadId"].as_str().expect("tid2"),
        t2["turnId"].as_str().expect("trid2"),
        &giant_reply,
        None,
        None,
    )
    .expect("complete t2");

    let (st_m3, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "CURRENT_TURN_PROMPT" })),
    )
    .await;
    assert_eq!(st_m3, StatusCode::OK);
    let _ = wait_for_session_status(port, &sid, "idle").await;

    let args = fs::read_to_string(calls_dir.join("call-1.args")).expect("args");
    assert!(
        args.contains("LATEST_USER_REQUIREMENT_BETA"),
        "handoff must preserve latest user message even after >8000-char assistant reply: {args}"
    );
    assert!(
        args.contains("PRIOR_USER_REQUIREMENT_ALPHA"),
        "handoff must preserve prior turns rather than letting one reply consume 8000 chars: {args}"
    );
    assert!(
        args.contains("ASSISTANT_HEAD_MARKER") && args.contains("ASSISTANT_TAIL_MARKER"),
        "giant assistant reply must use head+tail truncation: {args}"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn gap2_patch_session_validates_effort_for_provider_and_model() {
    let tmp = TempDirGuard::new("worktree");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);

    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "effort-proj",
            "path": repo.display().to_string(),
            "defaultBranch": "main"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "agy",
            "model": "gemini-4-neon-high",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let (st_bad_agy, body_bad_agy) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "effort": "high" })),
    )
    .await;
    assert_eq!(
        st_bad_agy,
        StatusCode::BAD_REQUEST,
        "PATCH suffixed agy session with effort='high' must be rejected: {body_bad_agy}"
    );

    let (st_codex, codex_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "codex",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_codex, StatusCode::CREATED);
    let codex_sid = codex_sess["sessionId"].as_str().expect("codex sid");

    let (st_bad_token, body_bad_token) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{codex_sid}"),
        Some(json!({ "effort": "bad effort!" })),
    )
    .await;
    assert_eq!(
        st_bad_token,
        StatusCode::BAD_REQUEST,
        "PATCH codex session with unsafe effort token must be rejected: {body_bad_token}"
    );

    let (st_switch_agy, body_switch_agy) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{codex_sid}"),
        Some(json!({ "provider": "agy", "model": "gemini-4-neon-high", "effort": "high" })),
    )
    .await;
    assert_eq!(
        st_switch_agy,
        StatusCode::BAD_REQUEST,
        "PATCH switching to suffixed agy model with effort='high' must be rejected: {body_switch_agy}"
    );

    let (st_ok_codex, body_ok_codex) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{codex_sid}"),
        Some(json!({ "effort": "HIGH" })),
    )
    .await;
    assert_eq!(
        st_ok_codex,
        StatusCode::OK,
        "valid codex effort: {body_ok_codex}"
    );
    assert_eq!(body_ok_codex["effort"].as_str(), Some("high"));

    let (st_non_str_prov, body_non_str_prov) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{codex_sid}"),
        Some(json!({ "provider": 123, "effort": "high" })),
    )
    .await;
    assert_eq!(
        st_non_str_prov,
        StatusCode::BAD_REQUEST,
        "non-string provider must be rejected: {body_non_str_prov}"
    );

    let (st_switch_clears_eff, body_switch_clears_eff) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{codex_sid}"),
        Some(json!({ "provider": "agy", "model": "gemini-4-neon-high" })),
    )
    .await;
    assert_eq!(
        st_switch_clears_eff,
        StatusCode::OK,
        "switching provider to suffixed agy model without effort must clear incompatible existing effort: {body_switch_clears_eff}"
    );
    assert!(body_switch_clears_eff["effort"].is_null());

    let (st_clear_codex, body_clear_codex) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{codex_sid}"),
        Some(json!({ "provider": "codex", "model": null, "effort": null })),
    )
    .await;
    assert_eq!(
        st_clear_codex,
        StatusCode::OK,
        "clearing effort with null: {body_clear_codex}"
    );
    assert!(body_clear_codex["effort"].is_null());

    srv.shutdown().await;
}

#[tokio::test]
async fn p2_5_queue_drain_retries_transient_db_errors_with_bounded_backoff() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_c = Arc::clone(&attempts);
    let backoffs = [
        Duration::from_millis(5),
        Duration::from_millis(10),
        Duration::from_millis(15),
    ];
    let recovered = retry_queue_drain_db("sess-retry", "get_session", &backoffs, || {
        let count = attempts_c.fetch_add(1, Ordering::SeqCst) + 1;
        async move {
            if count < 3 {
                Err(DbError::Sqlite(af_desk_db::rusqlite::Error::SqliteFailure(
                    af_desk_db::rusqlite::ffi::Error::new(af_desk_db::rusqlite::ffi::SQLITE_BUSY),
                    Some("database is locked".to_string()),
                )))
            } else {
                Ok("recovered-session")
            }
        }
    })
    .await
    .expect("must recover after transient SQLITE_BUSY");
    assert_eq!(recovered, "recovered-session");
    assert_eq!(attempts.load(Ordering::SeqCst), 3);

    let not_found_attempts = Arc::new(AtomicUsize::new(0));
    let nf_c = Arc::clone(&not_found_attempts);
    let nf_err = retry_queue_drain_db("sess-gone", "get_session", &backoffs, || {
        nf_c.fetch_add(1, Ordering::SeqCst);
        async {
            Err::<(), _>(DbError::NotFound {
                code: "session_not_found",
                message: "gone".to_string(),
            })
        }
    })
    .await
    .expect_err("NotFound must not retry");
    assert!(matches!(nf_err, DbError::NotFound { .. }));
    assert_eq!(not_found_attempts.load(Ordering::SeqCst), 1);

    let exhausted_attempts = Arc::new(AtomicUsize::new(0));
    let ex_c = Arc::clone(&exhausted_attempts);
    let ex_err = retry_queue_drain_db("sess-busy", "get_session", &backoffs, || {
        ex_c.fetch_add(1, Ordering::SeqCst);
        async {
            Err::<(), _>(DbError::Sqlite(af_desk_db::rusqlite::Error::SqliteFailure(
                af_desk_db::rusqlite::ffi::Error::new(af_desk_db::rusqlite::ffi::SQLITE_BUSY),
                Some("still locked".to_string()),
            )))
        }
    })
    .await
    .expect_err("persistent busy must stop after bounded retries");
    assert!(matches!(ex_err, DbError::Sqlite(_)));
    assert_eq!(
        exhausted_attempts.load(Ordering::SeqCst),
        backoffs.len() + 1
    );
}
