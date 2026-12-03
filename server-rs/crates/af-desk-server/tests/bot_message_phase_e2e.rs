#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::rusqlite::params;
use af_desk_db::{BotMessagePhase, DeskDb};
use af_desk_server::bot_chat_runner::turn_order::{TurnEnqueueMeta, TurnOrderRegistry};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Notify, Semaphore};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "phase-e2e-test-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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
            assert!(
                payload.get("phase").and_then(Value::as_str).is_some(),
                "every bot.chat.message WS event must carry phase: {payload}"
            );
            assert!(
                payload.get("isFinal").and_then(Value::as_bool).is_some(),
                "every bot.chat.message WS event must carry isFinal: {payload}"
            );
            if payload["messageId"] == sent["userMessage"]["messageId"] {
                assert_eq!(payload["phase"], "done");
                assert_eq!(payload["isFinal"], true);
                saw_user_insert_event = true;
            } else if payload["messageId"].as_str() == Some(&assistant_id) {
                let phase = payload["phase"].as_str().expect("phase").to_string();
                let is_final = payload["isFinal"].as_bool().expect("isFinal");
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
async fn a04_turn_order_registry_serializes_same_conversation_without_holding_semaphore() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": "bot-order",
        "displayName": "Order Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    let registry = Arc::new(TurnOrderRegistry::new());
    let mut tickets_conv_a = Vec::new();
    for idx in 1..=3 {
        let (_, ticket) = registry
            .enqueue_with_commit(|| {
                let res = db.upsert_bot_chat_turn_with_initial_content(
                    "bot-order",
                    &json!({
                        "conversationId": "conv-a",
                        "content": format!("turn {idx}")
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
            .expect("enqueue conv-a");
        tickets_conv_a.push(ticket.expect("ticket"));
    }

    let expected_seqs: Vec<i64> = tickets_conv_a.iter().map(|t| t.user_seq()).collect();
    assert_eq!(registry.queue_snapshot("conv-a"), expected_seqs);

    let (_, ticket_conv_b) = registry
        .enqueue_with_commit(|| {
            let res = db.upsert_bot_chat_turn_with_initial_content(
                "bot-order",
                &json!({
                    "conversationId": "conv-b",
                    "content": "independent turn"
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
        .expect("enqueue conv-b");
    let ticket_conv_b = ticket_conv_b.expect("ticket b");

    let semaphore = Arc::new(Semaphore::new(1));
    let release_first = Arc::new(Notify::new());
    let first_started = Arc::new(Notify::new());
    let execution_order = Arc::new(Mutex::new(Vec::<(String, i64)>::new()));

    let mut iter = tickets_conv_a.into_iter();
    let t1 = iter.next().expect("t1");
    let t2 = iter.next().expect("t2");
    let t3 = iter.next().expect("t3");

    let h1 = {
        let sem = Arc::clone(&semaphore);
        let started = Arc::clone(&first_started);
        let release = Arc::clone(&release_first);
        let log = Arc::clone(&execution_order);
        let db1 = db.clone();
        tokio::spawn(async move {
            t1.wait_until_head().await;
            started.notify_one();
            release.notified().await;
            let _permit = sem.acquire_owned().await.expect("permit 1");
            log.lock()
                .expect("lock")
                .push(("conv-a".to_string(), t1.user_seq()));
            db1.update_bot_chat_message_content_with_phase(
                t1.assistant_message_id(),
                "done 1",
                BotMessagePhase::Done,
            )
            .expect("done 1");
            t1.mark_terminal_committed();
            t1.release_queue_slot();
        })
    };

    first_started.notified().await;

    let h2 = {
        let sem = Arc::clone(&semaphore);
        let log = Arc::clone(&execution_order);
        let db2 = db.clone();
        tokio::spawn(async move {
            t2.wait_until_head().await;
            let _permit = sem.acquire_owned().await.expect("permit 2");
            log.lock()
                .expect("lock")
                .push(("conv-a".to_string(), t2.user_seq()));
            db2.update_bot_chat_message_content_with_phase(
                t2.assistant_message_id(),
                "done 2",
                BotMessagePhase::Done,
            )
            .expect("done 2");
            t2.mark_terminal_committed();
            t2.release_queue_slot();
        })
    };

    let h3 = {
        let sem = Arc::clone(&semaphore);
        let log = Arc::clone(&execution_order);
        let db3 = db.clone();
        tokio::spawn(async move {
            t3.wait_until_head().await;
            let _permit = sem.acquire_owned().await.expect("permit 3");
            log.lock()
                .expect("lock")
                .push(("conv-a".to_string(), t3.user_seq()));
            db3.update_bot_chat_message_content_with_phase(
                t3.assistant_message_id(),
                "done 3",
                BotMessagePhase::Done,
            )
            .expect("done 3");
            t3.mark_terminal_committed();
            t3.release_queue_slot();
        })
    };

    tokio::task::yield_now().await;

    let conv_b_completed = tokio::time::timeout(Duration::from_secs(2), async {
        ticket_conv_b.wait_until_head().await;
        let _permit = semaphore.clone().acquire_owned().await.expect("permit b");
        execution_order
            .lock()
            .expect("lock")
            .push(("conv-b".to_string(), ticket_conv_b.user_seq()));
        db.update_bot_chat_message_content_with_phase(
            ticket_conv_b.assistant_message_id(),
            "done b",
            BotMessagePhase::Done,
        )
        .expect("done b");
        ticket_conv_b.mark_terminal_committed();
        ticket_conv_b.release_queue_slot();
    })
    .await;
    assert!(
        conv_b_completed.is_ok(),
        "queued conv-a turns must not hold provider semaphore permits while waiting"
    );

    release_first.notify_one();
    h1.await.expect("h1");
    h2.await.expect("h2");
    h3.await.expect("h3");

    let conv_a_order: Vec<i64> = execution_order
        .lock()
        .expect("lock")
        .iter()
        .filter(|(c, _)| c == "conv-a")
        .map(|(_, seq)| *seq)
        .collect();
    assert_eq!(conv_a_order, expected_seqs);
    assert!(registry.queue_snapshot("conv-a").is_empty());
    assert!(registry.queue_snapshot("conv-b").is_empty());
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
async fn a04_concurrent_http_turns_on_same_conversation_execute_in_strict_user_seq_order() {
    let root = std::env::temp_dir().join(format!("phase-e2e-serial-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("create root");
    let order_log = root.join("exec-order.log");
    let script = format!(
        "#!/bin/sh\n\
         prompt=\"\"\n\
         for arg in \"$@\"; do\n\
           prompt=\"$arg\"\n\
         done\n\
         case \"$prompt\" in\n\
           *\"TURN_TWO\"*)\n\
             printf 'start:2\\n' >> \"{}\"\n\
             printf 'end:2\\n' >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"answer two\"}}'\n\
             ;;\n\
           *\"TURN_ONE\"*)\n\
             printf 'start:1\\n' >> \"{}\"\n\
             sleep 0.25\n\
             printf 'end:1\\n' >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"answer one\"}}'\n\
             ;;\n\
           *)\n\
             printf '%s\\n' '{{\"result\":\"fallback\"}}'\n\
             ;;\n\
         esac\n",
        order_log.display(),
        order_log.display(),
        order_log.display(),
        order_log.display(),
    );
    let fixture = ServerFixture::start_with_script(root, &script).await;

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-serial-e2e",
                "slug": "bot-serial-e2e",
                "displayName": "Serial Bot",
                "role": "researcher",
                "provider": "claude"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st1, resp1) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-serial-e2e/messages",
            json!({
                "conversationId": "conv-serial",
                "content": "TURN_ONE"
            }),
        )
        .await;
    assert_eq!(st1, StatusCode::CREATED, "{resp1}");
    let seq1 = resp1["userMessage"]["seq"].as_i64().expect("seq1");

    let (st2, resp2) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-serial-e2e/messages",
            json!({
                "conversationId": "conv-serial",
                "content": "TURN_TWO"
            }),
        )
        .await;
    assert_eq!(st2, StatusCode::CREATED, "{resp2}");
    let seq2 = resp2["userMessage"]["seq"].as_i64().expect("seq2");
    assert!(seq1 < seq2, "expected seq1 < seq2, got {seq1} vs {seq2}");

    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let (st, page) = fixture
            .request(
                Method::GET,
                "/api/bots/bot-serial-e2e/messages?conversationId=conv-serial&limit=10",
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{page}");
        let msgs = page["messages"].as_array().expect("messages");
        let done_assistants = msgs
            .iter()
            .filter(|m| m["role"] == "assistant" && m["phase"] == "done" && m["isFinal"] == true)
            .count();
        if done_assistants == 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for both serialized turns to complete: {page}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    let raw_log = fs::read_to_string(&order_log).expect("read execution order log");
    let lines: Vec<&str> = raw_log.lines().collect();
    assert_eq!(
        lines,
        vec!["start:1", "end:1", "start:2", "end:2"],
        "second turn on same conversation must not start until first turn finishes"
    );

    fixture.finish().await;
}
