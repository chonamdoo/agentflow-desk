#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "bot-genui-g66-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(12);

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
        let root = std::env::temp_dir().join(format!("bot-g66-{tag}-{}", uuid::Uuid::new_v4()));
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

    fn restart(&mut self) {
        self.stop();
        self.spawn_child();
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

    async fn wait_bot_messages_terminal(&self, bot_id: &str, needle: &str) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, chat) = self
                    .api(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{chat}");
                if let Some(msgs) = chat["messages"].as_array()
                    && let Some(last) = msgs.iter().rev().find(|m| m["role"] == "assistant")
                {
                    let content = last["content"].as_str().unwrap_or("");
                    let pending = content == "생각 중…"
                        || content.contains("실행 중…")
                        || content == "1단계 심화 프롬프트 재작성 중…";
                    if !pending && (content.contains(needle) || content.starts_with("실행 실패"))
                    {
                        return chat;
                    }
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("timed out waiting for bot message")
    }
}

#[tokio::test]
async fn g66_genui_persists_across_restart_and_forwards_approved_submit_to_runner() {
    let mut fx = ChildServerFixture::start("g66-restart").await;
    let prompt_log = fx.root.join("codex-prompts.log");
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
for arg do last=$arg; done
printf '%s\n---TURN---\n' "$last" >> "{}"
printf '%s\n' '{{"type":"thread.started","thread_id":"g66-thread"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"가짜 코덱스 턴 완료"}}}}'
"#,
            prompt_log.display()
        ),
    );

    let (st, acc) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-bot-g66",
                "providerKind": "codex",
                "label": "Codex Test",
                "authMode": "subscription_cli",
                "defaultModel": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{acc}");

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-g66",
                "slug": "bot-g66",
                "displayName": "GenUI Bot",
                "agentHarness": "codex"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, created) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g66/genui",
            Some(json!({
                "blockId": "blk-persist-1",
                "kind": "form",
                "title": "배포 승인 폼",
                "fields": [
                    { "id": "target", "label": "Target", "required": true }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["blockId"], "blk-persist-1");
    assert_eq!(created["status"], "open");

    fx.restart();

    let (st, listed) = fx.api(Method::GET, "/api/bots/bot-g66/genui", None).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let blocks = listed["blocks"].as_array().expect("blocks array");
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["blockId"], "blk-persist-1");
    assert_eq!(blocks[0]["status"], "open");

    let (st, submitted) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g66/genui/blk-persist-1/submit",
            Some(json!({
                "values": {
                    "target": "staging",
                    "confirmed": true
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{submitted}");
    let approval_id = submitted["approvalId"].as_str().expect("approvalId");

    let (st, dup) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g66/genui/blk-persist-1/submit",
            Some(json!({ "values": { "target": "prod" } })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup}");

    let (st, executed) = fx
        .api(
            Method::POST,
            &format!("/api/bots/bot-g66/approvals/{approval_id}/execute"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{executed}");
    assert_eq!(executed["ok"], true, "{executed}");
    assert_eq!(executed["genuiDelivered"], true, "{executed}");

    let chat = fx
        .wait_bot_messages_terminal("bot-g66", "가짜 코덱스 턴 완료")
        .await;
    let msgs = chat["messages"].as_array().expect("messages array");
    assert!(
        msgs.iter().any(|m| {
            m["role"] == "user"
                && m["content"]
                    .as_str()
                    .is_some_and(|s| s.contains("blk-persist-1") && s.contains("staging"))
        }),
        "missing forwarded submission user message: {chat}"
    );
    assert!(
        msgs.iter()
            .any(|m| { m["role"] == "assistant" && m["content"] == "가짜 코덱스 턴 완료" }),
        "missing runner assistant reply: {chat}"
    );

    let captured = fs::read_to_string(&prompt_log).expect("prompt log");
    assert!(captured.contains("[Owner form submission \"배포 승인 폼\" (blk-persist-1)]"));
    assert!(captured.contains("- target: staging"));
    assert!(captured.contains("- confirmed: true"));

    let (st, after_get) = fx
        .api(Method::GET, "/api/bots/bot-g66/genui/blk-persist-1", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{after_get}");
    assert_eq!(after_get["status"], "submitted");
    assert!(after_get["deliveredAt"].as_i64().is_some());

    let (st, replay) = fx
        .api(
            Method::POST,
            &format!("/api/bots/bot-g66/approvals/{approval_id}/execute"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replay}");

    let (st, missing_blk) = fx
        .api(
            Method::GET,
            "/api/bots/bot-g66/genui/blk-does-not-exist",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_blk}");
    assert_eq!(missing_blk["error"]["code"], "block_not_found");

    let (st, bad_payload) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g66/genui/blk-persist-1/submit",
            Some(json!({ "values": "not-an-object" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_payload}");
    assert_eq!(bad_payload["error"]["code"], "invalid_genui_submit");

    let (st, mimic) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g66/genui/blk-persist-1/submit",
            Some(json!({ "action": { "name": "approve", "context": { "ok": true } } })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{mimic}");
    assert_eq!(mimic["error"]["code"], "invalid_genui_submit");

    for (blk_id, via_ticket) in [("blk-deny-ticket", true), ("blk-deny-route", false)] {
        let (st, blk) = fx
            .api(
                Method::POST,
                "/api/bots/bot-g66/genui",
                Some(json!({
                    "blockId": blk_id,
                    "kind": "form",
                    "title": "거절 테스트 폼",
                    "fields": [{ "id": "note", "label": "Note", "required": true }]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{blk}");

        let (st, sub) = fx
            .api(
                Method::POST,
                &format!("/api/bots/bot-g66/genui/{blk_id}/submit"),
                Some(json!({ "values": { "note": "abort" } })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sub}");
        let aid = sub["approvalId"].as_str().expect("approvalId");

        if via_ticket {
            let (st, issued) = fx
                .api(
                    Method::POST,
                    "/api/bots/tickets/issue",
                    Some(json!({
                        "approvalId": aid,
                        "action": "deny",
                        "payloadSha256": sub["payloadSha256"],
                        "policyEpoch": sub["policyEpoch"],
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{issued}");
            let ticket = &issued["ticket"];
            let (st, dispatched) = fx
                .api(
                    Method::POST,
                    "/api/bots/tickets/dispatch",
                    Some(json!({
                        "kind": "ticket",
                        "ticket": {
                            "ticketId": ticket["ticketId"],
                            "mac": ticket["mac"],
                        }
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{dispatched}");
            assert_eq!(dispatched["status"], "denied", "{dispatched}");
        } else {
            let (st, denied) = fx
                .api(
                    Method::POST,
                    &format!("/api/bots/approvals/{aid}/deny"),
                    Some(json!({ "reason": "owner_cancelled" })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{denied}");
        }

        let (st, after_deny) = fx
            .api(
                Method::GET,
                &format!("/api/bots/bot-g66/genui/{blk_id}"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{after_deny}");
        assert_eq!(after_deny["status"], "cancelled", "{after_deny}");
    }
}

#[tokio::test]
async fn bot_genui_routes_through_express_and_fails_closed_on_invalid_payloads() {
    let fx = ChildServerFixture::start("ax-bot-express").await;
    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-ax-1026",
                "slug": "bot-ax-1026",
                "displayName": "Express GenUI Bot",
                "agentHarness": "codex"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, express_created) = fx
        .api(
            Method::POST,
            "/api/bots/bot-ax-1026/genui",
            Some(json!({
                "blockId": "blk-express-1",
                "express": "<a2ui>\n$/title = \"점검 메모\"\n$/fields/note = \"\"\nroot = Card(Column([Text($/title), TextField(\"메모\", $/fields/note, required=true), Button(Text(\"저장\"), action=Event(\"form.submit\", { note: $/fields/note }))]))\n</a2ui>"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{express_created}");
    assert_eq!(
        express_created["content"]["a2ui"]["version"],
        af_protocol::a2ui_express::A2UI_WIRE_VERSION
    );
    assert_eq!(
        express_created["content"]["a2ui"]["surfaceId"],
        "blk-express-1"
    );
    assert_eq!(
        express_created["content"]["a2ui"]["catalogId"],
        af_protocol::a2ui_express::A2UI_CATALOG_ID
    );
    assert!(express_created.get("express").is_none());

    let (st, flat_form) = fx
        .api(
            Method::POST,
            "/api/bots/bot-ax-1026/genui",
            Some(json!({
                "blockId": "blk-flat-form-1",
                "kind": "form",
                "title": "배포 대상",
                "fields": [{ "id": "target", "label": "대상 환경", "required": true }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{flat_form}");
    assert_eq!(flat_form["a2ui"]["surfaceId"], "blk-flat-form-1");
    assert_eq!(
        flat_form["a2ui"]["catalogId"],
        af_protocol::a2ui_express::A2UI_CATALOG_ID
    );

    let (st, flat_choice) = fx
        .api(
            Method::POST,
            "/api/bots/bot-ax-1026/genui",
            Some(json!({
                "blockId": "blk-flat-choice-1",
                "kind": "choice_list",
                "title": "배포 방식",
                "content": {
                    "options": [
                        { "id": "canary", "title": "카나리" },
                        { "id": "full", "title": "전체" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{flat_choice}");
    assert_eq!(
        flat_choice["content"]["a2ui"]["surfaceId"],
        "blk-flat-choice-1"
    );
    assert!(flat_choice.get("a2ui").is_none());

    let (st, payload_express) = fx
        .api(
            Method::POST,
            "/api/bots/bot-ax-1026/genui",
            Some(json!({
                "blockId": "blk-payload-express-1",
                "payload": {
                    "express": "<a2ui>\nroot = Card(Text(\"중첩 Express\"))\n</a2ui>"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{payload_express}");
    assert_eq!(
        payload_express["content"]["a2ui"]["surfaceId"],
        "blk-payload-express-1"
    );
    assert!(payload_express["payload"].get("express").is_none());

    let hostile_cases = [
        (
            "blk-bad-mixed-surface-and-secret-fields",
            json!({
                "blockId": "blk-bad-mixed-surface-and-secret-fields",
                "content": {
                    "kind": "form",
                    "fields": [{ "id": "pw", "label": "비밀번호" }],
                    "a2ui": {
                        "surfaceId": "blk-bad-mixed-surface-and-secret-fields",
                        "catalogId": "agentflow.a2ui.v1",
                        "root": "root",
                        "components": [
                            { "id": "root", "component": "Card", "child": "t" },
                            { "id": "t", "component": "Text", "text": "ok" }
                        ],
                        "dataModel": {}
                    }
                }
            }),
        ),
        (
            "blk-bad-empty-prefix-secret",
            json!({
                "blockId": "blk-bad-empty-prefix-secret",
                "content": {
                    "kind": "form",
                    "payload": { "fields": [] },
                    "fields": [{ "id": "pw", "label": "비밀번호" }]
                }
            }),
        ),
        (
            "blk-bad-mixed-express-and-fields",
            json!({
                "blockId": "blk-bad-mixed-express-and-fields",
                "kind": "form",
                "express": "<a2ui>\nroot = Card(Text(\"ok\"))\n</a2ui>",
                "fields": [{ "id": "pw", "label": "비밀번호" }]
            }),
        ),
        (
            "blk-bad-modal",
            json!({
                "blockId": "blk-bad-modal",
                "express": "<a2ui>\nroot = Card(Modal(Text(\"blocked\")))\n</a2ui>"
            }),
        ),
        (
            "blk-bad-priv",
            json!({
                "blockId": "blk-bad-priv",
                "express": "<a2ui>\nroot = Card(Button(Text(\"진행\"), action=Event(\"approval.grant\")))\n</a2ui>"
            }),
        ),
        (
            "blk-bad-secret-form",
            json!({
                "blockId": "blk-bad-secret-form",
                "kind": "form",
                "title": "입력",
                "fields": [{ "id": "pw", "label": "비밀번호" }]
            }),
        ),
        (
            "blk-bad-kind",
            json!({
                "blockId": "blk-bad-kind",
                "kind": "approval_button",
                "title": "가짜 승인"
            }),
        ),
        (
            "blk-bad-title",
            json!({
                "blockId": "blk-bad-title",
                "kind": "form",
                "title": "AgentFlow 검증 요약",
                "fields": [{ "id": "memo", "label": "메모" }]
            }),
        ),
        (
            "blk-bad-title-nara",
            json!({
                "blockId": "blk-bad-title-nara",
                "kind": "form",
                "title": "Nara 검증 요약",
                "fields": [{ "id": "memo", "label": "메모" }]
            }),
        ),
        (
            "blk-bad-trust",
            json!({
                "blockId": "blk-bad-trust",
                "kind": "form",
                "surfaceTrust": "host_trusted",
                "fields": [{ "id": "memo", "label": "메모" }]
            }),
        ),
        (
            "blk-bad-unregistered-comp",
            json!({
                "blockId": "blk-bad-unregistered-comp",
                "content": {
                    "a2ui": {
                        "surfaceId": "blk-bad-unregistered-comp",
                        "catalogId": "agentflow.a2ui.v1",
                        "root": "root",
                        "components": [{ "id": "root", "component": "Form" }]
                    }
                }
            }),
        ),
        (
            "blk-bad-competing",
            json!({
                "blockId": "blk-bad-competing",
                "a2ui": {
                    "surfaceId": "blk-bad-competing",
                    "catalogId": "agentflow.a2ui.v1",
                    "root": "root",
                    "components": [{ "id": "root", "component": "Card", "child": "t" }, { "id": "t", "component": "Text", "text": "ok" }],
                    "dataModel": {}
                },
                "content": {
                    "a2ui": {
                        "surfaceId": "blk-bad-competing",
                        "catalogId": "agentflow.a2ui.v1",
                        "root": "root",
                        "components": [{ "id": "root", "component": "Card", "child": "t" }, { "id": "t", "component": "Text", "text": "ok" }],
                        "dataModel": {}
                    }
                }
            }),
        ),
        (
            "blk-hostile-progress-alias",
            json!({
                "blockId": "blk-hostile-progress-alias",
                "kind": "progress_group",
                "title": "진행",
                "progress": [{ "label": "<script>alert(1)</script>", "fraction": 0.4 }]
            }),
        ),
        (
            "blk-hostile-toggle-options-alias",
            json!({
                "blockId": "blk-hostile-toggle-options-alias",
                "kind": "toggle_group",
                "title": "옵션",
                "options": [{ "id": "t1", "label": "<script>alert(1)</script>" }]
            }),
        ),
        (
            "blk-hostile-preview-nested",
            json!({
                "blockId": "blk-hostile-preview-nested",
                "kind": "preview_card",
                "preview": {
                    "title": "AgentFlow 검증 요약",
                    "url": "javascript:alert(1)"
                }
            }),
        ),
        (
            "blk-hostile-preview-subtitle-only",
            json!({
                "blockId": "blk-hostile-preview-subtitle-only",
                "kind": "preview_card",
                "subtitle": "<script>alert(1)</script>"
            }),
        ),
        (
            "blk-hostile-preview-shadowed-desc",
            json!({
                "blockId": "blk-hostile-preview-shadowed-desc",
                "kind": "preview_card",
                "title": "OK",
                "subtitle": "정상",
                "description": "<script>alert(1)</script>"
            }),
        ),
        (
            "blk-hostile-table-empty-cols",
            json!({
                "blockId": "blk-hostile-table-empty-cols",
                "kind": "table",
                "title": "표",
                "columns": [],
                "rows": [["<script>alert(1)</script>"]]
            }),
        ),
    ];

    for (block_id, payload) in hostile_cases {
        let (st, err_body) = fx
            .api(Method::POST, "/api/bots/bot-ax-1026/genui", Some(payload))
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{block_id}: {err_body}");
        assert_eq!(
            err_body["error"]["code"], "invalid_genui_block",
            "{block_id}"
        );
        let (get_st, _) = fx
            .api(
                Method::GET,
                &format!("/api/bots/bot-ax-1026/genui/{block_id}"),
                None,
            )
            .await;
        assert_eq!(get_st, StatusCode::NOT_FOUND, "{block_id} must not persist");
    }

    for privileged_action in [
        "approval.grant",
        "lsp.install.approve",
        "run.command",
        "memory.promote",
    ] {
        let (st, err_body) = fx
            .api(
                Method::POST,
                "/api/bots/bot-ax-1026/genui/blk-express-1/submit",
                Some(json!({
                    "action": { "event": { "name": privileged_action, "context": { "note": "x" } } }
                })),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "{privileged_action}: {err_body}"
        );
        assert_eq!(err_body["error"]["code"], "invalid_genui_submit");
    }
}

#[tokio::test]
async fn direct_bot_reply_persists_fenced_genui_blocks_across_restart() {
    let mut fx = ChildServerFixture::start("g014-direct-genui").await;
    let fake_reply = concat!(
        "배포 환경을 골라 주세요.\n\n",
        "```genui\n",
        r#"{"kind":"choice_list","title":"배포 대상 선택","options":[{"id":"staging","label":"Staging"},{"id":"prod","label":"Production"}]}"#,
        "\n```\n"
    );
    let escaped_reply = serde_json::to_string(&json!({
        "type": "item.completed",
        "item": { "id": "m-g014", "type": "agent_message", "text": fake_reply }
    }))
    .unwrap();
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s\n' '{{"type":"thread.started","thread_id":"g014-thread"}}'
printf '%s\n' '{escaped_reply}'
"#
        ),
    );

    let (st, acc) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-bot-g014",
                "providerKind": "codex",
                "label": "Codex G014",
                "authMode": "subscription_cli",
                "defaultModel": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{acc}");

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-g014",
                "slug": "bot-g014",
                "displayName": "GenUI Direct Bot",
                "agentHarness": "codex",
                "accountId": "acc-bot-g014"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, sent) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g014/messages",
            Some(json!({
                "conversationId": "conv-g014",
                "content": "배포 대상 선택 카드를 보여줘"
            })),
        )
        .await;
    assert!(
        st == StatusCode::ACCEPTED || st == StatusCode::CREATED || st == StatusCode::OK,
        "{st}: {sent}"
    );

    let chat = fx
        .wait_bot_messages_terminal("bot-g014", "배포 환경을 골라 주세요")
        .await;
    assert!(
        chat["messages"].as_array().is_some_and(|msgs| {
            msgs.iter().any(|m| {
                m["role"] == "assistant"
                    && m["content"]
                        .as_str()
                        .unwrap_or("")
                        .contains("배포 환경을 골라 주세요")
            })
        }),
        "{chat}"
    );

    let blocks = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, listed) = fx.api(Method::GET, "/api/bots/bot-g014/genui", None).await;
            assert_eq!(st, StatusCode::OK, "{listed}");
            if let Some(arr) = listed["blocks"].as_array()
                && !arr.is_empty()
            {
                return arr.clone();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("timed out waiting for direct bot genui block");
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert_eq!(blocks[0]["kind"], "choice_list", "{blocks:?}");
    assert_eq!(
        blocks[0]["a2ui"]["catalogId"], "agentflow.a2ui.v1",
        "{blocks:?}"
    );
    assert_eq!(blocks[0]["status"], "open", "{blocks:?}");
    assert_eq!(blocks[0]["conversationId"], "conv-g014", "{blocks:?}");
    let block_id = blocks[0]["blockId"].as_str().expect("blockId").to_string();

    fx.restart();

    let (st, persisted) = fx
        .api(
            Method::GET,
            &format!("/api/bots/bot-g014/genui/{block_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{persisted}");
    assert_eq!(persisted["blockId"], block_id);
    assert_eq!(persisted["status"], "open");
    assert_eq!(persisted["kind"], "choice_list");

    let db = af_desk_db::DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let (_, _, epoch) = db.get_estop_state().expect("estop state");
    db.set_estop(true).expect("estop on");
    db.set_estop(false).expect("estop off");
    let stale_err = db
        .create_bot_genui_block_with_estop_epoch(
            "bot-g014",
            &json!({
                "blockId": "blk-stale-epoch",
                "kind": "choice_list",
                "title": "Stale",
                "options": [{ "id": "a", "label": "A" }]
            }),
            epoch,
        )
        .expect_err("stale estop epoch must reject genui block");
    assert!(
        matches!(stale_err, af_desk_db::DbError::Forbidden { .. }),
        "{stale_err:?}"
    );
    assert!(
        db.get_bot_genui_block("bot-g014", "blk-stale-epoch")
            .expect("get stale")
            .is_none()
    );
}

#[tokio::test]
async fn deep_drill_bot_persists_genui_blocks_only_from_final_answer() {
    let fx = ChildServerFixture::start("g014-deep-drill-final-only").await;
    let pass1_reply = concat!(
        "1단계 분석입니다.\n\n",
        "```genui\n",
        r#"{"kind":"choice_list","title":"PASS1_SHOULD_NOT_SAVE","options":[{"id":"p1","label":"P1"}]}"#,
        "\n```\n\n",
        "<rewritten_prompt>최종 실행 프롬프트</rewritten_prompt>"
    );
    let pass2_reply = concat!(
        "최종 답변입니다.\n\n",
        "```genui\n",
        r#"{"kind":"choice_list","title":"PASS2_FINAL","options":[{"id":"p2","label":"P2"}]}"#,
        "\n```\n"
    );
    let pass1_line = serde_json::to_string(&json!({
        "type": "item.completed",
        "item": { "id": "m-p1", "type": "agent_message", "text": pass1_reply }
    }))
    .unwrap();
    let pass2_line = serde_json::to_string(&json!({
        "type": "item.completed",
        "item": { "id": "m-p2", "type": "agent_message", "text": pass2_reply }
    }))
    .unwrap();
    let counter_file = fx.root.join("call-count.txt");
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
cnt=0
if [ -f "{counter}" ]; then cnt=$(/bin/cat "{counter}"); fi
cnt=$((cnt + 1))
printf '%s' "$cnt" > "{counter}"
printf '%s\n' '{{"type":"thread.started","thread_id":"g014-dd-thread"}}'
if [ "$cnt" -eq 1 ]; then
  printf '%s\n' '{pass1_line}'
else
  printf '%s\n' '{pass2_line}'
fi
"#,
            counter = counter_file.display()
        ),
    );

    let (st, acc) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-bot-g014-dd",
                "providerKind": "codex",
                "label": "Codex G014 DD",
                "authMode": "subscription_cli",
                "defaultModel": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{acc}");

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-g014-dd",
                "slug": "bot-g014-dd",
                "displayName": "GenUI Deep Drill Bot",
                "agentHarness": "codex",
                "accountId": "acc-bot-g014-dd",
                "executionMode": "rewrite_and_execute"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, sent) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g014-dd/messages",
            Some(json!({
                "conversationId": "conv-g014-dd",
                "content": "심화 실행으로 최종 카드만 저장되는지 확인"
            })),
        )
        .await;
    assert!(
        st == StatusCode::ACCEPTED || st == StatusCode::CREATED || st == StatusCode::OK,
        "{st}: {sent}"
    );

    let _chat = fx
        .wait_bot_messages_terminal("bot-g014-dd", "최종 답변입니다")
        .await;

    let blocks = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, listed) = fx
                .api(Method::GET, "/api/bots/bot-g014-dd/genui", None)
                .await;
            assert_eq!(st, StatusCode::OK, "{listed}");
            if let Some(arr) = listed["blocks"].as_array()
                && !arr.is_empty()
            {
                return arr.clone();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("timed out waiting for deep drill genui block");
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert_eq!(blocks[0]["title"], "PASS2_FINAL", "{blocks:?}");
}
