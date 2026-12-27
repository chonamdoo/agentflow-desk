#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_isolated};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "chat-text-delivery-e2e-install-token-0123456789abcdef";

struct Turn {
    args: Vec<String>,
    text: String,
}

struct Fixture {
    server: RunningServer,
    root: PathBuf,
    records: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-chat-delivery-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let home = root.join("home");
        let bin = root.join("bin");
        let records = root.join("records");
        for dir in [
            &data_dir,
            &lock_dir,
            &home,
            &bin,
            &records,
            &root.join("ws"),
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let fake = root.join("provider-cli");
        fs::write(
            &fake,
            format!(
                r#"#!/bin/sh
case " $* " in
  *" -p "*|*" exec "*) ;;
  *) exit 1 ;;
esac
rec=$(mktemp "{records}/turn.XXXXXX")
for item in "$@"; do printf '%s\0' "$item" >> "$rec"; done
case " $* " in
  *" --input-format "*) IFS= read -r frame; printf '%s' "$frame" > "$rec.input" ;;
  *) cat > "$rec.input" ;;
esac
: > "$rec.done"
case " $* " in
  *" exec "*)
    printf '%s\n' '{{"type":"thread.started","thread_id":"t-1"}}'
    printf '%s\n' '{{"type":"item.completed","item":{{"id":"i-1","type":"agent_message","text":"ok"}}}}'
    printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}'
    ;;
  *)
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s-1"}}'
    ;;
esac
"#,
                records = records.display()
            ),
        )
        .expect("fake cli");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
        let server = spawn_server_isolated(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "chat-delivery-e2e".to_string(),
                instance_id: "inst-chat-delivery".to_string(),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            home,
            bin,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_bin(Some(fake));
        Self {
            server,
            root,
            records,
        }
    }

    async fn post(&self, path: &str, bearer: Option<&str>, body: &Value) -> (StatusCode, Value) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(HOST, format!("127.0.0.1:{port}"))
            .header(CONTENT_TYPE, "application/json");
        if let Some(token) = bearer {
            builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        let request = builder
            .body(Full::new(Bytes::from(
                serde_json::to_vec(body).expect("encode"),
            )))
            .expect("request");
        let response = sender.send_request(request).await.expect("send");
        let status = response.status();
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn pair_phone(&self, device: &str, project: Option<&str>) -> String {
        let mut request = json!({ "allowLoopback": true, "scope": "mobile:standard" });
        if let Some(project) = project {
            request["projectIds"] = json!([project]);
        }
        let (status, issued) = self
            .post("/api/network/mobile-pair", Some(TOKEN), &request)
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let (status, exchanged) = self
            .post(
                "/api/auth/pair/exchange",
                None,
                &json!({
                    "code": issued["code"],
                    "env": issued["environmentId"],
                    "deviceId": device,
                    "deviceName": device,
                    "platform": "ios",
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("session token")
            .to_string()
    }

    async fn turn_carrying(&self, text: &str) -> Turn {
        for _ in 0..600 {
            if let Some(turn) = turns(&self.records)
                .into_iter()
                .find(|turn| turn.text.contains(text) || turn.args.iter().any(|a| a.contains(text)))
            {
                return turn;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no provider turn carried the message");
    }
}

fn turns(records: &Path) -> Vec<Turn> {
    let mut found = Vec::new();
    for entry in fs::read_dir(records).expect("records").flatten() {
        let done = entry.path();
        if done.extension().is_none_or(|ext| ext != "done") {
            continue;
        }
        let stem = done.to_string_lossy().trim_end_matches(".done").to_string();
        let args: Vec<String> = fs::read_to_string(&stem)
            .unwrap_or_default()
            .split_terminator('\0')
            .map(str::to_string)
            .collect();
        let input = fs::read_to_string(format!("{stem}.input")).unwrap_or_default();
        let text = serde_json::from_str::<Value>(&input)
            .ok()
            .and_then(|frame| frame["message"]["content"].as_str().map(str::to_string))
            .unwrap_or(input);
        found.push(Turn { args, text });
    }
    found
}

#[tokio::test]
async fn phone_messages_reach_the_provider_as_written() {
    let fx = Fixture::start().await;
    let ws = fx.root.join("ws");
    let (status, project) = fx
        .post(
            "/api/projects",
            Some(TOKEN),
            &json!({ "name": "delivery", "path": ws }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .expect("project id")
        .to_string();
    let phone = fx.pair_phone("phone-full", None).await;
    let limited = fx.pair_phone("phone-limited", Some(&project_id)).await;

    let mut sent = Vec::new();
    for (provider, model) in [("claude", "claude-sonnet-4-6"), ("codex", "gpt-5.4")] {
        for (device, token) in [("full", &phone), ("limited", &limited)] {
            let (status, session) = fx
                .post(
                    "/api/sessions",
                    Some(TOKEN),
                    &json!({
                        "projectId": project_id,
                        "provider": provider,
                        "model": model,
                        "role": "worker",
                        "autonomy": "full",
                        "cwd": ws,
                    }),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{session}");
            let sid = session["sessionId"]
                .as_str()
                .or_else(|| session["session"]["id"].as_str())
                .expect("session id")
                .to_string();
            let text = format!("--help {provider} {device} 휴대폰에서 보낸 글\n- 둘째 줄");
            let (status, message) = fx
                .post(
                    &format!("/api/sessions/{sid}/messages"),
                    Some(token),
                    &json!({ "text": text }),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{message}");
            let turn = fx.turn_carrying(&text).await;
            assert!(turn.text.contains(&text), "{provider} {device}");
            sent.push(text);
        }
    }

    for turn in turns(&fx.records) {
        for text in &sent {
            assert!(!turn.args.iter().any(|arg| arg.contains(text.as_str())));
        }
    }
    let root = fx.root.clone();
    fx.server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[test]
fn fake_cli_input_reading_lines_match() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let marker = concat!("afm", "=; case ");
    let retired = concat!("[ -p /dev/", "stdin ]");
    let expected = r#"afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi"#;
    let mut pending = vec![crate_root.join("src"), crate_root.join("tests")];
    let mut lines = 0;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).expect("dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let source = fs::read_to_string(&path)
                .expect("source")
                .replace("\\\"", "\"");
            assert!(!source.contains(retired), "{}", path.display());
            for line in source.lines().filter(|line| line.contains(marker)) {
                assert!(line.contains(expected), "{}: {line}", path.display());
                lines += 1;
            }
        }
    }
    assert!(lines > 100, "{lines}");
}

#[tokio::test]
async fn first_turn_attachment_persists_and_rolls_back_on_turn_error() {
    let fx = Fixture::start().await;
    let ws = fx.root.join("ws");
    let (status, project) = fx
        .post(
            "/api/projects",
            Some(TOKEN),
            &json!({ "name": "first-turn-att", "path": ws }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .expect("project id")
        .to_string();

    let (status, created) = fx
        .post(
            "/api/sessions",
            Some(TOKEN),
            &json!({
                "projectId": project_id,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws,
                "text": "first turn attachment check",
                "attachments": [{
                    "name": "note.txt",
                    "mimeType": "text/plain",
                    "dataBase64": "Zmlyc3QtdHVybi1hdHQ="
                }]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .expect("session id")
        .to_string();
    let sid_hash = af_desk_db::write::sha256_lower_hex(sid.as_bytes());
    let att_dir = fx
        .root
        .join("data/chat-attachments/sessions-v2")
        .join(&sid_hash);
    let saved_file = fs::read_dir(&att_dir)
        .expect("session attachment dir")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.is_file())
        .expect("saved attachment file");
    assert_eq!(
        fs::read(&saved_file).expect("read attachment"),
        b"first-turn-att"
    );
    let turn = fx.turn_carrying("first turn attachment check").await;
    assert!(
        turn.text.contains(&saved_file.display().to_string()),
        "provider prompt missing attachment path: {}",
        turn.text
    );

    let (bad_status, bad_body) = fx
        .post(
            "/api/sessions",
            Some(TOKEN),
            &json!({
                "projectId": project_id,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws,
                "text": "rollback attachment check",
                "clientMessageId": "x".repeat(300),
                "attachments": [{
                    "name": "rollback.txt",
                    "mimeType": "text/plain",
                    "dataBase64": "Zmlyc3QtdHVybi1hdHQ="
                }]
            }),
        )
        .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST, "{bad_body}");
    assert_eq!(
        bad_body["error"]["code"].as_str(),
        Some("invalid_client_message_id"),
        "{bad_body}"
    );
    let sessions_root = fx.root.join("data/chat-attachments/sessions-v2");
    let published_dirs: Vec<_> = fs::read_dir(&sessions_root)
        .expect("sessions root")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    assert_eq!(published_dirs.len(), 1, "{published_dirs:?}");

    let root = fx.root.clone();
    fx.server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}
