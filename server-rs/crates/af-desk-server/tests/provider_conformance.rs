#![forbid(unsafe_code)]
#![deny(clippy::wildcard_enum_match_arm)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::settings::KNOWN_PROVIDER_IDS;
use af_desk_db::{DeskDb, SessionRecord};
use af_desk_server::agent_instructions::{
    DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, DEFAULT_RESPONSE_STYLE_PROMPT_MD,
    RESPONSE_STYLE_SECTION_HEADER, global_instructions_path, project_instructions_path,
    sync_instructions_to_installed_clis,
};
use af_desk_server::agy_acp::permission_outcome_for_policy;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::{
    AccountRuntimeEnv, BotRouting, EffectiveInstructions, IsolationScope, LoginVerification,
    ResolvedPermission, SessionWorkItemsMcpAttachment, SupportedProvider, TurnInstructions,
    TurnRequest, TurnTransport, all_provider_dtos,
};
use af_desk_server::routes_batch3::qa_summary_turn::{
    ModelOneShotRequest, ModelOneShotResponse, TextOnlyModelExecutor, TextOnlyProviderTarget,
    execute_text_only_one_shot, provider_capabilities_for_harness,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_desk_server::setup_status::{SetupProbeEnv, login_command_spec};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "common/fake_provider.rs"]
mod fake_provider;

use fake_provider::{FakeCliMode, FakeCliSpec, build_universal_fake_cli, write_executable};

const TEST_TOKEN: &str = "provider-conformance-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-provider-conformance-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn disable_non_test_providers(data_dir: &Path) {
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": {
                "disabled": ["claude", "codex", "cursor", "gemini"]
            }
        }))
        .expect("serialize settings"),
    )
    .expect("write settings");
}

async fn spawn_test_server(root: &Path, isolate_setup_path: Option<PathBuf>) -> RunningServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let home_dir = root.join("home");
    let empty_bin = root.join("empty-bin");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&home_dir).expect("home dir");
    fs::create_dir_all(&empty_bin).expect("empty bin dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-conformance".to_string(),
        instance_id: format!("conformance-{}", TEMP_SEQ.fetch_add(1, Ordering::Relaxed)),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let discovery_bin = isolate_setup_path.clone().unwrap_or(empty_bin);
    let srv = spawn_server_with_isolated_discovery(cfg, home_dir.clone(), discovery_bin, true)
        .await
        .expect("spawn server");
    if let Some(bin_dir) = isolate_setup_path {
        srv.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir,
                home_dir,
                Duration::from_millis(600),
            )),
            Some(Duration::from_secs(60)),
        );
    }
    srv
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status();
    let raw = res
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json = serde_json::from_slice(&raw).unwrap_or_else(|_| {
        json!({
            "raw": String::from_utf8_lossy(&raw).to_string()
        })
    });
    (status, json)
}

fn make_session_record(
    provider: &str,
    role: &str,
    autonomy: &str,
    plan_mode: bool,
    unattended: bool,
) -> SessionRecord {
    SessionRecord {
        id: "sess-conformance".to_string(),
        project_id: None,
        role: role.to_string(),
        parent_session_id: None,
        started_by: if unattended {
            json!({ "kind": "schedule" })
        } else {
            json!("user")
        },
        purpose: "coding".to_string(),
        work_key: "default".to_string(),
        scope: json!({}),
        progress: None,
        title: None,
        provider: provider.to_string(),
        account_id: None,
        model: None,
        effort: None,
        autonomy: autonomy.to_string(),
        plan_mode,
        checks: None,
        status: "idle".to_string(),
        cwd: "/tmp".to_string(),
        worktree_path: None,
        branch: None,
        base_branch: None,
        issue: None,
        pr: None,
        resume_token: None,
        runner_id: None,
        automation_run_id: None,
        root_thread_id: None,
        created_at: "2026-12-01T00:00:00Z".to_string(),
        updated_at: "2026-12-01T00:00:00Z".to_string(),
        ended_at: None,
        archived_at: None,
        worktree_removed_at: None,
        forked_from: None,
        af_run: None,
        af_task: None,
        af_attempt: None,
        result: None,
        start_error: None,
        mcp_servers: None,
        af_run_compat: None,
        af_scope: None,
        session_mode: None,
        lens: None,
        start_meta: None,
    }
}

fn all_policies() -> [TurnPermissionPolicy; 5] {
    [
        TurnPermissionPolicy::ReadOnly,
        TurnPermissionPolicy::UnattendedReject,
        TurnPermissionPolicy::Supervised,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        TurnPermissionPolicy::FullBypass,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpectedInstructionDelivery {
    FlagAppendSystemPromptEveryTurn,
    FirstTurnPromptOnly,
    FirstTurnPromptWithFallback,
}

fn expected_instruction_delivery(provider: SupportedProvider) -> ExpectedInstructionDelivery {
    match provider {
        SupportedProvider::Claude => ExpectedInstructionDelivery::FlagAppendSystemPromptEveryTurn,
        SupportedProvider::Codex => ExpectedInstructionDelivery::FirstTurnPromptOnly,
        SupportedProvider::Agy => ExpectedInstructionDelivery::FirstTurnPromptWithFallback,
    }
}

fn assert_instructions_delivered(
    provider: SupportedProvider,
    transport: &TurnTransport,
    is_resume: bool,
    needle: &str,
) {
    match expected_instruction_delivery(provider) {
        ExpectedInstructionDelivery::FlagAppendSystemPromptEveryTurn => {
            let spec = transport.spawn_spec();
            let flag_idx = spec
                .args
                .iter()
                .position(|a| a == "--append-system-prompt")
                .expect("claude must pass --append-system-prompt");
            assert!(
                spec.args[flag_idx + 1].contains(needle),
                "claude --append-system-prompt must contain {needle}"
            );
        }
        ExpectedInstructionDelivery::FirstTurnPromptOnly => {
            let spec = transport.spawn_spec();
            let last_arg = spec.args.last().expect("codex prompt arg");
            if is_resume {
                assert!(
                    !last_arg.contains(needle),
                    "codex resume turn must omit role/shared context"
                );
            } else {
                assert!(
                    last_arg.contains("[Role & Workspace Context]") && last_arg.contains(needle),
                    "codex first turn must contain role/shared context with {needle}"
                );
            }
        }
        ExpectedInstructionDelivery::FirstTurnPromptWithFallback => {
            let TurnTransport::AcpSession { plan, .. } = transport else {
                panic!("agy must produce AcpSession");
            };
            if is_resume {
                assert!(
                    !plan.prompt.contains(needle),
                    "agy resume prompt must not prefix instructions"
                );
                let fallback = plan
                    .fallback_prompt
                    .as_deref()
                    .expect("agy resume must retain fallback_prompt");
                assert!(
                    fallback.contains(needle),
                    "agy resume fallback_prompt must preserve {needle}"
                );
            } else {
                assert!(
                    plan.prompt.contains(needle),
                    "agy first turn prompt must contain {needle}"
                );
            }
        }
    }
}

#[tokio::test]
async fn every_provider_injects_default_and_project_instructions() {
    let root = unique_temp_dir("instructions");
    let data_dir = root.join("data");
    let project_dir = root.join("project");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(project_dir.join(".agent-flow")).expect("project af dir");

    assert_eq!(DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, "");
    let baseline_effective = EffectiveInstructions::load(&data_dir, None);
    let baseline_text = baseline_effective
        .as_deref()
        .expect("default response style must load when INSTRUCTIONS.md absent");
    assert!(baseline_text.contains(RESPONSE_STYLE_SECTION_HEADER));
    assert!(baseline_text.contains(DEFAULT_RESPONSE_STYLE_PROMPT_MD.trim()));
    assert!(!baseline_text.contains("[Global Instructions]"));

    let global_rule = "Always include exact file paths.";
    fs::write(global_instructions_path(&data_dir), global_rule).expect("write global rule");
    let proj_rule = "Conformance project boundary rule.";
    fs::write(project_instructions_path(&project_dir), proj_rule).expect("write project rule");
    let project_effective = EffectiveInstructions::load(&data_dir, Some(&project_dir));
    let project_text = project_effective
        .as_deref()
        .expect("response style + global + project instructions must load");
    assert!(project_text.contains(RESPONSE_STYLE_SECTION_HEADER));
    assert!(project_text.contains("[Global Instructions]"));
    assert!(project_text.contains(global_rule));
    assert!(project_text.contains("[Project Instructions]"));
    assert!(project_text.contains(proj_rule));

    let turn_instructions = TurnInstructions::compose(None, project_effective);
    let env = AccountRuntimeEnv::default();
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );

    for provider in SupportedProvider::ALL {
        let first = provider.launch(&TurnRequest {
            prompt: "implement change",
            resume_token: None,
            model: None,
            effort: None,
            instructions: &turn_instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        assert_instructions_delivered(
            provider,
            &first,
            false,
            DEFAULT_RESPONSE_STYLE_PROMPT_MD.trim(),
        );
        assert_instructions_delivered(provider, &first, false, global_rule);
        assert_instructions_delivered(provider, &first, false, proj_rule);

        let resume = provider.launch(&TurnRequest {
            prompt: "follow up",
            resume_token: Some("tok-1"),
            model: None,
            effort: None,
            instructions: &turn_instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        assert_instructions_delivered(provider, &resume, true, proj_rule);
    }

    let srv = spawn_test_server(&root, None).await;
    let fake_cli = root.join("ok-cli");
    build_universal_fake_cli(&fake_cli, &FakeCliSpec::default());
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    for provider in SupportedProvider::ALL {
        let raw_user_text = format!("raw prompt for {}", provider.id());
        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": raw_user_text,
                "cwd": project_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let sid = created["sessionId"].as_str().expect("sid").to_string();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let snap = loop {
            let (snap_st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await;
            assert_eq!(snap_st, StatusCode::OK);
            if snap["session"]["status"] == "idle" {
                break snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} turn did not return to idle",
                provider.id()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        let items = snap["items"].as_array().expect("items");
        let user_item = items
            .iter()
            .find(|item| item["item"]["kind"] == "user_message")
            .expect("user message item");
        assert_eq!(user_item["item"]["input"]["text"], raw_user_text);
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

fn assert_provider_permission_flags(
    provider: SupportedProvider,
    isolation: IsolationScope,
    profile: ToolProfile,
    policy: TurnPermissionPolicy,
    transport: &TurnTransport,
) {
    let spec = transport.spawn_spec();
    match provider {
        SupportedProvider::Claude => {
            match profile {
                ToolProfile::NoTools => assert!(spec.args.windows(2).any(|w| w == ["--tools", ""])),
                ToolProfile::ReadOnlyExplorer => match isolation {
                    IsolationScope::Session | IsolationScope::AfWorker => {
                        assert!(
                            spec.args
                                .windows(2)
                                .any(|w| w == ["--tools", "Read,Grep,Glob"])
                        );
                        assert!(
                            !spec
                                .args
                                .iter()
                                .any(|a| a.contains("WebSearch") || a.contains("WebFetch"))
                        );
                        assert!(
                            spec.args
                                .windows(2)
                                .any(|w| w == ["--permission-mode", "dontAsk"])
                        );
                        let allowed = spec
                            .args
                            .windows(2)
                            .find(|w| w[0] == "--allowedTools")
                            .map(|w| w[1].as_str())
                            .expect("ReadOnlyExplorer Session must emit --allowedTools");
                        for forbidden in ["Edit", "Write", "Bash", "WebSearch", "WebFetch"] {
                            assert!(!allowed.contains(forbidden));
                        }
                    }
                    IsolationScope::Bot => {
                        assert!(
                            spec.args
                                .windows(2)
                                .any(|w| w == ["--tools", "Read,Grep,Glob,WebSearch,WebFetch"])
                        );
                        assert!(spec.args.windows(2).any(|w| {
                            w == ["--allowedTools", "Read,Grep,Glob,WebSearch,WebFetch"]
                        }));
                    }
                },
                ToolProfile::WriteWorker => assert!(!spec.args.iter().any(|a| a == "--tools")),
            }
            match policy {
                TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::Supervised => {
                    assert!(
                        !spec
                            .args
                            .iter()
                            .any(|a| a == "--dangerously-skip-permissions")
                    );
                    assert!(
                        !spec
                            .args
                            .windows(2)
                            .any(|w| w == ["--permission-mode", "auto"]
                                || w == ["--permission-mode", "acceptEdits"])
                    );
                }
                TurnPermissionPolicy::UnattendedReject => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--permission-mode", "dontAsk"])
                    );
                }
                TurnPermissionPolicy::WorkspaceAutoEdit => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--permission-mode", "auto"])
                    );
                }
                TurnPermissionPolicy::BotWorkspaceWrite => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--permission-mode", "dontAsk"])
                    );
                    assert!(
                        !spec
                            .args
                            .windows(2)
                            .any(|w| w == ["--permission-mode", "acceptEdits"])
                    );
                }
                TurnPermissionPolicy::FullBypass => {
                    assert!(
                        spec.args
                            .iter()
                            .any(|a| a == "--dangerously-skip-permissions")
                    );
                }
            }
        }
        SupportedProvider::Codex => {
            assert!(
                !spec.args.iter().any(|a| a == "--full-auto"),
                "codex must never pass --full-auto"
            );
            match profile {
                ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--sandbox", "read-only"])
                    );
                }
                ToolProfile::WriteWorker => {
                    assert!(
                        !spec
                            .args
                            .windows(2)
                            .any(|w| w == ["--sandbox", "read-only"])
                    );
                }
            }
            match policy {
                TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::Supervised => {
                    assert!(
                        !spec
                            .args
                            .iter()
                            .any(|a| a == "--dangerously-bypass-approvals-and-sandbox")
                    );
                    assert!(
                        !spec
                            .args
                            .iter()
                            .any(|a| a.contains("sandbox_mode=\"workspace-write\""))
                    );
                }
                TurnPermissionPolicy::UnattendedReject => {
                    assert!(spec.args.iter().any(|a| a == "approval_policy=\"never\""));
                }
                TurnPermissionPolicy::WorkspaceAutoEdit => {
                    assert!(
                        spec.args
                            .iter()
                            .any(|a| a == "sandbox_mode=\"workspace-write\"")
                    );
                    assert!(spec.args.iter().any(|a| a == "approval_policy=\"never\""));
                }
                TurnPermissionPolicy::BotWorkspaceWrite => {
                    assert!(
                        spec.args
                            .iter()
                            .any(|a| a == "sandbox_mode=\"workspace-write\"")
                    );
                    assert!(spec.args.iter().any(|a| a == "approval_policy=\"never\""));
                    assert!(
                        spec.args
                            .iter()
                            .any(|a| a == "sandbox_workspace_write.network_access=false")
                    );
                }
                TurnPermissionPolicy::FullBypass => {
                    assert!(
                        spec.args
                            .iter()
                            .any(|a| a == "--dangerously-bypass-approvals-and-sandbox")
                    );
                }
            }
        }
        SupportedProvider::Agy => {
            let TurnTransport::AcpSession { plan, .. } = transport else {
                panic!("agy must use AcpSession");
            };
            assert_eq!(plan.tool_profile, profile);
            assert_eq!(plan.permission_policy, policy);
            let has_sandbox = spec.args.iter().any(|a| a == "--sandbox");
            let expect_sandbox = match policy {
                TurnPermissionPolicy::ReadOnly
                | TurnPermissionPolicy::Supervised
                | TurnPermissionPolicy::UnattendedReject
                | TurnPermissionPolicy::BotWorkspaceWrite => true,
                TurnPermissionPolicy::WorkspaceAutoEdit | TurnPermissionPolicy::FullBypass => {
                    match profile {
                        ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => true,
                        ToolProfile::WriteWorker => false,
                    }
                }
            };
            assert_eq!(has_sandbox, expect_sandbox);
        }
    }
}

const ADR_0012_PERMISSION_MATRIX: &[(
    ToolProfile,
    TurnPermissionPolicy,
    ToolProfile,
    TurnPermissionPolicy,
)] = &[
    (
        ToolProfile::NoTools,
        TurnPermissionPolicy::ReadOnly,
        ToolProfile::NoTools,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
    ),
    (
        ToolProfile::NoTools,
        TurnPermissionPolicy::Supervised,
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
    ),
    (
        ToolProfile::NoTools,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
    ),
    (
        ToolProfile::NoTools,
        TurnPermissionPolicy::FullBypass,
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
    ),
    (
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::UnattendedReject,
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::Supervised,
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::FullBypass,
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::ReadOnly,
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
    ),
    (
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::UnattendedReject,
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
    ),
    (
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
    ),
    (
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
    ),
    (
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
    ),
];

#[test]
fn permission_matrix_matches_adr_0012_option1() {
    let empty_instructions = TurnInstructions::compose(
        None,
        EffectiveInstructions::load(Path::new("/nonexistent-conformance"), None),
    );
    let env = AccountRuntimeEnv::default();

    for provider in SupportedProvider::ALL {
        for &(req_profile, req_policy, expected_profile, expected_policy) in
            ADR_0012_PERMISSION_MATRIX
        {
            let perm = ResolvedPermission::from_parts(req_profile, req_policy, false);
            assert_eq!(
                (perm.profile(), perm.policy()),
                (expected_profile, expected_policy),
                "unexpected clamp for ({req_profile:?}, {req_policy:?})"
            );
            let transport = provider.launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &empty_instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: None,
            });
            assert_provider_permission_flags(
                provider,
                IsolationScope::Session,
                expected_profile,
                expected_policy,
                &transport,
            );
        }

        let ro_bot = ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer);
        assert_eq!(ro_bot.profile(), ToolProfile::ReadOnlyExplorer);
        assert_eq!(ro_bot.policy(), TurnPermissionPolicy::ReadOnly);
        let ro_bot_transport = provider.launch(&TurnRequest {
            prompt: "bot readonly pass",
            resume_token: None,
            model: None,
            effort: None,
            instructions: &empty_instructions,
            handoff_context: None,
            permission: ro_bot,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        assert_provider_permission_flags(
            provider,
            IsolationScope::Bot,
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            &ro_bot_transport,
        );
        if provider == SupportedProvider::Claude {
            assert!(
                ro_bot_transport
                    .spawn_spec()
                    .args
                    .windows(2)
                    .any(|w| w == ["--tools", "Read,Grep,Glob,WebSearch,WebFetch"])
            );
            assert!(
                ro_bot_transport
                    .spawn_spec()
                    .args
                    .windows(2)
                    .any(|w| w == ["--allowedTools", "Read,Grep,Glob,WebSearch,WebFetch"])
            );
        }

        let bot_clamped = ResolvedPermission::for_bot(ToolProfile::WriteWorker);
        assert_eq!(bot_clamped.profile(), ToolProfile::NoTools);
        assert_eq!(bot_clamped.policy(), TurnPermissionPolicy::ReadOnly);
        let bot_transport = provider.launch(&TurnRequest {
            prompt: "bot pass",
            resume_token: None,
            model: None,
            effort: None,
            instructions: &empty_instructions,
            handoff_context: None,
            permission: bot_clamped,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        assert_provider_permission_flags(
            provider,
            IsolationScope::Bot,
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            &bot_transport,
        );

        for autonomy in ["full", "auto", "supervised", "read_only"] {
            let explorer = make_session_record(provider.id(), "explorer", autonomy, false, false);
            let perm = ResolvedPermission::for_session_with_effective(&explorer, autonomy);
            assert_eq!(perm.profile(), ToolProfile::ReadOnlyExplorer);
            assert_eq!(perm.policy(), TurnPermissionPolicy::ReadOnly);

            let worker = make_session_record(provider.id(), "worker", autonomy, false, false);
            let worker_perm = ResolvedPermission::for_session_with_effective(&worker, autonomy);
            let expected_worker_policy = match autonomy {
                "full" => TurnPermissionPolicy::FullBypass,
                "auto" => TurnPermissionPolicy::WorkspaceAutoEdit,
                "supervised" => TurnPermissionPolicy::Supervised,
                "read_only" => TurnPermissionPolicy::ReadOnly,
                _ => unreachable!(),
            };
            assert_eq!(worker_perm.policy(), expected_worker_policy);
        }
    }
}

#[test]
fn unattended_non_full_never_prompts() {
    let empty_instructions = TurnInstructions::compose(
        None,
        EffectiveInstructions::load(Path::new("/nonexistent-conformance"), None),
    );
    let env = AccountRuntimeEnv::default();

    for provider in SupportedProvider::ALL {
        for autonomy in ["auto", "supervised", "read_only"] {
            let unattended = make_session_record(provider.id(), "worker", autonomy, false, true);
            let perm = ResolvedPermission::for_session_with_effective(&unattended, autonomy);
            assert!(perm.rejects_interactive_prompts());
            assert_eq!(perm.profile(), ToolProfile::NoTools);
            assert_eq!(perm.policy(), TurnPermissionPolicy::UnattendedReject);
        }

        for policy in all_policies() {
            let perm = ResolvedPermission::from_parts(ToolProfile::NoTools, policy, true);
            let transport = provider.launch(&TurnRequest {
                prompt: "unattended run",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &empty_instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: None,
            });
            let spec = transport.spawn_spec();
            match provider {
                SupportedProvider::Claude => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--permission-mode", "dontAsk"]),
                        "unattended claude must include --permission-mode dontAsk"
                    );
                }
                SupportedProvider::Codex => {
                    let prompt_pos = spec.args.len().saturating_sub(1);
                    let approval_pos = spec
                        .args
                        .iter()
                        .position(|a| a == "approval_policy=\"never\"")
                        .expect("unattended codex must include approval_policy=never");
                    assert!(
                        approval_pos < prompt_pos,
                        "approval_policy=never must precede codex prompt argument"
                    );
                }
                SupportedProvider::Agy => {
                    assert!(spec.args.iter().any(|a| a == "--sandbox"));
                    let edit_req = json!({
                        "toolCall": { "toolCallId": "edit-1", "kind": "edit" },
                        "options": [
                            { "optionId": "allow", "kind": "allow_once" },
                            { "optionId": "reject", "kind": "reject_once" }
                        ]
                    });
                    let edit_res =
                        permission_outcome_for_policy(perm.profile(), perm.policy(), &edit_req);
                    assert_eq!(edit_res["outcome"], "selected");
                    assert_eq!(edit_res["optionId"], "reject");

                    let interaction_req = json!({
                        "toolCall": { "toolCallId": "interaction_ask", "kind": "other" },
                        "options": [
                            { "optionId": "allow", "kind": "allow_once" },
                            { "optionId": "reject", "kind": "reject_once" }
                        ]
                    });
                    let int_res = permission_outcome_for_policy(
                        perm.profile(),
                        perm.policy(),
                        &interaction_req,
                    );
                    assert!(
                        int_res["optionId"] == "reject" || int_res["outcome"] == "cancelled",
                        "unattended interaction must reject or cancel immediately: {int_res}"
                    );
                }
            }
        }
    }
}

async fn wait_for_session_idle_and_slot_release(srv: &RunningServer, sid: &str) -> Value {
    let port = srv.port();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let status = snap["session"]["status"].as_str().unwrap_or("");
        if status != "running" && status != "starting" && srv.active_turn_count() == 0 {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {sid} to leave {status} with 0 active turns (count={})",
            srv.active_turn_count()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn cancel_and_terminal_paths_release_active_turn_slot() {
    let root = unique_temp_dir("turn-lifecycle");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let srv = spawn_test_server(&root, None).await;
    let port = srv.port();

    for provider in SupportedProvider::ALL {
        let slow_pid = root.join(format!("slow-{}.pid", provider.id()));
        let slow_gc_pid = root.join(format!("slow-{}-gc.pid", provider.id()));
        let slow_bin = root.join(format!("slow-{}", provider.id()));
        build_universal_fake_cli(
            &slow_bin,
            &FakeCliSpec {
                mode: FakeCliMode::Slow,
                pid_file: Some(&slow_pid),
                grandchild_pid_file: Some(&slow_gc_pid),
                ..FakeCliSpec::default()
            },
        );
        srv.set_test_provider_bin(Some(slow_bin));

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "slow task",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let slow_sid = created["sessionId"].as_str().expect("sid").to_string();

        let pid_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let (child_pid, grandchild_pid) = loop {
            if let (Ok(raw_child), Ok(raw_gc)) = (
                fs::read_to_string(&slow_pid),
                fs::read_to_string(&slow_gc_pid),
            ) {
                let c = raw_child.trim().to_string();
                let g = raw_gc.trim().to_string();
                if !c.is_empty() && !g.is_empty() {
                    break (c, g);
                }
            }
            assert!(
                tokio::time::Instant::now() < pid_deadline,
                "{} slow CLI did not write child/grandchild pid files",
                provider.id()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let pgid_target = format!("-{child_pid}");
        assert!(
            Command::new("/bin/kill")
                .args(["-0", &grandchild_pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success()),
            "{} grandchild {grandchild_pid} must be alive before interrupt",
            provider.id()
        );
        assert!(
            Command::new("/bin/kill")
                .args(["-0", "--", &pgid_target])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success()),
            "{} pgid {pgid_target} must be alive before interrupt",
            provider.id()
        );

        let (int_st, int_body) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{slow_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
        assert_eq!(int_st, StatusCode::OK);
        assert_eq!(int_body["status"], "idle");

        let kill_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let child_alive = Command::new("/bin/kill")
                .args(["-0", &child_pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let grandchild_alive = Command::new("/bin/kill")
                .args(["-0", &grandchild_pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let pgid_alive = Command::new("/bin/kill")
                .args(["-0", "--", &pgid_target])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !child_alive && !grandchild_alive && !pgid_alive {
                break;
            }
            assert!(
                tokio::time::Instant::now() < kill_deadline,
                "{} processes still alive after interrupt (child={child_alive}, grandchild={grandchild_alive}, pgid={pgid_alive})",
                provider.id()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let slow_snap = wait_for_session_idle_and_slot_release(&srv, &slow_sid).await;
        assert_eq!(slow_snap["session"]["status"], "idle");
        assert_eq!(srv.active_turn_count(), 0);

        let ok_bin = root.join(format!("ok-{}", provider.id()));
        build_universal_fake_cli(&ok_bin, &FakeCliSpec::default());
        srv.set_test_provider_bin(Some(ok_bin));
        let (st, ok_created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "complete cleanly",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let ok_sid = ok_created["sessionId"]
            .as_str()
            .expect("ok sid")
            .to_string();
        let ok_snap = wait_for_session_idle_and_slot_release(&srv, &ok_sid).await;
        assert_eq!(ok_snap["session"]["status"], "idle");
        assert_eq!(srv.active_turn_count(), 0);

        let fail_bin = root.join(format!("fail-{}", provider.id()));
        build_universal_fake_cli(
            &fail_bin,
            &FakeCliSpec {
                mode: FakeCliMode::Fail,
                ..FakeCliSpec::default()
            },
        );
        srv.set_test_provider_bin(Some(fail_bin));
        let (st, fail_created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "fail with exit 17",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let fail_sid = fail_created["sessionId"]
            .as_str()
            .expect("fail sid")
            .to_string();
        let fail_snap = wait_for_session_idle_and_slot_release(&srv, &fail_sid).await;
        assert_eq!(fail_snap["session"]["status"], "idle");
        assert_eq!(fail_snap["turns"][0]["status"], "failed");
        assert_eq!(fail_snap["items"][1]["item"]["kind"], "error");
        assert_eq!(srv.active_turn_count(), 0);

        srv.set_test_provider_bin(Some(root.join("missing-provider-binary")));
        let (st, missing_created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(),
                "text": "missing binary",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let missing_sid = missing_created["sessionId"]
            .as_str()
            .expect("missing sid")
            .to_string();
        let missing_snap = wait_for_session_idle_and_slot_release(&srv, &missing_sid).await;
        assert_eq!(missing_snap["session"]["status"], "idle");
        assert_eq!(missing_snap["turns"][0]["status"], "failed");
        assert_eq!(missing_snap["items"][1]["item"]["kind"], "error");
        assert_eq!(
            missing_snap["items"][1]["item"]["error"]["code"],
            "cli_spawn_failed"
        );
        assert_eq!(srv.active_turn_count(), 0);
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cli_sync_rejects_symlinks_for_every_spec() {
    for provider in SupportedProvider::ALL {
        let Some(spec) = provider.descriptor().cli_sync else {
            continue;
        };
        let target_arg = vec![provider.id().to_string()];

        let skip_root = unique_temp_dir("sync-skip");
        let skipped =
            sync_instructions_to_installed_clis("Rule A\n", &skip_root, Some(&target_arg));
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].status, "skipped");
        assert!(!skip_root.join(spec.user_dir).exists());
        let _ = fs::remove_dir_all(&skip_root);

        let sym_dir_root = unique_temp_dir("sync-symdir");
        let outside_dir = sym_dir_root.join("outside-dir");
        fs::create_dir_all(&outside_dir).expect("outside dir");
        symlink(&outside_dir, sym_dir_root.join(spec.user_dir)).expect("symlink dir");
        let sym_dir_outcomes =
            sync_instructions_to_installed_clis("Rule B\n", &sym_dir_root, Some(&target_arg));
        assert_eq!(sym_dir_outcomes[0].status, "error");
        assert!(!outside_dir.join(spec.file_name).exists());
        let _ = fs::remove_dir_all(&sym_dir_root);

        let sym_file_root = unique_temp_dir("sync-symfile");
        let outside_file = sym_file_root.join("outside.md");
        fs::write(&outside_file, "keep-untouched").expect("outside file");
        fs::create_dir_all(sym_file_root.join(spec.user_dir)).expect("cli dir");
        symlink(
            &outside_file,
            sym_file_root.join(spec.user_dir).join(spec.file_name),
        )
        .expect("symlink file");
        let sym_file_outcomes =
            sync_instructions_to_installed_clis("Rule C\n", &sym_file_root, Some(&target_arg));
        assert_eq!(sym_file_outcomes[0].status, "error");
        assert_eq!(
            fs::read_to_string(&outside_file).expect("read outside"),
            "keep-untouched"
        );
        let _ = fs::remove_dir_all(&sym_file_root);

        let ok_root = unique_temp_dir("sync-ok");
        let cli_dir = ok_root.join(spec.user_dir);
        fs::create_dir_all(&cli_dir).expect("cli dir");
        let target_file = cli_dir.join(spec.file_name);
        fs::write(&target_file, "prior-content\n").expect("write prior");
        let ok_outcomes =
            sync_instructions_to_installed_clis("Rule D\n", &ok_root, Some(&target_arg));
        assert_eq!(ok_outcomes[0].status, "synced");
        let backup_path = ok_outcomes[0].backup_path.as_deref().expect("backup path");
        let backup_name = Path::new(backup_path)
            .file_name()
            .and_then(|n| n.to_str())
            .expect("backup file name");
        let expected_bak_prefix = format!("{}.bak-", spec.file_name);
        let suffix = backup_name
            .strip_prefix(&expected_bak_prefix)
            .expect("backup file must follow <file>.bak-<unix_ms>");
        assert!(
            !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()),
            "backup timestamp suffix must be unix_ms digits, got {backup_name}"
        );
        assert_eq!(
            fs::read_to_string(backup_path).expect("read backup"),
            "prior-content\n"
        );
        assert_eq!(
            fs::read_to_string(&target_file).expect("read synced"),
            "Rule D\n"
        );
        let leftover_tmp = fs::read_dir(&cli_dir)
            .expect("read cli dir")
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains(".tmp."));
        assert!(!leftover_tmp, "temporary sync files must not linger");
        let _ = fs::remove_dir_all(&ok_root);
    }

    let unknown_root = unique_temp_dir("sync-unknown");
    let unknown = sync_instructions_to_installed_clis(
        "Rule X\n",
        &unknown_root,
        Some(&["unknown-provider".to_string()]),
    );
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].status, "error");
    let _ = fs::remove_dir_all(&unknown_root);
}

#[tokio::test]
async fn descriptor_snapshot_setup_ids_are_consistent() {
    assert_eq!(
        SupportedProvider::from_id("claude"),
        Ok(SupportedProvider::Claude)
    );
    assert_eq!(
        SupportedProvider::from_id("claude-code"),
        Ok(SupportedProvider::Claude)
    );
    assert_eq!(
        SupportedProvider::from_id("codex"),
        Ok(SupportedProvider::Codex)
    );
    assert_eq!(
        SupportedProvider::from_id("agy"),
        Ok(SupportedProvider::Agy)
    );
    assert_eq!(
        SupportedProvider::from_id("antigravity"),
        Ok(SupportedProvider::Agy)
    );
    for invalid in ["gemini", "cursor", "opencode", "unknown", ""] {
        assert!(
            SupportedProvider::from_id(invalid).is_err(),
            "{invalid} must be rejected by SupportedProvider::from_id"
        );
    }

    for provider in SupportedProvider::ALL {
        assert!(
            KNOWN_PROVIDER_IDS.contains(&provider.id()),
            "KNOWN_PROVIDER_IDS must contain {}",
            provider.id()
        );
        let setup = provider.descriptor().setup;
        let expected_args: Vec<&str> = setup.login_args.to_vec();
        assert_eq!(
            login_command_spec(provider.id()),
            Some((setup.login_command, expected_args))
        );
    }

    let root = unique_temp_dir("snapshot-consistency");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    disable_non_test_providers(&data_dir);
    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    let srv = spawn_test_server(&root, Some(bin_dir)).await;
    let port = srv.port();

    let (snap_st, snapshot) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    let snapshot_providers = snapshot["providers"].as_array().expect("providers array");
    let all_ids: Vec<&str> = SupportedProvider::ALL
        .into_iter()
        .map(SupportedProvider::id)
        .collect();
    let snap_ids: Vec<&str> = snapshot_providers
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert_eq!(snap_ids, all_ids);

    for (provider, dto) in SupportedProvider::ALL
        .into_iter()
        .zip(snapshot_providers.iter())
    {
        let desc = provider.descriptor();
        assert_eq!(dto["displayName"], desc.display_name);
        assert_eq!(dto["setupLabel"], desc.setup.label);
        assert_eq!(dto["setupSubtitle"], desc.setup.subtitle);
        assert_eq!(
            dto["loginDeferredToSession"],
            match desc.setup.login_verification {
                LoginVerification::CliStatusCommand => false,
                LoginVerification::DeferredToSession => true,
            }
        );
        assert_eq!(
            dto["configRoot"],
            desc.config_root
                .map(|_| json!(desc.id))
                .unwrap_or(Value::Null)
        );
    }

    let runner_ids: Vec<&str> = snapshot["runner"]["providers"]
        .as_array()
        .expect("runner.providers")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    for rid in runner_ids {
        assert!(all_ids.contains(&rid), "runner provider {rid} not in ALL");
    }

    let golden_raw = include_str!("fixtures/snapshot_providers.golden.json");
    let golden: Value = serde_json::from_str(golden_raw).expect("parse golden fixture");
    let fresh_root = unique_temp_dir("snapshot-golden");
    let fresh_srv = spawn_test_server(&fresh_root, None).await;
    let (fresh_st, fresh_snapshot) =
        http_req(fresh_srv.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(fresh_st, StatusCode::OK);
    assert_eq!(fresh_snapshot["providers"], golden["providers"]);
    let dtos_value = serde_json::to_value(all_provider_dtos(&[])).expect("serialize dtos");
    assert_eq!(dtos_value, golden["providers"]);

    let (setup_st, setup_status) = http_req(port, Method::GET, "/api/setup/status", None).await;
    assert_eq!(setup_st, StatusCode::OK);
    let checks = setup_status["checks"].as_array().expect("setup checks");
    for provider in SupportedProvider::ALL {
        let desc = provider.descriptor();
        let check = checks
            .iter()
            .find(|c| c["id"] == desc.id)
            .expect("provider setup check");
        assert_eq!(check["label"], desc.setup.label);
        assert_eq!(
            check["loginDeferredToSession"],
            match desc.setup.login_verification {
                LoginVerification::CliStatusCommand => false,
                LoginVerification::DeferredToSession => true,
            }
        );
    }

    let (af_agy_st, af_agy_body) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "provider": "agy",
            "task": "delegate disallowed coding task"
        })),
    )
    .await;
    assert_eq!(af_agy_st, StatusCode::BAD_REQUEST);
    assert_eq!(
        af_agy_body["error"]["code"],
        "unsupported_af_coding_provider"
    );

    let (af_legacy_st, af_legacy_body) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "provider": "gemini",
            "task": "delegate legacy task"
        })),
    )
    .await;
    assert_eq!(af_legacy_st, StatusCode::BAD_REQUEST);
    assert_eq!(af_legacy_body["error"]["code"], "invalid_provider");

    let db = DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations_dir())).expect("open db");
    let _ = fs::remove_file(global_instructions_path(&data_dir));
    drop(db);
    drop(fresh_srv);
    drop(srv);
    let _ = fs::remove_dir_all(&fresh_root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn session_work_items_mcp_respects_no_tools_and_unattended_reject_across_providers() {
    let empty_instructions = TurnInstructions::compose(
        None,
        EffectiveInstructions::load(Path::new("/nonexistent-conformance"), None),
    );
    let env = AccountRuntimeEnv::default();
    let attachment = SessionWorkItemsMcpAttachment {
        url: "http://127.0.0.1:45123/mcp".to_string(),
        token: "conformance-wi-token".to_string(),
        server_name: af_desk_server::work_items::SESSION_WORK_ITEMS_MCP_SERVER_NAME.to_string(),
        token_env_var: af_desk_server::work_items::SESSION_WORK_ITEMS_TOKEN_ENV_VAR.to_string(),
        allowed_tool_names: af_desk_server::work_items::SESSION_WORK_ITEMS_MCP_TOOLS
            .iter()
            .map(|t| (*t).to_string())
            .collect(),
        mcp_config_path: Some(PathBuf::from("/tmp/afdesk-work-items-mcp-conformance.json")),
    };

    let blocked_permissions = [
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false),
        ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::UnattendedReject,
            true,
        ),
        ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::UnattendedReject,
            false,
        ),
        ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            true,
        ),
    ];

    for provider in SupportedProvider::ALL {
        for permission in blocked_permissions {
            assert!(!permission.allows_session_work_items_mcp());
            let transport = provider.launch(&TurnRequest {
                prompt: "blocked check",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &empty_instructions,
                handoff_context: None,
                permission,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: Some(attachment.clone()),
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: None,
            });
            match provider {
                SupportedProvider::Claude => {
                    let args = &transport.spawn_spec().args;
                    assert!(
                        !args.iter().any(|a| a == "--mcp-config"),
                        "Claude must not inject --mcp-config under {permission:?}"
                    );
                    assert!(
                        !args.iter().any(|a| a.contains("afdesk_work_items")),
                        "Claude must not inject afdesk_work_items --allowedTools under {permission:?}"
                    );
                }
                SupportedProvider::Codex => {
                    let spec = transport.spawn_spec();
                    assert!(
                        !spec
                            .args
                            .iter()
                            .any(|a| a.contains("mcp_servers.afdesk_work_items")),
                        "Codex must not inject afdesk_work_items under {permission:?}"
                    );
                    assert!(
                        !spec.env.contains_key(
                            af_desk_server::work_items::SESSION_WORK_ITEMS_TOKEN_ENV_VAR
                        ),
                        "Codex must not inject token env under {permission:?}"
                    );
                }
                SupportedProvider::Agy => match transport {
                    TurnTransport::AcpSession { plan, .. } => {
                        assert!(
                            plan.session_work_items_mcp.is_none(),
                            "AGY must not attach session_work_items_mcp under {permission:?}"
                        );
                    }
                    TurnTransport::OneShotCli { .. } => panic!("AGY must produce AcpSession"),
                },
            }
        }

        let attended_readonly = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        assert!(attended_readonly.allows_session_work_items_mcp());
        let ro_transport = provider.launch(&TurnRequest {
            prompt: "attended readonly check",
            resume_token: None,
            model: None,
            effort: None,
            instructions: &empty_instructions,
            handoff_context: None,
            permission: attended_readonly,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(attachment.clone()),
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        match provider {
            SupportedProvider::Claude => {
                assert!(
                    ro_transport
                        .spawn_spec()
                        .args
                        .iter()
                        .any(|a| a.contains("mcp__afdesk_work_items__desk.session.work_items.list"))
                );
            }
            SupportedProvider::Codex => {
                assert!(
                    ro_transport
                        .spawn_spec()
                        .args
                        .iter()
                        .any(|a| a.contains("mcp_servers.afdesk_work_items.url="))
                );
            }
            SupportedProvider::Agy => match ro_transport {
                TurnTransport::AcpSession { plan, .. } => {
                    assert!(plan.session_work_items_mcp.is_some());
                }
                TurnTransport::OneShotCli { .. } => panic!("AGY must produce AcpSession"),
            },
        }
    }
}

#[test]
fn all_providers_attach_real_image_args_and_attachment_dirs() {
    let att_dir = std::path::PathBuf::from("/tmp/af-att-test/chat-attachments/sessions/s1");
    let png_path = att_dir.join("id1-screen.png");
    let txt_path = att_dir.join("id2-notes.txt");
    let attachments = vec![
        af_desk_server::chat_attachments::SavedChatAttachment {
            id: "id1".to_string(),
            name: "screen.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 128,
            path: png_path.clone(),
            is_image: true,
        },
        af_desk_server::chat_attachments::SavedChatAttachment {
            id: "id2".to_string(),
            name: "notes.txt".to_string(),
            mime_type: "text/plain".to_string(),
            size_bytes: 32,
            path: txt_path.clone(),
            is_image: false,
        },
    ];
    let instructions = TurnInstructions::empty();
    let env = AccountRuntimeEnv::default();

    let codex_fresh = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "inspect screenshot",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &attachments,
        extra_readable_dirs: &[],
        cwd: None,
    });
    let codex_fresh_args = &codex_fresh.spawn_spec().args;
    assert_eq!(
        &codex_fresh_args[..4],
        &["--search", "exec", "--json", "--skip-git-repo-check"]
    );
    assert!(
        codex_fresh_args
            .windows(2)
            .any(|w| w[0] == "-i" && w[1] == png_path.display().to_string()),
        "codex exec must pass -i <png_path>: {codex_fresh_args:?}"
    );
    assert!(
        !codex_fresh_args
            .windows(2)
            .any(|w| w[0] == "-i" && w[1] == txt_path.display().to_string()),
        "codex exec must not pass non-image file to -i: {codex_fresh_args:?}"
    );
    let i_pos = codex_fresh_args
        .iter()
        .position(|a| a == "-i")
        .expect("-i present");
    let disable_pos = codex_fresh_args
        .iter()
        .position(|a| a == "--disable")
        .expect("--disable present");
    assert!(i_pos < disable_pos);
    assert!(
        codex_fresh_args
            .last()
            .expect("prompt")
            .contains(&png_path.display().to_string())
    );

    let codex_resume = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "follow up on image",
        resume_token: Some("thread-resume-1"),
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &attachments,
        extra_readable_dirs: &[],
        cwd: None,
    });
    let codex_resume_args = &codex_resume.spawn_spec().args;
    assert_eq!(
        &codex_resume_args[..6],
        &[
            "--search",
            "exec",
            "resume",
            "thread-resume-1",
            "--json",
            "--skip-git-repo-check"
        ]
    );
    assert!(
        codex_resume_args
            .windows(2)
            .any(|w| w[0] == "-i" && w[1] == png_path.display().to_string()),
        "codex exec resume must pass -i <png_path>: {codex_resume_args:?}"
    );

    let claude_no_tools = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "describe image",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &attachments,
        extra_readable_dirs: &[],
        cwd: None,
    });
    let claude_args = &claude_no_tools.spawn_spec().args;
    let add_dir_count = claude_args
        .windows(2)
        .filter(|w| w[0] == "--add-dir" && w[1] == att_dir.display().to_string())
        .count();
    assert_eq!(
        add_dir_count, 1,
        "claude must dedupe --add-dir: {claude_args:?}"
    );
    assert!(
        claude_args
            .windows(2)
            .any(|w| w[0] == "--tools" && w[1] == "Read"),
        "claude NoTools with attachments must enable Read: {claude_args:?}"
    );
    let canon_att_dir = fs::canonicalize(&att_dir).unwrap_or_else(|_| att_dir.clone());
    let expected_read_rule = format!("Read(/{}/**)", canon_att_dir.display());
    assert!(
        claude_args
            .windows(2)
            .any(|w| { w[0] == "--allowedTools" && w[1].contains(&expected_read_rule) }),
        "claude NoTools with attachments must scope Read to attachment dir ({expected_read_rule}): {claude_args:?}"
    );
    assert!(
        !claude_args.windows(2).any(|w| {
            w[0] == "--allowedTools" && w[1].split(',').any(|entry| entry.trim() == "Read")
        }),
        "claude NoTools with attachments must not grant bare unscoped Read: {claude_args:?}"
    );
    let claude_prompt = claude_args
        .windows(2)
        .find(|w| w[0] == "-p")
        .map(|w| w[1].as_str())
        .expect("-p prompt");
    assert!(claude_prompt.contains("[Attached files]"));
    assert!(claude_prompt.contains(&png_path.display().to_string()));

    let agy_transport = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "inspect ui",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &attachments,
        extra_readable_dirs: &[],
        cwd: None,
    });
    match agy_transport {
        TurnTransport::AcpSession { spawn, plan } => {
            assert!(
                spawn
                    .args
                    .windows(2)
                    .any(|w| w[0] == "--add-dir" && w[1] == att_dir.display().to_string()),
                "agy must pass --add-dir: {:?}",
                spawn.args
            );
            assert_eq!(plan.attachments.len(), 2);
            assert!(plan.prompt.contains(&png_path.display().to_string()));
        }
        TurnTransport::OneShotCli { .. } => panic!("AGY must produce AcpSession"),
    }

    let bww = ResolvedPermission::for_bot_turn(
        ToolProfile::ReadOnlyExplorer,
        af_desk_server::providers::BotWriteMode::WorkspaceWrite,
        af_desk_server::providers::BotTurnContext::Direct,
    );
    let bww_root =
        std::env::temp_dir().join(format!("af-bww-conf-{}", af_desk_db::write::new_uuid()));
    let bww_ws_dir = bww_root.join("bot-ws");
    let bww_staged_dir = bww_root.join("bot-staged");
    fs::create_dir_all(&bww_ws_dir).expect("bww ws dir");
    fs::create_dir_all(&bww_staged_dir).expect("bww staged dir");
    let canon_bww_ws = fs::canonicalize(&bww_ws_dir).unwrap_or_else(|_| bww_ws_dir.clone());
    let canon_bww_staged =
        fs::canonicalize(&bww_staged_dir).unwrap_or_else(|_| bww_staged_dir.clone());
    let claude_bww = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "build landing page",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: std::slice::from_ref(&bww_staged_dir),
        cwd: Some(bww_ws_dir.as_path()),
    });
    let claude_bww_args = &claude_bww.spawn_spec().args;
    assert!(
        claude_bww_args.windows(2).any(|w| {
            w[0] == "--tools" && w[1] == "Read,Edit,Write,Glob,Grep,WebSearch,WebFetch"
        })
    );
    assert!(
        claude_bww_args
            .windows(2)
            .any(|w| w[0] == "--permission-mode" && w[1] == "dontAsk"),
        "claude BotWorkspaceWrite must use dontAsk: {claude_bww_args:?}"
    );
    assert!(
        !claude_bww_args
            .windows(2)
            .any(|w| w[0] == "--permission-mode" && w[1] == "acceptEdits"),
        "claude BotWorkspaceWrite must never emit acceptEdits: {claude_bww_args:?}"
    );
    let bww_allowed = claude_bww_args
        .windows(2)
        .find(|w| w[0] == "--allowedTools")
        .map(|w| w[1].as_str())
        .expect("bww allowedTools");
    for tool in ["Read", "Edit", "Write", "Glob", "Grep"] {
        let expected = format!("{tool}(/{}/**)", canon_bww_ws.display());
        assert!(
            bww_allowed.split(',').any(|r| r == expected),
            "claude BotWorkspaceWrite must scope {tool} to ws ({expected}): {bww_allowed}"
        );
    }
    let expected_staged_read = format!("Read(/{}/**)", canon_bww_staged.display());
    assert!(
        bww_allowed.split(',').any(|r| r == expected_staged_read),
        "claude BotWorkspaceWrite must allow Read on staged dir ({expected_staged_read}): {bww_allowed}"
    );
    assert!(
        !bww_allowed
            .split(',')
            .any(|r| matches!(r.trim(), "Read" | "Edit" | "Write" | "Glob" | "Grep")),
        "claude BotWorkspaceWrite must never grant bare unscoped file tools: {bww_allowed}"
    );
    assert!(!claude_bww_args.iter().any(|a| a.contains("Bash")));

    let claude_bww_no_cwd = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "build landing page",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let no_cwd_allowed = claude_bww_no_cwd
        .spawn_spec()
        .args
        .windows(2)
        .find(|w| w[0] == "--allowedTools")
        .map(|w| w[1].as_str())
        .expect("no_cwd allowedTools");
    assert!(
        !no_cwd_allowed.contains("Write(") && !no_cwd_allowed.contains("Edit("),
        "claude BotWorkspaceWrite without cwd must fail closed: {no_cwd_allowed}"
    );
    let _ = fs::remove_dir_all(&bww_root);

    let claude_url = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "summarize https://example.com/spec",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let claude_url_args = &claude_url.spawn_spec().args;
    assert!(
        claude_url_args
            .windows(2)
            .any(|w| w[0] == "--tools" && w[1].contains("WebFetch"))
    );

    let codex_bww = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "build landing page",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let codex_bww_args = &codex_bww.spawn_spec().args;
    assert_eq!(codex_bww_args[0], "--search");
    assert!(
        codex_bww_args
            .windows(2)
            .any(|w| w[0] == "-c" && w[1] == "sandbox_mode=\"workspace-write\"")
    );
    assert!(
        codex_bww_args
            .windows(2)
            .any(|w| w[0] == "-c" && w[1] == "approval_policy=\"never\"")
    );
    assert!(
        codex_bww_args
            .windows(2)
            .any(|w| w[0] == "-c" && w[1] == "sandbox_workspace_write.network_access=false")
    );

    let agy_bww = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "build landing page",
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    match agy_bww {
        TurnTransport::AcpSession { spawn, .. } => {
            assert!(spawn.args.iter().any(|a| a == "--sandbox"));
        }
        other => panic!("expected AcpSession for AGY BotWorkspaceWrite, got {other:?}"),
    }
}

#[tokio::test]
async fn agy_t3_not_text_only_one_shot_and_ignores_text_routing_tags() {
    struct CountingOneShotExecutor {
        calls: std::sync::atomic::AtomicUsize,
    }
    impl TextOnlyModelExecutor for CountingOneShotExecutor {
        fn invoke_one_shot(
            &self,
            target: &TextOnlyProviderTarget,
            _request: &ModelOneShotRequest,
        ) -> Result<ModelOneShotResponse, &'static str> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(ModelOneShotResponse {
                prose: format!("ok:{}", target.provider_id),
                tool_call: None,
            })
        }
    }

    let agy_caps = SupportedProvider::Agy.descriptor().capabilities;
    assert!(
        !agy_caps.text_only_one_shot,
        "agy descriptor must declare text_only_one_shot = false (T3)"
    );
    assert_eq!(
        agy_caps.bot_routing,
        BotRouting::DeskMcpTools,
        "agy descriptor must declare BotRouting::DeskMcpTools (T3 / ADR-0011)"
    );
    assert_eq!(
        SupportedProvider::from_id("antigravity"),
        Ok(SupportedProvider::Agy),
        "antigravity alias must resolve to SupportedProvider::Agy"
    );
    assert!(!provider_capabilities_for_harness("agy").text_only_one_shot);
    assert!(!provider_capabilities_for_harness("antigravity").text_only_one_shot);
    assert!(provider_capabilities_for_harness("claude").text_only_one_shot);

    let one_shot_req = ModelOneShotRequest {
        instructions_md: "summary".to_string(),
        user_prompt: "summarize".to_string(),
        tool_mode: "none",
        stream: false,
        allowed_mcp_tools: Vec::new(),
        optional_mcp_tools: None,
        required_capabilities: vec!["textOnlyOneShot"],
    };
    let agy_exec = CountingOneShotExecutor {
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let agy_one_shot = execute_text_only_one_shot(
        &agy_exec,
        &[TextOnlyProviderTarget {
            provider_id: "agy".to_string(),
            capabilities: provider_capabilities_for_harness("agy"),
        }],
        &one_shot_req,
    );
    assert_eq!(agy_one_shot, Err("capability_unavailable"));
    assert_eq!(agy_exec.calls.load(std::sync::atomic::Ordering::SeqCst), 0);

    let claude_exec = CountingOneShotExecutor {
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let claude_one_shot = execute_text_only_one_shot(
        &claude_exec,
        &[TextOnlyProviderTarget {
            provider_id: "claude".to_string(),
            capabilities: provider_capabilities_for_harness("claude"),
        }],
        &one_shot_req,
    );
    assert_eq!(
        claude_one_shot,
        Ok(ModelOneShotResponse {
            prose: "ok:claude".to_string(),
            tool_call: None,
        })
    );
    assert_eq!(
        claude_exec.calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );

    let subagent_tag_payload = r#"<subagent_plan>{"tasks":[{"slot":0,"task":"DELEGATE_PROBE"}]}</subagent_plan>DIRECT_REPLY"#;
    let room_ask_payload = r#"ROOM_REPLY<handoff to="bot-target" brief="FORWARD_PROBE"/><room_control action="ask_owner" reason="ASK_PROBE"/><handoff_summary>SUMMARY_PROBE</handoff_summary>"#;
    let room_handoff_payload = r#"ROOM_REPLY<handoff to="bot-target" brief="FORWARD_PROBE"/><handoff_summary>SUMMARY_PROBE</handoff_summary>"#;

    let subagent_json_str = serde_json::to_string(subagent_tag_payload).expect("json escape");
    let room_ask_json_str = serde_json::to_string(room_ask_payload).expect("json escape");
    let room_handoff_json_str = serde_json::to_string(room_handoff_payload).expect("json escape");

    let root = unique_temp_dir("agy-t3-no-text-loop");
    let non_agy_call_log = root.join("non-agy-calls.log");
    let fake_bin = root.join("fake-provider");
    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"mcpCapabilities\":{{\"http\":true}}}}}}}}" ;;
      *'"method":"session/new"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"agy-t3-1\",\"modes\":{{\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}}}}}}" ;;
      *'"method":"session/set_mode"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"modeId\":\"plan\"}}}}" ;;
      *'"method":"session/prompt"'*)
        case "$line" in
          *'T3_SUBAGENT_TAG_TEST'*)
            printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-t3-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":{subagent_json}}}}}}}}}' ;;
          *'T3_ROOM_ASK_TEST'*)
            printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-t3-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":{room_ask_json}}}}}}}}}' ;;
          *'T3_ROOM_HANDOFF_TEST'*)
            printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-t3-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":{room_handoff_json}}}}}}}}}' ;;
          *)
            printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-t3-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY_FALLBACK"}}}}}}}}' ;;
        esac
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\",\"usage\":{{\"inputTokens\":10,\"outputTokens\":5}}}}}}" ;;
      *'"method":"session/close"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}"
        exit 0 ;;
      *)
        if [ -n "$id" ]; then
          printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}"
        fi ;;
    esac
  done
  exit 0
fi
all_args="$*"
case "$all_args" in
  *'SUBAGENT_FINDING_OK'*)
    printf 'synthesis\n' >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":"SYNTHESIZED_REPLY_OK"}}' ;;
  *'DELEGATE_PROBE'*)
    printf 'subagent-executed\n' >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":"SUBAGENT_FINDING_OK"}}' ;;
  *'T3_CTRL_SUBAGENT_TAG'*)
    printf 'ctrl-bot-plan\n' >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":{subagent_json}}}' ;;
  *'FORWARD_PROBE'*|*'ROOM_REPLY'*)
    printf 'room-target-executed\n' >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":"TARGET_BOT_REPLY_OK"}}' ;;
  *'T3_CTRL_ROOM_ASK'*)
    printf 'ctrl-room-ask\n' >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":{room_ask_json}}}' ;;
  *'T3_CTRL_ROOM_HANDOFF'*)
    printf 'ctrl-room-handoff\n' >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":{room_handoff_json}}}' ;;
  *)
    printf 'other:%s\n' "$all_args" >> "{log_path}"
    printf '%s\n' '{{"type":"result","result":"CLAUDE_FALLBACK"}}' ;;
esac
"#,
        subagent_json = subagent_json_str,
        room_ask_json = room_ask_json_str,
        room_handoff_json = room_handoff_json_str,
        log_path = non_agy_call_log.display(),
    );
    write_executable(&fake_bin, &script);

    let srv = spawn_test_server(&root, None).await;
    srv.set_test_provider_bin(Some(fake_bin));
    let port = srv.port();

    let shared_subagent_config = json!({
        "mode": "manual",
        "maxConcurrency": 1,
        "failoverOnLimit": false,
        "subAgents": [
            { "harness": "claude", "model": "claude-sonnet-5-5", "role": "조사" }
        ]
    });

    let (st, created_bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "agy-t3-bot",
            "slug": "agy-t3-bot",
            "displayName": "AGY T3 Bot",
            "agentHarness": "agy",
            "writeMode": "workspace_write",
            "subagentConfig": shared_subagent_config.clone()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");

    let (st, ctrl_bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "claude-ctrl-bot",
            "slug": "claude-ctrl-bot",
            "displayName": "Claude Control Bot",
            "agentHarness": "claude",
            "subagentConfig": shared_subagent_config
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ctrl_bot}");

    let (st, target_bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-target",
            "slug": "bot-target",
            "displayName": "Target Bot",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{target_bot}");

    let wait_bot_reply = |bot_id: &'static str| async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (st, body) = http_req(
                port,
                Method::GET,
                &format!("/api/bots/{bot_id}/messages"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let msgs = body["messages"].as_array().expect("bot messages array");
            if msgs.len() >= 2
                && (msgs[1]["isFinal"].as_bool() == Some(true)
                    || matches!(
                        msgs[1]["phase"].as_str(),
                        Some("done" | "error" | "cancelled")
                    ))
            {
                return body;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {bot_id} reply: {body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };

    let wait_room_terminal = |room_id: &'static str| async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (st, body) =
                http_req(port, Method::GET, &format!("/api/rooms/{room_id}"), None).await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let state = body["state"].as_str().unwrap_or("");
            if matches!(
                state,
                "COMPLETED" | "AWAITING_OWNER" | "FAILED" | "HALTED_LOOP" | "HALTED_BUDGET"
            ) {
                return body;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for room {room_id}: {body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };

    let (st, sent_bot) = http_req(
        port,
        Method::POST,
        "/api/bots/agy-t3-bot/messages",
        Some(json!({ "content": "T3_SUBAGENT_TAG_TEST" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sent_bot}");

    let bot_chat = wait_bot_reply("agy-t3-bot").await;
    let bot_reply = &bot_chat["messages"][1];
    assert_eq!(bot_reply["phase"], "done", "{bot_chat}");
    assert_eq!(bot_reply["isFinal"], true, "{bot_chat}");
    assert!(
        bot_reply["content"]
            .as_str()
            .is_some_and(|c| c.contains("<subagent_plan>") && c.contains("DIRECT_REPLY")),
        "agy text tags must stay literal without triggering delegation: {bot_chat}"
    );
    let agy_delegated_events: Vec<&Value> = bot_reply["toolEvents"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|ev| ev["kind"] == "subagent" && ev["summary"] != "직접 응답")
                .collect()
        })
        .unwrap_or_default();
    assert!(
        agy_delegated_events.is_empty(),
        "agy <subagent_plan> text tag must not delegate: {agy_delegated_events:?}"
    );
    assert!(
        !non_agy_call_log.exists(),
        "subagent CLI must never be invoked from agy text tag"
    );

    let (st, created_room) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "room-agy-ask",
            "name": "AGY T3 Ask Room",
            "mode": "pipeline",
            "memberBotIds": ["agy-t3-bot", "bot-target"],
            "maxHops": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_room}");

    let (st, sent_room) = http_req(
        port,
        Method::POST,
        "/api/rooms/room-agy-ask/messages",
        Some(json!({
            "content": "T3_ROOM_ASK_TEST",
            "replyTarget": { "mode": "bot", "botId": "agy-t3-bot" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_room}");

    let agy_room_ask = wait_room_terminal("room-agy-ask").await;
    assert_eq!(
        agy_room_ask["state"], "COMPLETED",
        "agy <room_control> tag must not trigger AWAITING_OWNER: {agy_room_ask}"
    );
    let agy_room_msgs = agy_room_ask["messages"].as_array().expect("room messages");
    assert_eq!(
        agy_room_msgs.len(),
        2,
        "agy <handoff> tag must not forward to bot-target: {agy_room_ask}"
    );
    assert!(agy_room_msgs[1]["handoffTo"].is_null(), "{agy_room_ask}");
    assert!(
        agy_room_msgs[1]["handoffSummary"].is_null(),
        "{agy_room_ask}"
    );
    assert!(
        agy_room_msgs[1]["content"].as_str().is_some_and(|c| {
            c.contains("<handoff ")
                && c.contains("<room_control ")
                && c.contains("<handoff_summary>")
                && c.contains("ROOM_REPLY")
        }),
        "agy room text tags must remain literal: {agy_room_ask}"
    );

    let (st, created_room_ho) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "room-agy-handoff",
            "name": "AGY T3 Handoff Room",
            "mode": "pipeline",
            "memberBotIds": ["agy-t3-bot", "bot-target"],
            "maxHops": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_room_ho}");

    let (st, sent_room_ho) = http_req(
        port,
        Method::POST,
        "/api/rooms/room-agy-handoff/messages",
        Some(json!({
            "content": "T3_ROOM_HANDOFF_TEST",
            "replyTarget": { "mode": "bot", "botId": "agy-t3-bot" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_room_ho}");

    let agy_room_ho = wait_room_terminal("room-agy-handoff").await;
    assert_eq!(agy_room_ho["state"], "COMPLETED", "{agy_room_ho}");
    let agy_ho_msgs = agy_room_ho["messages"].as_array().expect("msgs");
    assert_eq!(
        agy_ho_msgs.len(),
        2,
        "agy <handoff>-only tag must not forward to bot-target: {agy_room_ho}"
    );
    assert!(agy_ho_msgs[1]["handoffTo"].is_null(), "{agy_room_ho}");
    assert!(agy_ho_msgs[1]["handoffSummary"].is_null(), "{agy_room_ho}");
    assert!(
        agy_ho_msgs[1]["content"].as_str().is_some_and(|c| {
            c.contains("<handoff ") && c.contains("<handoff_summary>") && c.contains("ROOM_REPLY")
        }),
        "agy <handoff> and <handoff_summary> tags must remain literal: {agy_room_ho}"
    );
    assert!(
        !non_agy_call_log.exists(),
        "non-agy CLI must never be invoked from any agy text tags"
    );

    let (st, created_pipe_ctrl) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "room-claude-pipe-ctrl",
            "name": "Claude Pipeline Control Room",
            "mode": "pipeline",
            "memberBotIds": ["claude-ctrl-bot", "bot-target"],
            "maxHops": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_pipe_ctrl}");

    let (st, sent_pipe_ctrl) = http_req(
        port,
        Method::POST,
        "/api/rooms/room-claude-pipe-ctrl/messages",
        Some(json!({
            "content": "T3_CTRL_ROOM_ASK",
            "replyTarget": { "mode": "bot", "botId": "claude-ctrl-bot" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_pipe_ctrl}");

    let ctrl_pipe = wait_room_terminal("room-claude-pipe-ctrl").await;
    assert_eq!(
        ctrl_pipe["messages"][1]["handoffSummary"], "SUMMARY_PROBE",
        "positive control: identical pipeline replyTarget payload on ResponseTags must parse <handoff_summary>: {ctrl_pipe}"
    );
    assert!(
        ctrl_pipe["messages"][1]["content"]
            .as_str()
            .is_some_and(|c| {
                c.contains("ROOM_REPLY")
                    && !c.contains("<handoff ")
                    && !c.contains("<room_control ")
                    && !c.contains("<handoff_summary>")
            }),
        "positive control: ResponseTags room must strip routing tags: {ctrl_pipe}"
    );

    let (st, sent_ctrl_bot) = http_req(
        port,
        Method::POST,
        "/api/bots/claude-ctrl-bot/messages",
        Some(json!({ "content": "T3_CTRL_SUBAGENT_TAG" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sent_ctrl_bot}");

    let ctrl_chat = wait_bot_reply("claude-ctrl-bot").await;
    let ctrl_reply = &ctrl_chat["messages"][1];
    assert_eq!(ctrl_reply["phase"], "done", "{ctrl_chat}");
    let ctrl_delegated_events: Vec<&Value> = ctrl_reply["toolEvents"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|ev| ev["kind"] == "subagent" && ev["summary"] != "직접 응답")
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !ctrl_delegated_events.is_empty(),
        "positive control: identical <subagent_plan> payload on ResponseTags provider must delegate: {ctrl_chat}"
    );
    let log_after_subagent = fs::read_to_string(&non_agy_call_log).expect("non-agy call log");
    assert!(
        log_after_subagent.contains("subagent-executed"),
        "positive control: subagent CLI must actually run for ResponseTags bot: {log_after_subagent}"
    );

    let (st, created_ctrl_ask) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "room-claude-ask",
            "name": "Claude Control Ask Room",
            "mode": "coordinator",
            "coordinatorBotId": "claude-ctrl-bot",
            "memberBotIds": ["claude-ctrl-bot", "bot-target"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_ctrl_ask}");

    let (st, sent_ctrl_ask) = http_req(
        port,
        Method::POST,
        "/api/rooms/room-claude-ask/messages",
        Some(json!({ "content": "T3_CTRL_ROOM_ASK" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_ctrl_ask}");

    let ctrl_room_ask = wait_room_terminal("room-claude-ask").await;
    assert_eq!(
        ctrl_room_ask["state"], "AWAITING_OWNER",
        "positive control: identical <room_control action=ask_owner/> on ResponseTags must enter AWAITING_OWNER: {ctrl_room_ask}"
    );
    assert_eq!(
        ctrl_room_ask["messages"][1]["handoffSummary"], "SUMMARY_PROBE",
        "positive control: identical <handoff_summary> on ResponseTags must parse: {ctrl_room_ask}"
    );
    assert!(
        ctrl_room_ask["messages"][1]["content"]
            .as_str()
            .is_some_and(|c| {
                c.contains("ROOM_REPLY")
                    && !c.contains("<handoff ")
                    && !c.contains("<room_control ")
                    && !c.contains("<handoff_summary>")
            }),
        "positive control: ResponseTags coordinator ask must strip routing tags: {ctrl_room_ask}"
    );

    let (st, created_ctrl_ho) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "room-claude-handoff",
            "name": "Claude Control Handoff Room",
            "mode": "coordinator",
            "coordinatorBotId": "claude-ctrl-bot",
            "memberBotIds": ["claude-ctrl-bot", "bot-target"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_ctrl_ho}");

    let (st, sent_ctrl_ho) = http_req(
        port,
        Method::POST,
        "/api/rooms/room-claude-handoff/messages",
        Some(json!({ "content": "T3_CTRL_ROOM_HANDOFF" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_ctrl_ho}");

    let ctrl_room_ho = wait_room_terminal("room-claude-handoff").await;
    assert_eq!(ctrl_room_ho["state"], "COMPLETED", "{ctrl_room_ho}");
    let ctrl_ho_msgs = ctrl_room_ho["messages"].as_array().expect("ctrl ho msgs");
    assert!(
        ctrl_ho_msgs.len() >= 3,
        "positive control: identical <handoff> payload on ResponseTags must forward to bot-target: {ctrl_room_ho}"
    );
    assert_eq!(ctrl_ho_msgs[1]["handoffTo"], "bot-target", "{ctrl_room_ho}");
    assert_eq!(
        ctrl_ho_msgs[1]["handoffSummary"], "SUMMARY_PROBE",
        "{ctrl_room_ho}"
    );
    assert!(
        ctrl_ho_msgs[1]["content"].as_str().is_some_and(|c| {
            c.contains("ROOM_REPLY") && !c.contains("<handoff ") && !c.contains("<handoff_summary>")
        }),
        "positive control: ResponseTags coordinator handoff must strip routing tags: {ctrl_room_ho}"
    );
    assert_eq!(
        ctrl_ho_msgs[2]["senderBotId"], "bot-target",
        "{ctrl_room_ho}"
    );
    let log_after_room = fs::read_to_string(&non_agy_call_log).expect("non-agy call log");
    assert!(
        log_after_room.contains("room-target-executed"),
        "positive control: bot-target CLI must actually run for ResponseTags handoff: {log_after_room}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
