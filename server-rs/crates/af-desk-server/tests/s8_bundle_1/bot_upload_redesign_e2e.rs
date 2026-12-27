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
