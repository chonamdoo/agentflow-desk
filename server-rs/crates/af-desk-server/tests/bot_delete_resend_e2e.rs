#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

use af_desk_db::DeskDb;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "bot-delete-resend-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(15);

struct ChildServerFixture {
    child: Option<Child>,
    port: u16,
    root: PathBuf,
    bin_dir: PathBuf,
    token_path: PathBuf,
    lock_home: PathBuf,
    home_dir: PathBuf,
    data_dir: PathBuf,
}

impl Drop for ChildServerFixture {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write executable script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

impl ChildServerFixture {
    async fn start(tag: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("bot-del-resend-{tag}-{}", uuid::Uuid::new_v4()));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&home_dir).expect("home dir");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");

        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

        let mut fx = Self {
            child: None,
            port: 0,
            root,
            bin_dir,
            token_path,
            lock_home,
            home_dir,
            data_dir,
        };
        fx.spawn_child();
        fx
    }

    fn spawn_child(&mut self) {
        let stderr_file = fs::File::create(self.root.join("server.stderr")).expect("stderr log");
        let mut child = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ))
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("HOME", &self.home_dir)
        .env("PATH", format!("{}:/usr/bin:/bin", self.bin_dir.display()))
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            self.token_path.to_str().expect("token path"),
            "--lock-home",
            self.lock_home.to_str().expect("lock path"),
            "--data-dir",
            self.data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr_file))
        .spawn()
        .expect("spawn af-desk-server");

        let stdout = child.stdout.take().expect("stdout pipe");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read ready line");
        assert!(n > 0, "af-desk-server exited before ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
        let port = ready["port"].as_u64().expect("ready port") as u16;
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
        });
        self.port = port;
        self.child = Some(child);
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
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
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"));
        let bytes = match body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                serde_json::to_vec(&v).expect("serialize body")
            }
            None => Vec::new(),
        };
        let req = builder
            .body(Full::new(Bytes::from(bytes)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_bot_reply_settled(&self, bot_id: &str, expected_assistant_count: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, chat) = self
                    .api(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{chat}");
                if let Some(msgs) = chat["messages"].as_array() {
                    let settled_count = msgs
                        .iter()
                        .filter(|m| {
                            m["role"] == "assistant"
                                && m["phase"] == "done"
                                && m["isFinal"] == true
                                && m["content"]
                                    .as_str()
                                    .is_some_and(|c| c.contains("가짜 응답 완료"))
                        })
                        .count();
                    if settled_count >= expected_assistant_count {
                        return chat;
                    }
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("timed out waiting for settled bot reply")
    }
}

fn install_fake_claude(fx: &ChildServerFixture) {
    write_executable(
        &fx.bin_dir.join("claude"),
        r#"#!/bin/sh
set -eu
printf '%s\n' '{"type":"result","result":"가짜 응답 완료","usage":{"input_tokens":40,"output_tokens":15}}'
"#,
    );
}

#[tokio::test]
async fn bot_delete_conversation_allows_fresh_resend_rejects_deleted_id_and_survives_restart() {
    let mut fx = ChildServerFixture::start("1932").await;
    install_fake_claude(&fx);

    let bot_id = "bot-del-resend";
    let (st, acc) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-claude-del-resend",
                "providerKind": "claude",
                "label": "Claude Fake",
                "authMode": "subscription_cli",
                "defaultModel": "claude-sonnet-4-6"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{acc}");

    let (st, created_bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "Delete Resend Bot",
                "agentHarness": "claude"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");

    let (st, send1) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "content": "첫 번째 메시지" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{send1}");
    let conv1 = send1["conversationId"].as_str().expect("conv1").to_string();
    assert_eq!(conv1, format!("conv-{bot_id}"));
    let settled1 = fx.wait_bot_reply_settled(bot_id, 1).await;
    assert_eq!(settled1["conversationId"], conv1);

    let (st, usage_before_delete) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/bot:{bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_before_delete}");
    assert_eq!(
        usage_before_delete["contextUsage"]["compaction"]["conversationId"],
        conv1
    );
    assert!(
        usage_before_delete["contextUsage"]["usedTokens"]
            .as_i64()
            .is_some_and(|v| v > 0),
        "{usage_before_delete}"
    );

    let (st, del1) = fx
        .api(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/conversations/{conv1}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del1}");
    assert_eq!(del1["ok"], true);
    assert_eq!(del1["purgeQueued"], true);

    let (st, explicit_deleted) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({
                "conversationId": conv1,
                "content": "삭제된 대화 직접 호출"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{explicit_deleted}");
    assert_eq!(explicit_deleted["error"]["code"], "conversation_not_found");

    let (st, refresh_empty) = fx
        .api(
            Method::GET,
            &format!("/api/bots/{bot_id}/messages?limit=40"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{refresh_empty}");
    let expected_conv2 = format!("conv-{bot_id}-2");
    assert_eq!(refresh_empty["conversationId"], expected_conv2);
    assert_eq!(
        refresh_empty["messages"]
            .as_array()
            .expect("messages")
            .len(),
        0
    );

    let (st, usage_after_delete) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/bot:{bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{usage_after_delete}");
    assert_eq!(
        usage_after_delete["contextUsage"]["compaction"]["conversationId"],
        expected_conv2
    );
    assert_eq!(usage_after_delete["contextUsage"]["usageStatus"], "unknown");
    assert!(
        usage_after_delete["contextUsage"]["usedTokens"].is_null(),
        "{usage_after_delete}"
    );

    let (st, send2) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({
                "content": "삭제 후 첫 새 메시지",
                "attachments": [{
                    "name": "note.txt",
                    "mimeType": "text/plain",
                    "dataBase64": "aGVsbG8="
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{send2}");
    let conv2 = send2["conversationId"].as_str().expect("conv2").to_string();
    assert_eq!(conv2, expected_conv2);
    assert_ne!(conv2, conv1);
    let settled2 = fx.wait_bot_reply_settled(bot_id, 1).await;
    assert_eq!(settled2["conversationId"], conv2);

    let (st, send3) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "content": "같은 새 대화 후속 메시지" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{send3}");
    assert_eq!(send3["conversationId"], conv2);
    let settled3 = fx.wait_bot_reply_settled(bot_id, 2).await;
    assert_eq!(settled3["conversationId"], conv2);
    assert_eq!(settled3["messages"].as_array().expect("messages").len(), 4);

    let db = fx.open_db();
    loop {
        let out = db.run_history_purge_batch(50).expect("purge batch");
        if out.deleted_rows == 0 && out.jobs_completed == 0 {
            break;
        }
    }
    let conv1_purge_done: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT done FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1",
                [&conv1],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("conv1 history_purge row");
    assert_eq!(conv1_purge_done, 1);
    drop(db);

    fx.stop();
    fx.spawn_child();

    let (st, after_restart) = fx
        .api(
            Method::GET,
            &format!("/api/bots/{bot_id}/messages?limit=40"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after_restart}");
    assert_eq!(after_restart["conversationId"], conv2);
    assert_eq!(
        after_restart["messages"]
            .as_array()
            .expect("messages")
            .len(),
        4
    );

    let (st, explicit_deleted_post_restart) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({
                "conversationId": conv1,
                "content": "재시작 후 삭제된 대화 직접 호출"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{explicit_deleted_post_restart}");
    assert_eq!(
        explicit_deleted_post_restart["error"]["code"],
        "conversation_not_found"
    );

    let (st, del2) = fx
        .api(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/conversations/{conv2}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del2}");

    let (st, send4) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "content": "두 번째 삭제 후 새 메시지" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{send4}");
    let conv3 = send4["conversationId"].as_str().expect("conv3").to_string();
    assert_eq!(conv3, format!("conv-{bot_id}-3"));
    let settled4 = fx.wait_bot_reply_settled(bot_id, 1).await;
    assert_eq!(settled4["conversationId"], conv3);

    let (st, explicit_deleted_conv2) = fx
        .api(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({
                "conversationId": conv2,
                "content": "두 번째 삭제 대화 직접 호출"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{explicit_deleted_conv2}");
    assert_eq!(
        explicit_deleted_conv2["error"]["code"],
        "conversation_not_found"
    );
}
