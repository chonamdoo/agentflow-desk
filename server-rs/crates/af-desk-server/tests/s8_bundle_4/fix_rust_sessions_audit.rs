#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::automation_guards_pr_feedback::{BindSessionPrLinkInput, SessionPrFeedbackStore};
use af_desk_db::migrate::DbError;
use af_desk_db::write_sessions::is_resume_poisoning_failure_code;
use af_desk_db::{
    AF_DELEGATION_STATUS_DONE_VERIFIED, AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_RUNNING,
    CreateAfDelegationInput, DeskDb, UpdateAfDelegationStatusInput,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::factory::github_gh::GhCli;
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

fn shared_init_repo_template() -> PathBuf {
    static TEMPLATE: OnceLock<PathBuf> = OnceLock::new();
    TEMPLATE
        .get_or_init(|| {
            let git_cache = super::fake_provider::shared_cache_subdir("git");
            let key = format!(
                "{:x}",
                Sha256::digest(
                    b"audit-init-repo-v1\0test@example.com\0Test User\0README.md\0hello\n\x002026-01-01T00:00:00+0000"
                )
            );
            let target = git_cache.join(&key);
            if !target.join(".git/HEAD").is_file() {
                if target.exists() {
                    let _ = fs::remove_dir_all(&target);
                }
                let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
                let tmp = git_cache.join(format!(".tmp.{key}.{}.{seq}", std::process::id()));
                fs::create_dir_all(&tmp).expect("create repo template dir");
                run_git_sync(&tmp, &["init"]);
                run_git_sync(&tmp, &["config", "user.email", "test@example.com"]);
                run_git_sync(&tmp, &["config", "user.name", "Test User"]);
                fs::write(tmp.join("README.md"), "hello\n").expect("write readme");
                run_git_sync(&tmp, &["add", "."]);
                run_git_sync(&tmp, &["commit", "-m", "init"]);
                if let Err(err) = fs::rename(&tmp, &target) {
                    let _ = fs::remove_dir_all(&tmp);
                    if !target.join(".git/HEAD").is_file() {
                        panic!("publish git template {}: {err}", target.display());
                    }
                }
            }
            target
        })
        .clone()
}

fn init_git_repo(dir: &Path) {
    copy_dir_all(&shared_init_repo_template(), dir);
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst dir");
    for entry in fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let ty = entry.file_type().expect("file type");
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).expect("copy file");
        }
    }
}

fn run_bounded<T, R, F>(items: &[T], max_parallel: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let count = items.len();
    let workers = count.min(max_parallel.max(1));
    let next = AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<R>>> =
        (0..count).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let next = &next;
            let slots = &slots;
            let f = &f;
            scope.spawn(move || {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= count {
                        break;
                    }
                    let val = f(&items[idx]);
                    *slots[idx].lock().expect("slot lock") = Some(val);
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().expect("slot inner").expect("slot value"))
        .collect()
}

async fn http_req_with_token(
    port: u16,
    method: Method,
    path: &str,
    token: Option<&str>,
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
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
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

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    http_req_with_token(port, method, path, Some(TEST_TOKEN), body).await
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
    let fake_af = root.join("fake-af-poller.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
ROOT="$(cd "$(dirname "$0")" && pwd)"
if [ "${{1:-}}" = "state-root" ]; then
  printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$ROOT"
  exit 0
fi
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
  printf '%s\n' '{run_done_line}'
  exit 0
fi
COUNT_FILE="$ROOT/poll-count.txt"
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
"#
    );
    super::fake_provider::write_executable(&fake_af, &script);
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
    super::fake_provider::write_executable(
        &fake_af,
        "#!/bin/sh\nROOT=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\nif [ \"${1:-}\" = \"state-root\" ]; then\n  printf '{\"resolved\":\"%s/state-root\",\"source\":\"env\"}\\n' \"$ROOT\"\n  exit 0\nfi\nprintf '{\"schema\":\"af-board/1\",\"runs\":[],\"requests\":[]}\\n'\n",
    );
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
    let fake_af = root.join("fake-af-blip.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
ROOT="$(cd "$(dirname "$0")" && pwd)"
if [ "${{1:-}}" = "state-root" ]; then
  printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$ROOT"
  exit 0
fi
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
  printf '%s\n' '{run_done_line}'
  exit 0
fi
COUNT_FILE="$ROOT/blip-count.txt"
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
"#
    );
    super::fake_provider::write_executable(&fake_af, &script);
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
    assert_eq!(first["worktree"]["status"], "skipped_external", "{first}");
    assert_eq!(first["worktree"]["reason"], "unknown_origin", "{first}");
    assert!(first["session"]["worktreeRemovedAt"].is_null(), "{first}");
    assert!(worktree.join("README.md").exists());

    let (st_second, second) = http_req(port, Method::POST, &archive, None).await;
    assert_eq!(st_second, StatusCode::OK);
    assert_eq!(second["worktree"]["status"], "skipped_external", "{second}");
    assert_eq!(second["worktree"]["reason"], "unknown_origin", "{second}");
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
            archived["worktree"]["status"], "skipped_external",
            "legacy={legacy}: {archived}"
        );
        assert_eq!(
            archived["worktree"]["reason"],
            if legacy {
                "unknown_origin"
            } else {
                "external_origin"
            },
            "legacy={legacy}: {archived}"
        );
        assert!(
            archived["session"]["worktreeRemovedAt"].is_null(),
            "legacy={legacy}: {archived}"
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
    let worktree = root.join("wt");
    let repo_for_git = repo.clone();
    let wt_for_git = worktree.clone();
    let git_setup = tokio::task::spawn_blocking(move || {
        init_git_repo(&repo_for_git);
        run_git_sync(
            &repo_for_git,
            &[
                "worktree",
                "add",
                "--detach",
                wt_for_git.to_str().expect("wt path"),
                "HEAD",
            ],
        );
    });
    let (git_res, srv) = tokio::join!(git_setup, spawn_test_server(root, None));
    git_res.expect("git setup");
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "open-hardlink", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"].as_str().expect("project id");
    let db =
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("open db");
    let canon_wt = fs::canonicalize(&worktree).expect("canon wt");
    let wt_meta = fs::symlink_metadata(&canon_wt).expect("wt meta");
    let wt_fp =
        af_desk_db::worktree_claims::worktree_fingerprint(&canon_wt, &wt_meta).expect("wt fp");
    let session_id = af_desk_db::write::new_uuid();
    let proof = af_desk_db::worktree_claims::CreatedWorktree {
        session_id: session_id.clone(),
        project_id: project_id.to_string(),
        path: canon_wt.display().to_string(),
        fingerprint: wt_fp,
    };
    db.create_derived_session_with_worktree(
        &json!({
            "id": session_id,
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": canon_wt.display().to_string(),
            "worktreePath": canon_wt.display().to_string()
        }),
        None,
        None,
        af_desk_db::UsageInitiatorKind::Unknown,
        &proof,
    )
    .expect("create desk_created session");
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

    let (st_fork_worker, fork_worker_err) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{s1_id}/fork"),
        Some(json!({ "title": "forked worker rejected" })),
    )
    .await;
    assert_eq!(st_fork_worker, StatusCode::BAD_REQUEST, "{fork_worker_err}");
    assert_eq!(fork_worker_err["error"]["code"], "fork_unsupported");

    let (st_s2, s2_created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "title": "co-owner",
            "cwd": wt_shared.display().to_string(),
            "worktreePath": wt_shared.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_s2, StatusCode::CREATED, "{s2_created}");
    let s2_id = s2_created["session"]["id"]
        .as_str()
        .expect("s2 id")
        .to_string();
    assert_eq!(
        s2_created["session"]["worktreePath"].as_str(),
        Some(wt_shared.to_str().expect("wt str")),
        "co-owner session must share worktree_path"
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
    assert_eq!(arch_alias["worktree"]["status"], "skipped_external");
    assert_eq!(arch_alias["worktree"]["reason"], "external_origin");

    let (st_arch2, arch2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{s2_id}/archive"),
        None,
    )
    .await;
    assert_eq!(st_arch2, StatusCode::OK);
    assert_eq!(arch2["worktree"]["status"], "skipped_external");
    assert_eq!(arch2["worktree"]["reason"], "external_origin");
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
        arch1["worktree"]["status"], "skipped_external",
        "archiving external worktree must preserve it: {arch1}"
    );
    assert_eq!(arch1["worktree"]["reason"], "unknown_origin", "{arch1}");
    assert!(wt_shared.exists());
    assert!(
        db.get_session(&s1_id)
            .expect("s1 after archive")
            .worktree_removed_at
            .is_none()
    );
    assert!(
        db.get_session(&s2_id)
            .expect("archived s2 must not be marked worktree_removed_at")
            .worktree_removed_at
            .is_none()
    );
    assert!(
        db.get_session(&alias_id)
            .expect("symlink-aliased archived peer must not be marked worktree_removed_at")
            .worktree_removed_at
            .is_none()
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
        Some(wt_shared.to_str().expect("wt_shared str"))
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
    fs::create_dir_all(&wt_removed).expect("removed worktree folder");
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
    fs::remove_dir(&wt_removed).expect("remove worktree folder");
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
    fs::create_dir_all(&wt_missing_on_disk).expect("missing worktree folder");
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
    fs::remove_dir(&wt_missing_on_disk).expect("remove missing worktree folder");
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
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
CALLS_DIR="$(dirname "$0")/calls"
N=$(ls "$CALLS_DIR" 2>/dev/null | grep -c '^call-[0-9]\+\.args$' || true)
N=$((N + 1))
printf '%s\n' "$@" > "$CALLS_DIR/call-$N.args"
printf '%s\n' "${CLAUDE_CONFIG_DIR:-}" > "$CALLS_DIR/call-$N.env"
TOK="tok-call-$N"
printf '{"type":"system","subtype":"init","session_id":"%s"}\n' "$TOK"
printf '{"type":"result","subtype":"success","session_id":"%s","result":"reply-%s"}\n' "$TOK" "$N"
"#;
    super::fake_provider::write_executable(&fake_claude, script);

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
    let (st_refused, refused) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "SECOND_TURN_PROMPT" })),
    )
    .await;
    assert_eq!(st_refused, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "account_unavailable");
    assert!(
        !calls_dir.join("call-2.env").exists(),
        "a disabled account must not hand the chat to acct-b by itself"
    );
    let (st_pick, picked) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "accountId": acct_b_id })),
    )
    .await;
    assert_eq!(st_pick, StatusCode::OK, "{picked}");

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
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
CALLS_DIR="$(dirname "$0")/calls"
N=$(ls "$CALLS_DIR" 2>/dev/null | grep -c '^call-[0-9]\+\.args$' || true)
N=$((N + 1))
printf '%s\n' "$@" > "$CALLS_DIR/call-$N.args"
printf '{"type":"result","subtype":"success","result":"ok-%s"}\n' "$N"
"#;
    super::fake_provider::write_executable(&fake_claude, script);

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

fn git_stdout_sync(cwd: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn create_desk_session_with_wt(db: &DeskDb, project_id: &str, wt_dir: &Path) -> String {
    let canon = fs::canonicalize(wt_dir).expect("canon wt");
    let meta = fs::symlink_metadata(&canon).expect("wt meta");
    let fp = af_desk_db::worktree_claims::worktree_fingerprint(&canon, &meta).expect("wt fp");
    let sid = af_desk_db::write::new_uuid();
    let wt_str = canon.display().to_string();
    let proof = af_desk_db::worktree_claims::CreatedWorktree {
        session_id: sid.clone(),
        project_id: project_id.to_string(),
        path: wt_str.clone(),
        fingerprint: fp,
    };
    db.create_derived_session_with_worktree(
        &json!({
            "id": sid,
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt_str,
            "worktreePath": wt_str
        }),
        None,
        None,
        af_desk_db::UsageInitiatorKind::Unknown,
        &proof,
    )
    .expect("create desk_created session");
    sid
}

#[tokio::test]
async fn external_worktree_with_spoofed_fields_is_preserved_on_archive_with_branch() {
    let tmp = TempDirGuard::new("ext-spoof");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let wt = root.join("wt-ext");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "ext-keep",
            wt.to_str().expect("wt"),
        ],
    );
    let branch_sha = git_stdout_sync(&repo, &["rev-parse", "refs/heads/ext-keep"]);

    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ext-spoof", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"].as_str().expect("project id");
    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt.display().to_string(),
            "worktreePath": wt.display().to_string(),
            "owned": true,
            "managed": true,
            "origin": "desk_created",
            "worktreeOrigin": "desk_created",
            "worktree_origin": "desk_created",
            "startMeta": { "origin": "desk_created", "owned": true },
            "workspace": { "origin": "desk_created", "managed": true }
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = sess["sessionId"].as_str().expect("sid");

    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("db");
    assert_eq!(
        db.get_session_worktree_origin(sid).expect("origin"),
        af_desk_db::worktree_claims::WorktreeOrigin::External
    );

    let (st_arch, arch) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        Some(json!({ "force": true })),
    )
    .await;
    assert_eq!(st_arch, StatusCode::OK);
    assert_eq!(arch["worktree"]["status"], "skipped_external", "{arch}");
    assert_eq!(arch["worktree"]["reason"], "external_origin", "{arch}");
    assert!(arch["session"]["worktreeRemovedAt"].is_null(), "{arch}");
    assert!(wt.join("README.md").exists());
    assert_eq!(
        git_stdout_sync(&repo, &["rev-parse", "refs/heads/ext-keep"]),
        branch_sha
    );
    srv.shutdown().await;
}

#[tokio::test]
async fn desk_created_auto_delete_does_not_cascade_to_external_peer() {
    let tmp = TempDirGuard::new("desk-peer");
    let root = tmp.path();
    let repo = root.join("repo");
    init_git_repo(&repo);
    let wt = root.join("wt-desk");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "desk-keep",
            wt.to_str().expect("wt"),
        ],
    );
    let branch_sha = git_stdout_sync(&repo, &["rev-parse", "refs/heads/desk-keep"]);

    let srv = spawn_test_server(root, None).await;
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "desk-peer", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"].as_str().expect("project id");

    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("db");
    let desk_sid = create_desk_session_with_wt(&db, project_id, &wt);

    let (st_peer, peer) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt.display().to_string(),
            "worktreePath": wt.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_peer, StatusCode::CREATED);
    let peer_sid = peer["sessionId"].as_str().expect("peer sid");
    let (st_peer_arch, peer_arch) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{peer_sid}/archive"),
        None,
    )
    .await;
    assert_eq!(st_peer_arch, StatusCode::OK);
    assert_eq!(peer_arch["worktree"]["status"], "skipped_external");
    assert_eq!(peer_arch["worktree"]["reason"], "external_origin");

    let (st_desk_arch, desk_arch) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{desk_sid}/archive"),
        None,
    )
    .await;
    assert_eq!(st_desk_arch, StatusCode::OK);
    assert_eq!(desk_arch["worktree"]["status"], "removed", "{desk_arch}");
    assert!(desk_arch["worktree"]["reason"].is_null(), "{desk_arch}");
    assert!(!wt.exists());
    assert!(
        db.get_session(&desk_sid)
            .expect("desk session")
            .worktree_removed_at
            .is_some()
    );
    assert!(
        db.get_session(peer_sid)
            .expect("peer session")
            .worktree_removed_at
            .is_none()
    );
    assert_eq!(
        git_stdout_sync(&repo, &["rev-parse", "refs/heads/desk-keep"]),
        branch_sha
    );
    srv.shutdown().await;
}

#[tokio::test]
async fn ttl_sweep_drains_past_open_prs_and_preserves_external_and_unknown() {
    let tmp = TempDirGuard::new("ttl-sweep");
    let root = tmp.path();
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let repo = root.join("repo");
    init_git_repo(&repo);

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("db"),
    );
    db.patch_settings_json(
        &data_dir,
        &json!({ "worktrees": { "cleanup": true, "afterDays": 3 } }),
    )
    .expect("enable cleanup");
    let (proj, _) = db
        .create_project(&json!({ "name": "sweep", "path": repo.display().to_string() }))
        .expect("project");

    let old_iso = (chrono::Utc::now() - chrono::Duration::days(10)).to_rfc3339();
    let newer_old_iso = (chrono::Utc::now() - chrono::Duration::days(8)).to_rfc3339();
    let pr_admin_root = root.join("pr-admin");
    fs::create_dir_all(&pr_admin_root).expect("pr admin root");
    let mut pr_ids = Vec::with_capacity(201);
    for i in 0..201 {
        let wt = root.join(format!("wt-pr-{i}"));
        let admin = pr_admin_root.join(format!("wt-pr-{i}"));
        fs::create_dir_all(&wt).expect("pr wt dir");
        fs::create_dir_all(&admin).expect("pr admin dir");
        let canon_wt = fs::canonicalize(&wt).expect("canon pr wt");
        let canon_admin = fs::canonicalize(&admin).expect("canon pr admin");
        let git_file = canon_wt.join(".git");
        fs::write(&git_file, format!("gitdir: {}\n", canon_admin.display())).expect("pr gitfile");
        fs::write(admin.join("gitdir"), format!("{}\n", git_file.display()))
            .expect("pr admin gitdir");
        let sid = create_desk_session_with_wt(&db, &proj.id, &wt);
        db.set_session_archived(&sid, true).expect("archive pr");
        pr_ids.push((sid, wt));
    }
    db.with_write_tx(|tx| {
        let mut stmt = tx.prepare(
            "UPDATE sessions SET updated_at = ?2, pr = '{\"number\":1,\"state\":\"open\"}' WHERE id = ?1",
        )?;
        for (sid, _) in &pr_ids {
            stmt.execute(af_desk_db::rusqlite::params![sid, old_iso])?;
        }
        Ok(())
    })
    .expect("backdate pr");

    let wt_ext = root.join("wt-ext");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            wt_ext.to_str().expect("wt"),
            "HEAD",
        ],
    );
    let (ext_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "role": "agent",
                "provider": "claude",
                "cwd": wt_ext.display().to_string(),
                "worktreePath": wt_ext.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("ext session");
    db.set_session_archived(&ext_sess.id, true)
        .expect("archive ext");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![ext_sess.id, old_iso],
        )?;
        Ok(())
    })
    .expect("backdate ext");

    let wt_unk = root.join("wt-unk");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            wt_unk.to_str().expect("wt"),
            "HEAD",
        ],
    );
    let (unk_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "role": "agent",
                "provider": "claude",
                "cwd": wt_unk.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("unk session");
    db.set_session_archived(&unk_sess.id, true)
        .expect("archive unk");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2, updated_at = ?3 WHERE id = ?1",
            af_desk_db::rusqlite::params![unk_sess.id, wt_unk.display().to_string(), old_iso],
        )?;
        Ok(())
    })
    .expect("backdate unk");

    let wt_target = root.join("wt-target");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            wt_target.to_str().expect("wt"),
            "HEAD",
        ],
    );
    let target_sid = create_desk_session_with_wt(&db, &proj.id, &wt_target);
    db.set_session_archived(&target_sid, true)
        .expect("archive target");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![target_sid, newer_old_iso],
        )?;
        Ok(())
    })
    .expect("backdate target");

    let removed = af_desk_server::schedule::run_worktree_cleanup_tick(
        &db,
        &data_dir,
        af_desk_db::write::now_millis(),
        None,
        None,
    )
    .await;
    assert_eq!(removed, 1);
    assert!(!wt_target.exists());
    assert!(
        db.get_session(&target_sid)
            .expect("target")
            .worktree_removed_at
            .is_some()
    );
    assert!(wt_ext.exists());
    assert!(
        db.get_session(&ext_sess.id)
            .expect("ext")
            .worktree_removed_at
            .is_none()
    );
    assert!(wt_unk.exists());
    assert!(
        db.get_session(&unk_sess.id)
            .expect("unk")
            .worktree_removed_at
            .is_none()
    );
    for (sid, wt) in pr_ids {
        assert!(wt.exists());
        assert_eq!(
            db.get_session_worktree_retire_state(&sid)
                .expect("pr state"),
            af_desk_db::worktree_claims::WorktreeRetireState::Idle
        );
    }
}

#[tokio::test]
async fn manual_removal_error_precedence_and_safety_gates() {
    let tmp = TempDirGuard::new("manual-api");
    let root = tmp.path();
    let repo = root.join("repo");
    let wt = root.join("wt-manual");
    let other_repo = root.join("other-repo");
    let wt_other = root.join("wt-other-repo");
    let repo_for_git = repo.clone();
    let wt_for_git = wt.clone();
    let other_repo_for_git = other_repo.clone();
    let wt_other_for_git = wt_other.clone();
    let git_setup = tokio::task::spawn_blocking(move || {
        init_git_repo(&other_repo_for_git);
        copy_dir_all(&other_repo_for_git, &repo_for_git);
        std::thread::scope(|scope| {
            let other_handle = scope.spawn(move || {
                run_git_sync(
                    &other_repo_for_git,
                    &[
                        "worktree",
                        "add",
                        "--detach",
                        wt_other_for_git.to_str().expect("wt other"),
                        "HEAD",
                    ],
                );
            });
            fs::write(repo_for_git.join(".gitignore"), "ignored.log\n").expect("gitignore");
            run_git_sync(&repo_for_git, &["add", ".gitignore"]);
            run_git_sync(&repo_for_git, &["commit", "-m", "gitignore"]);
            run_git_sync(
                &repo_for_git,
                &[
                    "worktree",
                    "add",
                    "-b",
                    "manual-ext",
                    wt_for_git.to_str().expect("wt"),
                ],
            );
            let sha = git_stdout_sync(&repo_for_git, &["rev-parse", "refs/heads/manual-ext"]);
            other_handle.join().expect("other repo worktree");
            sha
        })
    });
    let (git_res, srv) = tokio::join!(git_setup, spawn_test_server(root, None));
    let branch_sha = git_res.expect("git setup");
    let port = srv.port();
    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "manual", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj["project"]["id"].as_str().expect("project id");

    let (st_sess, sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt.display().to_string(),
            "worktreePath": wt.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = sess["sessionId"].as_str().expect("sid");
    let endpoint = format!("/api/sessions/{sid}/worktree-removal");

    let (st_nf, body_nf) = http_req(
        port,
        Method::GET,
        "/api/sessions/does-not-exist/worktree-removal",
        None,
    )
    .await;
    assert_eq!(st_nf, StatusCode::NOT_FOUND);
    assert_eq!(body_nf["error"]["code"], "session_not_found");

    let (st_unarch, body_unarch) = http_req(port, Method::GET, &endpoint, None).await;
    assert_eq!(st_unarch, StatusCode::CONFLICT);
    assert_eq!(body_unarch["error"]["code"], "session_not_archived");

    let (st_arch, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        None,
    )
    .await;
    assert_eq!(st_arch, StatusCode::OK);

    let (st_get, target) = http_req(port, Method::GET, &endpoint, None).await;
    assert_eq!(st_get, StatusCode::OK, "{target}");
    assert_eq!(target["origin"], "external");
    let expected_fp = target["expectedFingerprint"]
        .as_str()
        .expect("expectedFingerprint");
    assert_eq!(expected_fp.len(), 64);

    let (st_extra, body_extra) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({
            "sessionId": sid,
            "projectId": project_id,
            "worktreePath": target["worktreePath"],
            "expectedFingerprint": expected_fp,
            "confirm": true,
            "force": true
        })),
    )
    .await;
    assert_eq!(st_extra, StatusCode::BAD_REQUEST);
    assert_eq!(body_extra["error"]["code"], "invalid_worktree_removal");

    let (st_bind, body_bind) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({
            "sessionId": "other-session",
            "projectId": project_id,
            "worktreePath": target["worktreePath"],
            "expectedFingerprint": expected_fp,
            "confirm": true
        })),
    )
    .await;
    assert_eq!(st_bind, StatusCode::CONFLICT);
    assert_eq!(body_bind["error"]["code"], "worktree_binding_mismatch");

    let valid_body = json!({
        "sessionId": sid,
        "projectId": project_id,
        "worktreePath": target["worktreePath"],
        "expectedFingerprint": expected_fp,
        "confirm": true
    });

    let (st_active_sess, active_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_active_sess, StatusCode::CREATED);
    let active_sid = active_sess["sessionId"].as_str().expect("active sid");
    let (st_act, body_act) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_act, StatusCode::CONFLICT);
    assert_eq!(body_act["error"]["code"], "worktree_active_session");
    let _ = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{active_sid}/archive"),
        None,
    )
    .await;

    fs::write(wt.join("dirty.txt"), "dirty\n").expect("dirty");
    let (st_dirty, body_dirty) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_dirty, StatusCode::CONFLICT);
    assert_eq!(body_dirty["error"]["code"], "worktree_dirty_files");
    fs::remove_file(wt.join("dirty.txt")).expect("clean dirty");

    fs::write(wt.join("ignored.log"), "secret\n").expect("ignored");
    let (st_ign, body_ign) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_ign, StatusCode::CONFLICT);
    assert_eq!(body_ign["error"]["code"], "worktree_ignored_files");
    fs::remove_file(wt.join("ignored.log")).expect("clean ignored");

    run_git_sync(&repo, &["worktree", "lock", wt.to_str().expect("wt")]);
    let (st_lock, body_lock) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_lock, StatusCode::CONFLICT);
    assert_eq!(body_lock["error"]["code"], "worktree_git_locked");
    run_git_sync(&repo, &["worktree", "unlock", wt.to_str().expect("wt")]);

    let nested_wt = wt.join("nested-wt");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            nested_wt.to_str().expect("nested wt"),
            "HEAD",
        ],
    );
    let (st_unsafe, body_unsafe) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_unsafe, StatusCode::CONFLICT);
    assert_eq!(body_unsafe["error"]["code"], "worktree_unsafe");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "remove",
            "--force",
            nested_wt.to_str().expect("nested wt"),
        ],
    );

    let open_handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(wt.join("README.md"))
        .expect("open handle");
    let (st_handle, body_handle) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_handle, StatusCode::CONFLICT);
    assert_eq!(body_handle["error"]["code"], "worktree_open_handles");
    drop(open_handle);

    let (st_other, other_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt_other.display().to_string(),
            "worktreePath": wt_other.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_other, StatusCode::CREATED);
    let other_sid = other_sess["sessionId"].as_str().expect("other sid");
    let _ = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{other_sid}/archive"),
        None,
    )
    .await;
    let other_ep = format!("/api/sessions/{other_sid}/worktree-removal");
    let (st_other_get, other_target) = http_req(port, Method::GET, &other_ep, None).await;
    assert_eq!(st_other_get, StatusCode::OK, "{other_target}");
    let (st_unapproved, body_unapproved) = http_req(
        port,
        Method::POST,
        &other_ep,
        Some(json!({
            "sessionId": other_sid,
            "projectId": project_id,
            "worktreePath": other_target["worktreePath"],
            "expectedFingerprint": other_target["expectedFingerprint"],
            "confirm": true
        })),
    )
    .await;
    assert_eq!(st_unapproved, StatusCode::CONFLICT);
    assert_eq!(
        body_unapproved["error"]["code"],
        "worktree_unapproved_repository"
    );
    assert!(wt_other.join("README.md").exists());

    let moved = root.join("moved-orig");
    let admin_dir = repo.join(".git/worktrees/wt-manual");
    let saved_admin = root.join("saved-admin");
    fs::rename(&wt, &moved).expect("move orig");
    fs::rename(&admin_dir, &saved_admin).expect("save orig admin");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "--force",
            "--detach",
            wt.to_str().expect("wt"),
            "HEAD",
        ],
    );
    let (st_swap, body_swap) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_swap, StatusCode::CONFLICT);
    assert_eq!(body_swap["error"]["code"], "worktree_identity_mismatch");
    run_git_sync(
        &repo,
        &["worktree", "remove", "--force", wt.to_str().expect("wt")],
    );
    fs::create_dir_all(repo.join(".git/worktrees")).expect("ensure worktrees admin parent");
    fs::rename(&saved_admin, &admin_dir).expect("restore orig admin");
    fs::rename(&moved, &wt).expect("restore orig");

    let (st_ok, ok_body) = http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_ok, StatusCode::OK, "{ok_body}");
    assert_eq!(ok_body["worktree"]["status"], "removed");
    assert!(ok_body["worktree"]["reason"].is_null());
    assert!(ok_body["session"]["worktreeRemovedAt"].is_string());
    assert!(!wt.exists());
    assert_eq!(
        git_stdout_sync(&repo, &["rev-parse", "refs/heads/manual-ext"]),
        branch_sha
    );

    let (st_get_done, body_get_done) = http_req(port, Method::GET, &endpoint, None).await;
    assert_eq!(st_get_done, StatusCode::CONFLICT);
    assert_eq!(body_get_done["error"]["code"], "worktree_removed");
    let (st_post_done, body_post_done) =
        http_req(port, Method::POST, &endpoint, Some(valid_body.clone())).await;
    assert_eq!(st_post_done, StatusCode::CONFLICT);
    assert_eq!(body_post_done["error"]["code"], "worktree_removed");

    let (st_unarch_after, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/unarchive"),
        None,
    )
    .await;
    assert_eq!(st_unarch_after, StatusCode::OK);
    let (st_get_unarch_done, body_get_unarch_done) =
        http_req(port, Method::GET, &endpoint, None).await;
    assert_eq!(st_get_unarch_done, StatusCode::CONFLICT);
    assert_eq!(body_get_unarch_done["error"]["code"], "worktree_removed");
    let (st_post_unarch_done, body_post_unarch_done) =
        http_req(port, Method::POST, &endpoint, Some(valid_body)).await;
    assert_eq!(st_post_unarch_done, StatusCode::CONFLICT);
    assert_eq!(body_post_unarch_done["error"]["code"], "worktree_removed");

    let wt_detached = root.join("wt-detached-local");
    run_git_sync(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            wt_detached.to_str().expect("wt detached"),
            "HEAD",
        ],
    );
    fs::write(wt_detached.join("detached.txt"), "keep local commit\n").expect("detached file");
    run_git_sync(&wt_detached, &["add", "detached.txt"]);
    run_git_sync(&wt_detached, &["commit", "-m", "detached commit"]);
    let detached_sha = git_stdout_sync(&wt_detached, &["rev-parse", "HEAD"]);
    let (st_det_sess, det_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": wt_detached.display().to_string(),
            "worktreePath": wt_detached.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_det_sess, StatusCode::CREATED);
    let det_sid = det_sess["sessionId"].as_str().expect("det sid");
    let _ = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{det_sid}/archive"),
        None,
    )
    .await;
    let det_ep = format!("/api/sessions/{det_sid}/worktree-removal");
    let (st_det_get, det_target) = http_req(port, Method::GET, &det_ep, None).await;
    assert_eq!(st_det_get, StatusCode::OK, "{det_target}");
    let det_post_body = json!({
        "sessionId": det_sid,
        "projectId": project_id,
        "worktreePath": det_target["worktreePath"],
        "expectedFingerprint": det_target["expectedFingerprint"],
        "confirm": true
    });
    let (st_det_post, det_post_err) =
        http_req(port, Method::POST, &det_ep, Some(det_post_body.clone())).await;
    assert_eq!(st_det_post, StatusCode::CONFLICT, "{det_post_err}");
    assert_eq!(det_post_err["error"]["code"], "worktree_unsafe");
    assert!(wt_detached.join("detached.txt").exists());
    assert_eq!(
        git_stdout_sync(&wt_detached, &["rev-parse", "HEAD"]),
        detached_sha
    );

    let (st_pair, pair) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair, StatusCode::OK, "{pair}");
    let pair_code = pair["code"].as_str().expect("pair code");
    let (st_ex, ex) = http_req_with_token(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": pair_code,
            "deviceName": "Test Mobile",
            "host": format!("127.0.0.1:{port}")
        })),
    )
    .await;
    assert_eq!(st_ex, StatusCode::OK, "{ex}");
    let mobile_token = ex["sessionToken"].as_str().expect("mobile token");
    let (st_mob_get, mob_get_err) =
        http_req_with_token(port, Method::GET, &det_ep, Some(mobile_token), None).await;
    assert_eq!(st_mob_get, StatusCode::FORBIDDEN, "{mob_get_err}");
    assert_eq!(mob_get_err["error"]["code"], "owner_required");
    let (st_mob_post, mob_post_err) = http_req_with_token(
        port,
        Method::POST,
        &det_ep,
        Some(mobile_token),
        Some(det_post_body),
    )
    .await;
    assert_eq!(st_mob_post, StatusCode::FORBIDDEN, "{mob_post_err}");
    assert_eq!(mob_post_err["error"]["code"], "owner_required");
    assert!(wt_detached.join("detached.txt").exists());

    let wt_missing = root.join("wt-missing");
    let (st_ms, ms) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_ms, StatusCode::CREATED);
    let ms_id = ms["sessionId"].as_str().expect("ms id");
    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![ms_id, wt_missing.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set missing wt");
    db.set_session_archived(ms_id, true).expect("archive ms");
    let (st_get_miss, body_get_miss) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{ms_id}/worktree-removal"),
        None,
    )
    .await;
    assert_eq!(st_get_miss, StatusCode::NOT_FOUND);
    assert_eq!(body_get_miss["error"]["code"], "worktree_missing");

    let wt_noid = root.join("wt-noid");
    fs::create_dir_all(&wt_noid).expect("wt noid");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![ms_id, wt_noid.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set noid wt");
    let (st_get_noid, body_get_noid) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{ms_id}/worktree-removal"),
        None,
    )
    .await;
    assert_eq!(st_get_noid, StatusCode::CONFLICT);
    assert_eq!(
        body_get_noid["error"]["code"],
        "worktree_identity_unavailable"
    );

    let locked_parent = root.join("restricted-parent");
    let restricted_wt = locked_parent.join("wt");
    fs::create_dir_all(&restricted_wt).expect("restricted wt");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![ms_id, restricted_wt.display().to_string()],
        )?;
        Ok(())
    })
    .expect("set restricted wt");
    fs::set_permissions(&locked_parent, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    let is_inaccessible = fs::symlink_metadata(&restricted_wt)
        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    if is_inaccessible {
        let (st_get_err, body_get_err) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{ms_id}/worktree-removal"),
            None,
        )
        .await;
        assert_eq!(st_get_err, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body_get_err["error"]["code"], "worktree_inspection_failed");
    }
    fs::set_permissions(&locked_parent, fs::Permissions::from_mode(0o700)).expect("chmod 700");

    let af_sid = "af:run-123:lead";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, af_run, archived_at, created_at, updated_at) \
             VALUES (?1, ?2, 'agent', '{\"kind\":\"user\"}', 'af run', 'af:run-123', '{}', 'claude', 'supervised', 'done', ?3, ?3, 'run-123', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            af_desk_db::rusqlite::params![af_sid, project_id, wt_noid.display().to_string()],
        )?;
        Ok(())
    })
    .expect("insert af session");
    let (st_af_get, body_af_get) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{af_sid}/worktree-removal"),
        None,
    )
    .await;
    assert_eq!(st_af_get, StatusCode::CONFLICT);
    assert_eq!(body_af_get["error"]["code"], "af_worktree_forbidden");

    srv.shutdown().await;
}

const FAKE_BOT_CLI: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
here=$(dirname "$0")
case "$1" in
  --version | app-server)
    echo "codex-cli 1.0.0"
    exit 0
    ;;
esac
for arg do last=$arg; done
case "$last" in
  *cleanup-lab-direct*) pwd -P >> "$here/direct.cwd" ;;
  *cleanup-lab-mention*) pwd -P >> "$here/mention.cwd" ;;
esac
printf '%s\n' '{"type":"thread.started","thread_id":"cleanup-lab"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"done"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;

const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/calls.log"
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) name=${2#*/} ;;
    --state) state=$2 ;;
    --head) head=$2 ;;
  esac
  shift
done
if [ -f "$here/$name.during" ]; then
  mv "$here/$name.during" "$here/$name.ran"
  sh "$here/$name.ran" > /dev/null 2>&1
fi
if [ -n "$head" ] && [ -f "$here/$name.slow" ]; then
  sleep 0.3
fi
exec cat "$here/$name.$state.json"
"#;

struct CleanupServer {
    child: std::process::Child,
    port: u16,
}

impl Drop for CleanupServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct WorkFolder {
    session_id: String,
    path: PathBuf,
    repo: PathBuf,
    branch: String,
}

impl WorkFolder {
    fn commit(&self, text: &str) {
        fs::write(self.path.join("work.txt"), text).expect("write work");
        run_git_sync(&self.path, &["add", "work.txt"]);
        run_git_sync(&self.path, &["commit", "-m", text]);
    }

    fn push_to(&self, branch: &str) {
        let target = format!("HEAD:refs/heads/{branch}");
        run_git_sync(&self.path, &["push", "origin", &target]);
    }

    fn head(&self) -> String {
        git_stdout_sync(&self.path, &["rev-parse", "HEAD"])
    }

    fn pull(&self, state: &str, branch: &str) -> Value {
        json!([{ "number": 7, "state": state, "headRefName": branch, "headRefOid": self.head() }])
    }
}

#[derive(Clone)]
struct GitTemplate {
    repo: PathBuf,
    origin: PathBuf,
    main_oid: String,
}

fn is_cleanup_git_template_ready(dir: &Path) -> bool {
    dir.join("repo/.git/HEAD").is_file()
        && dir.join("origin.git/HEAD").is_file()
        && dir.join("main.oid").is_file()
}

fn shared_git_template() -> GitTemplate {
    static TEMPLATE: OnceLock<GitTemplate> = OnceLock::new();
    TEMPLATE
        .get_or_init(|| {
            let git_cache = super::fake_provider::shared_cache_subdir("git");
            let key = format!(
                "{:x}",
                Sha256::digest(
                    b"audit-cleanup-tpl-v1\0main\0README.md\0hello\n\x002026-01-01T00:00:00+0000"
                )
            );
            let target = git_cache.join(&key);
            if !is_cleanup_git_template_ready(&target) {
                if target.exists() {
                    let _ = fs::remove_dir_all(&target);
                }
                let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
                let tmp = git_cache.join(format!(".tmp.{key}.{}.{seq}", std::process::id()));
                let repo = tmp.join("repo");
                let origin = tmp.join("origin.git");
                init_git_repo(&repo);
                run_git_sync(&repo, &["branch", "-M", "main"]);
                let origin_str = origin.to_str().expect("origin");
                run_git_sync(&repo, &["init", "--bare", origin_str]);
                run_git_sync(&repo, &["push", origin_str, "main"]);
                let main_oid = git_stdout_sync(&repo, &["rev-parse", "main"]);
                fs::write(tmp.join("main.oid"), format!("{main_oid}\n")).expect("write main oid");
                if let Err(err) = fs::rename(&tmp, &target) {
                    let _ = fs::remove_dir_all(&tmp);
                    if !is_cleanup_git_template_ready(&target) {
                        panic!("publish cleanup git template {}: {err}", target.display());
                    }
                }
            }
            let repo = target.join("repo");
            let origin = target.join("origin.git");
            let main_oid = fs::read_to_string(target.join("main.oid"))
                .expect("read main oid")
                .trim()
                .to_string();
            GitTemplate {
                repo,
                origin,
                main_oid,
            }
        })
        .clone()
}

struct CleanupLab {
    tmp: TempDirGuard,
    db: Arc<DeskDb>,
    gh: PathBuf,
    provider: &'static str,
}

impl CleanupLab {
    fn new(label: &str, provider: &'static str) -> Self {
        let tmp = TempDirGuard::new(label);
        for dir in ["data", "home", "lock", "gh"] {
            fs::create_dir_all(tmp.path().join(dir)).expect("lab dir");
        }
        let gh = tmp.path().join("gh/gh");
        super::fake_provider::write_executable(&gh, FAKE_GH);
        let db = DeskDb::open(
            &tmp.path().join("data/agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        Self {
            tmp,
            db: Arc::new(db),
            gh,
            provider,
        }
    }

    fn data_dir(&self) -> PathBuf {
        self.tmp.path().join("data")
    }

    fn answer(&self, folder: &str, state: &str, pulls: &Value) {
        let file = self.tmp.path().join(format!("gh/{folder}.{state}.json"));
        fs::write(file, pulls.to_string()).expect("fake gh answer");
    }

    fn gh_calls(&self, about: &str) -> usize {
        fs::read_to_string(self.tmp.path().join("gh/calls.log"))
            .map(|log| {
                log.lines()
                    .filter(|call| call.contains("number,state,headRefName,headRefOid"))
                    .filter(|call| call.contains(about))
                    .count()
            })
            .unwrap_or(0)
    }

    fn folder(&self, name: &str) -> WorkFolder {
        self.folder_for_provider(name, self.provider)
    }

    fn folder_for_provider(&self, name: &str, provider: &str) -> WorkFolder {
        let tmpl = shared_git_template();
        let root = self.tmp.path().join(name);
        let (repo, origin, path) = (root.join("repo"), root.join("origin.git"), root.join("wt"));
        copy_dir_all(&tmpl.repo, &repo);
        copy_dir_all(&tmpl.origin, &origin);
        let url = format!("https://github.com/acme/{name}.git");
        let mut cfg = fs::read_to_string(repo.join(".git/config")).expect("read git config");
        cfg.push_str(&format!(
            "\n[remote \"origin\"]\n\turl = {url}\n\tpushurl = {}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
            origin.display()
        ));
        fs::write(repo.join(".git/config"), cfg).expect("write git config");
        let remote_ref_dir = repo.join(".git/refs/remotes/origin");
        fs::create_dir_all(&remote_ref_dir).expect("create remote ref dir");
        fs::write(remote_ref_dir.join("main"), format!("{}\n", tmpl.main_oid))
            .expect("write origin/main ref");
        let wt = path.to_str().expect("worktree");
        let branch = format!("codeden/{name}");
        run_git_sync(&repo, &["worktree", "add", "-b", &branch, wt, "main"]);
        let (project, _) = self
            .db
            .create_project(&json!({ "name": name, "path": repo.display().to_string() }))
            .expect("create project");
        let session_id = create_desk_session_with_wt(&self.db, &project.id, &path);
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET branch = ?2, base_branch = 'main', provider = ?3 WHERE id = ?1",
                    af_desk_db::rusqlite::params![session_id, branch, provider],
                )?;
                Ok(())
            })
            .expect("record branch and provider");
        WorkFolder {
            session_id,
            path,
            repo,
            branch,
        }
    }

    fn archive_all_ten_days_ago(&self) {
        let ten_days_ago = (chrono::Utc::now() - chrono::Duration::days(10)).to_rfc3339();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET status = 'done', archived_at = ?1, updated_at = ?1",
                    [&ten_days_ago],
                )?;
                Ok(())
            })
            .expect("age sessions");
    }

    async fn sweep(&self, github: GhCli) -> usize {
        af_desk_server::schedule::run_worktree_cleanup_tick_with_github(
            &self.db,
            &self.data_dir(),
            af_desk_db::write::now_millis(),
            None,
            None,
            &github,
        )
        .await
    }

    fn forget_recorded_branches(&self) {
        self.db
            .with_conn(|conn| {
                conn.execute("UPDATE sessions SET branch = NULL, base_branch = NULL", [])?;
                Ok(())
            })
            .expect("forget branches");
    }

    fn install_bot_cli(&self) -> PathBuf {
        let bin = self.tmp.path().join("bin");
        fs::create_dir_all(&bin).expect("bot cli dir");
        let cli = bin.join("codex");
        super::fake_provider::write_executable(&cli, FAKE_BOT_CLI);
        fs::write(
            self.data_dir().join("settings.json"),
            r#"{"models":{"custom":{"codex":["gpt-6.2"]}}}"#,
        )
        .expect("model list");
        cli
    }

    async fn start_server(&self) -> CleanupServer {
        self.start_server_with_cli(None).await
    }

    async fn start_server_with_cli(&self, cli: Option<&Path>) -> CleanupServer {
        let root = self.tmp.path();
        let token = root.join("token.txt");
        fs::write(&token, format!("{TEST_TOKEN}\n")).expect("token");
        fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).expect("chmod token");
        let mut command = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        command.env_remove("AFDESK_TEST_PROVIDER_BIN");
        if let Some(cli) = cli {
            let dir = cli.parent().expect("cli dir").display();
            command
                .env("PATH", format!("{dir}:/usr/bin:/bin"))
                .env("AFDESK_TEST_PROVIDER_BIN", cli);
        }
        let mut child = command
            .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
            .env("AFDESK_TEST_GH_BIN", &self.gh)
            .env("HOME", root.join("home"))
            .args(["--host", "127.0.0.1", "--port", "0", "--token-file"])
            .arg(&token)
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--data-dir")
            .arg(self.data_dir())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(fs::File::create(root.join("server.stderr")).expect("server log"))
            .spawn()
            .expect("spawn server");
        let mut stdout = std::io::BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        std::io::BufRead::read_line(&mut stdout, &mut line).expect("ready line");
        std::thread::spawn(move || std::io::copy(&mut stdout, &mut std::io::sink()));
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        let port = ready["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok());
        let server = CleanupServer {
            child,
            port: port.expect("ready port"),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while TcpStream::connect(("127.0.0.1", server.port))
            .await
            .is_err()
        {
            assert!(Instant::now() < deadline, "server did not listen");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        server
    }
}

fn folder_with_side_branch(lab: &CleanupLab) -> WorkFolder {
    let folder = lab.folder("other-branch");
    run_git_sync(&folder.path, &["checkout", "-b", "feat/side"]);
    folder.commit("only on the side branch");
    run_git_sync(&folder.path, &["checkout", &folder.branch]);
    lab.answer("other-branch", "open", &json!([]));
    lab.answer("other-branch", "all", &json!([]));
    folder
}

fn work_folders_to_keep(lab: &CleanupLab) -> Vec<(WorkFolder, &'static str, &'static str)> {
    work_folders_to_keep_only(lab, None)
}

fn work_folders_to_keep_only(
    lab: &CleanupLab,
    only: Option<&[&str]>,
) -> Vec<(WorkFolder, &'static str, &'static str)> {
    let specs = [
        ("changed", "inspection_failed", "changed during the check"),
        ("unpushed", "unsafe_worktree", "were not pushed"),
        ("other-branch", "unsafe_worktree", "were not pushed"),
        ("left-behind", "unsafe_worktree", "its own HEAD history"),
        ("open-pull", "unsafe_worktree", "acme/open-pull#7"),
        ("other-name", "unsafe_worktree", "acme/other-name#7"),
        ("linked", "unsafe_worktree", "acme/linked#7"),
        ("no-answer", "inspection_failed", "pull request state"),
        ("half-answer", "inspection_failed", "pull request state"),
        ("after-merge", "unsafe_worktree", "were not pushed"),
    ];
    let selected: Vec<_> = specs
        .into_iter()
        .filter(|(name, _, _)| only.is_none_or(|allowed| allowed.contains(name)))
        .collect();
    run_bounded(&selected, 6, |&(name, reason, sentence)| {
        let no_pulls = json!([]);
        let folder = match name {
            "unpushed" => {
                let unpushed = lab.folder("unpushed");
                unpushed.commit("only here");
                lab.answer("unpushed", "open", &no_pulls);
                lab.answer("unpushed", "all", &no_pulls);
                unpushed
            }
            "other-branch" => folder_with_side_branch(lab),
            "left-behind" => {
                let left_behind = lab.folder("left-behind");
                run_git_sync(&left_behind.path, &["checkout", "--detach"]);
                left_behind.commit("detached work");
                run_git_sync(&left_behind.path, &["checkout", &left_behind.branch]);
                lab.answer("left-behind", "open", &no_pulls);
                left_behind
            }
            "open-pull" => {
                let open_pull = lab.folder("open-pull");
                open_pull.commit("in review");
                open_pull.push_to(&open_pull.branch);
                lab.answer(
                    "open-pull",
                    "open",
                    &open_pull.pull("OPEN", &open_pull.branch),
                );
                open_pull
            }
            "other-name" => {
                let other_name = lab.folder("other-name");
                other_name.commit("in review");
                other_name.push_to("feat/other");
                lab.answer("other-name", "open", &other_name.pull("OPEN", "feat/other"));
                other_name
            }
            "linked" => {
                let linked = lab.folder("linked");
                lab.db
                    .bind_session_verified_pr(&BindSessionPrLinkInput {
                        session_id: &linked.session_id,
                        repository: "Acme/Linked",
                        pr_number: 7,
                        server_verified: true,
                    })
                    .expect("link pull request");
                let linked_pull = json!([
                    {
                        "number": 7,
                        "state": "OPEN",
                        "headRefName": "from-elsewhere",
                        "headRefOid": "0".repeat(40)
                    }
                ]);
                lab.answer("linked", "open", &linked_pull);
                linked
            }
            "no-answer" => {
                let no_answer = lab.folder("no-answer");
                no_answer.commit("pushed");
                no_answer.push_to(&no_answer.branch);
                no_answer
            }
            "half-answer" => {
                let half_answer = lab.folder("half-answer");
                half_answer.commit("pushed");
                half_answer.push_to(&half_answer.branch);
                lab.answer("half-answer", "open", &json!([{ "number": 7 }]));
                half_answer
            }
            "after-merge" => {
                let after_merge = lab.folder("after-merge");
                after_merge.commit("merged");
                after_merge.push_to(&after_merge.branch);
                lab.answer("after-merge", "open", &no_pulls);
                let merged = after_merge.pull("MERGED", &after_merge.branch);
                lab.answer("after-merge", "all", &merged);
                after_merge.commit("newer than the merge");
                after_merge
            }
            "changed" => {
                let changed = lab.folder("changed");
                changed.commit("pushed");
                changed.push_to(&changed.branch);
                lab.answer("changed", "open", &no_pulls);
                lab.answer("changed", "all", &no_pulls);
                let during = format!(
                    "cd '{}' && git checkout -b feat/late && git -c commit.gpgsign=false commit --allow-empty -m late && git checkout '{}'",
                    changed.path.display(),
                    changed.branch
                );
                fs::write(lab.tmp.path().join("gh/changed.during"), during).expect("late commit");
                changed
            }
            other => panic!("unknown keep case: {other}"),
        };
        (folder, reason, sentence)
    })
}

fn work_folders_to_remove(lab: &CleanupLab) -> Vec<WorkFolder> {
    work_folders_to_remove_only(lab, None)
}

fn work_folders_to_remove_only(lab: &CleanupLab, only: Option<&[&str]>) -> Vec<WorkFolder> {
    let names = ["untouched", "pushed", "merged", "closed", "rebased"];
    let selected: Vec<_> = names
        .into_iter()
        .filter(|name| only.is_none_or(|allowed| allowed.contains(name)))
        .collect();
    run_bounded(&selected, 6, |&name| match name {
        "untouched" => lab.folder("untouched"),
        "pushed" => {
            let pushed = lab.folder("pushed");
            pushed.commit("pushed");
            pushed.push_to(&pushed.branch);
            lab.answer("pushed", "open", &json!([]));
            pushed
        }
        "merged" | "closed" => {
            let state = name.to_ascii_uppercase();
            let folder = lab.folder(name);
            folder.commit("reviewed");
            folder.push_to(&folder.branch);
            run_git_sync(
                &folder.path,
                &["push", "origin", "--delete", &folder.branch],
            );
            lab.answer(name, "open", &json!([]));
            lab.answer(name, "all", &folder.pull(&state, &folder.branch));
            folder
        }
        "rebased" => {
            let rebased = lab.folder("rebased");
            fs::write(rebased.repo.join("main.txt"), "newer main").expect("write main");
            run_git_sync(&rebased.repo, &["add", "main.txt"]);
            run_git_sync(&rebased.repo, &["commit", "-m", "newer main"]);
            run_git_sync(&rebased.repo, &["push", "origin", "main"]);
            run_git_sync(&rebased.path, &["rebase", "main"]);
            for neighbor in ["near-1", "near-2", "near-3"] {
                run_git_sync(&rebased.repo, &["branch", neighbor, "main"]);
            }
            rebased.commit("reviewed");
            rebased.push_to(&rebased.branch);
            run_git_sync(
                &rebased.path,
                &["push", "origin", "--delete", &rebased.branch],
            );
            lab.answer("rebased", "open", &json!([]));
            lab.answer("rebased", "all", &rebased.pull("MERGED", &rebased.branch));
            rebased
        }
        other => panic!("unknown remove case: {other}"),
    })
}

async fn archive_folder(port: u16, folder: &WorkFolder) -> Value {
    let path = format!("/api/sessions/{}/archive", folder.session_id);
    let (status, body) = http_req(port, Method::POST, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{}: {body}", folder.branch);
    assert!(
        body["session"]["archivedAt"].is_string(),
        "{}: {body}",
        folder.branch
    );
    body["worktree"].clone()
}

#[tokio::test]
async fn archive_keeps_unpublished_work_and_removes_published_work() {
    let lab = CleanupLab::new("publish-archive", "first-seen");
    let to_keep = work_folders_to_keep(&lab);
    let to_remove = work_folders_to_remove(&lab);
    let server = lab.start_server().await;
    let port = server.port;
    let limit = tokio::sync::Semaphore::new(6);

    futures_util::future::join_all(to_keep.iter().map(|(folder, reason, sentence)| {
        let limit = &limit;
        async move {
            let _permit = limit.acquire().await.expect("semaphore open");
            let worktree = archive_folder(port, folder).await;
            assert_eq!(
                worktree["status"], "kept_changes",
                "{}: {worktree}",
                folder.branch
            );
            assert_eq!(worktree["reason"], *reason, "{}: {worktree}", folder.branch);
            let message = worktree["message"].as_str().unwrap_or_else(|| {
                panic!("{}: missing reason sentence: {worktree}", folder.branch)
            });
            assert!(message.contains(sentence), "{}: {worktree}", folder.branch);
            assert!(
                folder.path.join("README.md").exists(),
                "{}: {worktree}",
                folder.branch
            );
        }
    }))
    .await;
    futures_util::future::join_all(to_remove.iter().map(|folder| {
        let limit = &limit;
        async move {
            let _permit = limit.acquire().await.expect("semaphore open");
            let tip = git_stdout_sync(&folder.repo, &["rev-parse", &folder.branch]);
            let worktree = archive_folder(port, folder).await;
            assert_eq!(
                worktree["status"], "removed",
                "{}: {worktree}",
                folder.branch
            );
            assert!(
                worktree["reason"].is_null(),
                "{}: {worktree}",
                folder.branch
            );
            assert!(!folder.path.exists(), "{}", folder.branch);
            let kept_tip = git_stdout_sync(&folder.repo, &["rev-parse", &folder.branch]);
            assert_eq!(kept_tip, tip, "{}", folder.branch);
        }
    }))
    .await;

    let calls = lab.gh_calls("");
    assert!(calls > 0);
    assert_eq!(lab.gh_calls("acme/rebased"), 2);
    futures_util::future::join_all(to_keep.iter().map(|(folder, _, sentence)| {
        let limit = &limit;
        async move {
            let _permit = limit.acquire().await.expect("semaphore open");
            let path = format!("/api/sessions/{}/worktree-removal", folder.session_id);
            let (status, target) = http_req(port, Method::GET, &path, None).await;
            assert_eq!(status, StatusCode::OK, "{}: {target}", folder.branch);
            let confirmed = json!({
                "sessionId": folder.session_id,
                "projectId": target["projectId"],
                "worktreePath": target["worktreePath"],
                "expectedFingerprint": target["expectedFingerprint"],
                "confirm": true
            });
            let (status, body) = http_req(port, Method::POST, &path, Some(confirmed)).await;
            if *sentence == "its own HEAD history" {
                assert_eq!(status, StatusCode::CONFLICT, "{}: {body}", folder.branch);
                assert_eq!(
                    body["error"]["code"], "worktree_unsafe",
                    "{}: {body}",
                    folder.branch
                );
                let message = body["error"]["message"].as_str().expect("reason sentence");
                assert!(message.contains(sentence), "{}: {body}", folder.branch);
                assert!(
                    folder.path.join("README.md").exists(),
                    "{}: {body}",
                    folder.branch
                );
            } else {
                assert_eq!(status, StatusCode::OK, "{}: {body}", folder.branch);
                assert_eq!(
                    body["worktree"]["status"], "removed",
                    "{}: {body}",
                    folder.branch
                );
                assert!(!folder.path.exists(), "{}", folder.branch);
            }
        }
    }))
    .await;
    assert_eq!(lab.gh_calls(""), calls);
}

#[tokio::test]
async fn archive_checks_published_work_for_every_provider() {
    let lab = CleanupLab::new("publish-providers", "first-seen");
    let provider = "first-seen";
    let cases = [
        (provider, "open", "kept_changes"),
        (provider, "done", "removed"),
    ];
    let folders = run_bounded(&cases, 6, |&(provider, kind, status)| {
        let name = format!("{kind}-{provider}");
        let folder = lab.folder_for_provider(&name, provider);
        folder.commit("pushed");
        folder.push_to(&folder.branch);
        let pulls = match kind {
            "open" => folder.pull("OPEN", &folder.branch),
            _ => json!([]),
        };
        lab.answer(&name, "open", &pulls);
        (provider, kind, status, folder)
    });
    let server = lab.start_server().await;
    let port = server.port;
    for (provider, kind, status, folder) in &folders {
        let path = format!("/api/sessions/{}/archive", folder.session_id);
        let (_, body) = http_req(port, Method::POST, &path, None).await;
        assert_eq!(
            body["session"]["provider"], *provider,
            "provider={provider} kind={kind}: {body}"
        );
        assert_eq!(
            body["worktree"]["status"], *status,
            "provider={provider} kind={kind}: {body}"
        );
        assert_eq!(
            folder.path.exists(),
            *kind == "open",
            "provider={provider} kind={kind}: {body}"
        );
    }
}

#[tokio::test]
async fn archive_keeps_unpushed_commits_left_on_another_branch() {
    let lab = CleanupLab::new("publish-side", "claude");
    let folder = folder_with_side_branch(&lab);
    let server = lab.start_server().await;
    let archive = format!("/api/sessions/{}/archive", folder.session_id);

    let (_, kept) = http_req(server.port, Method::POST, &archive, None).await;
    assert_eq!(kept["worktree"]["reason"], "unsafe_worktree", "{kept}");
    assert!(folder.path.join("README.md").exists());
    assert_eq!(lab.gh_calls("--head feat/side"), 1);
    assert_eq!(lab.gh_calls("--head"), 1);

    run_git_sync(&folder.repo, &["push", "origin", "feat/side"]);
    let (_, removed) = http_req(server.port, Method::POST, &archive, None).await;
    assert_eq!(removed["worktree"]["status"], "removed", "{removed}");
    assert!(!folder.path.exists());
}

#[tokio::test]
async fn ttl_sweep_rechecks_settings_after_checking_published_work() {
    let lab = CleanupLab::new("ttl-policy", "first-seen");
    let folders = work_folders_to_remove_only(&lab, Some(&["pushed"]));
    lab.archive_all_ten_days_ago();
    let settings = lab.data_dir().join("settings.json");
    let gh = GhCli::with_bin(lab.gh.clone());
    for changed in [
        r#"{"worktrees":{"cleanup":false}}"#,
        r#"{"worktrees":{"afterDays":30}}"#,
        "{",
    ] {
        fs::write(&settings, "{}").unwrap();
        fs::write(
            lab.tmp.path().join("gh/pushed.during"),
            format!(r#"printf '%s' '{changed}' > "$(dirname "$0")/../data/settings.json""#),
        )
        .unwrap();
        let removed = lab.sweep(gh.clone()).await;
        assert_eq!(fs::read_to_string(&settings).unwrap(), changed);
        assert_eq!(removed, 0);
        assert!(folders[0].path.join("README.md").exists());
    }
    fs::write(&settings, "{}").unwrap();
    assert_eq!(lab.sweep(gh).await, 1);
    assert!(!folders[0].path.exists());
}

#[tokio::test]
async fn hourly_sweep_keeps_unpublished_work_with_default_settings_after_an_upgrade() {
    let lab = CleanupLab::new("publish-sweep", "first-seen");
    let to_keep = work_folders_to_keep(&lab);
    let to_remove = work_folders_to_remove(&lab);
    lab.archive_all_ten_days_ago();
    let recorded_prs = lab
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM sessions WHERE pr IS NOT NULL",
                [],
                |row| row.get::<_, u32>(0),
            )?)
        })
        .expect("count recorded pull requests");
    assert_eq!(recorded_prs, 0);
    assert!(!lab.data_dir().join("settings.json").exists());

    assert_eq!(
        lab.sweep(GhCli::with_bin(lab.gh.clone())).await,
        to_remove.len()
    );
    for folder in &to_remove {
        assert!(!folder.path.exists());
    }
    for (folder, _, sentence) in &to_keep {
        assert!(folder.path.join("README.md").exists(), "{sentence}");
        let session = lab.db.get_session(&folder.session_id).expect("session");
        assert!(session.worktree_removed_at.is_none());
    }

    let silent = lab.tmp.path().join("gh/silent");
    super::fake_provider::write_executable(&silent, "#!/bin/sh\nexec sleep 30\n");
    let silent = GhCli::with_bin(silent).with_timeout(Duration::from_millis(50));
    assert_eq!(lab.sweep(silent).await, 0);

    for name in ["open-pull", "other-name", "linked", "no-answer"] {
        lab.answer(name, "open", &json!([]));
    }
    assert_eq!(lab.sweep(GhCli::with_bin(lab.gh.clone())).await, 4);
}

#[tokio::test]
async fn hourly_sweep_keeps_a_folder_when_many_branch_lookups_exceed_the_time_limit() {
    let lab = CleanupLab::new("publish-slow", "first-seen");
    let folder = lab.folder("many-branches");
    let mut merged = Vec::new();
    for number in 1..=6 {
        let branch = format!("side-{number}");
        run_git_sync(&folder.path, &["checkout", "-b", &branch, "main"]);
        folder.commit(&branch);
        merged.push(json!({
            "number": number, "state": "MERGED", "headRefName": branch, "headRefOid": folder.head()
        }));
    }
    run_git_sync(&folder.path, &["checkout", &folder.branch]);
    lab.answer("many-branches", "open", &json!([]));
    lab.answer("many-branches", "all", &json!(merged));
    lab.archive_all_ten_days_ago();

    let slow = lab.tmp.path().join("gh/many-branches.slow");
    fs::write(&slow, "").expect("slow answers");
    let limited = GhCli::with_bin(lab.gh.clone()).with_timeout(Duration::from_secs(1));
    assert_eq!(lab.sweep(limited).await, 0);
    assert!(folder.path.join("README.md").exists());
    assert!((1..6).contains(&lab.gh_calls("--head side-")));

    fs::remove_file(&slow).expect("fast answers");
    assert_eq!(lab.sweep(GhCli::with_bin(lab.gh.clone())).await, 1);
    assert!(!folder.path.exists());
}

async fn folder_the_bot_ran_in(log: &Path) -> PathBuf {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(line) = fs::read_to_string(log)
            .ok()
            .and_then(|text| text.lines().next().map(str::to_string))
        {
            return PathBuf::from(line);
        }
        assert!(Instant::now() < deadline, "the bot never ran: {log:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn cleanup_keeps_the_folder_a_mentioned_bot_works_in_while_its_pull_request_is_open() {
    let lab = CleanupLab::new("publish-bot", "codex");
    let folder = lab.folder("bot-work");
    folder.commit("in review");
    folder.push_to(&folder.branch);
    lab.answer("bot-work", "open", &folder.pull("OPEN", &folder.branch));
    lab.db
        .create_bot(&json!({
            "botId": "work-bot",
            "slug": "work-bot",
            "displayName": "Work Bot",
            "agentHarness": "codex"
        }))
        .expect("create bot");
    let cli = lab.install_bot_cli();
    let server = lab.start_server_with_cli(Some(&cli)).await;

    let messages = format!("/api/sessions/{}/messages", folder.session_id);
    let (status, body) = http_req(
        server.port,
        Method::POST,
        &messages,
        Some(json!({ "text": "@work-bot cleanup-lab-mention" })),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let session_folder = folder_the_bot_ran_in(&cli.with_file_name("mention.cwd")).await;
    assert_eq!(
        session_folder,
        fs::canonicalize(&folder.path).expect("session folder")
    );
    wait_for_session_status(server.port, &folder.session_id, "idle").await;

    let (status, body) = http_req(
        server.port,
        Method::POST,
        "/api/bots/work-bot/messages",
        Some(json!({ "content": "cleanup-lab-direct" })),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let own_folder = folder_the_bot_ran_in(&cli.with_file_name("direct.cwd")).await;
    assert!(own_folder.ends_with("bots/work-bot"), "{own_folder:?}");
    let notes = own_folder.join("bot-notes.txt");
    fs::write(&notes, "kept").expect("bot notes");

    let archive = format!("/api/sessions/{}/archive", folder.session_id);
    let (status, body) = http_req(server.port, Method::POST, &archive, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["worktree"]["reason"], "unsafe_worktree", "{body}");
    let message = body["worktree"]["message"]
        .as_str()
        .expect("reason sentence");
    assert!(message.contains("acme/bot-work#7"), "{body}");
    assert!(folder.path.join("README.md").exists());
    drop(server);

    lab.archive_all_ten_days_ago();
    assert_eq!(lab.sweep(GhCli::with_bin(lab.gh.clone())).await, 0);
    assert!(folder.path.join("README.md").exists());

    lab.answer("bot-work", "open", &json!([]));
    assert_eq!(lab.sweep(GhCli::with_bin(lab.gh.clone())).await, 1);
    assert!(!folder.path.exists());
    assert_eq!(fs::read_to_string(&notes).expect("bot notes"), "kept");
}

#[tokio::test]
async fn hourly_sweep_checks_published_work_when_a_session_recorded_no_branch() {
    let lab = CleanupLab::new("publish-unrecorded", "first-seen");
    let to_keep = work_folders_to_keep_only(
        &lab,
        Some(&["unpushed", "other-branch", "left-behind", "open-pull"]),
    );
    let to_remove = work_folders_to_remove_only(&lab, Some(&["untouched", "pushed"]));
    lab.forget_recorded_branches();
    lab.archive_all_ten_days_ago();

    assert_eq!(
        lab.sweep(GhCli::with_bin(lab.gh.clone())).await,
        to_remove.len()
    );
    for folder in &to_remove {
        assert!(!folder.path.exists(), "{}", folder.branch);
    }
    for (folder, _, sentence) in &to_keep {
        assert!(folder.path.join("README.md").exists(), "{sentence}");
        let session = lab.db.get_session(&folder.session_id).expect("session");
        assert!(session.worktree_removed_at.is_none(), "{sentence}");
    }
}

#[tokio::test]
async fn manual_removal_keeps_head_history_only_commits_until_preserved_by_a_ref() {
    let lab = CleanupLab::new("manual-head-history", "first-seen");
    let orphan = lab.folder("orphan");
    run_git_sync(&orphan.path, &["checkout", "--detach"]);
    orphan.commit("detached work");
    let orphan_sha = orphan.head();
    run_git_sync(&orphan.path, &["checkout", &orphan.branch]);

    let reset_on_branch = lab.folder("reset-on-branch");
    reset_on_branch.commit("kept in branch reflog");
    let reset_sha = reset_on_branch.head();
    run_git_sync(&reset_on_branch.path, &["reset", "--hard", "HEAD~1"]);

    let rebased_twice = lab.folder("rebased-twice");
    rebased_twice.commit("first feature commit");
    rebased_twice.commit("second feature commit");
    fs::write(rebased_twice.repo.join("main-1.txt"), "main 1\n").expect("write main-1");
    run_git_sync(&rebased_twice.repo, &["add", "main-1.txt"]);
    run_git_sync(&rebased_twice.repo, &["commit", "-m", "main 1"]);
    run_git_sync(&rebased_twice.path, &["rebase", "main"]);
    let middle_rebased_sha = git_stdout_sync(&rebased_twice.path, &["rev-parse", "HEAD~1"]);
    let tip_rebased_sha = rebased_twice.head();
    fs::write(rebased_twice.repo.join("main-2.txt"), "main 2\n").expect("write main-2");
    run_git_sync(&rebased_twice.repo, &["add", "main-2.txt"]);
    run_git_sync(&rebased_twice.repo, &["commit", "-m", "main 2"]);
    run_git_sync(&rebased_twice.path, &["rebase", "main"]);
    let head_reflog = git_stdout_sync(
        &rebased_twice.path,
        &["log", "-g", "--format=%H", "HEAD", "--"],
    );
    assert!(head_reflog.lines().any(|sha| sha == middle_rebased_sha));
    let branch_reflog = git_stdout_sync(
        &rebased_twice.repo,
        &["log", "-g", "--format=%H", "--branches", "--"],
    );
    assert!(!branch_reflog.lines().any(|sha| sha == middle_rebased_sha));
    assert!(branch_reflog.lines().any(|sha| sha == tip_rebased_sha));

    lab.archive_all_ten_days_ago();
    let server = lab.start_server().await;
    let remove = async |folder: &WorkFolder| {
        let path = format!("/api/sessions/{}/worktree-removal", folder.session_id);
        let (status, target) = http_req(server.port, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{target}");
        let confirmed = json!({
            "sessionId": folder.session_id,
            "projectId": target["projectId"],
            "worktreePath": target["worktreePath"],
            "expectedFingerprint": target["expectedFingerprint"],
            "confirm": true
        });
        http_req(server.port, Method::POST, &path, Some(confirmed)).await
    };

    let (status, body) = remove(&orphan).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "worktree_unsafe", "{body}");
    let message = body["error"]["message"].as_str().expect("reason sentence");
    assert!(message.contains("its own HEAD history"), "{body}");
    assert!(orphan.path.join("README.md").exists(), "{body}");
    assert_eq!(
        git_stdout_sync(&orphan.repo, &["cat-file", "-t", &orphan_sha]),
        "commit"
    );

    let (status, body) = remove(&reset_on_branch).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["worktree"]["status"], "removed", "{body}");
    assert!(!reset_on_branch.path.exists());
    assert_eq!(
        git_stdout_sync(&reset_on_branch.repo, &["cat-file", "-t", &reset_sha]),
        "commit"
    );

    let (status, body) = remove(&rebased_twice).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["worktree"]["status"], "removed", "{body}");
    assert!(!rebased_twice.path.exists());
    assert_eq!(
        git_stdout_sync(
            &rebased_twice.repo,
            &["cat-file", "-t", &middle_rebased_sha]
        ),
        "commit"
    );
    assert_eq!(
        git_stdout_sync(&rebased_twice.repo, &["cat-file", "-t", &tip_rebased_sha]),
        "commit"
    );

    run_git_sync(&orphan.repo, &["branch", "saved-detached", &orphan_sha]);
    let (status, body) = remove(&orphan).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["worktree"]["status"], "removed", "{body}");
    assert!(!orphan.path.exists());
    assert_eq!(
        git_stdout_sync(&orphan.repo, &["rev-parse", "saved-detached"]),
        orphan_sha
    );
    assert_eq!(lab.gh_calls(""), 0);
}
