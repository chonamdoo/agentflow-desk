#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use af_desk_db::rusqlite::params;
use af_desk_db::{BotMessagePhase, DeskDb};
use af_desk_server::bot_chat_runner::turn_order::{TurnEnqueueMeta, TurnOrderRegistry};
use af_desk_server::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, prepare_bot_chat_turn_with_registry, run_bot_turn_with_semaphore,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "phase-e2e-test-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

struct ServerFixture {
    server: RunningServer,
    root: PathBuf,
}

impl ServerFixture {
    async fn start_with_script(root: PathBuf, script: &str) -> Self {
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock home");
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
                data_dir: Some(data_dir),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
                version: "phase-e2e-test".to_string(),
                instance_id: "phase-e2e-test".to_string(),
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
        let cli = root.join("fake-provider.sh");
        write_executable(&cli, script);
        server.set_test_provider_bin(Some(cli));
        Self { server, root }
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
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn connect_ws(&self) -> TestSocket {
        let url = format!("ws://127.0.0.1:{}/ws", self.server.port());
        let mut req = url.into_client_request().expect("ws req");
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {TOKEN}").parse().expect("auth header"),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("connect ws");
        let _ = tokio::time::timeout(TIMEOUT, ws.next()).await;
        ws
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, script: &str) {
    fs::write(path, script).expect("write script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

fn deep_drill_script() -> &'static str {
    r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
prompt=""
for arg in "$@"; do
  prompt="$arg"
done
case "$prompt" in
  *"<rewritten_prompt>"*)
    printf '%s\n' '{"result":"1단계 분석\n<rewritten_prompt>정밀 검증을 수행하세요.</rewritten_prompt>"}'
    ;;
  *)
    printf '%s\n' '{"result":"2단계 최종 결과입니다."}'
    ;;
esac
"#
}

#[tokio::test]
async fn a01_a07_a08_deep_drill_emits_phase_and_is_final_across_ws_legacy_and_paged_http() {
    let root = std::env::temp_dir().join(format!("phase-e2e-a01-{}", uuid::Uuid::new_v4()));
    let fixture = ServerFixture::start_with_script(root, deep_drill_script()).await;

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-phase-e2e",
                "slug": "bot-phase-e2e",
                "displayName": "Phase E2E Bot",
                "role": "researcher",
                "provider": "claude",
                "executionMode": "rewrite_and_execute"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let mut ws = fixture.connect_ws().await;

    let (st, sent) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-phase-e2e/messages",
            json!({
                "conversationId": "conv-phase-e2e",
                "content": "심화 분석해 줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    assert_eq!(sent["userMessage"]["phase"], "done");
    assert_eq!(sent["userMessage"]["isFinal"], true);
    assert_eq!(sent["assistantMessage"]["phase"], "pending");
    assert_eq!(sent["assistantMessage"]["isFinal"], false);
    let assistant_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant id")
        .to_string();

    let mut observed_assistant_phases: Vec<(String, bool)> = Vec::new();
    let mut saw_user_insert_event = false;
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(remaining, ws.next()).await
        else {
            break;
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let events: Vec<&Value> = if frame["type"] == "events" {
            frame["events"]
                .as_array()
                .map(|arr| arr.iter().collect())
                .unwrap_or_default()
        } else if frame["type"] == "bot.chat.message" {
            vec![&frame]
        } else {
            Vec::new()
        };
        for ev in events {
            if ev["type"] != "bot.chat.message" {
                continue;
            }
            let payload = &ev["payload"];
            if payload["messageId"] == sent["userMessage"]["messageId"] {
                assert!(
                    payload.get("phase").is_none() && payload.get("isFinal").is_none(),
                    "user insert bot.chat.message event must keep minimal payload: {payload}"
                );
                saw_user_insert_event = true;
            } else if payload["messageId"].as_str() == Some(&assistant_id) {
                let phase = payload
                    .get("phase")
                    .and_then(Value::as_str)
                    .expect("assistant update WS event must carry phase")
                    .to_string();
                let is_final = payload
                    .get("isFinal")
                    .and_then(Value::as_bool)
                    .expect("assistant update WS event must carry isFinal");
                observed_assistant_phases.push((phase, is_final));
            }
        }
        if observed_assistant_phases
            .last()
            .is_some_and(|(p, f)| p == "done" && *f)
        {
            break;
        }
    }

    assert!(saw_user_insert_event, "expected initial user WS event");
    assert_eq!(
        observed_assistant_phases,
        vec![
            ("pass1".to_string(), false),
            ("pass2".to_string(), false),
            ("done".to_string(), true),
        ]
    );

    let (st, legacy) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-phase-e2e/messages?conversationId=conv-phase-e2e",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{legacy}");
    let legacy_msgs = legacy["messages"].as_array().expect("legacy messages");
    assert_eq!(legacy_msgs.len(), 2);
    assert_eq!(legacy_msgs[0]["phase"], "done");
    assert_eq!(legacy_msgs[0]["isFinal"], true);
    assert_eq!(legacy_msgs[1]["phase"], "done");
    assert_eq!(legacy_msgs[1]["isFinal"], true);

    let (st, paged) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-phase-e2e/messages?limit=20",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{paged}");
    assert_eq!(paged["conversationId"], "conv-phase-e2e");
    let paged_msgs = paged["messages"].as_array().expect("paged messages");
    assert_eq!(paged_msgs.len(), 2);
    assert_eq!(paged_msgs[0]["phase"], "done");
    assert_eq!(paged_msgs[0]["isFinal"], true);
    assert_eq!(paged_msgs[1]["phase"], "done");
    assert_eq!(paged_msgs[1]["isFinal"], true);

    let _ = ws.close(None).await;
    fixture.finish().await;
}

#[tokio::test]
async fn a04_production_execute_bot_turn_waits_for_queue_before_acquiring_semaphore() {
    let root = std::env::temp_dir().join(format!("phase-e2e-sem-{}", uuid::Uuid::new_v4()));
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    let started_a1 = root.join("started-a1.flag");
    let release_a1 = root.join("release-a1.flag");
    let order_log = root.join("exec-order.log");
    let fake_cli = root.join("fake-provider.sh");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         prompt=\"\"\n\
         for arg in \"$@\"; do\n\
           prompt=\"$arg\"\n\
         done\n\
         case \"$prompt\" in\n\
           *\"CONV_A_TURN_2\"*)\n\
             printf 'start:a2\\n' >> \"{}\"\n\
             printf 'end:a2\\n' >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"answer a2\"}}'\n\
             ;;\n\
           *\"CONV_A_TURN_1\"*)\n\
             printf 'start:a1\\n' >> \"{}\"\n\
             touch \"{}\"\n\
             while [ ! -f \"{}\" ]; do\n\
               sleep 0.02\n\
             done\n\
             printf 'end:a1\\n' >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"answer a1\"}}'\n\
             ;;\n\
           *\"CONV_B_TURN_1\"*)\n\
             printf 'start:b1\\n' >> \"{}\"\n\
             printf 'end:b1\\n' >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"answer b1\"}}'\n\
             ;;\n\
           *)\n\
             printf '%s\\n' '{{\"result\":\"fallback\"}}'\n\
             ;;\n\
         esac\n",
        order_log.display(),
        order_log.display(),
        order_log.display(),
        started_a1.display(),
        release_a1.display(),
        order_log.display(),
        order_log.display(),
        order_log.display(),
    );
    write_executable(&fake_cli, &script);

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    db.create_bot(&json!({
        "botId": "bot-sem-order",
        "slug": "bot-sem-order",
        "displayName": "Sem Order Bot",
        "role": "researcher",
        "provider": "claude"
    }))
    .expect("create bot");

    let state = Arc::new(Batch3State::default());
    *state
        .env
        .test_provider_bin
        .lock()
        .expect("lock provider bin") = Some(fake_cli);
    let runtime = BotChatRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&state.bot),
        realtime: Arc::new(Batch4State::default()),
        data_dir: data_dir.clone(),
    };

    let registry = Arc::new(TurnOrderRegistry::new());
    let (_, turn_a1) = prepare_bot_chat_turn_with_registry(
        &db,
        "bot-sem-order",
        &json!({ "conversationId": "conv-a", "content": "CONV_A_TURN_1" }),
        BotChatOrigin::Direct,
        Arc::clone(&registry),
    )
    .expect("prepare a1");
    let turn_a1 = turn_a1.expect("turn a1");

    let (_, turn_a2) = prepare_bot_chat_turn_with_registry(
        &db,
        "bot-sem-order",
        &json!({ "conversationId": "conv-a", "content": "CONV_A_TURN_2" }),
        BotChatOrigin::Direct,
        Arc::clone(&registry),
    )
    .expect("prepare a2");
    let turn_a2 = turn_a2.expect("turn a2");

    let (_, turn_b1) = prepare_bot_chat_turn_with_registry(
        &db,
        "bot-sem-order",
        &json!({ "conversationId": "conv-b", "content": "CONV_B_TURN_1" }),
        BotChatOrigin::Direct,
        Arc::clone(&registry),
    )
    .expect("prepare b1");
    let turn_b1 = turn_b1.expect("turn b1");

    let semaphore = Arc::new(Semaphore::new(2));

    let h_a1 = {
        let rt = runtime.clone();
        let sem = Arc::clone(&semaphore);
        tokio::spawn(async move { run_bot_turn_with_semaphore(&rt, &turn_a1, None, sem).await })
    };

    let start_deadline = tokio::time::Instant::now() + TIMEOUT;
    while !started_a1.exists() {
        assert!(
            tokio::time::Instant::now() < start_deadline,
            "timed out waiting for conv-a turn 1 to enter provider"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let h_a2 = {
        let rt = runtime.clone();
        let sem = Arc::clone(&semaphore);
        tokio::spawn(async move { run_bot_turn_with_semaphore(&rt, &turn_a2, None, sem).await })
    };

    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        semaphore.available_permits(),
        1,
        "queued conv-a turn 2 must NOT acquire the 2nd semaphore permit while waiting in TurnOrderRegistry"
    );

    let b1_res = tokio::time::timeout(
        Duration::from_secs(4),
        run_bot_turn_with_semaphore(&runtime, &turn_b1, None, Arc::clone(&semaphore)),
    )
    .await
    .expect("conv-b turn 1 must complete while conv-a turn 1 holds 1 permit and turn 2 is queued")
    .expect("conv-b turn 1 succeeds");
    assert_eq!(b1_res, "answer b1");

    fs::write(&release_a1, b"go").expect("release a1");
    assert_eq!(h_a1.await.expect("join a1").expect("a1 ok"), "answer a1");
    assert_eq!(h_a2.await.expect("join a2").expect("a2 ok"), "answer a2");

    let lines: Vec<String> = fs::read_to_string(&order_log)
        .expect("read log")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        lines,
        vec![
            "start:a1", "start:b1", "end:b1", "end:a1", "start:a2", "end:a2"
        ]
    );
    assert!(registry.queue_snapshot("conv-a").is_empty());
    assert!(registry.queue_snapshot("conv-b").is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a05_undisarmed_turn_ticket_drop_and_panic_mark_open_row_failed_and_unblock_next() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": "bot-drop",
        "displayName": "Drop Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    let registry = Arc::new(TurnOrderRegistry::new());
    let enqueue = |content: &str| {
        registry
            .enqueue_with_commit(|| {
                let res = db.upsert_bot_chat_turn_with_initial_content(
                    "bot-drop",
                    &json!({
                        "conversationId": "conv-drop",
                        "content": content
                    }),
                    Some("생각 중…"),
                )?;
                let meta = TurnEnqueueMeta {
                    conversation_id: res["conversationId"].as_str().expect("conv").to_owned(),
                    user_seq: res["userMessage"]["seq"].as_i64().expect("seq"),
                    assistant_message_id: res["assistantMessage"]["messageId"]
                        .as_str()
                        .expect("mid")
                        .to_owned(),
                    db: db.clone(),
                };
                Ok::<_, af_desk_db::DbError>((res, Some(meta)))
            })
            .expect("enqueue")
            .1
            .expect("ticket")
    };

    let t_pending_panic = enqueue("panic in pending");
    let pending_mid = t_pending_panic.assistant_message_id().to_string();

    let t_pass2_drop = enqueue("drop in pass2");
    let pass2_mid = t_pass2_drop.assistant_message_id().to_string();
    db.update_bot_chat_message_content_with_phase(
        &pass2_mid,
        "1단계 결과 유지",
        BotMessagePhase::Pass2,
    )
    .expect("advance to pass2");

    let panic_handle = tokio::spawn(async move {
        t_pending_panic.wait_until_head().await;
        panic!("simulated turn panic");
    });
    assert!(panic_handle.await.is_err());

    tokio::time::timeout(Duration::from_secs(2), t_pass2_drop.wait_until_head())
        .await
        .expect("next ticket must unblock after panicking head drops");
    drop(t_pass2_drop);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let msgs = db
            .list_bot_chat_messages("bot-drop", Some("conv-drop"))
            .expect("list");
        let p1 = msgs
            .iter()
            .find(|m| m["messageId"].as_str() == Some(&pending_mid))
            .expect("pending row");
        let p2 = msgs
            .iter()
            .find(|m| m["messageId"].as_str() == Some(&pass2_mid))
            .expect("pass2 row");
        if p1["phase"] == "failed" && p2["phase"] == "failed" {
            assert_eq!(p1["isFinal"], true);
            assert_eq!(p1["reasonCode"], "abandoned");
            assert_eq!(p1["content"], "실행 실패 · 작업이 비정상 종료되었습니다.");

            assert_eq!(p2["isFinal"], true);
            assert_eq!(p2["reasonCode"], "abandoned");
            assert_eq!(p2["content"], "1단계 결과 유지");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for TurnTicket::drop abandon writes: p1={p1}, p2={p2}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(registry.queue_snapshot("conv-drop").is_empty());
}

#[tokio::test]
async fn a06_server_boot_reconciles_orphaned_open_rows_without_touching_terminal_rows() {
    let root = std::env::temp_dir().join(format!("phase-e2e-boot-{}", uuid::Uuid::new_v4()));
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    let db_path = data_dir.join("agentflow.db");

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("seed db");
        db.create_bot(&json!({
            "botId": "bot-boot-e2e",
            "displayName": "Boot Bot",
            "role": "researcher"
        }))
        .expect("create bot");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                 VALUES ('conv-boot-e2e', 'bot-boot-e2e', 'Boot Conv', 1000, 1000)",
                [],
            )?;
            conn.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
                 VALUES ('bm-open-pending', 'conv-boot-e2e', 'bot-boot-e2e', 1, 'assistant', '생각 중…', 'pending', 1001)",
                params![],
            )?;
            conn.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
                 VALUES ('bm-open-pass1', 'conv-boot-e2e', 'bot-boot-e2e', 2, 'assistant', '1단계 진행', 'pass1', 1002)",
                params![],
            )?;
            conn.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
                 VALUES ('bm-closed-done', 'conv-boot-e2e', 'bot-boot-e2e', 3, 'assistant', '완료됨', 'done', 1003)",
                params![],
            )?;
            Ok(())
        })
        .expect("seed rows");
        db.close().expect("close seed db");
    }

    let fixture = ServerFixture::start_with_script(root, deep_drill_script()).await;
    let (st, page) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-boot-e2e/messages?limit=20",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{page}");
    assert_eq!(page["conversationId"], "conv-boot-e2e");
    let msgs = page["messages"].as_array().expect("messages");
    let find = |id: &str| {
        msgs.iter()
            .find(|m| m["messageId"].as_str() == Some(id))
            .expect("find row")
    };

    assert_eq!(find("bm-open-pending")["phase"], "failed");
    assert_eq!(find("bm-open-pending")["isFinal"], true);
    assert_eq!(find("bm-open-pending")["reasonCode"], "orphaned_on_boot");
    assert_eq!(
        find("bm-open-pending")["content"],
        "실행 실패 · 서버 재시작으로 중단됨"
    );

    assert_eq!(find("bm-open-pass1")["phase"], "failed");
    assert_eq!(find("bm-open-pass1")["isFinal"], true);
    assert_eq!(find("bm-open-pass1")["reasonCode"], "orphaned_on_boot");
    assert_eq!(find("bm-open-pass1")["content"], "1단계 진행");

    assert_eq!(find("bm-closed-done")["phase"], "done");
    assert_eq!(find("bm-closed-done")["isFinal"], true);
    assert_eq!(find("bm-closed-done")["reasonCode"], Value::Null);
    assert_eq!(find("bm-closed-done")["content"], "완료됨");

    fixture.finish().await;
}

#[tokio::test]
async fn a04_concurrent_prepare_bot_chat_turn_commits_and_executes_in_strict_user_seq_order() {
    let root = std::env::temp_dir().join(format!("phase-e2e-serial-{}", uuid::Uuid::new_v4()));
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    let order_log = root.join("exec-order.log");
    let fake_cli = root.join("fake-provider.sh");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         prompt=\"\"\n\
         for arg in \"$@\"; do\n\
           prompt=\"$arg\"\n\
         done\n\
         tag=$(printf '%s' \"$prompt\" | grep -oE 'CONC_TAG_[0-9]+' | tail -n 1)\n\
         printf 'start:%s\\n' \"$tag\" >> \"{}\"\n\
         sleep 0.05\n\
         printf 'end:%s\\n' \"$tag\" >> \"{}\"\n\
         printf '{{\"result\":\"done %s\"}}\\n' \"$tag\"\n",
        order_log.display(),
        order_log.display(),
    );
    write_executable(&fake_cli, &script);

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    db.create_bot(&json!({
        "botId": "bot-serial-e2e",
        "slug": "bot-serial-e2e",
        "displayName": "Serial Bot",
        "role": "researcher",
        "provider": "claude"
    }))
    .expect("create bot");

    let state = Arc::new(Batch3State::default());
    *state
        .env
        .test_provider_bin
        .lock()
        .expect("lock provider bin") = Some(fake_cli);
    let runtime = BotChatRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&state.bot),
        realtime: Arc::new(Batch4State::default()),
        data_dir: data_dir.clone(),
    };
    let registry = Arc::new(TurnOrderRegistry::new());
    let turn_count = 4usize;
    let barrier = Arc::new(Barrier::new(turn_count));

    let mut prep_handles = Vec::with_capacity(turn_count);
    for idx in 1..=turn_count {
        let db_c = Arc::clone(&db);
        let reg_c = Arc::clone(&registry);
        let bar_c = Arc::clone(&barrier);
        prep_handles.push(tokio::task::spawn_blocking(move || {
            let tag = format!("CONC_TAG_{idx}");
            bar_c.wait();
            let (resp, turn) = prepare_bot_chat_turn_with_registry(
                &db_c,
                "bot-serial-e2e",
                &json!({
                    "conversationId": "conv-serial",
                    "content": tag
                }),
                BotChatOrigin::Direct,
                reg_c,
            )
            .expect("prepare concurrent turn");
            let user_seq = resp["userMessage"]["seq"].as_i64().expect("user_seq");
            (user_seq, tag, turn.expect("turn"))
        }));
    }

    let mut prepared = Vec::with_capacity(turn_count);
    for h in prep_handles {
        prepared.push(h.await.expect("join prepare"));
    }

    let mut sorted_by_seq: Vec<(i64, String)> = prepared
        .iter()
        .map(|(seq, tag, _)| (*seq, tag.clone()))
        .collect();
    sorted_by_seq.sort_by_key(|(seq, _)| *seq);
    let expected_seqs: Vec<i64> = sorted_by_seq.iter().map(|(seq, _)| *seq).collect();
    assert_eq!(
        registry.queue_snapshot("conv-serial"),
        expected_seqs,
        "TurnOrderRegistry queue order must strictly match committed user_seq order"
    );

    let semaphore = Arc::new(Semaphore::new(4));
    let mut exec_handles = Vec::with_capacity(turn_count);
    for (_, _, turn) in prepared.into_iter().rev() {
        let rt = runtime.clone();
        let sem = Arc::clone(&semaphore);
        exec_handles.push(tokio::spawn(async move {
            run_bot_turn_with_semaphore(&rt, &turn, None, sem).await
        }));
    }

    for h in exec_handles {
        h.await.expect("join exec").expect("exec ok");
    }

    let mut expected_log = Vec::with_capacity(turn_count * 2);
    for (_, tag) in &sorted_by_seq {
        expected_log.push(format!("start:{tag}"));
        expected_log.push(format!("end:{tag}"));
    }
    let actual_log: Vec<String> = fs::read_to_string(&order_log)
        .expect("read log")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        actual_log, expected_log,
        "concurrent turns on same conversation must execute non-overlappingly in strict user_seq order"
    );
    assert!(registry.queue_snapshot("conv-serial").is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a09_stop_route_and_setting_off_close_bot_restart_continues() {
    let root = std::env::temp_dir().join(format!("phase-e2e-stop-{}", uuid::Uuid::new_v4()));
    let fixture = ServerFixture::start_with_script(root.clone(), deep_drill_script()).await;
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    db.create_bot(&json!({
        "botId": "bot-stop-e2e",
        "displayName": "Stop Bot",
        "role": "researcher",
        "harness": "claude"
    }))
    .expect("create bot");
    let open_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-stop-e2e",
            &json!({ "conversationId": "conv-stop-e2e", "content": "working" }),
            Some("pending"),
        )
        .expect("open msg");
    let open_mid = open_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid")
        .to_string();

    let (st, reply) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-stop-e2e/conversations/conv-stop-e2e/stop",
            json!({}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{reply}");
    let (phase, reason, content): (String, Option<String>, String) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT phase, reason_code, content FROM bot_chat_messages WHERE message_id = ?1",
                [&open_mid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .expect("read stopped msg");
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("turn_cancelled"));
    assert_eq!(
        content,
        af_desk_db::bot_restart_continue::USER_STOP_FAILURE_CONTENT
    );
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile after stop");
    assert!(
        db.next_bot_restart_continue_except(&[])
            .expect("next")
            .is_none()
    );

    let pending_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-stop-e2e",
            &json!({ "conversationId": "conv-off-e2e", "content": "wait" }),
            Some("pending"),
        )
        .expect("pending msg");
    let pending_mid = pending_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid")
        .to_string();
    db.save_bot_turn_resume_meta(&pending_mid, &json!({ "unsupported": false }))
        .expect("save resume meta");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile pending");
    let (st, settings_reply) = fixture
        .request(
            Method::PATCH,
            "/api/settings",
            json!({ "sessions": { "continueAfterRestart": false } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{settings_reply}");
    let (state, off_reason): (String, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [&pending_mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("read off row");
    assert_eq!(state, "closed");
    assert_eq!(off_reason.as_deref(), Some("setting_off"));

    fixture.finish().await;
}
