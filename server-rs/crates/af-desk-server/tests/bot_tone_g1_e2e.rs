#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "tone-g1-test-token-0123456789abcdef";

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
printf '%s\n' "$@" > "$root/call-$count.argv"
printf '%s\n' '{"type":"result","subtype":"success","result":"응답 완료"}'
"#,
    )
    .expect("write fake provider");
    let mut perms = fs::metadata(path).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("tone-g1-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create server lock directory");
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
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "tone-g1-test".to_string(),
                instance_id: "tone-g1-test".to_string(),
                attach_port: None,
                headless_host: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-provider.sh");
        write_fake_provider(&cli);
        server.set_test_provider_bin(Some(cli));
        Self { server, root }
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let addr = self.server.local_addr;
        let stream = TcpStream::connect(addr).await.expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(serde_json::to_vec(&body).expect("json body"))
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", addr.to_string())
            .header("authorization", format!("Bearer {TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder.body(Full::new(payload)).expect("request");
        let resp = sender.send_request(req).await.expect("response");
        let status = resp.status();
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let value = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw).to_string() }));
        (status, value)
    }

    async fn wait_for_chat_done(&self, bot_id: &str, expected_count: usize) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (status, payload) = self
                    .request(
                        Method::GET,
                        &format!("/api/bots/{bot_id}/messages"),
                        Value::Null,
                    )
                    .await;
                assert_eq!(status, StatusCode::OK);
                let completed = payload["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| {
                        m["role"] == "assistant" && m["isFinal"] == true && m["phase"] == "done"
                    })
                    .count();
                if completed >= expected_count {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("bot chat completion");
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

#[tokio::test]
async fn bot_tone_file_g1_upload_runtime_injection_and_removal_e2e() {
    let f = Fixture::start().await;

    let (st, created) = f
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-tone-g1",
                "slug": "bot-tone-g1",
                "displayName": "말투 테스트 봇",
                "instructionsMd": "핵심 역할: API 문서를 검증합니다."
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, empty_tone) = f
        .request(Method::GET, "/api/bots/bot-tone-g1/tone", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{empty_tone}");
    assert!(empty_tone["tone"].is_null());

    let (st, bad_tone) = f
        .request(
            Method::PUT,
            "/api/bots/bot-tone-g1/tone",
            json!({ "fileName": "tone.sh", "content": "echo hi" }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_tone}");

    let (st, saved_tone) = f
        .request(
            Method::PUT,
            "/api/bots/bot-tone-g1/tone",
            json!({
                "fileName": "bot-tone.md",
                "content": "모든 답변 첫 줄에 요약 결론을 먼저 적고 간결한 존댓말을 사용합니다."
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved_tone}");
    assert_eq!(saved_tone["tone"]["fileName"], "bot-tone.md");

    let (st, detail) = f
        .request(Method::GET, "/api/bots/bot-tone-g1", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["toneFile"]["fileName"], "bot-tone.md");
    assert_eq!(
        detail["instructionsMd"],
        "핵심 역할: API 문서를 검증합니다."
    );

    let (st, send1) = f
        .request(
            Method::POST,
            "/api/bots/bot-tone-g1/messages",
            json!({
                "content": "현재 상태를 확인해 주세요",
                "clientMessageId": "tone-turn-1"
            }),
        )
        .await;
    assert!(
        matches!(st, StatusCode::CREATED | StatusCode::ACCEPTED),
        "unexpected chat status {st}: {send1}"
    );
    f.wait_for_chat_done("bot-tone-g1", 1).await;

    let call1_argv = fs::read_to_string(f.root.join("call-1.argv")).expect("call-1 argv");
    assert!(
        call1_argv.contains("[Bot Tone (bot-tone.md)]"),
        "expected bot tone section in provider argv: {call1_argv}"
    );
    assert!(
        call1_argv.contains("핵심 역할: API 문서를 검증합니다."),
        "expected bot instructions preserved alongside tone: {call1_argv}"
    );
    assert!(
        !call1_argv.contains("[Response Style]"),
        "per-bot tone file must suppress conflicting global response style: {call1_argv}"
    );

    let (st, del_tone) = f
        .request(Method::DELETE, "/api/bots/bot-tone-g1/tone", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{del_tone}");
    assert_eq!(del_tone["removed"], true);

    let (st, detail_after) = f
        .request(Method::GET, "/api/bots/bot-tone-g1", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail_after}");
    assert!(detail_after["toneFile"].is_null());

    let (st, send2) = f
        .request(
            Method::POST,
            "/api/bots/bot-tone-g1/messages",
            json!({
                "content": "말투 제거 뒤 다시 확인해 주세요",
                "clientMessageId": "tone-turn-2"
            }),
        )
        .await;
    assert!(
        matches!(st, StatusCode::CREATED | StatusCode::ACCEPTED),
        "unexpected chat status {st}: {send2}"
    );
    f.wait_for_chat_done("bot-tone-g1", 2).await;

    let call2_argv = fs::read_to_string(f.root.join("call-2.argv")).expect("call-2 argv");
    assert!(
        !call2_argv.contains("[Bot Tone (bot-tone.md)]"),
        "removed bot tone must not be injected on next turn: {call2_argv}"
    );
    assert!(
        call2_argv.contains("[Response Style]")
            && call2_argv.contains("## 기본 응답 말투 (쉬운 설명 · 간결체)"),
        "bot without tone file must inherit global response style: {call2_argv}"
    );

    f.finish().await;
}
