#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::rooms::RoomActionProposalInsert;
use af_desk_db::{CreateAfDelegationInput, DeskDb};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::features::af_cli::delegation::{
    AfDelegationApprovalBinding, AfDelegationOutcome, AfDelegationParams, AfDelegationPollContext,
    DelegationOrigin, poll_af_delegation_until_terminal, resume_active_af_delegations_on_boot,
    start_af_delegation,
};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;
use uuid::Uuid;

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
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .expect("git init");
        assert!(status.success(), "git init failed");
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
    exit 1
    ;;
  start)
    printf '%s\n' '{{"requested":"req-fake","origin":"room:r","run":"{run_id}"}}'
    printf '%s\n' '{{"run":"{run_id}","branch":"{branch}","worktree":"{worktree}"}}'
    exit 0
    ;;
  status)
    count=0
    if [ -f "{state}" ]; then
      count=$(cat "{state}")
    fi
    count=$((count + 1))
    printf '%s' "$count" > "{state}"
    if [ "$count" -eq 1 ]; then
      printf '%s\n' '{{"schema":"af-board/1","runs":[{{"run":"{run_id}","desired":"live","card_state":"DONE","waiting_on":"none"}}]}}'
      exit 0
    fi
    for arg in "$@"; do
      if [ "$arg" = "--summary" ]; then
        printf '%s\n' '{{"summary":{{"sha":"0123456789abcdef0123456789abcdef01234567","run_done_event_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","branch":"{branch}","worktree":"{worktree}"}}}}'
        exit 0
      fi
    done
    printf '%s\n' '{{"schema":"af-board/1","runs":[{{"run":"{run_id}","desired":"done","card_state":"DONE","branch":"{branch}","worktree":"{worktree}","run_done_event_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","summary":{{"sha":"0123456789abcdef0123456789abcdef01234567","run_done_event_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}}]}}'
    exit 0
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
        worktree = worktree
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
                "path": non_git_dir.display().to_string()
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
            json!({
                "projectId": "proj-non-git",
                "branchName": "feat/non-git-fallback",
                "task": "Attempt coding on plain dir"
            }),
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
            json!({
                "projectId": "proj-bot-git",
                "branchName": "feat/no-af",
                "task": "Attempt without af binary"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{missing_af_fb}");
    assert_eq!(missing_af_fb["delegated"], false);
    assert_eq!(missing_af_fb["fallbackReasonCode"], "af_unavailable");
    assert_eq!(missing_af_fb["prefill"]["projectId"], "proj-bot-git");
    assert_eq!(missing_af_fb["prefill"]["defaultBranch"], "main");

    fixture.install_fake_af(
        "#!/bin/sh\nset -eu\nif [ \"${1:-}\" = \"state-root\" ]; then exit 1; fi\nif [ \"${1:-}\" = \"host\" ]; then echo 0190a1b2-c3d4-7e5f-8a9b-00000000f00d; exit 0; fi\nprintf '%s\\n' '{\"refused\":\"dirty_leader\"}' >&2\nexit 2\n",
    );
    let (st, declined_fb) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-direct-af/delegate-af",
            json!({
                "projectId": "proj-bot-git",
                "branchName": "feat/declined",
                "task": "Attempt with refusing af"
            }),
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
            json!({
                "conversationId": "conv-del-1",
                "task": "Refactor auth module"
            }),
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
    exit 1
    ;;
  start)
    sleep 0.25
    printf '1\n' >> "{start_counter}"
    printf '%s\n' '{{"requested":"req-conc","origin":"room:r","run":"af-run-conc-1"}}'
    exit 0
    ;;
  status)
    printf '1\n' >> "{status_counter}"
    printf '%s\n' '{{"schema":"af-board/1","runs":[{{"run":"af-run-conc-1","desired":"done","card_state":"DONE","branch":"af/af-run-conc-1","run_done_event_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}]}}'
    exit 0
    ;;
  *)
    exit 2
    ;;
esac
"#,
        start_counter = start_counter.display(),
        status_counter = status_counter.display()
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
    let git_ok = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo_dir)
        .status()
        .expect("git init");
    assert!(git_ok.success());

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
            migrations_dir: Some(migrations_dir.clone()),
            version: "phase2a-boot-test".to_string(),
            instance_id: "phase2a-boot-test".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        None,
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
    let slow_body = format!(
        r#"#!/bin/sh
set -eu
printf 'ARGS:%s\n' "$*" >> "{log}"
sleep 0.35
printf '%s\n' '{{"type":"thread.started","thread_id":"t-p2a-slow"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"느린 응답 완료"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#,
        log = fixture.provider_args_log.display()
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

    tokio::time::sleep(Duration::from_millis(80)).await;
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

    tokio::time::sleep(Duration::from_millis(80)).await;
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

#[tokio::test]
async fn af_done_without_run_done_event_sha256_fails_closed_not_done_verified() {
    let fixture = TestFixture::start().await;
    let repo_dir = fixture.create_git_repo("git-repo-unverified");
    let fake_af = r#"#!/bin/sh
set -eu
cmd="${1:-}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    exit 1
    ;;
  start)
    printf '%s\n' '{"requested":"req-unv","origin":"bot:b","run":"af-run-unv-1"}'
    exit 0
    ;;
  status)
    for arg in "$@"; do
      if [ "$arg" = "--summary" ]; then
        printf '%s\n' '{"summary":{"branch":"af/af-run-unv-1"}}'
        exit 0
      fi
    done
    printf '%s\n' '{"schema":"af-board/1","runs":[{"run":"af-run-unv-1","desired":"done","card_state":"DONE","branch":"af/af-run-unv-1"}]}'
    exit 0
    ;;
  *)
    exit 2
    ;;
esac
"#;
    fixture.install_fake_af(fake_af);

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-unv",
                "name": "Unverified Repo",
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
                "botId": "bot-unv",
                "slug": "bot-unv",
                "displayName": "검증 봇",
                "role": "coding",
                "agentHarness": "codex",
                "projectId": "proj-unv"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, res) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-unv/delegate-af",
            json!({
                "conversationId": "conv-unv-1",
                "task": "Verify run.done digest guard"
            }),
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
        if rec.status == "FAILED" {
            let receipt = rec.receipt_json.clone().unwrap_or_else(|| json!({}));
            assert_eq!(receipt["runDoneVerified"], false);
            assert_eq!(receipt["reason"], "missing_run_done_event_sha256");
            assert_eq!(receipt["originKind"], "bot");
            break;
        }
        assert_ne!(
            rec.status, "DONE_VERIFIED",
            "must never mark DONE_VERIFIED without run_done_event_sha256"
        );
        assert!(
            Instant::now() < deadline,
            "timed out waiting for FAILED settlement: status={}",
            rec.status
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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
    exit 1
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
    printf '%s\n' '{{"schema":"af-board/1","runs":[{{"run":"af-run-comp-999","desired":"live","card_state":"LIVE"}}]}}'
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

struct SubmitRig {
    root: PathBuf,
    data_dir: PathBuf,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    start_log: PathBuf,
    cmd_log: PathBuf,
    pid_log: PathBuf,
}

impl SubmitRig {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("af-wp11-{}", Uuid::new_v4()));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("create data dir");
        fs::create_dir_all(&repo_dir).expect("create repo dir");
        let git_ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .expect("git init");
        assert!(git_ok.success());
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
            pid_log: root.join("pids.log"),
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
        let root = self.root.display();
        let body = format!(
            r#"#!/bin/sh
set -eu
cmd="${{1:-}}"
printf '%s\n' "$cmd" >> "{cmd_log}"
case "$cmd" in
  host)
    if [ -f "{root}/host-unavailable" ]; then
      exit 1
    fi
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    exit 1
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
    printf '%s\n' "$rid" >> "{start_log}"
    if [ -f "{root}/refuse" ]; then
      cat "{root}/refuse" >&2
      exit 3
    fi
    if [ -f "{root}/hang-first" ] && ! grep -qx "$rid" "{root}/seen" 2>/dev/null; then
      printf '%s\n' "$rid" >> "{root}/seen"
      echo "$$" >> "{pid_log}"
      exec sleep 20
    fi
    printf '%s\n' '{{"run":"{run}","branch":"af/wp11","worktree":"{root}/wt"}}'
    exit 0
    ;;
  status)
    if [ -f "{root}/status-failed" ]; then
      printf '%s\n' '{{"schema":"af-board/1","runs":[{{"run":"{run}","desired":"failed","card_state":"FAILED","reason":"boom"}}]}}'
    else
      printf '%s\n' '{{"schema":"af-board/1","runs":[{{"run":"{run}","desired":"live","card_state":"RUNNING","waiting_on":"none"}}]}}'
    fi
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
"#,
            cmd_log = self.cmd_log.display(),
            start_log = self.start_log.display(),
            pid_log = self.pid_log.display(),
            run = SUBMIT_AF_RUN,
        );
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
            task: "Implement the wp11 feature".to_string(),
            branch_name: "af/wp11".to_string(),
            provider: None,
            composition: None,
            model: None,
            effort: None,
            managed: false,
            taint: false,
            approval_binding: None,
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

    fn create_approval(&self, run_id: &str, step_id: &str) -> String {
        self.db
            .create_bot_approval(SUBMIT_BOT, run_id, step_id, "af_delegate", None)
            .expect("create approval")["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string()
    }

    fn seed_unsubmitted_delegation(&self, step_id: &str) -> af_desk_db::AfDelegationRecord {
        let run_id = format!("bot:{SUBMIT_BOT}:{step_id}");
        self.db
            .submit_af_delegation(
                &CreateAfDelegationInput {
                    delegation_id: None,
                    request_id: Uuid::new_v4().to_string(),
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
        for pid in read_lines(&self.pid_log) {
            let _ = Command::new("kill")
                .arg(pid)
                .stderr(std::process::Stdio::null())
                .status();
        }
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
async fn resubmit_is_blocked_while_estop_flag_is_on_even_if_epoch_is_unchanged() {
    let rig = SubmitRig::new();
    let seeded = rig.seed_unsubmitted_delegation("step-e1");
    rig.set_flag_without_epoch("estop", "true");

    let stop = rig.restart();
    let failed = rig.wait_leaves_pending(&seeded.delegation_id).await;
    let _ = stop.send(true);

    assert_eq!(failed.status, "FAILED", "{failed:?}");
    assert_eq!(reason_code(&failed), "estop");
    assert!(read_lines(&rig.start_log).is_empty());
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
    assert_eq!(reason_code(&failed), "estop");
    assert!(
        read_lines(&rig.start_log).is_empty(),
        "af start must not be called after an estop epoch change"
    );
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
    for refusal in ["busy", "on_hold", "queued"] {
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
        assert_eq!(first.status, "FAILED");
        assert_eq!(reason_code(&first), "af_start_declined");
        drop(rig);

        let rig = SubmitRig::new();
        rig.crash_after_af_start(rig.bot_params()).await;
        let persisted = rig.only_delegation();
        fs::write(rig.flag("refuse"), refusal).expect("write refusal");
        let stop = rig.restart();
        let failed = rig.wait_leaves_pending(&persisted.delegation_id).await;
        let _ = stop.send(true);
        assert_eq!(failed.status, "FAILED", "{failed:?}");
        assert_eq!(reason_code(&failed), "unknown", "{refusal}");
        assert_eq!(read_lines(&rig.start_log).len(), 2, "{refusal}");
    }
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

#[tokio::test]
async fn approval_is_consumed_once_and_only_for_its_own_run_and_step() {
    let rig = SubmitRig::new();

    let own = rig.create_approval("run-own", "step-own");
    let mut params = rig.bot_params();
    params.approval_binding = Some(AfDelegationApprovalBinding {
        approval_id: own.clone(),
        actor: "local-human".to_string(),
        run_id: "run-own".to_string(),
        step_id: "step-own".to_string(),
    });
    let AfDelegationOutcome::Delegated { request_id, .. } = rig.submit(params).await else {
        panic!("a bound approval must delegate");
    };
    assert_eq!(request_id, expected_request_id("run-own", "step-own"));
    assert_eq!(rig.approval_status(&own), "consumed");
    assert_eq!(read_lines(&rig.start_log), vec![request_id.clone()]);

    let other = rig.create_approval("run-other", "step-other");
    let mut stolen = rig.bot_params();
    stolen.approval_binding = Some(AfDelegationApprovalBinding {
        approval_id: other.clone(),
        actor: "local-human".to_string(),
        run_id: "run-new".to_string(),
        step_id: "step-new".to_string(),
    });
    let AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code,
        ..
    } = rig.submit(stolen).await
    else {
        panic!("an approval bound to another delegation must not submit");
    };
    assert_eq!(fallback_reason_code, "approval_binding_mismatch");
    assert_eq!(rig.approval_status(&other), "denied");
    assert_eq!(read_lines(&rig.start_log), vec![request_id.clone()]);
    assert!(rig.delegations().iter().all(|d| d.run_id != "run-new"));

    let mut replay = rig.bot_params();
    replay.approval_binding = Some(AfDelegationApprovalBinding {
        approval_id: own,
        actor: "local-human".to_string(),
        run_id: "run-own".to_string(),
        step_id: "step-own".to_string(),
    });
    let AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code,
        ..
    } = rig.submit(replay).await
    else {
        panic!("a consumed approval must not submit again");
    };
    assert_eq!(
        fallback_reason_code,
        "approval_already_consumed_or_mismatched"
    );
    assert_eq!(read_lines(&rig.start_log), vec![request_id]);
    assert_eq!(rig.delegations().len(), 1);
}

#[tokio::test]
async fn concurrent_submissions_with_one_approval_start_af_once() {
    let rig = SubmitRig::new();
    let approval = rig.create_approval("run-race", "step-race");
    let bound = |rig: &SubmitRig| {
        let mut params = rig.bot_params();
        params.approval_binding = Some(AfDelegationApprovalBinding {
            approval_id: approval.clone(),
            actor: "local-human".to_string(),
            run_id: "run-race".to_string(),
            step_id: "step-race".to_string(),
        });
        params
    };

    let (first, second) = tokio::join!(rig.submit(bound(&rig)), rig.submit(bound(&rig)));

    let delegated = [&first, &second]
        .iter()
        .filter(|o| matches!(o, AfDelegationOutcome::Delegated { .. }))
        .count();
    assert_eq!(delegated, 1);
    assert_eq!(read_lines(&rig.start_log).len(), 1);
    assert_eq!(rig.delegations().len(), 1);
    assert_eq!(rig.approval_status(&approval), "consumed");
}

#[tokio::test]
async fn approval_consumption_and_delegation_row_commit_in_one_transaction() {
    let rig = SubmitRig::new();
    let approval = rig.create_approval("run-atomic", "step-atomic");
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
    let mut params = rig.bot_params();
    params.approval_binding = Some(AfDelegationApprovalBinding {
        approval_id: approval.clone(),
        actor: "local-human".to_string(),
        run_id: "run-atomic".to_string(),
        step_id: "step-atomic".to_string(),
    });

    let AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code,
        ..
    } = rig.submit(params).await
    else {
        panic!("a colliding request id must not delegate");
    };

    assert_eq!(fallback_reason_code, "delegation_persist_failed");
    assert_eq!(rig.approval_status(&approval), "pending");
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
    ));
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(
        rig.db
            .get_af_delegation(&delegation_id)
            .expect("read")
            .status,
        "RUNNING"
    );
    assert_eq!(status_calls(&rig), before, "no af call while estop is on");

    rig.db.set_estop(false).expect("estop off");
    rig.wait_status(&delegation_id, "FAILED").await;
    let _ = stop.send(true);
    let _ = poller.await;
    assert!(
        !read_lines(&rig.cmd_log).iter().any(|c| c == "abort"),
        "estop must not abort the af run"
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
    rig.db.set_estop(true).expect("estop on");

    let stop = rig.restart();
    tokio::time::sleep(Duration::from_millis(500)).await;
    for id in [&orphaned_run.delegation_id, &legacy_pending.delegation_id] {
        let status = rig.db.get_af_delegation(id).expect("read").status;
        assert!(
            status == "RUNNING" || status == "PENDING",
            "boot resume changed {id} to {status} while estop is on"
        );
    }

    rig.db.set_estop(false).expect("estop off");
    rig.wait_status(&orphaned_run.delegation_id, "FAILED").await;
    rig.wait_status(&legacy_pending.delegation_id, "FAILED")
        .await;
    let _ = stop.send(true);
}
