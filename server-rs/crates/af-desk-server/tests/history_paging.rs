#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::history_paging::TOOL_OUTPUT_STORED_MAX_BYTES;
use af_desk_db::rusqlite::params;
use af_desk_db::write::now_millis;
use af_desk_db::{BotMessagePhase, DeskDb};
use af_desk_server::bot_chat_runner::{
    compact_bot_conversation_checkpoint, should_reseed_bot_resume,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::disk_guard::{DiskGuard, StorageGate};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::lock::DeskServerLock;
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::storage_maintenance_task::run_storage_maintenance_tick;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "history-paging-e2e-token-0123456789abcdef";

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("history-paging-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create lock home");
        let server = spawn_server(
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
                migrations_dir: Some(migrations_dir()),
                version: "history-paging-test".to_string(),
                instance_id: "history-paging-test".to_string(),
                attach_port: None,
                headless_host: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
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
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let val = serde_json::from_slice(&raw).expect("parse json");
        (status, val)
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

#[tokio::test]
async fn room_and_bot_cursor_paging_tool_output_blobs_and_verified_backups_work() {
    let fixture = Fixture::start().await;
    let db = fixture.open_db();

    db.create_bot(&json!({
        "botId": "bot-hist-1",
        "displayName": "History Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    db.create_or_upsert_p4_room(&json!({
        "roomId": "room-page-e2e",
        "name": "Paged Room",
        "mode": "coordinator",
        "memberBotIds": ["bot-hist-1"]
    }))
    .expect("create room");

    for idx in 0..95 {
        db.send_p4_room_message(
            "room-page-e2e",
            &json!({ "content": format!("room message {idx}") }),
        )
        .expect("seed room msg");
    }

    let (st, page1) = fixture
        .request(
            Method::GET,
            "/api/bots/rooms/room-page-e2e/messages?limit=40",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{page1}");
    assert_eq!(page1["messages"].as_array().expect("msgs").len(), 40);
    assert_eq!(page1["hasMore"], true);
    assert_eq!(page1["totalCount"], 95);
    let c1 = page1["nextBeforeSeq"]
        .as_str()
        .expect("nextBeforeSeq string")
        .to_string();

    db.send_p4_room_message(
        "room-page-e2e",
        &json!({ "content": "inserted mid-scroll" }),
    )
    .expect("insert mid-scroll");

    let (st, page2) = fixture
        .request(
            Method::GET,
            &format!("/api/bots/rooms/room-page-e2e/messages?beforeSeq={c1}&limit=40"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{page2}");
    assert_eq!(page2["messages"].as_array().expect("msgs").len(), 40);
    assert_eq!(page2["hasMore"], true);
    let c2 = page2["nextBeforeSeq"]
        .as_str()
        .expect("nextBeforeSeq 2")
        .to_string();

    let (st, page3) = fixture
        .request(
            Method::GET,
            &format!("/api/bots/rooms/room-page-e2e/messages?beforeSeq={c2}&limit=40"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{page3}");
    assert_eq!(page3["messages"].as_array().expect("msgs").len(), 15);
    assert_eq!(page3["hasMore"], false);
    assert!(page3["nextBeforeSeq"].is_null());

    let mut all_seqs: Vec<i64> = Vec::new();
    for page in [&page3, &page2, &page1] {
        for msg in page["messages"].as_array().expect("msgs") {
            all_seqs.push(msg["seqOrder"].as_i64().expect("seqOrder"));
        }
    }
    let expected: Vec<i64> = (0..95).collect();
    assert_eq!(
        all_seqs, expected,
        "paged union must be exact without duplicates or gaps"
    );

    let (st, bad_cursor) = fixture
        .request(
            Method::GET,
            "/api/bots/rooms/room-page-e2e/messages?beforeSeq=notanumber",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_cursor}");
    assert_eq!(bad_cursor["error"]["code"], "invalid_cursor");

    let (st, bad_limit) = fixture
        .request(
            Method::GET,
            "/api/bots/rooms/room-page-e2e/messages?limit=500",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_limit}");
    assert_eq!(bad_limit["error"]["code"], "invalid_limit");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-e2e', 'bot-hist-1', 'E2E Conv', 1000, 1000)",
            [],
        )?;
        for seq in 1..=5i64 {
            conn.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at)
                 VALUES (?1, 'conv-e2e', 'bot-hist-1', ?2, 'assistant', ?3, ?4)",
                params![format!("bm-{seq}"), seq, format!("bot reply {seq}"), 1000 + seq],
            )?;
        }
        Ok(())
    })
    .expect("seed bot messages");

    let huge_output = format!(
        "token=sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF {}",
        "a".repeat(80_000)
    );
    let stored_blob = db
        .store_tool_output_blob("bot_chat_message", "bm-5", &huge_output)
        .expect("store blob");

    let (st, bot_page) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-hist-1/messages?conversationId=conv-e2e&limit=3",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bot_page}");
    let bot_msgs = bot_page["messages"].as_array().expect("bot msgs");
    assert_eq!(bot_msgs.len(), 3);
    assert_eq!(bot_page["hasMore"], true);
    assert!(bot_page["nextBeforeSeq"].is_string());
    assert_eq!(bot_msgs[2]["toolOutputBlobId"], stored_blob.blob_id);
    assert_eq!(bot_msgs[2]["truncated"], true);
    assert!(bot_msgs[2]["pageSeq"].is_string());
    assert_eq!(bot_msgs[2]["contentRevision"], 0);

    let (st, blob_resp) = fixture
        .request(
            Method::GET,
            &format!("/api/bots/tool-output/{}", stored_blob.blob_id),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{blob_resp}");
    assert_eq!(blob_resp["byteLen"], TOOL_OUTPUT_STORED_MAX_BYTES as i64);
    assert_eq!(blob_resp["truncated"], true);
    assert!(
        !blob_resp["content"]
            .as_str()
            .unwrap_or("")
            .contains("sk-ant-api03")
    );

    let (st, missing_blob) = fixture
        .request(
            Method::GET,
            "/api/bots/tool-output/tblob_missing",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_blob}");
    assert_eq!(missing_blob["error"]["code"], "blob_not_found");

    let (st, bad_bot_cursor) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-hist-1/messages?beforeSeq=-5",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_bot_cursor}");
    assert_eq!(bad_bot_cursor["error"]["code"], "invalid_cursor");

    let (st, bad_bot_limit) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-hist-1/messages?limit=0",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_bot_limit}");
    assert_eq!(bad_bot_limit["error"]["code"], "invalid_limit");

    fixture
        .server
        .set_test_disk_free_bytes(Some((19u64 * 1024 * 1024 * 1024) / 10));
    let (st, low_disk) = fixture
        .request(Method::POST, "/api/bots/backups", json!({}))
        .await;
    assert_eq!(st, StatusCode::INSUFFICIENT_STORAGE, "{low_disk}");
    assert_eq!(low_disk["error"]["code"], "insufficient_storage");

    fixture
        .server
        .set_test_disk_free_bytes(Some(4u64 * 1024 * 1024 * 1024));
    let (st, ok_backup) = fixture
        .request(Method::POST, "/api/bots/backups", json!({}))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ok_backup}");
    assert_eq!(ok_backup["integrityOk"], true);
    assert_eq!(ok_backup["foreignKeysOk"], true);
    assert!(
        ok_backup.get("path").is_none(),
        "must not leak absolute server path"
    );
    let file_name = ok_backup["fileName"].as_str().expect("backup fileName");
    assert!(!file_name.contains('/') && !file_name.contains('\\'));
    let backup_path = fixture.root.join("data").join("backups").join(file_name);
    assert!(backup_path.is_file());

    let (st, room_big_msg) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-page-e2e/messages",
            json!({
                "originClass": "owner",
                "content": format!("BIG_ROOM_PROSE_{}", "z".repeat(22_000)),
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{room_big_msg}");
    let (st, room_big_page) = fixture
        .request(
            Method::GET,
            "/api/bots/rooms/room-page-e2e/messages?limit=1",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{room_big_page}");
    let latest_room_msg = &room_big_page["messages"][0];
    assert!(
        latest_room_msg["content"].as_str().unwrap_or("").len() > 22_000,
        "user-visible Markdown prose must NOT be destructively truncated in DB"
    );

    let big_tool_turn = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-hist-1",
            &json!({
                "conversationId": "conv-tool-spill",
                "content": "run tool"
            }),
            Some("pending"),
        )
        .expect("create bot chat turn for tool spill");
    let assistant_mid = big_tool_turn["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant messageId");
    let big_secret_prose = format!(
        "Secret prose {} sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF",
        "p".repeat(20_000)
    );
    assert!(
        db.update_bot_chat_message_content(
            assistant_mid,
            &big_secret_prose,
            BotMessagePhase::Pass1
        )
        .is_err(),
        "check_secret_verdict must reject >16KiB secret prose rather than silently spilling it"
    );
    let big_tool_events = vec![json!({
        "name": "shell",
        "output": format!("TOOL_OUT_START_{}", "t".repeat(25_000))
    })];
    db.update_bot_chat_message_content_with_phase_and_tool_events(
        assistant_mid,
        "Clean assistant summary intact",
        BotMessagePhase::Done,
        &big_tool_events,
    )
    .expect("update assistant with oversized tool event");
    let (st, tool_page) = fixture
        .request(
            Method::GET,
            "/api/bots/bot-hist-1/messages?conversationId=conv-tool-spill&limit=5",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{tool_page}");
    let tool_msg = tool_page["messages"]
        .as_array()
        .expect("msgs")
        .iter()
        .find(|m| m["messageId"].as_str() == Some(assistant_mid))
        .expect("spilled assistant message");
    assert_eq!(tool_msg["content"], "Clean assistant summary intact");
    assert_eq!(tool_msg["truncated"], true);
    let auto_tool_blob_id = tool_msg["toolOutputBlobId"]
        .as_str()
        .expect("auto-spilled toolOutputBlobId");
    let (st, fetched_tool_blob) = fixture
        .request(
            Method::GET,
            &format!("/api/bots/tool-output/{auto_tool_blob_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fetched_tool_blob}");
    assert!(
        fetched_tool_blob["content"]
            .as_str()
            .unwrap_or("")
            .starts_with("TOOL_OUT_START_")
    );

    let proj_seq: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT through_seq FROM projection_mark WHERE consumer = 'realtime_hub'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("realtime_hub projection_mark advanced via real event publish");
    assert!(proj_seq > 0);

    let (st, att_post) = fixture
        .request(
            Method::POST,
            "/api/bots/rooms/room-page-e2e/messages",
            json!({
                "originClass": "owner",
                "content": "with attachment",
                "attachments": [{
                    "name": "sample.txt",
                    "mimeType": "text/plain",
                    "dataBase64": "aGVsbG8="
                }],
                "autoRun": false
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{att_post}");
    let (registered_blobs, pinned_blobs): (i64, i64) = db
        .with_conn(|conn| {
            let reg: i64 = conn.query_row(
                "SELECT COUNT(*) FROM temp_blob WHERE kind = 'chat_attachment'",
                [],
                |r| r.get(0),
            )?;
            let pins: i64 = conn.query_row(
                "SELECT COUNT(*) FROM blob_pin WHERE kind = 'chat_message' AND owner_id = 'room-page-e2e'",
                [],
                |r| r.get(0),
            )?;
            Ok((reg, pins))
        })
        .expect("temp_blob registered and pinned from real attachment upload");
    assert!(registered_blobs >= 1);
    assert!(
        pinned_blobs >= 1,
        "committed attachments must be pinned against 24h auto-deletion"
    );

    let (st, del_room) = fixture
        .request(Method::DELETE, "/api/bots/rooms/room-page-e2e", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{del_room}");
    assert_eq!(del_room["purgeQueued"], true);
    let remaining_room_pins: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM blob_pin WHERE kind = 'chat_message' AND owner_id = 'room-page-e2e'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("query pins after room delete");
    assert_eq!(
        remaining_room_pins, 0,
        "room delete must unpin room attachments for GC"
    );
    let (st, gone_room) = fixture
        .request(Method::GET, "/api/bots/rooms/room-page-e2e", Value::Null)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{gone_room}");

    db.create_bot(&json!({
        "botId": "bot-hist-other",
        "displayName": "Other Bot",
        "role": "researcher"
    }))
    .expect("create other bot");
    let (st, cross_bot_del) = fixture
        .request(
            Method::DELETE,
            "/api/bots/bot-hist-other/conversations/conv-e2e",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{cross_bot_del}");
    assert_eq!(cross_bot_del["error"]["code"], "conversation_not_found");

    let (st, missing_conv_del) = fixture
        .request(
            Method::DELETE,
            "/api/bots/bot-hist-1/conversations/conv-does-not-exist",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_conv_del}");
    assert_eq!(missing_conv_del["error"]["code"], "conversation_not_found");

    let pre_delete = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-hist-1",
            &json!({
                "conversationId": "conv-e2e",
                "clientMessageId": "cmid-purge-replay",
                "content": "pre-delete msg"
            }),
            None,
        )
        .expect("seed turn with clientMessageId before delete");
    assert_eq!(pre_delete["conversationId"], "conv-e2e");
    let pre_delete_dup = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-hist-1",
            &json!({
                "conversationId": "conv-e2e",
                "clientMessageId": "cmid-purge-replay",
                "content": "pre-delete msg"
            }),
            None,
        )
        .expect("duplicate replay succeeds before delete");
    assert_eq!(pre_delete_dup["duplicate"], true);

    let (st, del_conv) = fixture
        .request(
            Method::DELETE,
            "/api/bots/bot-hist-1/conversations/conv-e2e",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_conv}");
    assert_eq!(del_conv["purgeQueued"], true);
    let append_err = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-hist-1",
            &json!({ "conversationId": "conv-e2e", "content": "late append" }),
            None,
        )
        .expect_err("appending to a conversation queued for purge must be rejected");
    assert!(matches!(
        append_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));
    let replay_same_conv_err = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-hist-1",
            &json!({
                "conversationId": "conv-e2e",
                "clientMessageId": "cmid-purge-replay",
                "content": "pre-delete msg"
            }),
            None,
        )
        .expect_err("duplicate clientMessageId on purging conv must fail");
    assert!(matches!(
        replay_same_conv_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));
    let replay_cross_conv_err = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-hist-1",
            &json!({
                "conversationId": "conv-fresh-other",
                "clientMessageId": "cmid-purge-replay",
                "content": "pre-delete msg"
            }),
            None,
        )
        .expect_err("duplicate clientMessageId whose stored_conv is purging must fail");
    assert!(matches!(
        replay_cross_conv_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));
    let host_replay_err = db
        .persist_host_controlled_chat_turn(
            af_desk_db::write_bots::HostChatTurnInput {
                bot_id: "bot-hist-1",
                conversation_id: "conv-e2e",
                client_message_id: Some("cmid-purge-replay"),
                title: None,
                user_content: "pre-delete msg",
                assistant_content: "reply",
                tool_events: &[],
            },
            |_, _| panic!("purging conversation must not receive files"),
        )
        .expect_err("persist_host_controlled_chat_turn must reject purging conversation");
    assert!(matches!(
        host_replay_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));

    fixture.finish().await;
}

#[tokio::test]
async fn dc1_compaction_excludes_approval_and_run_messages_and_estop_guards_maintenance() {
    let root = std::env::temp_dir().join(format!("dc1-compact-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("create root");
    let db_path = root.join("agentflow.db");
    let db = Arc::new(DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db"));

    assert!(should_reseed_bot_resume(150_000, 200_000));
    assert!(!should_reseed_bot_resume(149_999, 200_000));
    assert!(should_reseed_bot_resume(96_000, 128_000));
    assert!(!should_reseed_bot_resume(95_999, 128_000));

    db.create_bot(&json!({
        "botId": "bot-dc1",
        "displayName": "DC1 Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-dc1', 'bot-dc1', 'DC1 Conv', 1000, 1000)",
            [],
        )?;
        for seq in 1..=25i64 {
            let (content, linked_approval, linked_run) = match seq {
                2 => ("APPROVAL_SECRET_DECISION_COPY", Some("appr-1"), None),
                3 => ("CODING_RUN_STATE_COPY", None, Some("run-1")),
                4 => (
                    "Normal note with key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF",
                    None,
                    None,
                ),
                _ => ("Ordinary research finding", None, None),
            };
            conn.execute(
                "INSERT INTO bot_chat_messages (
                    message_id, conversation_id, bot_id, seq, role, content,
                    linked_approval_id, linked_run_id, created_at
                 ) VALUES (?1, 'conv-dc1', 'bot-dc1', ?2, 'user', ?3, ?4, ?5, ?6)",
                params![
                    format!("dc1-m-{seq}"),
                    seq,
                    content,
                    linked_approval,
                    linked_run,
                    1000 + seq
                ],
            )?;
        }
        Ok(())
    })
    .expect("seed dc1 conversation");

    let blocked_estop = compact_bot_conversation_checkpoint(&db, "bot-dc1", "conv-dc1", 26, true)
        .expect("compact under estop");
    assert!(blocked_estop.is_none());

    let no_resume_compact = af_desk_server::bot_chat_runner::resolve_bot_resume_decision(
        &db,
        &af_desk_server::bot_chat_runner::BotResumeDecisionInput {
            bot_id: "bot-dc1",
            conversation_id: "conv-dc1",
            before_seq: 26,
            incoming_resume_token: None,
            last_input_tokens: 1_000,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("resolve without resume token compacts older turns");
    assert!(!no_resume_compact.reseeded);
    assert!(no_resume_compact.effective_resume_token.is_none());
    let no_resume_handoff = no_resume_compact
        .handoff_context
        .as_deref()
        .expect("no-resume handoff");
    assert!(no_resume_handoff.contains("[Conversation Summary]"));
    assert!(no_resume_handoff.contains("Ordinary research finding"));

    let cp = db
        .get_prompt_checkpoint("conversation", "conv-dc1")
        .expect("read checkpoint")
        .expect("checkpoint persisted");
    assert!(!cp.summary.contains("APPROVAL_SECRET_DECISION_COPY"));
    assert!(!cp.summary.contains("CODING_RUN_STATE_COPY"));
    assert!(!cp.summary.contains("sk-ant-api03"));
    assert!(cp.summary.contains("Ordinary research finding"));

    let estop_readonly = compact_bot_conversation_checkpoint(&db, "bot-dc1", "conv-dc1", 26, true)
        .expect("read existing checkpoint under estop")
        .expect("existing checkpoint must remain readable during estop");
    assert_eq!(estop_readonly.summary, cp.summary);

    let reseed = af_desk_server::bot_chat_runner::resolve_bot_resume_decision(
        &db,
        &af_desk_server::bot_chat_runner::BotResumeDecisionInput {
            bot_id: "bot-dc1",
            conversation_id: "conv-dc1",
            before_seq: 26,
            incoming_resume_token: Some("resume-tok-old-123"),
            last_input_tokens: 155_000,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("resolve reseed decision");
    assert!(reseed.reseeded);
    assert!(reseed.effective_resume_token.is_none());
    let handoff = reseed.handoff_context.as_deref().expect("reseed handoff");
    assert!(handoff.contains("[Conversation Summary]"));
    assert!(handoff.contains("Ordinary research finding"));

    let reseed_inv = af_desk_server::bot_chat_runner::build_bot_pass_invocation(
        "claude",
        "Continue analysis",
        Some("claude-sonnet-4-5"),
        None,
        "SYSTEM_ROLE_AND_PINNED_SKILL_RULE_MUST_SURVIVE",
        reseed.handoff_context.as_deref(),
        af_desk_server::session_runner::ToolProfile::ReadOnlyExplorer,
    );
    assert!(
        !reseed_inv.args.iter().any(|a| a == "--resume"),
        "reseeded invocation must omit --resume: {:?}",
        reseed_inv.args
    );
    let joined_args = reseed_inv.args.join("\n");
    assert!(joined_args.contains("SYSTEM_ROLE_AND_PINNED_SKILL_RULE_MUST_SURVIVE"));
    assert!(joined_args.contains("[Conversation Summary]"));

    let keep_resume = af_desk_server::bot_chat_runner::resolve_bot_resume_decision(
        &db,
        &af_desk_server::bot_chat_runner::BotResumeDecisionInput {
            bot_id: "bot-dc1",
            conversation_id: "conv-dc1",
            before_seq: 26,
            incoming_resume_token: Some("resume-tok-fresh-456"),
            last_input_tokens: 12_000,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("keep resume below threshold");
    assert!(!keep_resume.reseeded);
    assert_eq!(
        keep_resume.effective_resume_token.as_deref(),
        Some("resume-tok-fresh-456")
    );
    assert!(keep_resume.handoff_context.is_none());

    let shot_dir = root.join("bots").join("bot-dc1").join("screenshots");
    fs::create_dir_all(&shot_dir).expect("create shot dir");
    let shot_file = shot_dir.join("incident.png");
    fs::write(&shot_file, b"evidence").expect("write screenshot");
    db.with_write_tx(|tx| {
        DeskDb::register_temp_blob(
            tx,
            "tb-shot-1",
            "bots/bot-dc1/screenshots/incident.png",
            "bot_screenshot",
            now_millis() - 5_000,
        )
    })
    .expect("register screenshot");
    db.set_estop(true).expect("enable estop");

    let realtime = Arc::new(Batch4State::default());
    let gate = Arc::new(StorageGate::default());
    let disk_guard = Arc::new(DiskGuard::new());
    disk_guard.set_override_free_bytes(Some((19u64 * 1024 * 1024 * 1024) / 10));

    let report =
        run_storage_maintenance_tick(&db, &realtime, &gate, &disk_guard, &root, &["realtime_hub"])
            .await;
    assert!(report.estop_active);
    assert_eq!(report.skipped_estop_screenshots, 1);
    assert!(report.skipped_low_disk);
    assert!(shot_file.exists());

    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn server_acquires_lock_before_opening_sqlite_database() {
    let root = std::env::temp_dir().join(format!("lock-before-db-{}", uuid::Uuid::new_v4()));
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("create lock home");
    let _held = DeskServerLock::acquire(&lock_home).expect("acquire lock first");

    let err = spawn_server(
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
            version: "lock-order-test".to_string(),
            instance_id: "lock-order-test".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        None,
    )
    .await
    .err()
    .expect("second server must fail on lock contention");
    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("lock") || msg.contains("running"),
        "unexpected error: {msg}"
    );
    assert!(
        !data_dir.join("agentflow.db").exists(),
        "server must fail lock acquisition BEFORE creating/opening SQLite DB"
    );

    drop(_held);
    fs::create_dir_all(&data_dir).expect("create data dir");
    let legacy_db_path = data_dir.join("agentflow.db");
    {
        let conn = af_desk_db::rusqlite::Connection::open(&legacy_db_path).expect("open legacy");
        conn.execute_batch(
            "PRAGMA auto_vacuum = NONE;
             CREATE TABLE legacy_marker (id INTEGER PRIMARY KEY, val TEXT NOT NULL);
             INSERT INTO legacy_marker VALUES (1, 'preserved');",
        )
        .expect("seed legacy none auto_vacuum db");
    }
    let started = spawn_server(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: root.join("lock"),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "startup-autovac-test".to_string(),
            instance_id: "startup-autovac-test".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        None,
    )
    .await
    .expect("start server with legacy auto_vacuum=NONE db");
    let mode: i64 = {
        let conn =
            af_desk_db::rusqlite::Connection::open(&legacy_db_path).expect("open migrated db");
        conn.query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))
            .expect("read auto_vacuum mode")
    };
    assert_eq!(
        mode, 2,
        "startup must migrate legacy DB to auto_vacuum=INCREMENTAL before open"
    );
    started.shutdown().await;

    let _ = fs::remove_dir_all(root);
}
