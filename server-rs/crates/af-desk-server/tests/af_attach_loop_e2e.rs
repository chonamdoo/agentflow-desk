#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::rooms::RoomActionProposalInsert;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::cli::{
    AfSupervisedSpawn, scope_exec_argv, spawn_af_supervised,
};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "attach-loop-e2e-token-0123456789abcdef";
const FAKE_HOST_ID: &str = "0190a1b2-c3d4-7e5f-8a9b-00000000f00d";
const FAKE_AF_SOURCE: &str = include_str!("fixtures/fake_af_stateful.sh");

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

#[derive(Debug, Clone)]
struct FakeCall {
    human: String,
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
                    argv: Vec::new(),
                });
            } else if line == "END" {
                out.extend(current.take());
            } else if let Some(call) = current.as_mut() {
                if let Some(v) = line.strip_prefix("HUMAN ") {
                    call.human = v.to_string();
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

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(40));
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
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af.bin.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");
        let server = spawn_server(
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
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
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
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .expect("git init");
        assert!(status.success(), "git init failed");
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

    async fn route_start(&self, repo: &Path, card: &str) -> Value {
        let (st, body) = self
            .request(
                Method::POST,
                "/api/af/start",
                json!({
                    "project": repo.display().to_string(),
                    "card": card,
                    "task": "hello",
                    "human": false,
                    "host": "client-chosen-host"
                }),
            )
            .await;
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
    assert_eq!(origin, format!("bot:af_delegate_{request_id}"));
    assert_eq!(starts[0].flag("--host"), Some(FAKE_HOST_ID));
    assert_eq!(starts[0].flag("--request-id"), Some(request_id.as_str()));

    let rec = fx
        .open_db()
        .get_af_delegation(&delegation_id)
        .expect("read delegation");
    assert_ne!(rec.status, "FAILED");
    assert_eq!(rec.step_id, format!("af_delegate_{request_id}"));
    let receipt = rec.receipt_json.expect("receipt");
    assert_eq!(receipt["origin"], origin);
    assert_eq!(receipt["originKind"], "room");
    assert_eq!(receipt["originRoomId"], "room-attach");
    let run = only_run_dir(&fx.af);
    assert_eq!(fx.af.run_file(&run, "origin"), origin);
    assert_eq!(fx.af.run_file(&run, "host"), FAKE_HOST_ID);
}

#[tokio::test]
async fn invoker_start_omits_host_when_host_id_is_unavailable() {
    let fx = ServerFixture::start("nohost").await;
    fx.af.knob("host_id_fail", "1");
    let repo = fx.create_git_repo("repo-nohost");

    let res = fx.route_start(&repo, "c-nohost").await;
    assert_eq!(res["code"], 0, "{res}");
    let starts = fx.af.calls_of(("start", ""));
    assert_eq!(starts.len(), 1);
    assert!(!starts[0].argv.iter().any(|a| a == "--host"), "{starts:?}");
    assert!(!starts[0].argv.iter().any(|a| a == "client-chosen-host"));
}

#[tokio::test]
async fn invoker_start_with_host_on_kit_without_afdesk2_fails_closed_without_retry() {
    let fx = ServerFixture::start("kit").await;
    fx.af.knob("kit_caps", "afdesk/1");
    let repo = fx.create_git_repo("repo-kit");

    let res = fx.route_start(&repo, "c-kit").await;
    assert_eq!(res["code"], 78, "{res}");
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
    write_lock(&home, &af);
    let argv = vec!["start".to_string(), "task".to_string()];
    let err = spawn_af_supervised(AfSupervisedSpawn {
        home_dir: &home,
        cwd: &home,
        argv: &argv,
        stdout: Stdio::null(),
        stderr: Stdio::null(),
    })
    .await
    .expect_err("non scope exec argv must be refused");
    assert_eq!(err.code, "af_supervised_argv_invalid");
    assert!(af.calls().is_empty());
    assert!(!home.join("af-calls.jsonl").exists());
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
