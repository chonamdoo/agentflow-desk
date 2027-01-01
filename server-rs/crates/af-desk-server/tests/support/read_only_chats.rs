use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::write_sessions::SessionPolicyMetaPatch;
use af_desk_server::providers::{SupportedProvider, read_only_supported};
use futures_util::future::join_all;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::{DerivedHarness, TEST_TOKEN, init_git_repo};

const CLI_THAT_ANSWERS_WITH_ITS_PERMISSION: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
PATH=/usr/bin:/bin
name=${0##*/}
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
__ASK_TO_RUN__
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
case "$permission" in
  *'"'*|*\\*) permission=$(printf '%s' "$permission" | tr -d '"\\') ;;
esac
if [ "${1:-}" = "acp" ] || [ "${1:-}" = "--no-memory" ]; then
  mode=default
  while IFS= read -r line; do
    id=""
    case "$line" in
      '{"jsonrpc":"2.0","id":'*,*)
        i=${line#'{"jsonrpc":"2.0","id":'}
        i=${i%%,*}
        case "$i" in
          ''|*[!0-9]*) ;;
          *) id="$i" ;;
        esac
        ;;
    esac
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
        ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"result":{"hooks":[{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/resume"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"acp-1","modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*)
        mode=""
        case "$line" in
          *'"modeId":"'*)
            m=${line#*'"modeId":"'}
            m=${m%%'"'*}
            case "$m" in
              *[!a-z]*) ;;
              *) mode="$m" ;;
            esac
            ;;
        esac
        printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-1","update":{"sessionUpdate":"current_mode_update","currentModeId":"%s"}}}\n' "$mode"
        ;;
      *'"method":"session/prompt"'*)
        if [ "$1" = "--no-memory" ]; then
          ask_to_run
          permission="$permission $answer"
        fi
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
    async fn start_with_permission_answers(label: &str) -> (Self, String, String) {
        let harness = Self::start(label).await;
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
                Some(json!({ "name": label, "path": harness.repo_dir })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        let project_id = project["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        let phone = harness.pair_phone().await;
        (harness, project_id, phone)
    }

    async fn fork_as(&self, token: &str, source: &str, body: Value) -> (String, String) {
        let label = format!("{source} {body}");
        let (status, forked) = self
            .call_as(
                token,
                Method::POST,
                &format!("/api/sessions/{source}/fork"),
                Some(body),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{label}: {forked}");
        let fork = session_id(&forked);
        let saved = self.saved(&fork).0;
        assert_eq!(forked["session"]["autonomy"], saved, "{label}");
        (fork, saved)
    }

    fn install_cli_that_answers_with_its_permission(&self, provider: SupportedProvider) {
        let cli = self.bin_dir.join(provider.descriptor().binary_name);
        let ask = include_str!("../fixtures/fake_acp_asks_to_run.sh");
        let script = CLI_THAT_ANSWERS_WITH_ITS_PERMISSION
            .replace("__ASK_TO_RUN__", &ask.replace("__SESSION__", "acp-1"));
        fs::write(&cli, script).expect("write fake cli");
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

    async fn create_repo_project(&self, name: &str) -> (PathBuf, String) {
        let repo_dir = self.root.join("repos").join(name);
        init_git_repo(&repo_dir);
        let (status, project) = self
            .call(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": repo_dir })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        let project_id = project["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        (repo_dir, project_id)
    }

    async fn start_chat(&self, project_id: &str, provider: &str, autonomy: &str) -> String {
        self.start_chat_in(project_id, &self.repo_dir, provider, autonomy)
            .await
    }

    async fn start_chat_in(
        &self,
        project_id: &str,
        cwd: &Path,
        provider: &str,
        autonomy: &str,
    ) -> String {
        self.start_chat_as_in(TEST_TOKEN, project_id, cwd, provider, autonomy)
            .await
    }

    async fn start_chat_as(
        &self,
        token: &str,
        project_id: &str,
        provider: &str,
        autonomy: &str,
    ) -> String {
        self.start_chat_as_in(token, project_id, &self.repo_dir, provider, autonomy)
            .await
    }

    async fn start_chat_as_in(
        &self,
        token: &str,
        project_id: &str,
        cwd: &Path,
        provider: &str,
        autonomy: &str,
    ) -> String {
        let (status, created) = self
            .call_as(
                token,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "role": "agent",
                    "provider": provider,
                    "autonomy": autonomy,
                    "cwd": cwd,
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
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn saved(&self, chat: &str) -> (String, Option<String>) {
        let db = self.server().state().db.clone().expect("server db");
        let saved = db.get_session(chat).expect("read chat");
        (saved.autonomy, saved.title)
    }

    fn saved_permission(&self, chat: &str) -> (String, Value) {
        let db = self.server().state().db.clone().expect("server db");
        let saved = db.get_session(chat).expect("read chat");
        let meta = saved.start_meta.expect("start meta");
        (saved.autonomy, meta["elevationGrant"].clone())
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
    let (harness, _project_id, phone) =
        DerivedHarness::start_with_permission_answers("read-only-chats").await;
    let setup_sem = Arc::new(Semaphore::new(6));

    let prepared = join_all(SupportedProvider::ALL.into_iter().map(|provider| {
        let harness = &harness;
        let setup_sem = Arc::clone(&setup_sem);
        async move {
            let _permit = setup_sem.acquire().await.expect("semaphore");
            let is_read_only_supported = read_only_supported(Some(&harness.data_dir), provider);
            let provider = provider.id();
            let (repo_dir, project_id) = harness.create_repo_project(provider).await;
            let source = harness
                .start_chat_in(&project_id, &repo_dir, provider, "auto")
                .await;
            if !is_read_only_supported {
                for (action, body) in [
                    ("side-chat", json!({ "question": "What is this?" })),
                    ("review", json!({ "provider": provider })),
                ] {
                    let (status, refused) = harness.open_from(&source, action, body).await;
                    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
                    assert_eq!(refused["error"]["code"], "capability_unavailable");
                }
                return Vec::new();
            }

            let normal = harness
                .start_chat_in(&project_id, &repo_dir, provider, "read_only")
                .await;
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

            let read_only = Arc::new(read_only);
            let full = Arc::new(full);
            let source = Arc::new(source);
            vec![
                (
                    provider,
                    Arc::clone(&source),
                    "side-chat",
                    json!({ "question": "What is this?" }),
                    Arc::clone(&read_only),
                    Arc::clone(&full),
                ),
                (
                    provider,
                    source,
                    "review",
                    json!({ "provider": provider }),
                    read_only,
                    full,
                ),
            ]
        }
    }))
    .await;

    let tasks: Vec<_> = prepared.into_iter().flatten().collect();
    let sem = Arc::new(Semaphore::new(6));
    join_all(
        tasks
            .into_iter()
            .map(|(provider, source, action, body, read_only, full)| {
                let harness = &harness;
                let phone = &phone;
                let sem = Arc::clone(&sem);
                async move {
                    let _permit = sem.acquire().await.expect("semaphore");
                    let (status, opened) = harness.open_from(&source, action, body).await;
                    assert!(status.is_success(), "{provider} {action}: {opened}");
                    let chat = session_id(&opened);
                    harness.last_answer(&chat).await;
                    assert_eq!(
                        harness.ask(TEST_TOKEN, &chat).await,
                        *read_only,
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
                                *read_only,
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
                        *full,
                        "{provider}: a chat forked from {action} must follow full"
                    );
                }
            }),
    )
    .await;
    harness.shutdown().await;
}

#[tokio::test]
async fn a_fork_with_an_unknown_permission_follows_the_chat_it_came_from() {
    let (harness, _project_id, phone) =
        DerivedHarness::start_with_permission_answers("fork-permission").await;
    let setup_sem = Arc::new(Semaphore::new(6));

    let prepared = join_all(SupportedProvider::ALL.into_iter().map(|provider| {
        let harness = &harness;
        let phone = &phone;
        let setup_sem = Arc::clone(&setup_sem);
        async move {
            let _permit = setup_sem.acquire().await.expect("semaphore");
            let is_read_only_supported = read_only_supported(Some(&harness.data_dir), provider);
            let provider = provider.id();
            let mut sources = Vec::new();
            let (full_repo, full_project) = harness
                .create_repo_project(&format!("{provider}-full"))
                .await;
            let origin = harness
                .start_chat_in(&full_project, &full_repo, provider, "full")
                .await;
            sources.push((origin.clone(), "full", false));
            let untouched = if is_read_only_supported {
                let (ro_repo, ro_project) = harness
                    .create_repo_project(&format!("{provider}-read-only"))
                    .await;
                let (side_repo, side_project) = harness
                    .create_repo_project(&format!("{provider}-side-chat"))
                    .await;
                let chat = harness
                    .start_chat_in(&ro_project, &ro_repo, provider, "read_only")
                    .await;
                sources.push((chat, "read_only", false));
                let read_only = harness
                    .start_chat_in(&ro_project, &ro_repo, provider, "read_only")
                    .await;
                let side_origin = harness
                    .start_chat_in(&side_project, &side_repo, provider, "full")
                    .await;
                let full_answer = harness.ask(TEST_TOKEN, &side_origin).await;
                let owner_read_only = harness.ask(TEST_TOKEN, &read_only).await;
                let phone_read_only = harness.ask(phone.as_str(), &read_only).await;
                for (source_chat, action, body) in [
                    (
                        &side_origin,
                        "side-chat",
                        json!({ "question": "What is this?" }),
                    ),
                    (&origin, "review", json!({ "provider": provider })),
                ] {
                    let (status, opened) = harness.open_from(source_chat, action, body).await;
                    assert!(status.is_success(), "{provider} {action}: {opened}");
                    let chat = session_id(&opened);
                    harness.last_answer(&chat).await;
                    harness.save_permission(&chat, "full");
                    sources.push((chat, "read_only", true));
                }
                Some(Arc::new((owner_read_only, phone_read_only, full_answer)))
            } else {
                None
            };
            sources
                .into_iter()
                .map(|(source, inherited, is_read_only_chat)| {
                    (
                        provider,
                        source,
                        inherited,
                        is_read_only_chat,
                        untouched.clone(),
                    )
                })
                .collect::<Vec<_>>()
        }
    }))
    .await;

    let jobs: Vec<_> = prepared.into_iter().flatten().collect();
    let sem = Arc::new(Semaphore::new(6));
    join_all(jobs.into_iter().map(
        |(provider, source, inherited, is_read_only_chat, untouched)| {
            let harness = &harness;
            let phone = &phone;
            let sem = Arc::clone(&sem);
            async move {
                let _permit = sem.acquire().await.expect("semaphore");
                for (person, token) in [("owner", TEST_TOKEN), ("phone", phone.as_str())] {
                    let label = format!("{provider} {inherited} {is_read_only_chat} {person}");
                    let (omitted, saved) = harness.fork_as(token, &source, json!({})).await;
                    assert_eq!(saved, inherited, "{label}");
                    let inherited_answer = harness.ask(token, &omitted).await;
                    for unknown in [json!("not-a-level"), json!(7)] {
                        let (fork, saved) = harness
                            .fork_as(token, &source, json!({ "autonomy": unknown }))
                            .await;
                        assert_eq!(saved, inherited, "{label} {unknown}");
                        assert_eq!(
                            harness.ask(token, &fork).await,
                            inherited_answer,
                            "{label} {unknown}"
                        );
                    }

                    let (auto, saved) = harness
                        .fork_as(token, &source, json!({ "autonomy": "auto" }))
                        .await;
                    assert_eq!(saved, "auto", "{label}");
                    let auto_answer = harness.ask(token, &auto).await;
                    if inherited == "read_only" {
                        assert_eq!(
                            auto_answer == inherited_answer,
                            person == "phone",
                            "{label}: only the owner may fork above a read-only chat"
                        );
                    }
                    let (alias, saved) = harness
                        .fork_as(token, &source, json!({ "autonomy": "workspace_auto" }))
                        .await;
                    assert_eq!(saved, "auto", "{label} workspace_auto");
                    assert_eq!(
                        harness.ask(token, &alias).await,
                        auto_answer,
                        "{label} workspace_auto"
                    );

                    if is_read_only_chat {
                        for unread in [json!("not-a-level"), json!(7)] {
                            let (status, patched) = harness
                                .patch_chat(token, &source, json!({ "autonomy": unread }))
                                .await;
                            assert_eq!(status, StatusCode::OK, "{label} {unread}: {patched}");
                            assert_eq!(harness.saved(&source).0, "full", "{label} {unread}");
                        }
                        let (status, refused) = harness
                            .patch_chat(token, &source, json!({ "autonomy": "workspace_auto" }))
                            .await;
                        assert_eq!(status, StatusCode::CONFLICT, "{label}: {refused}");
                        assert_eq!(refused["error"]["code"], "session_read_only");
                        assert_eq!(harness.saved(&source).0, "full", "{label}");
                        let (owner_read_only, phone_read_only, full_answer) =
                            untouched.as_deref().expect("a read-only chat");
                        let read_only_answer = if person == "owner" {
                            owner_read_only
                        } else {
                            phone_read_only
                        };
                        assert_ne!(read_only_answer, full_answer, "{label}");
                        assert_eq!(
                            harness.ask(token, &source).await,
                            *read_only_answer,
                            "{label}: the chat itself stays read-only"
                        );
                    }
                }
            }
        },
    ))
    .await;
    harness.shutdown().await;
}

#[tokio::test]
async fn only_a_permission_that_can_be_read_changes_a_chat() {
    let (harness, project_id, phone) =
        DerivedHarness::start_with_permission_answers("patch-permission").await;
    let db = harness.server().state().db.clone().expect("server db");
    for role in ["bot", "session"] {
        db.issue_mcp_token(&format!("patch-permission-{role}"), role, "someone", None)
            .expect("issue token");
    }

    let sem = Arc::new(Semaphore::new(6));
    join_all(
        SupportedProvider::ALL
            .map(SupportedProvider::id)
            .into_iter()
            .map(|provider| {
                let harness = &harness;
                let project_id = &project_id;
                let phone = &phone;
                let sem = Arc::clone(&sem);
                async move {
                    let _permit = sem.acquire().await.expect("semaphore");
                    let full_chat = harness.start_chat(project_id, provider, "full").await;
                    let full = harness.ask(TEST_TOKEN, &full_chat).await;
                    let auto_chat = harness.start_chat(project_id, provider, "auto").await;
                    let auto = harness.ask(TEST_TOKEN, &auto_chat).await;

                    let approved = harness.saved_permission(&full_chat);
                    for unread in [json!("not-a-level"), json!(""), json!(null), json!(7)] {
                        let (status, patched) = harness
                            .patch_chat(phone, &full_chat, json!({ "autonomy": unread }))
                            .await;
                        assert_eq!(status, StatusCode::OK, "{provider} {unread}: {patched}");
                        assert_eq!(
                            harness.saved_permission(&full_chat),
                            approved,
                            "{provider} {unread}"
                        );
                    }
                    assert_eq!(
                        harness.ask(TEST_TOKEN, &full_chat).await,
                        full,
                        "{provider}: a phone cannot narrow a chat with a value nobody can read"
                    );

                    let chat = harness
                        .start_chat_as(phone, project_id, provider, "full")
                        .await;
                    let from_phone = ("full".to_string(), json!("mobile_standard"));
                    assert_eq!(harness.saved_permission(&chat), from_phone, "{provider}");
                    let narrowed = harness.ask(TEST_TOKEN, &chat).await;
                    assert_ne!(narrowed, full, "{provider}: a phone cannot approve full");

                    for unread in [json!("not-a-level"), json!(""), json!(null), json!(7)] {
                        let (status, patched) = harness
                            .patch_chat(
                                TEST_TOKEN,
                                &chat,
                                json!({ "autonomy": unread, "title": "Notes" }),
                            )
                            .await;
                        assert_eq!(status, StatusCode::OK, "{provider} {unread}: {patched}");
                        assert_eq!(patched["title"], "Notes", "{provider} {unread}");
                        assert_eq!(
                            harness.saved_permission(&chat),
                            from_phone,
                            "{provider} {unread}"
                        );
                        assert_eq!(
                            harness.ask(TEST_TOKEN, &chat).await,
                            narrowed,
                            "{provider} {unread}"
                        );
                    }

                    let (status, patched) = harness
                        .patch_chat(phone, &chat, json!({ "autonomy": "full" }))
                        .await;
                    assert_eq!(status, StatusCode::OK, "{provider}: {patched}");
                    for role in ["bot", "session"] {
                        let (status, refused) = harness
                            .patch_chat(
                                &format!("patch-permission-{role}"),
                                &chat,
                                json!({ "autonomy": "full" }),
                            )
                            .await;
                        assert_eq!(
                            status,
                            StatusCode::UNAUTHORIZED,
                            "{provider} {role}: {refused}"
                        );
                    }
                    assert_eq!(harness.saved_permission(&chat), from_phone, "{provider}");
                    assert_eq!(
                        harness.ask(TEST_TOKEN, &chat).await,
                        narrowed,
                        "{provider}: neither a phone nor a bot widens the chat"
                    );

                    for (written, saved, answer) in
                        [("workspace_auto", "auto", &auto), ("full", "full", &full)]
                    {
                        let (status, patched) = harness
                            .patch_chat(TEST_TOKEN, &chat, json!({ "autonomy": written }))
                            .await;
                        assert_eq!(status, StatusCode::OK, "{provider} {written}: {patched}");
                        assert_eq!(patched["autonomy"], saved, "{provider} {written}");
                        assert_eq!(
                            harness.saved_permission(&chat),
                            (saved.to_string(), json!("owner")),
                            "{provider} {written}"
                        );
                        assert_eq!(
                            &harness.ask(TEST_TOKEN, &chat).await,
                            answer,
                            "{provider} {written}"
                        );
                    }
                }
            }),
    )
    .await;
    harness.shutdown().await;
}
