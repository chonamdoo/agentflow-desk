#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

use af_skill_bundle::registry::reviewed_releases;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "bot-skills-g67-e2e-token-0123456789abcdef";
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
        let root = std::env::temp_dir().join(format!("bot-g67-{tag}-{}", uuid::Uuid::new_v4()));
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

fn install_fake_claude(fx: &ChildServerFixture, prompt_log: &Path, qa_request_id: &str) {
    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s\n---TURN---\n' "$*" >> "{}"
case "$*" in
  *get_qa_request*)
    printf '%s\n' '{{"type":"result","result":"{{\"tool\":\"get_qa_request\",\"args\":{{\"requestId\":\"{}\"}}}}","usage":{{"input_tokens":50,"output_tokens":20}}}}'
    ;;
  *)
    printf '%s\n' '{{"type":"result","result":"가짜 클로드 턴 완료","usage":{{"input_tokens":50,"output_tokens":20}}}}'
    ;;
esac
"#,
            prompt_log.display(),
            qa_request_id
        ),
    );
}

async fn seed_claude_bot(fx: &ChildServerFixture, bot_id: &str) {
    let (st, acc) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": format!("acc-claude-{bot_id}"),
                "providerKind": "claude",
                "label": "Claude Test",
                "authMode": "subscription_cli",
                "defaultModel": "claude-sonnet-4-6"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{acc}");

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "Claude Skill Bot",
                "agentHarness": "claude"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
}

#[tokio::test]
async fn g67_pinned_releases_run_qa_summary_via_host_executor_and_other_skills_via_runner() {
    let fx = ChildServerFixture::start("g67-skills").await;
    let prompt_log = fx.root.join("claude-skills-prompts.log");
    install_fake_claude(&fx, &prompt_log, "req-g67-live");
    seed_claude_bot(&fx, "bot-g67").await;

    let repo_dir = fx.root.join("sample-repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let (st, proj) = fx
        .api(
            Method::POST,
            "/api/projects",
            Some(json!({
                "path": repo_dir.display().to_string(),
                "name": "G67 Sample Project"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"].as_str().expect("projectId");

    let (st, qa_req) = fx
        .api(
            Method::POST,
            "/api/qa/requests",
            Some(json!({
                "requestId": "req-g67-live",
                "projectId": project_id,
                "commitSha": "abc1234",
                "suiteId": "smoke",
                "suiteVersion": "1",
                "requiredPlatforms": ["android"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{qa_req}");
    let (st, approved) = fx
        .api(
            Method::POST,
            "/api/qa/requests/req-g67-live/approve",
            Some(json!({ "approvedBy": "owner" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");

    let releases = reviewed_releases().expect("reviewed releases");
    let qa_rel = releases
        .iter()
        .find(|r| r.id == "qa-summary" && !r.release.revoked && !r.release.purged)
        .expect("qa-summary reviewed release");
    let write_rel = releases
        .iter()
        .find(|r| r.id == "write-for-work" && !r.release.revoked && !r.release.purged)
        .expect("write-for-work reviewed release");

    for rel in [qa_rel, write_rel] {
        let (st, installed) = fx
            .api(
                Method::POST,
                "/api/bots/bot-g67/skills/install-release",
                Some(json!({
                    "id": rel.id,
                    "version": rel.release.version,
                    "expectedTreeSha256": rel.release.tree.sha256,
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "install {}: {installed}", rel.id);
    }

    let (st, skills_resp) = fx.api(Method::GET, "/api/bots/bot-g67/skills", None).await;
    assert_eq!(st, StatusCode::OK, "{skills_resp}");
    let skill_ids: Vec<&str> = skills_resp["skills"]
        .as_array()
        .expect("skills array")
        .iter()
        .filter_map(|s| s["skillId"].as_str())
        .collect();
    assert!(skill_ids.contains(&"qa-summary"), "{skills_resp}");
    assert!(skill_ids.contains(&"write-for-work"), "{skills_resp}");

    let (st, cap) = fx
        .api(
            Method::PUT,
            "/api/bots/bot-g67/capabilities",
            Some(json!({ "capability": "qa.read", "scope": { "projectIds": [project_id] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cap}");

    let upload =
        json!([{"name":"evidence.txt","mimeType":"text/plain","dataBase64":"ZmlsZS10ZXh0"}]);
    let folder = fx
        .data_dir
        .join("chat-attachments/bots/bot-g67/conv-bot-g67");
    let (st, fixed_rej) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g67/messages",
            Some(json!({
                "content": "/skill:qa-summary req-g67-live",
                "attachments": upload,
                "modelSelection": {
                    "provider": "claude",
                    "model": "claude-sonnet-4-6"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{fixed_rej}");
    assert_eq!(
        fixed_rej["error"]["code"], "skill_model_fixed",
        "{fixed_rej}"
    );
    assert!(!folder.exists());

    let (st, mode_rej) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g67/runs",
            Some(json!({ "prompt": "/skill:qa-summary req-g67-live" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{mode_rej}");
    assert_eq!(
        mode_rej["error"]["code"], "skill_requires_chat_mode",
        "{mode_rej}"
    );

    let (st, qa_turn) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g67/messages",
            Some(json!({
                "content": "/skill:qa-summary req-g67-live",
                "clientMessageId": "qa-1",
                "attachments": upload
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{qa_turn}");
    assert_eq!(qa_turn["qaSummaryRendered"], true, "{qa_turn}");
    assert_eq!(qa_turn["modelCallsMade"], 1, "{qa_turn}");
    assert_eq!(
        qa_turn["toolEvents"][0]["tool"], "get_qa_request",
        "{qa_turn}"
    );
    assert_eq!(qa_turn["toolEvents"][0]["ok"], true, "{qa_turn}");

    let (st, replay) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g67/messages",
            Some(json!({
                "content": "/skill:qa-summary req-g67-live",
                "clientMessageId": "qa-1",
                "attachments": upload
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{replay}");
    assert_eq!(
        replay["assistantMessage"]["messageId"],
        qa_turn["assistantMessage"]["messageId"]
    );
    assert_eq!(fs::read_dir(&folder).expect("read folder").count(), 1);

    let (st, write_turn) = fx
        .api(
            Method::POST,
            "/api/bots/bot-g67/messages",
            Some(json!({
                "content": "/skill:write-for-work 이 문장을 다듬어 주세요",
                "attachments": upload
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{write_turn}");
    assert_eq!(
        write_turn["release"],
        format!("write-for-work@{}", write_rel.release.version),
        "{write_turn}"
    );

    let chat = fx
        .wait_bot_messages_terminal("bot-g67", "가짜 클로드 턴 완료")
        .await;
    assert!(
        chat["messages"].as_array().is_some_and(|msgs| {
            msgs.iter()
                .any(|m| m["role"] == "assistant" && m["content"] == "가짜 클로드 턴 완료")
        }),
        "{chat}"
    );

    let captured = fs::read_to_string(&prompt_log).expect("prompt log");
    assert!(captured.contains("write-for-work"), "{captured}");
    assert!(captured.contains("이 문장을 다듬어 주세요"), "{captured}");
    assert!(captured.contains("evidence.txt"), "{captured}");
    assert_eq!(fs::read_dir(&folder).expect("read folder").count(), 2);
}
