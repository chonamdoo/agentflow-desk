#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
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

const TOKEN: &str = "bot-upload-redesign-token-0123456789abcdef";

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("bot-upload-rd952-{}", uuid::Uuid::new_v4()));
        Self::open(root).await
    }

    async fn open(root: PathBuf) -> Self {
        Self::open_with_discovery(root, true).await
    }

    async fn open_with_discovery(root: PathBuf, disable_discovery: bool) -> Self {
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
                version: "bot-upload-rd952".to_string(),
                instance_id: "bot-upload-rd952".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            root.join("home"),
            root.join("bin"),
            disable_discovery,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-cli.sh");
        write_fake_cli(&cli, &root.join("cli-calls.log"));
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
            .expect("http handshake");
        tokio::spawn(conn);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Full::new(Bytes::from(body.to_string())))
            .expect("build request");
        let response = sender.send_request(request).await.expect("http response");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let value = serde_json::from_slice(&bytes).expect("parse json");
        (status, value)
    }

    fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    fn snapshot_counts(&self) -> (usize, i64, i64, i64, i64, usize) {
        let root = self.data_dir();
        let conn = af_desk_db::rusqlite::Connection::open_with_flags(
            root.join("agentflow.db"),
            af_desk_db::rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open readonly sqlite");
        let (blobs, pins, artifacts, messages): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM temp_blob),
                        (SELECT COUNT(*) FROM blob_pin),
                        (SELECT COUNT(*) FROM artifacts),
                        (SELECT COUNT(*) FROM bot_chat_messages)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("query sqlite counts");
        let public_files = count_files_recursive(&root.join("chat-attachments/bots"));
        let cli_calls = fs::read_to_string(self.root.join("cli-calls.log"))
            .map(|text| text.lines().count())
            .unwrap_or(0);
        (public_files, blobs, pins, artifacts, messages, cli_calls)
    }

    async fn wait_for_cli_calls(&self, expected: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let calls = fs::read_to_string(self.root.join("cli-calls.log"))
                .map(|text| text.lines().count())
                .unwrap_or(0);
            if calls >= expected {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("timed out waiting for {expected} CLI calls, observed {calls}");
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn restart(self) -> Self {
        let root = self.root;
        self.server.shutdown().await;
        Self::open(root).await
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

fn count_files_recursive(dir: &Path) -> usize {
    if !dir.exists() {
        return 0;
    }
    fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            let entry = entry.expect("dir entry");
            let ft = entry.file_type().expect("file type");
            if ft.is_dir() && !ft.is_symlink() {
                count_files_recursive(&entry.path())
            } else {
                1
            }
        })
        .sum()
}

fn write_fake_cli(script_path: &Path, log_path: &Path) {
    let script = format!(
        "#!/bin/sh\nprintf 'call\\n' >> '{}'\nprintf '{{\"thread_id\":\"rd952-thread\",\"last_agent_message\":\"ok\"}}\\n'\n",
        log_path.display()
    );
    fs::write(script_path, script).expect("write fake cli");
    #[cfg(unix)]
    fs::set_permissions(script_path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

#[tokio::test]
async fn g15_prevention_counterexample_rejections_concurrent_dedup_and_restart() {
    let fixture = Fixture::start().await;
    for bot in [
        json!({"botId":"writer","slug":"writer","displayName":"Writer","agentHarness":"codex"}),
        json!({"botId":"peer-a","slug":"peer-a","displayName":"Peer A","agentHarness":"codex"}),
        json!({"botId":"peer-b","slug":"peer-b","displayName":"Peer B","agentHarness":"codex"}),
        json!({"botId":"publisher","slug":"publisher","displayName":"Publisher","agentHarness":"agy","writeMode":"workspace_write"}),
    ] {
        let (st, resp) = fixture.request(Method::POST, "/api/bots", bot).await;
        assert_eq!(st, StatusCode::CREATED, "{resp}");
    }

    let attachment = json!([{
        "name": "nine.txt",
        "mimeType": "text/plain",
        "dataBase64": "aGVsbG8tOTUy"
    }]);

    assert_eq!(fixture.snapshot_counts(), (0, 0, 0, 0, 0, 0));

    let (st, resp) = fixture
        .request(
            Method::POST,
            "/api/bots/writer/messages",
            json!({
                "content": "@peer-a @peer-b check",
                "clientMessageId": "rej-multi",
                "attachments": attachment
            }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["error"]["code"], "multiple_bot_mentions");
    assert_eq!(
        fixture.snapshot_counts(),
        (0, 0, 0, 0, 0, 0),
        "multiple_bot_mentions must leak zero files or DB rows"
    );

    let (st, resp) = fixture
        .request(
            Method::POST,
            "/api/bots/writer/messages",
            json!({
                "content": "hello",
                "clientMessageId": "rej-prov",
                "modelSelection": {"provider": "unknown-provider-xyz", "model": "x"},
                "attachments": attachment
            }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(
        fixture.snapshot_counts(),
        (0, 0, 0, 0, 0, 0),
        "unknown_provider must leak zero files or DB rows"
    );

    let (st, resp) = fixture
        .request(
            Method::POST,
            "/api/bots/writer/messages",
            json!({
                "content": "@publisher check",
                "clientMessageId": "rej-503",
                "attachments": attachment
            }),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["capability"], "providers.agy_read_only");
    assert_eq!(
        fixture.snapshot_counts(),
        (0, 0, 0, 0, 0, 0),
        "503 capability_unavailable must leak zero files or DB rows"
    );

    let body = json!({
        "content": "accepted turn",
        "clientMessageId": "dup-key-1",
        "attachments": attachment
    });
    let (r1, r2, r3) = tokio::join!(
        fixture.request(Method::POST, "/api/bots/writer/messages", body.clone()),
        fixture.request(Method::POST, "/api/bots/writer/messages", body.clone()),
        fixture.request(Method::POST, "/api/bots/writer/messages", body.clone()),
    );
    let statuses = [r1.0, r2.0, r3.0];
    assert_eq!(
        statuses
            .iter()
            .filter(|&&s| s == StatusCode::CREATED)
            .count(),
        1,
        "{statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|&&s| s == StatusCode::OK).count(),
        2,
        "{statuses:?}"
    );
    let asst_id = r1.1["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant id");
    assert_eq!(r2.1["assistantMessage"]["messageId"], asst_id);
    assert_eq!(r3.1["assistantMessage"]["messageId"], asst_id);
    fixture.wait_for_cli_calls(1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fixture.snapshot_counts(), (1, 1, 1, 1, 2, 1));

    let fixture = fixture.restart().await;
    let (st, replay) = fixture
        .request(Method::POST, "/api/bots/writer/messages", body)
        .await;
    assert_eq!(st, StatusCode::OK, "{replay}");
    assert_eq!(replay["assistantMessage"]["messageId"], asst_id);
    assert_eq!(fixture.snapshot_counts(), (1, 1, 1, 1, 2, 1));
    assert_eq!(
        count_files_recursive(&fixture.data_dir().join(".bot-upload-staging")),
        0
    );

    fixture.finish().await;
}

#[tokio::test]
async fn g15_prevention_blocks_symlink_directory_and_cross_bot_conversation_attacks() {
    let fixture = Fixture::start().await;
    for bot in [
        json!({"botId":"writer","slug":"writer","displayName":"Writer","agentHarness":"codex"}),
        json!({"botId":"peer","slug":"peer","displayName":"Peer","agentHarness":"codex"}),
    ] {
        let (st, resp) = fixture.request(Method::POST, "/api/bots", bot).await;
        assert_eq!(st, StatusCode::CREATED, "{resp}");
    }

    let attachment = json!([{
        "name": "probe.txt",
        "mimeType": "text/plain",
        "dataBase64": "aGVsbG8tOTUy"
    }]);

    #[cfg(unix)]
    {
        let outside_dir = fixture.root.join("outside-escape");
        fs::create_dir_all(&outside_dir).expect("outside dir");
        let bot_dir = fixture.data_dir().join("chat-attachments/bots/writer");
        fs::create_dir_all(&bot_dir).expect("bot dir");
        std::os::unix::fs::symlink(&outside_dir, bot_dir.join("conv-sym")).expect("symlink");

        let (st, resp) = fixture
            .request(
                Method::POST,
                "/api/bots/writer/messages",
                json!({
                    "conversationId": "conv-sym",
                    "content": "attack symlink",
                    "attachments": attachment
                }),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
        assert_eq!(resp["error"]["code"], "attachment_path_escape");
        assert_eq!(count_files_recursive(&outside_dir), 0);
        assert_eq!(fixture.snapshot_counts(), (1, 0, 0, 0, 0, 0));
        fs::remove_file(bot_dir.join("conv-sym")).expect("remove symlink");
    }

    let bot_dir = fixture.data_dir().join("chat-attachments/bots/writer");
    fs::create_dir_all(&bot_dir).expect("bot dir");
    fs::write(bot_dir.join("conv-file"), b"not-a-directory").expect("write file");
    let (st, resp) = fixture
        .request(
            Method::POST,
            "/api/bots/writer/messages",
            json!({
                "conversationId": "conv-file",
                "content": "attack file",
                "attachments": attachment
            }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(resp["error"]["code"], "attachment_path_escape");
    assert_eq!(
        fs::read(bot_dir.join("conv-file")).expect("read file"),
        b"not-a-directory"
    );
    fs::remove_file(bot_dir.join("conv-file")).expect("cleanup file");

    let (st, peer_turn) = fixture
        .request(
            Method::POST,
            "/api/bots/peer/messages",
            json!({
                "conversationId": "conv-peer-owned",
                "content": "seed peer conversation"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{peer_turn}");

    let (st, mismatch) = fixture
        .request(
            Method::POST,
            "/api/bots/writer/messages",
            json!({
                "conversationId": "conv-peer-owned",
                "content": "hijack other bot conv",
                "attachments": attachment
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{mismatch}");
    assert_eq!(mismatch["error"]["code"], "bot_conversation_mismatch");
    assert_eq!(
        count_files_recursive(&fixture.data_dir().join("chat-attachments/bots")),
        0
    );
    assert_eq!(
        count_files_recursive(&fixture.data_dir().join(".bot-upload-staging")),
        0
    );

    fixture.finish().await;
}

#[tokio::test]
async fn g15_recovery_counterexample_real_server_restart_preserves_reoccupied_and_restores_quarantined_directory()
 {
    let fixture = Fixture::start().await;
    let (st, resp) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({"botId":"writer","slug":"writer","displayName":"Writer","agentHarness":"codex"}),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{resp}");

    let root = fixture.root.clone();
    let data_dir = fixture.data_dir();
    fixture.server.shutdown().await;

    let dest_dir = data_dir.join("chat-attachments/bots/writer/conv-writer");
    fs::create_dir_all(&dest_dir).expect("dest dir");
    let qroot = data_dir.join(".bot-upload-staging/quarantine");
    fs::create_dir_all(&qroot).expect("quarantine dir");

    let blocked_name = format!("{}-blocked-dir.txt", uuid::Uuid::new_v4());
    let blocked_q = qroot.join("q-blocked");
    fs::create_dir_all(blocked_q.join("object/important")).expect("blocked payload dir");
    fs::write(
        blocked_q.join("object/important/data.txt"),
        b"must-not-lose",
    )
    .expect("write blocked payload");
    fs::write(
        blocked_q.join("manifest.json"),
        serde_json::to_vec(&json!({
            "version": 1,
            "bot_id": "writer",
            "conversation_id": "conv-writer",
            "file_name": blocked_name,
            "payload_name": "object"
        }))
        .expect("serialize blocked manifest"),
    )
    .expect("write blocked manifest");
    let blocked_dest = dest_dir.join(&blocked_name);
    fs::create_dir(&blocked_dest).expect("reoccupy with empty dir");

    let ready_name = format!("{}-ready-dir.txt", uuid::Uuid::new_v4());
    let ready_q = qroot.join("q-ready");
    fs::create_dir_all(ready_q.join("object/ready")).expect("ready payload dir");
    fs::write(ready_q.join("object/ready/note.txt"), b"restored-on-boot")
        .expect("write ready payload");
    fs::write(
        ready_q.join("manifest.json"),
        serde_json::to_vec(&json!({
            "version": 1,
            "bot_id": "writer",
            "conversation_id": "conv-writer",
            "file_name": ready_name,
            "payload_name": "object"
        }))
        .expect("serialize ready manifest"),
    )
    .expect("write ready manifest");
    let ready_dest = dest_dir.join(&ready_name);

    let fixture = Fixture::open(root).await;
    let (st, bots) = fixture.request(Method::GET, "/api/bots", Value::Null).await;
    assert_eq!(st, StatusCode::OK, "{bots}");

    assert_eq!(
        fs::read(ready_dest.join("ready/note.txt")).expect("read restored ready dir"),
        b"restored-on-boot"
    );
    assert!(!ready_q.exists());
    assert!(
        fs::symlink_metadata(&blocked_dest)
            .expect("stat blocked dest")
            .is_dir()
    );
    assert_eq!(
        fs::read_dir(&blocked_dest).expect("read empty dir").count(),
        0
    );
    assert_eq!(
        fs::read(blocked_q.join("object/important/data.txt")).expect("read preserved quarantine"),
        b"must-not-lose"
    );

    fs::remove_dir(&blocked_dest).expect("free blocked dest");
    let fixture = fixture.restart().await;
    assert_eq!(
        fs::read(blocked_dest.join("important/data.txt")).expect("read restored blocked dir"),
        b"must-not-lose"
    );
    assert!(!blocked_q.exists());

    fixture.finish().await;
}

#[tokio::test]
async fn visual_decision_needs_a_subscription_and_forces_read_only() {
    let root = std::env::temp_dir().join(format!("af-choice-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::create_dir_all(root.join("home")).unwrap();
    let bin = root.join("bin/codex");
    fs::write(&bin, r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *initialize*) echo '{"jsonrpc":"2.0","id":1,"result":{"userAgent":"test"}}' ;;
    *account/read*) echo '{"jsonrpc":"2.0","id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;
    *model/list*) echo '{"jsonrpc":"2.0","id":2,"result":{"data":[{"model":"gpt-5.4","displayName":"Test","isDefault":true}],"nextCursor":null}}'; break ;;
  esac
done
"#).unwrap();
    #[cfg(unix)]
    fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
    let f = Fixture::open_with_discovery(root, false).await;
    let script = f.root.join("fake-cli.sh");
    fs::write(&script,r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
case " $* " in
    *' -c sandbox_mode="read-only" '*) ;;
    *) exit 12 ;;
esac
while [ "$#" -gt 0 ]; do
    if [ "$1" = "--output-schema" ] && [ -s "$2" ]; then
        echo '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"{\"choice\":\"left\"}"}}'
        exit 0
    fi
    shift
done
exit 13
"#).unwrap();
    let (status,bot) = f.request(Method::POST,"/api/bots",json!({"botId":"vision","slug":"vision","displayName":"Vision","agentHarness":"codex","writeMode":"workspace_write"})).await;
    assert_eq!(status, StatusCode::CREATED, "{bot}");
    let path = "/api/bots/vision/messages";
    let mut body = json!({"visualDecision":"horizontal","content":"Choose","clientMessageId":"choice-one","modelSelection":{"provider":"codex","model":"gpt-5.4"},"attachments":[{"name":"test.png","mimeType":"image/png","dataBase64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aF7sAAAAASUVORK5CYII="}]});
    let (status, error) = f.request(Method::POST, path, body.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "invalid_visual_decision");
    assert_eq!(f.snapshot_counts(), (0, 0, 0, 0, 0, 0));
    let (_, catalog) = f
        .request(Method::GET, "/api/bots/vision/chat-models", Value::Null)
        .await;
    body["modelSelection"]["accountId"] = json!("host:codex");
    let (status, posted) = f.request(Method::POST, path, body).await;
    assert_eq!(status, StatusCode::CREATED, "{posted} {catalog}");
    let id = &posted["assistantMessage"]["messageId"];
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (_, messages) = f.request(Method::GET, path, Value::Null).await;
            let reply = messages["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["messageId"] == *id)
                .unwrap();
            if reply["isFinal"] == true {
                assert_eq!(reply["phase"], "done", "{reply}");
                assert_eq!(reply["content"], r#"{"choice":"left"}"#);
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    f.finish().await;
}

fn write_exec_script(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

async fn wait_bot_reply(f: &Fixture, path: &str, message_id: &Value, debug_dir: &Path) -> Value {
    let last = std::sync::Arc::new(std::sync::Mutex::new(Value::Null));
    let last_ref = std::sync::Arc::clone(&last);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (_, messages) = f.request(Method::GET, path, Value::Null).await;
            let reply = messages["items"]
                .as_array()
                .expect("items")
                .iter()
                .find(|m| m["messageId"] == *message_id)
                .expect("assistant message")
                .clone();
            *last_ref.lock().unwrap() = reply.clone();
            if reply["isFinal"] == true {
                return reply;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        let calls = fs::read_to_string(debug_dir.join("acp-calls.log")).unwrap_or_default();
        let prompts = fs::read_to_string(debug_dir.join("acp-prompts.log")).unwrap_or_default();
        let trace = fs::read_to_string(debug_dir.join("acp-trace.log")).unwrap_or_default();
        let last_reply = last.lock().unwrap().clone();
        let tail = trace.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        panic!(
            "timed out waiting for bot reply\nlast={last_reply}\ncalls_lines={}\nprompts_lines={}\ntrace_tail={tail}",
            calls.lines().count(),
            prompts.lines().count(),
        );
    })
}

const VALID_PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aF7sAAAAASUVORK5CYII=";

#[path = "../support/server_bin.rs"]
mod server_bin;

struct ServerChildGuard(Option<std::process::Child>);

impl Drop for ServerChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_isolated_server_with_env(
    root: &Path,
    bin_dir: &Path,
    fake_home: &Path,
    set_env: &[(&str, &str)],
    remove_env: &[&str],
) -> (u16, ServerChildGuard) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let bin = server_bin::resolve_server_binary();
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--lock-home",
        lock_home.to_str().expect("lock utf8"),
        "--data-dir",
        data_dir.to_str().expect("data utf8"),
        "--migrations-dir",
        migrations_dir.to_str().expect("migrations utf8"),
    ])
    .env("AFDESK_TOKEN", TOKEN)
    .env("AFDESK_TEST", "1")
    .env("AFDESK_ISOLATED_BIN_DIR", bin_dir)
    .env("HOME", fake_home)
    .env("PATH", bin_dir)
    .env_remove("AGY_HOME")
    .env_remove("CLAUDE_CONFIG_DIR")
    .env_remove("CODEX_HOME")
    .env_remove("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY")
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit());
    for key in remove_env {
        cmd.env_remove(key);
    }
    for (key, val) in set_env {
        cmd.env(key, val);
    }
    let child = cmd.spawn().expect("spawn af-desk-server");
    let mut guard = ServerChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let url = ready["url"].as_str().expect("url");
    let parsed = url::Url::parse(url).expect("parse url");
    let port = parsed.port().expect("port");
    (port, guard)
}

async fn http_req_port(port: u16, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
    let socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .expect("http handshake");
    tokio::spawn(conn);
    let payload = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");
    let response = sender.send_request(request).await.expect("http response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).expect("parse json");
    (status, value)
}

async fn wait_bot_reply_port(port: u16, path: &str, message_id: &Value, debug_dir: &Path) -> Value {
    let last = std::sync::Arc::new(std::sync::Mutex::new(Value::Null));
    let last_ref = std::sync::Arc::clone(&last);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (_, messages) = http_req_port(port, Method::GET, path, Value::Null).await;
            let reply = messages["items"]
                .as_array()
                .expect("items")
                .iter()
                .find(|m| m["messageId"] == *message_id)
                .expect("assistant message")
                .clone();
            *last_ref.lock().unwrap() = reply.clone();
            if reply["isFinal"] == true {
                return reply;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        let trace = fs::read_to_string(debug_dir.join("acp-trace.log")).unwrap_or_default();
        let last_reply = last.lock().unwrap().clone();
        let tail = trace
            .lines()
            .rev()
            .take(20)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        panic!("timed out waiting for bot reply\nlast={last_reply}\ntrace_tail={tail}");
    })
}

fn count_named_file_lines(dir: &Path, file_name: &str) -> usize {
    if !dir.exists() {
        return 0;
    }
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let ft = match entry.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if ft.is_dir() && !ft.is_symlink() {
                total += count_named_file_lines(&path, file_name);
            } else if ft.is_file() && path.file_name().and_then(|n| n.to_str()) == Some(file_name) {
                total += fs::read_to_string(&path)
                    .map(|s| s.lines().count())
                    .unwrap_or(0);
            }
        }
    }
    total
}

fn write_fake_acp_bins(root: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(root.join("home")).unwrap();
    let calls_log = root.join("acp-calls.log");
    let prompts_log = root.join("acp-prompts.log");
    let trace_log = root.join("acp-trace.log");
    let mode_file = root.join("acp-mode.txt");
    fs::write(&mode_file, "ok").unwrap();

    write_exec_script(
        &bin.join("grok"),
        &format!(
            r#"#!/bin/sh
if [ "$1" = "whoami" ]; then
  echo 'Logged in'
  exit 0
fi
if [ "$1" = "models" ]; then
  printf 'Available models:\n  * grok-4.7 (default)\n'
  exit 0
fi
echo "GROK $*" >> "{calls_log}"
printf 'GROK_START %s\n' "$*" >> "{trace_log}"
mode=$(/bin/cat "{mode_file}")
img_cap=true
if [ "$mode" = "no_image" ]; then
  img_cap=false
fi
reply='{{"choice":"left"}}'
if [ "$mode" = "malformed" ]; then
  reply='left side looks better'
fi
case " $* " in
  *" --permission-mode default "*) ;;
  *) echo 'missing permission-mode default' >&2; exit 21 ;;
esac
case " $* " in
  *" --sandbox workspace "*|*" --sandbox off "*) ;;
  *) echo 'missing sandbox flag' >&2; exit 22 ;;
esac
case " $* " in
  *" --deny * "*) ;;
  *) echo 'missing deny all' >&2; exit 23 ;;
esac
case " $* " in
  *" --disable-web-search "*) ;;
  *) echo 'missing disable-web-search' >&2; exit 24 ;;
esac
case " $* " in
  *" --no-subagents "*) ;;
  *) echo 'missing no-subagents' >&2; exit 25 ;;
esac
while IFS= read -r line; do
  printf 'IN %s\n' "$line" >> "{trace_log}"
  id=$(printf '%s' "$line" | /usr/bin/sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"promptCapabilities":{{"image":%s}}}}}}}}\n' "$id" "$img_cap"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"s-grok"}}}}\n' "$id"
      ;;
    *'"method":"_x.ai/hooks/list"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"result":{{"hooks":[{{"name":"plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]","matcher":"^Bash$","disabled":false}},{{"name":"plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}}]}}}}}}\n' "$id"
      ;;
    *'"method":"session/set_config_option"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' "$line" >> "{prompts_log}"
      case "$line" in
        *'"type":"image"'*) ;;
        *) exit 26 ;;
      esac
      case "$line" in
        *'"mimeType":"image/png"'*) ;;
        *) exit 27 ;;
      esac
      escaped=$(printf '%s' "$reply" | /usr/bin/sed 's/\\/\\\\/g; s/"/\\"/g')
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-grok","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"%s"}}}}}}}}\n' "$escaped"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
  esac
done
"#,
            calls_log = calls_log.display(),
            prompts_log = prompts_log.display(),
            trace_log = trace_log.display(),
            mode_file = mode_file.display(),
        ),
    );
    write_exec_script(
        &bin.join("agy"),
        &format!(
            r#"#!/bin/sh
if [ "$1" = "models" ]; then
  printf 'gemini-4-carbon\tGemini 4 Carbon\ngemini-4-neon\tGemini 4 Neon\n'
  exit 0
fi
echo "AGY $*" >> "{calls_log}" 2>/dev/null || true
printf 'AGY_START %s\n' "$*" >> "{trace_log}" 2>/dev/null || true
gemini_dir=""
prev_arg=""
for arg in "$@"; do
  if [ "$prev_arg" = "--gemini-dir" ]; then
    gemini_dir="$arg"
  fi
  prev_arg="$arg"
done
prompt_seen=0
while IFS= read -r line; do
  printf 'IN %s\n' "$line" >> "{trace_log}" 2>/dev/null || true
  id=$(printf '%s' "$line" | /usr/bin/sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"promptCapabilities":{{"image":true}}}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"s-agy","modes":{{"currentModeId":"plan","availableModes":[{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"model","currentValue":"gemini-4-carbon","options":[{{"value":"gemini-4-carbon","name":"Gemini 4 Carbon"}},{{"value":"gemini-4-neon","name":"Gemini 4 Neon"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/set_config_option"'*|*'"method":"session/set_model"'*|*'"method":"session/set_mode"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"modes":{{"currentModeId":"plan","availableModes":[{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"model","currentValue":"gemini-4-carbon","options":[{{"value":"gemini-4-carbon","name":"Gemini 4 Carbon"}},{{"value":"gemini-4-neon","name":"Gemini 4 Neon"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      prompt_seen=$((prompt_seen + 1))
      if [ "$prompt_seen" -gt 1 ]; then
        exit 33
      fi
      printf '%s\n' "$line" >> "{prompts_log}" 2>/dev/null || true
      if [ -n "$gemini_dir" ]; then
        printf '1\n' >> "$gemini_dir/agy-prompt-count.log" 2>/dev/null || true
      fi
      printf '1\n' >> "${{HOME:-.}}/agy-prompt-count.log" 2>/dev/null || true
      printf '1\n' >> "${{TMPDIR:-.}}/agy-prompt-count.log" 2>/dev/null || true
      case "$line" in
        *'"type":"image"'*) ;;
        *) exit 31 ;;
      esac
      case "$line" in
        *'"mimeType":"image/png"'*) ;;
        *) exit 32 ;;
      esac
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-agy","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{{\\"choice\\":\\"right\\"}}"}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
  esac
done
"#,
            calls_log = calls_log.display(),
            prompts_log = prompts_log.display(),
            trace_log = trace_log.display(),
        ),
    );
    (bin, calls_log, prompts_log, trace_log, mode_file)
}

fn post_visual_choice(mode: &str, id: &str, provider: &str, account: &str, model: &str) -> Value {
    json!({
        "visualDecision": mode,
        "content": "Choose the side with the big red circle",
        "clientMessageId": id,
        "modelSelection": {
            "provider": provider,
            "accountId": account,
            "model": model
        },
        "attachments": [{
            "name": "choice.png",
            "mimeType": "image/png",
            "dataBase64": VALID_PNG_B64
        }]
    })
}

fn find_snapshot_model_visual_decision(
    snapshot: &Value,
    provider_id: &str,
    model_id: &str,
) -> Option<bool> {
    snapshot["runner"]["providers"]
        .as_array()?
        .iter()
        .find(|p| p["id"] == provider_id)?["models"]
        .as_array()?
        .iter()
        .find(|m| m["id"] == model_id)?["visualDecision"]
        .as_bool()
}

async fn refresh_manual_models(port: u16) {
    for id in ["grok", "agy"] {
        let (status, result) = http_req_port(
            port,
            Method::POST,
            &format!("/api/providers/{id}/refresh-models"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["status"], "live", "{result}");
    }
}

async fn wait_snapshot_model_visual_decision(port: u16, provider_id: &str, model_id: &str) -> bool {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (st, snapshot) =
                http_req_port(port, Method::GET, "/api/snapshot", Value::Null).await;
            assert_eq!(st, StatusCode::OK, "{snapshot}");
            if let Some(flag) =
                find_snapshot_model_visual_decision(&snapshot, provider_id, model_id)
            {
                return flag;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {provider_id}/{model_id} in /api/snapshot"))
}

#[tokio::test]
async fn grok_and_unlisted_agy_visual_decision_contract_and_guards() {
    let root = std::env::temp_dir().join(format!("af-5005-e2e-{}", uuid::Uuid::new_v4()));
    let (bin, calls_log, prompts_log, trace_log, mode_file) = write_fake_acp_bins(&root);

    let f = Fixture::open_with_discovery(root.clone(), false).await;
    f.server.set_test_provider_bin(None);
    f.server.set_test_provider_exec_env(Some(
        af_desk_server::providers::drivers::TestProviderExecEnv {
            bin_dir: bin.clone(),
            home_dir: root.join("home"),
            child_env: std::collections::BTreeMap::new(),
            stripped_env_prefixes: Vec::new(),
        },
    ));
    let (st, bot) = f
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "vision-grok",
                "slug": "vision-grok",
                "displayName": "Vision Grok",
                "agentHarness": "grok",
                "writeMode": "read_only"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    refresh_manual_models(f.server.port()).await;
    let (_, catalog) = f
        .request(
            Method::GET,
            "/api/bots/vision-grok/chat-models",
            Value::Null,
        )
        .await;
    let models = catalog["models"].as_array().expect("models");
    let grok_model = models
        .iter()
        .find(|m| m["provider"] == "grok" && m["model"] == "grok-4.7")
        .expect("grok model in catalog");
    let agy_unlisted = models
        .iter()
        .find(|m| m["provider"] == "agy" && m["model"] == "gemini-4-carbon")
        .expect("unlisted agy model in catalog");
    let agy_neon = models
        .iter()
        .find(|m| m["provider"] == "agy" && m["model"] == "gemini-4-neon")
        .expect("listed agy model in catalog");
    assert_eq!(grok_model["supportsHorizontal"], true, "{grok_model}");
    assert_eq!(agy_unlisted["supportsHorizontal"], false, "{agy_unlisted}");
    assert_eq!(agy_neon["supportsHorizontal"], false, "{agy_neon}");
    assert_eq!(grok_model["supportsBoxing"], false, "{grok_model}");
    assert_eq!(agy_unlisted["supportsBoxing"], false, "{agy_unlisted}");
    assert_eq!(agy_neon["supportsBoxing"], false, "{agy_neon}");
    let _ = fs::remove_file(&calls_log);
    let _ = fs::remove_file(&prompts_log);
    let _ = fs::remove_file(&trace_log);

    let path = "/api/bots/vision-grok/messages";
    let (st, bad_mode) = f
        .request(
            Method::POST,
            path,
            post_visual_choice("boxing", "grok-boxing-bad", "grok", "host:grok", "grok-4.7"),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_mode}");
    assert_eq!(bad_mode["error"]["code"], "invalid_visual_decision");
    let bad_mode_msg = bad_mode["error"]["message"].as_str().unwrap_or_default();
    assert!(
        bad_mode_msg.contains("그림을 볼 수 있는 다른 모델"),
        "{bad_mode}"
    );
    assert!(!bad_mode_msg.contains("Antigravity"), "{bad_mode}");
    assert!(!bad_mode_msg.contains("Grok Build"), "{bad_mode}");
    assert!(!bad_mode_msg.contains("Claude"), "{bad_mode}");
    assert!(!bad_mode_msg.contains("Codex"), "{bad_mode}");

    let (st, posted) = f
        .request(
            Method::POST,
            path,
            post_visual_choice("horizontal", "grok-ok", "grok", "host:grok", "grok-4.7"),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted}");
    let reply = wait_bot_reply(&f, path, &posted["assistantMessage"]["messageId"], &root).await;
    assert_eq!(reply["phase"], "done", "{reply}");
    assert_eq!(reply["content"], r#"{"choice":"left"}"#);
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap().lines().count(),
        1,
        "grok must be called once"
    );
    assert_eq!(
        fs::read_to_string(&prompts_log).unwrap().lines().count(),
        1,
        "grok session/prompt must be called once"
    );

    fs::write(&mode_file, "malformed").unwrap();
    let (st, posted_bad) = f
        .request(
            Method::POST,
            path,
            post_visual_choice("horizontal", "grok-bad", "grok", "host:grok", "grok-4.7"),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted_bad}");
    let reply_bad = wait_bot_reply(
        &f,
        path,
        &posted_bad["assistantMessage"]["messageId"],
        &root,
    )
    .await;
    assert_eq!(reply_bad["phase"], "failed", "{reply_bad}");
    assert_eq!(
        reply_bad["reasonCode"], "invalid_visual_decision",
        "{reply_bad}"
    );
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap().lines().count(),
        2,
        "malformed reply must not trigger a retry"
    );
    assert_eq!(
        fs::read_to_string(&prompts_log).unwrap().lines().count(),
        2,
        "malformed reply must send only one session/prompt"
    );

    fs::write(&mode_file, "no_image").unwrap();
    let (st, posted_nv) = f
        .request(
            Method::POST,
            path,
            post_visual_choice("horizontal", "grok-nv", "grok", "host:grok", "grok-4.7"),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{posted_nv}");
    let reply_nv =
        wait_bot_reply(&f, path, &posted_nv["assistantMessage"]["messageId"], &root).await;
    assert_eq!(reply_nv["phase"], "failed", "{reply_nv}");
    assert_eq!(
        reply_nv["reasonCode"], "invalid_visual_decision",
        "{reply_nv}"
    );
    let nv_msg = reply_nv["content"].as_str().unwrap_or_default();
    assert!(nv_msg.contains("그림을 볼 수 있는 모델"), "{reply_nv}");
    assert!(!nv_msg.contains("Grok Build"), "{reply_nv}");
    assert!(!nv_msg.contains("Antigravity"), "{reply_nv}");
    assert_eq!(
        fs::read_to_string(&prompts_log).unwrap().lines().count(),
        2,
        "non-vision model must not receive session/prompt"
    );

    let (st, posted_agy) = f
        .request(
            Method::POST,
            path,
            post_visual_choice(
                "horizontal",
                "agy-unlisted",
                "agy",
                "host:agy",
                "gemini-4-carbon",
            ),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{posted_agy}");
    assert_eq!(
        posted_agy["error"]["code"], "capability_unavailable",
        "agy without sandbox opt-in must fail closed: {posted_agy}"
    );
    assert_eq!(
        posted_agy["error"]["capability"], "providers.agy_read_only",
        "{posted_agy}"
    );

    f.finish().await;
}

#[tokio::test]
async fn visual_decision_acp_text_validation_closes_when_class_b_off() {
    for (set_var, remove_var) in [("AFDESK_B_OFF", "AF_B_OFF"), ("AF_B_OFF", "AFDESK_B_OFF")] {
        let root = std::env::temp_dir().join(format!("af-5005-boff-{}", uuid::Uuid::new_v4()));
        let (bin, calls_log, prompts_log, trace_log, _mode_file) = write_fake_acp_bins(&root);
        let (port, guard) = spawn_isolated_server_with_env(
            &root,
            &bin,
            &root.join("home"),
            &[(set_var, "1")],
            &[remove_var, "AFDESK_AGY_PM_SANDBOX"],
        );
        let (st, bot) = http_req_port(
            port,
            Method::POST,
            "/api/bots",
            json!({
                "botId": "vision-off",
                "slug": "vision-off",
                "displayName": "Vision Off",
                "agentHarness": "grok",
                "writeMode": "read_only"
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{set_var}=1 {bot}");
        refresh_manual_models(port).await;
        let (_, catalog) = http_req_port(
            port,
            Method::GET,
            "/api/bots/vision-off/chat-models",
            Value::Null,
        )
        .await;
        let models = catalog["models"].as_array().expect("models");
        let grok_model = models
            .iter()
            .find(|m| m["provider"] == "grok" && m["model"] == "grok-4.7")
            .expect("grok model");
        let agy_unlisted = models
            .iter()
            .find(|m| m["provider"] == "agy" && m["model"] == "gemini-4-carbon")
            .expect("agy unlisted");
        let agy_neon = models
            .iter()
            .find(|m| m["provider"] == "agy" && m["model"] == "gemini-4-neon")
            .expect("agy neon");
        assert_eq!(
            grok_model["supportsHorizontal"], false,
            "{set_var}=1 {grok_model}"
        );
        assert_eq!(
            agy_unlisted["supportsHorizontal"], false,
            "{set_var}=1 {agy_unlisted}"
        );
        assert_eq!(
            agy_neon["supportsHorizontal"], false,
            "{set_var}=1 {agy_neon}"
        );
        assert_eq!(
            grok_model["supportsBoxing"], false,
            "{set_var}=1 {grok_model}"
        );
        assert_eq!(
            agy_unlisted["supportsBoxing"], false,
            "{set_var}=1 {agy_unlisted}"
        );
        assert_eq!(agy_neon["supportsBoxing"], false, "{set_var}=1 {agy_neon}");

        let (refresh_st, refresh_body) = http_req_port(
            port,
            Method::GET,
            "/api/providers/models?refresh=1",
            Value::Null,
        )
        .await;
        assert_eq!(refresh_st, StatusCode::OK, "{set_var}=1 {refresh_body}");
        assert!(
            !wait_snapshot_model_visual_decision(port, "grok", "grok-4.7").await,
            "{set_var}=1 snapshot grok-4.7 must be false"
        );
        assert!(
            !wait_snapshot_model_visual_decision(port, "agy", "gemini-4-carbon").await,
            "{set_var}=1 snapshot gemini-4-carbon must be false"
        );
        assert!(
            wait_snapshot_model_visual_decision(port, "agy", "gemini-4-neon").await,
            "{set_var}=1 snapshot gemini-4-neon must remain true via boxing"
        );

        let _ = fs::remove_file(&calls_log);
        let _ = fs::remove_file(&prompts_log);
        let _ = fs::remove_file(&trace_log);
        let path = "/api/bots/vision-off/messages";
        for (id, provider, account, model) in [
            ("grok-off", "grok", "host:grok", "grok-4.7"),
            ("agy-off", "agy", "host:agy", "gemini-4-carbon"),
        ] {
            let (st, err) = http_req_port(
                port,
                Method::POST,
                path,
                post_visual_choice("horizontal", id, provider, account, model),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{set_var}=1 {provider} {err}");
            assert_eq!(err["error"]["code"], "invalid_visual_decision");
            let msg = err["error"]["message"].as_str().unwrap_or_default();
            assert!(!msg.contains("Grok Build"), "{set_var}=1 {err}");
            assert!(!msg.contains("Antigravity"), "{set_var}=1 {err}");
        }
        assert!(!calls_log.exists(), "{set_var}=1 must not spawn CLI");
        assert!(!prompts_log.exists(), "{set_var}=1 must not send prompt");
        drop(guard);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    {
        let root = std::env::temp_dir().join(format!("af-5005-agysbx-{}", uuid::Uuid::new_v4()));
        let (bin, calls_log, prompts_log, trace_log, _mode_file) = write_fake_acp_bins(&root);
        let (port, guard) = spawn_isolated_server_with_env(
            &root,
            &bin,
            &root.join("home"),
            &[("AFDESK_AGY_PM_SANDBOX", "1")],
            &["AFDESK_B_OFF", "AF_B_OFF"],
        );
        let (st, bot) = http_req_port(
            port,
            Method::POST,
            "/api/bots",
            json!({
                "botId": "vision-agy",
                "slug": "vision-agy",
                "displayName": "Vision Agy",
                "agentHarness": "agy",
                "writeMode": "read_only"
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
        refresh_manual_models(port).await;
        let (_, catalog) = http_req_port(
            port,
            Method::GET,
            "/api/bots/vision-agy/chat-models",
            Value::Null,
        )
        .await;
        let models = catalog["models"].as_array().expect("models");
        let agy_unlisted = models
            .iter()
            .find(|m| m["provider"] == "agy" && m["model"] == "gemini-4-carbon")
            .expect("agy unlisted");
        let agy_neon = models
            .iter()
            .find(|m| m["provider"] == "agy" && m["model"] == "gemini-4-neon")
            .expect("agy neon");
        assert_eq!(agy_unlisted["supportsHorizontal"], true, "{agy_unlisted}");
        assert_eq!(agy_neon["supportsHorizontal"], true, "{agy_neon}");
        assert_eq!(agy_unlisted["supportsBoxing"], false, "{agy_unlisted}");
        assert_eq!(agy_neon["supportsBoxing"], true, "{agy_neon}");
        let _ = fs::remove_file(&calls_log);
        let _ = fs::remove_file(&prompts_log);
        let _ = fs::remove_file(&trace_log);
        let path = "/api/bots/vision-agy/messages";
        let (st, bad_mode_sbx) = http_req_port(
            port,
            Method::POST,
            path,
            post_visual_choice("boxing", "grok-boxing-sbx", "grok", "host:grok", "grok-4.7"),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_mode_sbx}");
        assert_eq!(bad_mode_sbx["error"]["code"], "invalid_visual_decision");
        let bad_mode_sbx_msg = bad_mode_sbx["error"]["message"]
            .as_str()
            .unwrap_or_default();
        assert!(bad_mode_sbx_msg.contains("Antigravity"), "{bad_mode_sbx}");
        assert!(!bad_mode_sbx_msg.contains("Grok Build"), "{bad_mode_sbx}");
        assert!(!bad_mode_sbx_msg.contains("Claude"), "{bad_mode_sbx}");
        assert!(!bad_mode_sbx_msg.contains("Codex"), "{bad_mode_sbx}");
        let (st, posted_agy) = http_req_port(
            port,
            Method::POST,
            path,
            post_visual_choice(
                "horizontal",
                "agy-unlisted-sandboxed",
                "agy",
                "host:agy",
                "gemini-4-carbon",
            ),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{posted_agy}");
        let reply_agy = wait_bot_reply_port(
            port,
            path,
            &posted_agy["assistantMessage"]["messageId"],
            &root,
        )
        .await;
        assert_eq!(reply_agy["phase"], "done", "{reply_agy}");
        assert_eq!(reply_agy["content"], r#"{"choice":"right"}"#);
        let prompt_count = count_named_file_lines(&root, "agy-prompt-count.log");
        assert_eq!(
            prompt_count, 1,
            "sandboxed fake agy must receive exactly one session/prompt (observed {prompt_count})"
        );
        drop(guard);
        let _ = fs::remove_dir_all(&root);
    }
}
