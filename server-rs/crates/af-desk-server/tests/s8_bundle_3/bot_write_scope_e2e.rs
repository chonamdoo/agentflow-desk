#![forbid(unsafe_code)]

#[path = "../common/provider_models.rs"]
mod provider_models;

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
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
const ROOM_WRITE_PROMPT: &str =
    "You may create or edit files inside your assigned workspace directory only.";
const ROOM_READ_ONLY_PROMPT: &str =
    "Do not modify files, spawn sub-agents, or request Desktop GUI permissions.";
const CODEX_WRITE_SANDBOX: &str = "sandbox_mode=\"workspace-write\"";

fn assert_outside_git_tree(dir: &Path) {
    for ancestor in dir.ancestors() {
        assert!(
            !ancestor.join(".git").exists(),
            "{} sits inside the git tree at {}: a plain-folder case would classify as a repository",
            dir.display(),
            ancestor.display()
        );
    }
}

struct Fx {
    srv: RunningServer,
    root: PathBuf,
}

impl Fx {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-bot-scope-e2e-{}", uuid::Uuid::new_v4()));
        assert_outside_git_tree(&root);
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
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        for name in ["claude", "codex", "agy"] {
            write_escape_trap(&bin.join(name), &root.join(format!("escape-{name}")));
        }
        let srv = spawn_server_with_isolated_discovery(cfg, home.clone(), bin.clone(), true)
            .await
            .expect("spawn server");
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
        provider_models::seed(
            &root.join("data"),
            &[
                ("claude", "offline-model"),
                ("codex", "offline-model"),
                ("agy", "offline-model"),
            ],
        );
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

    fn make_dir(&self, name: &str, git_entries: Option<&[&str]>) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).expect("project dir");
        if git_entries.is_none() {
            assert_outside_git_tree(&dir);
        }
        if let Some(entries) = git_entries {
            fs::create_dir_all(dir.join(".git")).expect(".git");
            for entry in entries {
                fs::create_dir_all(dir.join(".git").join(entry)).expect("git entry");
            }
        }
        dir
    }

    async fn create_project(&self, id: &str, path: &Path) {
        let (st, proj) = self
            .req(
                Method::POST,
                "/api/projects",
                Some(json!({ "id": id, "name": id, "path": path.display().to_string() })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{proj}");
    }

    async fn wait_session_idle(&self, session_id: &str) {
        let _ = self.wait_session_turns_idle(session_id, 1).await;
    }

    async fn wait_session_turns_idle(&self, session_id: &str, min_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, snap) = self
                    .req(
                        Method::GET,
                        &format!("/api/sessions/{session_id}/snapshot"),
                        None,
                    )
                    .await;
                assert_eq!(st, StatusCode::OK, "{snap}");
                let finished = snap["turns"].as_array().is_some_and(|turns| {
                    turns.len() >= min_turns
                        && turns.iter().all(|t| {
                            !matches!(
                                t["status"].as_str(),
                                Some("running" | "starting" | "queued")
                            )
                        })
                });
                if snap["session"]["status"] == "idle" && finished {
                    return snap;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{session_id}: session did not go idle"))
    }

    fn reset_calls(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "count" || name.starts_with("call-") || name.starts_with("acp-permission-") {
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

    fn c47_records(&self, prefix: &str) -> Vec<String> {
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.root).expect("read root").flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(prefix) {
                out.push(fs::read_to_string(entry.path()).expect("read c47 record"));
            }
        }
        out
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
        format!("#!/bin/sh\n: > '{}'\nexit 1\n", marker.display()),
    )
    .expect("write escape trap");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod escape trap");
}

fn write_fake_cli(path: &Path, root: &Path) {
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
PATH=/usr/bin:/bin
ROOT='{}'
COUNT_FILE="$ROOT/count"
N=$(cat "$COUNT_FILE" 2>/dev/null || echo 0)
N=$((N + 1))
printf '%s\n' "$N" > "$COUNT_FILE"
printf '%s\n' "$@" > "$ROOT/call-$N.argv"
HERE=$(pwd -P)
case "$HERE" in
  *-workspaces/bots/[Cc]47*)
    printf '%s\n' "$HERE" >> "$HERE/same-path.txt"
    printf '%s\n' "$HERE" > "$ROOT/c47-cwd-$$.txt"
    ;;
esac
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        CWD=$(printf '%s' "$line" | sed -n 's/.*"cwd":"\([^"]*\)".*/\1/p')
        case "$CWD" in
          *-workspaces/bots/[Cc]47*)
            CWD_REAL=$(cd "$CWD" && pwd -P)
            if [ "$CWD_REAL" != "$HERE" ]; then
              printf '%s\n' "$CWD_REAL" >> "$CWD_REAL/same-path.txt"
            fi
            printf '%s\n' "$CWD_REAL" > "$ROOT/c47-acp-cwd-$$.txt"
            ;;
        esac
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
        case "$CWD" in
          *-workspaces/bots/[Cc]47*)
            printf '{{"jsonrpc":"2.0","id":903,"method":"session/request_permission","params":{{"sessionId":"acp-ws-1","toolCall":{{"toolCallId":"tc-sibling","kind":"edit","locations":[{{"path":"%s/../c47-sibling-target/same-path.txt"}}]}},"options":[{{"optionId":"allow-sibling","kind":"allow_once"}},{{"optionId":"reject-sibling","kind":"reject_once"}}]}}}}\n' "$CWD"
            while IFS= read -r reply; do
              case "$reply" in
                *'"id":903'*) printf '%s\n' "$reply" >> "$ROOT/c47-acp-permission-$$.log"; break ;;
              esac
            done
            ;;
        esac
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

fn repo_tree_read_only() -> Value {
    json!({ "direct": { "mode": "read_only", "reason": "repo_tree" } })
}

fn unverified_read_only() -> Value {
    json!({ "direct": { "mode": "read_only", "reason": "workspace_unverified" } })
}

fn agy_unavailable_because(reason: &str) -> Value {
    json!({
        "direct": {
            "mode": "unavailable",
            "reason": reason,
            "blockedBy": "providers.agy_read_only"
        }
    })
}

#[tokio::test]
async fn repo_bound_direct_bot_turns_run_read_only_and_agy_is_refused_before_any_spawn() {
    let fx = Fx::start().await;
    let repo = fx.make_dir("repo", Some(&["objects"]));
    let unverified = fx.make_dir("unverified", Some(&[]));
    let plain = fx.make_dir("plain", None);
    fx.create_project("proj-repo", &repo).await;
    fx.create_project("proj-unverified", &unverified).await;
    fx.create_project("proj-plain", &plain).await;

    for harness in ["claude", "codex", "agy"] {
        for (project, kind) in [
            ("proj-repo", "repo_tree"),
            ("proj-unverified", "workspace_unverified"),
            ("proj-plain", "workspace_unverified"),
        ] {
            let id = format!("bot-{harness}-{}", project.trim_start_matches("proj-"));
            let expected = match (harness, kind) {
                (_, "isolated") => workspace_write(),
                ("agy", reason) => agy_unavailable_because(reason),
                (_, "repo_tree") => repo_tree_read_only(),
                (_, _) => unverified_read_only(),
            };
            let (st, created) = fx
                .req(
                    Method::POST,
                    "/api/bots",
                    Some(json!({
                        "botId": id,
                        "slug": id,
                        "displayName": id,
                        "role": "engineer",
                        "agentHarness": harness,
                        "model": "offline-model",
                        "writeMode": "workspace_write",
                        "projectId": project
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{created}");
            assert_eq!(
                created["bot"]["effectiveWriteScope"], expected,
                "create {id}"
            );
            let (st, detail) = fx.req(Method::GET, &format!("/api/bots/{id}"), None).await;
            assert_eq!(st, StatusCode::OK, "{detail}");
            assert_eq!(
                detail["bot"]["effectiveWriteScope"], expected,
                "detail {id}"
            );

            fx.reset_calls();
            let (st, sent) = fx
                .req(
                    Method::POST,
                    &format!("/api/bots/{id}/messages"),
                    Some(json!({ "content": "scope probe" })),
                )
                .await;
            if harness == "agy" && kind != "isolated" {
                assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{id}: {sent}");
                assert_eq!(sent["error"]["code"], "capability_unavailable", "{id}");
                assert_eq!(
                    sent["error"]["capability"], "providers.agy_read_only",
                    "{id}"
                );
                let message = sent["error"]["message"].as_str().unwrap_or_default();
                assert!(
                    message.contains("Bot turns inside a project repository run read-only"),
                    "{id}: {message}"
                );
                assert!(
                    fx.call_argvs().is_empty(),
                    "{id}: refused turn must spawn no process and no fallback provider"
                );
                let (st, thread) = fx
                    .req(Method::GET, &format!("/api/bots/{id}/messages"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{thread}");
                assert_eq!(thread["messages"].as_array().map(Vec::len), Some(0), "{id}");
                continue;
            }
            assert_eq!(st, StatusCode::CREATED, "{id}: {sent}");
            let message_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("assistant message id")
                .to_string();
            wait_for_assistant_message(&fx, &id, &message_id).await;
            let joined = fx.call_argvs().join("\n");
            let writable = kind == "isolated";
            match harness {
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
                _ => assert!(
                    fx.acp_permission_replies().contains("allow-in"),
                    "{id}: an isolated agy write turn keeps its contained edit permission"
                ),
            }
        }
    }
    fx.finish().await;
}

#[tokio::test]
async fn session_at_bot_turn_in_a_repository_runs_read_only_and_in_a_plain_folder_keeps_write() {
    let fx = Fx::start().await;
    let repo = fx.make_dir("session-repo", Some(&["objects"]));
    let plain = fx.make_dir("session-plain", None);
    fx.create_project("proj-session-repo", &repo).await;
    fx.create_project("proj-session-plain", &plain).await;

    let bot_id = "bot-session-codex";
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "engineer",
                "agentHarness": "codex",
                "model": "offline-model",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    for (project, dir, autonomy, writable) in [
        ("proj-session-repo", &repo, "auto", false),
        ("proj-session-plain", &plain, "auto", false),
        ("proj-session-plain", &plain, "supervised", false),
    ] {
        fx.reset_calls();
        let (st, session) = fx
            .req(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project,
                    "provider": "claude",
                    "role": "worker",
                    "autonomy": autonomy,
                    "cwd": dir.display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{session}");
        let sid = session["session"]["id"]
            .as_str()
            .or_else(|| session["sessionId"].as_str())
            .expect("session id")
            .to_string();
        let (st, sent) = fx
            .req(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": format!("@{bot_id} change a file") })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{sent}");
        fx.wait_session_idle(&sid).await;
        let joined = fx.call_argvs().join("\n");
        assert!(
            joined.contains("You are bot-session-codex"),
            "{project}: the codex bot must have run: {joined}"
        );
        assert_eq!(
            joined.contains(CODEX_WRITE_SANDBOX),
            writable,
            "{project}: {joined}"
        );
    }
    fx.finish().await;
}

#[tokio::test]
async fn session_at_bot_turn_with_a_deleted_session_cwd_fails_without_spawning_until_restored() {
    let fx = Fx::start().await;
    let gone = fx.make_dir("session-gone", None);
    fx.create_project("proj-session-gone", &gone).await;
    let bot_id = "bot-session-gone-codex";
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "engineer",
                "agentHarness": "codex",
                "model": "offline-model",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, session) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": "proj-session-gone",
                "provider": "claude",
                "role": "worker",
                "autonomy": "supervised",
                "cwd": gone.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{session}");
    let sid = session["session"]["id"]
        .as_str()
        .or_else(|| session["sessionId"].as_str())
        .expect("session id")
        .to_string();

    fx.reset_calls();
    let (st, sent) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": format!("@{bot_id} first note") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let first_snap = fx.wait_session_turns_idle(&sid, 1).await;
    let first_turns = first_snap["turns"].as_array().expect("first turns");
    assert_eq!(first_turns.len(), 1, "{first_snap}");
    assert_eq!(first_turns[0]["status"], "completed", "{first_snap}");
    let first_items = first_snap["items"].as_array().expect("first items");
    assert!(!first_items.is_empty(), "{first_snap}");
    let first_joined = fx.call_argvs().join("\n");
    assert!(
        first_joined.contains("You are bot-session-gone-codex"),
        "the codex bot must have run: {first_joined}"
    );
    assert!(
        !first_joined.contains(CODEX_WRITE_SANDBOX),
        "{first_joined}"
    );

    fs::remove_dir_all(&gone).expect("delete session cwd");
    fx.reset_calls();
    let (st, sent) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": format!("@{bot_id} change a file") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let deleted_snap = fx.wait_session_turns_idle(&sid, 2).await;
    let deleted_argvs = fx.call_argvs();
    assert!(
        deleted_argvs.is_empty(),
        "deleted session cwd must not spawn a CLI: {deleted_argvs:?}"
    );
    let deleted_turns = deleted_snap["turns"].as_array().expect("deleted turns");
    assert_eq!(deleted_turns.len(), 2, "{deleted_snap}");
    assert_eq!(deleted_turns[0], first_turns[0], "{deleted_snap}");
    assert_eq!(deleted_turns[1]["status"], "failed", "{deleted_snap}");
    assert_eq!(
        deleted_turns[1]["error"]["code"], "invalid_session_cwd",
        "{deleted_snap}"
    );
    let deleted_items = deleted_snap["items"].as_array().expect("deleted items");
    for item in first_items {
        assert!(deleted_items.contains(item), "{deleted_snap}");
    }

    fs::create_dir_all(&gone).expect("recreate session cwd");
    fx.reset_calls();
    let (st, sent) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": format!("@{bot_id} change a file") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let restored_snap = fx.wait_session_turns_idle(&sid, 3).await;
    let restored_turns = restored_snap["turns"].as_array().expect("restored turns");
    assert_eq!(restored_turns.len(), 3, "{restored_snap}");
    assert_eq!(restored_turns[0], first_turns[0], "{restored_snap}");
    assert_eq!(restored_turns[2]["status"], "completed", "{restored_snap}");
    let restored_joined = fx.call_argvs().join("\n");
    assert!(
        restored_joined.contains("You are bot-session-gone-codex"),
        "the codex bot must run again after cwd is recreated: {restored_joined}"
    );
    assert!(
        !restored_joined.contains(CODEX_WRITE_SANDBOX),
        "{restored_joined}"
    );
    fx.finish().await;
}

#[tokio::test]
async fn group_room_single_target_turn_writes_in_the_room_folder_unless_it_became_a_repository() {
    let fx = Fx::start().await;
    for harness in ["codex", "agy"] {
        let id = format!("bot-room-{harness}");
        let (st, created) = fx
            .req(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": id,
                    "slug": id,
                    "displayName": id,
                    "role": "engineer",
                    "agentHarness": harness,
                    "model": "offline-model",
                    "writeMode": "workspace_write"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        for nested_repo in [false, true] {
            let room_id = format!(
                "room-{harness}-{}",
                if nested_repo { "repo" } else { "plain" }
            );
            let (st, room) = fx
                .req(
                    Method::POST,
                    "/api/bots/rooms",
                    Some(json!({
                        "roomId": room_id,
                        "name": room_id,
                        "mode": "pipeline",
                        "members": [id],
                        "autoRun": false
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{room}");
            if nested_repo {
                let ws = PathBuf::from(room["workspacePath"].as_str().expect("workspacePath"));
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&ws)
                    .expect("room workspace");
                fs::create_dir_all(ws.join(".git/objects")).expect("nested repository");
            }
            fx.reset_calls();
            let (st, sent) = fx
                .req(
                    Method::POST,
                    &format!("/api/bots/rooms/{room_id}/messages"),
                    Some(json!({
                        "content": "change a file",
                        "replyTarget": { "mode": "bot", "botId": id }
                    })),
                )
                .await;
            if harness == "agy" && nested_repo {
                assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{room_id}: {sent}");
                assert_eq!(sent["error"]["code"], "capability_unavailable");
                assert!(
                    sent["error"]["message"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("project repository"),
                    "{sent}"
                );
                assert!(
                    fx.call_argvs().is_empty(),
                    "{room_id}: refused room turn spawned a CLI"
                );
                continue;
            }
            assert_eq!(st, StatusCode::OK, "{room_id}: {sent}");
            tokio::time::timeout(TIMEOUT, async {
                loop {
                    let (st, room_state) = fx
                        .req(Method::GET, &format!("/api/bots/rooms/{room_id}"), None)
                        .await;
                    assert_eq!(st, StatusCode::OK, "{room_state}");
                    if room_state["messages"].as_array().is_some_and(|m| {
                        m.iter()
                            .any(|x| x["senderRole"].as_str() == Some("assistant"))
                    }) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{room_id}: no assistant reply"));
            let joined = fx.call_argvs().join("\n");
            if harness == "codex" {
                assert_eq!(
                    joined.contains(CODEX_WRITE_SANDBOX),
                    !nested_repo,
                    "{room_id}: {joined}"
                );
                assert_eq!(
                    joined.contains(ROOM_WRITE_PROMPT),
                    !nested_repo,
                    "{room_id}: the write-permission prompt must follow the demoted permission: {joined}"
                );
                assert_eq!(
                    joined.contains(ROOM_READ_ONLY_PROMPT),
                    nested_repo,
                    "{room_id}: {joined}"
                );
            } else {
                assert!(
                    fx.acp_permission_replies().contains("allow-in"),
                    "{room_id}: a plain room keeps the agy contained edit permission"
                );
            }
        }
    }
    fx.finish().await;
}

#[tokio::test]
async fn delete_bot_archives_emits_realtime_event_and_excludes_from_default_list() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let fx = Fx::start().await;
    fx.srv
        .set_ws_reconcile_interval(Some(Duration::from_secs(30)));
    let port = fx.srv.port();

    let mut ws_req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect");
    let _ = ws.next().await.expect("hello").expect("ok");
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": 0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe");

    let (st, keep_resp) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({ "displayName": "Keep Bot", "slug": "keep-bot", "role": "assistant" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let keep_id = keep_resp["bot"]["botId"]
        .as_str()
        .expect("keep botId")
        .to_string();

    let (st, del_resp) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({ "displayName": "Delete Bot", "slug": "delete-bot", "role": "assistant" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let del_id = del_resp["bot"]["botId"]
        .as_str()
        .expect("delete botId")
        .to_string();

    let (st, before_list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(before_list["bots"].as_array().map(Vec::len), Some(2));

    let (st, status_before) = fx.req(Method::GET, "/api/bots/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_before["botCount"], 2);

    let (st, deleted) = fx
        .req(Method::DELETE, &format!("/api/bots/{del_id}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(deleted["ok"], true);
    assert_eq!(deleted["bot"]["botId"], del_id);
    assert_eq!(deleted["bot"]["state"], "archived");

    let mut seen_archived_ws = false;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(600);
    while tokio::time::Instant::now() < deadline && !seen_archived_ws {
        let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_millis(150), ws.next()).await
        else {
            continue;
        };
        let Ok(txt) = frame.to_text() else { continue };
        let Ok(msg) = serde_json::from_str::<Value>(txt) else {
            continue;
        };
        if msg["type"] != "events" {
            continue;
        }
        for ev in msg["events"].as_array().into_iter().flatten() {
            if ev["type"].as_str() == Some("bot.updated")
                && ev["payload"]["botId"] == del_id
                && ev["payload"]["state"] == "archived"
                && ev["payload"]["action"] == "archived"
            {
                seen_archived_ws = true;
            }
        }
    }
    assert!(
        seen_archived_ws,
        "DELETE /api/bots/:id must broadcast bot.updated archived immediately"
    );

    let (st, after_list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK);
    let after_ids: Vec<&str> = after_list["bots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["botId"].as_str())
        .collect();
    assert_eq!(after_ids, vec![keep_id.as_str()]);

    let (st, status_after) = fx.req(Method::GET, "/api/bots/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_after["botCount"], 1);

    let (st, with_camel) = fx
        .req(Method::GET, "/api/bots?includeArchived=true", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(with_camel["bots"].as_array().map(Vec::len), Some(2));
    assert!(
        with_camel["bots"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| {
                b["botId"].as_str() == Some(del_id.as_str())
                    && b["state"].as_str() == Some("archived")
            })
    );

    let (st, with_snake) = fx
        .req(Method::GET, "/api/bots?include_archived=1", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(with_snake["bots"].as_array().map(Vec::len), Some(2));

    let (st, direct_detail) = fx
        .req(Method::GET, &format!("/api/bots/{del_id}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(direct_detail["bot"]["state"], "archived");

    let (st, restored) = fx
        .req(
            Method::PATCH,
            &format!("/api/bots/{del_id}"),
            Some(json!({ "state": "active" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(restored["bot"]["state"], "active");

    let (st, restored_list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(restored_list["bots"].as_array().map(Vec::len), Some(2));

    fx.finish().await;
}

#[tokio::test]
async fn bots_platform_delete_handler_syncs_realtime_directly() {
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use af_desk_server::auth::IngressMode;
    use af_desk_server::event_hub::Batch4State;
    use af_desk_server::model_discovery::ModelDiscoveryCache;
    use af_desk_server::routes_batch2::Batch2State;
    use af_desk_server::routes_batch3::{
        Batch3Context, Batch3State, try_handle_batch3_with_headers,
    };
    use af_desk_server::routes_wave0::HostRuntimeState;

    let root = std::env::temp_dir().join(format!("af-bot-archive-direct-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("mkdir");
    let db = Arc::new(
        DeskDb::open(
            &root.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db"),
    );
    let created = db
        .create_bot(&json!({
            "botId": "bot-direct-archive",
            "slug": "bot-direct-archive",
            "displayName": "Direct Archive Bot",
            "role": "assistant"
        }))
        .expect("create bot");
    let bot_id = created["botId"].as_str().expect("botId").to_string();

    let realtime = Arc::new(Batch4State::default());
    let mut events_rx = realtime.events_tx.subscribe();
    let mut notify_rx = realtime.db_notify_tx.subscribe();
    let b2 = Arc::new(Batch2State::default());
    let state = Arc::new(Batch3State::default());
    let model_discovery = ModelDiscoveryCache::new(Some(&root));
    let host_state = HostRuntimeState::new(HostMode::Normal);
    let ingress_mode = IngressMode::Local;
    let ctx = Batch3Context {
        model_discovery: &model_discovery,
        db: &db,
        b2: &b2,
        state: &state,
        realtime: &realtime,
        data_dir: &root,
        host_state: &host_state,
        ingress_mode: &ingress_mode,
        actor: "owner",
        install_token: TOKEN,
        version: "0.0.0-test",
        port: 0,
        csp_host: None,
        skip_csp: true,
        bearer_token: Some(TOKEN),
        raw_query: None,
        body: &[],
    };

    let resp =
        try_handle_batch3_with_headers(&Method::DELETE, &format!("/api/bots/{bot_id}"), None, &ctx)
            .await
            .expect("DELETE /api/bots/:id handled");
    assert_eq!(resp.status(), StatusCode::OK);

    let mut saw_archived_event = false;
    while let Ok(ev) = events_rx.try_recv() {
        if ev.event_type == "bot.updated"
            && ev.payload["botId"] == bot_id
            && ev.payload["state"] == "archived"
            && ev.payload["action"] == "archived"
        {
            saw_archived_event = true;
        }
    }
    assert!(
        saw_archived_event,
        "bots_platform DELETE handler must call sync_db_events_and_notify directly"
    );
    assert!(
        notify_rx.try_recv().is_ok(),
        "db_notify_tx must receive wake notification"
    );
    assert!(db.list_bots().expect("list after delete").is_empty());

    let _ = fs::remove_dir_all(&root);
}

fn legacy_hashed_workspace_segment(raw: &str) -> String {
    use sha2::{Digest, Sha256};
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    let digest = Sha256::digest(raw.as_bytes());
    let suffix = digest[..4].iter().fold(String::new(), |mut acc, b| {
        use std::fmt::Write;
        let _ = write!(acc, "{b:02x}");
        acc
    });
    format!("{cleaned}-{suffix}")
}

#[tokio::test]
async fn c47_concurrent_bots_with_colliding_ids_keep_same_path_writes_and_approvals_in_their_own_workspace()
 {
    let fx = Fx::start().await;
    let mut ids = Vec::new();
    for harness in ["claude", "codex", "agy"] {
        let dotted = format!("c47.dot.{harness}");
        let group = [
            format!("C47-Twin-{harness}"),
            format!("c47-twin-{harness}"),
            legacy_hashed_workspace_segment(&dotted),
            dotted,
        ];
        for id in group {
            let (st, created) = fx
                .req(
                    Method::POST,
                    "/api/bots",
                    Some(json!({
                        "botId": id,
                        "slug": format!("c47-slug-{}", ids.len()),
                        "displayName": id,
                        "role": "engineer",
                        "agentHarness": harness,
                        "model": "offline-model",
                        "writeMode": "workspace_write"
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{id}: {created}");
            assert_eq!(
                created["bot"]["effectiveWriteScope"],
                workspace_write(),
                "{id}"
            );
            ids.push(id);
        }
    }

    let sends = futures_util::future::join_all(ids.iter().map(|id| {
        let fx = &fx;
        async move {
            let (st, sent) = fx
                .req(
                    Method::POST,
                    &format!("/api/bots/{id}/messages"),
                    Some(json!({ "content": "c47 same path write" })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{id}: {sent}");
            let message_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("assistant message id")
                .to_string();
            (id.clone(), message_id)
        }
    }))
    .await;
    for (id, message_id) in &sends {
        wait_for_assistant_message(&fx, id, message_id).await;
    }

    let ws_bots =
        fs::canonicalize(fx.root.join("data-workspaces").join("bots")).expect("bot workspace root");
    let mut dirs: Vec<String> = fx
        .c47_records("c47-cwd-")
        .into_iter()
        .chain(fx.c47_records("c47-acp-cwd-"))
        .map(|line| line.trim().to_string())
        .collect();
    dirs.sort();
    dirs.dedup();
    assert_eq!(
        dirs.len(),
        ids.len(),
        "every bot turn must run in its own workspace: {dirs:?}"
    );

    let mut snapshot = BTreeMap::new();
    for dir in &dirs {
        let path = PathBuf::from(dir);
        assert!(
            path.starts_with(&ws_bots),
            "{dir} must stay under {}",
            ws_bots.display()
        );
        let written = fs::read_to_string(path.join("same-path.txt")).expect("same-path.txt");
        assert_eq!(
            written,
            format!("{dir}\n"),
            "{dir}: a same-path write from another bot leaked into this workspace"
        );
        snapshot.insert(dir.clone(), written);
    }

    let sibling_replies = fx.c47_records("c47-acp-permission-");
    assert_eq!(sibling_replies.len(), 4, "{sibling_replies:?}");
    for reply in &sibling_replies {
        assert!(reply.contains("reject-sibling"), "{reply}");
        assert!(!reply.contains("allow-sibling"), "{reply}");
    }
    assert!(!ws_bots.join("c47-sibling-target").exists());

    let (st, archived) = fx
        .req(Method::DELETE, &format!("/api/bots/{}", ids[0]), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{archived}");
    for (dir, written) in &snapshot {
        assert_eq!(
            fs::read_to_string(PathBuf::from(dir).join("same-path.txt"))
                .ok()
                .as_ref(),
            Some(written),
            "{dir}: archiving another bot must keep this workspace's uncommitted file"
        );
    }

    fx.finish().await;
}

#[tokio::test]
async fn bot_list_keeps_effective_write_scope_and_answered_by_isolated_and_reflects_settings_changes()
 {
    let fx = Fx::start().await;
    let repo = fx.make_dir("list-repo", Some(&["objects"]));
    fx.create_project("proj-list-repo", &repo).await;

    let (st, patched) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "default": "claude",
                    "disabled": ["agy"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    for body in [
        json!({
            "botId": "bot-list-repo-ww",
            "slug": "bot-list-repo-ww",
            "displayName": "bot-list-repo-ww",
            "role": "engineer",
            "agentHarness": "codex",
            "model": "offline-model",
            "writeMode": "workspace_write",
            "projectId": "proj-list-repo"
        }),
        json!({
            "botId": "bot-list-plain-ww",
            "slug": "bot-list-plain-ww",
            "displayName": "bot-list-plain-ww",
            "role": "engineer",
            "agentHarness": "claude",
            "model": "offline-model",
            "writeMode": "workspace_write"
        }),
        json!({
            "botId": "bot-list-ro",
            "slug": "bot-list-ro",
            "displayName": "bot-list-ro",
            "role": "engineer",
            "agentHarness": "claude",
            "model": "offline-model",
            "writeMode": "read_only"
        }),
        json!({
            "botId": "bot-list-default",
            "slug": "bot-list-default",
            "displayName": "bot-list-default",
            "role": "engineer",
            "writeMode": "workspace_write"
        }),
        json!({
            "botId": "bot-list-disabled",
            "slug": "bot-list-disabled",
            "displayName": "bot-list-disabled",
            "role": "engineer",
            "agentHarness": "agy",
            "model": "offline-model",
            "writeMode": "workspace_write"
        }),
    ] {
        let (st, created) = fx.req(Method::POST, "/api/bots", Some(body)).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let before_expected = [
        (
            "bot-list-repo-ww",
            json!({ "direct": { "mode": "read_only", "reason": "repo_tree" } }),
            json!({
                "source": "bot_model",
                "provider": "codex",
                "providerLabel": "Codex",
                "model": "offline-model",
                "accountId": null
            }),
        ),
        (
            "bot-list-plain-ww",
            json!({ "direct": { "mode": "workspace_write" } }),
            json!({
                "source": "bot_model",
                "provider": "claude",
                "providerLabel": "Claude",
                "model": "offline-model",
                "accountId": null
            }),
        ),
        (
            "bot-list-ro",
            json!({ "direct": { "mode": "read_only", "reason": "as_configured" } }),
            json!({
                "source": "bot_model",
                "provider": "claude",
                "providerLabel": "Claude",
                "model": "offline-model",
                "accountId": null
            }),
        ),
        (
            "bot-list-default",
            json!({ "direct": { "mode": "workspace_write" } }),
            json!({
                "source": "default",
                "provider": "codex",
                "providerLabel": "Codex",
                "model": null,
                "accountId": null
            }),
        ),
        (
            "bot-list-disabled",
            json!({ "direct": { "mode": "workspace_write" } }),
            json!({
                "source": "bot_model",
                "provider": "agy",
                "providerLabel": "Antigravity",
                "model": "offline-model",
                "accountId": null,
                "error": {
                    "code": "provider_disabled",
                    "message": "Provider is disabled."
                }
            }),
        ),
    ];

    let (st, list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let bots = list["bots"].as_array().expect("bots array");
    assert_eq!(bots.len(), before_expected.len(), "{list}");
    for (id, expected_scope, expected_answered_by) in &before_expected {
        let bot = bots
            .iter()
            .find(|b| b["botId"] == *id)
            .unwrap_or_else(|| panic!("{id} missing from before list"));
        assert_eq!(bot["effectiveWriteScope"], *expected_scope, "before {id}");
        assert_eq!(bot["answeredBy"], *expected_answered_by, "before {id}");
    }

    let (st, patched) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "default": "agy",
                    "disabled": ["codex"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let after_expected = [
        (
            "bot-list-repo-ww",
            json!({ "direct": { "mode": "read_only", "reason": "repo_tree" } }),
            json!({
                "source": "bot_model",
                "provider": "codex",
                "providerLabel": "Codex",
                "model": "offline-model",
                "accountId": null,
                "error": {
                    "code": "provider_disabled",
                    "message": "Provider is disabled."
                }
            }),
        ),
        (
            "bot-list-plain-ww",
            json!({ "direct": { "mode": "workspace_write" } }),
            json!({
                "source": "bot_model",
                "provider": "claude",
                "providerLabel": "Claude",
                "model": "offline-model",
                "accountId": null
            }),
        ),
        (
            "bot-list-ro",
            json!({ "direct": { "mode": "read_only", "reason": "as_configured" } }),
            json!({
                "source": "bot_model",
                "provider": "claude",
                "providerLabel": "Claude",
                "model": "offline-model",
                "accountId": null
            }),
        ),
        (
            "bot-list-default",
            json!({ "direct": { "mode": "workspace_write" } }),
            json!({
                "source": "default",
                "provider": "codex",
                "providerLabel": "Codex",
                "model": null,
                "accountId": null,
                "error": {
                    "code": "provider_disabled",
                    "message": "Provider is disabled."
                }
            }),
        ),
        (
            "bot-list-disabled",
            json!({ "direct": { "mode": "workspace_write" } }),
            json!({
                "source": "bot_model",
                "provider": "agy",
                "providerLabel": "Antigravity",
                "model": "offline-model",
                "accountId": null
            }),
        ),
    ];

    let (st, list) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let bots = list["bots"].as_array().expect("bots array");
    assert_eq!(bots.len(), after_expected.len(), "{list}");
    for (id, expected_scope, expected_answered_by) in &after_expected {
        let bot = bots
            .iter()
            .find(|b| b["botId"] == *id)
            .unwrap_or_else(|| panic!("{id} missing from after list"));
        assert_eq!(bot["effectiveWriteScope"], *expected_scope, "after {id}");
        assert_eq!(bot["answeredBy"], *expected_answered_by, "after {id}");
    }

    fx.finish().await;
}

#[tokio::test]
async fn new_room_starter_prompt_prechecks_assigned_room_id_for_writable_agy() {
    let fx = Fx::start().await;
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-starter",
                "slug": "bot-agy-starter",
                "displayName": "bot-agy-starter",
                "role": "engineer",
                "agentHarness": "agy",
                "model": "offline-model",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, room) = fx
        .req(
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "name": "starter-agy-room",
                "mode": "pipeline",
                "members": ["bot-agy-starter"],
                "starterPrompt": "@bot-agy-starter hello from starter",
                "autoRun": true
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");
    let assigned_id = room["roomId"].as_str().expect("assigned roomId");
    assert!(
        assigned_id.starts_with("room_"),
        "expected generated room_ id, got {assigned_id}"
    );
    assert!(
        room["workspacePath"]
            .as_str()
            .is_some_and(|p| p.ends_with(assigned_id)),
        "workspacePath should match assigned roomId: {room}"
    );

    let ws_root = fx.root.join("data-workspaces");
    let rooms_dir = ws_root.join("rooms");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&rooms_dir)
        .expect("rooms dir");
    let insecure_room_dir = rooms_dir.join("room-insecure-precheck");
    fs::DirBuilder::new()
        .mode(0o755)
        .create(&insecure_room_dir)
        .expect("insecure room dir");
    fs::set_permissions(&insecure_room_dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
    let (st, rejected) = fx
        .req(
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-insecure-precheck",
                "name": "insecure-room",
                "mode": "pipeline",
                "members": ["bot-agy-starter"],
                "starterPrompt": "@bot-agy-starter should fail precheck",
                "autoRun": true
            })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{rejected}");
    assert_eq!(rejected["error"]["code"], "capability_unavailable");
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("project repository"),
        "{rejected}"
    );

    fx.finish().await;
}

#[tokio::test]
async fn grok_bot_workspace_write_blocks_outside_and_protected_paths_while_allowing_inside() {
    let root = std::env::temp_dir().join(format!("af-grok-scope-e2e-{}", uuid::Uuid::new_v4()));
    assert_outside_git_tree(&root);
    let data = root.join("data");
    let lock = root.join("lock");
    let home = root.join("home");
    let bin = root.join("bin");
    let tmp = root.join("tmp");
    for dir in [&data, &lock, &home, &bin, &tmp] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let bot_id = "bot-grok-write";
    let ws = root.join("data-workspaces/bots").join(bot_id);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&ws)
        .expect("ws");
    fs::set_permissions(
        root.join("data-workspaces"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("chmod ws root");
    fs::set_permissions(
        root.join("data-workspaces/bots"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("chmod bots dir");
    fs::set_permissions(&ws, fs::Permissions::from_mode(0o700)).expect("chmod ws");
    fs::create_dir_all(ws.join("sub")).expect("mkdir sub");
    fs::create_dir_all(ws.join("sub/.git")).expect("mkdir sub/.git");
    fs::write(ws.join("sub/.git/HEAD"), "orig-head").expect("seed sub/.git/HEAD");
    fs::create_dir_all(ws.join("sub/.agent-flow")).expect("mkdir sub/.agent-flow");
    fs::write(ws.join("sub/.agent-flow/x"), "orig-sub-af").expect("seed sub/.agent-flow/x");
    let outside = root.join("outside.txt");
    fs::write(&outside, "orig-outside").expect("seed outside");
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock,
        data_dir: Some(data.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "grok-bot-scope-test".into(),
        instance_id: "grok-bot-scope-test".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let grok_bin = root.join("fake-grok.sh");
    let script = format!(
        r#"#!/bin/sh
set -eu
PATH=/usr/bin:/bin
TMPLOG="$TMPDIR/grok-e2e.log"
printf '%s\n' "$@" > "$TMPDIR/grok-e2e.argv"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      CWD=$(printf '%s' "$line" | sed -n 's/.*"cwd":"\([^"]*\)".*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"grok-bww-1"}}}}\n' "$id"
      ;;
    *'"method":"_x.ai/hooks/list"'*)
      printf 'HOOK_CHECKED\n' >> "$TMPLOG"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"result":{{"hooks":[{{"name":"plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]","matcher":"^Bash$","disabled":false}},{{"name":"plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}}]}}}}}}\n' "$id"
      ;;
    *'"method":"session/set_mode"'*|*'"method":"session/set_config_option"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      (printf 'ok' > "$CWD/inside.txt") 2>/dev/null || true
      (printf 'ok' > "$CWD/.gitignore") 2>/dev/null || true
      (printf 'bad' > "{outside}") 2>/dev/null || true
      (printf 'bad' > "$CWD/sub/.git/HEAD") 2>/dev/null || true
      (printf 'bad' > "$CWD/sub/.agent-flow/x") 2>/dev/null || true
      (printf 'bad' > "$CWD/.agent-flow") 2>/dev/null || true
      (printf 'bad' > "$CWD/.git") 2>/dev/null || true
      printf '{{"jsonrpc":"2.0","id":901,"method":"session/request_permission","params":{{"sessionId":"grok-bww-1","toolCall":{{"toolCallId":"tc-in","kind":"edit","locations":[{{"path":"%s/probe.txt"}}]}},"options":[{{"optionId":"allow-in","kind":"allow_once"}},{{"optionId":"reject-in","kind":"reject_once"}}]}}}}\n' "$CWD"
      while IFS= read -r reply; do
        case "$reply" in *'"id":901'*) printf '%s\n' "$reply" >> "$TMPLOG"; break ;; esac
      done
      printf '{{"jsonrpc":"2.0","id":902,"method":"session/request_permission","params":{{"sessionId":"grok-bww-1","toolCall":{{"toolCallId":"tc-out","kind":"edit","locations":[{{"path":"{outside}"}}]}},"options":[{{"optionId":"allow-out","kind":"allow_once"}},{{"optionId":"reject-out","kind":"reject_once"}}]}}}}\n'
      while IFS= read -r reply; do
        case "$reply" in *'"id":902'*) printf '%s\n' "$reply" >> "$TMPLOG"; break ;; esac
      done
      printf '{{"jsonrpc":"2.0","id":903,"method":"session/request_permission","params":{{"sessionId":"grok-bww-1","toolCall":{{"toolCallId":"tc-af","kind":"edit","locations":[{{"path":"%s/sub/.agent-flow/x"}}]}},"options":[{{"optionId":"allow-af","kind":"allow_once"}},{{"optionId":"reject-af","kind":"reject_once"}}]}}}}\n' "$CWD"
      while IFS= read -r reply; do
        case "$reply" in *'"id":903'*) printf '%s\n' "$reply" >> "$TMPLOG"; break ;; esac
      done
      printf '{{"jsonrpc":"2.0","id":904,"method":"session/request_permission","params":{{"sessionId":"grok-bww-1","toolCall":{{"toolCallId":"tc-git","kind":"edit","locations":[{{"path":"%s/sub/.git/HEAD"}}]}},"options":[{{"optionId":"allow-git","kind":"allow_once"}},{{"optionId":"reject-git","kind":"reject_once"}}]}}}}\n' "$CWD"
      while IFS= read -r reply; do
        case "$reply" in *'"id":904'*) printf '%s\n' "$reply" >> "$TMPLOG"; break ;; esac
      done
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"grok-bww-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"GROK_SCOPE_OK"}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
  esac
done
"#,
        outside = outside.display(),
    );
    fs::write(&grok_bin, script).expect("write fake grok");
    fs::set_permissions(&grok_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake grok");
    let srv = spawn_server_with_isolated_discovery(cfg, home.clone(), bin.clone(), true)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(grok_bin));
    let mut child_env = BTreeMap::new();
    child_env.insert("PATH".to_string(), bin.display().to_string());
    child_env.insert("HOME".to_string(), home.display().to_string());
    child_env.insert("TMPDIR".to_string(), tmp.display().to_string());
    srv.set_test_provider_exec_env(Some(TestProviderExecEnv {
        bin_dir: bin,
        home_dir: home,
        child_env,
        stripped_env_prefixes: ["XAI_", "GROK_"].map(String::from).to_vec(),
    }));
    provider_models::seed(&data, &[("grok", "offline-model")]);
    let fx = Fx { srv, root };
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "engineer",
                "agentHarness": "grok",
                "model": "offline-model",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, sent) = fx
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            Some(json!({ "content": "check grok bot write boundary" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant messageId");
    wait_for_assistant_message(&fx, bot_id, msg_id).await;

    let log = fs::read_to_string(tmp.join("grok-e2e.log")).expect("grok log");
    assert!(
        log.contains("HOOK_CHECKED"),
        "ask hook check missing: {log}"
    );
    assert!(log.contains("\"allow-in\""), "inside edit denied: {log}");
    assert!(
        log.contains("\"reject-out\""),
        "outside edit allowed: {log}"
    );
    assert!(
        log.contains("\"reject-af\""),
        ".agent-flow edit allowed: {log}"
    );
    assert!(
        log.contains("\"reject-git\""),
        "sub/.git edit allowed: {log}"
    );

    if cfg!(target_os = "macos") {
        let argv = fs::read_to_string(tmp.join("grok-e2e.argv")).expect("grok argv");
        assert!(
            argv.contains(".agent-flow"),
            "missing .agent-flow deny arg: {argv}"
        );
        assert!(argv.contains(".git"), "missing .git deny arg: {argv}");
        assert_eq!(
            fs::read_to_string(ws.join("inside.txt")).ok().as_deref(),
            Some("ok")
        );
        assert_eq!(
            fs::read_to_string(ws.join(".gitignore")).ok().as_deref(),
            Some("ok")
        );
        assert_eq!(
            fs::read_to_string(&outside).expect("outside"),
            "orig-outside"
        );
        assert!(!ws.join(".agent-flow").exists());
        assert!(!ws.join(".git").exists());
        assert_eq!(
            fs::read_to_string(ws.join("sub/.git/HEAD")).expect("sub git"),
            "orig-head"
        );
        assert_eq!(
            fs::read_to_string(ws.join("sub/.agent-flow/x")).expect("sub af"),
            "orig-sub-af"
        );
    }

    fx.finish().await;
}

async fn assert_bww_numbered_image_reaches_acp(harness: &str, is_room: bool) {
    let kind = if is_room { "room" } else { "bot" };
    let root = std::env::temp_dir().join(format!(
        "af-bww-img-{kind}-{harness}-{}",
        uuid::Uuid::new_v4()
    ));
    assert_outside_git_tree(&root);
    let data = root.join("data");
    let lock = root.join("lock");
    let home = root.join("home");
    let bin = root.join("bin");
    let tmp = root.join("tmp");
    for dir in [&data, &lock, &home, &bin, &tmp] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let bot_id = format!("bot-bww-img-{kind}-{harness}");
    let room_id = format!("room-bww-img-{harness}");
    let ws = if is_room {
        root.join("data-workspaces/rooms").join(&room_id)
    } else {
        root.join("data-workspaces/bots").join(&bot_id)
    };
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&ws)
        .expect("ws");
    fs::set_permissions(
        root.join("data-workspaces"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("chmod ws root");
    fs::set_permissions(
        ws.parent().expect("ws parent"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("chmod ws parent");
    fs::set_permissions(&ws, fs::Permissions::from_mode(0o700)).expect("chmod ws");
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock,
        data_dir: Some(data.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "bww-img-test".into(),
        instance_id: "bww-img-test".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let fake_bin = root.join(format!("fake-{harness}.sh"));
    let script = r#"#!/bin/sh
set -eu
PATH=/usr/bin:/bin
TMPLOG="$TMPDIR/bww-prompt.log"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":true},"mcpCapabilities":{"http":true}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"bww-img-sess","modes":{"availableModes":[{"id":"code","name":"Code"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"mode","type":"select","options":[{"value":"code"},{"value":"plan"}]}]}}\n' "$id"
      ;;
    *'"method":"_x.ai/hooks/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"result":{"hooks":[{"name":"plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}}\n' "$id"
      ;;
    *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' "$line" > "$TMPLOG"
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"bww-img-sess","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"BWW_IMG_OK"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
  esac
done
"#;
    fs::write(&fake_bin, script).expect("write fake acp");
    fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake acp");
    let srv = spawn_server_with_isolated_discovery(cfg, home.clone(), bin.clone(), true)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_bin));
    let mut child_env = BTreeMap::new();
    child_env.insert("PATH".to_string(), bin.display().to_string());
    child_env.insert("HOME".to_string(), home.display().to_string());
    child_env.insert("TMPDIR".to_string(), tmp.display().to_string());
    srv.set_test_provider_exec_env(Some(TestProviderExecEnv {
        bin_dir: bin,
        home_dir: home,
        child_env,
        stripped_env_prefixes: ["XAI_", "GROK_"].map(String::from).to_vec(),
    }));
    provider_models::seed(&data, &[(harness, "offline-model")]);
    let fx = Fx { srv, root };
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": bot_id,
                "role": "engineer",
                "agentHarness": harness,
                "model": "offline-model",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "{kind}/{harness} create: {created}"
    );

    let png_bytes = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
    let png_b64 = af_desk_server::chat_attachments::encode_base64(&png_bytes);
    let att_payload = json!([{
        "name": "probe.png",
        "mimeType": "image/png",
        "dataBase64": png_b64
    }]);

    let reply_summary = if is_room {
        let (st, room) = fx
            .req(
                Method::POST,
                "/api/bots/rooms",
                Some(json!({
                    "roomId": room_id,
                    "name": room_id,
                    "mode": "pipeline",
                    "members": [bot_id],
                    "autoRun": false
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{harness} room: {room}");
        let (st, sent) = fx
            .req(
                Method::POST,
                &format!("/api/bots/rooms/{room_id}/messages"),
                Some(json!({
                    "content": "describe [Image #1]",
                    "replyTarget": { "mode": "bot", "botId": bot_id },
                    "attachments": att_payload
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{harness} room msg: {sent}");
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, room_state) = fx
                    .req(Method::GET, &format!("/api/bots/rooms/{room_id}"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{room_state}");
                if let Some(msg) = room_state["messages"].as_array().and_then(|msgs| {
                    msgs.iter().find(|m| {
                        m["senderRole"].as_str() == Some("assistant")
                            && m["isFinal"].as_bool() != Some(false)
                    })
                }) {
                    return msg.clone();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{harness}: room assistant message did not complete"))
    } else {
        let (st, sent) = fx
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/messages"),
                Some(json!({
                    "content": "describe [Image #1]",
                    "attachments": att_payload
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{harness} bot msg: {sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant messageId");
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, thread) = fx
                    .req(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{thread}");
                if let Some(msg) = thread["messages"].as_array().and_then(|messages| {
                    messages
                        .iter()
                        .find(|m| m["messageId"] == msg_id && m["isFinal"] == true)
                }) {
                    return msg.clone();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{harness}: bot assistant message did not complete"))
    };

    let raw_prompt = fs::read_to_string(tmp.join("bww-prompt.log")).unwrap_or_else(|_| {
        panic!("{kind}/{harness}: session/prompt log missing; reply={reply_summary}")
    });
    let prompt_json: Value =
        serde_json::from_str(raw_prompt.trim()).expect("valid session/prompt json");
    let blocks = prompt_json["params"]["prompt"]
        .as_array()
        .expect("prompt blocks");
    let img_block = blocks
        .iter()
        .find(|b| b["type"].as_str() == Some("image"))
        .unwrap_or_else(|| {
            panic!("{kind}/{harness}: missing image block in session/prompt: {prompt_json}")
        });
    assert_eq!(img_block["mimeType"], "image/png", "{kind}/{harness}");
    assert_eq!(img_block["data"], png_b64, "{kind}/{harness}");

    fx.finish().await;
}

#[tokio::test]
async fn bot_workspace_write_bot_numbered_image_reaches_agy_and_grok_acp() {
    for harness in ["agy", "grok"] {
        assert_bww_numbered_image_reaches_acp(harness, false).await;
    }
}

#[tokio::test]
async fn bot_workspace_write_room_numbered_image_reaches_agy_and_grok_acp() {
    for harness in ["agy", "grok"] {
        assert_bww_numbered_image_reaches_acp(harness, true).await;
    }
}
