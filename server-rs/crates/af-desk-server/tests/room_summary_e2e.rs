#![forbid(unsafe_code)]

#[path = "common/provider_models.rs"]
mod provider_models;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "room-summary-e2e-token-0123456789";
const TIMEOUT: Duration = Duration::from_secs(10);

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        Self::start_with(write_fake_provider).await
    }

    async fn start_with(write_provider: fn(&Path)) -> Self {
        let root = std::env::temp_dir().join(format!("room-summary-e2e-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        let server = spawn_server_with_isolated_discovery(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(root.join("data")),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "room-summary-e2e".to_string(),
                instance_id: "room-summary-e2e".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            root.join("home"),
            root.join("bin"),
            true,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-room-summary-provider.sh");
        write_provider(&cli);
        server.set_test_provider_bin(Some(cli));
        provider_models::seed(
            &root.join("data"),
            &[
                ("claude", "claude-test-model"),
                ("codex", "codex-test-model"),
            ],
        );
        Self { server, root }
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("HTTP handshake");
        tokio::spawn(conn);
        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(body.to_string())
        };
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(payload))
            .expect("request");
        let response = sender.send_request(request).await.expect("HTTP response");
        let status = response.status();
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let value = serde_json::from_slice(&raw).expect("JSON response");
        (status, value)
    }

    async fn create_two_bots(&self) {
        let (st_a, bot_a) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "bot-a",
                    "slug": "bot-codex",
                    "displayName": "코덱스 설계봇",
                    "role": "planner",
                    "agentHarness": "codex",
                    "model": "codex-test-model",
                    "instructionsMd": "Draft concise designs."
                }),
            )
            .await;
        assert_eq!(st_a, StatusCode::CREATED, "{bot_a}");

        let (st_b, bot_b) = self
            .request(
                Method::POST,
                "/api/bots",
                json!({
                    "botId": "bot-b",
                    "slug": "bot-claude",
                    "displayName": "클로드 리뷰봇",
                    "role": "reviewer",
                    "agentHarness": "claude",
                    "model": "claude-test-model",
                    "instructionsMd": "Review proposals."
                }),
            )
            .await;
        assert_eq!(st_b, StatusCode::CREATED, "{bot_b}");
    }

    async fn wait_for_room_condition<F>(&self, room_id: &str, desc: &str, pred: F) -> Value
    where
        F: Fn(&Value) -> bool,
    {
        let mut last = Value::Null;
        let res = tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, room) = self
                    .request(Method::GET, &format!("/api/rooms/{room_id}"), Value::Null)
                    .await;
                assert_eq!(st, StatusCode::OK, "{room}");
                if pred(&room) {
                    return room;
                }
                last = room;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await;
        match res {
            Ok(room) => room,
            Err(_) => panic!("room {room_id} timed out waiting for {desc}; last={last}"),
        }
    }

    async fn hold_turn(&self, content: &str) {
        let (status, response) = self
            .request(
                Method::POST,
                "/api/bots/rooms/room-summary-1/messages",
                json!({ "content": content }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        tokio::time::timeout(TIMEOUT, async {
            while !self.root.join("holding").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("provider started holding");
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

fn write_fake_provider(path: &Path) {
    fs::write(
        path,
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
root=${0%/*}
count=0
if [ -f "$root/count" ]; then
    read -r count < "$root/count"
fi
count=$((count + 1))
printf '%s\n' "$count" > "$root/count"

provider="codex"
prompt=""
prev=""
for arg in "$@"; do
    if [ "$arg" = "--tools" ]; then
        provider="claude"
    fi
    if [ "$prev" = "-p" ]; then
        prompt="$arg"
    fi
    prev="$arg"
done
if [ "$provider" = "codex" ]; then
    for arg do prompt="$arg"; done
fi

if [ -f "$root/capacity-check" ]; then
    prompt="HOLD_FOR_QUEUE_TEST"
fi

case "$prompt" in
    *"NEW_CHAIN_STARTER_RUN"*)
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-starter-$count\",\"last_agent_message\":\"FRESH_CHAIN_STARTED_OK\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-starter-$count\",\"result\":\"FRESH_CHAIN_REVIEW_OK\"}"
        fi
        exit 0
        ;;
    *"FOLLOWUP_CROSS_CHAIN"*)
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-follow-$count\",\"last_agent_message\":\"FOLLOWUP_FINDING_ONE\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-follow-$count\",\"result\":\"FOLLOWUP_FINDING_TWO\"}"
        fi
        exit 0
        ;;
    *"DRAIN_QUEUED_FOLLOWUP"*)
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-drain-$count\",\"last_agent_message\":\"QUEUED_DRAIN_CODEX_OK\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-drain-$count\",\"result\":\"QUEUED_DRAIN_CLAUDE_OK\"}"
        fi
        exit 0
        ;;
    *"HOLD_FOR_QUEUE_TEST"*)
        printf '%s\n' "ready" > "$root/holding"
        i=0
        while [ ! -f "$root/release" ] && [ "$i" -lt 80 ]; do
            /bin/sleep 0.05
            i=$((i + 1))
        done
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-hold-$count\",\"last_agent_message\":\"HOLD_CHAIN_DONE\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-hold-$count\",\"result\":\"HOLD_CHAIN_REVIEW_DONE\"}"
        fi
        exit 0
        ;;
    *"PASS_BOT_A_TEST"*)
        if [ "$provider" = "codex" ]; then
            printf '%s\n' "{\"thread_id\":\"t-pass-$count\",\"last_agent_message\":\"(pass): already covered upstream\"}"
        else
            printf '%s\n' "{\"session_id\":\"s-pass-$count\",\"result\":\"BOT_B_SUBSTANTIVE_FINDING: Memory budget verified.\"}"
        fi
        exit 0
        ;;
esac

if [ "$provider" = "codex" ]; then
    printf '%s\n' "{\"thread_id\":\"t-gen-$count\",\"last_agent_message\":\"GENERIC_CODEX_REPLY\"}"
else
    printf '%s\n' "{\"session_id\":\"s-gen-$count\",\"result\":\"GENERIC_CLAUDE_REPLY\"}"
fi
exit 0
"#,
    )
    .expect("write fake provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[tokio::test]
async fn room_summary_pass_queue_and_new_chain_e2e() {
    let fixture = Fixture::start().await;
    fixture.create_two_bots().await;

    let (st, _) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": "room-summary-1",
                "name": "요약 테스트 룸",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, empty_sum) = fixture
        .request(
            Method::GET,
            "/api/bots/rooms/room-summary-1/summary",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{empty_sum}");
    assert_eq!(empty_sum["isEmpty"], json!(true));
    assert!(
        empty_sum["starterSuggestions"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "{empty_sum}"
    );

    let (st, sent) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-summary-1/messages",
            json!({ "content": "PASS_BOT_A_TEST check findings" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    let done = fixture
        .wait_for_room_condition("room-summary-1", "COMPLETED with pass", |r| {
            r["state"].as_str() == Some("COMPLETED")
        })
        .await;
    assert_eq!(done["passCount"].as_u64(), Some(1), "{done}");
    let msgs = done["messages"].as_array().expect("messages");
    assert!(
        msgs.iter()
            .any(|m| m["status"].as_str() == Some("passed") && m["senderBotId"] == "bot-a"),
        "expected passed status on bot-a message: {msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m["content"]
            .as_str()
            .is_some_and(|c| c.contains("BOT_B_SUBSTANTIVE_FINDING"))),
        "{msgs:?}"
    );

    let (st, sum_resp) = fixture
        .request(
            Method::GET,
            "/api/rooms/room-summary-1/summary",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sum_resp}");
    assert_eq!(sum_resp["isEmpty"], json!(false));
    assert_eq!(sum_resp["passCount"].as_u64(), Some(1));
    let summary_text = sum_resp["summary"].as_str().expect("summary text");
    assert!(
        summary_text.contains("BOT_B_SUBSTANTIVE_FINDING"),
        "{summary_text}"
    );
    assert!(
        !summary_text.contains("already covered upstream"),
        "pass turn leaked into summary: {summary_text}"
    );

    fixture.hold_turn("HOLD_FOR_QUEUE_TEST first turn").await;

    let (st, conflict_chain) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/chains",
            json!({}),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict_chain}");
    assert_eq!(conflict_chain["error"]["code"], "room_turn_running");

    let (st, bad_q) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/queue",
            json!({ "content": "   " }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_q}");
    assert_eq!(bad_q["error"]["code"], "invalid_request");

    let (st, q_cancel) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/messages",
            json!({ "content": "CANCEL_ME_QUEUED", "sendMode": "queue" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{q_cancel}");
    assert_eq!(q_cancel["queued"], json!(true), "{q_cancel}");
    let cancel_qid = q_cancel["queueItem"]["queueId"]
        .as_str()
        .expect("queueId")
        .to_string();

    let (st, q_keep) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/messages",
            json!({ "content": "DRAIN_QUEUED_FOLLOWUP", "sendMode": "queue" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{q_keep}");
    assert_eq!(q_keep["queuedCount"].as_u64(), Some(2), "{q_keep}");

    let (st, del_miss) = fixture
        .request(
            Method::DELETE,
            "/api/bots/rooms/room-summary-1/queue/rq_missing",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{del_miss}");
    assert_eq!(del_miss["error"]["code"], "queue_item_not_found");

    let (st, del_ok) = fixture
        .request(
            Method::DELETE,
            &format!("/api/bots/rooms/room-summary-1/queue/{cancel_qid}"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_ok}");
    assert_eq!(del_ok["queue"].as_array().map(Vec::len), Some(1));

    fs::write(fixture.root.join("release"), b"go").expect("release holding turn");

    let drained = fixture
        .wait_for_room_condition("room-summary-1", "queued followup drained", |r| {
            r["state"].as_str() == Some("COMPLETED")
                && r["queuedCount"].as_u64() == Some(0)
                && r["messages"].as_array().is_some_and(|msgs| {
                    msgs.iter().any(|m| {
                        m["content"]
                            .as_str()
                            .is_some_and(|c| c.contains("QUEUED_DRAIN_CLAUDE_OK"))
                    })
                })
        })
        .await;
    assert!(
        !drained["messages"]
            .as_array()
            .expect("msgs")
            .iter()
            .any(|m| {
                m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("CANCEL_ME_QUEUED"))
            }),
        "canceled item should not execute"
    );

    let (st, follow_send) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/messages",
            json!({ "content": "FOLLOWUP_CROSS_CHAIN check next step" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{follow_send}");
    let after_follow = fixture
        .wait_for_room_condition("room-summary-1", "followup chain completed", |r| {
            r["state"].as_str() == Some("COMPLETED")
                && r["messages"].as_array().is_some_and(|msgs| {
                    msgs.iter().any(|m| {
                        m["content"]
                            .as_str()
                            .is_some_and(|c| c.contains("FOLLOWUP_FINDING_TWO"))
                    })
                })
        })
        .await;

    let prev_chain_id = after_follow["activeChainId"]
        .as_str()
        .expect("activeChainId")
        .to_string();

    let (st, new_chain) = fixture
        .request(
            Method::POST,
            "/api/rooms/room-summary-1/summary-chain",
            json!({
                "note": "Focus only on rollout checks next.",
                "prompt": "NEW_CHAIN_STARTER_RUN"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{new_chain}");
    assert_eq!(
        new_chain["previousChainId"].as_str(),
        Some(prev_chain_id.as_str())
    );
    let new_cid = new_chain["newChainId"]
        .as_str()
        .expect("newChainId")
        .to_string();
    assert_ne!(new_cid, prev_chain_id);
    let returned_summary = new_chain["summary"].as_str().expect("summary str");
    assert!(
        returned_summary.contains("BOT_B_SUBSTANTIVE_FINDING")
            && returned_summary.contains("QUEUED_DRAIN_CLAUDE_OK")
            && returned_summary.contains("FOLLOWUP_FINDING_TWO")
            && returned_summary.contains("Focus only on rollout checks next.")
            && !returned_summary.contains("already covered upstream"),
        "{new_chain}"
    );

    let after_chain = fixture
        .wait_for_room_condition("room-summary-1", "new chain starter completed", |r| {
            r["state"].as_str() == Some("COMPLETED")
                && r["activeChainId"].as_str() == Some(new_cid.as_str())
                && r["messages"].as_array().is_some_and(|msgs| {
                    msgs.iter().any(|m| {
                        m["content"]
                            .as_str()
                            .is_some_and(|c| c.contains("FRESH_CHAIN_REVIEW_OK"))
                    })
                })
        })
        .await;
    assert!(
        after_chain["messages"]
            .as_array()
            .expect("msgs")
            .iter()
            .any(|m| {
                m["authorRef"].as_str() == Some("summary")
                    && m["status"].as_str() == Some("summary")
                    && m["content"].as_str().is_some_and(|c| {
                        c.contains("이전 체인 컨텍스트 요약")
                            && c.contains("BOT_B_SUBSTANTIVE_FINDING")
                            && c.contains("FOLLOWUP_FINDING_TWO")
                    })
            }),
        "{after_chain}"
    );

    fs::remove_file(fixture.root.join("holding")).expect("reset provider readiness");
    fs::remove_file(fixture.root.join("release")).expect("reset provider release");
    fs::write(fixture.root.join("capacity-check"), b"hold").expect("hold capacity turn");
    fixture.hold_turn("Check the queue capacity").await;
    for idx in 0..50 {
        let (st_q, q_res) = fixture
            .request(
                Method::POST,
                "/api/bots/rooms/room-summary-1/queue",
                json!({ "content": format!("Overflow item {idx}") }),
            )
            .await;
        assert_eq!(st_q, StatusCode::OK, "idx {idx}: {q_res}");
    }
    let (st_full, q_full) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/queue",
            json!({ "content": "Overflow item 51" }),
        )
        .await;
    assert_eq!(st_full, StatusCode::CONFLICT, "{q_full}");
    assert_eq!(q_full["error"]["code"], "room_queue_full");

    fs::write(fixture.root.join("release"), b"go").expect("release capacity turn");
    let (st_arc, arc_resp) = fixture
        .request(Method::POST, "/api/rooms/room-summary-1/archive", json!({}))
        .await;
    assert_eq!(st_arc, StatusCode::OK, "{arc_resp}");

    let (st_q_arch, q_arch) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/queue",
            json!({ "content": "blocked" }),
        )
        .await;
    assert_eq!(
        st_q_arch,
        StatusCode::CONFLICT,
        "{q_q_arch}",
        q_q_arch = q_arch
    );
    assert_eq!(q_arch["error"]["code"], "room_not_active");

    let (st_c_arch, c_arch) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-summary-1/chains",
            json!({}),
        )
        .await;
    assert_eq!(st_c_arch, StatusCode::CONFLICT, "{c_arch}");
    assert_eq!(c_arch["error"]["code"], "room_archived");

    fixture.finish().await;
}

const CARRY_ROOM: &str = "room-carry-1395";
const CARRY_K1: &str = "AZURE-MAPLE-7291";
const CARRY_HEADING: &str = "이전 체인 컨텍스트 요약";
const CARRY_FILLER: &str = "PRE_FILLER_TOKEN";

fn write_capture_provider(path: &Path) {
    fs::write(
        path,
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
root=${0%/*}
mkdir -p "$root/prompts"
count=0
if [ -f "$root/count" ]; then
    read -r count < "$root/count"
fi
count=$((count + 1))
printf '%s\n' "$count" > "$root/count"
provider="codex"
prompt=""
prev=""
for arg in "$@"; do
    if [ "$arg" = "--tools" ]; then
        provider="claude"
    fi
    if [ "$prev" = "-p" ]; then
        prompt="$arg"
    fi
    prev="$arg"
done
if [ "$provider" = "codex" ]; then
    for arg do prompt="$arg"; done
fi
printf '%s' "$prompt" > "$root/prompts/$(printf '%04d' "$count")-$provider.txt"
if [ "$provider" = "codex" ]; then
    printf '%s\n' "{\"thread_id\":\"t-cap-$count\",\"last_agent_message\":\"CAPTURE_CODEX_ACK_$count\"}"
else
    printf '%s\n' "{\"session_id\":\"s-cap-$count\",\"result\":\"CAPTURE_CLAUDE_ACK_$count\"}"
fi
exit 0
"#,
    )
    .expect("write capture provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn captured_prompts(root: &Path) -> Vec<(String, String)> {
    let dir = root.join("prompts");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let body = fs::read_to_string(dir.join(&name)).expect("read prompt");
            (name, body)
        })
        .collect()
}

impl Fixture {
    async fn run_carry_round(&self, content: &str, expected_msgs: usize) -> Value {
        let (st, sent) = self
            .request(
                Method::POST,
                &format!("/api/rooms/{CARRY_ROOM}/messages"),
                json!({ "content": content }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{sent}");
        self.wait_for_room_condition(CARRY_ROOM, "carry round completed", |r| {
            r["state"].as_str() == Some("COMPLETED")
                && r["messages"]
                    .as_array()
                    .is_some_and(|msgs| msgs.len() >= expected_msgs)
        })
        .await
    }
}

#[tokio::test]
async fn idle_summary_chain_carryover_prompt_capture_e2e() {
    let fixture = Fixture::start_with(write_capture_provider).await;
    fixture.create_two_bots().await;
    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": CARRY_ROOM,
                "name": "압축 이월 룸",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let filler = format!("{CARRY_FILLER} ").repeat(300);
    fixture
        .run_carry_round(
            &format!("PRE_ROUND_ONE project code {CARRY_K1}. {filler}"),
            3,
        )
        .await;
    let pre_two_start = captured_prompts(&fixture.root).len();
    fixture.run_carry_round("PRE_ROUND_TWO continue", 6).await;
    let prompts = captured_prompts(&fixture.root);
    let pre_hop1 = prompts[pre_two_start].1.clone();
    assert!(pre_hop1.matches(CARRY_FILLER).count() >= 300, "{pre_hop1}");
    assert!(pre_hop1.contains("]: PRE_ROUND_ONE"), "{pre_hop1}");

    let secret = format!("ghp_{}", "A1b2C3d4E5".repeat(4));
    let (st, chain) = fixture
        .request(
            Method::POST,
            &format!("/api/rooms/{CARRY_ROOM}/chains"),
            json!({ "note": format!("keep going {secret}") }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{chain}");
    assert_eq!(chain["room"]["state"], "IDLE", "{chain}");
    let summary_chain = chain["newChainId"]
        .as_str()
        .expect("newChainId")
        .to_string();
    let summary_text = chain["summary"].as_str().expect("summary").to_string();
    assert_eq!(summary_text.matches(CARRY_K1).count(), 1, "{summary_text}");
    assert!(!summary_text.contains(&secret), "{summary_text}");

    let post_start = captured_prompts(&fixture.root).len();
    let done = fixture
        .run_carry_round("POST_ROUND recall the earlier project code", 9)
        .await;
    let prompts = captured_prompts(&fixture.root);
    let post: Vec<&(String, String)> = prompts[post_start..].iter().collect();
    assert_eq!(post.len(), 2, "{post:?}");
    eprintln!(
        "prompt_bytes pre_hop1={} post_hop1={} post_hop2={} pre_filler={} post_filler={}",
        pre_hop1.len(),
        post[0].1.len(),
        post[1].1.len(),
        pre_hop1.matches(CARRY_FILLER).count(),
        post[0].1.matches(CARRY_FILLER).count()
    );
    for (name, body) in &post {
        assert_eq!(body.matches(CARRY_K1).count(), 1, "{name}: {body}");
        assert_eq!(body.matches(CARRY_HEADING).count(), 1, "{name}: {body}");
        assert!(body.matches(CARRY_FILLER).count() <= 16, "{name}: {body}");
        assert!(!body.contains("]: PRE_ROUND_ONE"), "{name}: {body}");
        assert!(!body.contains("]: PRE_ROUND_TWO"), "{name}: {body}");
        assert!(!body.contains(&secret), "{name}: {body}");
    }
    assert!(post[1].1.contains("CAPTURE_CODEX_ACK"), "{}", post[1].1);
    assert!(
        post[0].1.len() < pre_hop1.len(),
        "post {} vs pre {}",
        post[0].1.len(),
        pre_hop1.len()
    );
    assert_eq!(done["activeChainId"], summary_chain.as_str(), "{done}");
    let post_owner = done["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|m| m["content"] == "POST_ROUND recall the earlier project code")
        .cloned()
        .expect("post owner message");
    assert_eq!(post_owner["chainId"], summary_chain.as_str());

    let long_note = format!("다음 작업 시작 {} 다음 작업 끝", "가".repeat(3_000));
    let (status, next) = fixture
        .request(
            Method::POST,
            &format!("/api/rooms/{CARRY_ROOM}/chains"),
            json!({"note": long_note}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(next["summary"].as_str().unwrap().len() > 8_192);
    let start = captured_prompts(&fixture.root).len();
    fixture.run_carry_round("AFTER_LONG_NOTE", 14).await;
    let captured = captured_prompts(&fixture.root);
    assert_eq!(captured.len() - start, 2);
    for (_, prompt) in &captured[start..] {
        assert_eq!(prompt.matches("다음 작업 시작").count(), 1);
        assert_eq!(prompt.matches("다음 작업 끝").count(), 1);
        assert!(prompt.contains("POST_ROUND recall"));
        assert!(!prompt.contains("]: PRE_ROUND_ONE"));
        assert!(!prompt.contains(&secret));
    }
    fixture.finish().await;
}
