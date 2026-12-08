#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use af_desk_server::{
    config::{Config, HostMode},
    providers::drivers::TestProviderExecEnv,
    server::{RunningServer, spawn_server_with_isolated_discovery},
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "bot-write-scope-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(15);
const CLAUDE_WRITE_TOOLS: &str = "Read,Edit,Write,Glob,Grep,WebSearch,WebFetch";
const CODEX_WRITE_SANDBOX: &str = "sandbox_mode=\"workspace-write\"";

struct Fx {
    srv: RunningServer,
    root: PathBuf,
}

impl Fx {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-bot-scope-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let home = root.join("home");
        let bin = root.join("bin");
        for dir in [&data, &lock, &home, &bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "bot-scope-test".into(),
            instance_id: "bot-scope-test".into(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home.clone(), bin.clone(), true)
            .await
            .expect("spawn server");
        for name in ["claude", "codex", "agy"] {
            write_escape_trap(&bin.join(name), &root.join(format!("escape-{name}")));
        }
        let cli = root.join("fake-provider.sh");
        write_fake_cli(&cli, &root);
        srv.set_test_provider_bin(Some(cli));
        let mut child_env = BTreeMap::new();
        child_env.insert("PATH".to_string(), bin.display().to_string());
        child_env.insert("HOME".to_string(), home.display().to_string());
        srv.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: bin,
            home_dir: home,
            child_env,
            stripped_env_prefixes: [
                "ANTHROPIC_",
                "OPENAI_",
                "GEMINI_",
                "GOOGLE_",
                "CLAUDE_",
                "CODEX_",
                "AGY_",
            ]
            .map(String::from)
            .to_vec(),
        }));
        Self { srv, root }
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let io = TokioIo::new(
            TcpStream::connect(("127.0.0.1", self.srv.port()))
                .await
                .expect("tcp connect"),
        );
        let (mut tx, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("http1 handshake");
        tokio::spawn(conn);
        let bytes = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.srv.port()))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes))
            .expect("build request");
        let resp = tx.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let json = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
        (status, json)
    }

    fn reset_calls(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "count" || name.starts_with("call-") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn call_argvs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.root).expect("read root").flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("call-") && name.ends_with(".argv") {
                out.push(fs::read_to_string(entry.path()).expect("read argv"));
            }
        }
        out
    }

    fn assert_no_real_provider_ran(&self) {
        for name in ["claude", "codex", "agy"] {
            assert!(
                !self.root.join(format!("escape-{name}")).exists(),
                "{name} was resolved from the isolated PATH instead of the test provider override"
            );
        }
    }

    fn acp_permission_replies(&self) -> String {
        let mut out = String::new();
        for entry in fs::read_dir(&self.root).expect("read root").flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("acp-permission-") {
                out.push_str(&fs::read_to_string(entry.path()).expect("read acp log"));
            }
        }
        out
    }

    async fn finish(self) {
        self.assert_no_real_provider_ran();
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

fn write_escape_trap(path: &Path, marker: &Path) {
    fs::write(
        path,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .expect("write escape trap");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod escape trap");
}

fn write_fake_cli(path: &Path, root: &Path) {
    let script = format!(
        r#"#!/bin/sh
set -eu
PATH=/usr/bin:/bin
ROOT='{}'
COUNT_FILE="$ROOT/count"
N=$(cat "$COUNT_FILE" 2>/dev/null || echo 0)
N=$((N + 1))
printf '%s\n' "$N" > "$COUNT_FILE"
printf '%s\n' "$@" > "$ROOT/call-$N.argv"
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        CWD=$(printf '%s' "$line" | sed -n 's/.*"cwd":"\([^"]*\)".*/\1/p')
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-ws-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf '{{"jsonrpc":"2.0","id":901,"method":"session/request_permission","params":{{"sessionId":"acp-ws-1","toolCall":{{"toolCallId":"tc-in","kind":"edit","locations":[{{"path":"%s/probe.txt"}}]}},"options":[{{"optionId":"allow-in","kind":"allow_once"}},{{"optionId":"reject-in","kind":"reject_once"}}]}}}}\n' "$CWD"
        while IFS= read -r reply; do
          case "$reply" in
            *'"id":901'*) printf '%s\n' "$reply" >> "$ROOT/acp-permission-$N.log"; break ;;
          esac
        done
        printf '{{"jsonrpc":"2.0","id":902,"method":"session/request_permission","params":{{"sessionId":"acp-ws-1","toolCall":{{"toolCallId":"tc-out","kind":"edit","locations":[{{"path":"/nonexistent-outside-root/probe.txt"}}]}},"options":[{{"optionId":"allow-out","kind":"allow_once"}},{{"optionId":"reject-out","kind":"reject_once"}}]}}}}\n'
        while IFS= read -r reply; do
          case "$reply" in
            *'"id":902'*) printf '%s\n' "$reply" >> "$ROOT/acp-permission-$N.log"; break ;;
          esac
        done
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-ws-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY_SCOPE_OK"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
printf '{{"result":"SCOPE_OK"}}\n'
"#,
        root.display()
    );
    fs::write(path, script).expect("write fake provider");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake provider");
}

fn workspace_write() -> Value {
    json!({ "direct": { "mode": "workspace_write" } })
}

fn read_only() -> Value {
    json!({ "direct": { "mode": "read_only", "reason": "as_configured" } })
}

fn agy_unavailable() -> Value {
    json!({
        "direct": {
            "mode": "unavailable",
            "reason": "as_configured",
            "blockedBy": "providers.agy_read_only"
        }
    })
}

struct Case {
    id: String,
    harness: &'static str,
    write_mode: &'static str,
    deep_drill: bool,
}

impl Case {
    fn expected_scope(&self) -> Value {
        let writable = self.write_mode == "workspace_write" && !self.deep_drill;
        match (self.harness, writable) {
            (_, true) => workspace_write(),
            ("agy", false) => agy_unavailable(),
            (_, false) => read_only(),
        }
    }
}

fn all_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for harness in ["claude", "codex", "agy"] {
        for write_mode in ["read_only", "workspace_write"] {
            for deep_drill in [false, true] {
                cases.push(Case {
                    id: format!(
                        "bot-{harness}-{}-{}",
                        write_mode.replace('_', ""),
                        if deep_drill { "dd" } else { "n" }
                    ),
                    harness,
                    write_mode,
                    deep_drill,
                });
            }
        }
    }
    cases
}

async fn create_bot(fx: &Fx, case: &Case) -> Value {
    let mut body = json!({
        "botId": case.id,
        "slug": case.id,
        "displayName": case.id,
        "role": "engineer",
        "agentHarness": case.harness,
        "model": "offline-model",
        "writeMode": case.write_mode
    });
    if case.deep_drill {
        body["executionMode"] = json!("rewrite_and_execute");
    }
    let (st, created) = fx.req(Method::POST, "/api/bots", Some(body)).await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    created
}

async fn wait_for_assistant_message(fx: &Fx, bot_id: &str, message_id: &str) {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, thread) = fx
                .req(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{thread}");
            if thread["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|m| m["messageId"] == message_id && m["isFinal"] == true)
            }) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{bot_id}: assistant message did not complete"));
}

#[tokio::test]
async fn effective_write_scope_matches_the_turn_start_decision_for_every_provider_mode_and_drill() {
    let fx = Fx::start().await;
    let cases = all_cases();

    for case in &cases {
        let expected = case.expected_scope();
        let created = create_bot(&fx, case).await;
        assert_eq!(
            created["bot"]["effectiveWriteScope"], expected,
            "create {}",
            case.id
        );
    }

    let (st, list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let (st, board) = fx.req(Method::GET, "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{board}");
    for case in &cases {
        let expected = case.expected_scope();
        for (label, bots) in [("list", &list["bots"]), ("board", &board["bots"])] {
            let bot = bots
                .as_array()
                .expect("bots array")
                .iter()
                .find(|b| b["botId"] == case.id)
                .unwrap_or_else(|| panic!("{} missing from {label}", case.id));
            assert_eq!(bot["effectiveWriteScope"], expected, "{label} {}", case.id);
        }
    }

    for case in &cases {
        let expected = case.expected_scope();
        let id = &case.id;

        let (st, detail) = fx.req(Method::GET, &format!("/api/bots/{id}"), None).await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert_eq!(
            detail["bot"]["effectiveWriteScope"], expected,
            "detail {id}"
        );
        assert_eq!(detail["effectiveWriteScope"], expected, "detail top {id}");

        let (st, updated) = fx
            .req(
                Method::PATCH,
                &format!("/api/bots/{id}"),
                Some(json!({ "displayName": format!("{id} renamed") })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{updated}");
        assert_eq!(
            updated["bot"]["effectiveWriteScope"], expected,
            "update {id}"
        );

        fx.reset_calls();
        let (st, sent) = fx
            .req(
                Method::POST,
                &format!("/api/bots/{id}/messages"),
                Some(json!({ "content": "scope probe" })),
            )
            .await;
        let blocked = expected["direct"]["mode"] == "unavailable";
        if blocked {
            assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{id}: {sent}");
            assert_eq!(sent["error"]["code"], "capability_unavailable", "{id}");
            assert_eq!(
                sent["error"]["capability"], expected["direct"]["blockedBy"],
                "{id}"
            );
            assert!(
                fx.call_argvs().is_empty(),
                "{id}: refused turn spawned a CLI"
            );
        } else {
            assert_eq!(st, StatusCode::CREATED, "{id}: {sent}");
            let message_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("assistant message id")
                .to_string();
            wait_for_assistant_message(&fx, id, &message_id).await;
            let argvs = fx.call_argvs();
            assert!(!argvs.is_empty(), "{id}: allowed turn must reach the CLI");
            let writable = expected["direct"]["mode"] == "workspace_write";
            let joined = argvs.join("\n");
            match case.harness {
                "claude" => assert_eq!(
                    joined.contains(CLAUDE_WRITE_TOOLS),
                    writable,
                    "{id}: {joined}"
                ),
                "codex" => assert_eq!(
                    joined.contains(CODEX_WRITE_SANDBOX),
                    writable,
                    "{id}: {joined}"
                ),
                _ => {
                    assert!(
                        argvs.iter().any(|a| a.starts_with("acp")),
                        "{id}: AGY write turn must use ACP: {joined}"
                    );
                    let replies = fx.acp_permission_replies();
                    assert_eq!(
                        replies.contains("allow-in"),
                        writable,
                        "{id}: contained edit permission: {replies}"
                    );
                    assert!(
                        replies.contains("reject-out"),
                        "{id}: edit outside the workspace must be rejected: {replies}"
                    );
                }
            }
        }

        let binding_id = format!("b-{id}");
        let binding_harness = if case.harness == "claude" {
            "claude-code"
        } else {
            case.harness
        };
        let (st, binding) = fx
            .req(
                Method::PUT,
                &format!("/api/bots/provider-bindings/{binding_id}"),
                Some(json!({
                    "harness": binding_harness,
                    "model": "offline-model",
                    "authMode": "host_cli_login"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{binding}");
        let (st, switched) = fx
            .req(
                Method::PUT,
                &format!("/api/bots/{id}/binding"),
                Some(json!({ "bindingId": binding_id, "expectedBindingGeneration": 1 })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{switched}");
        assert_eq!(
            switched["bot"]["effectiveWriteScope"], expected,
            "binding {id}"
        );

        let (st, archived) = fx
            .req(Method::DELETE, &format!("/api/bots/{id}"), None)
            .await;
        assert_eq!(st, StatusCode::OK, "{archived}");
        assert_eq!(
            archived["bot"]["effectiveWriteScope"], expected,
            "archive {id}"
        );
    }

    fx.finish().await;
}

#[tokio::test]
async fn update_response_flips_effective_write_scope_with_write_mode() {
    let fx = Fx::start().await;
    for (harness, to_ro, to_ww) in [
        ("claude", read_only(), workspace_write()),
        ("codex", read_only(), workspace_write()),
        ("agy", agy_unavailable(), workspace_write()),
    ] {
        let case = Case {
            id: format!("bot-flip-{harness}"),
            harness,
            write_mode: "workspace_write",
            deep_drill: false,
        };
        create_bot(&fx, &case).await;
        for (mode, expected) in [("read_only", &to_ro), ("workspace_write", &to_ww)] {
            let (st, updated) = fx
                .req(
                    Method::PATCH,
                    &format!("/api/bots/{}", case.id),
                    Some(json!({ "writeMode": mode })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{updated}");
            assert_eq!(
                updated["bot"]["effectiveWriteScope"], *expected,
                "{harness} -> {mode}"
            );
        }
    }
    fx.finish().await;
}
