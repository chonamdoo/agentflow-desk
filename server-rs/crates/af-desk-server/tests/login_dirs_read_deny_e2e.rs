#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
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
use tokio::time::Instant;

const TOKEN: &str = "login-dirs-e2e-token-0123456789abcdef";
const POLL_TIMEOUT: Duration = Duration::from_secs(15);
const FAKE_CLI: &str = r#"#!/usr/bin/env python3
import json, os, sys

argv = sys.argv[1:]
with open("__LOG__", "a", encoding="utf-8") as log:
    log.write(json.dumps({"argv": argv, "cwd": os.getcwd()}) + "\n")
text = sys.stdin.readline() if "--input-format" in argv else sys.stdin.read()
if "check the project" not in text:
    sys.exit(3)
if "exec" in argv:
    print(json.dumps({"type": "thread.started", "thread_id": "codex-login-dirs"}))
    print(json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "ok"}}))
    print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
    sys.exit(0)
print(json.dumps({"type": "system", "subtype": "init", "session_id": "claude-login-dirs"}))
print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": "ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "session_id": "claude-login-dirs", "result": "ok"}))
"#;

struct Fixture {
    root: PathBuf,
    data: PathBuf,
    project: PathBuf,
    log: PathBuf,
    server: RunningServer,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-login-dirs-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let project = root.join("project");
        for dir in ["data", "project", "lock", "home", "bin"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        for file in [
            "data/vault/key",
            "data/secrets.json",
            "data/profiles/other/login",
            "data/agy-gated/account-other/login",
            "data/clones/repo/ok",
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, "fake\n").expect("write");
        }
        let log = root.join("calls.log");
        let cli = root.join("fake-cli.py");
        fs::write(
            &cli,
            FAKE_CLI.replace("__LOG__", &log.display().to_string()),
        )
        .expect("write fake cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod");
        let server = spawn_server_with_isolated_discovery(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: root.join("lock"),
                data_dir: Some(data.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "0.7.10-login-dirs-test".to_string(),
                instance_id: "login-dirs-e2e".to_string(),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            root.join("home"),
            root.join("bin"),
            true,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_bin(Some(cli));
        Self {
            root,
            data,
            project,
            log,
            server,
        }
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|value| serde_json::to_vec(&value).expect("encode json"))
            .unwrap_or_default();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let response = sender.send_request(request).await.expect("send request");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn last_call(&self) -> Vec<String> {
        let log = fs::read_to_string(&self.log).expect("read calls");
        let call: Value =
            serde_json::from_str(log.lines().last().expect("one call")).expect("call json");
        serde_json::from_value(call["argv"].clone()).expect("argv")
    }

    async fn chat_turn(&self, provider: &str, autonomy: &str, cwd: &Path) -> Vec<String> {
        let (status, created) = self
            .req(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": provider,
                    "role": "worker",
                    "autonomy": autonomy,
                    "cwd": cwd.display().to_string(),
                    "title": format!("{provider} {autonomy}"),
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        let (status, sent) = self
            .req(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "check the project" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{sent}");
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (status, detail) = self
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            assert_eq!(status, StatusCode::OK, "{detail}");
            match detail["turns"][0]["status"].as_str() {
                Some("completed") => return self.last_call(),
                Some("failed" | "interrupted") => panic!("{provider} {autonomy}: {detail}"),
                _ => {}
            }
            assert!(Instant::now() < deadline, "{provider} {autonomy}: {detail}");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn bot_turn(&self, provider: &str, write_mode: &str) -> Vec<String> {
        let bot = format!("bot-{provider}-{}", write_mode.replace('_', "-"));
        let (status, created) = self
            .req(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": bot,
                    "slug": bot,
                    "displayName": bot,
                    "role": "developer",
                    "agentHarness": provider,
                    "writeMode": write_mode,
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let (status, sent) = self
            .req(
                Method::POST,
                &format!("/api/bots/{bot}/messages"),
                Some(json!({ "content": "check the project" })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{sent}");
        let message_id = sent["assistantMessage"]["messageId"].clone();
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (status, thread) = self
                .req(Method::GET, &format!("/api/bots/{bot}/messages"), None)
                .await;
            assert_eq!(status, StatusCode::OK, "{thread}");
            let done = thread["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|message| message["messageId"] == message_id && message["isFinal"] == true);
            if done {
                return self.last_call();
            }
            assert!(Instant::now() < deadline, "{bot}: {thread}");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    fn real(&self, path: &str) -> String {
        fs::canonicalize(&self.data)
            .expect("canonical data")
            .join(path)
            .display()
            .to_string()
    }

    fn assert_codex_closed(&self, label: &str, argv: &[String], mode: &str) {
        assert!(
            argv.windows(2)
                .any(|pair| pair[0] == "-c" && pair[1] == format!("sandbox_mode=\"{mode}\"")),
            "{label}: {argv:?}"
        );
        assert!(
            argv.windows(2)
                .any(|pair| pair[0] == "-c"
                    && pair[1] == "default_permissions=\"afdesk_login_guard\""),
            "{label}: {argv:?}"
        );
        assert!(!argv.iter().any(|arg| arg == "--sandbox"), "{argv:?}");
        let profile = argv
            .iter()
            .find(|arg| arg.starts_with("permissions.afdesk_login_guard="))
            .unwrap_or_else(|| panic!("{label}: {argv:?}"));
        for dir in ["vault", "secrets.json", "profiles", "agy-gated"] {
            assert!(
                profile.contains(&format!("\"{}\"=\"deny\"", self.real(dir))),
                "{label} {dir}: {profile}"
            );
        }
        for open in ["clones", "clones/repo"] {
            assert!(!profile.contains(&self.real(open)), "{label}: {profile}");
        }
        assert!(
            !profile.contains(&format!("\"{}\"", self.real("").trim_end_matches('/'))),
            "{profile}"
        );
    }

    fn assert_claude_closed(&self, label: &str, argv: &[String], os_sandbox: bool) {
        let raw = argv
            .windows(2)
            .find(|pair| pair[0] == "--settings")
            .map(|pair| pair[1].as_str())
            .unwrap_or_else(|| panic!("{label}: {argv:?}"));
        let settings: Value = serde_json::from_str(raw).expect("settings json");
        let denied = settings["permissions"]["deny"].as_array().expect("deny");
        let os_denied = settings["sandbox"]["filesystem"]["denyRead"].as_array();
        assert_eq!(os_denied.is_some(), os_sandbox, "{label}: {settings}");
        for dir in ["vault", "secrets.json", "profiles", "agy-gated"] {
            for tool in ["Read", "Edit"] {
                assert!(
                    denied.contains(&json!(format!("{tool}(/{}/**)", self.real(dir)))),
                    "{label} {tool} {dir}: {settings}"
                );
            }
            if let Some(os_denied) = os_denied {
                assert!(
                    os_denied.contains(&json!(self.real(dir))),
                    "{label} {dir}: {settings}"
                );
            }
        }
        for open in ["clones", "clones/repo"] {
            assert!(!raw.contains(&self.real(open)), "{label}: {settings}");
        }
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn codex_turns_close_login_dirs_except_in_full_mode() {
    let fx = Fixture::start().await;
    for (autonomy, mode) in [("supervised", "read-only"), ("auto", "workspace-write")] {
        let argv = fx.chat_turn("codex", autonomy, &fx.project).await;
        fx.assert_codex_closed(autonomy, &argv, mode);
    }
    for (write_mode, mode) in [
        ("read_only", "read-only"),
        ("workspace_write", "workspace-write"),
    ] {
        let argv = fx.bot_turn("codex", write_mode).await;
        fx.assert_codex_closed(write_mode, &argv, mode);
    }
    let full = fx.chat_turn("codex", "full", &fx.project).await;
    assert!(
        full.iter()
            .any(|arg| arg == "--dangerously-bypass-approvals-and-sandbox"),
        "{full:?}"
    );
    assert!(
        !full.iter().any(|arg| arg.contains("afdesk_login_guard")),
        "{full:?}"
    );
    fx.finish().await;
}

#[tokio::test]
async fn claude_turns_close_login_dirs_even_when_the_chat_works_in_the_data_dir() {
    let fx = Fixture::start().await;
    for cwd in [&fx.data, &fx.project] {
        for autonomy in ["supervised", "auto", "full"] {
            let label = format!("{autonomy} {}", cwd.display());
            let argv = fx.chat_turn("claude", autonomy, cwd).await;
            fx.assert_claude_closed(&label, &argv, true);
        }
    }
    for write_mode in ["read_only", "workspace_write"] {
        let argv = fx.bot_turn("claude", write_mode).await;
        fx.assert_claude_closed(write_mode, &argv, false);
    }
    fx.finish().await;
}
