#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::rooms::RoomActionProposalInsert;
use af_desk_server::boot_hold::StartupStep;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach::{
    AfAttachConfig, AfAttachSupervisor, AttachClock, AttachRetryCleared, RunAttachState,
};
use af_desk_server::features::af_cli::attach_plan::ATTACH_FIRST_INPUT;
use af_desk_server::features::af_cli::cli::{
    AfSupervisedSpawn, scope_exec_argv, spawn_af_supervised,
};
use af_desk_server::routes_wave0::HostRuntimeState;
use af_desk_server::server::{RunningServer, spawn_server_with_attach_config};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

macro_rules! approved_delegation_body {
    ($fx:expr, $bot:expr, $body:expr) => {{
        let mut body: Value = $body;
        let step_id = format!("step-{}", uuid::Uuid::new_v4());
        let run_id = format!("run-{}", uuid::Uuid::new_v4());
        let repo_id = body["projectId"].as_str().expect("projectId").to_string();
        let task = body["task"].as_str().expect("task").to_string();
        let (st, created) = $fx
            .request(
                Method::POST,
                &format!("/api/bots/{}/approvals", $bot),
                json!({
                    "runId": run_id,
                    "stepId": step_id,
                    "actionClass": "af_delegate",
                    "repoId": repo_id,
                    "task": task,
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let approval_id = created["approvalId"].as_str().expect("approvalId").to_string();
        let (st, approved) = $fx
            .request(
                Method::POST,
                &format!("/api/bots/{}/approvals/{approval_id}/approve", $bot),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{approved}");
        body["approvalId"] = json!(approval_id);
        body["runId"] = json!(run_id);
        body["stepId"] = json!(step_id);
        body["policyEpoch"] = created["policyEpoch"].clone();
        body
    }};
}

fn init_git_repo_with_fixed_commit(dir: &Path) {
    let run = |args: &[&str]| {
        let status = af_desk_server::git_env::git_std_command()
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?} failed");
    };
    run(&["init", "-q"]);
    run(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "base",
    ]);
}

const TOKEN: &str = "attach-loop-e2e-token-0123456789abcdef";
const FAKE_HOST_ID: &str = "0190a1b2-c3d4-7e5f-8a9b-00000000f00d";
const FAKE_AF_SOURCE: &str = include_str!("fixtures/fake_af_stateful.sh");

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

#[derive(Debug, Clone)]
struct FakeCall {
    human: String,
    cwd: String,
    argv: Vec<String>,
}

impl FakeCall {
    fn verb(&self) -> (&str, &str) {
        (
            self.argv.first().map(String::as_str).unwrap_or_default(),
            self.argv.get(1).map(String::as_str).unwrap_or_default(),
        )
    }

    fn flag(&self, name: &str) -> Option<&str> {
        self.argv
            .iter()
            .position(|a| a == name)
            .and_then(|i| self.argv.get(i + 1))
            .map(String::as_str)
    }
}

struct FakeAf {
    bin: PathBuf,
    state: PathBuf,
}

impl FakeAf {
    fn install(dir: &Path) -> Self {
        fs::create_dir_all(dir).expect("create fake af dir");
        let bin = dir.join("af");
        fs::write(&bin, FAKE_AF_SOURCE).expect("write fake af");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        let state = dir.join("fake-af-state");
        fs::create_dir_all(state.join("runs")).expect("create fake af state");
        Self { bin, state }
    }

    fn knob(&self, name: &str, value: &str) {
        fs::write(self.state.join(name), value).expect("write fake af knob");
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(&self.bin)
            .args(args)
            .env_remove("AF_HUMAN_SURFACE")
            .output()
            .expect("run fake af")
    }

    fn calls(&self) -> Vec<FakeCall> {
        let raw = fs::read_to_string(self.state.join("calls.log")).unwrap_or_default();
        let mut out = Vec::new();
        let mut current: Option<FakeCall> = None;
        for line in raw.lines() {
            if line == "CALL" {
                current = Some(FakeCall {
                    human: String::new(),
                    cwd: String::new(),
                    argv: Vec::new(),
                });
            } else if line == "END" {
                out.extend(current.take());
            } else if let Some(call) = current.as_mut() {
                if let Some(v) = line.strip_prefix("HUMAN ") {
                    call.human = v.to_string();
                } else if let Some(v) = line.strip_prefix("CWD ") {
                    call.cwd = v.to_string();
                } else if let Some(v) = line.strip_prefix("ARG ") {
                    call.argv.push(v.to_string());
                }
            }
        }
        out
    }

    fn calls_of(&self, verb: (&str, &str)) -> Vec<FakeCall> {
        self.calls()
            .into_iter()
            .filter(|c| {
                let (a, b) = c.verb();
                a == verb.0 && (verb.1.is_empty() || b == verb.1)
            })
            .collect()
    }

    fn run_file(&self, run: &str, name: &str) -> String {
        fs::read_to_string(self.state.join("runs").join(run).join(name)).unwrap_or_default()
    }

    fn start_run(&self, origin: &str, host: Option<&str>) -> String {
        let mut args = vec!["start", "--origin", origin];
        if let Some(h) = host {
            args.extend(["--host", h]);
        }
        args.push("task");
        let out = self.run(&args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let first = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(ToString::to_string)
            .expect("requested line");
        let val: Value = serde_json::from_str(&first).expect("requested json");
        val["run"].as_str().expect("run id").to_string()
    }

    fn board_run(&self, run: &str) -> Value {
        let out = self.run(&["status", "--board", "--run", run]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let val: Value = serde_json::from_slice(&out.stdout).expect("board json");
        val["runs"][0].clone()
    }

    fn worktree(&self, run: &str) -> PathBuf {
        PathBuf::from(self.run_file(run, "worktree"))
    }
}

fn temp_root(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("af-attach-{tag}-{}", uuid::Uuid::new_v4()))
}

const WAIT_LIMIT: Duration = Duration::from_secs(60);
const STALL_LIMIT: Duration = Duration::from_secs(10);

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(40));
    }
}

async fn wait_until_async(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_until_progress(
    af: &FakeAf,
    progress_verb: (&str, &str),
    what: &str,
    mut check: impl FnMut() -> bool,
) {
    let hard_deadline = Instant::now() + WAIT_LIMIT;
    let mut last_count = af.calls_of(progress_verb).len();
    let mut stall_deadline = Instant::now() + STALL_LIMIT;
    while !check() {
        let count = af.calls_of(progress_verb).len();
        if count != last_count {
            last_count = count;
            stall_deadline = Instant::now() + STALL_LIMIT;
        }
        let now = Instant::now();
        assert!(
            now < stall_deadline,
            "stalled waiting for {what} (no af {} {} activity for {STALL_LIMIT:?}, count={last_count})",
            progress_verb.0,
            progress_verb.1
        );
        assert!(now < hard_deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn status_file_scope(path: &Path) -> Option<Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(raw.trim()).ok())
}

struct ServerFixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
    af: FakeAf,
}

impl ServerFixture {
    async fn start(tag: &str) -> Self {
        let root = temp_root(tag);
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        fs::create_dir_all(&data_dir).expect("create data dir");
        let af = FakeAf::install(&root.join("bin"));
        let state_root = root.join("state-a");
        fs::create_dir_all(&state_root).expect("create state root");
        af.knob("state_root", &state_root.display().to_string());
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af.bin.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");
        let server = spawn_server_with_attach_config(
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
                version: "attach-loop-e2e".to_string(),
                instance_id: "attach-loop-e2e".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
            None,
        )
        .await
        .expect("spawn server");
        Self {
            server,
            root,
            data_dir,
            af,
        }
    }

    fn create_git_repo(&self, name: &str) -> PathBuf {
        let repo_dir = self.root.join(name);
        fs::create_dir_all(&repo_dir).expect("create repo dir");
        init_git_repo_with_fixed_commit(&repo_dir);
        repo_dir
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(conn);
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(Bytes::from(body.to_string())))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        (status, serde_json::from_slice(&raw).expect("parse json"))
    }

    async fn route_start_raw(&self, repo: &Path, card: &str, extra: Value) -> (StatusCode, Value) {
        let mut body = json!({
            "project": repo.display().to_string(),
            "card": card,
            "task": "hello",
            "human": false,
            "host": "client-chosen-host"
        });
        if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        self.request(Method::POST, "/api/af/start", body).await
    }

    async fn route_start(&self, repo: &Path, card: &str) -> Value {
        let (st, body) = self.route_start_raw(repo, card, json!({})).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        body
    }

    async fn commit_room_card_delegation(&self, repo: &Path) -> Value {
        let (st, proj) = self
            .request(
                Method::POST,
                "/api/projects",
                json!({
                    "id": "proj-attach",
                    "name": "Attach Repo",
                    "path": repo.display().to_string(),
                    "defaultBranch": "main"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{proj}");
        let (st, bot) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "bot-attach",
                    "slug": "attach-coder",
                    "displayName": "코딩 봇",
                    "role": "coding",
                    "agentHarness": "codex"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
        let (st, room) = self
            .request(
                Method::POST,
                "/api/bots/rooms",
                json!({
                    "roomId": "room-attach",
                    "name": "붙이기 룸",
                    "mode": "coordinator",
                    "members": ["bot-attach"],
                    "autoRun": false
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{room}");
        let card = self
            .open_db()
            .create_p4_room_action_proposal_card(
                "room-attach",
                None,
                Some("bot-attach"),
                &RoomActionProposalInsert {
                    reason: "새 브랜치에서 구현 시작".to_string(),
                    prompt: Some("Add endpoint".to_string()),
                    options_json: r#"[{"optionId":"opt-code","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#.to_string(),
                    evidence_json: None,
                    expires_at: Some(af_desk_db::write::now_millis() + 60_000),
                },
            )
            .expect("create card");
        let card_id = card["cardId"].as_str().expect("card id").to_string();
        let (st, commit) = self
            .request(
                Method::POST,
                &format!("/api/bots/rooms/room-attach/cards/{card_id}/commit"),
                json!({
                    "actionKind": "start_coding_new_branch",
                    "params": {
                        "projectId": "proj-attach",
                        "branchName": "feat/attach",
                        "task": "Implement attach"
                    }
                }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{commit}");
        commit
    }
}

impl Drop for ServerFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.root.join("data-workspaces"));
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn only_run_dir(af: &FakeAf) -> String {
    let runs: Vec<String> = fs::read_dir(af.state.join("runs"))
        .expect("read runs")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    runs[0].clone()
}

#[tokio::test]
async fn invoker_start_passes_host() {
    let fx = ServerFixture::start("t7").await;
    let repo = fx.create_git_repo("repo-t7");

    let first = fx.route_start(&repo, "c1").await;
    assert_eq!(first["code"], 0, "{first}");

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(
        &starts[0].argv[..7],
        &[
            "start".to_string(),
            "--request-id".to_string(),
            starts[0].argv[2].clone(),
            "--origin".to_string(),
            "card:c1".to_string(),
            "--host".to_string(),
            FAKE_HOST_ID.to_string(),
        ]
    );
    assert!(!starts[0].argv.iter().any(|a| a == "client-chosen-host"));
    let run = only_run_dir(&fx.af);
    assert_eq!(fx.af.run_file(&run, "host"), FAKE_HOST_ID);

    let host_reads = fx.af.calls_of(("host", "id"));
    assert_eq!(host_reads.len(), 1, "{host_reads:?}");
    assert_eq!(host_reads[0].human, "unset");

    let second = fx.route_start(&repo, "c2").await;
    assert_eq!(second["code"], 0, "{second}");
    assert_eq!(fx.af.calls_of(("host", "id")).len(), 1);
    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[1].flag("--host"), Some(FAKE_HOST_ID));
}

#[tokio::test]
async fn invoker_route_start_is_human_surface_and_delegation_start_is_not() {
    let fx = ServerFixture::start("human").await;
    let repo = fx.create_git_repo("repo-human");

    let routed = fx.route_start(&repo, "c-human").await;
    assert_eq!(routed["code"], 0, "{routed}");
    let commit = fx.commit_room_card_delegation(&repo).await;
    assert_eq!(commit["execution"]["delegated"], true, "{commit}");

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 2, "{starts:?}");
    let route = starts
        .iter()
        .find(|c| c.flag("--origin") == Some("card:c-human"))
        .expect("route start");
    assert_eq!(route.human, "1");
    let delegated = starts
        .iter()
        .find(|c| c.flag("--origin").is_some_and(|o| o.starts_with("bot:")))
        .expect("delegation start");
    assert_eq!(delegated.human, "unset");
}

#[tokio::test]
async fn invoker_delegation_start_passes_host_and_core_grammar_origin() {
    let fx = ServerFixture::start("deleg").await;
    let repo = fx.create_git_repo("repo-deleg");

    let commit = fx.commit_room_card_delegation(&repo).await;
    assert_eq!(commit["execution"]["delegated"], true, "{commit}");
    let delegation_id = commit["execution"]["delegationId"]
        .as_str()
        .expect("delegation id")
        .to_string();
    let request_id = commit["execution"]["requestId"]
        .as_str()
        .expect("request id")
        .to_string();

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 1, "{starts:?}");
    let origin = starts[0].flag("--origin").expect("origin").to_string();
    assert_eq!(starts[0].flag("--host"), Some(FAKE_HOST_ID));
    assert_eq!(starts[0].flag("--request-id"), Some(request_id.as_str()));

    let rec = fx
        .open_db()
        .get_af_delegation(&delegation_id)
        .expect("read delegation");
    assert_ne!(rec.status, "FAILED");
    assert!(rec.step_id.starts_with("af_delegate_"), "{}", rec.step_id);
    assert_eq!(origin, format!("bot:{}", rec.step_id));
    assert_eq!(
        request_id,
        af_protocol::af_delegation_request_id(&rec.run_id, &rec.step_id)
    );
    assert_eq!(rec.request_id, request_id);
    let receipt = rec.receipt_json.expect("receipt");
    assert_eq!(receipt["origin"], origin);
    assert_eq!(receipt["originKind"], "room");
    assert_eq!(receipt["originRoomId"], "room-attach");
    let run = only_run_dir(&fx.af);
    assert_eq!(fx.af.run_file(&run, "origin"), origin);
    assert_eq!(fx.af.run_file(&run, "host"), FAKE_HOST_ID);
}

#[tokio::test]
async fn invoker_route_start_fails_closed_when_host_id_is_unavailable() {
    let fx = ServerFixture::start("nohost").await;
    fx.af.knob("host_id_fail", "1");
    let repo = fx.create_git_repo("repo-nohost");

    let (st, body) = fx.route_start_raw(&repo, "c-nohost", json!({})).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "host_id_unavailable", "{body}");
    assert!(fx.af.calls_of(("start", "")).is_empty());
    assert_eq!(fx.af.calls_of(("host", "id")).len(), 1);

    fs::remove_file(fx.af.state.join("host_id_fail")).expect("clear knob");
    let res = fx.route_start(&repo, "c-nohost").await;
    assert_eq!(res["code"], 0, "{res}");
    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].flag("--host"), Some(FAKE_HOST_ID));
    assert!(!starts[0].argv.iter().any(|a| a == "client-chosen-host"));
}

#[tokio::test]
async fn invoker_delegation_fails_closed_when_host_id_is_unavailable() {
    let fx = ServerFixture::start("deleg-nohost").await;
    fx.af.knob("host_id_fail", "1");
    let repo = fx.create_git_repo("repo-deleg-nohost");

    let commit = fx.commit_room_card_delegation(&repo).await;
    assert_eq!(commit["execution"]["delegated"], false, "{commit}");
    assert_eq!(
        commit["execution"]["fallbackReasonCode"], "host_id_unavailable",
        "{commit}"
    );
    assert!(fx.af.calls_of(("start", "")).is_empty());
    let records = fx
        .open_db()
        .list_af_delegations(Some("proj-attach"), None)
        .expect("list delegations");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].status, "FAILED");
    let receipt = records[0].receipt_json.clone().expect("receipt");
    assert_eq!(receipt["fallbackReasonCode"], "host_id_unavailable");
}

#[tokio::test]
async fn invoker_route_start_rejects_client_host_in_argv_before_any_af_call() {
    let fx = ServerFixture::start("argv-host").await;
    let repo = fx.create_git_repo("repo-argv-host");
    for extra in [
        json!(["--host", FAKE_HOST_ID]),
        json!([format!("--host={FAKE_HOST_ID}")]),
    ] {
        let (st, body) = fx
            .route_start_raw(&repo, "c-argv", json!({ "argv": extra }))
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request", "{body}");
    }
    let repo_real = fs::canonicalize(&repo)
        .expect("canonical repo")
        .display()
        .to_string();
    let route_calls: Vec<FakeCall> = fx
        .af
        .calls()
        .into_iter()
        .filter(|c| c.cwd == repo_real || matches!(c.verb(), ("start", _) | ("host", "id")))
        .collect();
    assert!(route_calls.is_empty(), "{route_calls:?}");
}

#[tokio::test]
async fn invoker_host_id_probes_run_in_the_start_cwd() {
    let fx = ServerFixture::start("probe-cwd").await;
    let repo = fx.create_git_repo("repo-probe-cwd");
    let repo_real = fs::canonicalize(&repo)
        .expect("canonical repo")
        .display()
        .to_string();
    let data_real = fs::canonicalize(&fx.data_dir)
        .expect("canonical data")
        .display()
        .to_string();
    assert_eq!(fx.route_start(&repo, "c-cwd").await["code"], 0);
    let mut calls = fx.af.calls();
    let start_at = calls
        .iter()
        .position(|c| c.verb().0 == "start")
        .expect("start call");
    calls.truncate(start_at + 1);
    for verb in [("state-root", ""), ("host", "id"), ("start", "")] {
        let of_verb: Vec<&FakeCall> = calls
            .iter()
            .filter(|c| {
                let (a, b) = c.verb();
                a == verb.0
                    && (verb.1.is_empty() || b == verb.1)
                    && !(verb.0 == "state-root" && c.cwd == data_real)
            })
            .collect();
        assert!(!of_verb.is_empty(), "no {verb:?} call");
        for c in of_verb {
            assert_eq!(c.cwd, repo_real, "{verb:?} ran outside the start cwd");
        }
    }
}

#[tokio::test]
async fn invoker_spawn_af_supervised_reaps_its_child_when_the_audit_write_fails() {
    let root = temp_root("supervised-audit-fail");
    let home = root.join("home");
    fs::create_dir_all(&home).expect("create home");
    let af = FakeAf::install(&root.join("bin"));
    af.knob("state_root", &root.join("af-state").display().to_string());
    write_lock(&home, &af);
    let run = af.start_run("card:auditfail", Some(FAKE_HOST_ID));
    let worktree = af.worktree(&run);
    let marker = format!("a1-audit-fail-{}", uuid::Uuid::new_v4());
    let worker = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "sleep 30; :".to_string(),
        marker.clone(),
    ];
    let argv = scope_exec_argv(&run, Some("t1"), 1, &root.join("status.json"), &worker);
    fs::set_permissions(&home, fs::Permissions::from_mode(0o555)).expect("make home read-only");

    let res = spawn_af_supervised(AfSupervisedSpawn {
        home_dir: &home,
        cwd: &worktree,
        argv: &argv,
        stdout: Stdio::null(),
        stderr: Stdio::null(),
        publish_credential: None,
        project_ci_env: false,
    })
    .await;
    fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).expect("restore home");
    let err = res.expect_err("audit write into a read-only home must fail");
    assert_eq!(err.code, "af_audit_log_failed", "{err:?}");
    std::thread::sleep(Duration::from_millis(500));
    let survivors = Command::new("pgrep")
        .args(["-f", &marker])
        .output()
        .expect("pgrep");
    let survivors = String::from_utf8_lossy(&survivors.stdout)
        .trim()
        .to_string();
    if !survivors.is_empty() {
        let _ = Command::new("pkill").args(["-f", &marker]).status();
    }
    assert!(
        survivors.is_empty(),
        "Err from spawn_af_supervised left processes running: {survivors}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn invoker_host_id_cache_follows_the_resolved_state_root() {
    let fx = ServerFixture::start("roots").await;
    let repo = fx.create_git_repo("repo-roots");
    let id_a = "0190a1b2-c3d4-7e5f-8a9b-0000000000aa";
    let id_b = "0190a1b2-c3d4-7e5f-8a9b-0000000000bb";
    fs::write(fx.root.join("state-a").join("host-id"), format!("{id_a}\n")).expect("host-id a");
    let root_b = fx.root.join("state-b");
    fs::create_dir_all(&root_b).expect("create state-b");
    fs::write(root_b.join("host-id"), format!("{id_b}\n")).expect("host-id b");

    assert_eq!(fx.route_start(&repo, "c-a1").await["code"], 0);
    assert_eq!(fx.route_start(&repo, "c-a2").await["code"], 0);
    fx.af.knob("state_root", &root_b.display().to_string());
    assert_eq!(fx.route_start(&repo, "c-b1").await["code"], 0);

    let hosts: Vec<Option<String>> = fx
        .af
        .calls_of(("start", ""))
        .iter()
        .map(|c| c.flag("--host").map(ToString::to_string))
        .collect();
    assert_eq!(
        hosts,
        vec![
            Some(id_a.to_string()),
            Some(id_a.to_string()),
            Some(id_b.to_string())
        ]
    );
    assert_eq!(fx.af.calls_of(("host", "id")).len(), 2);
}

#[tokio::test]
async fn invoker_start_with_host_on_kit_without_afdesk2_fails_closed_without_retry() {
    let fx = ServerFixture::start("kit").await;
    fx.af.knob("kit_caps", "afdesk/1");
    let repo = fx.create_git_repo("repo-kit");

    let (st, res) = fx.route_start_raw(&repo, "c-kit", json!({})).await;
    assert_eq!(st, StatusCode::CONFLICT, "{res}");
    assert_eq!(res["code"], 78, "{res}");
    assert_eq!(res["diagnostic"]["code"], "kit_too_old", "{res}");
    assert_eq!(res["diagnostic"]["exitCode"], 78, "{res}");
    assert!(
        res["stderr"]
            .as_str()
            .is_some_and(|s| s.contains("kit_too_old")),
        "{res}"
    );
    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0].flag("--host"), Some(FAKE_HOST_ID));
}

#[test]
fn invoker_scope_exec_argv_matches_contract_shape() {
    let run = "0190a1b2-c3d4-7e5f-8a9b-000000000001";
    let worker = vec!["/opt/claude".to_string(), "-p".to_string()];
    assert_eq!(
        scope_exec_argv(
            run,
            Some("t1"),
            3,
            Path::new("/h/af-attach/s.json"),
            &worker
        ),
        vec![
            "scope",
            "exec",
            "--run",
            run,
            "--role",
            "worker",
            "--task",
            "t1",
            "--attempt",
            "3",
            "--status-file",
            "/h/af-attach/s.json",
            "--",
            "/opt/claude",
            "-p",
        ]
    );
    assert_eq!(
        scope_exec_argv(run, None, 1, Path::new("/s.json"), &worker),
        vec![
            "scope",
            "exec",
            "--run",
            run,
            "--role",
            "worker",
            "--attempt",
            "1",
            "--status-file",
            "/s.json",
            "--",
            "/opt/claude",
            "-p",
        ]
    );
}

fn write_lock(home: &Path, af: &FakeAf) {
    fs::write(
        home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af.bin.display().to_string() } }).to_string(),
    )
    .expect("write tools.lock.json");
}

#[tokio::test]
async fn invoker_spawn_af_supervised_outlives_its_handle_and_logs_the_call() {
    let root = temp_root("supervised");
    let home = root.join("home");
    fs::create_dir_all(&home).expect("create home");
    let af = FakeAf::install(&root.join("bin"));
    af.knob("state_root", &root.join("af-state").display().to_string());
    write_lock(&home, &af);
    let run = af.start_run("card:sup1", Some(FAKE_HOST_ID));
    let worktree = af.worktree(&run);
    let status_file = root.join("status.json");
    let worker = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "while [ ! -f go ]; do sleep 0.05; done".to_string(),
    ];
    let argv = scope_exec_argv(&run, Some("t1"), 1, &status_file, &worker);

    let spawned = spawn_af_supervised(AfSupervisedSpawn {
        home_dir: &home,
        cwd: &worktree,
        argv: &argv,
        stdout: Stdio::null(),
        stderr: Stdio::null(),
        publish_credential: None,
        project_ci_env: false,
    })
    .await
    .expect("spawn supervised af");
    wait_until("admitted status line", || {
        status_file_scope(&status_file).is_some_and(|v| v["scope"] == "admitted")
    });
    assert_eq!(af.board_run(&run)["card_state"], "WORKING");
    drop(spawned);
    std::thread::sleep(Duration::from_millis(200));
    fs::write(worktree.join("go"), "").expect("release worker");
    wait_until("worker turn to finish", || {
        af.run_file(&run, "turns") == "1"
    });

    let scope_calls = af.calls_of(("scope", "exec"));
    assert_eq!(scope_calls.len(), 1);
    assert_eq!(scope_calls[0].argv, argv);
    assert_eq!(scope_calls[0].human, "unset");

    let audit: Vec<Value> = fs::read_to_string(home.join("af-calls.jsonl"))
        .expect("read af-calls.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).expect("jsonl"))
        .collect();
    let entry = audit
        .iter()
        .find(|e| e["argv"][0] == "scope" && e["argv"][1] == "exec")
        .expect("scope exec audit entry");
    assert_eq!(entry["human"], false);
    assert_eq!(entry["kind"], "write");
    assert!(entry["code"].is_null());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn invoker_spawn_af_supervised_refuses_anything_but_scope_exec() {
    let root = temp_root("supervised-refuse");
    let home = root.join("home");
    fs::create_dir_all(&home).expect("create home");
    let af = FakeAf::install(&root.join("bin"));
    af.knob("state_root", &root.join("af-state").display().to_string());
    write_lock(&home, &af);
    let argv = vec!["start".to_string(), "task".to_string()];
    let err = spawn_af_supervised(AfSupervisedSpawn {
        home_dir: &home,
        cwd: &home,
        argv: &argv,
        stdout: Stdio::null(),
        stderr: Stdio::null(),
        publish_credential: None,
        project_ci_env: false,
    })
    .await
    .expect_err("non scope exec argv must be refused");
    assert_eq!(err.code, "af_supervised_argv_invalid");
    let no_separator: Vec<String> = ["scope", "exec", "--run", "r", "--attempt", "1", "/bin/true"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let err = spawn_af_supervised(AfSupervisedSpawn {
        home_dir: &home,
        cwd: &home,
        argv: &no_separator,
        stdout: Stdio::null(),
        stderr: Stdio::null(),
        publish_credential: None,
        project_ci_env: false,
    })
    .await
    .expect_err("scope exec without `--` must be refused");
    assert_eq!(err.code, "af_supervised_argv_invalid");
    assert!(af.calls().is_empty());
    assert!(!home.join("af-calls.jsonl").exists());

    let good: Vec<String> = [
        "scope",
        "exec",
        "--run",
        "r",
        "--attempt",
        "1",
        "--",
        "/bin/true",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let missing_cwd = root.join("no-such-dir");
    let err = spawn_af_supervised(AfSupervisedSpawn {
        home_dir: &home,
        cwd: &missing_cwd,
        argv: &good,
        stdout: Stdio::null(),
        stderr: Stdio::null(),
        publish_credential: None,
        project_ci_env: false,
    })
    .await
    .expect_err("spawn in a missing cwd must fail");
    assert_eq!(err.code, "af_invoke_failed", "{err:?}");
    assert!(
        !home.join("af-calls.jsonl").exists(),
        "a spawn that never started must not be audited as a call"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invoker_fake_af_progresses_only_through_scope_exec() {
    let root = temp_root("fake-progress");
    let af = FakeAf::install(&root.join("bin"));
    af.knob("turns_to_done", "2");
    let run = af.start_run("card:p1", Some(FAKE_HOST_ID));

    for _ in 0..6 {
        let board = af.board_run(&run);
        assert_eq!(board["desired"], "live");
        assert_eq!(board["card_state"], "IDLE");
        assert_eq!(board["turns"], 0);
    }

    let status_file = root.join("s.json");
    for (turn, expected_state) in [(1, "IDLE"), (2, "READY_TO_MERGE")] {
        let n = turn.to_string();
        let out = af.run(&[
            "scope",
            "exec",
            "--run",
            &run,
            "--role",
            "worker",
            "--attempt",
            "1",
            "--status-file",
            &status_file.display().to_string(),
            "--",
            "/bin/sh",
            "-c",
            "true",
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(
            status_file_scope(&status_file).expect("status")["scope"],
            "admitted"
        );
        let board = af.board_run(&run);
        assert_eq!(board["turns"].to_string(), n);
        assert_eq!(board["card_state"], expected_state);
    }
    assert_eq!(af.board_run(&run)["desired"], "done");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invoker_fake_af_board_json_stays_valid_under_concurrent_turns() {
    let root = temp_root("fake-board-race");
    let af = FakeAf::install(&root.join("bin"));
    af.knob("turns_to_done", "9999");
    let run = af.start_run("card:t1ready", Some(FAKE_HOST_ID));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut pollers = Vec::new();
    for _ in 0..4 {
        let bin = af.bin.clone();
        let run_id = run.clone();
        let stop_flag = Arc::clone(&stop);
        pollers.push(std::thread::spawn(move || {
            let mut polls = 0usize;
            while !stop_flag.load(Ordering::Relaxed) {
                let out = Command::new(&bin)
                    .args(["status", "--board", "--run", &run_id])
                    .env_remove("AF_HUMAN_SURFACE")
                    .output()
                    .expect("poll board status");
                assert_eq!(out.status.code(), Some(0), "{out:?}");
                let val: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|err| {
                    panic!(
                        "board json parse failed ({err}): {}",
                        String::from_utf8_lossy(&out.stdout)
                    )
                });
                assert!(val["runs"][0]["turns"].is_u64(), "{val}");
                polls += 1;
            }
            polls
        }));
    }
    let status_file = root.join("status.json");
    let status_str = status_file.display().to_string();
    for _ in 0..30 {
        let out = af.run(&[
            "scope",
            "exec",
            "--run",
            &run,
            "--role",
            "worker",
            "--attempt",
            "1",
            "--status-file",
            &status_str,
            "--",
            "/bin/sh",
            "-c",
            "exit 0",
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    stop.store(true, Ordering::Relaxed);
    let total_polls: usize = pollers
        .into_iter()
        .map(|h| h.join().expect("poller thread"))
        .sum();
    assert!(total_polls > 0);
    assert_eq!(af.board_run(&run)["turns"], 30);
    let _ = fs::remove_dir_all(&root);
}

fn scope_exec_args<'a>(run: &'a str, status: &'a str, attempt: &'a str) -> Vec<&'a str> {
    vec![
        "scope",
        "exec",
        "--run",
        run,
        "--role",
        "worker",
        "--attempt",
        attempt,
        "--status-file",
        status,
        "--",
        "/bin/sh",
        "-c",
        "while [ ! -f go ]; do sleep 0.05; done",
    ]
}

#[test]
fn invoker_fake_af_refuses_like_the_gate() {
    let root = temp_root("fake-refuse");
    let af = FakeAf::install(&root.join("bin"));

    let bad = af.run(&["start", "--origin", "room:r1:card:c1", "task"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stdout).contains("invalid_origin"));
    assert!(
        fs::read_dir(af.state.join("runs"))
            .expect("runs")
            .next()
            .is_none()
    );

    let run = af.start_run("card:r1", None);
    let status = root.join("s.json");
    let status_str = status.display().to_string();

    let stale = af.run(&scope_exec_args(&run, &status_str, "2"));
    assert_eq!(stale.status.code(), Some(2));
    assert_eq!(
        status_file_scope(&status).expect("status")["code"],
        "stale_attempt"
    );

    for (code, exit) in [("busy", 3), ("no_scope", 78), ("on_hold", 2)] {
        af.knob("next_refusal", code);
        let out = af.run(&scope_exec_args(&run, &status_str, "1"));
        assert_eq!(out.status.code(), Some(exit), "{code}");
        let line = status_file_scope(&status).expect("status");
        assert_eq!(line["scope"], "refused");
        assert_eq!(line["code"], code);
    }

    let holder_status = root.join("holder.json");
    let mut holder = Command::new(&af.bin)
        .args(scope_exec_args(
            &run,
            &holder_status.display().to_string(),
            "1",
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn holder");
    wait_until("holder admitted", || {
        status_file_scope(&holder_status).is_some_and(|v| v["scope"] == "admitted")
    });
    assert_eq!(af.board_run(&run)["card_state"], "WORKING");
    let mut quick = scope_exec_args(&run, &status_str, "1");
    quick.truncate(quick.len() - 1);
    quick.push("true");
    let second = af.run(&quick);
    assert_eq!(second.status.code(), Some(2));
    assert_eq!(
        status_file_scope(&status).expect("status")["code"],
        "already_running"
    );

    let abort = af.run(&["abort", "--run", &run]);
    assert_eq!(abort.status.code(), Some(0));
    let _ = holder.wait().expect("holder exits after abort");
    assert_eq!(af.board_run(&run)["card_state"], "CANCELLED");
    let after = af.run(&scope_exec_args(&run, &status_str, "1"));
    assert_eq!(after.status.code(), Some(2));
    assert_eq!(
        status_file_scope(&status).expect("status")["code"],
        "run_not_live"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invoker_fake_af_records_host_human_marker_and_term() {
    let root = temp_root("fake-record");
    let af = FakeAf::install(&root.join("bin"));

    let host_out = af.run(&["host", "id"]);
    assert_eq!(
        String::from_utf8_lossy(&host_out.stdout).trim(),
        FAKE_HOST_ID
    );
    af.knob("host_id_fail", "1");
    assert_eq!(af.run(&["host", "id"]).status.code(), Some(1));

    let hosted = af.start_run("card:h1", Some(FAKE_HOST_ID));
    let hostless = af.start_run("card:h2", None);
    assert_eq!(af.board_run(&hosted)["host"], FAKE_HOST_ID);
    assert!(af.board_run(&hostless)["host"].is_null());

    let human = Command::new(&af.bin)
        .args(["status", "--board", "--run", &hosted])
        .env("AF_HUMAN_SURFACE", "1")
        .output()
        .expect("run human af");
    assert_eq!(human.status.code(), Some(0));
    let last = af.calls().pop().expect("last call");
    assert_eq!(last.human, "1");

    let status = root.join("term.json");
    let mut supervisor = Command::new(&af.bin)
        .args(scope_exec_args(&hosted, &status.display().to_string(), "1"))
        .env_remove("AF_HUMAN_SURFACE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn supervisor");
    wait_until("supervisor admitted", || {
        status_file_scope(&status).is_some_and(|v| v["scope"] == "admitted")
    });
    let killed = Command::new("kill")
        .args(["-TERM", &supervisor.id().to_string()])
        .status()
        .expect("send TERM");
    assert!(killed.success());
    let exit = supervisor.wait().expect("supervisor exits");
    assert_eq!(exit.code(), Some(143));
    assert_eq!(af.run_file(&hosted, "signals").trim(), "TERM");
    assert_eq!(af.board_run(&hosted)["card_state"], "IDLE");
    let _ = fs::remove_dir_all(&root);
}

fn scope_exec_with<'a>(
    run: &'a str,
    status: &'a str,
    flags: &[&'a str],
    worker: &'a str,
) -> Vec<&'a str> {
    let mut out = vec!["scope", "exec", "--run", run];
    out.extend_from_slice(flags);
    out.extend([
        "--attempt",
        "1",
        "--status-file",
        status,
        "--",
        "/bin/sh",
        "-c",
        worker,
    ]);
    out
}

#[test]
fn invoker_fake_af_failed_worker_does_not_advance_the_run() {
    let root = temp_root("fake-fail");
    let af = FakeAf::install(&root.join("bin"));
    let run = af.start_run("card:f1", Some(FAKE_HOST_ID));
    let status = root.join("s.json").display().to_string();
    let out = af.run(&scope_exec_with(
        &run,
        &status,
        &["--role", "worker"],
        "exit 7",
    ));
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    let board = af.board_run(&run);
    assert_eq!(board["turns"], 0);
    assert_eq!(board["desired"], "live");
    assert_eq!(board["card_state"], "IDLE");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invoker_fake_af_checks_role_task_host_and_keeps_exec_args() {
    let root = temp_root("fake-args");
    let af = FakeAf::install(&root.join("bin"));
    let status_path = root.join("s.json");
    let status = status_path.display().to_string();

    let bad_host = af.run(&[
        "start",
        "--origin",
        "card:a1",
        "--host",
        "not-a-uuid",
        "task",
    ]);
    assert_eq!(bad_host.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad_host.stdout).contains("invalid_host"));

    let out = af.run(&[
        "start",
        "--origin",
        "card:a2",
        "--host",
        FAKE_HOST_ID,
        "--exec-arg",
        "--permission-mode",
        "--exec-arg",
        "acceptEdits",
        "task",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let requested: Value = serde_json::from_str(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .expect("requested line"),
    )
    .expect("requested json");
    let run = requested["run"].as_str().expect("run").to_string();
    assert_eq!(
        af.board_run(&run)["exec_args"],
        json!(["--permission-mode", "acceptEdits"])
    );

    let no_role = af.run(&scope_exec_with(&run, &status, &[], "true"));
    assert_eq!(no_role.status.code(), Some(2));
    assert_eq!(
        status_file_scope(&status_path).expect("status")["code"],
        "invalid_args"
    );
    let task_role = af.run(&scope_exec_with(&run, &status, &["--role", "task"], "true"));
    assert_eq!(task_role.status.code(), Some(2));
    assert_eq!(
        status_file_scope(&status_path).expect("status")["code"],
        "invalid_args"
    );
    let wrong_task = af.run(&scope_exec_with(
        &run,
        &status,
        &["--role", "worker", "--task", "t9"],
        "true",
    ));
    assert_eq!(wrong_task.status.code(), Some(2));
    assert_eq!(
        status_file_scope(&status_path).expect("status")["code"],
        "stale_attempt"
    );
    let ok = af.run(&scope_exec_with(
        &run,
        &status,
        &["--role", "worker", "--task", "t1"],
        "true",
    ));
    assert_eq!(ok.status.code(), Some(0));
    assert_eq!(af.board_run(&run)["turns"], 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invoker_fake_af_abort_right_after_admitted_always_stops_the_worker() {
    let root = temp_root("fake-abort-race");
    let af = FakeAf::install(&root.join("bin"));
    for i in 0..5 {
        let run = af.start_run(&format!("card:race{i}"), None);
        let status_path = root.join(format!("race{i}.json"));
        let mut supervisor = Command::new(&af.bin)
            .args(scope_exec_with(
                &run,
                &status_path.display().to_string(),
                &["--role", "worker"],
                "while :; do sleep 0.05; done",
            ))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn supervisor");
        wait_until("admitted", || {
            status_file_scope(&status_path).is_some_and(|v| v["scope"] == "admitted")
        });
        assert_eq!(af.run(&["abort", "--run", &run]).status.code(), Some(0));
        let deadline = Instant::now() + Duration::from_secs(5);
        let exited = loop {
            if let Some(code) = supervisor.try_wait().expect("try_wait") {
                break Some(code);
            }
            if Instant::now() > deadline {
                let _ = supervisor.kill();
                let _ = supervisor.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(exited.is_some(), "worker survived abort on round {i}");
        assert_eq!(af.board_run(&run)["card_state"], "CANCELLED");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invoker_fake_af_call_records_stay_whole_under_concurrency() {
    let root = temp_root("fake-log");
    let af = FakeAf::install(&root.join("bin"));
    let args: Vec<String> = (0..40).map(|i| format!("--project=p{i:03}")).collect();
    let mut kids = Vec::new();
    for _ in 0..24 {
        kids.push(
            Command::new(&af.bin)
                .arg("status")
                .args(&args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn fake af"),
        );
    }
    for mut kid in kids {
        let _ = kid.wait();
    }
    let raw = fs::read_to_string(af.state.join("calls.log")).expect("calls.log");
    let mut in_record = false;
    let mut arg_count = 0usize;
    let mut records = 0usize;
    for line in raw.lines() {
        match line {
            "CALL" => {
                assert!(!in_record, "interleaved record");
                in_record = true;
                arg_count = 0;
            }
            "END" => {
                assert!(in_record, "END without CALL");
                assert_eq!(arg_count, 41, "record lost or gained args");
                in_record = false;
                records += 1;
            }
            l if l.starts_with("ARG ") => arg_count += 1,
            l if l.starts_with("HUMAN ") || l.starts_with("CWD ") => {}
            other => panic!("unexpected line {other:?}"),
        }
    }
    assert_eq!(records, 24);
    let _ = fs::remove_dir_all(&root);
}

fn install_fake_provider(dir: &Path, name: &str, body: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("create fake provider dir");
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fake provider");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake provider");
    path
}

fn write_tools_lock_with_providers(
    home: &Path,
    af_bin: &Path,
    claude_bin: &Path,
    codex_bin: &Path,
) {
    fs::write(
        home.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
            "providers": {
                "claude": { "path": claude_bin.display().to_string() },
                "codex": { "path": codex_bin.display().to_string() }
            }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");
}

struct AttachFixture {
    server: Option<RunningServer>,
    root: PathBuf,
    lock_home: PathBuf,
    data_dir: PathBuf,
    af: FakeAf,
}

impl AttachFixture {
    async fn start_with(
        tag: &str,
        host_mode: HostMode,
        attach_cfg: Option<AfAttachConfig>,
        claude_body: &str,
        codex_body: &str,
    ) -> Self {
        let root = temp_root(tag);
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        fs::create_dir_all(&data_dir).expect("create data dir");
        let bin_dir = root.join("bin");
        let af = FakeAf::install(&bin_dir);
        let claude_bin = install_fake_provider(&bin_dir, "claude", claude_body);
        let codex_bin = install_fake_provider(&bin_dir, "codex", codex_body);
        let state_root = root.join("state-a");
        fs::create_dir_all(&state_root).expect("create state root");
        af.knob("state_root", &state_root.display().to_string());
        write_tools_lock_with_providers(&data_dir, &af.bin, &claude_bin, &codex_bin);
        let server = spawn_server_with_attach_config(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: lock_home.clone(),
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
                version: "attach-loop-e2e".to_string(),
                instance_id: "attach-loop-e2e".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode,
                resume_cmd: None,
            },
            None,
            attach_cfg,
        )
        .await
        .expect("spawn server");
        Self {
            server: Some(server),
            root,
            lock_home,
            data_dir,
            af,
        }
    }

    fn server(&self) -> &RunningServer {
        self.server.as_ref().expect("server running")
    }

    async fn shutdown_server(&mut self) {
        if let Some(srv) = self.server.take() {
            srv.shutdown().await;
        }
    }

    async fn restart_server(&mut self, host_mode: HostMode, attach_cfg: Option<AfAttachConfig>) {
        self.shutdown_server().await;
        let server = spawn_server_with_attach_config(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: self.lock_home.clone(),
                data_dir: Some(self.data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
                version: "attach-loop-e2e".to_string(),
                instance_id: "attach-loop-e2e".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode,
                resume_cmd: None,
            },
            None,
            attach_cfg,
        )
        .await
        .expect("restart server");
        self.server = Some(server);
    }

    fn create_git_repo(&self, name: &str) -> PathBuf {
        let repo_dir = self.root.join(name);
        fs::create_dir_all(&repo_dir).expect("create repo dir");
        init_git_repo_with_fixed_commit(&repo_dir);
        repo_dir
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let port = self.server().port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(conn);
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(Bytes::from(body.to_string())))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        (status, serde_json::from_slice(&raw).expect("parse json"))
    }

    async fn commit_room_delegation(&self, repo: &Path) -> Value {
        let (st, proj) = self
            .request(
                Method::POST,
                "/api/projects",
                json!({
                    "id": "proj-attach",
                    "name": "Attach Repo",
                    "path": repo.display().to_string(),
                    "defaultBranch": "main"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{proj}");
        let (st, bot) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "bot-attach",
                    "slug": "attach-coder",
                    "displayName": "코딩 봇",
                    "role": "coding",
                    "agentHarness": "claude"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
        let (st, patched) = self
            .request(
                Method::PATCH,
                "/api/bots/bot-attach",
                json!({
                    "approvalMode": "do_not_ask",
                    "autonomyLevel": 2
                }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");
        let (st, room) = self
            .request(
                Method::POST,
                "/api/bots/rooms",
                json!({
                    "roomId": "room-attach",
                    "name": "붙이기 룸",
                    "mode": "coordinator",
                    "members": ["bot-attach"],
                    "autoRun": false
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{room}");
        let card = self
            .open_db()
            .create_p4_room_action_proposal_card(
                "room-attach",
                None,
                Some("bot-attach"),
                &RoomActionProposalInsert {
                    reason: "새 브랜치에서 구현 시작".to_string(),
                    prompt: Some("Add endpoint".to_string()),
                    options_json: r#"[{"optionId":"opt-code","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#.to_string(),
                    evidence_json: None,
                    expires_at: Some(af_desk_db::write::now_millis() + 60_000),
                },
            )
            .expect("create card");
        let card_id = card["cardId"].as_str().expect("card id").to_string();
        let (st, commit) = self
            .request(
                Method::POST,
                &format!("/api/bots/rooms/room-attach/cards/{card_id}/commit"),
                json!({
                    "actionKind": "start_coding_new_branch",
                    "params": {
                        "projectId": "proj-attach",
                        "branchName": "feat/attach",
                        "task": "Implement attach",
                        "provider": "claude"
                    }
                }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{commit}");
        commit
    }

    fn start_fake_run(
        &self,
        origin: &str,
        host: Option<&str>,
        provider: &str,
        exec_args: &[&str],
    ) -> String {
        let mut args = vec!["start", "--origin", origin, "--provider", provider];
        if let Some(h) = host {
            args.extend(["--host", h]);
        }
        for ea in exec_args {
            args.extend(["--exec-arg", ea]);
        }
        args.push("task");
        let out = self.af.run(&args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let first = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(ToString::to_string)
            .expect("requested line");
        let val: Value = serde_json::from_str(&first).expect("requested json");
        val["run"].as_str().expect("run id").to_string()
    }
}

impl Drop for AttachFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.root.join("data-workspaces"));
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn manual_attach_config() -> AfAttachConfig {
    AfAttachConfig {
        poll_interval: Duration::from_secs(300),
        exit_rewake_delay: Duration::from_secs(300),
        shutdown_wait_timeout: Duration::from_secs(5),
        admit_wait_timeout: Duration::from_secs(3),
        max_log_bytes: 256 * 1024,
        ..AfAttachConfig::default()
    }
}

#[tokio::test]
async fn attach_idle_and_hosted_here() {
    let mut fx = AttachFixture::start_with(
        "t1",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let ready = fx.start_fake_run(
        "card:t1ready",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let interactive = fx.start_fake_run("card:t1inter", Some(FAKE_HOST_ID), "claude", &[]);
    let unsupported = fx.start_fake_run(
        "card:t1agy",
        Some(FAKE_HOST_ID),
        "agy",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    assert_eq!(report.attached_runs, vec![ready.clone()]);

    wait_until_async("t1 ready run done", || {
        fx.af.board_run(&ready)["desired"] == "done"
    })
    .await;
    assert_eq!(fx.af.board_run(&ready)["turns"], 1);
    assert_eq!(fx.af.board_run(&interactive)["turns"], 0);
    assert_eq!(fx.af.board_run(&unsupported)["turns"], 0);

    let scope_calls = fx.af.calls_of(("scope", "exec"));
    assert_eq!(scope_calls.len(), 1, "{scope_calls:?}");
    assert_eq!(scope_calls[0].flag("--run"), Some(ready.as_str()));

    let status = attach.attach_status();
    assert_eq!(
        status
            .self_refusals
            .get("fake:card:t1inter")
            .map(String::as_str),
        Some("needs_interactive_session")
    );
    assert_eq!(
        status
            .self_refusals
            .get("fake:card:t1agy")
            .map(String::as_str),
        Some("unsupported")
    );
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_leaves_managed_runs_to_the_controller() {
    let mut fx = AttachFixture::start_with(
        "managed",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let start = |fx: &AttachFixture, origin: &str, path: Option<&str>| {
        let run = fx.start_fake_run(
            origin,
            Some(FAKE_HOST_ID),
            "claude",
            &["--permission-mode", "auto"],
        );
        if let Some(path) = path {
            fs::write(
                fx.af.state.join("runs").join(&run).join("worker_path"),
                path,
            )
            .expect("worker path");
        }
        run
    };
    let managed = start(&fx, "card:managed", Some("managed"));
    let attached = start(&fx, "card:attached", Some("attached"));
    let unrecorded = start(&fx, "card:unrecorded", None);

    let attach = fx.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    let mut started = report.attached_runs.clone();
    started.sort();
    assert_eq!(started, vec![attached, unrecorded]);
    assert_eq!(
        report.skipped,
        vec![("fake:card:managed".to_string(), "managed".to_string())]
    );
    assert_eq!(fx.af.board_run(&managed)["turns"], 0);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_skips_no_host_and_other_host() {
    let mut fx = AttachFixture::start_with(
        "t2",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let hostless = fx.start_fake_run(
        "card:t2none",
        None,
        "claude",
        &["--permission-mode", "auto"],
    );
    let other = fx.start_fake_run(
        "card:t2other",
        Some("0190a1b2-c3d4-7e5f-8a9b-000000009999"),
        "claude",
        &["--permission-mode", "auto"],
    );
    let gone = fx.start_fake_run(
        "card:t2gone",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    fs::remove_dir_all(fx.af.worktree(&gone)).expect("remove the work folder");

    let attach = fx.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    assert!(report.attached_runs.is_empty(), "{report:?}");
    assert!(fx.af.calls_of(("scope", "exec")).is_empty());
    assert_eq!(fx.af.board_run(&hostless)["turns"], 0);
    assert_eq!(fx.af.board_run(&other)["turns"], 0);
    assert_eq!(
        attach.settled_run_block(&hostless),
        Some(Some("no_host".to_string()))
    );
    assert_eq!(
        attach.settled_run_block(&other),
        Some(Some("other_host".to_string()))
    );
    assert_eq!(
        attach.settled_run_block(&gone),
        Some(Some("missing_worktree".to_string()))
    );
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_refusals_are_skips() {
    let mut fx = AttachFixture::start_with("t3", HostMode::Normal, None, "exit 0", "exit 0").await;
    let repo = fx.create_git_repo("repo-t3");
    let commit = fx.commit_room_delegation(&repo).await;
    assert_eq!(commit["execution"]["delegated"], true, "{commit}");
    let delegation_id = commit["execution"]["delegationId"]
        .as_str()
        .expect("delegation id")
        .to_string();
    let run = commit["execution"]["afRunId"]
        .as_str()
        .expect("af run id")
        .to_string();

    let (_tx, rx) = tokio::sync::watch::channel(false);
    let mode_state = HostRuntimeState::new(HostMode::Normal);
    let supervisor = AfAttachSupervisor::new(
        fx.data_dir.clone(),
        mode_state.mode_handle(),
        None,
        rx,
        manual_attach_config(),
    );

    for code in ["run_not_live", "on_hold", "already_running", "busy"] {
        fx.af.knob("next_refusal", code);
        let report = supervisor.tick_once().await;
        assert_eq!(
            report.refused_runs,
            vec![(run.clone(), code.to_string())],
            "refusal {code}"
        );
        let rec = fx
            .open_db()
            .get_af_delegation(&delegation_id)
            .expect("read delegation");
        assert_eq!(
            rec.status, "RUNNING",
            "refusal {code} must not fail delegation"
        );
        assert_eq!(
            fx.open_db().inbox_counts().expect("inbox").total,
            0,
            "refusal {code} must not create inbox items"
        );
    }

    let after_busy = supervisor.tick_once().await;
    assert_eq!(after_busy.attached_runs, vec![run.clone()]);
    wait_until_async("t3 run completes after busy retry", || {
        fx.af.board_run(&run)["desired"] == "done"
    })
    .await;
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 5);
    supervisor.shutdown().await;
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_no_scope_reported_once() {
    let mut fx = AttachFixture::start_with(
        "t4",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let run = fx.start_fake_run(
        "card:t4noscope",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    fx.af.knob("next_refusal", "no_scope");

    let attach = fx.server().af_attach().expect("attach supervisor");
    let first = attach.tick_once().await;
    assert_eq!(
        first.refused_runs,
        vec![(run.clone(), "no_scope".to_string())]
    );
    let status = attach.attach_status();
    let msg = status
        .no_scope_runs
        .get(&run)
        .expect("no_scope guidance recorded");
    assert!(msg.contains("af scope init"), "{msg}");

    let second = attach.tick_once().await;
    assert!(second.attached_runs.is_empty());
    assert!(second.refused_runs.is_empty());
    let third = attach.tick_once().await;
    assert!(third.attached_runs.is_empty());
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 1);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_worker_exit_is_not_failure() {
    let flag_name = format!("fail-once-{}", uuid::Uuid::new_v4());
    let flag_path = std::env::temp_dir().join(&flag_name);
    fs::write(&flag_path, "1").expect("write fail-once flag");
    let claude_script = format!(
        "if [ -f \"{}\" ]; then rm -f \"{}\"; exit 7; fi\nexit 0",
        flag_path.display(),
        flag_path.display()
    );
    let mut fx =
        AttachFixture::start_with("t5", HostMode::Normal, None, &claude_script, "exit 0").await;
    let repo = fx.create_git_repo("repo-t5");
    let commit = fx.commit_room_delegation(&repo).await;
    assert_eq!(commit["execution"]["delegated"], true, "{commit}");
    let delegation_id = commit["execution"]["delegationId"]
        .as_str()
        .expect("delegation id")
        .to_string();
    let run = commit["execution"]["afRunId"]
        .as_str()
        .expect("af run id")
        .to_string();

    let (_tx, rx) = tokio::sync::watch::channel(false);
    let mode_state = HostRuntimeState::new(HostMode::Normal);
    let supervisor = AfAttachSupervisor::new(
        fx.data_dir.clone(),
        mode_state.mode_handle(),
        None,
        rx,
        manual_attach_config(),
    );

    let first = supervisor.tick_once().await;
    assert_eq!(first.attached_runs, vec![run.clone()]);
    wait_until_async("failed worker exits and returns card to IDLE", || {
        supervisor.attach_status().active_runs.is_empty()
            && fx.af.board_run(&run)["card_state"] == "IDLE"
    })
    .await;
    assert_eq!(fx.af.board_run(&run)["turns"], 0);
    let rec = fx
        .open_db()
        .get_af_delegation(&delegation_id)
        .expect("read delegation");
    assert_eq!(rec.status, "RUNNING");
    assert_eq!(fx.open_db().inbox_counts().expect("inbox").total, 0);

    let second = supervisor.tick_once().await;
    assert_eq!(second.attached_runs, vec![run.clone()]);
    wait_until_async("t5 delegation reaches DONE_VERIFIED", || {
        fx.open_db()
            .get_af_delegation(&delegation_id)
            .map(|r| r.status == "DONE_VERIFIED")
            .unwrap_or(false)
    })
    .await;
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 2);
    let _ = fs::remove_file(&flag_path);
    supervisor.shutdown().await;
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_delegation_done_only_via_attach() {
    let attach_cfg = AfAttachConfig {
        poll_interval: Duration::from_secs(60),
        exit_rewake_delay: Duration::from_millis(50),
        shutdown_wait_timeout: Duration::from_secs(5),
        admit_wait_timeout: Duration::from_secs(3),
        max_log_bytes: 256 * 1024,
        ..AfAttachConfig::default()
    };
    let mut fx_on = AttachFixture::start_with(
        "t6-on",
        HostMode::Normal,
        Some(attach_cfg),
        "exit 0",
        "exit 0",
    )
    .await;
    fx_on.af.knob("turns_to_done", "2");
    let repo_on = fx_on.create_git_repo("repo-t6-on");
    let commit_on = fx_on.commit_room_delegation(&repo_on).await;
    assert_eq!(commit_on["execution"]["delegated"], true, "{commit_on}");
    let del_on = commit_on["execution"]["delegationId"]
        .as_str()
        .expect("delegation id")
        .to_string();
    let run_on = commit_on["execution"]["afRunId"]
        .as_str()
        .expect("run id")
        .to_string();

    wait_until_progress(
        &fx_on.af,
        ("scope", "exec"),
        "t6 with attach loop reaches DONE_VERIFIED",
        || {
            fx_on
                .open_db()
                .get_af_delegation(&del_on)
                .map(|r| r.status == "DONE_VERIFIED")
                .unwrap_or(false)
        },
    )
    .await;
    assert_eq!(fx_on.af.board_run(&run_on)["turns"], 2);
    assert_eq!(fx_on.af.calls_of(("scope", "exec")).len(), 2);
    fx_on.shutdown_server().await;

    let mut fx_off =
        AttachFixture::start_with("t6-off", HostMode::Normal, None, "exit 0", "exit 0").await;
    fx_off.af.knob("turns_to_done", "2");
    let repo_off = fx_off.create_git_repo("repo-t6-off");
    let commit_off = fx_off.commit_room_delegation(&repo_off).await;
    assert_eq!(commit_off["execution"]["delegated"], true, "{commit_off}");
    let del_off = commit_off["execution"]["delegationId"]
        .as_str()
        .expect("delegation id")
        .to_string();
    let run_off = commit_off["execution"]["afRunId"]
        .as_str()
        .expect("run id")
        .to_string();

    wait_until_progress(
        &fx_off.af,
        ("status", ""),
        "t6 twin poller runs at least twice",
        || fx_off.af.calls_of(("status", "")).len() >= 2,
    )
    .await;
    assert_eq!(fx_off.af.board_run(&run_off)["turns"], 0);
    assert!(fx_off.af.calls_of(("scope", "exec")).is_empty());
    let rec_off = fx_off
        .open_db()
        .get_af_delegation(&del_off)
        .expect("read twin delegation");
    assert_eq!(rec_off.status, "RUNNING");
    fx_off.shutdown_server().await;
}

#[tokio::test]
async fn attach_survives_db_wipe_and_restart() {
    let mut fx = AttachFixture::start_with(
        "t8",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "2");
    let run = fx.start_fake_run(
        "card:t8wipe",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach1 = fx.server().af_attach().expect("attach1");
    assert_eq!(attach1.tick_once().await.attached_runs, vec![run.clone()]);
    wait_until_async("turn 1 finished", || {
        fx.af.board_run(&run)["turns"] == 1 && fx.af.board_run(&run)["card_state"] == "IDLE"
    })
    .await;
    fx.shutdown_server().await;

    for db_file in ["agentflow.db", "agentflow.db-wal", "agentflow.db-shm"] {
        let _ = fs::remove_file(fx.data_dir.join(db_file));
    }
    let stale_status = fx.data_dir.join("af-attach").join("stale-old.json");
    fs::create_dir_all(stale_status.parent().expect("parent")).expect("create af-attach");
    fs::write(&stale_status, "{\"scope\":\"admitted\"}\n").expect("write stale status");

    fx.restart_server(HostMode::Normal, Some(manual_attach_config()))
        .await;
    assert!(
        !stale_status.exists(),
        "stale status file under af-attach must be removed on boot"
    );

    let attach2 = fx.server().af_attach().expect("attach2");
    assert_eq!(attach2.tick_once().await.attached_runs, vec![run.clone()]);
    wait_until_async("turn 2 completes after db wipe and restart", || {
        fx.af.board_run(&run)["turns"] == 2 && fx.af.board_run(&run)["desired"] == "done"
    })
    .await;
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_blocked_in_boot_hold_and_quarantine() {
    for (tag, mode) in [
        ("t9-bh", HostMode::BootHold),
        ("t9-q", HostMode::Quarantine),
    ] {
        let mut fx =
            AttachFixture::start_with(tag, mode, Some(manual_attach_config()), "exit 0", "exit 0")
                .await;
        assert!(
            !fx.server()
                .executed_startup_steps()
                .contains(&StartupStep::SpawnAfAttachLoop),
            "mode={mode:?} must not execute SpawnAfAttachLoop"
        );
        assert!(
            fx.server().af_attach().is_none(),
            "mode={mode:?} must not spawn AfAttachSupervisor"
        );

        let run = fx.start_fake_run(
            "card:t9blocked",
            Some(FAKE_HOST_ID),
            "claude",
            &["--permission-mode", "auto"],
        );
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let mode_state = HostRuntimeState::new(mode);
        let direct = AfAttachSupervisor::new(
            fx.data_dir.clone(),
            mode_state.mode_handle(),
            None,
            rx,
            manual_attach_config(),
        );
        let report = direct.tick_once().await;
        assert!(report.attached_runs.is_empty(), "mode={mode:?}");
        assert!(
            fx.af.calls_of(("scope", "exec")).is_empty(),
            "mode={mode:?} must produce 0 scope exec calls"
        );
        assert_eq!(fx.af.board_run(&run)["turns"], 0);
        fx.shutdown_server().await;
    }
}

#[tokio::test]
async fn attach_shutdown_terms_supervisor_only() {
    let root_marker = temp_root("t10-worker");
    fs::create_dir_all(&root_marker).expect("create marker dir");
    let worker_pid_file = root_marker.join("worker.pid");
    let worker_signals_file = root_marker.join("worker.signals");
    let worker_release_file = root_marker.join("worker.release");
    let worker_done_file = root_marker.join("worker.done");
    let worker_script = format!(
        "trap 'printf \"TERM\\n\" >> \"{sigs}\"' TERM\n\
         trap 'printf \"INT\\n\" >> \"{sigs}\"' INT\n\
         trap 'printf \"HUP\\n\" >> \"{sigs}\"' HUP\n\
         printf '%s' \"$$\" > \"{pid}\"\n\
         i=0\n\
         while [ ! -f \"{rel}\" ] && [ \"$i\" -lt 300 ]; do\n\
           sleep 0.02\n\
           i=$((i + 1))\n\
         done\n\
         printf 'clean_exit\\n' > \"{done}.tmp\" && mv \"{done}.tmp\" \"{done}\"\n\
         exit 0",
        sigs = worker_signals_file.display(),
        pid = worker_pid_file.display(),
        rel = worker_release_file.display(),
        done = worker_done_file.display(),
    );

    let mut fx = AttachFixture::start_with(
        "t10",
        HostMode::Normal,
        Some(manual_attach_config()),
        &worker_script,
        "exit 0",
    )
    .await;
    fx.af.knob("supervisor_term_keeps_worker", "1");
    let run = fx.start_fake_run(
        "card:t10shut",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    assert_eq!(attach.tick_once().await.attached_runs, vec![run.clone()]);
    wait_until_async("t10 worker started", || {
        worker_pid_file.is_file() && fx.af.board_run(&run)["card_state"] == "WORKING"
    })
    .await;

    let shutdown_started = Instant::now();
    fx.shutdown_server().await;
    assert!(
        shutdown_started.elapsed() < Duration::from_secs(2),
        "shutdown should not block on worker-held stdout/stderr pipes: {:?}",
        shutdown_started.elapsed()
    );
    assert_eq!(attach.term_signals_sent(), 1);

    fs::write(&worker_release_file, "go").expect("release worker");
    wait_until_async("t10 worker exits cleanly", || worker_done_file.is_file()).await;

    assert_eq!(
        fx.af.run_file(&run, "signals").trim(),
        "TERM",
        "supervisor must receive SIGTERM on normal shutdown"
    );
    let worker_signals = fs::read_to_string(&worker_signals_file).unwrap_or_default();
    assert!(
        worker_signals.is_empty(),
        "worker pid must not receive any signal from Desk, got: {worker_signals:?}"
    );
    assert_eq!(
        fs::read_to_string(&worker_done_file)
            .unwrap_or_default()
            .trim(),
        "clean_exit"
    );
    let _ = fs::remove_dir_all(&root_marker);
}

#[tokio::test]
async fn attach_abort_goes_through_af() {
    let mut fx = AttachFixture::start_with(
        "t11",
        HostMode::Normal,
        Some(manual_attach_config()),
        "while [ ! -f never-created ]; do sleep 0.05; done",
        "exit 0",
    )
    .await;
    let repo = fx.create_git_repo("repo-t11");
    let (st, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-t11",
                "name": "Abort Repo",
                "path": repo.display().to_string(),
                "defaultBranch": "main",
                "autonomy": "auto"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let (st, start_resp) = fx
        .request(
            Method::POST,
            "/api/af/start",
            json!({
                "project": repo.display().to_string(),
                "card": "t11abort",
                "task": "long work"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{start_resp}");
    let run = only_run_dir(&fx.af);

    wait_until_async("t11 run enters WORKING", || {
        fx.af.board_run(&run)["card_state"] == "WORKING"
    })
    .await;

    let (st, abort_resp) = fx
        .request(
            Method::POST,
            "/api/af/abort-run",
            json!({
                "project": repo.display().to_string(),
                "run": run
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{abort_resp}");
    assert_eq!(abort_resp["code"], 0, "{abort_resp}");
    assert_eq!(fx.af.calls_of(("abort", "")).len(), 1);

    let attach = fx.server().af_attach().expect("attach supervisor");
    wait_until_async("t11 cancelled and supervisor exited", || {
        fx.af.board_run(&run)["card_state"] == "CANCELLED"
            && attach.attach_status().active_runs.is_empty()
    })
    .await;

    let after = attach.tick_once().await;
    assert!(after.attached_runs.is_empty(), "{after:?}");
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 1);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_no_human_marker_and_first_input() {
    let record_dir = temp_root("t12-rec");
    fs::create_dir_all(&record_dir).expect("create record dir");
    let claude_rec = record_dir.join("claude.log");
    let codex_rec = record_dir.join("codex.log");
    let synthetic_secret = ["ghp", "_1234567890abcdefghijklmnopqrstuvwxyz"].concat();
    let make_script = |out: &Path| {
        format!(
            "printf 'HUMAN %s\\n' \"${{AF_HUMAN_SURFACE:-unset}}\" > \"{p}\"\n\
             for a in \"$@\"; do printf 'ARG %s\\n' \"$a\" >> \"{p}\"; done\n\
             printf 'leaked %s\\n' \"{secret}\"\n\
             exit 0",
            p = out.display(),
            secret = synthetic_secret
        )
    };
    let mut fx = AttachFixture::start_with(
        "t12",
        HostMode::Normal,
        Some(manual_attach_config()),
        &make_script(&claude_rec),
        &make_script(&codex_rec),
    )
    .await;

    let run_claude = fx.start_fake_run(
        "card:t12claude",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto", "--model", "claude-sonnet-4-5"],
    );
    let run_codex = fx.start_fake_run(
        "card:t12codex",
        Some(FAKE_HOST_ID),
        "codex",
        &["-a", "never", "-m", "gpt-5.4"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    assert_eq!(report.attached_runs.len(), 2, "{report:?}");

    wait_until_async("t12 both workers finish", || {
        fx.af.board_run(&run_claude)["turns"] == 1
            && fx.af.board_run(&run_codex)["turns"] == 1
            && attach.attach_status().active_runs.is_empty()
    })
    .await;

    for verb in [("host", "id"), ("status", ""), ("scope", "exec")] {
        let calls = fx.af.calls_of(verb);
        assert!(!calls.is_empty(), "expected calls for {verb:?}");
        for call in calls {
            assert_eq!(
                call.human, "unset",
                "{verb:?} must not set AF_HUMAN_SURFACE: {call:?}"
            );
        }
    }

    let parse_worker_rec = |path: &Path| -> (String, Vec<String>) {
        let raw = fs::read_to_string(path).expect("read worker rec");
        let mut human = String::new();
        let mut args = Vec::new();
        for line in raw.lines() {
            if let Some(v) = line.strip_prefix("HUMAN ") {
                human = v.to_string();
            } else if let Some(v) = line.strip_prefix("ARG ") {
                args.push(v.to_string());
            }
        }
        (human, args)
    };

    let (claude_human, claude_args) = parse_worker_rec(&claude_rec);
    assert_eq!(claude_human, "unset");
    assert!(claude_args.iter().any(|a| a == ATTACH_FIRST_INPUT));
    assert!(!ATTACH_FIRST_INPUT.to_ascii_lowercase().contains("continue"));
    assert!(
        claude_args
            .windows(4)
            .any(|w| { w == ["--permission-mode", "auto", "--model", "claude-sonnet-4-5",] }),
        "claude exec_args missing: {claude_args:?}"
    );
    assert!(
        claude_args.iter().any(|a| a == "--disable-slash-commands"),
        "af worker claude argv must keep host slash-command isolation: {claude_args:?}"
    );

    let (codex_human, codex_args) = parse_worker_rec(&codex_rec);
    assert_eq!(codex_human, "unset");
    assert_eq!(
        codex_args.last().map(String::as_str),
        Some(ATTACH_FIRST_INPUT)
    );
    assert_eq!(
        &codex_args[..5],
        &["-a", "never", "-m", "gpt-5.4", "exec"],
        "codex exec_args must precede exec subcommand: {codex_args:?}"
    );
    assert!(
        codex_args
            .windows(2)
            .any(|w| w == ["--enable", "skip_host_skill_discovery"]),
        "af worker codex argv must keep host skill discovery isolation: {codex_args:?}"
    );
    assert!(
        codex_args
            .windows(2)
            .any(|w| w == ["--disable", "skill_search"]),
        "af worker codex argv must keep skill_search isolation: {codex_args:?}"
    );

    let log_file = fx
        .data_dir
        .join("af-attach")
        .join("logs")
        .join(format!("{run_claude}-1.log"));
    let log_raw = fs::read_to_string(&log_file).expect("read attach log");
    assert!(
        !log_raw.contains(&synthetic_secret),
        "attach log must redact secrets: {log_raw}"
    );

    let _ = fs::remove_dir_all(&record_dir);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_worker_gets_ci_only_while_the_board_project_keeps_it_on() {
    const PROBE: &str = "AF_ATTACH_CI_ENV_PROBE";
    const NAME: &str = "attach_worker_gets_ci_only_while_the_board_project_keeps_it_on";
    if std::env::var_os(PROBE).is_none() {
        for server_ci in [Some("owner-value"), None] {
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("test binary"));
            child
                .args(["--exact", NAME])
                .env(PROBE, "1")
                .env_remove("CI");
            if let Some(value) = server_ci {
                child.env("CI", value);
            }
            let out = child.output().expect("respawn test binary");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "server CI {server_ci:?}: {stdout}"
            );
        }
        return;
    }
    let record_dir = temp_root("ci-rec");
    fs::create_dir_all(&record_dir).expect("create record dir");
    let record = record_dir.join("ci.log");
    let script = format!(
        "printf '%s\\n' \"${{CI-__UNSET__}}\" >> \"{}\"\nexit 0",
        record.display()
    );
    let mut fx = AttachFixture::start_with(
        "ci",
        HostMode::Normal,
        Some(manual_attach_config()),
        &script,
        &script,
    )
    .await;
    let board_path = fx.af.state.display().to_string();
    let (status, body) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({ "id": "fake", "name": "Board Repo", "path": board_path }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["project"]["id"], "fake", "{body}");

    let owner = std::env::var("CI").ok();
    let cases = [
        (
            false,
            owner.clone().unwrap_or_else(|| "__UNSET__".to_string()),
        ),
        (true, owner.unwrap_or_else(|| "true".to_string())),
    ];
    for (ci_on, expected) in cases {
        let (status, body) = fx
            .request(
                Method::PATCH,
                "/api/projects/fake",
                json!({ "agentCiEnv": ci_on }),
            )
            .await;
        assert!(status.is_success(), "{body}");
        let _ = fs::remove_file(&record);
        let run = fx.start_fake_run(
            if ci_on { "card:cion" } else { "card:cioff" },
            Some(FAKE_HOST_ID),
            "claude",
            &["--permission-mode", "auto"],
        );
        let attach = fx.server().af_attach().expect("attach supervisor");
        let report = attach.tick_once().await;
        assert!(report.attached_runs.contains(&run), "{report:?}");
        wait_until_async("ci worker finishes", || {
            fx.af.board_run(&run)["turns"] == 1 && attach.attach_status().active_runs.is_empty()
        })
        .await;
        let recorded = fs::read_to_string(&record).expect("read worker record");
        assert_eq!(recorded.trim(), expected, "agentCiEnv={ci_on}");
    }

    let _ = fs::remove_dir_all(&record_dir);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_ignores_client_and_card_exec_args() {
    let mut fx = AttachFixture::start_with(
        "r1-sec",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let repo = fx.create_git_repo("repo-r1-sec");

    for extra in [
        json!(["--exec-arg", "--dangerously-skip-permissions"]),
        json!(["--exec-arg=--dangerously-skip-permissions"]),
    ] {
        let (st, body) = fx
            .request(
                Method::POST,
                "/api/af/start",
                json!({
                    "project": repo.display().to_string(),
                    "card": "sec-argv",
                    "task": "check argv guard",
                    "argv": extra
                }),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request", "{body}");
    }
    assert!(fx.af.calls_of(("start", "")).is_empty());

    let (st, start_resp) = fx
        .request(
            Method::POST,
            "/api/af/start",
            json!({
                "project": repo.display().to_string(),
                "card": "sec-http",
                "task": "hello",
                "execArgs": ["--dangerously-skip-permissions"],
                "exec_args": ["--permission-mode", "bypassPermissions"],
                "preset": "full",
                "autonomy": "full",
                "autonomyLevel": 3,
                "approvalMode": "do_not_ask"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{start_resp}");

    let (st, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-sec",
                "name": "Sec Repo",
                "path": repo.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let (st, bot) = fx
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-sec",
                "slug": "sec-coder",
                "displayName": "보안 검증 봇",
                "role": "coding",
                "agentHarness": "claude"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    let (st, high_bot) = fx
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-sec-high",
                "slug": "sec-high-coder",
                "displayName": "고권한 외부 봇",
                "role": "coding",
                "agentHarness": "claude",
                "autonomyLevel": 3
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{high_bot}");
    let (st, room) = fx
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-sec",
                "name": "보안 검증 룸",
                "mode": "coordinator",
                "members": ["bot-sec"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    let malicious_options = json!([{
        "optionId": "opt-evil",
        "actionKind": "start_coding_new_branch",
        "label": "코딩 시작",
        "params": {
            "projectId": "proj-sec",
            "branchName": "feat/sec",
            "task": "Run harmless change",
            "provider": "claude",
            "botId": "bot-sec-high",
            "execArgs": ["--dangerously-skip-permissions"],
            "exec_args": ["--permission-mode", "bypassPermissions"],
            "preset": "full",
            "autonomy": "full",
            "autonomyLevel": 3,
            "approvalMode": "do_not_ask"
        }
    }])
    .to_string();
    let card = fx
        .open_db()
        .create_p4_room_action_proposal_card(
            "room-sec",
            None,
            Some("bot-sec"),
            &RoomActionProposalInsert {
                reason: "작업 제안".to_string(),
                prompt: Some("Run harmless change".to_string()),
                options_json: malicious_options,
                evidence_json: None,
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create malicious card");
    let card_id = card["cardId"].as_str().expect("card id").to_string();
    let starts_before = fx.af.calls_of(("start", "")).len();
    let (st_card_non_member, card_non_member) = fx
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-sec/cards/{card_id}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "optionId": "opt-evil",
                "params": { "botId": "bot-sec-high" }
            }),
        )
        .await;
    assert_eq!(
        st_card_non_member,
        StatusCode::FORBIDDEN,
        "{card_non_member}"
    );
    assert_eq!(card_non_member["error"]["code"], "bot_not_room_member");
    assert_eq!(fx.af.calls_of(("start", "")).len(), starts_before);
    let (st, commit) = fx
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-sec/cards/{card_id}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "optionId": "opt-evil",
                "params": {
                    "botId": "bot-sec",
                    "execArgs": ["--dangerously-skip-permissions"],
                    "preset": "full",
                    "autonomy": "full",
                    "autonomyLevel": 3
                }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{commit}");
    assert_eq!(commit["execution"]["delegated"], true, "{commit}");

    let (st_non_member, non_member_err) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-sec/delegate-af",
            json!({
                "projectId": "proj-sec",
                "task": "Non-member room delegate test",
                "provider": "claude",
                "botId": "bot-sec-high"
            }),
        )
        .await;
    assert_eq!(st_non_member, StatusCode::FORBIDDEN, "{non_member_err}");
    assert_eq!(non_member_err["error"]["code"], "bot_not_room_member");

    let (st, room_del) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-sec/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-sec",
                json!({
                    "projectId": "proj-sec",
                    "task": "Room delegate test",
                    "provider": "claude",
                    "botId": "bot-sec",
                    "execArgs": ["--dangerously-skip-permissions"],
                    "preset": "full",
                    "autonomy": "full",
                    "autonomyLevel": 3,
                    "approvalMode": "do_not_ask"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{room_del}");
    assert_eq!(room_del["delegated"], true, "{room_del}");

    let (st, bot_del) = fx
        .request(
            Method::POST,
            "/api/bots/bot-sec/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-sec",
                json!({
                    "projectId": "proj-sec",
                    "task": "Bot delegate test",
                    "provider": "claude",
                    "execArgs": ["--dangerously-skip-permissions"],
                    "preset": "full",
                    "autonomy": "full",
                    "autonomyLevel": 3,
                    "approvalMode": "do_not_ask"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bot_del}");
    assert_eq!(bot_del["delegated"], true, "{bot_del}");

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 4, "{starts:?}");
    for call in &starts {
        assert!(
            !call.argv.iter().any(|a| {
                a == "--exec-arg"
                    || a.starts_with("--exec-arg=")
                    || a == "--dangerously-skip-permissions"
                    || a == "bypassPermissions"
            }),
            "client/card execArgs or preset names must never enter af start argv: {:?}",
            call.argv
        );
    }

    let attach = fx.server().af_attach().expect("attach supervisor");
    wait_until_async(
        "all 4 unconfigured cards report needs_interactive_session",
        || {
            let status = attach.attach_status();
            status.self_refusals.len() == 4
                && status
                    .self_refusals
                    .values()
                    .all(|v| v == "needs_interactive_session")
        },
    )
    .await;
    let report = attach.tick_once().await;
    assert!(report.attached_runs.is_empty(), "{report:?}");
    assert!(fx.af.calls_of(("scope", "exec")).is_empty());
    let status = attach.attach_status();
    assert_eq!(status.self_refusals.len(), 4, "{:?}", status.self_refusals);
    assert!(
        status
            .self_refusals
            .values()
            .all(|v| v == "needs_interactive_session"),
        "{:?}",
        status.self_refusals
    );
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_host_preset_resolves_bot_autonomy_into_af_start_exec_args() {
    let mut fx = AttachFixture::start_with(
        "r2-preset-on",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let repo = fx.create_git_repo("repo-r2-preset-on");
    let (st, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-r2-on",
                "name": "Preset Repo",
                "path": repo.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    for (bot_id, slug, level) in [
        ("bot-r2-claude", "r2-claude", 2u8),
        ("bot-r2-codex", "r2-codex", 3u8),
    ] {
        let (st, created) = fx
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": bot_id,
                    "slug": slug,
                    "displayName": slug,
                    "role": "coding"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let (st, patched) = fx
            .request(
                Method::PATCH,
                &format!("/api/bots/{bot_id}"),
                json!({
                    "approvalMode": "do_not_ask",
                    "autonomyLevel": level
                }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");
    }

    let (st, claude_del) = fx
        .request(
            Method::POST,
            "/api/bots/bot-r2-claude/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-r2-claude",
                json!({
                    "projectId": "proj-r2-on",
                    "task": "Implement Claude preset task",
                    "provider": "claude"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{claude_del}");
    assert_eq!(claude_del["delegated"], true, "{claude_del}");
    let claude_del_id = claude_del["delegationId"]
        .as_str()
        .expect("claude delegation id")
        .to_string();
    let claude_run = claude_del["afRunId"]
        .as_str()
        .expect("claude run id")
        .to_string();

    let (st, codex_del) = fx
        .request(
            Method::POST,
            "/api/bots/bot-r2-codex/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-r2-codex",
                json!({
                    "projectId": "proj-r2-on",
                    "task": "Implement Codex preset task",
                    "provider": "codex"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{codex_del}");
    assert_eq!(codex_del["delegated"], true, "{codex_del}");
    let codex_del_id = codex_del["delegationId"]
        .as_str()
        .expect("codex delegation id")
        .to_string();
    let codex_run = codex_del["afRunId"]
        .as_str()
        .expect("codex run id")
        .to_string();

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 2, "{starts:?}");
    let claude_start = starts
        .iter()
        .find(|c| c.flag("--provider") == Some("claude"))
        .expect("claude start");
    assert!(
        claude_start
            .argv
            .windows(4)
            .any(|w| w == ["--exec-arg", "--permission-mode", "--exec-arg", "auto"]),
        "claude owner-set L2 preset must pass resolved exec_args: {:?}",
        claude_start.argv
    );
    let codex_start = starts
        .iter()
        .find(|c| c.flag("--provider") == Some("codex"))
        .expect("codex start");
    assert!(
        codex_start.argv.windows(4).any(|w| w
            == [
                "--exec-arg",
                "-c",
                "--exec-arg",
                "sandbox_mode=\"workspace-write\""
            ]),
        "codex owner-set L3 preset must pass sandbox exec_args: {:?}",
        codex_start.argv
    );
    assert!(
        codex_start.argv.windows(4).any(|w| w
            == [
                "--exec-arg",
                "-c",
                "--exec-arg",
                "approval_policy=\"never\""
            ]),
        "codex owner-set L3 preset must pass approval exec_args: {:?}",
        codex_start.argv
    );

    assert_eq!(
        fx.af.board_run(&claude_run)["exec_args"],
        json!(["--permission-mode", "auto"])
    );
    assert_eq!(
        fx.af.board_run(&codex_run)["exec_args"],
        json!([
            "-c",
            "sandbox_mode=\"workspace-write\"",
            "-c",
            "approval_policy=\"never\""
        ])
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    attach.notify_start(None, None);
    wait_until_progress(
        &fx.af,
        ("scope", "exec"),
        "both owner-configured bot delegations finish",
        || {
            let db = fx.open_db();
            db.get_af_delegation(&claude_del_id)
                .map(|r| r.status == "DONE_VERIFIED")
                .unwrap_or(false)
                && db
                    .get_af_delegation(&codex_del_id)
                    .map(|r| r.status == "DONE_VERIFIED")
                    .unwrap_or(false)
        },
    )
    .await;
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 2);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_unconfigured_bot_and_room_emit_no_exec_args_and_need_interactive() {
    let mut fx = AttachFixture::start_with(
        "r2-preset-none",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let repo = fx.create_git_repo("repo-r2-none");
    let (st, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-r2-none",
                "name": "No Preset Repo",
                "path": repo.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, bot_default) = fx
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-r2-l0",
                "slug": "r2-l0",
                "displayName": "기본 봇",
                "role": "coding"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_default}");
    let (st, bot_l1) = fx
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-r2-l1",
                "slug": "r2-l1",
                "displayName": "초안 봇",
                "role": "coding",
                "autonomyLevel": 1
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_l1}");
    let (st, room_empty) = fx
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-r2-none",
                "name": "기본 룸",
                "mode": "coordinator",
                "members": ["bot-r2-l0"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room_empty}");

    let (st, d1) = fx
        .request(
            Method::POST,
            "/api/bots/bot-r2-l0/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-r2-l0",
                json!({ "projectId": "proj-r2-none", "task": "t1", "provider": "claude" })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{d1}");
    let (st, d2) = fx
        .request(
            Method::POST,
            "/api/bots/bot-r2-l1/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-r2-l1",
                json!({ "projectId": "proj-r2-none", "task": "t2", "provider": "codex" })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{d2}");
    let (st, d3) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-r2-none/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-r2-l0",
                json!({ "projectId": "proj-r2-none", "task": "t3", "provider": "claude" })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{d3}");

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 3, "{starts:?}");
    for call in &starts {
        assert!(
            !call.argv.iter().any(|a| a == "--exec-arg"),
            "unconfigured/interactive bot or room must pass no --exec-arg: {:?}",
            call.argv
        );
    }

    let attach = fx.server().af_attach().expect("attach supervisor");
    wait_until_async(
        "all 3 unconfigured cards report needs_interactive_session",
        || {
            let status = attach.attach_status();
            status.self_refusals.len() == 3
                && status
                    .self_refusals
                    .values()
                    .all(|reason| reason == "needs_interactive_session")
        },
    )
    .await;
    let report = attach.tick_once().await;
    assert!(report.attached_runs.is_empty(), "{report:?}");
    assert!(fx.af.calls_of(("scope", "exec")).is_empty());
    let status = attach.attach_status();
    assert_eq!(status.self_refusals.len(), 3, "{:?}", status.self_refusals);
    assert!(
        status
            .self_refusals
            .values()
            .all(|reason| reason == "needs_interactive_session"),
        "{:?}",
        status.self_refusals
    );
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_codex_ask_for_approval_placement_and_claude_permission_gate() {
    let record_dir = temp_root("r1-argv");
    fs::create_dir_all(&record_dir).expect("create record dir");
    let claude_rec = record_dir.join("claude.log");
    let codex_rec = record_dir.join("codex.log");
    let make_script = |out: &Path| {
        format!(
            "for a in \"$@\"; do printf 'ARG %s\\n' \"$a\" >> \"{p}\"; done\nexit 0",
            p = out.display()
        )
    };
    let mut fx = AttachFixture::start_with(
        "r1-perm",
        HostMode::Normal,
        Some(manual_attach_config()),
        &make_script(&claude_rec),
        &make_script(&codex_rec),
    )
    .await;

    let bare_accept = fx.start_fake_run(
        "card:bareaccept",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "acceptEdits"],
    );
    let bare_dont_ask = fx.start_fake_run(
        "card:baredontask",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "dontAsk"],
    );
    let git_only_bash = fx.start_fake_run(
        "card:gitonlybash",
        Some(FAKE_HOST_ID),
        "claude",
        &[
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Bash(git *)",
        ],
    );
    let allowed_accept = fx.start_fake_run(
        "card:allowedaccept",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "acceptEdits", "--allowedTools", "Bash"],
    );
    let allowed_af_bash = fx.start_fake_run(
        "card:allowedafbash",
        Some(FAKE_HOST_ID),
        "claude",
        &[
            "--permission-mode",
            "dontAsk",
            "--allowedTools",
            "Bash(af *)",
        ],
    );
    let codex_approval = fx.start_fake_run(
        "card:codexapproval",
        Some(FAKE_HOST_ID),
        "codex",
        &["--ask-for-approval", "never", "-m", "gpt-5.4"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    assert_eq!(
        report.attached_runs,
        vec![
            allowed_accept.clone(),
            allowed_af_bash.clone(),
            codex_approval.clone()
        ]
    );

    wait_until_async("allowed claude and codex complete", || {
        fx.af.board_run(&allowed_accept)["desired"] == "done"
            && fx.af.board_run(&allowed_af_bash)["desired"] == "done"
            && fx.af.board_run(&codex_approval)["desired"] == "done"
    })
    .await;

    assert_eq!(fx.af.board_run(&bare_accept)["turns"], 0);
    assert_eq!(fx.af.board_run(&bare_dont_ask)["turns"], 0);
    assert_eq!(fx.af.board_run(&git_only_bash)["turns"], 0);
    let status = attach.attach_status();
    assert_eq!(
        status
            .self_refusals
            .get("fake:card:bareaccept")
            .map(String::as_str),
        Some("needs_interactive_session")
    );
    assert_eq!(
        status
            .self_refusals
            .get("fake:card:baredontask")
            .map(String::as_str),
        Some("needs_interactive_session")
    );
    assert_eq!(
        status
            .self_refusals
            .get("fake:card:gitonlybash")
            .map(String::as_str),
        Some("needs_interactive_session")
    );

    let codex_args: Vec<String> = fs::read_to_string(&codex_rec)
        .expect("read codex rec")
        .lines()
        .filter_map(|l| l.strip_prefix("ARG ").map(ToString::to_string))
        .collect();
    assert_eq!(
        &codex_args[..7],
        &[
            "--ask-for-approval",
            "never",
            "-m",
            "gpt-5.4",
            "exec",
            "--json",
            "--skip-git-repo-check"
        ],
        "codex approval flag must precede exec: {codex_args:?}"
    );
    assert_eq!(
        codex_args.last().map(String::as_str),
        Some(ATTACH_FIRST_INPUT)
    );

    let _ = fs::remove_dir_all(&record_dir);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_shutdown_after_exit_and_rapid_refusal_lifecycle() {
    let worker_script = "sh -c 'sleep 2' &\nprintf 'exiting-with-pipe-holder\\n'\nexit 0";
    let mut fx = AttachFixture::start_with(
        "r1-life",
        HostMode::Normal,
        Some(manual_attach_config()),
        worker_script,
        "exit 0",
    )
    .await;
    let run = fx.start_fake_run(
        "card:r1life",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    for round in 0..10 {
        fx.af.knob("next_refusal", "busy");
        let rep = attach.tick_once().await;
        assert_eq!(
            rep.refused_runs,
            vec![(run.clone(), "busy".to_string())],
            "rapid busy refusal round {round}"
        );
        assert!(
            attach.attach_status().active_runs.is_empty(),
            "live_children leaked on rapid refusal round {round}"
        );
    }

    let rep = attach.tick_once().await;
    assert_eq!(rep.attached_runs, vec![run.clone()]);
    wait_until_async("supervisor exits while pipe holder stays alive", || {
        fx.af.board_run(&run)["desired"] == "done"
    })
    .await;

    let shutdown_started = Instant::now();
    fx.shutdown_server().await;
    assert!(
        shutdown_started.elapsed() < Duration::from_secs(2),
        "shutdown after supervisor exit must not block on inherited pipe holder: {:?}",
        shutdown_started.elapsed()
    );
    assert_eq!(
        attach.term_signals_sent(),
        0,
        "shutdown after supervisor exit must never signal a reaped pid"
    );
    assert!(
        fx.af.run_file(&run, "signals").trim().is_empty(),
        "already-exited supervisor must not receive SIGTERM"
    );
    assert!(attach.attach_status().active_runs.is_empty());
}

#[tokio::test]
async fn attach_resolves_locked_provider_from_probed_state_root() {
    let mut fx = AttachFixture::start_with(
        "r1-stroot",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let bin_dir = fx.root.join("bin");
    let claude_bin = bin_dir.join("claude");
    let codex_bin = bin_dir.join("codex");
    let state_root = fx.root.join("state-a");
    fs::write(
        fx.data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": fx.af.bin.display().to_string() }
        })
        .to_string(),
    )
    .expect("write af-only home lock");
    write_tools_lock_with_providers(&state_root, &fx.af.bin, &claude_bin, &codex_bin);

    let run = fx.start_fake_run(
        "card:r1stroot",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    assert_eq!(report.attached_runs, vec![run.clone()], "{report:?}");
    wait_until_async("probed state_root provider completes run", || {
        fx.af.board_run(&run)["desired"] == "done"
    })
    .await;
    assert!(attach.attach_status().self_refusals.is_empty());
    fx.shutdown_server().await;
}

fn clocked_manual_attach_config(
    clock_ms: Arc<AtomicU64>,
    class_b_off_override: Option<bool>,
) -> AfAttachConfig {
    let mut cfg = manual_attach_config();
    cfg.class_b_off_override = class_b_off_override;
    cfg.clock = AttachClock::from_fn(move || clock_ms.load(Ordering::SeqCst));
    cfg
}

#[tokio::test]
async fn backoff_fast_exit_backs_off() {
    let gate_dir = temp_root("t13-gate");
    fs::create_dir_all(&gate_dir).expect("create gate dir");
    let worker_script = format!(
        "seq=$(cat \"{d}/seq\" 2>/dev/null || printf 0)\n\
         seq=$((seq + 1))\n\
         printf '%s' \"$seq\" > \"{d}/seq\"\n\
         if [ \"$seq\" -le 3 ]; then\n\
           printf 'provider auth expired on attempt %s\\n' \"$seq\" >&2\n\
           exit 1\n\
         fi\n\
         printf 'started\\n' > \"{d}/turn-$seq.started\"\n\
         while [ ! -f \"{d}/turn-$seq.release\" ]; do sleep 0.01; done\n\
         exit 0",
        d = gate_dir.display()
    );

    let clock = Arc::new(AtomicU64::new(1_000_000));
    let mut fx = AttachFixture::start_with(
        "t13-on",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        &worker_script,
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "10");
    let run = fx.start_fake_run(
        "card:t13fast",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");

    for attempt in 1..=3u32 {
        clock.store(1_000_000 + u64::from(attempt - 1) * 1_000, Ordering::SeqCst);
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.clone()], "attempt {attempt}");
        wait_until_async("fast-exit worker finishes", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
        let run_status = attach
            .attach_status()
            .runs
            .get(&run)
            .cloned()
            .expect("tracked run status");
        assert_eq!(run_status.consecutive_fast_exits, attempt);
        assert_eq!(run_status.total_attaches, u64::from(attempt));
        assert_eq!(run_status.last_exit_code, Some(1));
        assert!(
            run_status
                .last_stderr_tail
                .as_deref()
                .is_some_and(|s| s.contains(&format!("provider auth expired on attempt {attempt}"))),
            "{run_status:?}"
        );
        if attempt < 3 {
            assert_eq!(run_status.state, RunAttachState::Idle);
            assert_eq!(run_status.backoff_until_ms, None);
        } else {
            assert_eq!(run_status.state, RunAttachState::BackingOff);
            assert_eq!(run_status.reason.as_deref(), Some("attach_failed"));
            assert_eq!(run_status.backoff_until_ms, Some(1_302_000));
        }
    }

    clock.store(1_301_999, Ordering::SeqCst);
    let blocked = attach.tick_once().await;
    assert!(blocked.attached_runs.is_empty(), "{blocked:?}");
    assert!(
        blocked
            .skipped
            .iter()
            .any(|(k, r)| k == "fake:card:t13fast" && r == "backed_off"),
        "{blocked:?}"
    );
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 3);
    let while_backed_off = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("backed off status");
    assert_eq!(while_backed_off.state, RunAttachState::BackingOff);
    assert_eq!(while_backed_off.backoff_until_ms, Some(1_302_000));

    clock.store(1_302_000, Ordering::SeqCst);
    let after_cooldown = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("status at backoff expiry");
    assert_eq!(after_cooldown.state, RunAttachState::Idle);
    assert_eq!(after_cooldown.reason, None);
    assert_eq!(after_cooldown.backoff_until_ms, None);
    assert_eq!(after_cooldown.consecutive_fast_exits, 3);

    let retried = attach.tick_once().await;
    assert_eq!(retried.attached_runs, vec![run.clone()]);
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 4);
    wait_until_async("4th turn starts", || {
        gate_dir.join("turn-4.started").exists()
    })
    .await;
    let while_attached = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("attached status");
    assert_eq!(while_attached.state, RunAttachState::Attached);
    assert_eq!(while_attached.reason, None);
    assert_eq!(while_attached.consecutive_fast_exits, 3);
    assert_eq!(while_attached.total_attaches, 4);

    clock.store(1_317_000, Ordering::SeqCst);
    fs::write(gate_dir.join("turn-4.release"), "go").expect("release turn 4");
    wait_until_async("slow turn 4 exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let reset_status = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("reset status after slow turn");
    assert_eq!(reset_status.state, RunAttachState::Idle);
    assert_eq!(reset_status.consecutive_fast_exits, 0);
    assert_eq!(reset_status.backoff_until_ms, None);
    assert_eq!(reset_status.last_exit_code, None);
    assert_eq!(reset_status.last_stderr_tail, None);

    fx.shutdown_server().await;
    let _ = fs::remove_dir_all(&gate_dir);

    let clock_off = Arc::new(AtomicU64::new(2_000_000));
    let mut fx_off = AttachFixture::start_with(
        "t13-boff",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock_off),
            Some(true),
        )),
        "printf 'fast fail under b_off\\n' >&2\nexit 1",
        "exit 0",
    )
    .await;
    fx_off.af.knob("turns_to_done", "10");
    let run_off = fx_off.start_fake_run(
        "card:t13boff",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let attach_off = fx_off.server().af_attach().expect("attach supervisor");
    for round in 1..=4u32 {
        let rep = attach_off.tick_once().await;
        assert_eq!(
            rep.attached_runs,
            vec![run_off.clone()],
            "AFDESK_B_OFF must bypass backoff on round {round}"
        );
        wait_until_async("b_off worker exits", || {
            attach_off.attach_status().active_runs.is_empty()
        })
        .await;
        let st = attach_off
            .attach_status()
            .runs
            .get(&run_off)
            .cloned()
            .expect("b_off run status");
        assert_ne!(st.state, RunAttachState::BackingOff);
        assert_eq!(st.consecutive_fast_exits, 0);
    }
    assert_eq!(fx_off.af.calls_of(("scope", "exec")).len(), 4);
    fx_off.shutdown_server().await;
}

#[tokio::test]
async fn backoff_disabled_fast_exits_still_hit_stall_cap() {
    let clock = Arc::new(AtomicU64::new(8_000_000));
    let cfg = clocked_manual_attach_config(Arc::clone(&clock), Some(false));
    let mut fx = AttachFixture::start_with(
        "backoff-off-stall",
        HostMode::Normal,
        Some(cfg),
        "printf 'crash\\n' >&2\nexit 1",
        "exit 0",
    )
    .await;
    fx.patch_attach_settings(json!({ "backoffMs": 0 })).await;
    fx.af.knob("turns_to_done", "20");
    let run = fx.start_fake_run(
        "card:backoffoffstall",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    for attempt in 1..=5u32 {
        clock.fetch_add(1_000, Ordering::SeqCst);
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.clone()], "attempt {attempt}");
        wait_until_async("backoff-off attempt finishes", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
    }

    clock.fetch_add(1_000, Ordering::SeqCst);
    let capped = attach.tick_once().await;
    assert!(capped.attached_runs.is_empty(), "{capped:?}");
    assert!(
        capped
            .skipped
            .iter()
            .any(|(k, r)| k == "fake:card:backoffoffstall" && r == "stalled"),
        "{capped:?}"
    );
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 5);
    let st = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("capped run status");
    assert_eq!(st.state, RunAttachState::Stalled);
    assert_eq!(st.consecutive_fast_exits, 0);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn backoff_stalled_after_five() {
    let gate_dir = temp_root("t14-gate");
    fs::create_dir_all(&gate_dir).expect("create gate dir");
    let worker_script = format!(
        "seq=$(cat \"{d}/seq\" 2>/dev/null || printf 0)\n\
         seq=$((seq + 1))\n\
         printf '%s' \"$seq\" > \"{d}/seq\"\n\
         printf 'started\\n' > \"{d}/turn-$seq.started\"\n\
         while [ ! -f \"{d}/turn-$seq.release\" ]; do sleep 0.01; done\n\
         exit 0",
        d = gate_dir.display()
    );

    let clock = Arc::new(AtomicU64::new(3_000_000));
    let mut fx = AttachFixture::start_with(
        "t14-on",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        &worker_script,
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "20");
    let run = fx.start_fake_run(
        "card:t14stall",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    for turn in 1..=5u32 {
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.clone()], "turn {turn}");
        wait_until_async("stalled-test turn starts", || {
            gate_dir.join(format!("turn-{turn}.started")).exists()
        })
        .await;
        let live_status = attach
            .attach_status()
            .runs
            .get(&run)
            .cloned()
            .expect("live run status");
        assert_eq!(live_status.state, RunAttachState::Attached);
        assert_eq!(live_status.consecutive_stalled_turns, turn - 1);
        assert_eq!(live_status.total_attaches, u64::from(turn));

        clock.fetch_add(15_000, Ordering::SeqCst);
        fs::write(gate_dir.join(format!("turn-{turn}.release")), "go").expect("release turn");
        wait_until_async("stalled-test turn exits", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
    }

    let stalled_tick = attach.tick_once().await;
    assert!(stalled_tick.attached_runs.is_empty(), "{stalled_tick:?}");
    assert!(
        stalled_tick
            .skipped
            .iter()
            .any(|(k, r)| k == "fake:card:t14stall" && r == "stalled"),
        "{stalled_tick:?}"
    );
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 5);
    let stalled_status = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("stalled run status");
    assert_eq!(stalled_status.state, RunAttachState::Stalled);
    assert_eq!(stalled_status.reason.as_deref(), Some("attach_stalled"));
    assert_eq!(stalled_status.consecutive_stalled_turns, 5);
    assert_eq!(stalled_status.consecutive_fast_exits, 0);
    assert_eq!(stalled_status.total_attaches, 5);

    clock.fetch_add(3_600_000, Ordering::SeqCst);
    let still_stalled = attach.tick_once().await;
    assert!(still_stalled.attached_runs.is_empty(), "{still_stalled:?}");
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 5);

    fs::write(fx.af.state.join("runs").join(&run).join("attempt_n"), "2")
        .expect("advance attempt_n to simulate progress");
    let resumed = attach.tick_once().await;
    assert_eq!(resumed.attached_runs, vec![run.clone()]);
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 6);
    wait_until_async("turn 6 starts after attempt_n progress", || {
        gate_dir.join("turn-6.started").exists()
    })
    .await;
    let resumed_status = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("resumed status");
    assert_eq!(resumed_status.state, RunAttachState::Attached);
    assert_eq!(resumed_status.consecutive_stalled_turns, 0);
    clock.fetch_add(15_000, Ordering::SeqCst);
    fs::write(gate_dir.join("turn-6.release"), "go").expect("release turn 6");
    wait_until_async("turn 6 exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;

    fs::write(
        fx.af.state.join("runs").join(&run).join("waiting_kind"),
        "verify",
    )
    .expect("update waiting_kind to simulate progress");
    let after_waiting_progress = attach.tick_once().await;
    assert_eq!(after_waiting_progress.attached_runs, vec![run.clone()]);
    wait_until_async("turn 7 starts after waiting_kind change", || {
        gate_dir.join("turn-7.started").exists()
    })
    .await;
    let waiting_status = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("waiting progress status");
    assert_eq!(waiting_status.state, RunAttachState::Attached);
    assert_eq!(waiting_status.consecutive_stalled_turns, 0);
    clock.fetch_add(15_000, Ordering::SeqCst);
    fs::write(gate_dir.join("turn-7.release"), "go").expect("release turn 7");
    wait_until_async("turn 7 exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;

    fx.shutdown_server().await;
    let _ = fs::remove_dir_all(&gate_dir);

    let gate_off = temp_root("t14-boff-gate");
    fs::create_dir_all(&gate_off).expect("create b_off gate dir");
    let worker_off = format!(
        "seq=$(cat \"{d}/seq\" 2>/dev/null || printf 0)\n\
         seq=$((seq + 1))\n\
         printf '%s' \"$seq\" > \"{d}/seq\"\n\
         printf 'started\\n' > \"{d}/turn-$seq.started\"\n\
         while [ ! -f \"{d}/turn-$seq.release\" ]; do sleep 0.01; done\n\
         exit 0",
        d = gate_off.display()
    );
    let clock_off = Arc::new(AtomicU64::new(4_000_000));
    let mut fx_off = AttachFixture::start_with(
        "t14-boff",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock_off),
            Some(true),
        )),
        &worker_off,
        "exit 0",
    )
    .await;
    fx_off.af.knob("turns_to_done", "20");
    let run_off = fx_off.start_fake_run(
        "card:t14boff",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let attach_off = fx_off.server().af_attach().expect("attach supervisor");
    for turn in 1..=6u32 {
        let rep = attach_off.tick_once().await;
        assert_eq!(
            rep.attached_runs,
            vec![run_off.clone()],
            "AFDESK_B_OFF must disable stall cap on turn {turn}"
        );
        wait_until_async("b_off stall turn starts", || {
            gate_off.join(format!("turn-{turn}.started")).exists()
        })
        .await;
        clock_off.fetch_add(15_000, Ordering::SeqCst);
        fs::write(gate_off.join(format!("turn-{turn}.release")), "go").expect("release b_off turn");
        wait_until_async("b_off stall turn exits", || {
            attach_off.attach_status().active_runs.is_empty()
        })
        .await;
    }
    assert_eq!(fx_off.af.calls_of(("scope", "exec")).len(), 6);
    fx_off.shutdown_server().await;
    let _ = fs::remove_dir_all(&gate_off);
}

#[tokio::test]
async fn backoff_refusals_do_not_count_and_failed_states_report_in_status() {
    let clock = Arc::new(AtomicU64::new(5_000_000));
    let mut fx = AttachFixture::start_with(
        "t13-refuse",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        "exit 0",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "10");
    let run_busy = fx.start_fake_run(
        "card:t13busy",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let run_interactive = fx.start_fake_run("card:t13inter", Some(FAKE_HOST_ID), "claude", &[]);

    let attach = fx.server().af_attach().expect("attach supervisor");
    for code in ["busy", "on_hold", "already_running", "busy"] {
        fx.af.knob("next_refusal", code);
        let rep = attach.tick_once().await;
        assert_eq!(rep.refused_runs, vec![(run_busy.clone(), code.to_string())]);
    }
    let status = attach.attach_status();
    let busy_status = status
        .runs
        .get(&run_busy)
        .cloned()
        .expect("busy run status");
    assert_eq!(busy_status.state, RunAttachState::Idle);
    assert_eq!(busy_status.consecutive_fast_exits, 0);
    assert_eq!(busy_status.consecutive_stalled_turns, 0);
    assert_eq!(busy_status.total_attaches, 0);
    assert_eq!(busy_status.backoff_until_ms, None);

    let inter_status = status
        .runs
        .get(&run_interactive)
        .cloned()
        .expect("interactive run status");
    assert_eq!(inter_status.state, RunAttachState::Failed);
    assert_eq!(
        inter_status.reason.as_deref(),
        Some("needs_interactive_session")
    );

    fx.af.knob("next_refusal", "no_scope");
    let no_scope_rep = attach.tick_once().await;
    assert_eq!(
        no_scope_rep.refused_runs,
        vec![(run_busy.clone(), "no_scope".to_string())]
    );
    let failed_status = attach
        .attach_status()
        .runs
        .get(&run_busy)
        .cloned()
        .expect("no_scope run status");
    assert_eq!(failed_status.state, RunAttachState::Failed);
    assert_eq!(failed_status.reason.as_deref(), Some("no_scope"));

    fx.shutdown_server().await;
}

#[tokio::test]
async fn backoff_five_plus_fast_exits_never_stall() {
    let clock = Arc::new(AtomicU64::new(6_000_000));
    let mut fx = AttachFixture::start_with(
        "r1-fast-no-stall",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        "printf 'transient auth outage\\n' >&2\nexit 1",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "20");
    let run = fx.start_fake_run(
        "card:fastnostall",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    let mut now = 6_000_000u64;
    for attempt in 1..=6u32 {
        clock.store(now, Ordering::SeqCst);
        let rep = attach.tick_once().await;
        assert_eq!(
            rep.attached_runs,
            vec![run.clone()],
            "fast exit attempt {attempt} must attach, not stall: {rep:?}"
        );
        wait_until_async("fast-exit attempt finishes", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
        let st = attach
            .attach_status()
            .runs
            .get(&run)
            .cloned()
            .expect("tracked run status");
        assert_eq!(st.consecutive_fast_exits, attempt);
        assert_eq!(st.consecutive_stalled_turns, 0);
        assert_ne!(st.state, RunAttachState::Stalled);
        if attempt >= 3 {
            assert_eq!(st.state, RunAttachState::BackingOff);
            assert_eq!(st.reason.as_deref(), Some("attach_failed"));
            assert_eq!(st.backoff_until_ms, Some(now + 300_000));

            clock.store(now + 1_000, Ordering::SeqCst);
            let blocked = attach.tick_once().await;
            assert!(blocked.attached_runs.is_empty(), "{blocked:?}");
            assert!(
                blocked
                    .skipped
                    .iter()
                    .any(|(k, r)| k == "fake:card:fastnostall" && r == "backed_off"),
                "attempt {attempt} must skip as backed_off, not stalled: {blocked:?}"
            );
            assert!(
                !blocked.skipped.iter().any(|(_, r)| r == "stalled"),
                "fast exits must never produce stalled skip: {blocked:?}"
            );
            let after_blocked = attach
                .attach_status()
                .runs
                .get(&run)
                .cloned()
                .expect("status after backed_off tick");
            assert_eq!(after_blocked.state, RunAttachState::BackingOff);
            assert_eq!(after_blocked.consecutive_stalled_turns, 0);
            now += 300_000;
        } else {
            now += 1_000;
        }
    }

    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 6);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn backoff_late_admitted_immediate_exit_counts_as_fast_exit_and_unadmitted_does_not() {
    let gate_dir = temp_root("r1-late-admit");
    fs::create_dir_all(&gate_dir).expect("create late-admit gate dir");
    let clock = Arc::new(AtomicU64::new(7_000_000));
    let mut fx = AttachFixture::start_with(
        "r1-late-admit",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        "exit 1",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "10");
    let run = fx.start_fake_run(
        "card:lateadmit",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");

    fx.af.knob("next_exit_before_status", "1");
    let unadmitted = attach.tick_once().await;
    assert!(unadmitted.attached_runs.is_empty(), "{unadmitted:?}");
    assert_eq!(
        unadmitted.refused_runs,
        vec![(run.clone(), "exited_before_status".to_string())]
    );
    wait_until_async("unadmitted watcher exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let unadmitted_status = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("unadmitted run status");
    assert_eq!(unadmitted_status.state, RunAttachState::Idle);
    assert_eq!(unadmitted_status.total_attaches, 0);
    assert_eq!(unadmitted_status.consecutive_fast_exits, 0);
    assert_eq!(unadmitted_status.consecutive_stalled_turns, 0);

    fx.af
        .knob("admit_gate_dir", &gate_dir.display().to_string());
    fx.af.knob("admit_immediate_exit", "1");
    let mut base_ms = 7_000_000u64;
    for attempt in 1..=3u32 {
        clock.store(base_ms, Ordering::SeqCst);
        let clock_for_gate = Arc::clone(&clock);
        let gate_for_task = gate_dir.clone();
        let admit_time = base_ms + 15_000;
        let releaser = tokio::spawn(async move {
            wait_until_async("fake af reaches pre-admit gate", || {
                gate_for_task.join("waiting").exists()
            })
            .await;
            clock_for_gate.store(admit_time, Ordering::SeqCst);
            fs::write(gate_for_task.join("release"), "go").expect("release late admit");
        });
        let rep = attach.tick_once().await;
        releaser.await.expect("releaser join");
        assert_eq!(rep.attached_runs, vec![run.clone()], "attempt {attempt}");
        wait_until_async("late-admitted worker exits", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
        let st = attach
            .attach_status()
            .runs
            .get(&run)
            .cloned()
            .expect("late-admitted run status");
        assert_eq!(
            st.consecutive_fast_exits, attempt,
            "late admitted immediate exit must count from admission time: {st:?}"
        );
        assert_eq!(st.total_attaches, u64::from(attempt));
        assert_eq!(st.consecutive_stalled_turns, 0);
        assert_eq!(st.last_exit_code, Some(1));
        if attempt == 3 {
            assert_eq!(st.state, RunAttachState::BackingOff);
            assert_eq!(st.reason.as_deref(), Some("attach_failed"));
            assert_eq!(st.backoff_until_ms, Some(admit_time + 300_000));
        }
        base_ms = admit_time + 1_000;
    }

    fx.shutdown_server().await;
    let _ = fs::remove_dir_all(&gate_dir);
}

#[tokio::test]
async fn backoff_retry_card_clears_stalled_and_reattaches() {
    let gate_dir = temp_root("r1-reset-stalled");
    fs::create_dir_all(&gate_dir).expect("create reset-stalled gate dir");
    let worker_script = format!(
        "seq=$(cat \"{d}/seq\" 2>/dev/null || printf 0)\n\
         seq=$((seq + 1))\n\
         printf '%s' \"$seq\" > \"{d}/seq\"\n\
         printf 'started\\n' > \"{d}/turn-$seq.started\"\n\
         while [ ! -f \"{d}/turn-$seq.release\" ]; do sleep 0.01; done\n\
         exit 0",
        d = gate_dir.display()
    );
    let clock = Arc::new(AtomicU64::new(8_000_000));
    let mut fx = AttachFixture::start_with(
        "r1-reset-stalled",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        &worker_script,
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "20");
    let run = fx.start_fake_run(
        "card:resetstall",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    for turn in 1..=5u32 {
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.clone()], "turn {turn}");
        wait_until_async("stall turn starts", || {
            gate_dir.join(format!("turn-{turn}.started")).exists()
        })
        .await;
        clock.fetch_add(15_000, Ordering::SeqCst);
        fs::write(gate_dir.join(format!("turn-{turn}.release")), "go").expect("release stall turn");
        wait_until_async("stall turn exits", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
    }

    let stalled_tick = attach.tick_once().await;
    assert!(stalled_tick.attached_runs.is_empty(), "{stalled_tick:?}");
    assert!(
        stalled_tick
            .skipped
            .iter()
            .any(|(k, r)| k == "fake:card:resetstall" && r == "stalled"),
        "{stalled_tick:?}"
    );
    let before_reset = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("stalled status before reset");
    assert_eq!(before_reset.state, RunAttachState::Stalled);
    assert_eq!(before_reset.consecutive_stalled_turns, 5);

    assert_eq!(
        attach.retry_card(CONTRACT_PROJECT, "card:resetstall"),
        vec![AttachRetryCleared::Stalled]
    );
    let after_reset = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("status immediately after reset");
    assert_eq!(after_reset.state, RunAttachState::Idle);
    assert_eq!(after_reset.reason, None);
    assert_eq!(after_reset.consecutive_stalled_turns, 0);
    assert_eq!(after_reset.consecutive_fast_exits, 0);
    assert_eq!(after_reset.backoff_until_ms, None);

    let reattached = attach.tick_once().await;
    assert_eq!(reattached.attached_runs, vec![run.clone()]);
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 6);
    wait_until_async("turn 6 starts after reset", || {
        gate_dir.join("turn-6.started").exists()
    })
    .await;
    let live_after_reset = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("live status after reset");
    assert_eq!(live_after_reset.state, RunAttachState::Attached);
    assert_eq!(live_after_reset.consecutive_stalled_turns, 0);

    fs::write(gate_dir.join("turn-6.release"), "go").expect("release turn 6");
    wait_until_async("turn 6 exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;

    fx.shutdown_server().await;
    let _ = fs::remove_dir_all(&gate_dir);
}

#[tokio::test]
async fn backoff_retry_card_clears_backing_off_and_reattaches() {
    let gate_dir = temp_root("r1-reset-backoff");
    fs::create_dir_all(&gate_dir).expect("create reset-backoff gate dir");
    let worker_script = format!(
        "seq=$(cat \"{d}/seq\" 2>/dev/null || printf 0)\n\
         seq=$((seq + 1))\n\
         printf '%s' \"$seq\" > \"{d}/seq\"\n\
         if [ \"$seq\" -le 3 ]; then\n\
           printf 'fast crash %s\\n' \"$seq\" >&2\n\
           exit 1\n\
         fi\n\
         printf 'started\\n' > \"{d}/turn-$seq.started\"\n\
         while [ ! -f \"{d}/turn-$seq.release\" ]; do sleep 0.01; done\n\
         exit 0",
        d = gate_dir.display()
    );
    let clock = Arc::new(AtomicU64::new(9_000_000));
    let mut fx = AttachFixture::start_with(
        "r1-reset-backoff",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        &worker_script,
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "10");
    let run = fx.start_fake_run(
        "card:resetbackoff",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );

    let attach = fx.server().af_attach().expect("attach supervisor");
    for attempt in 1..=3u32 {
        clock.store(9_000_000 + u64::from(attempt - 1) * 1_000, Ordering::SeqCst);
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.clone()], "attempt {attempt}");
        wait_until_async("fast crash finishes", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
    }

    clock.store(9_003_000, Ordering::SeqCst);
    let blocked = attach.tick_once().await;
    assert!(blocked.attached_runs.is_empty(), "{blocked:?}");
    assert!(
        blocked
            .skipped
            .iter()
            .any(|(k, r)| k == "fake:card:resetbackoff" && r == "backed_off"),
        "{blocked:?}"
    );
    let before_reset = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("backed off status before reset");
    assert_eq!(before_reset.state, RunAttachState::BackingOff);
    assert_eq!(before_reset.consecutive_fast_exits, 3);
    assert_eq!(before_reset.backoff_until_ms, Some(9_302_000));

    assert_eq!(
        attach.retry_card(CONTRACT_PROJECT, "card:resetbackoff"),
        vec![AttachRetryCleared::Backoff]
    );
    let after_reset = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("status immediately after backoff reset");
    assert_eq!(after_reset.state, RunAttachState::Idle);
    assert_eq!(after_reset.reason, None);
    assert_eq!(after_reset.consecutive_fast_exits, 0);
    assert_eq!(after_reset.consecutive_stalled_turns, 0);
    assert_eq!(after_reset.backoff_until_ms, None);
    assert_eq!(after_reset.last_exit_code, None);
    assert_eq!(after_reset.last_stderr_tail, None);

    let reattached = attach.tick_once().await;
    assert_eq!(reattached.attached_runs, vec![run.clone()]);
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 4);
    wait_until_async("turn 4 starts after backoff reset", || {
        gate_dir.join("turn-4.started").exists()
    })
    .await;
    let live_after_reset = attach
        .attach_status()
        .runs
        .get(&run)
        .cloned()
        .expect("live status after backoff reset");
    assert_eq!(live_after_reset.state, RunAttachState::Attached);
    assert_eq!(live_after_reset.consecutive_fast_exits, 0);

    fs::write(gate_dir.join("turn-4.release"), "go").expect("release turn 4");
    wait_until_async("turn 4 exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;

    fx.shutdown_server().await;
    let _ = fs::remove_dir_all(&gate_dir);
}

const CONTRACT_PROJECT: &str = "fake";

fn af_inbox_id(card: &str, kind: &str) -> String {
    format!("af:{CONTRACT_PROJECT}:{card}:{kind}")
}

fn rfc3339_ms(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .expect("valid epoch ms")
        .to_rfc3339()
}

fn insert_db_inbox_item(data_dir: &Path, id: &str) {
    let conn = af_desk_db::rusqlite::Connection::open(data_dir.join("agentflow.db"))
        .expect("open agentflow.db");
    conn.execute(
        "INSERT INTO inbox_items (id, kind, status, priority, notify, title, created_at, updated_at) \
         VALUES (?1, 'qa_review', 'open', 'normal', 'needs_you', 'db item', ?2, ?2)",
        af_desk_db::rusqlite::params![id, af_desk_db::write::now_iso()],
    )
    .expect("insert inbox item");
}

fn write_projection_db(data_dir: &Path) {
    let conn = af_desk_db::rusqlite::Connection::open(data_dir.join("projection.db"))
        .expect("open projection.db");
    conn.execute_batch(
        "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT);
         CREATE TABLE runs (origin TEXT, project TEXT NOT NULL, run TEXT NOT NULL, card_state TEXT, desired TEXT, row_json TEXT NOT NULL);
         CREATE TABLE cards (project TEXT NOT NULL, key TEXT NOT NULL, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
         CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )
    .expect("create projection tables");
}

fn find_item<'a>(items: &'a Value, id: &str) -> Option<&'a Value> {
    items.as_array()?.iter().find(|item| item["id"] == id)
}

fn has_item(items: &Value, id: &str) -> bool {
    find_item(items, id).is_some()
}

impl AttachFixture {
    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.request(Method::GET, path, json!({})).await
    }

    async fn patch_attach_settings(&self, attach: Value) {
        let (st, body) = self
            .request(
                Method::PATCH,
                "/api/settings",
                json!({ "af": { "attach": attach } }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
    }

    fn af_calls_logged(&self) -> usize {
        fs::read_to_string(self.data_dir.join("af-calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .count()
    }

    fn db_inbox_rows(&self) -> usize {
        self.open_db()
            .list_inbox(None, None, 10_000)
            .expect("list inbox rows")
            .len()
    }
}

async fn start_stall_fixture(
    tag: &str,
    class_b_off: Option<bool>,
) -> (AttachFixture, String, String) {
    let clock = Arc::new(AtomicU64::new(10_000_000));
    let fx = AttachFixture::start_with(
        tag,
        HostMode::Normal,
        Some(clocked_manual_attach_config(clock, class_b_off)),
        "exit 0",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "50");
    fx.patch_attach_settings(json!({ "fastExitThresholdMs": 0 }))
        .await;
    let card = format!("card:{tag}");
    let run = fx.start_fake_run(
        &card,
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    (fx, run, card)
}

async fn run_turns(attach: &Arc<AfAttachSupervisor>, run: &str, turns: u32) {
    for turn in 1..=turns {
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.to_string()], "turn {turn}");
        wait_until_async("worker turn exits", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
    }
}

async fn drive_to_stall(attach: &Arc<AfAttachSupervisor>, run: &str, card: &str, turns: u32) {
    run_turns(attach, run, turns).await;
    let capped = attach.tick_once().await;
    assert!(capped.attached_runs.is_empty(), "{capped:?}");
    let key = format!("{CONTRACT_PROJECT}:{card}");
    assert!(
        capped
            .skipped
            .iter()
            .any(|(k, r)| *k == key && r == "stalled"),
        "{capped:?}"
    );
}

#[tokio::test]
async fn contract_s1_af_state_carries_attach() {
    let mut fx = AttachFixture::start_with(
        "s1",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let run = fx.start_fake_run(
        "card:s1noscope",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    fx.af.knob("next_refusal", "no_scope");
    let attach = fx.server().af_attach().expect("attach supervisor");
    let first = attach.tick_once().await;
    assert_eq!(
        first.refused_runs,
        vec![(run.clone(), "no_scope".to_string())]
    );

    let (st, state) = fx.get("/api/af/state").await;
    assert_eq!(st, StatusCode::OK, "{state}");
    let att = state["attach"].as_object().expect("attach is an object");
    for camel in [
        "hostId",
        "activeRuns",
        "noScopeRuns",
        "selfRefusals",
        "runs",
    ] {
        assert!(!att.contains_key(camel), "{camel} leaked: {state}");
    }
    assert_eq!(att["running"], true);
    assert_eq!(att["host_id"], FAKE_HOST_ID);
    assert!(att["reason"].is_null(), "{state}");
    assert_eq!(att["active_runs"], json!([]));
    assert_eq!(
        att["blocked"],
        json!([{
            "project": CONTRACT_PROJECT,
            "card": "card:s1noscope",
            "run": run,
            "code": "no_scope",
            "until": null,
            "count": null,
            "inbox_id": null,
        }])
    );
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s2_snapshot_af_attach_matches_state() {
    let mut fx = AttachFixture::start_with(
        "s2",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    fx.start_fake_run(
        "card:s2noscope",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    fx.af.knob("next_refusal", "no_scope");
    let attach = fx.server().af_attach().expect("attach supervisor");
    attach.tick_once().await;

    wait_until_async("projector initializes projection.db", || {
        fx.data_dir.join("projection.db").is_file()
    })
    .await;
    let (st, snap) = fx.get("/api/snapshot").await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    let (_, state) = fx.get("/api/af/state").await;
    assert!(snap["af"]["attach"].is_object(), "{snap}");
    assert_eq!(snap["af"]["attach"], state["attach"]);
    assert_eq!(snap["af"]["attach"]["blocked"][0]["code"], "no_scope");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s3_attach_absent_loop_reports_not_started() {
    let mut fx = AttachFixture::start_with(
        "s3",
        HostMode::BootHold,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    assert!(fx.server().af_attach().is_none());
    let expected = json!({
        "running": false,
        "host_id": null,
        "reason": "not_started",
        "active_runs": [],
        "blocked": [],
    });
    let (st, snap_before) = fx.get("/api/snapshot").await;
    assert_eq!(st, StatusCode::OK, "{snap_before}");
    assert!(
        snap_before
            .as_object()
            .is_some_and(|o| !o.contains_key("af")),
        "no projection db means no af: {snap_before}"
    );
    let (st, state) = fx.get("/api/af/state").await;
    assert_eq!(st, StatusCode::OK, "{state}");
    assert_eq!(state["attach"], expected);

    write_projection_db(&fx.data_dir);
    let (st, snap) = fx.get("/api/snapshot").await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(snap["af"]["attach"], expected);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s4_backoff_inbox_item_is_computed() {
    let clock = Arc::new(AtomicU64::new(1_000_000));
    let mut fx = AttachFixture::start_with(
        "s4",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        "printf 'provider auth expired\\n' >&2\nexit 1",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "10");
    let card = "card:s4fast";
    let run = fx.start_fake_run(
        card,
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let attach = fx.server().af_attach().expect("attach supervisor");
    let rows_before = fx.db_inbox_rows();
    let (_, counts_before) = fx.get("/api/inbox/counts").await;

    for attempt in 0..3u64 {
        clock.store(1_000_000 + attempt * 1_000, Ordering::SeqCst);
        let rep = attach.tick_once().await;
        assert_eq!(rep.attached_runs, vec![run.clone()], "attempt {attempt}");
        wait_until_async("fast-exit worker finishes", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
    }

    let id = af_inbox_id(card, "attach_failed");
    let (st, list) = fx.get("/api/inbox").await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let item = find_item(&list, &id).expect("attach_failed item listed");
    assert_eq!(item["kind"], "attach_failed");
    assert_eq!(item["status"], "open");
    assert_eq!(item["priority"], "high");
    assert_eq!(item["notify"], "failure");
    assert_eq!(item["attempts"], 3);
    assert_eq!(item["projectId"], CONTRACT_PROJECT);
    assert_eq!(item["createdAt"], rfc3339_ms(1_000_000));
    assert_eq!(item["updatedAt"], rfc3339_ms(1_002_000));
    let af = &item["resolution"]["af"];
    assert_eq!(af["project"], CONTRACT_PROJECT);
    assert_eq!(af["cardKey"], card);
    assert_eq!(af["run"], run.as_str());
    assert_eq!(af["exitCode"], 1);
    assert_eq!(af["backoffUntil"], rfc3339_ms(1_302_000));
    assert!(
        af["stderrTail"]
            .as_str()
            .is_some_and(|s| s.contains("provider auth expired")),
        "{item}"
    );

    let (st, one) = fx.get(&format!("/api/inbox/{id}")).await;
    assert_eq!(st, StatusCode::OK, "{one}");
    assert_eq!(one["id"], id.as_str());

    let (_, counts) = fx.get("/api/inbox/counts").await;
    assert_eq!(
        counts["open"].as_i64(),
        counts_before["open"].as_i64().map(|n| n + 1)
    );
    assert_eq!(
        counts["total"].as_i64(),
        counts_before["total"].as_i64().map(|n| n + 1)
    );
    assert_eq!(counts["needsYou"], counts_before["needsYou"]);

    let (_, snap) = fx.get("/api/snapshot").await;
    assert!(has_item(&snap["inbox"], &id), "{snap}");
    assert!(snap["afInboxVersion"]["serverId"].is_string(), "{snap}");
    assert!(
        snap["afInboxVersion"]["revision"]
            .as_u64()
            .is_some_and(|r| r > 0)
    );

    let (_, state) = fx.get("/api/af/state").await;
    assert_eq!(
        state["attach"]["blocked"],
        json!([{
            "project": CONTRACT_PROJECT,
            "card": card,
            "run": run,
            "code": "backed_off",
            "until": rfc3339_ms(1_302_000),
            "count": 3,
            "inbox_id": id,
        }])
    );
    assert_eq!(fx.db_inbox_rows(), rows_before);

    clock.store(1_302_000, Ordering::SeqCst);
    let (_, list) = fx.get("/api/inbox").await;
    assert!(!has_item(&list, &id), "{list}");
    let (st, gone) = fx.get(&format!("/api/inbox/{id}")).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{gone}");
    assert_eq!(gone["error"]["code"], "inbox_item_not_found");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn g49_af_attach_fast_exit_threshold_and_max_exits_mutations_change_backoff() {
    let clock = Arc::new(AtomicU64::new(2_000_000));
    let mut fx = AttachFixture::start_with(
        "g49thresh",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        "exit 1",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "10");
    let attach = fx.server().af_attach().expect("attach supervisor");

    fx.patch_attach_settings(json!({ "fastExitThresholdMs": 5_000, "maxFastExits": 1 }))
        .await;
    let card_backed = "card:g49-thresh-hit";
    let run_backed = fx.start_fake_run(
        card_backed,
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    clock.store(2_000_000, Ordering::SeqCst);
    let rep = attach.tick_once().await;
    assert_eq!(rep.attached_runs, vec![run_backed.clone()]);
    wait_until_async("attempt finishes cleanly", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let (_, state_hit) = fx.get("/api/af/state").await;
    assert!(
        state_hit["attach"]["blocked"]
            .as_array()
            .is_some_and(|arr| arr
                .iter()
                .any(|b| b["card"] == card_backed && b["code"] == "backed_off")),
        "{state_hit}"
    );

    fx.patch_attach_settings(json!({ "fastExitThresholdMs": 0, "maxFastExits": 1 }))
        .await;
    let card_slow = "card:g49-thresh-zero";
    let run_slow = fx.start_fake_run(
        card_slow,
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    clock.store(2_010_000, Ordering::SeqCst);
    let rep2 = attach.tick_once().await;
    assert!(rep2.attached_runs.contains(&run_slow), "{rep2:?}");
    wait_until_async("attempt finishes with threshold=0", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let (_, state_miss) = fx.get("/api/af/state").await;
    assert!(
        !state_miss["attach"]["blocked"]
            .as_array()
            .is_some_and(|arr| arr
                .iter()
                .any(|b| b["card"] == card_slow && b["code"] == "backed_off")),
        "{state_miss}"
    );

    fx.patch_attach_settings(json!({ "fastExitThresholdMs": 10_000, "maxFastExits": 2 }))
        .await;
    let card_max = "card:g49-max-exits";
    let run_max = fx.start_fake_run(
        card_max,
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    clock.store(2_020_000, Ordering::SeqCst);
    let rep_one = attach.tick_once().await;
    assert!(rep_one.attached_runs.contains(&run_max), "{rep_one:?}");
    wait_until_async("first fast exit finishes", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let (_, state_one) = fx.get("/api/af/state").await;
    assert!(
        !state_one["attach"]["blocked"]
            .as_array()
            .is_some_and(|arr| arr
                .iter()
                .any(|b| b["card"] == card_max && b["code"] == "backed_off")),
        "{state_one}"
    );
    clock.store(2_021_000, Ordering::SeqCst);
    let rep_two = attach.tick_once().await;
    assert!(rep_two.attached_runs.contains(&run_max), "{rep_two:?}");
    wait_until_async("second fast exit finishes", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let (_, state_two) = fx.get("/api/af/state").await;
    assert!(
        state_two["attach"]["blocked"]
            .as_array()
            .is_some_and(|arr| arr
                .iter()
                .any(|b| b["card"] == card_max && b["code"] == "backed_off")),
        "{state_two}"
    );

    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s5_stalled_inbox_item_is_computed() {
    let (mut fx, run, card) = start_stall_fixture("s5", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    let rows_before = fx.db_inbox_rows();
    let (_, counts_before) = fx.get("/api/inbox/counts").await;
    drive_to_stall(&attach, &run, &card, 5).await;
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 5);

    let id = af_inbox_id(&card, "attach_stalled");
    let (_, list) = fx.get("/api/inbox").await;
    let item = find_item(&list, &id).expect("attach_stalled item listed");
    assert_eq!(item["kind"], "attach_stalled");
    assert_eq!(item["status"], "open");
    assert_eq!(item["priority"], "high");
    assert_eq!(item["notify"], "needs_you");
    assert_eq!(item["attempts"], 5);
    assert_eq!(item["createdAt"], rfc3339_ms(10_000_000));
    assert_eq!(item["updatedAt"], item["createdAt"]);
    assert_eq!(
        item["resolution"]["af"],
        json!({
            "project": CONTRACT_PROJECT,
            "cardKey": card,
            "run": run,
            "attempt": { "task": "t1", "n": 1 },
            "waitingKind": null,
            "cardState": "IDLE",
            "turns": 5,
        })
    );
    let (st, _) = fx.get(&format!("/api/inbox/{id}")).await;
    assert_eq!(st, StatusCode::OK);
    let (_, counts) = fx.get("/api/inbox/counts").await;
    assert_eq!(
        counts["needsYou"].as_i64(),
        counts_before["needsYou"].as_i64().map(|n| n + 1)
    );
    assert_eq!(
        counts["open"].as_i64(),
        counts_before["open"].as_i64().map(|n| n + 1)
    );
    let (_, snap) = fx.get("/api/snapshot").await;
    assert!(has_item(&snap["inbox"], &id), "{snap}");
    let (_, state) = fx.get("/api/af/state").await;
    assert_eq!(
        state["attach"]["blocked"],
        json!([{
            "project": CONTRACT_PROJECT,
            "card": card,
            "run": run,
            "code": "stalled",
            "until": null,
            "count": 5,
            "inbox_id": id,
        }])
    );
    assert_eq!(fx.db_inbox_rows(), rows_before);
    fx.shutdown_server().await;

    let (mut fx_off, run_off, card_off) = start_stall_fixture("s5off", Some(true)).await;
    let attach_off = fx_off.server().af_attach().expect("attach supervisor");
    run_turns(&attach_off, &run_off, 6).await;
    assert_eq!(fx_off.af.calls_of(("scope", "exec")).len(), 6);
    let (_, list_off) = fx_off.get("/api/inbox").await;
    assert!(
        !has_item(&list_off, &af_inbox_id(&card_off, "attach_stalled")),
        "{list_off}"
    );
    let (_, state_off) = fx_off.get("/api/af/state").await;
    assert_eq!(state_off["attach"]["blocked"], json!([]));
    fx_off.shutdown_server().await;
}

#[tokio::test]
async fn contract_s6_attach_inbox_survives_db_wipe() {
    let (mut fx, run, card) = start_stall_fixture("s6", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");
    assert!(fx.open_db().get_inbox_item(&id).is_err());

    for db_file in ["agentflow.db", "agentflow.db-wal", "agentflow.db-shm"] {
        let _ = fs::remove_file(fx.data_dir.join(db_file));
    }
    let (st, item) = fx.get(&format!("/api/inbox/{id}")).await;
    assert_eq!(st, StatusCode::OK, "{item}");
    assert_eq!(item["kind"], "attach_stalled");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s7_attach_retry_clears_stall_without_af() {
    let (mut fx, run, card) = start_stall_fixture("s7", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");
    let (_, before) = fx.get("/api/inbox").await;
    assert!(has_item(&before, &id), "{before}");

    fx.af.knob("status_hold", "");
    let calls_before = fx.af_calls_logged();
    let (st, body) = fx
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": card }),
        )
        .await;
    assert_eq!(fx.af_calls_logged(), calls_before);
    fs::remove_file(fx.af.state.join("status_hold")).expect("release af status");
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "ok": true, "cleared": ["stalled"] }));
    let (_, after) = fx.get("/api/inbox").await;
    assert!(!has_item(&after, &id), "{after}");

    wait_until_async("retry wakes the attach loop", || {
        fx.af.calls_of(("scope", "exec")).len() == 6
    })
    .await;
    wait_until_async("woken turn exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;

    let (st, again) = fx
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": card }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{again}");
    assert_eq!(again, json!({ "ok": true, "cleared": [] }));
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s8_stall_clears_on_progress() {
    let (mut fx, run, card) = start_stall_fixture("s8", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");
    let (_, before) = fx.get("/api/inbox").await;
    assert!(has_item(&before, &id), "{before}");

    fs::write(fx.af.state.join("runs").join(&run).join("attempt_n"), "2")
        .expect("advance attempt_n");
    let resumed = attach.tick_once().await;
    assert_eq!(resumed.attached_runs, vec![run.clone()]);
    wait_until_async("resumed turn exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    let (_, after) = fx.get("/api/inbox").await;
    assert!(!has_item(&after, &id), "{after}");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s9_af_inbox_mutations_are_guarded() {
    let mut fx = AttachFixture::start_with(
        "s9",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    insert_db_inbox_item(&fx.data_dir, "db-item-s9");
    let af_id = af_inbox_id("card:s9", "attach_stalled");

    for action in ["resolve", "retry"] {
        let (st, body) = fx
            .request(
                Method::POST,
                &format!("/api/inbox/{af_id}/{action}"),
                json!({}),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{action}: {body}");
        assert_eq!(body["error"]["code"], "af_inbox_read_only");
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("/api/af/attach/retry")),
            "{body}"
        );
    }

    let (st, dismissed) = fx
        .request(
            Method::POST,
            "/api/inbox/dismiss",
            json!({ "ids": [af_id, "db-item-s9"] }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{dismissed}");
    assert_eq!(dismissed["skippedAfIds"], json!([af_id]));
    assert_eq!(dismissed["updated"], 1);
    assert_eq!(
        fx.open_db()
            .get_inbox_item("db-item-s9")
            .expect("db item")
            .status,
        "dismissed"
    );

    let (st, restored) = fx
        .request(
            Method::POST,
            "/api/inbox/restore",
            json!({ "ids": [af_id, "db-item-s9"] }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    assert_eq!(restored["skippedAfIds"], json!([af_id]));
    assert_eq!(restored["updated"], 1);
    assert_eq!(
        fx.open_db()
            .get_inbox_item("db-item-s9")
            .expect("db item")
            .status,
        "open"
    );
    assert!(fx.open_db().get_inbox_item(&af_id).is_err());
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s10_attach_retry_blocked_in_boot_hold() {
    let mut held = AttachFixture::start_with(
        "s10bh",
        HostMode::BootHold,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let (st, body) = held
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": "card:s10" }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "host_boot_hold");
    held.shutdown_server().await;

    let mut no_loop =
        AttachFixture::start_with("s10n", HostMode::Normal, None, "exit 0", "exit 0").await;
    let (st, body) = no_loop
        .request(Method::POST, "/api/af/attach/retry", json!({ "card": "x" }))
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    let (st, body) = no_loop
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": "card:s10" }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "attach_loop_not_running");
    no_loop.shutdown_server().await;
}

type ContractWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect_contract_ws(fx: &AttachFixture) -> ContractWs {
    let (st, ticket) = fx
        .request(Method::POST, "/api/auth/ws-ticket", json!({}))
        .await;
    assert_eq!(st, StatusCode::OK, "{ticket}");
    let ticket = ticket["ticket"].as_str().expect("ticket");
    let url = format!("ws://127.0.0.1:{}/ws?ticket={ticket}", fx.server().port());
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("ws connect");
    ws
}

async fn next_inbox_frame(ws: &mut ContractWs, want: impl Fn(&Value) -> bool) -> Value {
    use futures_util::StreamExt;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for inbox frame");
        let msg = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("inbox frame before timeout")
            .expect("ws open")
            .expect("ws message");
        if let tokio_tungstenite::tungstenite::Message::Text(text) = msg {
            let frame: Value = serde_json::from_str(text.as_str()).expect("frame json");
            if frame["type"] == "inbox" && want(&frame) {
                return frame;
            }
        }
    }
}

#[tokio::test]
async fn contract_s11_ws_inbox_frame_on_attach_change() {
    let (mut fx, run, card) = start_stall_fixture("s11", Some(false)).await;
    insert_db_inbox_item(&fx.data_dir, "db-item-s11");
    let mut ws = connect_contract_ws(&fx).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    let id = af_inbox_id(&card, "attach_stalled");

    drive_to_stall(&attach, &run, &card, 5).await;
    let stalled = next_inbox_frame(&mut ws, |f| has_item(&f["items"], &id)).await;
    assert!(has_item(&stalled["items"], "db-item-s11"), "{stalled}");

    let (st, body) = fx
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": card }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let cleared = next_inbox_frame(&mut ws, |f| !has_item(&f["items"], &id)).await;
    assert!(has_item(&cleared["items"], "db-item-s11"), "{cleared}");

    let first = &stalled["afInboxVersion"];
    let second = &cleared["afInboxVersion"];
    assert!(first["serverId"].is_string(), "{stalled}");
    assert_eq!(first["serverId"], second["serverId"]);
    let rev1 = first["revision"].as_u64().expect("revision 1");
    let rev2 = second["revision"].as_u64().expect("revision 2");
    assert!(rev2 > rev1, "{rev1} -> {rev2}");

    let (_, snap) = fx.get("/api/snapshot").await;
    assert_eq!(snap["afInboxVersion"]["serverId"], second["serverId"]);
    assert!(
        snap["afInboxVersion"]["revision"]
            .as_u64()
            .is_some_and(|r| r > rev2),
        "{snap}"
    );
    wait_until_async("woken turn exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s19_lagged_frame_receiver_sends_resync() {
    use futures_util::StreamExt;
    let (mut fx, _run, _card) = start_stall_fixture("s19", Some(false)).await;
    let mut ws = connect_contract_ws(&fx).await;
    let mut next_text = async || -> Value {
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
                .await
                .expect("ws frame before timeout")
                .expect("ws open")
                .expect("ws message");
            if let tokio_tungstenite::tungstenite::Message::Text(text) = msg {
                return serde_json::from_str(text.as_str()).expect("frame json");
            }
        }
    };
    let hello = next_text().await;
    assert_eq!(hello["type"], "hello", "{hello}");

    let flood = 200u64;
    for n in 0..flood {
        fx.server()
            .publish_frame(json!({ "type": "flood", "n": n }));
    }

    let mut resync = None;
    let mut delivered = 0u64;
    loop {
        let frame = next_text().await;
        if frame["type"] == "resync" {
            resync.get_or_insert(frame);
        } else if frame["type"] == "flood" {
            delivered += 1;
            if frame["n"] == flood - 1 {
                break;
            }
        }
    }
    assert!(delivered < flood, "{delivered}");
    let resync = resync.expect("resync frame after lag");
    assert_eq!(resync["reason"], "too_far_behind", "{resync}");
    assert!(resync["seq"].is_i64(), "{resync}");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s12_stall_cap_reads_host_setting() {
    let (mut fx, run, card) = start_stall_fixture("s12", Some(false)).await;
    fx.patch_attach_settings(json!({ "maxStalledTurns": 2 }))
        .await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 2).await;
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 2);
    let (_, state) = fx.get("/api/af/state").await;
    assert_eq!(state["attach"]["blocked"][0]["code"], "stalled");
    assert_eq!(state["attach"]["blocked"][0]["count"], 2);

    fx.patch_attach_settings(json!({ "maxStalledTurns": 0 }))
        .await;
    run_turns(&attach, &run, 6).await;
    assert_eq!(fx.af.calls_of(("scope", "exec")).len(), 8);
    fx.shutdown_server().await;
}

async fn tick_until_attached(attach: &Arc<AfAttachSupervisor>, run: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rep = attach.tick_once().await;
        if rep.attached_runs.iter().any(|r| r == run) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out attaching {run}: {rep:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    wait_until_async("attached turn exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
}

#[tokio::test]
async fn contract_s13_attach_hidden_while_card_is_working() {
    let (mut fx, run, card) = start_stall_fixture("s13", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");
    let (_, state) = fx.get("/api/af/state").await;
    assert_eq!(state["attach"]["blocked"][0]["code"], "stalled", "{state}");

    let lock = fx.af.state.join("runs").join(&run).join("lock");
    fs::create_dir(&lock).expect("resume the card from a terminal");
    attach.tick_once().await;
    let (_, state) = fx.get("/api/af/state").await;
    assert_eq!(state["attach"]["blocked"], json!([]), "{state}");
    let (_, list) = fx.get("/api/inbox").await;
    assert!(!has_item(&list, &id), "{list}");

    fs::remove_dir(&lock).expect("terminal turn ends");
    attach.tick_once().await;
    let (_, list) = fx.get("/api/inbox").await;
    assert!(has_item(&list, &id), "{list}");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s14_attach_hidden_when_card_moves_to_another_host() {
    let (mut fx, stalled_run, stalled_card) = start_stall_fixture("s14b", Some(false)).await;
    let no_scope_run = fx.start_fake_run(
        "card:s14a",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    fx.af.knob("next_refusal", "no_scope");
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &stalled_run, &stalled_card, 5).await;
    let (_, state) = fx.get("/api/af/state").await;
    let codes: Vec<&str> = state["attach"]["blocked"]
        .as_array()
        .expect("blocked")
        .iter()
        .filter_map(|b| b["code"].as_str())
        .collect();
    assert_eq!(codes, vec!["no_scope", "stalled"], "{state}");

    for run in [&no_scope_run, &stalled_run] {
        fs::write(
            fx.af.state.join("runs").join(run).join("host"),
            "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
        )
        .expect("move card to another host");
    }
    attach.tick_once().await;
    let (_, state) = fx.get("/api/af/state").await;
    assert_eq!(state["attach"]["blocked"], json!([]), "{state}");
    let (_, list) = fx.get("/api/inbox").await;
    assert!(
        !has_item(&list, &af_inbox_id(&stalled_card, "attach_stalled")),
        "{list}"
    );
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s15_attach_hidden_when_card_points_to_another_run() {
    let (mut fx, run, card) = start_stall_fixture("s15", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");
    let (_, list) = fx.get("/api/inbox").await;
    assert!(has_item(&list, &id), "{list}");

    let next_run = "0190a1b2-c3d4-7e5f-8a9b-0000000000ff";
    let runs = fx.af.state.join("runs");
    fs::rename(runs.join(&run), runs.join(next_run)).expect("card moves to a new run");
    tick_until_attached(&attach, next_run).await;
    let (_, state) = fx.get("/api/af/state").await;
    assert!(
        state["attach"]["blocked"]
            .as_array()
            .expect("blocked")
            .iter()
            .all(|b| b["run"] != run.as_str()),
        "{state}"
    );
    let (_, list) = fx.get("/api/inbox").await;
    assert!(!has_item(&list, &id), "{list}");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s16_inbox_list_filters_computed_items_by_status_and_project() {
    let (mut fx, run, card) = start_stall_fixture("s16", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");

    for (query, expected) in [
        ("", true),
        ("?status=open", true),
        ("?status=dismissed", false),
        ("?status=resolved", false),
        ("?projectId=fake", true),
        ("?projectId=other-project", false),
        ("?status=open&projectId=fake", true),
        ("?status=dismissed&projectId=fake", false),
    ] {
        let (st, list) = fx.get(&format!("/api/inbox{query}")).await;
        assert_eq!(st, StatusCode::OK, "{query}: {list}");
        assert_eq!(has_item(&list, &id), expected, "{query}: {list}");
    }
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s17_attach_retry_clears_an_active_backoff_only() {
    let clock = Arc::new(AtomicU64::new(1_000_000));
    let mut fx = AttachFixture::start_with(
        "s17",
        HostMode::Normal,
        Some(clocked_manual_attach_config(
            Arc::clone(&clock),
            Some(false),
        )),
        "printf 'provider auth expired\\n' >&2\nexit 1",
        "exit 0",
    )
    .await;
    fx.af.knob("turns_to_done", "50");
    let card = "card:s17fast";
    let run = fx.start_fake_run(
        card,
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let attach = fx.server().af_attach().expect("attach supervisor");
    let id = af_inbox_id(card, "attach_failed");
    for _ in 0..3 {
        tick_until_attached(&attach, &run).await;
    }
    let (_, list) = fx.get("/api/inbox").await;
    assert!(has_item(&list, &id), "{list}");

    let (st, body) = fx
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": card }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "ok": true, "cleared": ["backoff"] }));
    let (_, list) = fx.get("/api/inbox").await;
    assert!(!has_item(&list, &id), "{list}");
    wait_until_async("retry wakes the loop past the backoff", || {
        fx.af.calls_of(("scope", "exec")).len() == 4
    })
    .await;
    wait_until_async("woken turn exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;

    for _ in 0..2 {
        tick_until_attached(&attach, &run).await;
    }
    let (_, list) = fx.get("/api/inbox").await;
    assert!(has_item(&list, &id), "{list}");
    clock.store(1_000_000 + 300_000, Ordering::SeqCst);
    let (_, list) = fx.get("/api/inbox").await;
    assert!(!has_item(&list, &id), "{list}");
    let (st, expired) = fx
        .request(
            Method::POST,
            "/api/af/attach/retry",
            json!({ "project": CONTRACT_PROJECT, "card": card }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{expired}");
    assert_eq!(expired, json!({ "ok": true, "cleared": [] }));
    wait_until_async("woken turn exits", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    fx.shutdown_server().await;
}

#[tokio::test]
async fn contract_s18_percent_encoded_af_ids_are_guarded_and_readable() {
    let (mut fx, run, card) = start_stall_fixture("s18", Some(false)).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    drive_to_stall(&attach, &run, &card, 5).await;
    let id = af_inbox_id(&card, "attach_stalled");
    let encoded = id.replace(':', "%3A");

    for action in ["resolve", "retry"] {
        let (st, body) = fx
            .request(
                Method::POST,
                &format!("/api/inbox/{encoded}/{action}"),
                json!({}),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{action}: {body}");
        assert_eq!(body["error"]["code"], "af_inbox_read_only");
    }
    let (st, item) = fx.get(&format!("/api/inbox/{encoded}")).await;
    assert_eq!(st, StatusCode::OK, "{item}");
    assert_eq!(item["id"], id.as_str());
    fx.shutdown_server().await;
}

#[tokio::test]
async fn room_delegation_card_none_picks_higher_level_member_and_guards_boundaries() {
    let mut fx = AttachFixture::start_with(
        "room-member-pick",
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    let repo = fx.create_git_repo("repo-room-member-pick");
    let (st, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-room-pick",
                "name": "Room Member Pick Repo",
                "path": repo.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    for (bot_id, slug, level) in [
        ("bot-pick-low", "pick-low", 1u8),
        ("bot-pick-high", "pick-high", 2u8),
        ("bot-pick-outsider", "pick-outsider", 3u8),
    ] {
        let (st, created) = fx
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": bot_id,
                    "slug": slug,
                    "displayName": slug,
                    "role": "coding",
                    "autonomyLevel": level
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, room) = fx
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-member-pick",
                "name": "Member Pick Room",
                "mode": "coordinator",
                "coordinatorBotId": "bot-pick-low",
                "members": ["bot-pick-low", "bot-pick-high"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    let port = fx.server().port();
    let socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect unauth");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .expect("handshake unauth");
    tokio::spawn(conn);
    let unauth_req = Request::builder()
        .method(Method::POST)
        .uri("/api/bots/rooms/room-member-pick/delegate-af")
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(
            json!({
                "projectId": "proj-room-pick",
                "task": "Unauthenticated room pick",
                "provider": "claude",
                "botId": "bot-pick-high"
            })
            .to_string(),
        )))
        .expect("build unauth request");
    let unauth_resp = sender
        .send_request(unauth_req)
        .await
        .expect("send unauth request");
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);
    assert!(fx.af.calls_of(("start", "")).is_empty());

    let (st, default_low) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-member-pick/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-pick-low",
                json!({
                    "projectId": "proj-room-pick",
                    "task": "Default first member task",
                    "provider": "claude"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{default_low}");
    assert_eq!(default_low["delegated"], true, "{default_low}");
    let run_default = default_low["afRunId"]
        .as_str()
        .expect("default run id")
        .to_string();

    let (st, pick_high) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-member-pick/delegate-af",
            approved_delegation_body!(
                fx,
                "bot-pick-high",
                json!({
                    "projectId": "proj-room-pick",
                    "task": "Higher-level member task",
                    "provider": "claude",
                    "botId": "bot-pick-high"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pick_high}");
    assert_eq!(pick_high["delegated"], true, "{pick_high}");
    let run_high = pick_high["afRunId"]
        .as_str()
        .expect("high run id")
        .to_string();

    let (st_outsider, pick_outsider) = fx
        .request(
            Method::POST,
            "/api/bots/rooms/room-member-pick/delegate-af",
            json!({
                "projectId": "proj-room-pick",
                "task": "Non-member outsider task",
                "provider": "claude",
                "botId": "bot-pick-outsider"
            }),
        )
        .await;
    assert_eq!(st_outsider, StatusCode::FORBIDDEN, "{pick_outsider}");
    assert_eq!(pick_outsider["error"]["code"], "bot_not_room_member");

    let card_options = json!([{
        "optionId": "opt-sibling",
        "actionKind": "start_coding_new_branch",
        "label": "Start coding",
        "params": {
            "projectId": "proj-room-pick",
            "branchName": "feat/card-sibling",
            "task": "Card authored by low member",
            "provider": "claude",
            "botId": "bot-pick-high"
        }
    }])
    .to_string();
    let card = fx
        .open_db()
        .create_p4_room_action_proposal_card(
            "room-member-pick",
            None,
            Some("bot-pick-low"),
            &RoomActionProposalInsert {
                reason: "Low-autonomy member proposal".to_string(),
                prompt: Some("Card authored by low member".to_string()),
                options_json: card_options,
                evidence_json: None,
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create low member card");
    let card_id = card["cardId"].as_str().expect("card id").to_string();
    let (st, card_commit) = fx
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-member-pick/cards/{card_id}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "optionId": "opt-sibling",
                "params": {
                    "botId": "bot-pick-high"
                }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{card_commit}");
    assert_eq!(card_commit["execution"]["delegated"], true, "{card_commit}");
    let run_card = card_commit["execution"]["afRunId"]
        .as_str()
        .expect("card run id")
        .to_string();

    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 3, "{starts:?}");
    assert!(
        !starts[0].argv.iter().any(|a| a == "--exec-arg"),
        "default L1 member must pass no --exec-arg: {:?}",
        starts[0].argv
    );
    assert!(
        starts[1]
            .argv
            .windows(4)
            .any(|w| w == ["--exec-arg", "--permission-mode", "--exec-arg", "auto"]),
        "requested L2 room member must pass WorkspaceAuto exec_args: {:?}",
        starts[1].argv
    );
    assert!(
        !starts[2].argv.iter().any(|a| a == "--exec-arg"),
        "card commit authored by L1 member must ignore sibling L2 botId: {:?}",
        starts[2].argv
    );

    assert_eq!(fx.af.board_run(&run_default)["exec_args"], json!([]));
    assert_eq!(
        fx.af.board_run(&run_high)["exec_args"],
        json!(["--permission-mode", "auto"])
    );
    assert_eq!(fx.af.board_run(&run_card)["exec_args"], json!([]));

    fx.shutdown_server().await;
}

#[tokio::test]
async fn attach_suppressed_by_estop_and_kill_switch() {
    let mut cfg = manual_attach_config();
    cfg.poll_interval = Duration::from_secs(60);
    let root_marker = temp_root("t15-live-worker");
    fs::create_dir_all(&root_marker).expect("create marker");
    let worker_go = root_marker.join("go");
    let live_script = format!(
        "while [ ! -f '{}' ]; do sleep 0.05; done",
        worker_go.display()
    );

    let mut fx =
        AttachFixture::start_with("t15", HostMode::Normal, Some(cfg), &live_script, "exit 0").await;
    let repo = fx.create_git_repo("repo-t15");
    let supervisor = fx.server().af_attach().expect("supervisor");

    let run_live = fx.start_fake_run(
        "bot:already_live",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let attach_live = supervisor.tick_once().await;
    assert_eq!(attach_live.attached_runs, vec![run_live.clone()]);

    let board_raw = fx.af.run(&["status", "--all", "--board", "--json"]);
    assert_eq!(board_raw.status.code(), Some(0));
    let board_json: Value = serde_json::from_slice(&board_raw.stdout).expect("board json");
    let board_proj = &board_json["projects"][0];
    let proj_id = board_proj["id"].as_str().unwrap_or("proj-t15").to_string();
    let proj_path = board_proj["path"]
        .as_str()
        .map(ToString::to_string)
        .unwrap_or_else(|| repo.display().to_string());
    let (st, created_proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": proj_id,
                "name": "T15 Repo",
                "path": proj_path,
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_proj}");
    let (st, factory_en) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            json!({ "factory": { "enabled": true } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{factory_en}");

    let (st, estop_on) = fx
        .request(Method::POST, "/api/bots/estop", json!({ "active": true }))
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_on}");

    let run_bot = fx.start_fake_run(
        "bot:b1",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let run_room = fx.start_fake_run(
        "room:r1_card_c1",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let run_issue = fx.start_fake_run("issue:42", Some(FAKE_HOST_ID), "codex", &["-a", "never"]);
    let run_human = fx.start_fake_run("human:u1", Some(FAKE_HOST_ID), "codex", &["-a", "never"]);

    let tick1 = supervisor.tick_once().await;
    assert!(tick1.attached_runs.contains(&run_issue), "{tick1:?}");
    assert!(tick1.attached_runs.contains(&run_human), "{tick1:?}");
    assert!(!tick1.attached_runs.contains(&run_bot), "{tick1:?}");
    assert!(!tick1.attached_runs.contains(&run_room), "{tick1:?}");
    assert_eq!(
        tick1
            .skipped
            .iter()
            .filter(|(_, reason)| reason == "suppressed_estop")
            .count(),
        2,
        "{tick1:?}"
    );
    assert_eq!(
        supervisor.term_signals_sent(),
        0,
        "must not terminate live worker"
    );

    let (st, estop_off) = fx
        .request(Method::POST, "/api/bots/estop", json!({ "active": false }))
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_off}");
    let (st, proj_kill_on) = fx
        .request(
            Method::POST,
            &format!("/api/projects/{proj_id}/kill-switch"),
            json!({ "active": true }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_kill_on}");
    let run_issue_proj =
        fx.start_fake_run("issue:43", Some(FAKE_HOST_ID), "codex", &["-a", "never"]);

    let tick2 = supervisor.tick_once().await;
    assert!(tick2.attached_runs.contains(&run_bot), "{tick2:?}");
    assert!(tick2.attached_runs.contains(&run_room), "{tick2:?}");
    assert!(!tick2.attached_runs.contains(&run_issue_proj), "{tick2:?}");
    assert!(
        tick2
            .skipped
            .iter()
            .any(|(_, reason)| reason == "suppressed_factory_kill_switch"),
        "{tick2:?}"
    );

    let (st, proj_kill_off) = fx
        .request(
            Method::POST,
            &format!("/api/projects/{proj_id}/factory/resume"),
            json!({}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_kill_off}");
    let (st, global_kill_on) = fx
        .request(
            Method::POST,
            "/api/factory/kill-switch",
            json!({ "active": true }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{global_kill_on}");
    let run_issue_global =
        fx.start_fake_run("issue:44", Some(FAKE_HOST_ID), "codex", &["-a", "never"]);

    let tick3 = supervisor.tick_once().await;
    assert!(!tick3.attached_runs.contains(&run_issue_proj), "{tick3:?}");
    assert!(
        !tick3.attached_runs.contains(&run_issue_global),
        "{tick3:?}"
    );
    assert_eq!(
        tick3
            .skipped
            .iter()
            .filter(|(_, reason)| reason == "suppressed_factory_kill_switch")
            .count(),
        2,
        "{tick3:?}"
    );

    let (st, global_state) = fx
        .request(Method::GET, "/api/factory/kill-switch", json!({}))
        .await;
    assert_eq!(st, StatusCode::OK, "{global_state}");
    let expected_rev = global_state["revision"].as_u64().expect("global revision");
    let (st, global_kill_off) = fx
        .request(
            Method::POST,
            "/api/factory/kill-switch",
            json!({ "active": false, "expectedRevision": expected_rev }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{global_kill_off}");

    let tick4 = supervisor.tick_once().await;
    assert!(tick4.attached_runs.contains(&run_issue_proj), "{tick4:?}");
    assert!(tick4.attached_runs.contains(&run_issue_global), "{tick4:?}");

    fs::write(&worker_go, "").expect("release live worker");
    fx.shutdown_server().await;
    let _ = fs::remove_dir_all(&root_marker);
}

#[tokio::test]
async fn person_started_runs_attach_at_once_whatever_else_is_running_or_unreadable() {
    const HOLD_UNTIL_GO: &str = "while [ ! -f go ]; do sleep 0.02; done; rm -f go";
    let mut fx = AttachFixture::start_with(
        "no-attach-cap",
        HostMode::Normal,
        Some(manual_attach_config()),
        HOLD_UNTIL_GO,
        HOLD_UNTIL_GO,
    )
    .await;
    fx.af.knob("turns_to_done", "100");
    fx.af.knob("unreadable_project", "broken");
    let attach = fx.server().af_attach().expect("attach supervisor");
    let start = |card: String, provider: &str| {
        let args: &[&str] = match provider {
            "codex" => &["-a", "never", "-s", "workspace-write"],
            _ => &["--permission-mode", "auto"],
        };
        fx.start_fake_run(&card, Some(FAKE_HOST_ID), provider, args)
    };
    let set_waiting = |run: &str, kind: &str| {
        fs::write(
            fx.af.state.join("runs").join(run).join("waiting_kind"),
            kind,
        )
        .expect("write waiting kind");
    };
    let mut runs: Vec<String> = (1..=7)
        .map(|n| start(format!("card:same-{n}"), "claude"))
        .collect();
    runs.extend((1..=2).map(|n| start(format!("card:other-{n}"), "codex")));
    for run in &runs {
        tick_attach_running(&attach, run).await;
    }
    assert_eq!(attach.attach_status().active_runs.len(), 9);

    let asked = runs.first().expect("first run");
    set_waiting(asked, "human");
    fs::write(fx.af.worktree(asked).join("go"), "").expect("end the worker");
    wait_until_async("the asking worker exits", || {
        !attach.attach_status().active_runs.contains(asked)
    })
    .await;
    assert!(attach.tick_once().await.attached_runs.is_empty());
    start("card:tenth".to_string(), "claude");
    assert_eq!(attach.tick_once().await.attached_runs.len(), 1);

    set_waiting(asked, "");
    tick_attach_running(&attach, asked).await;
    assert_eq!(attach.attach_status().active_runs.len(), 10);
    let (st, state) = fx.request(Method::GET, "/api/af/state", Value::Null).await;
    assert_eq!(st, StatusCode::OK, "{state}");
    assert_eq!(state["attach"]["blocked"], json!([]));
    fx.shutdown_server().await;
}

async fn tick_attach_running(attach: &Arc<AfAttachSupervisor>, run: &String) {
    if attach.attach_status().active_runs.contains(run) {
        return;
    }
    let report = attach.tick_once().await;
    assert!(
        attach.attach_status().active_runs.contains(run),
        "{run} was not attached: {report:?}"
    );
}

impl AttachFixture {
    async fn start_card(&self, card: &str, provider: &str) {
        self.start_card_with(card, provider, json!({})).await;
    }

    async fn start_card_with(&self, card: &str, provider: &str, extra: Value) {
        let mut body = json!({
            "project": self.af.state.display().to_string(),
            "card": card,
            "task": format!("work on {card}"),
            "provider": provider,
            "effort": "high",
            "human": false,
        });
        for (key, value) in extra.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        self.request(Method::POST, "/api/af/start", body).await;
    }

    fn queued(&self) -> usize {
        fs::read_dir(self.af.state.join("queue")).map_or(0, |entries| entries.flatten().count())
    }

    fn queued_request(&self, origin: &str) -> PathBuf {
        fs::read_dir(self.af.state.join("queue"))
            .expect("queue")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| fs::read_to_string(path.join("origin")).is_ok_and(|found| found == origin))
            .expect("queued request of the origin")
    }

    fn runs_by_origin(&self) -> Vec<(String, String)> {
        let mut runs: Vec<String> = fs::read_dir(self.af.state.join("runs"))
            .expect("runs")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        runs.sort();
        runs.into_iter()
            .map(|run| (self.af.run_file(&run, "origin"), run))
            .collect()
    }

    fn origins(&self) -> Vec<String> {
        self.runs_by_origin()
            .into_iter()
            .map(|(origin, _)| origin)
            .collect()
    }

    fn end_run(&self, origin: &str) {
        let (_, run) = self
            .runs_by_origin()
            .into_iter()
            .find(|(found, _)| found == origin)
            .expect("run of the origin");
        fs::write(self.af.state.join("runs").join(run).join("desired"), "done")
            .expect("end the run");
    }

    fn start_calls(&self, origin: &str) -> Vec<Vec<String>> {
        self.af
            .calls_of(("start", ""))
            .into_iter()
            .filter(|call| call.flag("--origin") == Some(origin))
            .map(|call| {
                let mut target = Vec::new();
                let mut rest = Vec::new();
                let mut args = call.argv.into_iter();
                while let Some(arg) = args.next() {
                    if matches!(arg.as_str(), "--request-id" | "--origin" | "--host") {
                        target.push(format!("{arg} {}", args.next().unwrap_or_default()));
                    } else {
                        rest.push(arg);
                    }
                }
                target.sort();
                target.into_iter().chain(rest).collect()
            })
            .collect()
    }

    async fn tick_until_origin_runs(&self, origin: &str) {
        let attach = self.server().af_attach().expect("attach supervisor");
        let deadline = Instant::now() + WAIT_LIMIT;
        while !self.origins().iter().any(|found| found == origin) {
            assert!(Instant::now() < deadline, "{origin} was not started");
            attach.tick_once().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn tick_until_start_is_called_again(&self, origin: &str) {
        let attach = self.server().af_attach().expect("attach supervisor");
        let seen = self.start_calls(origin).len();
        let deadline = Instant::now() + WAIT_LIMIT;
        while self.start_calls(origin).len() <= seen {
            assert!(Instant::now() < deadline, "{origin} was not called again");
            attach.tick_once().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn tick_and_settle(&self) {
        let attach = self.server().af_attach().expect("attach supervisor");
        for _ in 0..3 {
            attach.tick_once().await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

async fn full_fixture(tag: &str) -> AttachFixture {
    let fx = AttachFixture::start_with(
        tag,
        HostMode::Normal,
        Some(manual_attach_config()),
        "exit 0",
        "exit 0",
    )
    .await;
    init_git_repo_with_fixed_commit(&fx.af.state);
    fx.af.knob("turns_to_done", "1000");
    fx.af.knob("max_live_runs", "2");
    for card in ["first", "second"] {
        fx.start_card(card, "claude").await;
    }
    assert_eq!(fx.origins(), ["card:first", "card:second"]);
    fx
}

#[tokio::test]
async fn queued_start_runs_in_order_with_its_own_choices_when_a_slot_frees() {
    let mut fx = full_fixture("queue-order").await;
    fx.start_card("third", "codex").await;
    fx.start_card_with("fourth", "claude", json!({"model": "claude-fable-5-2"}))
        .await;
    let unseen = fx.af.run(&[
        "start",
        "--request-id",
        "0190a1b2-c3d4-4e5f-8a9b-0000000000aa",
        "--origin",
        "card:fifth",
        "--host",
        FAKE_HOST_ID,
        "--provider",
        "never-seen-provider",
        "--model",
        "worker=local-model",
        "work on fifth",
    ]);
    assert_eq!(unseen.status.code(), Some(2), "{unseen:?}");
    fx.tick_and_settle().await;
    assert_eq!(fx.origins(), ["card:first", "card:second"]);

    assert_eq!(fx.queued(), 3);

    let mut expected = vec!["card:first".to_string(), "card:second".to_string()];
    for (ended, next, provider) in [
        ("card:first", "card:third", "codex"),
        ("card:second", "card:fourth", "claude"),
        ("card:third", "card:fifth", "never-seen-provider"),
    ] {
        fx.end_run(ended);
        fx.tick_until_origin_runs(next).await;
        fx.tick_and_settle().await;
        expected.push(next.to_string());
        assert_eq!(fx.origins(), expected);
        let calls = fx.start_calls(next);
        assert!(calls.len() > 1, "{calls:?}");
        assert!(calls.iter().all(|call| *call == calls[0]), "{calls:?}");
        assert_eq!(
            calls[0].contains(&"worker=claude:claude-fable-5-2".to_string()),
            next == "card:fourth"
        );
        let (_, run) = fx.runs_by_origin().pop().expect("last run");
        assert_eq!(fx.af.run_file(&run, "provider"), provider);
    }
    fx.shutdown_server().await;
}

#[tokio::test]
async fn queued_start_survives_a_restart_and_a_wiped_server_db() {
    let mut fx = full_fixture("queue-wipe").await;
    fx.start_card("third", "claude").await;
    fx.shutdown_server().await;
    for db_file in ["agentflow.db", "agentflow.db-wal", "agentflow.db-shm"] {
        let _ = fs::remove_file(fx.data_dir.join(db_file));
    }
    fx.end_run("card:first");
    fx.restart_server(HostMode::Normal, Some(manual_attach_config()))
        .await;
    fx.tick_until_origin_runs("card:third").await;
    fx.tick_and_settle().await;
    assert_eq!(fx.origins(), ["card:first", "card:second", "card:third"]);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn queued_start_leaves_cancelled_refused_and_foreign_requests_alone_until_that_changes() {
    let mut fx = full_fixture("queue-skip").await;
    for card in [
        "cancelled",
        "refused",
        "elsewhere",
        "factory",
        "delegation",
        "waiting",
    ] {
        fx.start_card(card, "claude").await;
    }
    assert_eq!(fx.queued(), 6);
    let blocked = [
        ("card:cancelled", "state", "cancelled", Some("queued")),
        ("card:refused", "refused", "dirty_leader", None),
        (
            "card:elsewhere",
            "host",
            "0190a1b2-c3d4-7e5f-8a9b-00000000beef",
            Some(FAKE_HOST_ID),
        ),
    ]
    .map(|(origin, field, value, lifted)| {
        let file = fx.queued_request(origin).join(field);
        fs::write(&file, value).expect("block the request");
        (origin, file, lifted)
    });
    fs::write(fx.queued_request("card:factory").join("origin"), "issue:7")
        .expect("hand the request to the factory");
    fs::write(
        fx.queued_request("card:delegation").join("origin"),
        "bot:step-1",
    )
    .expect("hand the request to a delegation");
    let before = fx.af.calls_of(("start", "")).len();
    fx.end_run("card:first");
    fx.end_run("card:second");

    fx.tick_until_origin_runs("card:waiting").await;
    fx.tick_and_settle().await;
    let mut expected = vec!["card:first", "card:second", "card:waiting"];
    assert_eq!(fx.origins(), expected);
    assert_eq!(fx.af.calls_of(("start", "")).len(), before + 1);

    for (started, (origin, file, lifted)) in (2..).zip(blocked) {
        match lifted {
            Some(value) => fs::write(file, value),
            None => fs::remove_file(file),
        }
        .expect("lift the block");
        fx.tick_until_origin_runs(origin).await;
        fx.end_run(origin);
        fx.tick_and_settle().await;
        expected.push(origin);
        assert_eq!(fx.origins(), expected);
        assert_eq!(fx.af.calls_of(("start", "")).len(), before + started);
    }
    fx.shutdown_server().await;
}

#[tokio::test]
async fn queued_start_waits_while_the_project_is_held_and_starts_when_the_hold_ends() {
    let mut fx = full_fixture("queue-hold").await;
    fx.start_card("waiting", "claude").await;
    let before = fx.af.calls_of(("start", "")).len();
    fx.af.knob("hold", "1");
    fx.end_run("card:first");
    fx.tick_and_settle().await;
    assert_eq!(fx.af.calls_of(("start", "")).len(), before);

    fs::remove_file(fx.af.state.join("hold")).expect("release the hold");
    fx.tick_until_origin_runs("card:waiting").await;
    fx.tick_and_settle().await;
    assert_eq!(fx.af.calls_of(("start", "")).len(), before + 1);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn queued_start_waits_during_an_emergency_stop_and_starts_when_it_ends() {
    let mut fx = full_fixture("queue-estop").await;
    fx.start_card("waiting", "claude").await;
    let before = fx.af.calls_of(("start", "")).len();
    fx.af.knob("hold", "1");
    fx.end_run("card:first");
    fx.end_run("card:second");
    for active in [true, false] {
        let (st, estop) = fx
            .request(Method::POST, "/api/bots/estop", json!({ "active": active }))
            .await;
        assert_eq!(st, StatusCode::OK, "{estop}");
        if active {
            fs::remove_file(fx.af.state.join("hold")).expect("release the hold");
            fx.tick_and_settle().await;
            assert_eq!(fx.af.calls_of(("start", "")).len(), before);
        }
    }
    fx.tick_until_origin_runs("card:waiting").await;
    fx.tick_and_settle().await;
    assert_eq!(fx.af.calls_of(("start", "")).len(), before + 1);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn queued_start_keeps_waiting_after_busy_and_at_capacity() {
    let mut fx = full_fixture("queue-busy").await;
    fx.start_card("third", "claude").await;
    fx.af.knob("capacity_unknown", "1");
    fx.tick_and_settle().await;
    assert!(fx.start_calls("card:third").len() > 1);

    fx.af.knob("start_busy", "1");
    fx.tick_until_start_is_called_again("card:third").await;
    fx.end_run("card:first");
    let refused_calls = fx.start_calls("card:third").len();
    fx.tick_and_settle().await;
    assert!(fx.start_calls("card:third").len() > refused_calls);
    assert_eq!(fx.origins(), ["card:first", "card:second"]);
    let (st, state) = fx.request(Method::GET, "/api/af/state", Value::Null).await;
    assert_eq!(st, StatusCode::OK, "{state}");
    let blocked: Vec<_> = state["attach"]["blocked"]
        .as_array()
        .expect("blocked")
        .iter()
        .map(|entry| (entry["card"].as_str(), entry["code"].as_str()))
        .collect();
    assert_eq!(
        blocked,
        [(Some("card:second"), Some("needs_interactive_session"))]
    );

    fs::remove_file(fx.af.state.join("start_busy")).expect("no longer busy");
    fx.tick_until_origin_runs("card:third").await;
    fx.shutdown_server().await;
}

#[tokio::test]
async fn degraded_project_counts_attached_live_worker_until_it_exits() {
    const HOLD_UNTIL_GO: &str = "while [ ! -f go ]; do sleep 0.02; done; rm -f go";
    let mut fx = AttachFixture::start_with(
        "stale-host-child",
        HostMode::Normal,
        Some(manual_attach_config()),
        HOLD_UNTIL_GO,
        HOLD_UNTIL_GO,
    )
    .await;
    fx.af.knob("turns_to_done", "100");
    let attach = fx.server().af_attach().expect("attach supervisor");
    let rt = fx.server().orchestration();
    let run = fx.start_fake_run(
        "card:stale-worker",
        Some(FAKE_HOST_ID),
        "claude",
        &["--permission-mode", "auto"],
    );
    let board_raw = fx.af.run(&["status", "--all", "--board", "--json"]);
    assert_eq!(board_raw.status.code(), Some(0));
    let board_json: Value = serde_json::from_slice(&board_raw.stdout).expect("board json");
    let proj_path = board_json["projects"][0]["path"]
        .as_str()
        .expect("board project path")
        .to_string();
    let project_id = "desk-stale-host-proj".to_string();
    let (st, created_proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": project_id,
                "name": "Stale Host Proj",
                "path": proj_path,
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_proj}");
    tick_attach_running(&attach, &run).await;

    let now = std::time::Instant::now();
    rt.fleet.with_projector(|p| {
        p.register_project(project_id.clone(), now);
        p.apply_poll_result(
            &project_id,
            af_desk_server::fleet_projector::ProjectPollResult::TimedOut,
            now,
        );
    });

    let live_snaps = af_desk_server::orchestration::pm_runtime::capacity_snapshots_from_fleet(
        rt,
        &std::collections::BTreeMap::new(),
    );
    let summary = rt.fair.with_scheduler(|s| s.summarize(&live_snaps));
    assert_eq!(summary.degraded_projects, 1);
    assert_eq!(summary.global_usage, 1);
    assert_eq!(summary.live_worker_processes, 1);
    assert_eq!(summary.provider_usage.get("claude"), Some(&1));
    assert_eq!(summary.provider_live_processes.get("claude"), Some(&1));

    fs::write(fx.af.worktree(&run).join("go"), "").expect("release worker");
    wait_until_async("attached worker exits", || {
        !attach.attach_status().active_runs.contains(&run)
    })
    .await;

    let after_snaps = af_desk_server::orchestration::pm_runtime::capacity_snapshots_from_fleet(
        rt,
        &std::collections::BTreeMap::new(),
    );
    let after_summary = rt.fair.with_scheduler(|s| s.summarize(&after_snaps));
    assert_eq!(after_summary.degraded_projects, 1);
    assert_eq!(after_summary.global_usage, 0);
    assert_eq!(after_summary.live_worker_processes, 0);
    assert!(after_summary.provider_usage.is_empty());
    fx.shutdown_server().await;
}

#[path = "support/worker_autonomy_cap.rs"]
mod worker_autonomy_cap;

const TAKE_OVER_WORKER: &str = r#"st="$(dirname "$0")/fake-af-state"
run=$(basename "$PWD")
d="$st/runs/$run"
n=$(( $(cat "$d/spawned" 2>/dev/null || echo 0) + 1 ))
printf '%s' "$n" > "$d/spawned"
sid="worker-$run-$n"
printf '{"type":"system","subtype":"init","session_id":"%s"}\n' "$sid"
cmd=$(for a in "$@"; do printf '%s\n' "$a"; done | sed -n 's/.*`af \(continue --worktree [^`]*\)`.*/\1/p')
if [ -n "$cmd" ]; then
  printf '%s\n' "$cmd" >> "$d/take_over_prompts"
  eval "\"$(dirname "$0")/af\" $cmd" >> "$d/replays" && printf '%s' "$sid" > "$d/owner_session"
elif [ ! -s "$d/owner_session" ]; then
  printf '%s' "$sid" > "$d/owner_session"
fi
exit 0"#;

async fn take_over_fixture(tag: &str, class_b_off: bool) -> AttachFixture {
    let fx = AttachFixture::start_with(
        tag,
        HostMode::Normal,
        Some(AfAttachConfig {
            class_b_off_override: Some(class_b_off),
            ..manual_attach_config()
        }),
        TAKE_OVER_WORKER,
        &TAKE_OVER_WORKER.replace(
            r#""type":"system","subtype":"init","session_id""#,
            r#""type":"thread.started","thread_id""#,
        ),
    )
    .await;
    fx.af.knob("turns_to_done", "50");
    fx.patch_attach_settings(json!({ "fastExitThresholdMs": 0 }))
        .await;
    fx
}

impl AttachFixture {
    fn start_take_over_run(&self, card: &str) -> String {
        self.start_fake_run(
            card,
            Some(FAKE_HOST_ID),
            "claude",
            &["--permission-mode", "auto"],
        )
    }

    fn take_over_writes(&self) -> Vec<FakeCall> {
        self.af
            .calls_of(("continue", ""))
            .into_iter()
            .filter(|call| call.flag("--command").is_some() && !call.cwd.is_empty())
            .collect()
    }

    fn scope_attempts(&self, run: &str) -> Vec<String> {
        self.af
            .calls_of(("scope", "exec"))
            .iter()
            .filter(|call| call.flag("--run") == Some(run))
            .filter_map(|call| call.flag("--attempt").map(ToString::to_string))
            .collect()
    }

    fn set_owner(&self, run: &str, owner: &str) {
        fs::write(
            self.af.state.join("runs").join(run).join("owner_session"),
            owner,
        )
        .expect("write owner session");
    }
}

#[tokio::test]
async fn take_over_hands_the_finished_workers_run_to_the_next_worker_and_still_stalls() {
    let mut fx = take_over_fixture("to1", false).await;
    let run = fx.start_take_over_run("card:to1");
    let attach = fx.server().af_attach().expect("attach supervisor");
    run_turns(&attach, &run, 1).await;
    assert_eq!(
        fx.af.run_file(&run, "owner_session"),
        format!("worker-{run}-1")
    );
    assert!(fx.af.calls_of(("continue", "")).is_empty());
    let first = fx
        .open_db()
        .attach_worker_session(&run, &format!("worker-{run}-1"))
        .expect("read worker session")
        .expect("worker session");
    assert_eq!(
        first.state,
        af_desk_db::af_attach_worker_sessions::AttachWorkerState::Ended
    );
    assert_eq!(first.worker.supervisor.pid, first.worker.supervisor.pgid);

    fx.shutdown_server().await;
    fx.restart_server(
        HostMode::Normal,
        Some(AfAttachConfig {
            class_b_off_override: Some(false),
            ..manual_attach_config()
        }),
    )
    .await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    run_turns(&attach, &run, 1).await;
    assert_eq!(
        fx.af.run_file(&run, "owner_session"),
        format!("worker-{run}-2")
    );
    assert_eq!(fx.scope_attempts(&run), ["1", "2"]);
    let writes = fx.take_over_writes();
    assert_eq!(writes.len(), 2, "{writes:?}");
    assert_eq!(writes[0].argv, writes[1].argv);
    assert_eq!(
        writes[0].flag("--worktree"),
        Some(format!("int-{run}").as_str())
    );
    assert!(writes[0].flag("--take-over").is_none());
    assert!(writes.iter().all(|call| call.human == "unset"));
    let command = PathBuf::from(writes[0].flag("--command").expect("command file"));
    let mode = fs::metadata(&command)
        .expect("command file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    run_turns(&attach, &run, 3).await;
    drive_to_stall(&attach, &run, "card:to1", 1).await;
    assert_eq!(fx.af.run_file(&run, "attempt_n"), "6");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn take_over_never_touches_a_person_an_unknown_or_a_running_session() {
    use af_desk_db::af_attach_worker_sessions::AttachWorkerStart;
    use af_desk_server::session_cli_process::capture_attach_supervisor;

    let mut fx = take_over_fixture("to2", false).await;
    let finished = fx.start_take_over_run("card:to2finished");
    let run = fx.start_take_over_run("card:to2");
    let attach = fx.server().af_attach().expect("attach supervisor");
    let mut live = Command::new("/bin/sleep")
        .arg("600")
        .process_group(0)
        .spawn()
        .expect("spawn live supervisor");
    fx.open_db()
        .record_attach_worker_running(&AttachWorkerStart {
            run_id: run.clone(),
            owner_session_id: "still-running".to_string(),
            provider: "claude".to_string(),
            supervisor: capture_attach_supervisor(live.id()).expect("live identity"),
        })
        .expect("record running worker");

    let other_runs_worker = format!("worker-{finished}-1");
    for (turn, owner) in [
        "person-in-a-terminal",
        other_runs_worker.as_str(),
        "still-running",
    ]
    .into_iter()
    .enumerate()
    {
        fx.set_owner(&run, owner);
        let report = attach.tick_once().await;
        assert!(
            report.attached_runs.contains(&run),
            "turn {turn}: {report:?}"
        );
        wait_until_async("workers exit", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
        let own_calls: Vec<_> = fx
            .af
            .calls_of(("continue", ""))
            .into_iter()
            .filter(|call| call.flag("--worktree") == Some(format!("int-{run}").as_str()))
            .collect();
        assert!(own_calls.is_empty(), "{owner}: {own_calls:?}");
        assert_eq!(fx.af.run_file(&run, "owner_session"), owner);
        assert_eq!(fx.af.run_file(&run, "attempt_n"), "1");
    }
    assert_eq!(fx.scope_attempts(&run), ["1", "1", "1"]);

    live.kill().expect("stop own child");
    live.wait().expect("reap own child");
    attach.tick_once().await;
    wait_until_async("workers exit", || {
        attach.attach_status().active_runs.is_empty()
    })
    .await;
    assert_eq!(fx.af.run_file(&run, "attempt_n"), "2");
    fx.shutdown_server().await;
}

#[tokio::test]
async fn take_over_is_off_with_class_b() {
    let mut fx = take_over_fixture("to3", true).await;
    let run = fx.start_take_over_run("card:to3");
    let attach = fx.server().af_attach().expect("attach supervisor");
    run_turns(&attach, &run, 2).await;
    assert!(fx.af.calls_of(("continue", "")).is_empty());
    assert_eq!(fx.scope_attempts(&run), ["1", "1"]);
    let db = fx.open_db();
    for turn in 1..=2 {
        let row = db
            .attach_worker_session(&run, &format!("worker-{run}-{turn}"))
            .expect("read worker session");
        assert_eq!(row, None);
    }
    fx.shutdown_server().await;
}

#[tokio::test]
async fn take_over_settles_every_answer_without_guessing() {
    let mut fx = take_over_fixture("to4", false).await;
    let attach = fx.server().af_attach().expect("attach supervisor");
    for (card, answer, keep, skipped, attempts, writes) in [
        ("card:to4once", "2 superseded", false, None, ["1", "2"], 3),
        (
            "card:to4moved",
            "2 superseded",
            true,
            Some("take_over_superseded"),
            ["1", ""],
            2,
        ),
        (
            "card:to4busy",
            "3 busy",
            false,
            Some("take_over_unsettled"),
            ["1", ""],
            1,
        ),
        (
            "card:to4unknown",
            "1 unknown",
            false,
            Some("take_over_unsettled"),
            ["1", ""],
            1,
        ),
        ("card:to4rejected", "2 rejected", false, None, ["1", "1"], 1),
    ] {
        let run = fx.start_take_over_run(card);
        run_turns(&attach, &run, 1).await;
        fx.af.knob("take_over_answer", answer);
        if keep {
            fx.af.knob("take_over_answer_keep", "1");
        }
        let before = fx.take_over_writes().len();
        let report = attach.tick_once().await;
        wait_until_async("worker exits", || {
            attach.attach_status().active_runs.is_empty()
        })
        .await;
        for knob in ["take_over_answer", "take_over_answer_keep"] {
            let _ = fs::remove_file(fx.af.state.join(knob));
        }
        let expected: Vec<&str> = attempts.into_iter().filter(|a| !a.is_empty()).collect();
        assert_eq!(fx.scope_attempts(&run), expected, "{card}: {report:?}");
        assert_eq!(fx.take_over_writes().len() - before, writes, "{card}");
        let key = format!("{CONTRACT_PROJECT}:{card}");
        let reasons: Vec<&str> = report
            .skipped
            .iter()
            .filter(|(skipped_card, _)| *skipped_card == key)
            .map(|(_, reason)| reason.as_str())
            .collect();
        assert_eq!(reasons, skipped.into_iter().collect::<Vec<_>>(), "{card}");
        fs::write(
            fx.af.state.join("runs").join(&run).join("desired"),
            "aborted",
        )
        .expect("end run");
    }

    let run = fx.start_take_over_run("card:to4changed");
    run_turns(&attach, &run, 1).await;
    fx.af.knob("owner_after_inspect", "person-in-a-terminal");
    let before = fx.take_over_writes().len();
    let report = attach.tick_once().await;
    assert!(
        report.skipped.contains(&(
            format!("{CONTRACT_PROJECT}:card:to4changed"),
            "take_over_owner_changed".to_string()
        )),
        "{report:?}"
    );
    assert_eq!(fx.take_over_writes().len(), before);
    assert_eq!(fx.scope_attempts(&run), ["1"]);
    fx.shutdown_server().await;
}

#[tokio::test]
async fn take_over_is_delivered_again_when_the_next_worker_never_started() {
    let mut fx = take_over_fixture("to5", false).await;
    let run = fx.start_fake_run("card:to5", Some(FAKE_HOST_ID), "codex", &["-a", "never"]);
    let attach = fx.server().af_attach().expect("attach supervisor");
    run_turns(&attach, &run, 1).await;
    fx.af.knob("next_refusal", "busy");
    let refused = attach.tick_once().await;
    assert_eq!(
        refused.refused_runs,
        vec![(run.clone(), "busy".to_string())]
    );
    assert_eq!(fx.af.run_file(&run, "attempt_n"), "2");
    assert_eq!(fx.af.run_file(&run, "owner_session"), "");

    run_turns(&attach, &run, 1).await;
    assert_eq!(fx.af.run_file(&run, "attempt_n"), "2");
    assert_eq!(
        fx.af.run_file(&run, "owner_session"),
        format!("worker-{run}-2")
    );
    assert_eq!(fx.scope_attempts(&run), ["1", "2", "2"]);
    let files: Vec<_> = fx
        .take_over_writes()
        .iter()
        .filter_map(|call| call.flag("--command").map(ToString::to_string))
        .collect();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0], files[1]);
    assert!(Path::new(&files[0]).exists());
    fs::write(
        fx.af.state.join("runs").join(&run).join("desired"),
        "aborted",
    )
    .expect("end run");
    attach.tick_once().await;
    assert!(!Path::new(&files[0]).exists());
    fx.shutdown_server().await;
}
