use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use af_desk_db::write_sessions::SessionPolicyMetaPatch;
use af_desk_server::providers::{SupportedProvider, read_only_supported};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{DerivedHarness, TEST_TOKEN, init_git_repo};

const CLI_THAT_ANSWERS_WITH_ITS_PERMISSION: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
PATH=/usr/bin:/bin
name=$(basename "$0")
case "${1:-}" in
  --version|-v|version)
    case "$name" in
      claude) echo "2.1.353 (Claude Code)" ;;
      codex) echo "codex-cli 0.179.0" ;;
      *) echo "1.5.23" ;;
    esac
    exit 0
    ;;
  --help|help)
    echo "--permission-mode <mode> acceptEdits, auto, bypassPermissions, default, dontAsk, plan --sandbox"
    exit 0
    ;;
  auth|login) echo '{"loggedIn":true,"authMethod":"claude.ai"}'; exit 0 ;;
  models|mcp|update|features|debug) exit 0 ;;
esac
permission=""
previous=""
for arg in "$@"; do
  case "$previous" in
    --permission-mode|--permission-prompt-tool|--tools) permission="$permission $previous=$arg" ;;
    -c)
      case "$arg" in
        sandbox_mode=*|approval_policy=*) permission="$permission $arg" ;;
      esac
      ;;
  esac
  case "$arg" in
    --sandbox|read-only|workspace-write|--dangerously-*) permission="$permission $arg" ;;
  esac
  previous="$arg"
done
permission=$(printf '%s' "$permission" | tr -d '"\\')
if [ "${1:-}" = "acp" ]; then
  mode=default
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"acp-1","modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*)
        mode=$(printf '%s' "$line" | sed -n 's/.*"modeId":"\([a-z]*\)".*/\1/p')
        printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-1","update":{"sessionUpdate":"current_mode_update","currentModeId":"%s"}}}\n' "$mode"
        ;;
      *'"method":"session/prompt"'*)
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"permission: mode=%s%s"}}}}\n' "$mode" "$permission"
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
        ;;
      *)
        [ -z "$id" ] || printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
if [ "$name" = "codex" ]; then
  printf '{"type":"thread.started","thread_id":"thread-1"}\n'
  printf '{"type":"item.completed","item":{"id":"item-1","type":"agent_message","text":"permission:%s"}}\n' "$permission"
  printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\n'
  exit 0
fi
printf '{"type":"result","subtype":"success","result":"permission:%s","session_id":"session-1"}\n' "$permission"
"#;

impl DerivedHarness {
    fn install_cli_that_answers_with_its_permission(&self, provider: SupportedProvider) {
        let cli = self.bin_dir.join(provider.descriptor().binary_name);
        fs::write(&cli, CLI_THAT_ANSWERS_WITH_ITS_PERMISSION).expect("write fake cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
    }

    async fn pair_phone(&self) -> String {
        let (status, issued) = self
            .call(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let (status, exchanged) = self
            .call_as(
                "",
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": issued["code"],
                    "env": issued["environmentId"],
                    "deviceId": "read-only-chats-phone",
                    "deviceName": "Phone",
                    "platform": "ios",
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("phone token")
            .to_string()
    }

    async fn start_chat(&self, project_id: &str, provider: &str, autonomy: &str) -> String {
        let (status, created) = self
            .call(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "role": "agent",
                    "provider": provider,
                    "autonomy": autonomy,
                    "cwd": self.repo_dir,
                    "text": "Look at the code",
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{provider}: {created}");
        let chat = session_id(&created);
        self.last_answer(&chat).await;
        chat
    }

    async fn open_from(&self, source: &str, action: &str, body: Value) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            &format!("/api/sessions/{source}/{action}"),
            Some(body),
        )
        .await
    }

    async fn patch_chat(&self, token: &str, chat: &str, patch: Value) -> (StatusCode, Value) {
        self.call_as(
            token,
            Method::PATCH,
            &format!("/api/sessions/{chat}"),
            Some(patch),
        )
        .await
    }

    async fn ask(&self, token: &str, chat: &str) -> String {
        let (status, sent) = self
            .call_as(
                token,
                Method::POST,
                &format!("/api/sessions/{chat}/messages"),
                Some(json!({ "text": "Look again" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{sent}");
        self.last_answer(chat).await
    }

    async fn last_answer(&self, chat: &str) -> String {
        let db = self.server().state().db.clone().expect("server db");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let saved = db.load_derived_source_snapshot(chat).expect("read chat");
            let turn = saved.last_turn;
            let status = turn.as_ref().map(|turn| turn.status.as_str());
            if status == Some("completed") {
                return saved
                    .root_items
                    .iter()
                    .rev()
                    .find(|item| item["kind"] == "assistant_message")
                    .and_then(|item| item["text"].as_str())
                    .expect("the chat answered")
                    .to_string();
            }
            assert!(
                !matches!(status, Some("failed" | "interrupted")),
                "{chat}: {turn:?}"
            );
            assert!(tokio::time::Instant::now() < deadline, "{chat} is stuck");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn saved(&self, chat: &str) -> (String, Option<String>) {
        let db = self.server().state().db.clone().expect("server db");
        let saved = db.get_session(chat).expect("read chat");
        (saved.autonomy, saved.title)
    }

    fn save_permission(&self, chat: &str, autonomy: &str) {
        let db = self.server().state().db.clone().expect("server db");
        let owner = SessionPolicyMetaPatch {
            elevation_grant: Some("owner".to_string()),
            blackbox: None,
        };
        let (saved, _) = db
            .update_session_with_policy_meta(chat, &json!({ "autonomy": autonomy }), Some(&owner))
            .expect("save permission");
        assert_eq!(saved.autonomy, autonomy);
    }
}

fn session_id(created: &Value) -> String {
    created["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

#[tokio::test]
async fn review_and_side_chats_answer_read_only_whatever_permission_is_saved() {
    let harness = DerivedHarness::start("read-only-chats").await;
    for provider in SupportedProvider::ALL {
        harness.install_cli_that_answers_with_its_permission(provider);
    }
    init_git_repo(&harness.repo_dir);
    let (status, settings) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "agyReadOnlySandbox": true } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let (status, project) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "read-only-chats", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"].as_str().expect("project id");
    let phone = harness.pair_phone().await;

    for provider in SupportedProvider::ALL {
        let is_read_only_supported = read_only_supported(Some(&harness.data_dir), provider);
        let provider = provider.id();
        let source = harness.start_chat(project_id, provider, "auto").await;
        if !is_read_only_supported {
            for (action, body) in [
                ("side-chat", json!({ "question": "What is this?" })),
                ("review", json!({ "provider": provider })),
            ] {
                let (status, refused) = harness.open_from(&source, action, body).await;
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
                assert_eq!(refused["error"]["code"], "capability_unavailable");
            }
            continue;
        }

        let normal = harness.start_chat(project_id, provider, "read_only").await;
        let read_only = harness.ask(TEST_TOKEN, &normal).await;
        let mut full = String::new();
        for level in ["auto", "full"] {
            let (status, patched) = harness
                .patch_chat(TEST_TOKEN, &normal, json!({ "autonomy": level }))
                .await;
            assert_eq!(status, StatusCode::OK, "{patched}");
            full = harness.ask(TEST_TOKEN, &normal).await;
            assert_ne!(
                full, read_only,
                "{provider}: a normal chat must follow {level}"
            );
        }
        let (status, inherited) = harness.open_from(&normal, "fork", json!({})).await;
        assert_eq!(status, StatusCode::CREATED, "{provider}: {inherited}");
        assert_eq!(inherited["session"]["autonomy"], "full", "{provider}");

        for (action, body) in [
            ("side-chat", json!({ "question": "What is this?" })),
            ("review", json!({ "provider": provider })),
        ] {
            let (status, opened) = harness.open_from(&source, action, body).await;
            assert!(status.is_success(), "{provider} {action}: {opened}");
            let chat = session_id(&opened);
            harness.last_answer(&chat).await;
            assert_eq!(
                harness.ask(TEST_TOKEN, &chat).await,
                read_only,
                "{provider} {action}"
            );
            for token in [TEST_TOKEN, phone.as_str()] {
                for level in ["supervised", "auto", "full"] {
                    let (status, refused) = harness
                        .patch_chat(
                            token,
                            &chat,
                            json!({ "autonomy": level, "title": "Raised" }),
                        )
                        .await;
                    assert_eq!(
                        status,
                        StatusCode::CONFLICT,
                        "{provider} {action}: {refused}"
                    );
                    assert_eq!(refused["error"]["code"], "session_read_only");
                }
                let (saved_permission, saved_title) = harness.saved(&chat);
                assert_eq!(saved_permission, "read_only");
                assert_ne!(saved_title.as_deref(), Some("Raised"));
                let (status, renamed) = harness
                    .patch_chat(
                        token,
                        &chat,
                        json!({ "autonomy": "read_only", "title": "Notes" }),
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "{provider} {action}: {renamed}");
                assert_eq!(renamed["autonomy"], "read_only");
                assert_eq!(renamed["title"], "Notes");
                let (status, renamed) = harness
                    .patch_chat(token, &chat, json!({ "title": "Only the title" }))
                    .await;
                assert_eq!(status, StatusCode::OK, "{provider} {action}: {renamed}");
                assert_eq!(renamed["autonomy"], "read_only");
                assert_eq!(renamed["title"], "Only the title");
            }
            for level in ["supervised", "full"] {
                harness.save_permission(&chat, level);
                for (person, token) in [("owner", TEST_TOKEN), ("phone", phone.as_str())] {
                    assert_eq!(
                        harness.ask(token, &chat).await,
                        read_only,
                        "{provider} {action} saved as {level}, asked by {person}"
                    );
                }
            }
            let (status, inherited) = harness.open_from(&chat, "fork", json!({})).await;
            assert_eq!(status, StatusCode::CREATED, "{provider}: {inherited}");
            assert_eq!(
                inherited["session"]["autonomy"], "read_only",
                "{provider}: a chat forked from {action} saved as full"
            );
            for level in ["full", "auto", "supervised"] {
                let (status, refused) = harness
                    .patch_chat(TEST_TOKEN, &chat, json!({ "autonomy": level }))
                    .await;
                assert_eq!(status, StatusCode::CONFLICT, "{provider}: {refused}");
                assert_eq!(refused["error"]["code"], "session_read_only");
                assert_eq!(harness.saved(&chat).0, "full");
            }
            let (status, renamed) = harness
                .patch_chat(TEST_TOKEN, &chat, json!({ "title": "Saved as full" }))
                .await;
            assert_eq!(status, StatusCode::OK, "{provider}: {renamed}");
            assert_eq!(renamed["title"], "Saved as full");
            assert_eq!(harness.saved(&chat).0, "full");
            let (status, lowered) = harness
                .patch_chat(TEST_TOKEN, &chat, json!({ "autonomy": "read_only" }))
                .await;
            assert_eq!(status, StatusCode::OK, "{provider}: {lowered}");
            assert_eq!(lowered["autonomy"], "read_only");
            let (status, forked) = harness
                .open_from(&chat, "fork", json!({ "autonomy": "full" }))
                .await;
            assert_eq!(status, StatusCode::CREATED, "{provider} {action}: {forked}");
            assert_eq!(
                harness.ask(TEST_TOKEN, &session_id(&forked)).await,
                full,
                "{provider}: a chat forked from {action} must follow full"
            );
        }
    }
    harness.shutdown().await;
}
