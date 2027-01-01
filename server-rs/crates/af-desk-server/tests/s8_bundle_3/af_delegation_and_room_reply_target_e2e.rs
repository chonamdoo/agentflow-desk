#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::rooms::RoomActionProposalInsert;
use af_desk_db::write_bots::CreateBotApprovalBoundInput;
use af_desk_db::{CreateAfDelegationInput, DeskDb};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::features::af_cli::delegation::{
    AfDelegationApprovalBinding, AfDelegationOutcome, AfDelegationParams, AfDelegationPollContext,
    DelegationOrigin, poll_af_delegation_until_terminal, resume_active_af_delegations_on_boot,
    start_af_delegation,
};
use af_desk_server::server::{
    RunningServer, spawn_server, spawn_server_with_delegation_poll_interval,
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::sync::watch;
use uuid::Uuid;

macro_rules! approved_delegation_body {
    ($fx:expr, $bot:expr, $default_repo:expr, $body:expr) => {{
        let mut body: Value = $body;
        let step_id = format!("step-{}", uuid::Uuid::new_v4());
        let run_id = format!("run-{}", uuid::Uuid::new_v4());
        let repo_id = body["projectId"]
            .as_str()
            .unwrap_or($default_repo)
            .to_string();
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

const TOKEN: &str = "phase2a-e2e-token-0123456789abcdef";

struct TestFixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
    provider_args_log: PathBuf,
}

impl TestFixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-phase2a-e2e-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        fs::create_dir_all(&data_dir).expect("create data dir");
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
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "phase2a-e2e".to_string(),
                instance_id: "phase2a-e2e".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");

        let provider_args_log = root.join("provider-args.log");
        let cli = root.join("fake-provider.sh");
        write_fake_provider_script(&cli, &provider_args_log);
        server.set_test_provider_bin(Some(cli));
        server.set_test_delegation_poll_interval(Some(Duration::from_millis(20)));

        Self {
            server,
            root,
            data_dir,
            provider_args_log,
        }
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    fn install_fake_af(&self, script_body: &str) -> PathBuf {
        let af_bin = self
            .root
            .join(format!("fake-af-{}.sh", uuid::Uuid::new_v4()));
        fs::write(&af_bin, script_body).expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        let lock_payload = json!({
            "schema": 1,
            "af": {
                "path": af_bin.display().to_string()
            }
        });
        fs::write(
            self.data_dir.join("tools.lock.json"),
            serde_json::to_string_pretty(&lock_payload).expect("serialize lock"),
        )
        .expect("write tools.lock.json");
        af_bin
    }

    fn install_missing_af_lock(&self) {
        let missing = self.root.join("missing-af-binary");
        let lock_payload = json!({
            "schema": 1,
            "af": {
                "path": missing.display().to_string()
            }
        });
        fs::write(
            self.data_dir.join("tools.lock.json"),
            serde_json::to_string_pretty(&lock_payload).expect("serialize lock"),
        )
        .expect("write missing tools.lock.json");
    }

    fn create_git_repo(&self, name: &str) -> PathBuf {
        let repo_dir = self.root.join(name);
        fs::create_dir_all(&repo_dir).expect("create repo dir");
        init_git_repo_with_fixed_commit(&repo_dir);
        repo_dir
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
        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        };
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(payload))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let val = serde_json::from_slice(&raw).expect("parse json");
        (status, val)
    }

    async fn wait_room_completed(&self, room_id: &str, min_bot_messages: usize) -> Value {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let (st, room) = self
                .request(
                    Method::GET,
                    &format!("/api/bots/rooms/{room_id}"),
                    Value::Null,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{room}");
            let bot_count = room["messages"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|m| m["senderRole"].as_str() == Some("assistant"))
                        .count()
                })
                .unwrap_or(0);
            if room["state"].as_str() == Some("COMPLETED") && bot_count >= min_bot_messages {
                return room;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for room {room_id}: {room}"
            );
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }
}

impl Drop for TestFixture {
    fn drop(&mut self) {
        let sibling_ws = self.root.join("data-workspaces");
        let _ = fs::remove_dir_all(&sibling_ws);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_fake_provider_script(script_path: &Path, args_log: &Path) {
    let body = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf 'ARGS:%s\n' "$*" >> "{log}"
sleep 0.05
printf '%s\n' '{{"type":"thread.started","thread_id":"t-p2a"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"봇 응답 완료"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#,
        log = args_log.display()
    );
    fs::write(script_path, body).expect("write fake provider");
    fs::set_permissions(script_path, fs::Permissions::from_mode(0o755)).expect("chmod provider");
}

const FAKE_HEAD_SHA: &str = "cb98b60d3e83165203ce66ab856d97a4c275c030";

fn fake_events_line(name: &str, run_id: &str, seq: u64) -> String {
    format!(
        r#"{{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"{name}","time":"2026-12-01T00:00:0{seq}Z","attributes":{{"agent_flow.run_id":"{run_id}","agent_flow.seq":{seq},"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}}}"#
    )
}

fn fake_run_created_line(run_id: &str) -> String {
    fake_events_line("run.created", run_id, 1)
}

fn fake_run_done_line(run_id: &str) -> String {
    fake_events_line("run.done", run_id, 6)
}

fn fake_done_status_sh(run_id: &str, branch: &str, worktree: &str) -> String {
    let run_done = fake_run_done_line(run_id);
    let run_created = fake_run_created_line(run_id);
    format!(
        r#"proj=""
prev=""
mode=board
for a in "$@"; do
  if [ "$prev" = "--project" ]; then proj="$a"; fi
  if [ "$a" = "--summary" ]; then mode=summary; fi
  if [ "$a" = "--watch" ]; then mode=watch; fi
  prev="$a"
done
case "$mode" in
  summary)
    printf '%s\n' '{{"summary":{{"sha":"{FAKE_HEAD_SHA}","base_oid":"{FAKE_HEAD_SHA}","verify":[]}}}}'
    ;;
  watch)
    printf '%s\n' '{run_created}'
    printf '%s\n' '{run_done}'
    ;;
  *)
    printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","desired":"done","card_state":"DONE","branch":"{branch}","worktree":"{worktree}"}}]}}\n' "$proj"
    ;;
esac
exit 0"#
    )
}

fn build_fake_af_script(
    state_file: &Path,
    af_run_id: &str,
    branch: &str,
    worktree: &str,
) -> String {
    format!(
        r#"#!/bin/sh
set -eu
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
    exit 0
    ;;
  start)
    printf '%s\n' '{{"requested":"req-fake","origin":"room:r","run":"{run_id}"}}'
    printf '%s\n' '{{"run":"{run_id}","branch":"{branch}","worktree":"{worktree}"}}'
    exit 0
    ;;
  status)
    printf '%s\n' "$*" >> "{state}.args"
    count=0
    if [ -f "{state}" ]; then
      count=$(cat "{state}")
    fi
    count=$((count + 1))
    printf '%s' "$count" > "{state}"
    if [ "$count" -eq 1 ]; then
      first_proj=""
      first_prev=""
      for a in "$@"; do
        if [ "$first_prev" = "--project" ]; then first_proj="$a"; fi
        first_prev="$a"
      done
      printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","desired":"live","card_state":"DONE","waiting_on":"none"}}]}}\n' "$first_proj"
      exit 0
    fi
    {done_status}
    ;;
  *)
    printf '%s\n' '{{"error":"unsupported"}}' >&2
    exit 2
    ;;
esac
"#,
        state = state_file.display(),
        run_id = af_run_id,
        branch = branch,
        worktree = worktree,
        done_status = fake_done_status_sh(af_run_id, branch, worktree)
    )
}

#[tokio::test]
async fn room_card_commit_delegates_to_af_core_and_posts_run_done_summary() {
    let fixture = TestFixture::start().await;
    let repo_dir = fixture.create_git_repo("git-repo-card");
    let state_file = fixture.root.join("af-poll-card.count");
    let wt_path = fixture.root.join("wt-card-1");
    fixture.install_fake_af(&build_fake_af_script(
        &state_file,
        "af-run-card-101",
        "af/af-run-card-101",
        &wt_path.display().to_string(),
    ));

    let (st, proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-card-git",
                "name": "Card Git Repo",
                "path": repo_dir.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-card-coder",
                "slug": "card-coder",
                "displayName": "코딩 봇",
                "role": "coding",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, room) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-af-card",
                "name": "AF 위임 룸",
                "mode": "coordinator",
                "members": ["bot-card-coder"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    let db = fixture.open_db();
    let card = db
        .create_p4_room_action_proposal_card(
            "room-af-card",
            None,
            Some("bot-card-coder"),
            &RoomActionProposalInsert {
                reason: "새 브랜치에서 구현 시작".to_string(),
                prompt: Some("Add phase 2 endpoint".to_string()),
                options_json: r#"[{"optionId":"opt-code","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#.to_string(),
                evidence_json: None,
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create card");
    let card_id = card["cardId"].as_str().expect("card id");

    let (st, commit_res) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-af-card/cards/{card_id}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "params": {
                    "projectId": "proj-card-git",
                    "branchName": "feat/p2-card",
                    "task": "Implement real af delegation"
                }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{commit_res}");
    assert_eq!(commit_res["execution"]["delegated"], true);
    assert_eq!(commit_res["execution"]["afRunId"], "af-run-card-101");
    let delegation_id = commit_res["execution"]["delegationId"]
        .as_str()
        .expect("delegationId")
        .to_string();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rec = db
            .get_af_delegation(&delegation_id)
            .expect("read delegation");
        if rec.status == "DONE_VERIFIED" {
            assert_eq!(rec.af_run_id.as_deref(), Some("af-run-card-101"));
            let raw_line_sha = format!(
                "{:x}",
                Sha256::digest(fake_run_done_line("af-run-card-101").as_bytes())
            );
            assert_eq!(
                rec.run_done_event_sha256.as_deref(),
                Some(raw_line_sha.as_str())
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for DONE_VERIFIED, status={}",
            rec.status
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    let poll_count: u64 = fs::read_to_string(&state_file)
        .expect("read poll count")
        .trim()
        .parse()
        .expect("parse count");
    assert!(
        poll_count >= 2,
        "poller must ignore self-declared card_state DONE while desired=live and wait for desired=done"
    );

    let status_calls = fs::read_to_string(format!("{}.args", state_file.display()))
        .expect("read status argument log");
    let status_calls: Vec<&str> = status_calls
        .lines()
        .filter(|line| line.contains("--run af-run-card-101"))
        .collect();
    assert!(
        status_calls
            .iter()
            .any(|line| line.contains("--board") && line.contains("--run af-run-card-101")),
        "{status_calls:?}"
    );
    assert!(
        status_calls.iter().any(|line| line.contains("--summary")),
        "{status_calls:?}"
    );
    assert!(
        status_calls
            .iter()
            .any(|line| line.contains("--watch --events")),
        "{status_calls:?}"
    );
    for line in &status_calls {
        assert!(
            line.starts_with("status --project proj-card-git "),
            "every af status read must carry --project <repoId>: {line}"
        );
    }

    let (st, updated_room) = fixture
        .request(Method::GET, "/api/bots/rooms/room-af-card", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{updated_room}");
    let msgs = updated_room["messages"].as_array().expect("messages");
    let notice = msgs
        .iter()
        .find(|m| {
            m["content"]
                .as_str()
                .is_some_and(|c| c.contains("af-run-card-101") && c.contains("run.done"))
        })
        .expect("Korean run.done completion notice in room");
    let text = notice["content"].as_str().expect("notice text");
    assert!(text.contains("af/af-run-card-101"), "{text}");
    assert!(text.contains(&wt_path.display().to_string()), "{text}");
}

#[tokio::test]
async fn direct_bot_and_room_delegate_af_support_callback_and_graceful_fallback() {
    let fixture = TestFixture::start().await;
    let git_repo = fixture.create_git_repo("git-repo-bot");
    let non_git_dir = fixture.root.join("plain-folder");
    fs::create_dir_all(&non_git_dir).expect("create non-git dir");

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-bot-git",
                "name": "Bot Git Repo",
                "path": git_repo.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-non-git",
                "name": "Non Git Folder",
                "path": non_git_dir.display().to_string(),
                "projectMode": "coding"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-direct-af",
                "slug": "direct-af",
                "displayName": "직접 위임 봇",
                "role": "coding",
                "agentHarness": "codex",
                "projectId": "proj-bot-git"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-direct-af",
                "name": "직접 위임 룸",
                "mode": "coordinator",
                "members": ["bot-direct-af"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, non_git_fb) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-direct-af/delegate-af",
            approved_delegation_body!(
                fixture,
                "bot-direct-af",
                "proj-bot-git",
                json!({
                    "projectId": "proj-non-git",
                    "branchName": "feat/non-git-fallback",
                    "task": "Attempt coding on plain dir"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{non_git_fb}");
    assert_eq!(non_git_fb["delegated"], false);
    assert_eq!(non_git_fb["fallbackReasonCode"], "not_a_git_repo");
    assert_eq!(non_git_fb["prefill"]["projectId"], "proj-non-git");
    assert_eq!(non_git_fb["prefill"]["branchName"], "feat/non-git-fallback");
    assert!(
        non_git_fb["reason"]
            .as_str()
            .is_some_and(|s| s.contains("Git 저장소"))
    );

    fixture.install_missing_af_lock();
    let (st, missing_af_fb) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-direct-af/delegate-af",
            approved_delegation_body!(
                fixture,
                "bot-direct-af",
                "proj-bot-git",
                json!({
                    "projectId": "proj-bot-git",
                    "branchName": "feat/no-af",
                    "task": "Attempt without af binary"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{missing_af_fb}");
    assert_eq!(missing_af_fb["delegated"], false);
    assert_eq!(missing_af_fb["fallbackReasonCode"], "af_unavailable");
    assert_eq!(missing_af_fb["prefill"]["projectId"], "proj-bot-git");
    assert_eq!(missing_af_fb["prefill"]["defaultBranch"], "main");

    fixture.install_fake_af(
        "#!/bin/sh\nset -eu\nif [ \"${1:-}\" = \"state-root\" ]; then printf '{\"resolved\":\"%s/state-root\",\"source\":\"env\"}\\n' \"$(CDPATH= cd -- \"$(dirname \"$0\")\" && pwd)\"; exit 0; fi\nif [ \"${1:-}\" = \"host\" ]; then echo 0190a1b2-c3d4-7e5f-8a9b-00000000f00d; exit 0; fi\nprintf '%s\\n' '{\"refused\":\"dirty_leader\"}' >&2\nexit 2\n",
    );
    let (st, declined_fb) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-direct-af/delegate-af",
            approved_delegation_body!(
                fixture,
                "bot-direct-af",
                "proj-bot-git",
                json!({
                    "projectId": "proj-bot-git",
                    "branchName": "feat/declined",
                    "task": "Attempt with refusing af"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{declined_fb}");
    assert_eq!(declined_fb["delegated"], false);
    assert_eq!(declined_fb["fallbackReasonCode"], "af_start_declined");
    assert!(
        declined_fb["reason"]
            .as_str()
            .is_some_and(|s| s.contains("dirty_leader")),
        "{declined_fb}"
    );
    assert_eq!(declined_fb["prefill"]["branchName"], "feat/declined");

    let state_file = fixture.root.join("af-poll-bot.count");
    let wt_path = fixture.root.join("wt-bot-202");
    fixture.install_fake_af(&build_fake_af_script(
        &state_file,
        "af-run-bot-202",
        "af/af-run-bot-202",
        &wt_path.display().to_string(),
    ));

    let (st, ok_del) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-direct-af/delegate-af",
            approved_delegation_body!(
                fixture,
                "bot-direct-af",
                "proj-bot-git",
                json!({
                    "conversationId": "conv-del-1",
                    "task": "Refactor auth module"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ok_del}");
    assert_eq!(ok_del["delegated"], true);
    assert_eq!(ok_del["afRunId"], "af-run-bot-202");

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (st, msgs_res) = fixture
            .request(
                Method::GET,
                "/api/bots/bot-direct-af/messages?conversationId=%20conv-del-1%20",
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{msgs_res}");
        let arr = msgs_res["messages"].as_array().expect("messages array");
        if let Some(found) = arr.iter().find(|m| {
            m["content"]
                .as_str()
                .is_some_and(|c| c.contains("af-run-bot-202") && c.contains("run.done"))
        }) {
            assert_eq!(found["linkedRunId"], "af-run-bot-202");
            assert!(
                found["content"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("af/af-run-bot-202")
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for 1:1 bot completion summary: {msgs_res}"
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
}

#[tokio::test]
async fn room_reply_target_modes_workspace_info_and_duration_ms_work_end_to_end() {
    let fixture = TestFixture::start().await;

    for (bot_id, slug, name) in [
        ("bot-alpha", "alpha", "알파 봇"),
        ("bot-beta", "beta", "베타 봇"),
    ] {
        let (st, _) = fixture
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": bot_id,
                    "slug": slug,
                    "displayName": name,
                    "role": "coding",
                    "agentHarness": "codex"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED);
        let (st, patched) = fixture
            .request(
                Method::PATCH,
                &format!("/api/bots/{bot_id}"),
                json!({ "writeMode": "workspace_write" }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");
        assert_eq!(patched["bot"]["writeMode"], "workspace_write");
    }

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-target-test",
                "name": "테스트",
                "mode": "coordinator",
                "coordinatorBotId": "bot-alpha",
                "members": ["bot-alpha", "bot-beta"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let ws_path = created["workspacePath"].as_str().expect("workspacePath");
    let ws_label = created["workspaceLabel"].as_str().expect("workspaceLabel");
    assert!(
        ws_path.ends_with("data-workspaces/rooms/room-target-test"),
        "{ws_path}"
    );
    assert_eq!(ws_label, "room-target-test");

    let (st, listed) = fixture
        .request(Method::GET, "/api/bots/rooms", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let listed_room = listed["rooms"]
        .as_array()
        .expect("rooms array")
        .iter()
        .find(|r| r["roomId"] == "room-target-test")
        .expect("listed room");
    assert_eq!(listed_room["workspacePath"], ws_path);
    assert_eq!(listed_room["workspaceLabel"], ws_label);

    let (st, bad_target) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-target-test/messages",
            json!({
                "content": "존재하지 않는 봇 호출",
                "replyTarget": { "mode": "bot", "botId": "bot-stranger" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_target}");
    assert_eq!(bad_target["error"]["code"], "invalid_reply_target");

    let (st, room_after_bad) = fixture
        .request(Method::GET, "/api/bots/rooms/room-target-test", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        room_after_bad["messages"].as_array().expect("msgs").len(),
        0,
        "400 invalid replyTarget must not insert user message"
    );

    let (st, sent_single) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-target-test/messages",
            json!({
                "content": "멘션 없이 베타 봇만 파일 수정 작업해줘",
                "replyTarget": { "mode": "bot", "botId": "bot-beta" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent_single}");

    let after_single = fixture.wait_room_completed("room-target-test", 1).await;
    let bot_msgs_single: Vec<&Value> = after_single["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["senderRole"].as_str() == Some("assistant"))
        .collect();
    assert_eq!(bot_msgs_single.len(), 1);
    assert_eq!(bot_msgs_single[0]["senderBotId"], "bot-beta");
    assert!(
        bot_msgs_single[0]["durationMs"].as_i64().is_some(),
        "durationMs must be recorded: {}",
        bot_msgs_single[0]
    );
    assert_eq!(
        bot_msgs_single[0]["elapsedMs"],
        bot_msgs_single[0]["durationMs"]
    );

    let args_after_single =
        fs::read_to_string(&fixture.provider_args_log).expect("read provider args");
    assert!(
        args_after_single.contains("sandbox_mode=\"workspace-write\""),
        "replyTarget mode=bot must grant B+ workspace write without @mention: {args_after_single}"
    );
    fs::write(&fixture.provider_args_log, "").expect("truncate args log");

    let (st, sent_all) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-target-test/messages",
            json!({
                "content": "모든 봇이 순서대로 의견 내줘",
                "replyTarget": { "mode": "all" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent_all}");

    let after_all = fixture.wait_room_completed("room-target-test", 3).await;
    let bot_msgs_all: Vec<&Value> = after_all["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["senderRole"].as_str() == Some("assistant"))
        .collect();
    assert_eq!(bot_msgs_all.len(), 3);
    assert_eq!(bot_msgs_all[1]["senderBotId"], "bot-alpha");
    assert_eq!(bot_msgs_all[2]["senderBotId"], "bot-beta");
    assert!(bot_msgs_all[1]["durationMs"].as_i64().is_some());
    assert!(bot_msgs_all[2]["durationMs"].as_i64().is_some());

    let args_after_all =
        fs::read_to_string(&fixture.provider_args_log).expect("read provider args after all");
    let invocations: Vec<&str> = args_after_all
        .lines()
        .filter(|line| line.starts_with("ARGS:"))
        .collect();
    assert_eq!(invocations.len(), 2, "{args_after_all}");
    assert!(
        !args_after_all.contains("sandbox_mode=\"workspace-write\""),
        "replyTarget mode=all must strictly enforce ReadOnly per B+ safety: {args_after_all}"
    );
}

#[tokio::test]
async fn concurrent_room_card_commits_serialize_and_invoke_af_start_once() {
    let fixture = TestFixture::start().await;
    let repo_dir = fixture.create_git_repo("git-repo-concurrent");
    let start_counter = fixture.root.join("af-start-calls.count");
    let status_counter = fixture.root.join("af-status-calls.count");
    let fake_af = format!(
        r#"#!/bin/sh
set -eu
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
    exit 0
    ;;
  start)
    sleep 0.25
    printf '1\n' >> "{start_counter}"
    printf '%s\n' '{{"requested":"req-conc","origin":"room:r","run":"af-run-conc-1"}}'
    exit 0
    ;;
  status)
    printf '1\n' >> "{status_counter}"
    {done_status}
    ;;
  *)
    exit 2
    ;;
esac
"#,
        start_counter = start_counter.display(),
        status_counter = status_counter.display(),
        done_status = fake_done_status_sh("af-run-conc-1", "af/af-run-conc-1", "")
    );
    fixture.install_fake_af(&fake_af);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-conc",
                "name": "Concurrent Repo",
                "path": repo_dir.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-conc",
                "slug": "bot-conc",
                "displayName": "동시성 봇",
                "role": "coding",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-conc",
                "name": "동시성 룸",
                "mode": "coordinator",
                "members": ["bot-conc"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let db = fixture.open_db();
    let card = db
        .create_p4_room_action_proposal_card(
            "room-conc",
            None,
            Some("bot-conc"),
            &RoomActionProposalInsert {
                reason: "중복 클릭 방지 테스트".to_string(),
                prompt: Some("Implement feature once".to_string()),
                options_json: r#"[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#.to_string(),
                evidence_json: None,
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create card");
    let card_id = card["cardId"].as_str().expect("card id").to_string();
    let path = format!("/api/bots/rooms/room-conc/cards/{card_id}/commit");
    let payload = json!({
        "actionKind": "start_coding_new_branch",
        "params": {
            "projectId": "proj-conc",
            "branchName": "feat/conc-once",
            "task": "Run once under concurrent clicks"
        }
    });

    let ((st1, body1), (st2, body2)) = tokio::join!(
        fixture.request(Method::POST, &path, payload.clone()),
        fixture.request(Method::POST, &path, payload)
    );

    let statuses = [st1, st2];
    assert!(
        statuses.contains(&StatusCode::OK) && statuses.contains(&StatusCode::CONFLICT),
        "expected one 200 OK and one 409 Conflict, got ({st1}, {body1}) and ({st2}, {body2})"
    );
    let (ok_body, conflict_body) = if st1 == StatusCode::OK {
        (body1, body2)
    } else {
        (body2, body1)
    };
    assert_eq!(ok_body["execution"]["delegated"], true);
    assert_eq!(ok_body["execution"]["afRunId"], "af-run-conc-1");
    assert_eq!(conflict_body["error"]["code"], "card_already_settled");

    let start_lines = fs::read_to_string(&start_counter)
        .expect("read start counter")
        .lines()
        .count();
    assert_eq!(start_lines, 1, "af start must be invoked exactly once");

    let card_archived = db
        .create_p4_room_action_proposal_card(
            "room-conc",
            None,
            Some("bot-conc"),
            &RoomActionProposalInsert {
                reason: "아카이브 룸 카드 차단 테스트".to_string(),
                prompt: Some("Should never invoke af start".to_string()),
                options_json: r#"[{"optionId":"opt-arch","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#.to_string(),
                evidence_json: None,
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create second card");
    let archived_card_id = card_archived["cardId"]
        .as_str()
        .expect("card id")
        .to_string();
    let (st_arch, _) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-conc/archive",
            json!({ "reason": "test_archive" }),
        )
        .await;
    assert_eq!(st_arch, StatusCode::OK);

    let (st_commit_arch, arch_err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-conc/cards/{archived_card_id}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "params": {
                    "projectId": "proj-conc",
                    "branchName": "feat/archived-reject",
                    "task": "Must reject archived room before af start"
                }
            }),
        )
        .await;
    assert_eq!(st_commit_arch, StatusCode::CONFLICT, "{arch_err}");
    assert_eq!(arch_err["error"]["code"], "room_archived");

    let start_lines_after_arch = fs::read_to_string(&start_counter)
        .expect("read start counter after archived reject")
        .lines()
        .count();
    assert_eq!(
        start_lines_after_arch, 1,
        "archived room rejection must occur before af start"
    );
}

#[tokio::test]
async fn boot_reconciles_orphaned_rooms_and_resumes_active_af_delegation_poller() {
    let root = std::env::temp_dir().join(format!("af-boot-resume-{}", uuid::Uuid::new_v4()));
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("git-repo-boot");
    fs::create_dir_all(&lock_home).expect("create lock dir");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::create_dir_all(&repo_dir).expect("create repo dir");
    init_git_repo_with_fixed_commit(&repo_dir);

    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir)).expect("open db");

    db.create_project(&json!({
        "id": "proj-boot-resume",
        "name": "Boot Resume Repo",
        "path": repo_dir.display().to_string(),
        "defaultBranch": "main"
    }))
    .expect("create project");
    db.create_bot(&json!({
        "botId": "bot-boot-resume",
        "slug": "boot-resume",
        "displayName": "복구 봇",
        "role": "coding",
        "agentHarness": "codex"
    }))
    .expect("create bot");
    let room = db
        .create_or_upsert_p4_room(&json!({
            "roomId": "room-boot-resume",
            "name": "부팅 복구 룸",
            "mode": "pipeline",
            "members": ["bot-boot-resume"],
            "starterPrompt": "Interrupted before restart"
        }))
        .expect("create active room");
    assert_eq!(room["state"], "TURN_ACTIVE");
    let chain_id = room["activeChainId"]
        .as_str()
        .expect("chain id")
        .to_string();
    db.reserve_chain_pass(&chain_id, "pass-boot-orphan", 250)
        .expect("reserve chain pass");

    let delegation = db
        .create_af_delegation(&af_desk_db::CreateAfDelegationInput {
            delegation_id: Some("del-boot-resume-1".to_string()),
            request_id: "22222222-2222-4222-8222-222222222222".to_string(),
            bot_id: "bot-boot-resume".to_string(),
            run_id: "room:room-boot-resume:card-boot".to_string(),
            step_id: "af_delegate:boot-1".to_string(),
            repo_id: "proj-boot-resume".to_string(),
            task: "Finish interrupted delegation".to_string(),
            taint: false,
            af_run_id: Some("af-run-boot-303".to_string()),
            status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: Some(json!({
                "afRunId": "af-run-boot-303",
                "originKind": "room",
                "originRoomId": "room-boot-resume",
                "originBotId": "bot-boot-resume",
                "branch": "af/af-run-boot-303"
            })),
        })
        .expect("seed active delegation");
    drop(db);

    let state_file = root.join("boot-poll.count");
    let af_bin = root.join("fake-af-boot.sh");
    fs::write(
        &af_bin,
        build_fake_af_script(
            &state_file,
            "af-run-boot-303",
            "af/af-run-boot-303",
            &root.join("wt-boot-303").display().to_string(),
        ),
    )
    .expect("write fake af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_string_pretty(&json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() }
        }))
        .expect("serialize lock"),
    )
    .expect("write lock");

    let server = spawn_server_with_delegation_poll_interval(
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
            migrations_dir: Some(migrations_dir.clone()),
            version: "phase2a-boot-test".to_string(),
            instance_id: "phase2a-boot-test".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        None,
        Duration::from_millis(20),
    )
    .await
    .expect("spawn server after restart");

    let db_check =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir)).expect("reopen db");
    let room_after_boot = db_check
        .get_p4_room("room-boot-resume")
        .expect("read reconciled room");
    assert_eq!(room_after_boot["state"], "IDLE");
    assert!(room_after_boot["turnOwner"].is_null());
    assert!(
        room_after_boot["activeChainTokensUsed"]
            .as_i64()
            .unwrap_or(0)
            >= 250,
        "reserved chain_pass tokens must be preserved on boot: {room_after_boot}"
    );
    assert!(
        room_after_boot["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|m| {
                m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("서버 재시작으로 이전 턴이 중단"))
            }),
        "expected Korean boot interruption notice in room: {room_after_boot}"
    );

    let unsettled: i64 = db_check
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM chain_pass WHERE actual IS NULL",
                [],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("check unsettled chain_pass");
    assert_eq!(unsettled, 0);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rec = db_check
            .get_af_delegation(&delegation.delegation_id)
            .expect("read resumed delegation");
        if rec.status == "DONE_VERIFIED" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for boot-resumed delegation poller: status={}",
            rec.status
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let final_room = db_check
        .get_p4_room("room-boot-resume")
        .expect("read room with resumed callback");
    let msgs = final_room["messages"].as_array().expect("messages");
    assert!(
        msgs.iter().any(|m| {
            m["content"]
                .as_str()
                .is_some_and(|c| c.contains("af-run-boot-303") && c.contains("run.done"))
        }),
        "expected boot-resumed completion callback in room: {final_room}"
    );

    drop(server);
    let _ = fs::remove_dir_all(root.join("data-workspaces"));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn multi_mention_runs_subset_in_order_readonly_and_steer_preserves_reply_target() {
    let fixture = TestFixture::start().await;
    let slow_provider = fixture.root.join("fake-slow-provider.sh");
    let slow_gate = fixture.root.join("slow-gate");
    let slow_entered = fixture.root.join("slow-entered");
    let slow_body = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf 'ARGS:%s\n' "$*" >> "{log}"
if [ -f "{gate}" ]; then
  : > "{entered}"
  while [ -f "{gate}" ]; do sleep 0.01; done
fi
printf '%s\n' '{{"type":"thread.started","thread_id":"t-p2a-slow"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"느린 응답 완료"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#,
        log = fixture.provider_args_log.display(),
        gate = slow_gate.display(),
        entered = slow_entered.display(),
    );
    fs::write(&slow_provider, slow_body).expect("write slow provider");
    fs::set_permissions(&slow_provider, fs::Permissions::from_mode(0o755))
        .expect("chmod slow provider");
    fixture.server.set_test_provider_bin(Some(slow_provider));

    for (bot_id, slug, name) in [
        ("bot-alpha", "alpha", "알파 봇"),
        ("bot-beta", "beta", "베타 봇"),
        ("bot-gamma", "gamma", "감마 봇"),
    ] {
        let (st, _) = fixture
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": bot_id,
                    "slug": slug,
                    "displayName": name,
                    "role": "coding",
                    "agentHarness": "codex"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED);
        let (st, _) = fixture
            .request(
                Method::PATCH,
                &format!("/api/bots/{bot_id}"),
                json!({ "writeMode": "workspace_write" }),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
    }

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-multi-mention",
                "name": "다중 멘션 룸",
                "mode": "coordinator",
                "coordinatorBotId": "bot-alpha",
                "members": ["bot-alpha", "bot-beta", "bot-gamma"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-multi-mention/messages",
            json!({
                "content": "@beta @alpha 순서대로 검토해줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let after_multi = fixture.wait_room_completed("room-multi-mention", 2).await;
    let bot_ids: Vec<&str> = after_multi["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["senderRole"].as_str() == Some("assistant"))
        .filter_map(|m| m["senderBotId"].as_str())
        .collect();
    assert_eq!(bot_ids, vec!["bot-beta", "bot-alpha"]);

    let args_multi = fs::read_to_string(&fixture.provider_args_log).expect("read multi args");
    assert_eq!(
        args_multi
            .lines()
            .filter(|l| l.starts_with("ARGS:"))
            .count(),
        2
    );
    assert!(
        !args_multi.contains("sandbox_mode=\"workspace-write\""),
        "multi-@mention must strictly enforce ReadOnly: {args_multi}"
    );
    fs::write(&fixture.provider_args_log, "").expect("truncate args log");

    let _ = fs::remove_file(&slow_entered);
    fs::write(&slow_gate, "").expect("write slow gate");
    let (st, first_send) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-multi-mention/messages",
            json!({
                "content": "코디네이터 알파 먼저 시작해줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{first_send}");

    let deadline = Instant::now() + Duration::from_secs(10);
    while !slow_entered.exists() {
        assert!(Instant::now() < deadline, "first turn never started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (st, steer_res) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-multi-mention/messages",
            json!({
                "content": "이어서 감마 봇만 작업 폴더 수정해줘",
                "sendMode": "steer",
                "replyTarget": { "mode": "bot", "botId": "bot-gamma" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{steer_res}");
    assert_eq!(steer_res["steered"], true);
    let _ = fs::remove_file(&slow_gate);
    let _ = fs::remove_file(&slow_entered);

    let after_steer = fixture.wait_room_completed("room-multi-mention", 4).await;
    let bot_ids_after_steer: Vec<&str> = after_steer["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["senderRole"].as_str() == Some("assistant"))
        .filter_map(|m| m["senderBotId"].as_str())
        .collect();
    assert_eq!(
        bot_ids_after_steer,
        vec!["bot-beta", "bot-alpha", "bot-alpha", "bot-gamma"]
    );

    let args_steer = fs::read_to_string(&fixture.provider_args_log).expect("read steer args");
    assert!(
        args_steer.contains("sandbox_mode=\"workspace-write\""),
        "steered replyTarget mode=bot must preserve targeted_single B+ write: {args_steer}"
    );

    fs::write(&fixture.provider_args_log, "").expect("truncate args log");
    fs::write(&slow_gate, "").expect("write slow gate");
    let (st, second_send) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-multi-mention/messages",
            json!({
                "content": "코디네이터 알파 먼저 시작해줘 2"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{second_send}");

    let deadline = Instant::now() + Duration::from_secs(10);
    while !slow_entered.exists() {
        assert!(Instant::now() < deadline, "second turn never started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (st, steer_all_res) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-multi-mention/messages",
            json!({
                "content": "@beta 참고해서 전원 읽기 전용 의견 내줘",
                "sendMode": "steer",
                "replyTarget": { "mode": "all" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{steer_all_res}");
    assert_eq!(steer_all_res["steered"], true);
    assert_eq!(steer_all_res["message"]["replyTarget"]["mode"], "all");
    let _ = fs::remove_file(&slow_gate);
    let _ = fs::remove_file(&slow_entered);

    let after_steer_all = fixture.wait_room_completed("room-multi-mention", 8).await;
    let bot_ids_after_all: Vec<&str> = after_steer_all["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["senderRole"].as_str() == Some("assistant"))
        .filter_map(|m| m["senderBotId"].as_str())
        .collect();
    assert_eq!(
        &bot_ids_after_all[4..],
        &["bot-alpha", "bot-alpha", "bot-beta", "bot-gamma"]
    );
    let args_steer_all =
        fs::read_to_string(&fixture.provider_args_log).expect("read steer all args");
    assert!(
        !args_steer_all.contains("sandbox_mode=\"workspace-write\""),
        "steered replyTarget mode=all with @beta text must never bypass B+ ReadOnly: {args_steer_all}"
    );
}

fn finished_run_fake_af(run_id: &str, summary: &str, watch_lines: &[String]) -> String {
    let watch_prints: String = watch_lines
        .iter()
        .map(|line| format!("        printf '%s\\n' '{line}'\n"))
        .collect();
    format!(
        r#"#!/bin/sh
set -eu
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
    exit 0
    ;;
  start)
    printf '%s\n' '{{"requested":"req-unv","origin":"bot:b","run":"{run_id}"}}'
    exit 0
    ;;
  status)
    proj=""
    prev=""
    mode=board
    for a in "$@"; do
      if [ "$prev" = "--project" ]; then proj="$a"; fi
      if [ "$a" = "--summary" ]; then mode=summary; fi
      if [ "$a" = "--watch" ]; then mode=watch; fi
      prev="$a"
    done
    case "$mode" in
      summary)
        printf '%s\n' '{summary}'
        ;;
      watch)
{watch_prints}        ;;
      *)
        printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","desired":"done","card_state":"DONE","branch":"af/{run_id}"}}]}}\n' "$proj"
        ;;
    esac
    exit 0
    ;;
  *)
    exit 2
    ;;
esac
"#
    )
}

async fn settle_finished_run_delegation(
    label: &str,
    run_id: &str,
    summary: &str,
    watch_lines: &[String],
) -> af_desk_db::AfDelegationRecord {
    let fixture = TestFixture::start().await;
    let repo_dir = fixture.create_git_repo(&format!("git-repo-{label}"));
    fixture.install_fake_af(&finished_run_fake_af(run_id, summary, watch_lines));
    let project_id = format!("proj-{label}");
    let bot_id = format!("bot-{label}");

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": project_id,
                "name": "Finished Run Repo",
                "path": repo_dir.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "검증 봇",
                "role": "coding",
                "agentHarness": "codex",
                "projectId": project_id
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, res) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/delegate-af"),
            approved_delegation_body!(
                fixture,
                &bot_id,
                &project_id,
                json!({
                    "conversationId": format!("conv-{label}-1"),
                    "task": "Verify finished run conditions"
                })
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{res}");
    assert_eq!(res["delegated"], true);
    let delegation_id = res["delegationId"]
        .as_str()
        .expect("delegationId")
        .to_string();

    let db = fixture.open_db();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rec = db
            .get_af_delegation(&delegation_id)
            .expect("read delegation");
        if rec.status == "FAILED" || rec.status == "DONE_VERIFIED" {
            return rec;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for settlement: status={}",
            rec.status
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

const FINISHED_RUN_SUMMARY: &str = r#"{"summary":{"sha":"cb98b60d3e83165203ce66ab856d97a4c275c030","base_oid":"cb98b60d3e83165203ce66ab856d97a4c275c030","verify":[]}}"#;

fn finished_run_lines(run_id: &str, with_done: bool) -> Vec<String> {
    let mut lines = vec![fake_run_created_line(run_id)];
    if with_done {
        lines.push(fake_run_done_line(run_id));
    }
    lines
}

#[tokio::test]
async fn finished_run_without_summary_verify_array_fails_closed_not_done_verified() {
    let rec = settle_finished_run_delegation(
        "noverify",
        "af-run-noverify-1",
        r#"{"summary":{"sha":"cb98b60d3e83165203ce66ab856d97a4c275c030","base_oid":"cb98b60d3e83165203ce66ab856d97a4c275c030"}}"#,
        &finished_run_lines("af-run-noverify-1", true),
    )
    .await;
    assert_eq!(rec.status, "FAILED", "{rec:?}");
    let receipt = rec.receipt_json.clone().unwrap_or_else(|| json!({}));
    assert_eq!(receipt["runDoneVerified"], false);
    assert_eq!(receipt["reason"], "summary_conditions_unmet");
    assert_eq!(receipt["originKind"], "bot");
    assert!(rec.run_done_event_sha256.is_none());
}

#[tokio::test]
async fn finished_run_without_run_done_line_fails_closed_not_done_verified() {
    let rec = settle_finished_run_delegation(
        "norundone",
        "af-run-norundone-1",
        FINISHED_RUN_SUMMARY,
        &finished_run_lines("af-run-norundone-1", false),
    )
    .await;
    assert_eq!(rec.status, "FAILED", "{rec:?}");
    let receipt = rec.receipt_json.clone().unwrap_or_else(|| json!({}));
    assert_eq!(receipt["runDoneVerified"], false);
    assert_eq!(receipt["reason"], "run_done_event_missing");
    assert!(rec.run_done_event_sha256.is_none());
}

#[tokio::test]
async fn finished_run_hash_is_taken_over_the_raw_run_done_line_bytes() {
    let rec = settle_finished_run_delegation(
        "rawline",
        "af-run-rawline-1",
        FINISHED_RUN_SUMMARY,
        &finished_run_lines("af-run-rawline-1", true),
    )
    .await;
    assert_eq!(rec.status, "DONE_VERIFIED", "{rec:?}");
    let done_line = fake_run_done_line("af-run-rawline-1");
    let raw_sha = format!("{:x}", Sha256::digest(done_line.as_bytes()));
    let reserialized: Value = serde_json::from_str(&done_line).expect("parse run.done line");
    let reserialized_sha = format!("{:x}", Sha256::digest(reserialized.to_string().as_bytes()));
    assert_ne!(raw_sha, reserialized_sha);
    assert_eq!(rec.run_done_event_sha256.as_deref(), Some(raw_sha.as_str()));
}

#[tokio::test]
async fn room_archived_during_af_start_fails_settlement_and_aborts_real_af_run() {
    let fixture = TestFixture::start().await;
    let repo_dir = fixture.create_git_repo("git-repo-comp");
    let af_log = fixture.root.join("af-comp-calls.log");
    let fake_af = format!(
        r#"#!/bin/sh
set -eu
printf 'CMD:%s\n' "$*" >> "{log}"
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
    exit 0
    ;;
  start)
    sleep 0.35
    printf '%s\n' '{{"requested":"req-comp","origin":"room:r","run":"af-run-comp-999"}}'
    exit 0
    ;;
  abort)
    printf '%s\n' '{{"aborted":"af-run-comp-999"}}'
    exit 0
    ;;
  status)
    comp_proj=""
    comp_prev=""
    for a in "$@"; do
      if [ "$comp_prev" = "--project" ]; then comp_proj="$a"; fi
      comp_prev="$a"
    done
    printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-comp-999","desired":"live","card_state":"LIVE"}}]}}\n' "$comp_proj"
    exit 0
    ;;
  *)
    exit 2
    ;;
esac
"#,
        log = af_log.display()
    );
    fixture.install_fake_af(&fake_af);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-comp",
                "name": "Comp Repo",
                "path": repo_dir.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-comp",
                "slug": "bot-comp",
                "displayName": "보상 봇",
                "role": "coding",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms",
            json!({
                "roomId": "room-comp",
                "name": "보상 룸",
                "mode": "coordinator",
                "members": ["bot-comp"],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let db = fixture.open_db();
    let card = db
        .create_p4_room_action_proposal_card(
            "room-comp",
            None,
            Some("bot-comp"),
            &RoomActionProposalInsert {
                reason: "중간 아카이브 보상 테스트".to_string(),
                prompt: Some("Abort if room archived mid-start".to_string()),
                options_json: r#"[{"optionId":"opt-comp","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#.to_string(),
                evidence_json: None,
                expires_at: Some(af_desk_db::write::now_millis() + 60_000),
            },
        )
        .expect("create card");
    let card_id = card["cardId"].as_str().expect("card id").to_string();

    let commit_path = format!("/api/bots/rooms/room-comp/cards/{card_id}/commit");
    let commit_fut = fixture.request(
        Method::POST,
        &commit_path,
        json!({
            "actionKind": "start_coding_new_branch",
            "params": {
                "projectId": "proj-comp",
                "branchName": "feat/comp-abort",
                "task": "Trigger compensation on mid-start archive"
            }
        }),
    );
    let archive_fut = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        fixture
            .request(
                Method::POST,
                "/api/bots/rooms/room-comp/archive",
                json!({ "reason": "mid_start_archive" }),
            )
            .await
    };

    let ((st_commit, commit_err), (st_arch, _)) = tokio::join!(commit_fut, archive_fut);
    assert_eq!(st_arch, StatusCode::OK);
    assert_eq!(st_commit, StatusCode::CONFLICT, "{commit_err}");
    assert_eq!(commit_err["error"]["code"], "room_archived");

    let log_text = fs::read_to_string(&af_log).expect("read af log");
    assert!(
        log_text.contains("CMD:abort --run af-run-comp-999"),
        "compensation must invoke af abort with real af_run_id, got:\n{log_text}"
    );
    assert!(
        !log_text.contains("CMD:abort --run del_"),
        "compensation must never pass delegation_id to af abort:\n{log_text}"
    );

    let all_rows = db
        .list_af_delegations(Some("proj-comp"), None)
        .expect("list delegations");
    let cancelled = all_rows
        .iter()
        .find(|r| r.af_run_id.as_deref() == Some("af-run-comp-999"))
        .expect("delegation row recorded");
    assert_eq!(cancelled.status, "CANCELLED");
    let receipt = cancelled
        .receipt_json
        .clone()
        .expect("cancelled receipt json");
    assert_eq!(receipt["originKind"], "room");
    assert_eq!(receipt["originRoomId"], "room-comp");
    assert_eq!(receipt["originCardId"], card_id);
    assert_eq!(receipt["reason"], "card_settlement_failed");

    let (st_del_arch, del_arch_err) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-comp/delegate-af",
            json!({
                "projectId": "proj-comp",
                "task": "Direct delegate on archived room must fail"
            }),
        )
        .await;
    assert_eq!(st_del_arch, StatusCode::CONFLICT, "{del_arch_err}");
    assert_eq!(del_arch_err["error"]["code"], "room_archived");
}

const SUBMIT_AF_RUN: &str = "af-run-wp11";
const SUBMIT_BOT: &str = "bot-wp11";
const SUBMIT_PROJECT: &str = "proj-wp11";
const SUBMIT_TASK: &str = "Implement the wp11 feature";

fn expected_request_id(run_id: &str, step_id: &str) -> String {
    let namespace = Uuid::parse_str(af_protocol::AF_DELEGATION_REQUEST_ID_NAMESPACE)
        .expect("namespace is a uuid");
    Uuid::new_v5(&namespace, format!("{run_id}:{step_id}").as_bytes()).to_string()
}

fn read_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(ToString::to_string)
        .collect()
}

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

fn fake_af_script(root: &Path, cmd_log: &Path, start_log: &Path) -> String {
    let root = root.display();
    format!(
        r#"#!/bin/sh
set -eu
cmd="${{1:-}}"
printf '%s\n' "$cmd" >> "{cmd_log}"
case "$cmd" in
  host)
    if [ -f "{root}/hold-host" ]; then
      : > "{root}/host-entered"
      while [ ! -f "{root}/host-release" ]; do
        sleep 0.02
      done
    fi
    if [ -f "{root}/host-unavailable" ]; then
      exit 1
    fi
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    if [ -f "{root}/self-delete" ]; then
      rm -f "$0"
    fi
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
    exit 0
    ;;
  start)
    rid=""
    prev=""
    for a in "$@"; do
      if [ "$prev" = "--request-id" ]; then
        rid="$a"
      fi
      prev="$a"
    done
    printf '%s\n' "$prev" >> "{root}/task.log"
    printf '%s\n' "$rid" >> "{start_log}"
    if [ -f "{root}/refuse" ]; then
      cat "{root}/refuse" >&2
      exit 3
    fi
    if [ -f "{root}/hang-first" ] && ! grep -qx "$rid" "{root}/seen" 2>/dev/null; then
      printf '%s\n' "$rid" >> "{root}/seen"
      exec sleep 3
    fi
    if [ -f "{root}/no-run-id" ]; then
      exit 0
    fi
    printf '%s\n' '{{"run":"{run}","branch":"af/wp11","worktree":"{root}/wt"}}'
    exit 0
    ;;
  status)
    sub_proj=""
    sub_prev=""
    sub_mode=board
    sub_after=""
    for a in "$@"; do
      if [ "$sub_prev" = "--project" ]; then sub_proj="$a"; fi
      if [ "$sub_prev" = "--after-seq" ]; then sub_after="$a"; fi
      if [ "$a" = "--summary" ]; then sub_mode=summary; fi
      if [ "$a" = "--watch" ]; then sub_mode=watch; fi
      sub_prev="$a"
    done
    printf '%s\n' "$*" >> "{root}/status-args.log"
    if [ -f "{root}/status-done" ]; then
      case "$sub_mode" in
        summary)
          printf '%s\n' started >> "{root}/summary-started.log"
          if [ -f "{root}/summary-gate" ]; then
            while [ -f "{root}/summary-gate" ]; do sleep 0.01; done
          elif [ -f "{root}/summary-slow" ]; then
            sleep 0.15
          fi
          if [ -f "{root}/summary-unavailable" ]; then
            exit 1
          fi
          if [ -f "{root}/summary-malformed" ]; then
            printf '%s\n' '{{"summary":{{"sha":"cb98b60d3e83165203ce66ab856d97a4c275c030","base_oid":"cb98b60d3e83165203ce66ab856d97a4c275c030"}}}}'
            exit 0
          fi
          printf '%s\n' '{{"summary":{{"sha":"cb98b60d3e83165203ce66ab856d97a4c275c030","base_oid":"cb98b60d3e83165203ce66ab856d97a4c275c030","verify":[]}}}}'
          ;;
        watch)
          if [ -f "{root}/watch-mode" ]; then
            wm=$(cat "{root}/watch-mode")
            case "$wm" in
              stuck)
                printf '%s\n' '{run_created}'
                printf '%s\n' 'status --watch: max events reached at seq 1000 -- resume with --after-seq 1000' >&2
                exit 1
                ;;
              endless)
                wn=0
                if [ -f "{root}/watch-count" ]; then wn=$(cat "{root}/watch-count"); fi
                wn=$((wn + 1))
                printf '%s' "$wn" > "{root}/watch-count"
                printf '%s\n' '{run_created}'
                printf 'status --watch: max events reached at seq %s -- resume with --after-seq %s\n' "$((wn * 10))" "$((wn * 10))" >&2
                exit 1
                ;;
              rc2)
                printf '%s\n' 'boom' >&2
                exit 2
                ;;
              slowendless)
                wn=0
                if [ -f "{root}/watch-count" ]; then wn=$(cat "{root}/watch-count"); fi
                wn=$((wn + 1))
                printf '%s' "$wn" > "{root}/watch-count"
                sleep 0.15
                printf '%s\n' '{run_created}'
                printf 'status --watch: max events reached at seq %s -- resume with --after-seq %s\n' "$((wn * 10))" "$((wn * 10))" >&2
                exit 1
                ;;
              slowpaged)
                if [ -z "$sub_after" ]; then
                  sleep 0.5
                  printf '%s\n' '{run_created}'
                  printf '%s\n' 'status --watch: max events reached at seq 1000 -- resume with --after-seq 1000' >&2
                  exit 1
                fi
                printf '%s\n' '{run_done}'
                exit 0
                ;;
              slowdone)
                printf '%s\n' started >> "{root}/watch-started.log"
                if [ -f "{root}/slowdone-gate" ]; then
                  while [ -f "{root}/slowdone-gate" ]; do sleep 0.01; done
                else
                  sleep 0.4
                fi
                printf '%s\n' '{run_done}'
                exit 0
                ;;
            esac
          fi
          if [ -f "{root}/watch-paged" ] && [ -z "$sub_after" ]; then
            printf '%s\n' '{run_created}'
            printf '%s\n' 'status --watch: max events reached at seq 1000 -- resume with --after-seq 1000' >&2
            exit 1
          fi
          printf '%s\n' '{run_done}'
          ;;
        *)
          if [ -f "{root}/board-slow" ]; then
            printf '%s\n' started >> "{root}/board-started.log"
            sleep 0.4
          fi
          printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run}","desired":"done","card_state":"DONE"}}]}}\n' "$sub_proj"
          ;;
      esac
      exit 0
    fi
    if [ -f "{root}/status-failed" ]; then
      printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run}","desired":"failed","card_state":"FAILED","reason":"boom"}}]}}\n' "$sub_proj"
    else
      printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run}","desired":"live","card_state":"RUNNING","waiting_on":"none"}}]}}\n' "$sub_proj"
    fi
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
"#,
        cmd_log = cmd_log.display(),
        start_log = start_log.display(),
        run = SUBMIT_AF_RUN,
        run_done = fake_run_done_line(SUBMIT_AF_RUN),
        run_created = fake_run_created_line(SUBMIT_AF_RUN),
    )
}

async fn assert_holds(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..40 {
        assert!(holds(), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct SubmitRig {
    root: PathBuf,
    data_dir: PathBuf,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    start_log: PathBuf,
    cmd_log: PathBuf,
}

impl SubmitRig {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("af-wp11-{}", Uuid::new_v4()));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("create data dir");
        fs::create_dir_all(&repo_dir).expect("create repo dir");
        init_git_repo_with_fixed_commit(&repo_dir);
        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        db.create_project(&json!({
            "id": SUBMIT_PROJECT,
            "name": "WP11 Repo",
            "path": repo_dir.display().to_string(),
            "defaultBranch": "main"
        }))
        .expect("create project");
        db.create_bot(&json!({
            "botId": SUBMIT_BOT,
            "slug": "wp11",
            "displayName": "위임 봇",
            "role": "coding",
            "agentHarness": "codex"
        }))
        .expect("create bot");
        let rig = Self {
            start_log: root.join("start.log"),
            cmd_log: root.join("cmd.log"),
            root,
            data_dir,
            db,
            realtime: Arc::new(Batch4State::default()),
        };
        rig.install_fake_af();
        rig
    }

    fn flag(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn install_fake_af(&self) {
        let body = fake_af_script(&self.root, &self.cmd_log, &self.start_log);
        let af_bin = self.root.join(format!("fake-af-{}.sh", Uuid::new_v4()));
        fs::write(&af_bin, body).expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        fs::write(
            self.data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");
    }

    fn bot_params(&self) -> AfDelegationParams {
        self.params(DelegationOrigin::Bot {
            bot_id: SUBMIT_BOT.to_string(),
            conversation_id: None,
        })
    }

    fn room_params(&self) -> AfDelegationParams {
        self.params(DelegationOrigin::Room {
            room_id: "room-wp11".to_string(),
            card_id: None,
            bot_id: SUBMIT_BOT.to_string(),
        })
    }

    fn params(&self, origin: DelegationOrigin) -> AfDelegationParams {
        AfDelegationParams {
            origin,
            project: Some(self.db.get_project(SUBMIT_PROJECT).expect("project")),
            title: "wp11".to_string(),
            task: SUBMIT_TASK.to_string(),
            branch_name: "af/wp11".to_string(),
            provider: None,
            composition: None,
            model: None,
            effort: None,
            managed: false,
            taint: false,
            approval_binding: None,
            target_paths: None,
        }
    }

    async fn submit(&self, params: AfDelegationParams) -> AfDelegationOutcome {
        let (tx, rx) = watch::channel(false);
        let outcome =
            start_af_delegation(&self.db, &self.realtime, &self.data_dir, params, Some(rx)).await;
        let _ = tx.send(true);
        outcome
    }

    async fn crash_after_af_start(&self, params: AfDelegationParams) {
        fs::write(self.flag("hang-first"), "").expect("write hang flag");
        let db = Arc::clone(&self.db);
        let realtime = Arc::clone(&self.realtime);
        let data_dir = self.data_dir.clone();
        let attempt = tokio::spawn(async move {
            start_af_delegation(&db, &realtime, &data_dir, params, None).await
        });
        let start_log = self.start_log.clone();
        wait_until("first af start", || !read_lines(&start_log).is_empty()).await;
        attempt.abort();
        let _ = attempt.await;
        fs::remove_file(self.flag("hang-first")).expect("remove hang flag");
    }

    fn restart(&self) -> watch::Sender<bool> {
        let (tx, rx) = watch::channel(false);
        resume_active_af_delegations_on_boot(
            Arc::clone(&self.db),
            Arc::clone(&self.realtime),
            self.data_dir.clone(),
            Some(rx),
        );
        tx
    }

    fn delegations(&self) -> Vec<af_desk_db::AfDelegationRecord> {
        self.db
            .list_af_delegations(Some(SUBMIT_PROJECT), None)
            .expect("list delegations")
    }

    fn only_delegation(&self) -> af_desk_db::AfDelegationRecord {
        let mut rows = self.delegations();
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }

    async fn wait_status(
        &self,
        delegation_id: &str,
        status: &str,
    ) -> af_desk_db::AfDelegationRecord {
        let db = Arc::clone(&self.db);
        let id = delegation_id.to_string();
        let want = status.to_string();
        wait_until(&format!("delegation {status}"), || {
            db.get_af_delegation(&id).expect("read").status == want
        })
        .await;
        self.db.get_af_delegation(delegation_id).expect("read")
    }

    async fn wait_leaves_pending(&self, delegation_id: &str) -> af_desk_db::AfDelegationRecord {
        let db = Arc::clone(&self.db);
        let id = delegation_id.to_string();
        wait_until("delegation to leave PENDING", || {
            db.get_af_delegation(&id).expect("read").status != "PENDING"
        })
        .await;
        self.db.get_af_delegation(delegation_id).expect("read")
    }

    fn set_flag_without_epoch(&self, key: &str, value: &str) {
        let key = key.to_string();
        let value = value.to_string();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 0) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [&key, &value],
                )
                .map_err(af_desk_db::DbError::from)
            })
            .expect("set flag");
    }

    fn approval_status(&self, approval_id: &str) -> String {
        let id = approval_id.to_string();
        self.db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&id],
                    |r| r.get::<_, String>(0),
                )
                .map_err(af_desk_db::DbError::from)
            })
            .expect("approval status")
    }

    fn create_approved(
        &self,
        run_id: &str,
        step_id: &str,
        repo_id: &str,
        task: &str,
    ) -> (String, i64) {
        let created = self
            .db
            .create_bot_approval_bound(CreateBotApprovalBoundInput {
                bot_id: SUBMIT_BOT,
                run_id,
                action_id: step_id,
                action_class: "af_delegate",
                reversible: false,
                tainted: false,
                payload_sha256: &af_desk_db::af_delegate_payload_sha256(repo_id, task),
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let approval_id = created["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string();
        self.db
            .approve_bot_approval_only(SUBMIT_BOT, &approval_id, "local-human")
            .expect("approve");
        (
            approval_id,
            created["policyEpoch"].as_i64().expect("policyEpoch"),
        )
    }

    fn binding(
        &self,
        approval: &(String, i64),
        run_id: &str,
        step_id: &str,
    ) -> AfDelegationApprovalBinding {
        AfDelegationApprovalBinding {
            approval_id: approval.0.clone(),
            actor: "local-human".to_string(),
            run_id: run_id.to_string(),
            step_id: step_id.to_string(),
            payload_sha256: af_desk_db::af_delegate_payload_sha256(SUBMIT_PROJECT, SUBMIT_TASK),
            policy_epoch: approval.1,
            allow_pending_improvement: false,
            expected_head_sha: None,
        }
    }

    fn seed_unsubmitted_delegation(&self, step_id: &str) -> af_desk_db::AfDelegationRecord {
        let run_id = format!("bot:{SUBMIT_BOT}:{step_id}");
        self.db
            .submit_af_delegation(
                &CreateAfDelegationInput {
                    delegation_id: None,
                    request_id: af_protocol::af_delegation_request_id(&run_id, step_id),
                    bot_id: SUBMIT_BOT.to_string(),
                    run_id,
                    step_id: step_id.to_string(),
                    repo_id: SUBMIT_PROJECT.to_string(),
                    task: "Implement the wp11 feature".to_string(),
                    taint: false,
                    af_run_id: None,
                    status: af_desk_db::AF_DELEGATION_STATUS_PENDING.to_string(),
                    receipt_json: Some(json!({
                        "originKind": "bot",
                        "originBotId": SUBMIT_BOT,
                    })),
                },
                &json!({ "startBody": {
                    "project": SUBMIT_PROJECT,
                    "requestId": "replaced-on-resubmit",
                    "origin": format!("bot:{step_id}"),
                    "title": "wp11",
                    "task": "Implement the wp11 feature",
                    "managed": false,
                }}),
                None,
            )
            .expect("seed unsubmitted delegation")
    }
}

impl Drop for SubmitRig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn reason_code(rec: &af_desk_db::AfDelegationRecord) -> String {
    rec.receipt_json
        .as_ref()
        .and_then(|r| r["fallbackReasonCode"].as_str())
        .unwrap_or_default()
        .to_string()
}

async fn assert_request_id_is_stable_across_crash_and_resubmit(
    rig: &SubmitRig,
    params: AfDelegationParams,
) {
    rig.crash_after_af_start(params).await;
    let persisted = rig.only_delegation();
    assert_eq!(persisted.status, "PENDING");
    assert_eq!(
        persisted.request_id,
        expected_request_id(&persisted.run_id, &persisted.step_id)
    );
    assert!(
        !persisted.run_id.contains(&persisted.request_id)
            && !persisted.step_id.contains(&persisted.request_id),
        "run key and step id must not be built from the request id: {persisted:?}"
    );
    let state = rig
        .db
        .get_af_delegation_submit_state(&persisted.delegation_id)
        .expect("submit state");
    assert!(state.start_attempted);
    assert_eq!(
        read_lines(&rig.start_log),
        vec![persisted.request_id.clone()]
    );

    let stop = rig.restart();
    let running = rig.wait_status(&persisted.delegation_id, "RUNNING").await;
    let _ = stop.send(true);
    assert_eq!(running.request_id, persisted.request_id);
    assert_eq!(
        read_lines(&rig.start_log),
        vec![persisted.request_id.clone(), persisted.request_id.clone()],
        "resubmit must reuse the persisted request id"
    );
}

#[tokio::test]
async fn submit_request_id_is_stable_across_crash_and_resubmit_for_bot_origin() {
    let rig = SubmitRig::new();
    assert_request_id_is_stable_across_crash_and_resubmit(&rig, rig.bot_params()).await;
}

#[tokio::test]
async fn submit_request_id_is_stable_across_crash_and_resubmit_for_cardless_room_delegation() {
    let rig = SubmitRig::new();
    assert_request_id_is_stable_across_crash_and_resubmit(&rig, rig.room_params()).await;
}

#[tokio::test]
async fn resubmit_waits_while_the_estop_flag_is_on_and_resumes_when_it_clears() {
    let rig = SubmitRig::new();
    let seeded = rig.seed_unsubmitted_delegation("step-e1");
    rig.set_flag_without_epoch("estop", "true");

    let stop = rig.restart();
    assert_holds("a flagged estop must hold the resubmit", || {
        rig.db
            .get_af_delegation(&seeded.delegation_id)
            .expect("read")
            .status
            == "PENDING"
            && read_lines(&rig.cmd_log).is_empty()
    })
    .await;

    rig.set_flag_without_epoch("estop", "false");
    rig.wait_status(&seeded.delegation_id, "RUNNING").await;
    let _ = stop.send(true);
    assert_eq!(read_lines(&rig.start_log).len(), 1);
}

async fn submit_while_host_id_resolves(rig: &SubmitRig, interfere: impl FnOnce()) {
    fs::write(rig.flag("hold-host"), "").expect("write flag");
    let entered = rig.flag("host-entered");
    let release = rig.flag("host-release");
    let submit = async { rig.submit(rig.bot_params()).await };
    let interference = async {
        while !entered.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        interfere();
        fs::write(&release, "").expect("release host");
    };
    let (outcome, ()) = tokio::join!(submit, interference);
    assert_eq!(rejection_code(outcome), "estop_active");
    assert!(
        read_lines(&rig.start_log).is_empty(),
        "af start must not run after the estop changed while the host id was resolving"
    );
    let failed = rig.only_delegation();
    assert_eq!(failed.status, "FAILED");
    assert_eq!(reason_code(&failed), "estop_active");
}

#[tokio::test]
async fn estop_flag_raised_while_the_host_id_resolves_blocks_af_start() {
    let rig = SubmitRig::new();
    submit_while_host_id_resolves(&rig, || rig.set_flag_without_epoch("estop", "true")).await;
}

#[tokio::test]
async fn estop_raised_and_cleared_while_the_host_id_resolves_blocks_af_start() {
    let rig = SubmitRig::new();
    submit_while_host_id_resolves(&rig, || {
        rig.db.set_estop(true).expect("estop on");
        rig.db.set_estop(false).expect("estop off");
    })
    .await;
}

#[tokio::test]
async fn resubmit_is_blocked_when_estop_was_raised_and_cleared_after_persist() {
    let rig = SubmitRig::new();
    let seeded = rig.seed_unsubmitted_delegation("step-e3");
    rig.db.set_estop(true).expect("estop on");
    rig.db.set_estop(false).expect("estop off");

    let stop = rig.restart();
    let failed = rig.wait_leaves_pending(&seeded.delegation_id).await;
    let _ = stop.send(true);

    assert_eq!(failed.status, "FAILED", "{failed:?}");
    assert_eq!(reason_code(&failed), "estop_active");
    assert_eq!(
        failed.receipt_json.as_ref().expect("receipt")["reason"],
        "긴급 중지(E-STOP) 상태 또는 이력 때문에 af start를 부르지 않았습니다."
    );
    assert!(
        read_lines(&rig.start_log).is_empty(),
        "af start must not be called after an estop epoch change"
    );
    assert!(!read_lines(&rig.cmd_log).iter().any(|c| c == "host"));
}

#[tokio::test]
async fn failure_after_start_marker_reports_unknown_not_a_never_called_reason() {
    let rig = SubmitRig::new();
    rig.crash_after_af_start(rig.bot_params()).await;
    let persisted = rig.only_delegation();
    rig.db.set_estop(true).expect("estop on");
    rig.db.set_estop(false).expect("estop off");

    let stop = rig.restart();
    let failed = rig.wait_leaves_pending(&persisted.delegation_id).await;
    let _ = stop.send(true);

    assert_eq!(failed.status, "FAILED", "{failed:?}");
    assert_eq!(reason_code(&failed), "unknown");
    assert_eq!(read_lines(&rig.start_log).len(), 1);
}

#[tokio::test]
async fn refused_start_fails_the_delegation_and_a_refused_resubmit_reports_unknown() {
    futures_util::future::join_all(["busy", "on_hold", "queued"].into_iter().map(
        |refusal| async move {
            let rig = SubmitRig::new();
            fs::write(rig.flag("refuse"), refusal).expect("write refusal");
            let outcome = rig.submit(rig.bot_params()).await;
            let AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code,
                ..
            } = outcome
            else {
                panic!("refusal {refusal} must not delegate");
            };
            assert_eq!(fallback_reason_code, "af_start_declined", "{refusal}");
            let first = rig.only_delegation();
            assert_eq!(first.status, "FAILED", "{refusal}");
            assert_eq!(reason_code(&first), "af_start_declined", "{refusal}");
            drop(rig);

            let rig = SubmitRig::new();
            rig.crash_after_af_start(rig.bot_params()).await;
            let persisted = rig.only_delegation();
            fs::write(rig.flag("refuse"), refusal).expect("write refusal");
            let stop = rig.restart();
            let failed = rig.wait_leaves_pending(&persisted.delegation_id).await;
            let _ = stop.send(true);
            assert_eq!(failed.status, "FAILED", "{refusal}: {failed:?}");
            assert_eq!(reason_code(&failed), "unknown", "{refusal}");
            assert_eq!(read_lines(&rig.start_log).len(), 2, "{refusal}");
        },
    ))
    .await;
}

#[tokio::test]
async fn active_estop_refuses_a_new_delegation_with_the_korean_reason_and_no_af_start() {
    let rig = SubmitRig::new();
    rig.db.set_estop(true).expect("estop on");

    let outcome = rig.submit(rig.bot_params()).await;

    let AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code,
        reason,
        ..
    } = outcome
    else {
        panic!("an active estop must not delegate");
    };
    assert_eq!(fallback_reason_code, "estop_active");
    assert_eq!(
        reason,
        "긴급 중지(E-STOP)가 활성화되어 코딩 위임을 시작할 수 없습니다."
    );
    assert!(read_lines(&rig.start_log).is_empty());
}

#[tokio::test]
async fn missing_host_id_never_calls_af_start() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("host-unavailable"), "").expect("write flag");

    let outcome = rig.submit(rig.bot_params()).await;

    let AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code,
        ..
    } = outcome
    else {
        panic!("a missing host id must not delegate");
    };
    assert_eq!(fallback_reason_code, "host_id_unavailable");
    assert_eq!(reason_code(&rig.only_delegation()), "host_id_unavailable");
    assert!(read_lines(&rig.start_log).is_empty());
}

async fn submit_with(rig: &SubmitRig, binding: AfDelegationApprovalBinding) -> AfDelegationOutcome {
    let mut params = rig.bot_params();
    params.approval_binding = Some(binding);
    rig.submit(params).await
}

fn rejection_code(outcome: AfDelegationOutcome) -> &'static str {
    match outcome {
        AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code,
            ..
        } => fallback_reason_code,
        AfDelegationOutcome::Delegated { .. } => panic!("the delegation must be rejected"),
    }
}

fn run_state(rig: &SubmitRig, run_id: &str) -> String {
    let id = run_id.to_string();
    rig.db
        .with_conn(|conn| {
            conn.query_row("SELECT state FROM bot_runs WHERE run_id = ?1", [&id], |r| {
                r.get::<_, String>(0)
            })
            .map_err(af_desk_db::DbError::from)
        })
        .expect("run state")
}

#[tokio::test]
async fn approval_is_consumed_once_and_only_for_its_own_delegation() {
    let rig = SubmitRig::new();

    let own = rig.create_approved("run-own", "step-own", SUBMIT_PROJECT, SUBMIT_TASK);
    let AfDelegationOutcome::Delegated { request_id, .. } =
        submit_with(&rig, rig.binding(&own, "run-own", "step-own")).await
    else {
        panic!("a bound approval must delegate");
    };
    assert_eq!(request_id, expected_request_id("run-own", "step-own"));
    assert_eq!(rig.approval_status(&own.0), "consumed");
    assert_eq!(read_lines(&rig.start_log), vec![request_id.clone()]);

    rig.db
        .create_bot_run(
            SUBMIT_BOT,
            &json!({ "domain": "custom", "runId": "run-other" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create run");
    let other = rig.create_approved("run-other", "step-other", SUBMIT_PROJECT, SUBMIT_TASK);
    assert_eq!(run_state(&rig, "run-other"), "WAITING_APPROVAL");
    let wrong_delegation = rig.binding(&other, "run-new", "step-new");
    assert_eq!(
        rejection_code(submit_with(&rig, wrong_delegation).await),
        "approval_binding_mismatch"
    );
    assert_eq!(rig.approval_status(&other.0), "denied");
    assert_eq!(run_state(&rig, "run-other"), "CANCELLED");

    let tampered_task = rig.create_approved("run-t", "step-t", SUBMIT_PROJECT, "a different task");
    assert_eq!(
        rejection_code(submit_with(&rig, rig.binding(&tampered_task, "run-t", "step-t")).await),
        "approval_binding_mismatch"
    );
    assert_eq!(rig.approval_status(&tampered_task.0), "denied");

    let tampered_repo = rig.create_approved("run-r", "step-r", "proj-elsewhere", SUBMIT_TASK);
    assert_eq!(
        rejection_code(submit_with(&rig, rig.binding(&tampered_repo, "run-r", "step-r")).await),
        "approval_binding_mismatch"
    );
    assert_eq!(rig.approval_status(&tampered_repo.0), "denied");

    let stale_epoch = rig.create_approved("run-e", "step-e", SUBMIT_PROJECT, SUBMIT_TASK);
    let mut wrong_epoch = rig.binding(&stale_epoch, "run-e", "step-e");
    wrong_epoch.policy_epoch += 1;
    assert_eq!(
        rejection_code(submit_with(&rig, wrong_epoch).await),
        "approval_binding_mismatch"
    );
    assert_eq!(rig.approval_status(&stale_epoch.0), "denied");

    assert_eq!(
        rejection_code(submit_with(&rig, rig.binding(&own, "run-own", "step-own")).await),
        "approval_already_consumed_or_mismatched"
    );
    assert_eq!(read_lines(&rig.start_log), vec![request_id]);
    assert_eq!(rig.delegations().len(), 1);
}

#[tokio::test]
async fn a_dash_leading_task_keeps_its_approval_hash_and_reaches_af_as_text() {
    futures_util::future::join_all(
        [
            "- fix login\n- add tests",
            "--exec-arg=--dangerously-skip-permissions",
        ]
        .into_iter()
        .map(|task| async move {
            let sent = format!("할 일:\n{task}");
            let approved_hash = af_desk_db::af_delegate_payload_sha256(SUBMIT_PROJECT, task);
            assert_ne!(
                approved_hash,
                af_desk_db::af_delegate_payload_sha256(SUBMIT_PROJECT, &sent),
                "{task}"
            );

            let rig = SubmitRig::new();
            let approval = rig.create_approved("run-dash", "step-dash", SUBMIT_PROJECT, task);
            let dash_params = || {
                let mut binding = rig.binding(&approval, "run-dash", "step-dash");
                binding.payload_sha256 = approved_hash.clone();
                let mut params = rig.bot_params();
                params.task = task.to_string();
                params.approval_binding = Some(binding);
                params
            };
            let AfDelegationOutcome::Delegated { request_id, .. } = rig.submit(dash_params()).await
            else {
                panic!("the approved task must delegate: {task}");
            };
            assert_eq!(
                request_id,
                expected_request_id("run-dash", "step-dash"),
                "{task}"
            );
            assert_eq!(rig.approval_status(&approval.0), "consumed", "{task}");
            assert_eq!(
                rig.only_delegation().task_sha256,
                format!("{:x}", Sha256::digest(task.as_bytes())),
                "{task}"
            );
            assert_eq!(
                fs::read_to_string(rig.flag("task.log")).expect("task log"),
                format!("{sent}\n"),
                "{task}"
            );
            assert_eq!(
                rejection_code(rig.submit(dash_params()).await),
                "approval_already_consumed_or_mismatched",
                "{task}"
            );
            assert_eq!(read_lines(&rig.start_log), vec![request_id], "{task}");

            let restarted = SubmitRig::new();
            let mut params = restarted.bot_params();
            params.task = task.to_string();
            assert_request_id_is_stable_across_crash_and_resubmit(&restarted, params).await;
            assert_eq!(
                restarted.only_delegation().task_sha256,
                format!("{:x}", Sha256::digest(task.as_bytes())),
                "{task}"
            );
            assert_eq!(
                fs::read_to_string(restarted.flag("task.log")).expect("task log"),
                format!("{sent}\n{sent}\n"),
                "{task}"
            );
        }),
    )
    .await;
}

#[tokio::test]
async fn unapproved_and_foreign_class_approvals_are_never_consumed_or_denied() {
    let rig = SubmitRig::new();

    let pending = rig
        .db
        .create_bot_approval_bound(CreateBotApprovalBoundInput {
            bot_id: SUBMIT_BOT,
            run_id: "run-p",
            action_id: "step-p",
            action_class: "af_delegate",
            reversible: false,
            tainted: false,
            payload_sha256: &af_desk_db::af_delegate_payload_sha256(SUBMIT_PROJECT, SUBMIT_TASK),
            ttl_sec: 600,
            channel: None,
        })
        .expect("create pending approval");
    let pending_id = pending["approvalId"].as_str().expect("id").to_string();
    let epoch = pending["policyEpoch"].as_i64().expect("epoch");
    assert_eq!(
        rejection_code(
            submit_with(
                &rig,
                rig.binding(&(pending_id.clone(), epoch), "run-p", "step-p")
            )
            .await
        ),
        "approval_already_consumed_or_mismatched"
    );
    assert_eq!(rig.approval_status(&pending_id), "pending");

    let foreign = rig
        .db
        .create_bot_approval_bound(CreateBotApprovalBoundInput {
            bot_id: SUBMIT_BOT,
            run_id: "run-f",
            action_id: "step-f",
            action_class: "write_external",
            reversible: false,
            tainted: false,
            payload_sha256: &"b".repeat(64),
            ttl_sec: 600,
            channel: None,
        })
        .expect("create foreign approval");
    let foreign_id = foreign["approvalId"].as_str().expect("id").to_string();
    rig.db
        .approve_bot_approval_only(SUBMIT_BOT, &foreign_id, "local-human")
        .expect("approve");
    let foreign_epoch = foreign["policyEpoch"].as_i64().expect("epoch");
    assert_eq!(
        rejection_code(
            submit_with(
                &rig,
                rig.binding(&(foreign_id.clone(), foreign_epoch), "run-x", "step-x")
            )
            .await
        ),
        "approval_not_bound_to_delegation"
    );
    assert_eq!(rig.approval_status(&foreign_id), "approved");
    assert!(read_lines(&rig.start_log).is_empty());
}

#[tokio::test]
async fn consumed_approval_cannot_be_reused_by_a_delegation() {
    let rig = SubmitRig::new();
    let approval = rig.create_approved("run-dup", "step-dup", SUBMIT_PROJECT, SUBMIT_TASK);
    let consumed = rig
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_approvals SET status = 'consumed', consumed_at = approved_at \
                 WHERE approval_id = ?1 AND status = 'approved'",
                [&approval.0],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("mark the approval consumed");
    assert_eq!(consumed, 1);

    assert_eq!(
        rejection_code(submit_with(&rig, rig.binding(&approval, "run-dup", "step-dup")).await),
        "approval_already_consumed_or_mismatched"
    );
    assert!(read_lines(&rig.start_log).is_empty());
    assert!(rig.delegations().is_empty());

    let second = rig.create_approved("run-dup2", "step-dup2", SUBMIT_PROJECT, SUBMIT_TASK);
    assert!(matches!(
        submit_with(&rig, rig.binding(&second, "run-dup2", "step-dup2")).await,
        AfDelegationOutcome::Delegated { .. }
    ));
    let reuse = rig
        .db
        .consume_bot_approval_cas(af_desk_db::write_bots::ConsumeBotApprovalInput {
            bot_id: SUBMIT_BOT,
            approval_id: &second.0,
            decision: "approve",
            run_id: None,
            step_id: None,
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: None,
            actor: "local-human",
        });
    assert!(
        reuse.is_err(),
        "a submitted approval cannot be consumed again"
    );
    assert_eq!(read_lines(&rig.start_log).len(), 1);
}

#[tokio::test]
async fn concurrent_submissions_with_one_approval_start_af_once() {
    let rig = SubmitRig::new();
    let approval = rig.create_approved("run-race", "step-race", SUBMIT_PROJECT, SUBMIT_TASK);

    let (first, second) = tokio::join!(
        submit_with(&rig, rig.binding(&approval, "run-race", "step-race")),
        submit_with(&rig, rig.binding(&approval, "run-race", "step-race"))
    );

    let (delegated, rejected): (Vec<_>, Vec<_>) = [first, second]
        .into_iter()
        .partition(|o| matches!(o, AfDelegationOutcome::Delegated { .. }));
    assert_eq!(delegated.len(), 1);
    assert_eq!(
        rejection_code(rejected.into_iter().next().expect("one rejection")),
        "approval_already_consumed_or_mismatched"
    );
    assert_eq!(read_lines(&rig.start_log).len(), 1);
    assert_eq!(rig.delegations().len(), 1);
    assert_eq!(rig.approval_status(&approval.0), "consumed");
}

#[tokio::test]
async fn approval_consumption_and_delegation_row_commit_in_one_transaction() {
    let rig = SubmitRig::new();
    let approval = rig.create_approved("run-atomic", "step-atomic", SUBMIT_PROJECT, SUBMIT_TASK);
    rig.db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: None,
            request_id: expected_request_id("run-atomic", "step-atomic"),
            bot_id: SUBMIT_BOT.to_string(),
            run_id: "run-blocker".to_string(),
            step_id: "step-blocker".to_string(),
            repo_id: SUBMIT_PROJECT.to_string(),
            task: "occupies the request id".to_string(),
            taint: false,
            af_run_id: None,
            status: af_desk_db::AF_DELEGATION_STATUS_FAILED.to_string(),
            receipt_json: None,
        })
        .expect("seed colliding row");

    assert_eq!(
        rejection_code(
            submit_with(&rig, rig.binding(&approval, "run-atomic", "step-atomic")).await
        ),
        "delegation_persist_failed"
    );

    assert_eq!(rig.approval_status(&approval.0), "approved");
    assert!(read_lines(&rig.start_log).is_empty());
}

#[tokio::test]
async fn estop_pauses_the_poller_and_never_aborts_the_af_run() {
    let rig = SubmitRig::new();
    let AfDelegationOutcome::Delegated {
        delegation_id,
        af_run_id,
        request_id,
        project_id,
        project_name,
        project_path,
        ..
    } = rig.submit(rig.bot_params()).await
    else {
        panic!("delegation must start");
    };
    let status_calls = |rig: &SubmitRig| {
        read_lines(&rig.cmd_log)
            .iter()
            .filter(|c| c.as_str() == "status")
            .count()
    };
    rig.db.set_estop(true).expect("estop on");
    fs::write(rig.flag("status-failed"), "").expect("write flag");
    let before = status_calls(&rig);

    let (stop, rx) = watch::channel(false);
    let poller = tokio::spawn(poll_af_delegation_until_terminal(
        AfDelegationPollContext {
            db: Arc::clone(&rig.db),
            realtime: Arc::clone(&rig.realtime),
            data_dir: rig.data_dir.clone(),
            project_id,
            project_name,
            project_path,
            delegation_id: delegation_id.clone(),
            request_id,
            af_run_id,
            initial_status: "RUNNING".to_string(),
            initial_branch: None,
            initial_worktree: None,
            origin: DelegationOrigin::Bot {
                bot_id: SUBMIT_BOT.to_string(),
                conversation_id: None,
            },
            shutdown_rx: Some(rx),
        },
        Duration::from_millis(40),
        Duration::from_secs(60),
        Duration::from_secs(120),
    ));
    assert_holds("the poller must stay idle while estop is on", || {
        rig.db
            .get_af_delegation(&delegation_id)
            .expect("read")
            .status
            == "RUNNING"
            && status_calls(&rig) == before
    })
    .await;

    rig.db.set_estop(false).expect("estop off");
    rig.wait_status(&delegation_id, "FAILED").await;
    let _ = stop.send(true);
    let _ = poller.await;
    assert!(
        !read_lines(&rig.cmd_log).iter().any(|c| c == "abort"),
        "estop must not abort the af run"
    );
}

async fn spawn_rig_poller(
    rig: &SubmitRig,
    max_wait: Duration,
    run_done_budget: Duration,
) -> (String, watch::Sender<bool>, tokio::task::JoinHandle<()>) {
    let AfDelegationOutcome::Delegated {
        delegation_id,
        af_run_id,
        request_id,
        project_id,
        project_name,
        project_path,
        ..
    } = rig.submit(rig.bot_params()).await
    else {
        panic!("delegation must start");
    };
    let (stop, rx) = watch::channel(false);
    let poller = tokio::spawn(poll_af_delegation_until_terminal(
        AfDelegationPollContext {
            db: Arc::clone(&rig.db),
            realtime: Arc::clone(&rig.realtime),
            data_dir: rig.data_dir.clone(),
            project_id,
            project_name,
            project_path,
            delegation_id: delegation_id.clone(),
            request_id,
            af_run_id,
            initial_status: "RUNNING".to_string(),
            initial_branch: None,
            initial_worktree: None,
            origin: DelegationOrigin::Bot {
                bot_id: SUBMIT_BOT.to_string(),
                conversation_id: None,
            },
            shutdown_rx: Some(rx),
        },
        Duration::from_millis(40),
        max_wait,
        run_done_budget,
    ));
    (delegation_id, stop, poller)
}

async fn settle_rig_delegation_with_poller(rig: &SubmitRig, max_wait: Duration) -> String {
    let (delegation_id, stop, poller) =
        spawn_rig_poller(rig, max_wait, Duration::from_secs(120)).await;
    let settled = tokio::time::timeout(Duration::from_secs(30), poller).await;
    let _ = stop.send(true);
    assert!(settled.is_ok(), "the poller must settle the delegation");
    delegation_id
}

fn status_arg_lines(rig: &SubmitRig) -> Vec<String> {
    fs::read_to_string(rig.root.join("status-args.log"))
        .unwrap_or_default()
        .lines()
        .map(ToString::to_string)
        .collect()
}

fn watch_calls_before_second_summary(rig: &SubmitRig) -> Option<usize> {
    let lines = status_arg_lines(rig);
    let mut summaries = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains("--summary"))
        .map(|(i, _)| i);
    let first = summaries.next()?;
    let second = summaries.next()?;
    Some(
        lines[first..second]
            .iter()
            .filter(|l| l.contains("--watch"))
            .count(),
    )
}

async fn wait_for_second_verification(rig: &SubmitRig) -> usize {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Some(count) = watch_calls_before_second_summary(rig) {
            return count;
        }
        assert!(
            Instant::now() < deadline,
            "poller never retried verification"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn assert_unreadable_watch_is_retried_not_failed(mode: &str, expected_watch_calls: usize) {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("watch-mode"), mode).expect("write flag");
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_secs(600), Duration::from_secs(120)).await;
    let calls = wait_for_second_verification(&rig).await;
    let status = rig
        .db
        .get_af_delegation(&delegation_id)
        .expect("read")
        .status;
    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(30), poller).await;
    assert_eq!(calls, expected_watch_calls);
    assert_ne!(status, "FAILED");
    assert_ne!(status, "DONE_VERIFIED");
}

#[tokio::test]
async fn watch_cursor_that_does_not_advance_is_retried_not_failed() {
    assert_unreadable_watch_is_retried_not_failed("stuck", 2).await;
}

#[tokio::test]
async fn watch_read_error_is_retried_not_failed() {
    assert_unreadable_watch_is_retried_not_failed("rc2", 1).await;
}

#[tokio::test]
async fn exhausting_the_watch_page_cap_is_retried_not_failed() {
    assert_unreadable_watch_is_retried_not_failed("endless", 256).await;
}

#[tokio::test]
async fn estop_raised_between_watch_pages_stops_the_page_loop() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("watch-mode"), "endless").expect("write flag");
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_secs(600), Duration::from_secs(120)).await;
    let watch_calls = |rig: &SubmitRig| {
        status_arg_lines(rig)
            .iter()
            .filter(|l| l.contains("--watch"))
            .count()
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    while watch_calls(&rig) < 5 {
        assert!(Instant::now() < deadline, "watch pages never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rig.db.set_estop(true).expect("estop on");
    tokio::time::sleep(Duration::from_millis(600)).await;
    let settled = watch_calls(&rig);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(watch_calls(&rig), settled);
    assert!(settled < 256, "{settled}");
    let status = rig
        .db
        .get_af_delegation(&delegation_id)
        .expect("read")
        .status;
    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(30), poller).await;
    assert_ne!(status, "FAILED");
    assert_ne!(status, "DONE_VERIFIED");
}

fn marker_count(rig: &SubmitRig, name: &str) -> usize {
    fs::read_to_string(rig.root.join(name))
        .map(|c| c.lines().count())
        .unwrap_or(0)
}

async fn wait_for_marker(rig: &SubmitRig, name: &str, at_least: usize) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while marker_count(rig, name) < at_least {
        assert!(Instant::now() < deadline, "timed out waiting for {name}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn finish_poller(stop: watch::Sender<bool>, poller: tokio::task::JoinHandle<()>) {
    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(30), poller).await;
}

#[tokio::test]
async fn read_budget_exhaustion_is_retried_and_the_cursor_carries_over() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("watch-mode"), "slowendless").expect("write flag");
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_secs(600), Duration::from_millis(400)).await;
    let calls = wait_for_second_verification(&rig).await;
    assert!((2..=4).contains(&calls), "{calls}");
    let deadline = Instant::now() + Duration::from_secs(30);
    let resumed = loop {
        let watch_lines: Vec<String> = status_arg_lines(&rig)
            .into_iter()
            .filter(|l| l.contains("--watch"))
            .collect();
        if let Some(line) = watch_lines.get(calls) {
            break line.clone();
        }
        assert!(Instant::now() < deadline, "no second attempt watch call");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let status = rig
        .db
        .get_af_delegation(&delegation_id)
        .expect("read")
        .status;
    assert_ne!(status, "FAILED");
    finish_poller(stop, poller).await;
    assert!(
        resumed.contains("--after-seq"),
        "the next attempt must resume from the carried cursor: {resumed}"
    );
}

#[tokio::test]
async fn cursor_from_an_exhausted_budget_lets_a_long_ledger_reach_done_verified() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("watch-mode"), "slowpaged").expect("write flag");
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_secs(600), Duration::from_millis(300)).await;
    let settled = tokio::time::timeout(Duration::from_secs(30), poller).await;
    let _ = stop.send(true);
    assert!(settled.is_ok(), "attempt two must resume and finish");
    let rec = rig.db.get_af_delegation(&delegation_id).expect("read");
    assert_eq!(rec.status, "DONE_VERIFIED", "{rec:?}");
}

#[tokio::test]
async fn estop_raised_during_the_board_read_prevents_the_summary_read() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("board-slow"), "").expect("write flag");
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_secs(600), Duration::from_secs(120)).await;
    wait_for_marker(&rig, "board-started.log", 1).await;
    rig.db.set_estop(true).expect("estop on");
    tokio::time::sleep(Duration::from_millis(900)).await;
    let summaries = marker_count(&rig, "summary-started.log");
    let status = rig
        .db
        .get_af_delegation(&delegation_id)
        .expect("read")
        .status;
    finish_poller(stop, poller).await;
    assert_eq!(summaries, 0);
    assert_eq!(status, "RUNNING");
}

async fn assert_estop_during_read_blocks_finalize(
    setup: &[(&str, &str)],
    marker: &str,
    expected_final: &str,
    expected_reason: Option<&str>,
) {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    for (name, content) in setup {
        fs::write(rig.flag(name), content).expect("write flag");
    }
    let gate = if setup.iter().any(|(k, _)| *k == "summary-slow") {
        Some("summary-gate")
    } else if setup
        .iter()
        .any(|(k, v)| *k == "watch-mode" && *v == "slowdone")
    {
        Some("slowdone-gate")
    } else {
        None
    };
    if let Some(gate) = gate {
        fs::write(rig.flag(gate), "").expect("write gate");
    }
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_secs(600), Duration::from_secs(120)).await;
    wait_for_marker(&rig, marker, 1).await;
    rig.db.set_estop(true).expect("estop on");
    if let Some(gate) = gate {
        let _ = fs::remove_file(rig.flag(gate));
    }
    tokio::time::sleep(Duration::from_millis(900)).await;
    let held = rig.db.get_af_delegation(&delegation_id).expect("read");
    assert_eq!(held.status, "RUNNING", "{held:?}");
    rig.db.set_estop(false).expect("estop off");
    let deadline = Instant::now() + Duration::from_secs(30);
    let settled = loop {
        let rec = rig.db.get_af_delegation(&delegation_id).expect("read");
        if rec.status != "RUNNING" {
            break rec;
        }
        assert!(Instant::now() < deadline, "never settled after estop off");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    finish_poller(stop, poller).await;
    assert_eq!(settled.status, expected_final, "{settled:?}");
    if let Some(reason) = expected_reason {
        assert_eq!(settled.receipt_json.expect("receipt")["reason"], reason);
    }
}

#[tokio::test]
async fn estop_raised_during_the_last_watch_read_blocks_done_verified_until_cleared() {
    assert_estop_during_read_blocks_finalize(
        &[("watch-mode", "slowdone")],
        "watch-started.log",
        "DONE_VERIFIED",
        None,
    )
    .await;
}

#[tokio::test]
async fn estop_raised_during_the_summary_read_blocks_the_conditions_unmet_failure() {
    assert_estop_during_read_blocks_finalize(
        &[("summary-slow", ""), ("summary-malformed", "")],
        "summary-started.log",
        "FAILED",
        Some("summary_conditions_unmet"),
    )
    .await;
}

#[tokio::test]
async fn estop_raised_during_the_summary_read_blocks_the_max_wait_failure() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("summary-slow"), "").expect("write flag");
    fs::write(rig.flag("summary-unavailable"), "").expect("write flag");
    let (delegation_id, stop, poller) =
        spawn_rig_poller(&rig, Duration::from_millis(500), Duration::from_secs(120)).await;
    wait_for_marker(&rig, "summary-started.log", 5).await;
    rig.db.set_estop(true).expect("estop on");
    tokio::time::sleep(Duration::from_millis(900)).await;
    let held = rig.db.get_af_delegation(&delegation_id).expect("read");
    assert_eq!(held.status, "RUNNING", "{held:?}");
    rig.db.set_estop(false).expect("estop off");
    let settled = tokio::time::timeout(Duration::from_secs(30), poller).await;
    let _ = stop.send(true);
    assert!(settled.is_ok());
    let rec = rig.db.get_af_delegation(&delegation_id).expect("read");
    assert_eq!(rec.status, "FAILED", "{rec:?}");
}

#[tokio::test]
async fn run_done_line_is_resumed_across_watch_pages_until_it_is_found() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("watch-paged"), "").expect("write flag");
    let delegation_id = settle_rig_delegation_with_poller(&rig, Duration::from_secs(60)).await;
    let rec = rig.db.get_af_delegation(&delegation_id).expect("read");
    assert_eq!(rec.status, "DONE_VERIFIED", "{rec:?}");
    let expected = format!(
        "{:x}",
        Sha256::digest(fake_run_done_line(SUBMIT_AF_RUN).as_bytes())
    );
    assert_eq!(
        rec.run_done_event_sha256.as_deref(),
        Some(expected.as_str())
    );
    let calls = fs::read_to_string(rig.root.join("status-args.log")).expect("read status args");
    let watch_calls: Vec<&str> = calls.lines().filter(|l| l.contains("--watch")).collect();
    assert_eq!(watch_calls.len(), 2, "{calls}");
    assert!(!watch_calls[0].contains("--after-seq"), "{calls}");
    assert!(watch_calls[1].ends_with("--after-seq 1000"), "{calls}");
}

#[tokio::test]
async fn unreadable_summary_after_done_still_settles_the_delegation_as_failed() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("status-done"), "").expect("write flag");
    fs::write(rig.flag("summary-unavailable"), "").expect("write flag");
    let delegation_id = settle_rig_delegation_with_poller(&rig, Duration::from_millis(400)).await;
    let rec = rig.db.get_af_delegation(&delegation_id).expect("read");
    assert_eq!(rec.status, "FAILED", "{rec:?}");
    assert!(rec.run_done_event_sha256.is_none());
    assert_eq!(
        rec.receipt_json.expect("receipt")["reason"],
        "af_status_unavailable"
    );
}

#[tokio::test]
async fn boot_resume_defers_terminal_decisions_while_estop_is_on() {
    let rig = SubmitRig::new();
    let gone_dir = rig.root.join("gone-repo");
    fs::create_dir_all(&gone_dir).expect("create gone dir");
    rig.db
        .create_project(&json!({
            "id": "proj-gone",
            "name": "Gone Repo",
            "path": gone_dir.display().to_string(),
            "defaultBranch": "main"
        }))
        .expect("create gone project");
    fs::remove_dir_all(&gone_dir).expect("remove gone dir");
    let orphaned_run = rig
        .db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: None,
            request_id: Uuid::new_v4().to_string(),
            bot_id: SUBMIT_BOT.to_string(),
            run_id: "bot:bot-wp11:step-gone".to_string(),
            step_id: "step-gone".to_string(),
            repo_id: "proj-gone".to_string(),
            task: "path vanished".to_string(),
            taint: false,
            af_run_id: Some("af-run-gone".to_string()),
            status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: Some(json!({ "originKind": "bot", "originBotId": SUBMIT_BOT })),
        })
        .expect("seed running row");
    let legacy_pending = rig
        .db
        .create_af_delegation(&CreateAfDelegationInput {
            delegation_id: None,
            request_id: Uuid::new_v4().to_string(),
            bot_id: SUBMIT_BOT.to_string(),
            run_id: "bot:bot-wp11:step-legacy".to_string(),
            step_id: "step-legacy".to_string(),
            repo_id: SUBMIT_PROJECT.to_string(),
            task: "legacy pending".to_string(),
            taint: false,
            af_run_id: None,
            status: af_desk_db::AF_DELEGATION_STATUS_PENDING.to_string(),
            receipt_json: Some(json!({ "originKind": "bot", "originBotId": SUBMIT_BOT })),
        })
        .expect("seed legacy pending row");
    let resubmittable = rig.seed_unsubmitted_delegation("step-resubmit");
    rig.db.set_estop(true).expect("estop on");

    let stop = rig.restart();
    assert_holds("boot resume must not change rows while estop is on", || {
        [&orphaned_run.delegation_id, &legacy_pending.delegation_id]
            .iter()
            .all(|id| {
                let status = rig.db.get_af_delegation(id).expect("read").status;
                status == "RUNNING" || status == "PENDING"
            })
            && rig
                .db
                .get_af_delegation(&resubmittable.delegation_id)
                .expect("read")
                .status
                == "PENDING"
            && !rig
                .db
                .get_af_delegation_submit_state(&resubmittable.delegation_id)
                .expect("state")
                .start_attempted
            && read_lines(&rig.cmd_log).is_empty()
    })
    .await;

    rig.db.set_estop(false).expect("estop off");
    let blocked = rig
        .wait_status(&resubmittable.delegation_id, "FAILED")
        .await;
    assert_eq!(reason_code(&blocked), "estop_active");
    rig.wait_status(&orphaned_run.delegation_id, "FAILED").await;
    rig.wait_status(&legacy_pending.delegation_id, "FAILED")
        .await;
    let _ = stop.send(true);
}

#[tokio::test]
async fn failures_after_af_may_have_started_report_unknown() {
    let rig = SubmitRig::new();
    fs::write(rig.flag("no-run-id"), "").expect("write flag");
    assert_eq!(
        rejection_code(rig.submit(rig.bot_params()).await),
        "af_run_id_missing"
    );
    assert_eq!(reason_code(&rig.only_delegation()), "unknown");
    drop(rig);

    let rig = SubmitRig::new();
    fs::write(rig.flag("self-delete"), "").expect("write flag");
    let code = rejection_code(rig.submit(rig.bot_params()).await);
    assert_ne!(code, "host_id_unavailable");
    let failed = rig.only_delegation();
    assert_eq!(failed.status, "FAILED");
    assert_eq!(reason_code(&failed), "unknown", "{code}");
}

#[tokio::test]
async fn resubmit_early_failures_report_unknown_only_after_a_start_marker() {
    let rig = SubmitRig::new();
    let seeded = rig.seed_unsubmitted_delegation("step-early");
    let marked = {
        rig.crash_after_af_start(rig.room_params()).await;
        rig.delegations()
            .into_iter()
            .find(|d| d.delegation_id != seeded.delegation_id)
            .expect("crashed delegation")
    };
    fs::remove_dir_all(rig.root.join("repo")).expect("remove repo");

    let stop = rig.restart();
    let unmarked_failed = rig.wait_status(&seeded.delegation_id, "FAILED").await;
    let marked_failed = rig.wait_status(&marked.delegation_id, "FAILED").await;
    let _ = stop.send(true);

    assert_eq!(
        unmarked_failed.receipt_json.expect("receipt")["reason"],
        "project_path_unavailable"
    );
    assert_eq!(
        marked_failed.receipt_json.expect("receipt")["reason"],
        "unknown"
    );
}

#[tokio::test]
async fn submit_state_is_dropped_once_the_delegation_leaves_pending() {
    let rig = SubmitRig::new();
    let seeded = rig.seed_unsubmitted_delegation("step-state");
    assert!(
        rig.db
            .get_af_delegation_submit_state(&seeded.delegation_id)
            .expect("state")
            .submit_json
            .is_some()
    );

    let stop = rig.restart();
    rig.wait_status(&seeded.delegation_id, "RUNNING").await;
    let _ = stop.send(true);

    assert!(
        rig.db
            .get_af_delegation_submit_state(&seeded.delegation_id)
            .expect("state")
            .submit_json
            .is_none()
    );
}

#[tokio::test]
async fn start_attempt_cannot_be_recorded_on_a_row_that_already_left_pending() {
    let rig = SubmitRig::new();
    let AfDelegationOutcome::Delegated { delegation_id, .. } = rig.submit(rig.bot_params()).await
    else {
        panic!("delegation must start");
    };
    assert!(
        rig.db
            .begin_af_delegation_start_attempt(&delegation_id)
            .is_err()
    );
    assert_eq!(
        rig.db
            .get_af_delegation(&delegation_id)
            .expect("read")
            .status,
        "RUNNING"
    );
}

#[tokio::test]
async fn submission_rejects_a_request_id_that_is_not_derived_from_run_and_step() {
    let rig = SubmitRig::new();
    let err = rig
        .db
        .submit_af_delegation(
            &CreateAfDelegationInput {
                delegation_id: None,
                request_id: Uuid::new_v4().to_string(),
                bot_id: SUBMIT_BOT.to_string(),
                run_id: "run-v4".to_string(),
                step_id: "step-v4".to_string(),
                repo_id: SUBMIT_PROJECT.to_string(),
                task: SUBMIT_TASK.to_string(),
                taint: false,
                af_run_id: None,
                status: af_desk_db::AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: None,
            },
            &json!({ "startBody": {} }),
            None,
        )
        .expect_err("non-derived request id");
    assert!(err.to_string().contains("UUIDv5"), "{err}");
    assert!(rig.delegations().is_empty());
}

struct HttpRoute {
    bot_path: bool,
}

struct HttpRig {
    fixture: TestFixture,
    start_log: PathBuf,
    db: DeskDb,
}

impl HttpRig {
    async fn new() -> Self {
        let fixture = TestFixture::start().await;
        let start_log = fixture.root.join("start.log");
        let cmd_log = fixture.root.join("cmd.log");
        fixture.install_fake_af(&fake_af_script(&fixture.root, &cmd_log, &start_log));
        let db = fixture.open_db();
        for (id, dir) in [("proj-http", "repo-http"), ("proj-http-b", "repo-http-b")] {
            let repo = fixture.create_git_repo(dir);
            db.create_project(&json!({
                "id": id,
                "name": id,
                "path": repo.display().to_string(),
                "defaultBranch": "main"
            }))
            .expect("create project");
        }
        for (id, level) in [("bot-ask", 0), ("bot-allow", 3)] {
            db.create_bot(&json!({
                "botId": id,
                "slug": id,
                "displayName": id,
                "role": "coding",
                "agentHarness": "codex",
                "autonomyLevel": level
            }))
            .expect("create bot");
        }
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-http",
            "name": "http",
            "mode": "coordinator",
            "members": ["bot-ask", "bot-allow"],
            "autoRun": false
        }))
        .expect("create room");
        Self {
            fixture,
            start_log,
            db,
        }
    }

    fn approved(&self, run_id: &str, step_id: &str, repo_id: &str, task: &str) -> (String, i64) {
        let created = self
            .db
            .create_bot_approval_bound(CreateBotApprovalBoundInput {
                bot_id: "bot-ask",
                run_id,
                action_id: step_id,
                action_class: "af_delegate",
                reversible: false,
                tainted: false,
                payload_sha256: &af_desk_db::af_delegate_payload_sha256(repo_id, task),
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let id = created["approvalId"].as_str().expect("id").to_string();
        self.db
            .approve_bot_approval_only("bot-ask", &id, "local-human")
            .expect("approve");
        (id, created["policyEpoch"].as_i64().expect("epoch"))
    }

    fn approval_status(&self, id: &str) -> String {
        let id = id.to_string();
        self.db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&id],
                    |r| r.get::<_, String>(0),
                )
                .map_err(af_desk_db::DbError::from)
            })
            .expect("status")
    }

    async fn post(&self, route: &HttpRoute, bot: &str, mut body: Value) -> (StatusCode, Value) {
        let path = if route.bot_path {
            format!("/api/bots/{bot}/delegate-af")
        } else {
            body["botId"] = json!(bot);
            "/api/bots/rooms/room-http/delegate-af".to_string()
        };
        self.fixture.request(Method::POST, &path, body).await
    }
}

fn delegate_body(project: &str, task: &str) -> Value {
    json!({ "projectId": project, "task": task, "provider": "claude" })
}

fn with_binding(mut body: Value, approval: &(String, i64), run_id: &str, step_id: &str) -> Value {
    body["approvalId"] = json!(approval.0);
    body["runId"] = json!(run_id);
    body["stepId"] = json!(step_id);
    body["policyEpoch"] = json!(approval.1);
    body
}

async fn assert_delegate_route_enforces_policy_and_approval(route: HttpRoute) {
    let rig = HttpRig::new().await;
    let task = "Implement the http delegation";

    let (st, missing) = rig
        .post(&route, "bot-ask", delegate_body("proj-http", task))
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{missing}");
    assert_eq!(missing["error"]["code"], "approval_required");
    assert!(read_lines(&rig.start_log).is_empty());

    let valid = rig.approved("run-http", "step-http", "proj-http", task);
    let (st, ok) = rig
        .post(
            &route,
            "bot-ask",
            with_binding(
                delegate_body("proj-http", task),
                &valid,
                "run-http",
                "step-http",
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ok}");
    assert_eq!(ok["delegated"], true, "{ok}");
    assert_eq!(
        ok["requestId"],
        expected_request_id("run-http", "step-http")
    );
    assert_eq!(rig.approval_status(&valid.0), "consumed");
    assert_eq!(read_lines(&rig.start_log).len(), 1);

    let tampered_repo = rig.approved("run-h2", "step-h2", "proj-http", task);
    let (st, repo_swap) = rig
        .post(
            &route,
            "bot-ask",
            with_binding(
                delegate_body("proj-http-b", task),
                &tampered_repo,
                "run-h2",
                "step-h2",
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{repo_swap}");
    assert_eq!(repo_swap["delegated"], false);
    assert_eq!(repo_swap["fallbackReasonCode"], "approval_binding_mismatch");
    assert_eq!(rig.approval_status(&tampered_repo.0), "denied");

    let tampered_task = rig.approved("run-h3", "step-h3", "proj-http", task);
    let (_, task_swap) = rig
        .post(
            &route,
            "bot-ask",
            with_binding(
                delegate_body("proj-http", "Something else entirely"),
                &tampered_task,
                "run-h3",
                "step-h3",
            ),
        )
        .await;
    assert_eq!(task_swap["fallbackReasonCode"], "approval_binding_mismatch");
    assert_eq!(rig.approval_status(&tampered_task.0), "denied");

    let stale = rig.approved("run-h4", "step-h4", "proj-http", task);
    let mut wrong_epoch = with_binding(
        delegate_body("proj-http", task),
        &stale,
        "run-h4",
        "step-h4",
    );
    wrong_epoch["policyEpoch"] = json!(stale.1 + 1);
    let (_, epoch_swap) = rig.post(&route, "bot-ask", wrong_epoch).await;
    assert_eq!(
        epoch_swap["fallbackReasonCode"],
        "approval_binding_mismatch"
    );
    assert_eq!(rig.approval_status(&stale.0), "denied");

    let fresh = rig.approved("run-h5", "step-h5", "proj-http", task);
    for (label, patch) in [
        ("numeric approvalId", json!({ "approvalId": 123 })),
        ("empty approvalId", json!({ "approvalId": "" })),
        ("missing runId", json!({ "runId": null })),
        ("missing policyEpoch", json!({ "policyEpoch": null })),
        ("stray runId", json!({ "approvalId": null })),
    ] {
        let mut body = with_binding(
            delegate_body("proj-http", task),
            &fresh,
            "run-h5",
            "step-h5",
        );
        for (key, value) in patch.as_object().expect("patch") {
            if value.is_null() {
                body.as_object_mut().expect("body").remove(key);
            } else {
                body[key] = value.clone();
            }
        }
        let (st, bad) = rig.post(&route, "bot-ask", body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{label}: {bad}");
    }
    assert_eq!(rig.approval_status(&fresh.0), "approved");

    let starts_before_pause = read_lines(&rig.start_log).len();
    rig.db
        .set_project_kill_switch("proj-http", true)
        .expect("pause proj-http");
    let (st, paused_proj) = rig
        .post(&route, "bot-allow", delegate_body("proj-http", task))
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{paused_proj}");
    assert_eq!(paused_proj["error"]["code"], "project_paused");
    assert_eq!(read_lines(&rig.start_log).len(), starts_before_pause);
    rig.db
        .set_project_kill_switch("proj-http", false)
        .expect("resume proj-http");

    let (st, allowed) = rig
        .post(&route, "bot-allow", delegate_body("proj-http", task))
        .await;
    assert_eq!(st, StatusCode::OK, "{allowed}");
    assert_eq!(allowed["delegated"], true, "{allowed}");
    assert_eq!(read_lines(&rig.start_log).len(), 2);
}

#[tokio::test]
async fn bot_delegate_route_enforces_policy_and_approval_binding() {
    assert_delegate_route_enforces_policy_and_approval(HttpRoute { bot_path: true }).await;
}

#[tokio::test]
async fn room_delegate_route_enforces_policy_and_approval_binding() {
    assert_delegate_route_enforces_policy_and_approval(HttpRoute { bot_path: false }).await;
}

async fn assert_route_hashes_the_task_exactly_as_sent(route: HttpRoute) {
    let rig = HttpRig::new().await;
    let task = "  Implement exactly\n\tas typed  \n";
    let (st, created) = rig
        .fixture
        .request(
            Method::POST,
            "/api/bots/bot-ask/approvals",
            json!({
                "runId": "run-raw",
                "stepId": "step-raw",
                "actionClass": "af_delegate",
                "repoId": "proj-http",
                "task": task
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let approval_id = created["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    let (st, approved) = rig
        .fixture
        .request(
            Method::POST,
            &format!("/api/bots/bot-ask/approvals/{approval_id}/approve"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");

    let (st, ok) = rig
        .post(
            &route,
            "bot-ask",
            with_binding(
                delegate_body("proj-http", task),
                &(
                    approval_id.clone(),
                    created["policyEpoch"].as_i64().expect("epoch"),
                ),
                "run-raw",
                "step-raw",
            ),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ok}");
    assert_eq!(ok["delegated"], true, "{ok}");
    assert_eq!(rig.approval_status(&approval_id), "consumed");
}

#[tokio::test]
async fn bot_delegate_route_hashes_the_untrimmed_task() {
    assert_route_hashes_the_task_exactly_as_sent(HttpRoute { bot_path: true }).await;
}

#[tokio::test]
async fn room_delegate_route_hashes_the_untrimmed_task() {
    assert_route_hashes_the_task_exactly_as_sent(HttpRoute { bot_path: false }).await;
}

impl HttpRig {
    fn card(&self, room_id: &str, bot_id: Option<&str>) -> String {
        self.card_with_options(
            room_id,
            bot_id,
            r#"[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"go"}]"#,
        )
    }

    fn card_with_options(&self, room_id: &str, bot_id: Option<&str>, options: &str) -> String {
        let card = self
            .db
            .create_p4_room_action_proposal_card(
                room_id,
                None,
                bot_id,
                &RoomActionProposalInsert {
                    reason: "card gate".to_string(),
                    prompt: Some("Implement through the card".to_string()),
                    options_json: options.to_string(),
                    evidence_json: None,
                    expires_at: Some(af_desk_db::write::now_millis() + 60_000),
                },
            )
            .expect("create card");
        card["cardId"].as_str().expect("card id").to_string()
    }

    async fn commit(
        &self,
        room_id: &str,
        card_id: &str,
        bot_id: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut params = json!({
            "projectId": "proj-http",
            "branchName": "feat/card-gate",
            "task": "Implement through the card"
        });
        if let Some(bot_id) = bot_id {
            params["botId"] = json!(bot_id);
        }
        self.fixture
            .request(
                Method::POST,
                &format!("/api/bots/rooms/{room_id}/cards/{card_id}/commit"),
                json!({ "actionKind": "start_coding_new_branch", "params": params }),
            )
            .await
    }
}

#[tokio::test]
async fn card_commit_evaluates_the_delegation_policy_of_the_target_bot() {
    let rig = HttpRig::new().await;

    let ask_card = rig.card("room-http", Some("bot-ask"));
    let (st, ask) = rig.commit("room-http", &ask_card, Some("bot-ask")).await;
    assert_eq!(st, StatusCode::OK, "{ask}");
    assert_eq!(ask["execution"]["delegated"], true, "{ask}");
    assert_eq!(read_lines(&rig.start_log).len(), 1);

    rig.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) \
                 VALUES ('bot-allow', 'af_delegate', 'deny', NULL, NULL, 'UTC')",
                [],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("deny guard");
    let denied_card = rig.card("room-http", Some("bot-allow"));
    let (st, denied) = rig
        .commit("room-http", &denied_card, Some("bot-allow"))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "af_delegate_denied");
    assert_eq!(read_lines(&rig.start_log).len(), 1);

    rig.db
        .update_bot("bot-allow", &json!({ "state": "paused" }))
        .expect("pause");
    let (st, paused) = rig
        .commit("room-http", &denied_card, Some("bot-allow"))
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{paused}");
    assert_eq!(paused["error"]["code"], "scope_paused");
    assert_eq!(read_lines(&rig.start_log).len(), 1);

    let (st, retried) = rig.commit("room-http", &denied_card, Some("bot-ask")).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "a refused card must stay uncommitted: {retried}"
    );
    assert_eq!(retried["execution"]["delegated"], true);
    assert_eq!(read_lines(&rig.start_log).len(), 2);
}

#[tokio::test]
async fn card_commit_without_any_target_bot_is_rejected_before_af() {
    let rig = HttpRig::new().await;
    rig.db
        .create_or_upsert_p4_room(&json!({
            "roomId": "room-http-empty",
            "name": "empty",
            "mode": "coordinator",
            "members": [],
            "autoRun": false
        }))
        .expect("create room");
    let card = rig.card("room-http-empty", None);
    let (st, rejected) = rig.commit("room-http-empty", &card, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{rejected}");
    assert_eq!(rejected["error"]["code"], "bot_id_required");
    assert!(read_lines(&rig.start_log).is_empty());
}

#[tokio::test]
async fn card_commit_stores_the_canonical_bot_id_when_a_slug_is_sent() {
    let rig = HttpRig::new().await;
    rig.db
        .create_bot(&json!({
            "botId": "bot-canon",
            "slug": "canon-slug",
            "displayName": "canon",
            "role": "coding",
            "agentHarness": "codex",
            "autonomyLevel": 0
        }))
        .expect("create bot");
    rig.db
        .create_or_upsert_p4_room(&json!({
            "roomId": "room-http-canon",
            "name": "canon",
            "mode": "coordinator",
            "members": ["bot-canon"],
            "autoRun": false
        }))
        .expect("create room");
    let card = rig.card("room-http-canon", Some("bot-canon"));
    let (st, ok) = rig
        .commit("room-http-canon", &card, Some("canon-slug"))
        .await;
    assert_eq!(st, StatusCode::OK, "{ok}");
    assert_eq!(ok["execution"]["delegated"], true, "{ok}");
    let rows = rig
        .db
        .list_af_delegations(Some("proj-http"), None)
        .expect("list delegations");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].bot_id, "bot-canon");
}

#[tokio::test]
async fn card_commit_refuses_a_target_bot_that_is_not_a_room_member() {
    let rig = HttpRig::new().await;
    rig.db
        .create_bot(&json!({
            "botId": "bot-outsider",
            "slug": "outsider-slug",
            "displayName": "outsider",
            "role": "coding",
            "agentHarness": "codex",
            "autonomyLevel": 3
        }))
        .expect("create bot");
    let card = rig.card("room-http", Some("bot-ask"));

    for outsider in ["bot-outsider", "outsider-slug"] {
        let (st, refused) = rig.commit("room-http", &card, Some(outsider)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");
        assert_eq!(refused["error"]["code"], "bot_not_room_member");
        assert!(read_lines(&rig.start_log).is_empty());
    }

    let (room_st, room_route) = rig
        .fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-http/delegate-af",
            json!({
                "botId": "bot-outsider",
                "projectId": "proj-http",
                "task": "Implement through the card",
                "branchName": "feat/card-gate"
            }),
        )
        .await;
    assert_eq!(room_st, StatusCode::FORBIDDEN);
    assert_eq!(room_route["error"]["code"], "bot_not_room_member");

    let (st, ok) = rig.commit("room-http", &card, Some("bot-allow")).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "a refused card must stay uncommitted: {ok}"
    );
    assert_eq!(ok["execution"]["delegated"], true, "{ok}");
    assert_eq!(read_lines(&rig.start_log).len(), 1);
}

fn create_outsider(rig: &HttpRig, level: u8) {
    rig.db
        .create_bot(&json!({
            "botId": "bot-outsider",
            "slug": "outsider-slug",
            "displayName": "outsider",
            "role": "coding",
            "agentHarness": "codex",
            "autonomyLevel": level
        }))
        .expect("create outsider");
}

#[tokio::test]
async fn card_commit_override_refusal_precedes_bot_and_project_lookup() {
    let rig = HttpRig::new().await;
    let card = rig.card("room-http", Some("bot-ask"));

    let (st, missing) = rig
        .commit("room-http", &card, Some("bot-does-not-exist"))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{missing}");
    assert_eq!(missing["error"]["code"], "bot_not_room_member");

    create_outsider(&rig, 3);
    let (st, bad_project) = rig
        .fixture
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-http/cards/{card}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "params": { "botId": "bot-outsider", "projectId": "proj-missing" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{bad_project}");
    assert_eq!(bad_project["error"]["code"], "bot_not_room_member");
    assert!(read_lines(&rig.start_log).is_empty());
}

#[tokio::test]
async fn card_commit_override_refusal_precedes_the_delegation_policy() {
    let rig = HttpRig::new().await;
    create_outsider(&rig, 3);
    rig.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) \
                 VALUES ('bot-outsider', 'af_delegate', 'deny', NULL, NULL, 'UTC')",
                [],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("deny guard");
    let card = rig.card("room-http", Some("bot-ask"));
    let (st, denied) = rig.commit("room-http", &card, Some("bot-outsider")).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "bot_not_room_member");

    rig.db
        .update_bot("bot-outsider", &json!({ "state": "paused" }))
        .expect("pause");
    let (st, paused) = rig.commit("room-http", &card, Some("bot-outsider")).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{paused}");
    assert_eq!(paused["error"]["code"], "bot_not_room_member");
    assert!(read_lines(&rig.start_log).is_empty());
}

#[tokio::test]
async fn card_commit_refuses_an_outsider_named_by_the_option_params() {
    let rig = HttpRig::new().await;
    create_outsider(&rig, 3);
    let card = rig.card_with_options(
        "room-http",
        Some("bot-ask"),
        r#"[{"optionId":"opt-x","actionKind":"start_coding_new_branch","label":"go","params":{"projectId":"proj-http","botId":"bot-outsider","task":"t","branchName":"feat/x"}}]"#,
    );
    let (st, refused) = rig
        .fixture
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-http/cards/{card}/commit"),
            json!({ "actionKind": "start_coding_new_branch", "optionId": "opt-x" }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["code"], "bot_not_room_member");
    assert!(read_lines(&rig.start_log).is_empty());

    let (st, member) = rig
        .fixture
        .request(
            Method::POST,
            &format!("/api/bots/rooms/room-http/cards/{card}/commit"),
            json!({
                "actionKind": "start_coding_new_branch",
                "optionId": "opt-x",
                "params": { "botId": "bot-ask" }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{member}");
}

#[tokio::test]
async fn continue_with_bot_card_refuses_an_outsider_and_stays_unsettled() {
    let rig = HttpRig::new().await;
    create_outsider(&rig, 3);
    let card = rig.card_with_options(
        "room-http",
        Some("bot-ask"),
        r#"[{"optionId":"opt-c","actionKind":"continue_with_bot","label":"go"}]"#,
    );
    let path = format!("/api/bots/rooms/room-http/cards/{card}/commit");
    let (st, refused) = rig
        .fixture
        .request(
            Method::POST,
            &path,
            json!({ "actionKind": "continue_with_bot", "params": { "botId": "bot-outsider" } }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["code"], "bot_not_room_member");

    let (st, member) = rig
        .fixture
        .request(
            Method::POST,
            &path,
            json!({ "actionKind": "continue_with_bot", "params": { "botId": "bot-allow" } }),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "a refused card must stay unsettled: {member}"
    );
    assert_eq!(member["execution"]["prefill"]["botId"], "bot-allow");
}
