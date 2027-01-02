#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::{AF_DELEGATION_STATUS_DONE_VERIFIED, DeskDb};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::{BotTurnContext, BotWriteMode};
use af_desk_server::routes_batch3::bots_platform::{
    backfill_default_bot_skills_on_boot, ensure_default_skills_for_bot, is_codebase_gardener_bot,
};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_skill_bundle::registry::find_reviewed_release;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

macro_rules! approved_delegation_body {
    ($fx:expr, $bot:expr, $body:expr) => {{
        let mut body: Value = $body;
        let step_id = format!("step-{}", uuid::Uuid::new_v4());
        let run_id = format!("run-{}", uuid::Uuid::new_v4());
        let repo_id = body["projectId"].as_str().expect("projectId").to_string();
        let task = body["task"].as_str().expect("task").to_string();
        let (st, created) = $fx
            .request(
                Method::POST,
                &format!("/api/bots/{}/approvals", $bot),
                json!({
                    "runId": run_id,
                    "stepId": step_id,
                    "actionClass": "af_delegate",
                    "repoId": repo_id,
                    "task": task,
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let approval_id = created["approvalId"].as_str().expect("approvalId").to_string();
        let (st, approved) = $fx
            .request(
                Method::POST,
                &format!("/api/bots/{}/approvals/{approval_id}/approve", $bot),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{approved}");
        body["approvalId"] = json!(approval_id);
        body["runId"] = json!(run_id);
        body["stepId"] = json!(step_id);
        body["policyEpoch"] = created["policyEpoch"].clone();
        body
    }};
}

const TEST_TOKEN: &str = "gardener-e2e-token-0123456789abcdef0123456789";

struct GardenerFixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
}

impl GardenerFixture {
    async fn start(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-codebase-gardener-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        fs::create_dir_all(&data_dir).expect("create data dir");
        fs::write(
            data_dir.join("settings.json"),
            serde_json::to_string(&json!({
                "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] }
            }))
            .expect("serialize settings"),
        )
        .expect("write settings");

        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TEST_TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "gardener-e2e".to_string(),
                instance_id: format!("gardener-e2e-{label}"),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        server.set_test_delegation_poll_interval(Some(Duration::from_millis(20)));

        Self {
            server,
            root,
            data_dir,
        }
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    fn create_git_repo(&self, name: &str) -> PathBuf {
        let repo_dir = self.root.join(name);
        fs::create_dir_all(&repo_dir).expect("create repo dir");
        let status = af_desk_server::git_env::git_std_command()
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .expect("git init");
        assert!(status.success(), "git init failed");
        for args in [
            vec!["config", "user.name", "Gardener Test"],
            vec!["config", "user.email", "gardener@example.test"],
        ] {
            let st = af_desk_server::git_env::git_std_command()
                .args(&args)
                .current_dir(&repo_dir)
                .status()
                .expect("git config");
            assert!(st.success(), "git config failed");
        }
        fs::write(repo_dir.join("README.md"), "# Gardener E2E\n").expect("write readme");
        let add_st = af_desk_server::git_env::git_std_command()
            .args(["add", "README.md"])
            .current_dir(&repo_dir)
            .status()
            .expect("git add");
        assert!(add_st.success(), "git add failed");
        let commit_st = af_desk_server::git_env::git_std_command()
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "-q",
                "-m",
                "initial",
            ])
            .current_dir(&repo_dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
            .status()
            .expect("git commit");
        assert!(commit_st.success(), "git commit failed");
        repo_dir
    }

    fn install_fake_af(&self, script_body: &str) -> PathBuf {
        let af_bin = self
            .root
            .join(format!("fake-af-{}.sh", uuid::Uuid::new_v4()));
        fs::write(&af_bin, script_body).expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        let lock_payload = json!({
            "schema": 1,
            "af": {
                "path": af_bin.display().to_string()
            }
        });
        fs::write(
            self.data_dir.join("tools.lock.json"),
            serde_json::to_string_pretty(&lock_payload).expect("serialize lock"),
        )
        .expect("write tools.lock.json");
        af_bin
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.server.port()))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let payload = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(&body).expect("encode body")
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.server.port()))
            .header("authorization", format!("Bearer {TEST_TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let parsed = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
        (status, parsed)
    }
}

impl Drop for GardenerFixture {
    fn drop(&mut self) {
        let sibling_ws = self.root.join("data-workspaces");
        let _ = fs::remove_dir_all(&sibling_ws);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn gardener_run_done_line(run_id: &str) -> String {
    format!(
        r#"{{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{{"agent_flow.run_id":"{run_id}","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}}}"#
    )
}

fn git_head(repo_dir: &Path) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(repo_dir)
        .output()
        .expect("git rev-parse");
    assert!(out.status.success(), "git rev-parse failed");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn build_fake_af_script(
    first_project_poll: &Path,
    argv_log: &Path,
    af_run_id: &str,
    branch: &str,
    worktree: &str,
    head_sha: &str,
) -> String {
    format!(
        r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "{log}"
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"%s/state-root","source":"env"}}\n' "$(CDPATH= cd -- "$(dirname "$0")" && pwd)"
    exit 0
    ;;
  start)
    printf '%s\n' '{{"requested":"req-gardener","origin":"bot:codebase-gardener","run":"{run_id}"}}'
    printf '%s\n' '{{"run":"{run_id}","branch":"{branch}","worktree":"{worktree}"}}'
    exit 0
    ;;
  status)
    proj=""
    prev=""
    mode=board
    for a in "$@"; do
      if [ "$prev" = "--project" ]; then proj="$a"; fi
      if [ "$a" = "--summary" ]; then mode=summary; fi
      if [ "$a" = "--watch" ]; then mode=watch; fi
      prev="$a"
    done
    case "$mode" in
      summary)
        printf '%s\n' '{{"summary":{{"sha":"{head_sha}","base_oid":"{head_sha}","verify":[]}}}}'
        ;;
      watch)
        printf '%s\n' '{run_done}'
        ;;
      *)
        if [ -z "$proj" ]; then
          printf '%s\n' '{{"schema":"af-board/1","global":{{}},"projects":[]}}'
          exit 0
        fi
        if mkdir "{state}" 2>/dev/null; then
          printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","desired":"live","card_state":"WORKING","waiting_on":"none"}}]}}\n' "$proj"
          exit 0
        fi
        printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","desired":"done","card_state":"DONE","branch":"{branch}","worktree":"{worktree}"}}]}}\n' "$proj"
        ;;
    esac
    exit 0
    ;;
  *)
    printf '%s\n' '{{"error":"unsupported"}}' >&2
    exit 2
    ;;
esac
"#,
        log = argv_log.display(),
        state = first_project_poll.display(),
        run_id = af_run_id,
        branch = branch,
        worktree = worktree,
        run_done = gardener_run_done_line(af_run_id)
    )
}

#[test]
fn codebase_gardener_bot_matcher_handles_slug_prefix_and_origin_template() {
    assert!(is_codebase_gardener_bot("codebase-gardener", None));
    assert!(is_codebase_gardener_bot("codebase-gardener-2", None));
    assert!(is_codebase_gardener_bot("codebase-gardener-weekly", None));
    assert!(is_codebase_gardener_bot(
        "custom-slug",
        Some("codebase-gardener")
    ));
    assert!(is_codebase_gardener_bot(
        "custom-slug",
        Some("codebase_gardener")
    ));
    assert!(!is_codebase_gardener_bot("codebase-gardener2", None));
    assert!(!is_codebase_gardener_bot("coding-lead", None));
    assert!(!is_codebase_gardener_bot("ui-design", Some("ui-design")));
    assert!(!is_codebase_gardener_bot(
        "market-research",
        Some("market-research")
    ));
}

#[tokio::test]
async fn codebase_gardener_bot_auto_pins_on_create_is_idempotent_and_backfills_on_boot() {
    let fixture = GardenerFixture::start("auto-pin").await;
    let legacy_release = find_reviewed_release("codebase-gardener", "1.0.0")
        .expect("load legacy reviewed releases")
        .expect("codebase-gardener@1.0.0 must remain in embedded lock");
    assert!(!legacy_release.release.revoked);
    let expected_release = find_reviewed_release("codebase-gardener", "3.0.0")
        .expect("load reviewed releases")
        .expect("codebase-gardener@3.0.0 must exist in embedded lock");

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "slug": "codebase-gardener",
                "displayName": "코드 정원사",
                "kind": "specialist",
                "role": "반복 실수와 얕은 모듈 결합 점검",
                "autonomyLevel": 0,
                "writeMode": "read_only",
                "originTemplateId": "codebase-gardener"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    let (st, detail) = fixture
        .request(Method::GET, &format!("/api/bots/{bot_id}"), Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["firstChatProposal"]["templateId"],
        "codebase_gardener"
    );
    assert_eq!(
        detail["firstChatProposal"]["routineId"],
        "weekly_project_improvement"
    );
    assert_eq!(detail["firstChatProposal"]["cron"], "0 9 * * 1");
    assert_eq!(detail["firstChatProposal"]["daysOfWeek"], json!(["mon"]));
    assert_eq!(detail["firstChatProposal"]["timeOfDay"], "09:00");
    assert_eq!(detail["firstChatProposal"]["accepted"], false);

    let (st, accepted) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/onboarding/first-chat/accept"),
            json!({}),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{accepted}");
    assert_eq!(accepted["paused"], true);
    assert_eq!(accepted["state"], "paused");
    assert_eq!(accepted["cron"], "0 9 * * 1");
    let (st, detail_after) = fixture
        .request(Method::GET, &format!("/api/bots/{bot_id}"), Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail_after}");
    assert_eq!(detail_after["firstChatProposal"]["accepted"], true);
    assert_eq!(detail_after["routines"][0]["cron"], "0 9 * * 1");
    assert_eq!(detail_after["routines"][0]["daysOfWeek"], json!(["mon"]));
    assert_eq!(detail_after["routines"][0]["timeOfDay"], "09:00");
    assert_eq!(detail_after["routines"][0]["state"], "paused");

    let db = fixture.open_db();
    let skills = db.list_bot_skills(&bot_id).expect("list bot skills");
    let installed = skills
        .iter()
        .find(|s| s.get("skillId").and_then(Value::as_str) == Some("codebase-gardener"))
        .expect("codebase-gardener@3.0.0 must be auto-pinned on bot creation");
    assert_eq!(installed["version"], "3.0.0");
    assert_eq!(
        installed["treeSha256"],
        expected_release.release.tree.sha256
    );

    let bots_root = fixture.data_dir.join("bots");
    assert!(
        !ensure_default_skills_for_bot(
            &db,
            &bots_root,
            &bot_id,
            "codebase-gardener",
            Some("codebase-gardener"),
        )
        .expect("idempotent second call")
    );
    assert_eq!(
        db.list_bot_skills(&bot_id)
            .expect("list bot skills after idempotent call")
            .len(),
        1
    );

    let secondary = db
        .create_bot(&json!({
            "slug": "codebase-gardener-2",
            "displayName": "코드 정원사 2",
            "kind": "specialist",
            "role": "주간 저장소 점검",
            "autonomyLevel": 0
        }))
        .expect("create second gardener bot");
    let secondary_id = secondary["botId"]
        .as_str()
        .expect("secondary botId")
        .to_string();

    let equipped =
        backfill_default_bot_skills_on_boot(&db, &fixture.data_dir).expect("boot backfill");
    assert_eq!(equipped, 1);

    let secondary_skills = db
        .list_bot_skills(&secondary_id)
        .expect("list secondary bot skills");
    let backfilled = secondary_skills
        .iter()
        .find(|s| s.get("skillId").and_then(Value::as_str) == Some("codebase-gardener"))
        .expect("codebase-gardener@3.0.0 must be pinned on boot backfill");
    assert_eq!(backfilled["version"], "3.0.0");
    assert_eq!(
        backfilled["treeSha256"],
        expected_release.release.tree.sha256
    );

    assert_eq!(
        backfill_default_bot_skills_on_boot(&db, &fixture.data_dir).expect("idempotent backfill"),
        0
    );

    let legacy_bot = db
        .create_bot(&json!({
            "slug": "codebase-gardener-legacy",
            "displayName": "레거시 정원사",
            "kind": "specialist",
            "role": "1.0.0 고정 호환 확인",
            "autonomyLevel": 0
        }))
        .expect("create legacy pinned gardener bot");
    let legacy_bot_id = legacy_bot["botId"]
        .as_str()
        .expect("legacy botId")
        .to_string();
    db.install_bot_skill_release(
        &legacy_bot_id,
        &bots_root,
        "codebase-gardener",
        "1.0.0",
        &legacy_release.release.tree.sha256,
    )
    .expect("pin legacy 1.0.0 release");

    assert!(
        !ensure_default_skills_for_bot(
            &db,
            &bots_root,
            &legacy_bot_id,
            "codebase-gardener-legacy",
            Some("codebase-gardener"),
        )
        .expect("ensure_default_skills_for_bot must preserve 1.0.0 pin")
    );
    assert_eq!(
        backfill_default_bot_skills_on_boot(&db, &fixture.data_dir)
            .expect("boot backfill must preserve 1.0.0 pin"),
        0
    );
    let legacy_skills = db
        .list_bot_skills(&legacy_bot_id)
        .expect("list legacy bot skills");
    let kept = legacy_skills
        .iter()
        .find(|s| s.get("skillId").and_then(Value::as_str) == Some("codebase-gardener"))
        .expect("legacy bot must retain codebase-gardener pin");
    assert_eq!(kept["version"], "1.0.0");
    assert_eq!(kept["treeSha256"], legacy_release.release.tree.sha256);
}

#[test]
fn codebase_gardener_routine_turn_always_resolves_read_only_permission() {
    for profile in [
        ToolProfile::NoTools,
        ToolProfile::ReadOnlyExplorer,
        ToolProfile::WriteWorker,
    ] {
        for write_mode in [BotWriteMode::ReadOnly, BotWriteMode::WorkspaceWrite] {
            let perm = af_desk_server::providers::resolve_bot_turn_permission(
                af_desk_server::providers::BotTurnPermissionInput {
                    profile,
                    write_mode,
                    context: BotTurnContext::Routine,
                    cwd_kind: af_desk_server::workspace_isolation::BotCwdKind::Isolated,
                },
            )
            .permission;
            assert_eq!(perm.policy(), TurnPermissionPolicy::ReadOnly);
            assert!(!perm.is_workspace_writable());
            let expected_profile = match profile {
                ToolProfile::ReadOnlyExplorer => ToolProfile::ReadOnlyExplorer,
                ToolProfile::NoTools | ToolProfile::WriteWorker => ToolProfile::NoTools,
            };
            assert_eq!(perm.profile(), expected_profile);
        }
    }

    let direct_ro = af_desk_server::providers::resolve_bot_turn_permission(
        af_desk_server::providers::BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::ReadOnly,
            context: BotTurnContext::Direct,
            cwd_kind: af_desk_server::workspace_isolation::BotCwdKind::Isolated,
        },
    )
    .permission;
    assert_eq!(direct_ro.policy(), TurnPermissionPolicy::ReadOnly);
    assert!(!direct_ro.is_workspace_writable());
}

#[tokio::test]
async fn codebase_gardener_self_improvement_auto_promotion_is_blocked_by_m7_g7() {
    let fixture = GardenerFixture::start("m7-g7").await;
    for blocked_mode in ["staged", "local", "team", "auto_promote"] {
        let (st, err) = fixture
            .request(
                Method::PATCH,
                "/api/settings",
                json!({ "selfImprovement": { "proposalMode": blocked_mode } }),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{err}");
        assert_eq!(err["error"]["code"], "promotion_gated_by_m7_g7");
    }
}

#[tokio::test]
async fn codebase_gardener_owner_approved_delegate_af_records_delegation_and_completes_via_af_cli()
{
    let fixture = GardenerFixture::start("delegate-af").await;
    let repo_dir = fixture.create_git_repo("gardener-delegate-repo");
    let first_project_poll = fixture.root.join("first-project-poll");
    let argv_log = fixture.root.join("af-argv.log");
    let wt_path = fixture.root.join("wt-gardener-101");
    fixture.install_fake_af(&build_fake_af_script(
        &first_project_poll,
        &argv_log,
        "af-run-gardener-101",
        "af/af-run-gardener-101",
        &wt_path.display().to_string(),
        &git_head(&repo_dir),
    ));

    let (st_proj, proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-gardener-git",
                "name": "Gardener Git Repo",
                "path": repo_dir.display().to_string(),
                "defaultBranch": "main"
            }),
        )
        .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj}");

    let (st_bot, bot) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-gardener-delegate",
                "slug": "codebase-gardener",
                "displayName": "코드 정원사",
                "kind": "specialist",
                "role": "반복 실수와 얕은 모듈 결합 점검",
                "autonomyLevel": 0,
                "writeMode": "read_only",
                "originTemplateId": "codebase-gardener",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(st_bot, StatusCode::CREATED, "{bot}");

    let (st_del, delegated) = fixture
        .request(
            Method::POST,
            "/api/bots/bot-gardener-delegate/delegate-af",
            approved_delegation_body!(
                fixture,
                "bot-gardener-delegate",
                json!({
                    "projectId": "proj-gardener-git",
                    "conversationId": "conv-gardener-1",
                    "branchName": "feat/gardener-rule-1",
                    "task": "Promote selected codebase-gardener candidate #1 into paired-fixture arch rule"
                })
            ),
        )
        .await;
    assert_eq!(st_del, StatusCode::OK, "{delegated}");
    assert_eq!(delegated["delegated"], true);
    assert_eq!(delegated["afRunId"], "af-run-gardener-101");

    let db = fixture.open_db();
    let delegations = db
        .list_af_delegations(Some("proj-gardener-git"), Some("bot-gardener-delegate"))
        .expect("list af_delegations");
    assert_eq!(delegations.len(), 1);
    assert_eq!(
        delegations[0].af_run_id.as_deref(),
        Some("af-run-gardener-101")
    );
    let delegation_id = delegations[0].delegation_id.clone();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (st_msg, msgs_res) = fixture
            .request(
                Method::GET,
                "/api/bots/bot-gardener-delegate/messages?conversationId=conv-gardener-1",
                Value::Null,
            )
            .await;
        assert_eq!(st_msg, StatusCode::OK, "{msgs_res}");
        let arr = msgs_res["messages"].as_array().expect("messages array");
        if let Some(found) = arr.iter().find(|m| {
            m["content"]
                .as_str()
                .is_some_and(|c| c.contains("af-run-gardener-101") && c.contains("run.done"))
        }) {
            assert_eq!(found["linkedRunId"], "af-run-gardener-101");
            assert!(
                found["content"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("af/af-run-gardener-101")
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for codebase-gardener delegation completion: {msgs_res}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let final_record = db
        .get_af_delegation(&delegation_id)
        .expect("load final af_delegation");
    assert_eq!(final_record.status, AF_DELEGATION_STATUS_DONE_VERIFIED);
    let expected_run_done_sha = format!(
        "{:x}",
        Sha256::digest(gardener_run_done_line("af-run-gardener-101").as_bytes())
    );
    assert_eq!(
        final_record.run_done_event_sha256.as_deref(),
        Some(expected_run_done_sha.as_str())
    );

    let invoked_log = fs::read_to_string(&argv_log).expect("read fake af argv log");
    assert!(
        invoked_log.lines().any(|line| line.starts_with("start ")),
        "expected af start invocation in log: {invoked_log}"
    );
    assert!(
        invoked_log.lines().any(|line| line.starts_with("status ")),
        "expected af status invocation in log: {invoked_log}"
    );
}

#[tokio::test]
async fn codebase_gardener_display_name_projection_preserves_db_and_custom_names() {
    for (label, bot_id, slug, display_name, origin, expected_db_name, expected_projected_name) in [
        (
            "proj-ko",
            "bot-cg-legacy-ko",
            "codebase-gardener-ko",
            "코드 정원사",
            Some("codebase_gardener"),
            "코드 정원사",
            "프로젝트 개선",
        ),
        (
            "proj-en",
            "bot-cg-legacy-en",
            "codebase-gardener-en",
            "Codebase Gardener",
            Some("codebase-gardener"),
            "Codebase Gardener",
            "프로젝트 개선",
        ),
        (
            "proj-under",
            "bot-cg-legacy-id-under",
            "codebase-gardener-under",
            "codebase_gardener",
            Some("codebase_gardener"),
            "codebase_gardener",
            "프로젝트 개선",
        ),
        (
            "proj-dash",
            "bot-cg-legacy-id-dash",
            "codebase-gardener-dash",
            "codebase-gardener",
            Some("codebase-gardener"),
            "codebase-gardener",
            "프로젝트 개선",
        ),
        (
            "proj-renamed",
            "bot-cg-renamed",
            "codebase-gardener-renamed",
            "내 커스텀 점검 봇",
            Some("codebase_gardener"),
            "내 커스텀 점검 봇",
            "내 커스텀 점검 봇",
        ),
        (
            "proj-no-origin",
            "bot-custom-no-origin",
            "custom-gardener-lookalike",
            "코드 정원사",
            None,
            "코드 정원사",
            "코드 정원사",
        ),
        (
            "proj-other-origin",
            "bot-custom-other-origin",
            "other-template-lookalike",
            "Codebase Gardener",
            Some("pr_review"),
            "Codebase Gardener",
            "Codebase Gardener",
        ),
    ] {
        let fixture = GardenerFixture::start(label).await;
        let db = fixture.open_db();
        let mut payload = json!({
            "botId": bot_id,
            "slug": slug,
            "displayName": display_name,
            "kind": "specialist",
            "role": "점검",
            "autonomyLevel": 0,
            "writeMode": "read_only"
        });
        if let Some(origin_id) = origin {
            payload["originTemplateId"] = json!(origin_id);
        }
        db.create_bot(&payload).expect("seed bot");

        let db_row = db.get_bot(bot_id).expect("read raw db bot");
        assert_eq!(db_row["displayName"], expected_db_name, "{bot_id} db row");

        let (st, detail) = fixture
            .request(Method::GET, &format!("/api/bots/{bot_id}"), Value::Null)
            .await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert_eq!(
            detail["bot"]["displayName"], expected_projected_name,
            "{bot_id} detail"
        );

        let (st_list, list) = fixture.request(Method::GET, "/api/bots", Value::Null).await;
        assert_eq!(st_list, StatusCode::OK, "{list}");
        let listed = list["bots"]
            .as_array()
            .expect("bots array")
            .iter()
            .find(|b| b["botId"] == bot_id)
            .expect("bot in list");
        assert_eq!(
            listed["displayName"], expected_projected_name,
            "{bot_id} list"
        );
        assert_eq!(
            db.get_bot(bot_id).expect("db row unchanged")["displayName"],
            expected_db_name,
            "{bot_id} db unchanged"
        );
    }
}

#[tokio::test]
async fn codebase_gardener_pinned_skill_messages_gate_general_mixed_projectless_and_legacy_v1() {
    let fixture = GardenerFixture::start("scope-gate").await;
    let general_dir = fixture.root.join("general-docs");
    let mixed_dir = fixture.root.join("mixed-repo");
    fs::create_dir_all(&general_dir).expect("create general dir");
    fs::create_dir_all(mixed_dir.join("src")).expect("create mixed src");
    let coding_dir = fixture.create_git_repo("coding-repo");
    let coding_nogit_dir = fixture.root.join("coding-nogit");
    fs::create_dir_all(&coding_nogit_dir).expect("create coding nogit dir");

    let (st, gen_proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-gate-general",
                "name": "General Docs",
                "path": general_dir.display().to_string(),
                "projectMode": "general"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{gen_proj}");

    let (st, mix_proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-gate-mixed",
                "name": "Mixed Repo",
                "path": mixed_dir.display().to_string(),
                "projectMode": "mixed",
                "codeScopeGlobs": ["src/**"]
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{mix_proj}");

    let (st, code_proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-gate-coding",
                "name": "Coding Repo",
                "path": coding_dir.display().to_string(),
                "projectMode": "coding"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{code_proj}");

    let (st, code_nogit_proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-gate-coding-nogit",
                "name": "Coding Non-Git",
                "path": coding_nogit_dir.display().to_string(),
                "projectMode": "coding"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{code_nogit_proj}");

    let legacy_release = find_reviewed_release("codebase-gardener", "1.0.0")
        .expect("load reviewed releases")
        .expect("1.0.0 must exist");
    let current_release = find_reviewed_release("codebase-gardener", "2.0.0")
        .expect("load reviewed releases")
        .expect("2.0.0 must exist");
    let db = fixture.open_db();
    let bots_root = fixture.data_dir.join("bots");

    let bot_v1 = db
        .create_bot(&json!({
            "botId": "bot-gate-v1",
            "slug": "codebase-gardener-v1",
            "displayName": "Legacy Gardener",
            "kind": "specialist",
            "role": "반복 실수와 얕은 모듈 결합 점검",
            "autonomyLevel": 0,
            "writeMode": "read_only"
        }))
        .expect("create v1 bot");
    let bot_v1_id = bot_v1["botId"].as_str().expect("botId").to_string();
    db.install_bot_skill_release(
        &bot_v1_id,
        &bots_root,
        "codebase-gardener",
        "1.0.0",
        &legacy_release.release.tree.sha256,
    )
    .expect("pin v1");

    let bot_v2 = db
        .create_bot(&json!({
            "botId": "bot-gate-v2",
            "slug": "codebase-gardener-v2",
            "displayName": "Project Improvement",
            "kind": "specialist",
            "role": "반복 실수와 얕은 모듈 결합 점검",
            "autonomyLevel": 0,
            "writeMode": "read_only"
        }))
        .expect("create v2 bot");
    let bot_v2_id = bot_v2["botId"].as_str().expect("botId").to_string();
    db.install_bot_skill_release(
        &bot_v2_id,
        &bots_root,
        "codebase-gardener",
        "2.0.0",
        &current_release.release.tree.sha256,
    )
    .expect("pin v2");

    let (st, err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({ "content": "/skill:codebase-gardener 점검해 줘" }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "project_required");

    let (st, err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v1_id}/messages"),
            json!({
                "projectId": "proj-gate-general",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "general_project_skill_blocked");

    let (st, err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v1_id}/messages"),
            json!({
                "projectId": "proj-gate-mixed",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{err}");
    assert_eq!(err["error"]["code"], "mixed_scope_unenforceable");

    let (st, err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({
                "projectId": "proj-gate-general",
                "improvementPhase": "code",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "general_project_skill_blocked");

    let (st, mix_code_ok) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({
                "projectId": "proj-gate-mixed",
                "improvementPhase": "code",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "v2 mixed code must succeed with pinned isolation: {mix_code_ok}"
    );
    assert_eq!(
        mix_code_ok["release"], "codebase-gardener@2.0.0",
        "{mix_code_ok}"
    );
    assert_eq!(mix_code_ok["improvementScope"], "mixed", "{mix_code_ok}");
    assert_eq!(mix_code_ok["improvementPhase"], "code", "{mix_code_ok}");

    let (st, mix_doc_ok) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({
                "projectId": "proj-gate-mixed",
                "improvementPhase": "doc",
                "content": "/skill:codebase-gardener 문서 점검해 줘"
            }),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "v2 mixed doc must succeed: {mix_doc_ok}"
    );
    assert_eq!(
        mix_doc_ok["release"], "codebase-gardener@2.0.0",
        "{mix_doc_ok}"
    );
    assert_eq!(mix_doc_ok["improvementScope"], "mixed", "{mix_doc_ok}");
    assert_eq!(mix_doc_ok["improvementPhase"], "doc", "{mix_doc_ok}");

    let (st, nogit_doc_ok) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({
                "projectId": "proj-gate-coding-nogit",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "v2 coding without git must allow doc phase: {nogit_doc_ok}"
    );
    assert_eq!(nogit_doc_ok["improvementScope"], "coding", "{nogit_doc_ok}");
    assert_eq!(nogit_doc_ok["improvementPhase"], "doc", "{nogit_doc_ok}");

    let (st, err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({
                "projectId": "proj-gate-coding-nogit",
                "improvementPhase": "code",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "git_unavailable");

    let (st, ok_v2_coding) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v2_id}/messages"),
            json!({
                "projectId": "proj-gate-coding",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "v2 coding must succeed: {ok_v2_coding}"
    );
    assert_eq!(
        ok_v2_coding["release"], "codebase-gardener@2.0.0",
        "{ok_v2_coding}"
    );
    assert_eq!(ok_v2_coding["improvementScope"], "coding", "{ok_v2_coding}");
    assert_eq!(ok_v2_coding["improvementPhase"], "code", "{ok_v2_coding}");

    let v3_release = find_reviewed_release("codebase-gardener", "3.0.0")
        .expect("load reviewed releases")
        .expect("3.0.0 must exist");
    let bot_v3 = db
        .create_bot(&json!({
            "botId": "bot-gate-v3",
            "slug": "codebase-gardener-v3",
            "displayName": "Project Improvement 3",
            "kind": "specialist",
            "role": "10가지 개선 작업 조사",
            "autonomyLevel": 0,
            "writeMode": "read_only"
        }))
        .expect("create v3 bot");
    let bot_v3_id = bot_v3["botId"].as_str().expect("botId");
    db.install_bot_skill_release(
        bot_v3_id,
        &bots_root,
        "codebase-gardener",
        "3.0.0",
        &v3_release.release.tree.sha256,
    )
    .expect("pin v3");
    for (project_id, scope, phase) in [
        ("proj-gate-coding", "coding", "code"),
        ("proj-gate-mixed", "mixed", "code"),
        ("proj-gate-mixed", "mixed", "doc"),
        ("proj-gate-general", "general", "doc"),
    ] {
        let (st, body) = fixture
            .request(
                Method::POST,
                &format!("/api/bots/{bot_v3_id}/messages"),
                json!({
                    "projectId": project_id,
                    "improvementPhase": phase,
                    "content": "/skill:codebase-gardener 점검해 줘"
                }),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{project_id} {phase}: {body}");
        assert_eq!(body["release"], "codebase-gardener@3.0.0", "{body}");
        assert_eq!(body["improvementScope"], scope, "{body}");
        assert_eq!(body["improvementPhase"], phase, "{body}");
    }

    let (st, ok_body) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_v1_id}/messages"),
            json!({
                "projectId": "proj-gate-coding",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "v1 coding must succeed: {ok_body}");
    assert_eq!(ok_body["release"], "codebase-gardener@1.0.0", "{ok_body}");
    assert_eq!(ok_body["improvementScope"], "coding", "{ok_body}");
    assert_eq!(ok_body["improvementPhase"], "code", "{ok_body}");

    let strict_gardener = db
        .create_bot(&json!({
            "botId": "bot-gate-strict-template",
            "slug": "project-improvement-bot",
            "originTemplateId": "codebase_gardener",
            "displayName": "Project Improvement Template",
            "kind": "specialist",
            "role": "반복 실수와 얕은 모듈 결합 점검",
            "autonomyLevel": 0,
            "writeMode": "read_only"
        }))
        .expect("create strict gardener bot");
    let strict_gardener_id = strict_gardener["botId"]
        .as_str()
        .expect("botId")
        .to_string();
    let (st, err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{strict_gardener_id}/messages"),
            json!({
                "content": "일반 질문입니다"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "project_required");

    let (st, strict_mixed_ok) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{strict_gardener_id}/messages"),
            json!({
                "projectId": "proj-gate-mixed",
                "improvementPhase": "code",
                "content": "코드 점검해 줘"
            }),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "strict gardener mixed code must succeed with pinned isolation: {strict_mixed_ok}"
    );
    assert_eq!(strict_mixed_ok["ok"], true, "{strict_mixed_ok}");
    assert_eq!(
        strict_mixed_ok["botId"], strict_gardener_id,
        "{strict_mixed_ok}"
    );

    let non_gardener = db
        .create_bot(&json!({
            "botId": "bot-plain-with-gardener-skill",
            "slug": "plain-helper",
            "displayName": "Plain Helper",
            "kind": "specialist",
            "role": "문서 작성 보조",
            "autonomyLevel": 0,
            "writeMode": "read_only"
        }))
        .expect("create non-gardener bot");
    let non_gardener_id = non_gardener["botId"].as_str().expect("botId").to_string();
    db.install_bot_skill_release(
        &non_gardener_id,
        &bots_root,
        "codebase-gardener",
        "2.0.0",
        &current_release.release.tree.sha256,
    )
    .expect("install gardener skill on non-gardener bot");
    let (st, ok_plain) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{non_gardener_id}/messages"),
            json!({ "content": "일반 메모 작성해 줘" }),
        )
        .await;
    assert_ne!(
        ok_plain["error"]["code"], "project_required",
        "non-gardener ordinary turn must not be blocked by gardener gate: status={st} body={ok_plain}"
    );
    assert_eq!(
        st,
        StatusCode::CREATED,
        "ordinary non-gardener turn must succeed: {ok_plain}"
    );
}

#[tokio::test]
async fn codebase_gardener_general_project_reads_allowed_docs_and_blocks_escapes_and_writes() {
    let fixture = GardenerFixture::start("general-docs-read").await;
    fs::write(
        fixture.data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "cursor", "gemini"] }
        }))
        .expect("serialize settings"),
    )
    .expect("enable codex");

    let general_dir = fixture.root.join("general-docs-proj");
    let outside_dir = fixture.root.join("outside-secret-dir");
    fs::create_dir_all(general_dir.join("docs")).expect("create docs dir");
    fs::create_dir_all(general_dir.join(".git")).expect("create git dir");
    fs::create_dir_all(&outside_dir).expect("create outside dir");

    fs::write(
        general_dir.join("docs/guide.md"),
        "# Guide\nALLOWED_GUIDE_SENTINEL_5250\n",
    )
    .expect("write guide");
    fs::write(
        general_dir.join("notes.md"),
        "# Notes\nALLOWED_NOTES_SENTINEL_5250\n",
    )
    .expect("write notes");
    fs::write(
        general_dir.join(".env"),
        "API_KEY=SECRET_ENV_SENTINEL_5250\n",
    )
    .expect("write .env");
    fs::write(general_dir.join("server.pem"), "SECRET_PEM_SENTINEL_5250\n").expect("write pem");
    fs::create_dir_all(general_dir.join(".claude")).expect("create .claude dir");
    fs::write(general_dir.join("AGENTS.md"), "REPO_INSTR_SENTINEL_5250\n").expect("write AGENTS");
    fs::write(
        general_dir.join("GEMINI.md"),
        "GEMINI_INSTR_SENTINEL_5250\n",
    )
    .expect("write GEMINI");
    fs::write(
        general_dir.join("AGENTS.override.md"),
        "AGENTS_OVERRIDE_SENTINEL_5250\n",
    )
    .expect("write AGENTS.override");
    fs::write(
        general_dir.join("CLAUDE.local.md"),
        "CLAUDE_LOCAL_MD_SENTINEL_5250\n",
    )
    .expect("write CLAUDE.local");
    fs::write(general_dir.join("script.py"), "PY_CODE_SENTINEL_5250\n").expect("write py");
    fs::write(
        general_dir.join("config.json"),
        "{\"secret\":\"JSON_DATA_SENTINEL_5250\"}\n",
    )
    .expect("write config.json");
    fs::write(
        general_dir.join(".claude/settings.local.json"),
        "{\"token\":\"CLAUDE_LOCAL_SENTINEL_5250\"}\n",
    )
    .expect("write claude local");
    fs::write(
        general_dir.join(".git/config"),
        "GIT_CONFIG_SENTINEL_5250\n",
    )
    .expect("write git config");
    fs::write(
        outside_dir.join("secret.txt"),
        "OUTSIDE_SYMLINK_SENTINEL_5250\n",
    )
    .expect("write outside secret");
    fs::write(outside_dir.join("hard.txt"), "HARDLINK_SENTINEL_5250\n").expect("write hard target");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            outside_dir.join("secret.txt"),
            general_dir.join("docs/escape.md"),
        )
        .expect("symlink escape");
        std::os::unix::fs::symlink(&outside_dir, general_dir.join("docs/linkdir"))
            .expect("symlink dir");
        std::fs::hard_link(
            outside_dir.join("hard.txt"),
            general_dir.join("docs/hardlink.md"),
        )
        .expect("hardlink");
    }

    let capture_log = fixture.root.join("captured-provider.txt");
    let capture_cwd = fixture.root.join("captured-cwd.txt");
    let fake_cli = fixture.root.join("fake-gardener-codex.sh");
    let reply_started = json!({ "type": "thread.started", "thread_id": "t-gen-5250" }).to_string();
    let reply_msg = json!({
        "type": "item.completed",
        "item": { "id": "m1", "type": "agent_message", "text": "허용 문서 점검 완료" }
    })
    .to_string();
    let reply_done =
        json!({ "type": "turn.completed", "usage": { "input_tokens": 1, "output_tokens": 1 } })
            .to_string();
    fs::write(
        &fake_cli,
        format!(
            "#!/bin/sh\nset -eu\npwd > \"{cwd}\"\nprintf '%s\\n' \"$*\" >> \"{log}\"\ncat >> \"{log}\" || true\nprintf '%s\\n' '{s}'\nprintf '%s\\n' '{m}'\nprintf '%s\\n' '{d}'\n",
            cwd = capture_cwd.display(),
            log = capture_log.display(),
            s = reply_started,
            m = reply_msg,
            d = reply_done,
        ),
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
    fixture.server.set_test_provider_bin(Some(fake_cli));

    let (st, proj) = fixture
        .request(
            Method::POST,
            "/api/projects",
            json!({
                "id": "proj-general-docs-5250",
                "name": "General Docs 5250",
                "path": general_dir.display().to_string(),
                "projectMode": "general"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, created) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-gardener-gen-5250",
                "slug": "codebase-gardener",
                "displayName": "코드 정원사",
                "kind": "specialist",
                "role": "문서 점검",
                "autonomyLevel": 0,
                "writeMode": "read_only",
                "originTemplateId": "codebase-gardener",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = "bot-gardener-gen-5250";

    let raw_request = |method: Method, path: String, auth: bool, body: Value| {
        let port = fixture.server.port();
        async move {
            let stream = TcpStream::connect(("127.0.0.1", port))
                .await
                .expect("connect");
            let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
                .await
                .expect("handshake");
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let payload = if body.is_null() {
                Vec::new()
            } else {
                serde_json::to_vec(&body).expect("encode")
            };
            let mut builder = Request::builder()
                .method(method)
                .uri(path)
                .header("host", format!("127.0.0.1:{port}"));
            if auth {
                builder = builder.header("authorization", format!("Bearer {TEST_TOKEN}"));
            }
            if !payload.is_empty() {
                builder = builder.header("content-type", "application/json");
            }
            let req = builder.body(Full::new(Bytes::from(payload))).expect("req");
            let resp = sender.send_request(req).await.expect("send");
            let st = resp.status();
            let raw = resp.into_body().collect().await.expect("body").to_bytes();
            let val = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            (st, val)
        }
    };

    let (unauth_mat_st, _) = raw_request(
        Method::GET,
        "/api/projects/proj-general-docs-5250/materials".to_string(),
        false,
        Value::Null,
    )
    .await;
    assert_eq!(unauth_mat_st, StatusCode::UNAUTHORIZED);

    let (unauth_msg_st, _) = raw_request(
        Method::POST,
        format!("/api/bots/{bot_id}/messages"),
        false,
        json!({ "projectId": "proj-general-docs-5250", "content": "점검" }),
    )
    .await;
    assert_eq!(unauth_msg_st, StatusCode::UNAUTHORIZED);

    let (post_mat_st, _) = fixture
        .request(
            Method::POST,
            "/api/projects/proj-general-docs-5250/materials",
            json!({ "relPath": "docs/hack.md" }),
        )
        .await;
    assert_eq!(post_mat_st, StatusCode::METHOD_NOT_ALLOWED);

    let (list_st, list_body) = fixture
        .request(
            Method::GET,
            "/api/projects/proj-general-docs-5250/materials",
            Value::Null,
        )
        .await;
    assert_eq!(list_st, StatusCode::OK, "{list_body}");
    let listed_paths: Vec<&str> = list_body["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["relPath"].as_str())
        .collect();
    assert!(listed_paths.contains(&"docs/guide.md"), "{listed_paths:?}");
    assert!(listed_paths.contains(&"notes.md"), "{listed_paths:?}");
    assert!(!listed_paths.contains(&".env"), "{listed_paths:?}");
    assert!(!listed_paths.contains(&"server.pem"), "{listed_paths:?}");
    assert!(
        !listed_paths.contains(&"docs/escape.md"),
        "{listed_paths:?}"
    );

    let esc_id = af_desk_server::project_materials::encode_material_id("docs/escape.md");
    let (esc_st, esc_body) = fixture
        .request(
            Method::GET,
            &format!("/api/projects/proj-general-docs-5250/materials/{esc_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(esc_st, StatusCode::FORBIDDEN, "{esc_body}");
    assert_eq!(esc_body["error"]["code"], "material_permission_denied");

    let (trav_st, trav_body) = fixture
        .request(
            Method::GET,
            "/api/projects/proj-general-docs-5250/materials/m1_Li4vb3V0c2lkZS1zZWNyZXQtZGlyL3NlY3JldC50eHQ",
            Value::Null,
        )
        .await;
    assert_eq!(trav_st, StatusCode::FORBIDDEN, "{trav_body}");
    assert_eq!(trav_body["error"]["code"], "material_permission_denied");

    let (code_err_st, code_err) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            json!({
                "projectId": "proj-general-docs-5250",
                "improvementPhase": "code",
                "content": "/skill:codebase-gardener 코드 점검해 줘"
            }),
        )
        .await;
    assert_eq!(code_err_st, StatusCode::CONFLICT, "{code_err}");
    assert_eq!(code_err["error"]["code"], "general_project_skill_blocked");

    let (msg_st, msg_body) = fixture
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/messages"),
            json!({
                "projectId": "proj-general-docs-5250",
                "content": "/skill:codebase-gardener 점검해 줘"
            }),
        )
        .await;
    assert_eq!(msg_st, StatusCode::CREATED, "{msg_body}");

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if capture_log.exists()
            && fs::read_to_string(&capture_log)
                .unwrap_or_default()
                .contains("ALLOWED_GUIDE_SENTINEL_5250")
        {
            break;
        }
        let (st, msgs) = fixture
            .request(
                Method::GET,
                &format!("/api/bots/{bot_id}/messages"),
                Value::Null,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{msgs}");
        let done = msgs["messages"].as_array().is_some_and(|arr| {
            arr.iter()
                .any(|m| m["role"] == "assistant" && m["status"] == "completed")
        });
        if done || Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let captured = fs::read_to_string(&capture_log).unwrap_or_default();
    assert!(
        captured.contains("type=\"project_material\""),
        "missing project_material block: {captured}"
    );
    assert!(
        captured.contains("Read-only general project reference documents"),
        "missing auto-collected header: {captured}"
    );
    assert!(
        !captured.contains("that the user attached to this request"),
        "auto-collected general docs must not claim user attachment"
    );
    assert!(
        captured.contains("ALLOWED_GUIDE_SENTINEL_5250"),
        "missing allowed guide doc: {captured}"
    );
    assert!(
        captured.contains("ALLOWED_NOTES_SENTINEL_5250"),
        "missing allowed notes doc: {captured}"
    );
    for forbidden in [
        "SECRET_ENV_SENTINEL_5250",
        "SECRET_PEM_SENTINEL_5250",
        "REPO_INSTR_SENTINEL_5250",
        "GEMINI_INSTR_SENTINEL_5250",
        "AGENTS_OVERRIDE_SENTINEL_5250",
        "CLAUDE_LOCAL_MD_SENTINEL_5250",
        "PY_CODE_SENTINEL_5250",
        "JSON_DATA_SENTINEL_5250",
        "CLAUDE_LOCAL_SENTINEL_5250",
        "GIT_CONFIG_SENTINEL_5250",
        "OUTSIDE_SYMLINK_SENTINEL_5250",
        "HARDLINK_SENTINEL_5250",
    ] {
        assert!(
            !captured.contains(forbidden),
            "forbidden sentinel leaked into prompt: {forbidden}"
        );
    }

    let ran_cwd = fs::read_to_string(&capture_cwd).unwrap_or_default();
    assert_ne!(
        ran_cwd.trim(),
        general_dir.display().to_string(),
        "general project doc phase must not run directly in project dir"
    );
    assert_eq!(
        fs::read_to_string(general_dir.join("docs/guide.md")).expect("guide intact"),
        "# Guide\nALLOWED_GUIDE_SENTINEL_5250\n"
    );
    assert_eq!(
        fs::read_to_string(general_dir.join("notes.md")).expect("notes intact"),
        "# Notes\nALLOWED_NOTES_SENTINEL_5250\n"
    );
}
