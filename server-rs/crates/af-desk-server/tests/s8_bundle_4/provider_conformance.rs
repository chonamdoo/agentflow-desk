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
use af_desk_server::agy_acp::{AcpDialect, permission_outcome_for_policy};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::{
    AccountRuntimeEnv, BotRouting, EffectiveInstructions, IsolationScope, LoginVerification,
    ResolvedPermission, SessionWorkItemsMcpAttachment, SupportedProvider, TurnInstructions,
    TurnOutput, TurnRequest, TurnTransport, all_provider_dtos,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use af_desk_server::setup_status::{SetupProbeEnv, login_command_spec};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "../support/archived_turns.rs"]
mod archived_turns;
use super::fake_provider;

use fake_provider::{FakeCliMode, FakeCliSpec, build_universal_fake_cli};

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
    spawn_test_server_in(root, isolate_setup_path, HostMode::Normal).await
}

async fn spawn_test_server_in(
    root: &Path,
    isolate_setup_path: Option<PathBuf>,
    host_mode: HostMode,
) -> RunningServer {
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
        enable_ssh_attach: false,
        host_mode,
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
        service_tier: None,
        autonomy: autonomy.to_string(),
        effective_autonomy: None,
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
        pinned_at: None,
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
    SessionSystemPromptEveryTurn,
    FirstTurnPromptOnly,
    FirstTurnPromptWithFallback,
}

fn expected_instruction_delivery(provider: SupportedProvider) -> ExpectedInstructionDelivery {
    match provider {
        SupportedProvider::Claude => ExpectedInstructionDelivery::FlagAppendSystemPromptEveryTurn,
        SupportedProvider::Grok => ExpectedInstructionDelivery::SessionSystemPromptEveryTurn,
        SupportedProvider::Codex => ExpectedInstructionDelivery::FirstTurnPromptOnly,
        SupportedProvider::Agy => ExpectedInstructionDelivery::FirstTurnPromptWithFallback,
        #[cfg(feature = "synthetic-provider")]
        SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
            ExpectedInstructionDelivery::FirstTurnPromptOnly
        }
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
        ExpectedInstructionDelivery::SessionSystemPromptEveryTurn => {
            let TurnTransport::AcpSession { plan, .. } = transport else {
                panic!("grok must use AcpSession");
            };
            let AcpDialect::Grok { system_prompt, .. } = &plan.dialect else {
                panic!("grok must use its own ACP dialect");
            };
            assert!(
                system_prompt
                    .as_deref()
                    .is_some_and(|text| text.contains(needle)),
                "grok system prompt must contain {needle}"
            );
        }
        ExpectedInstructionDelivery::FirstTurnPromptOnly => {
            let spec = transport.spawn_spec();
            let last_arg = spec.input.as_deref().expect("codex prompt input");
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
            service_tier: None,
            instructions: &turn_instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        let launched = match &first {
            TurnTransport::OneShotCli { dialect, .. } => TurnOutput::Stream(*dialect),
            TurnTransport::AcpSession { .. } => TurnOutput::AcpEvents,
        };
        assert_eq!(
            launched,
            provider.descriptor().turn.output,
            "{}",
            provider.id()
        );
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
            service_tier: None,
            instructions: &turn_instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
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
                                .any(|w| w == ["--tools", "Read,Grep,Glob,WebSearch,WebFetch"])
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
                        for required in ["WebSearch", "WebFetch"] {
                            assert!(
                                allowed.split(',').any(|r| r == required),
                                "missing {required} in {allowed}"
                            );
                        }
                        for forbidden in ["Edit", "Write", "Bash"] {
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
                    if isolation == IsolationScope::Session {
                        assert!(
                            spec.args
                                .windows(2)
                                .any(|w| w == ["--permission-mode", "acceptEdits"])
                        );
                        assert!(
                            spec.args
                                .windows(2)
                                .any(|w| w == ["--permission-prompt-tool", "stdio"])
                        );
                    } else {
                        assert!(
                            spec.args
                                .windows(2)
                                .any(|w| w == ["--permission-mode", "auto"])
                        );
                    }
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
            for off in [
                "features.shell_tool=false",
                "features.unified_exec=false",
                "features.view_image=false",
                "features.image_generation=false",
                "agents.enabled=false",
                "features.multi_agent_v2=false",
                "web_search=\"disabled\"",
            ] {
                assert_eq!(
                    spec.args.windows(2).any(|w| w == ["-c", off]),
                    profile == ToolProfile::NoTools,
                    "codex {profile:?} {policy:?} {isolation:?} {off}: {:?}",
                    spec.args
                );
            }
            match profile {
                ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--sandbox", "read-only"])
                    );
                }
                ToolProfile::WriteWorker => {
                    let expect_read_only = policy == TurnPermissionPolicy::Supervised
                        && isolation != IsolationScope::AfWorker;
                    assert_eq!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--sandbox", "read-only"]),
                        expect_read_only
                    );
                }
            }
            match policy {
                TurnPermissionPolicy::ReadOnly => {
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
                TurnPermissionPolicy::Supervised => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--sandbox", "read-only"])
                    );
                    assert!(spec.args.iter().any(|a| a == "approval_policy=\"never\""));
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
        SupportedProvider::Grok => {
            for pair in [["--permission-mode", "default"], ["--sandbox", "workspace"]] {
                assert!(
                    spec.args.windows(2).any(|w| w == pair),
                    "grok {profile:?} {policy:?} args={:?}",
                    spec.args
                );
            }
            let denied: Vec<&str> = spec
                .args
                .windows(2)
                .filter(|w| w[0] == "--deny")
                .map(|w| w[1].as_str())
                .collect();
            let is_no_tools =
                profile == ToolProfile::NoTools || policy == TurnPermissionPolicy::UnattendedReject;
            let expected: &[&str] = if is_no_tools {
                &["*"]
            } else if profile == ToolProfile::ReadOnlyExplorer
                || policy == TurnPermissionPolicy::ReadOnly
            {
                &["Bash", "Edit", "MCPTool"]
            } else if policy == TurnPermissionPolicy::BotWorkspaceWrite {
                &["Bash", "MCPTool"]
            } else {
                &[]
            };
            assert_eq!(denied, expected, "grok {profile:?} {policy:?}");
            assert_eq!(
                spec.args.iter().any(|a| a == "--disable-web-search"),
                is_no_tools,
                "grok --disable-web-search {profile:?} {policy:?} args={:?}",
                spec.args
            );
        }
        #[cfg(feature = "synthetic-provider")]
        SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
            assert!(spec.args.iter().any(|a| a == "--no-tools"));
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
                service_tier: None,
                instructions: &empty_instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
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
            if provider == SupportedProvider::Codex
                && expected_policy == TurnPermissionPolicy::Supervised
            {
                let resume_transport = provider.launch(&TurnRequest {
                    prompt: "check resume",
                    resume_token: Some("codex-resume-thread-1"),
                    model: None,
                    effort: None,
                    service_tier: None,
                    instructions: &empty_instructions,
                    handoff_context: None,
                    permission: perm,
                    isolation: IsolationScope::Session,
                    account_env: &env,
                    routing: None,
                    readonly_mcp: None,
                    session_work_items_mcp: None,
                    lsp_bridge_mcp: None,
                    inline_report_mcp: None,
                    fallback_todo_mcp: None,
                    secret_request_mcp: None,
                    skill_mcp: None,
                    external_mcp: None,
                    attachments: &[],
                    extra_readable_dirs: &[],
                    cwd: None,
                });
                let resume_args = &resume_transport.spawn_spec().args;
                assert!(
                    resume_args
                        .windows(2)
                        .any(|w| w == ["-c", "sandbox_mode=\"read-only\""]),
                    "codex supervised resume must pass -c sandbox_mode=\"read-only\": {resume_args:?}"
                );
                assert!(
                    resume_args
                        .windows(2)
                        .any(|w| w == ["-c", "approval_policy=\"never\""]),
                    "codex supervised resume must pass -c approval_policy=\"never\": {resume_args:?}"
                );
                assert!(
                    !resume_args.iter().any(|a| a == "--sandbox"
                        || a == "--dangerously-bypass-approvals-and-sandbox"
                        || a.contains("sandbox_mode=\"workspace-write\"")),
                    "codex supervised resume must not widen sandbox or pass fresh --sandbox: {resume_args:?}"
                );
            }
        }

        let ro_bot = ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer);
        assert_eq!(ro_bot.profile(), ToolProfile::ReadOnlyExplorer);
        assert_eq!(ro_bot.policy(), TurnPermissionPolicy::ReadOnly);
        let ro_bot_transport = provider.launch(&TurnRequest {
            prompt: "bot readonly pass",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &empty_instructions,
            handoff_context: None,
            permission: ro_bot,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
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
            service_tier: None,
            instructions: &empty_instructions,
            handoff_context: None,
            permission: bot_clamped,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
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

        for (autonomy, level, expected_worker_policy) in [
            (
                "full",
                af_protocol::policy::AutonomyLevel::Full,
                TurnPermissionPolicy::FullBypass,
            ),
            (
                "auto",
                af_protocol::policy::AutonomyLevel::WorkspaceAuto,
                TurnPermissionPolicy::WorkspaceAutoEdit,
            ),
            (
                "supervised",
                af_protocol::policy::AutonomyLevel::Supervised,
                TurnPermissionPolicy::Supervised,
            ),
            (
                "read_only",
                af_protocol::policy::AutonomyLevel::ReadOnly,
                TurnPermissionPolicy::ReadOnly,
            ),
        ] {
            let explorer = make_session_record(provider.id(), "explorer", autonomy, false, false);
            let perm = ResolvedPermission::from_session_policy(
                &explorer,
                level,
                af_protocol::policy::ApprovalAskPolicy::Owner,
            );
            assert_eq!(perm.profile(), ToolProfile::ReadOnlyExplorer);
            assert_eq!(perm.policy(), TurnPermissionPolicy::ReadOnly);

            let worker = make_session_record(provider.id(), "worker", autonomy, false, false);
            let worker_perm = ResolvedPermission::from_session_policy(
                &worker,
                level,
                af_protocol::policy::ApprovalAskPolicy::Owner,
            );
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
        for (autonomy, level, expected_profile, expected_policy) in [
            (
                "auto",
                af_protocol::policy::AutonomyLevel::WorkspaceAuto,
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
            ),
            (
                "supervised",
                af_protocol::policy::AutonomyLevel::Supervised,
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
            ),
            (
                "read_only",
                af_protocol::policy::AutonomyLevel::ReadOnly,
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
            ),
        ] {
            let unattended = make_session_record(provider.id(), "worker", autonomy, false, true);
            let perm = ResolvedPermission::from_session_policy(
                &unattended,
                level,
                af_protocol::policy::ApprovalAskPolicy::Reject,
            );
            assert!(perm.rejects_interactive_prompts());
            assert_eq!(perm.profile(), expected_profile);
            assert_eq!(perm.policy(), expected_policy);
        }

        for policy in all_policies() {
            let perm = ResolvedPermission::from_parts(ToolProfile::NoTools, policy, true);
            let transport = provider.launch(&TurnRequest {
                prompt: "unattended run",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &empty_instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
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
                SupportedProvider::Grok => {
                    assert!(
                        spec.args
                            .windows(2)
                            .any(|w| w == ["--deny", "Bash"] || w == ["--deny", "*"]),
                        "unattended grok must deny shell commands"
                    );
                }
                #[cfg(feature = "synthetic-provider")]
                SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
                    assert!(spec.args.iter().any(|a| a == "--no-tools"));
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
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn cancel_and_terminal_paths_release_active_turn_slot() {
    let root = unique_temp_dir("turn-lifecycle");
    let futures = SupportedProvider::ALL.iter().copied().map(|provider| {
        let provider_root = root.join(provider.id());
        async move {
            let pid = provider.id();
            let repo_dir = provider_root.join("repo");
            fs::create_dir_all(&repo_dir).expect("repo dir");
            let srv = spawn_test_server(&provider_root, None).await;
            let port = srv.port();

            let slow_pid = provider_root.join(format!("slow-{pid}.pid"));
            let slow_gc_pid = provider_root.join(format!("slow-{pid}-gc.pid"));
            let slow_bin = provider_root.join(format!("slow-{pid}"));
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
                    "provider": pid,
                    "text": "slow task",
                    "cwd": repo_dir.display().to_string()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{pid} slow create: {created}");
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
                    "{pid} slow CLI did not write child/grandchild pid files"
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            let pgid_target = format!("-{child_pid}");
            assert!(
                Command::new("/bin/kill")
                    .args(["-0", &grandchild_pid])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success()),
                "{pid} grandchild {grandchild_pid} must be alive before interrupt"
            );
            assert!(
                Command::new("/bin/kill")
                    .args(["-0", "--", &pgid_target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success()),
                "{pid} pgid {pgid_target} must be alive before interrupt"
            );

            let (int_st, int_body) = http_req(
                port,
                Method::POST,
                &format!("/api/sessions/{slow_sid}/interrupt"),
                Some(json!({})),
            )
            .await;
            assert_eq!(int_st, StatusCode::OK, "{pid} interrupt: {int_body}");
            assert_eq!(int_body["status"], "idle", "{pid} interrupt status");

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
                    "{pid} processes still alive after interrupt (child={child_alive}, grandchild={grandchild_alive}, pgid={pgid_alive})"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let slow_snap = wait_for_session_idle_and_slot_release(&srv, &slow_sid).await;
            assert_eq!(slow_snap["session"]["status"], "idle", "{pid} slow snap");
            assert_eq!(srv.active_turn_count(), 0, "{pid} slow active turns");

            let ok_bin = provider_root.join(format!("ok-{pid}"));
            build_universal_fake_cli(&ok_bin, &FakeCliSpec::default());
            srv.set_test_provider_bin(Some(ok_bin));
            let (st, ok_created) = http_req(
                port,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": pid,
                    "text": "complete cleanly",
                    "cwd": repo_dir.display().to_string()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{pid} ok create: {ok_created}");
            let ok_sid = ok_created["sessionId"]
                .as_str()
                .expect("ok sid")
                .to_string();
            let ok_snap = wait_for_session_idle_and_slot_release(&srv, &ok_sid).await;
            assert_eq!(ok_snap["session"]["status"], "idle", "{pid} ok snap");
            assert_eq!(srv.active_turn_count(), 0, "{pid} ok active turns");

            let fail_bin = provider_root.join(format!("fail-{pid}"));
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
                    "provider": pid,
                    "text": "fail with exit 17",
                    "cwd": repo_dir.display().to_string()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{pid} fail create: {fail_created}");
            let fail_sid = fail_created["sessionId"]
                .as_str()
                .expect("fail sid")
                .to_string();
            let fail_snap = wait_for_session_idle_and_slot_release(&srv, &fail_sid).await;
            assert_eq!(fail_snap["session"]["status"], "idle", "{pid} fail snap");
            assert_eq!(fail_snap["turns"][0]["status"], "failed", "{pid} fail turn");
            assert_eq!(
                fail_snap["items"][1]["item"]["kind"], "error",
                "{pid} fail item"
            );
            assert_eq!(srv.active_turn_count(), 0, "{pid} fail active turns");

            srv.set_test_provider_bin(Some(provider_root.join("missing-provider-binary")));
            let (st, missing_created) = http_req(
                port,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": pid,
                    "text": "missing binary",
                    "cwd": repo_dir.display().to_string()
                })),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::CREATED,
                "{pid} missing create: {missing_created}"
            );
            let missing_sid = missing_created["sessionId"]
                .as_str()
                .expect("missing sid")
                .to_string();
            let missing_snap = wait_for_session_idle_and_slot_release(&srv, &missing_sid).await;
            assert_eq!(
                missing_snap["session"]["status"], "idle",
                "{pid} missing snap"
            );
            assert_eq!(
                missing_snap["turns"][0]["status"], "failed",
                "{pid} missing turn"
            );
            assert_eq!(
                missing_snap["items"][1]["item"]["kind"], "error",
                "{pid} missing item"
            );
            assert_eq!(
                missing_snap["items"][1]["item"]["error"]["code"], "cli_spawn_failed",
                "{pid} missing error code"
            );
            assert_eq!(srv.active_turn_count(), 0, "{pid} missing active turns");

            drop(srv);
        }
    });
    futures_util::future::join_all(futures).await;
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
        let (timestamp, nonce) = backup_name
            .strip_prefix(&expected_bak_prefix)
            .and_then(|suffix| suffix.split_once('-'))
            .expect("backup file must follow <file>.bak-<unix_ms>-<uuid>");
        assert!(
            !timestamp.is_empty() && timestamp.bytes().all(|b| b.is_ascii_digit()),
            "backup timestamp must be unix_ms digits, got {backup_name}"
        );
        let uuid = uuid::Uuid::parse_str(nonce).expect("backup UUID");
        assert_eq!(uuid.get_version_num(), 4);
        assert_eq!(uuid.to_string(), nonce);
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
        let expected_login = match provider {
            #[cfg(feature = "synthetic-provider")]
            SupportedProvider::SyntheticLocal => None,
            _ => Some((setup.login_command, expected_args)),
        };
        assert_eq!(login_command_spec(provider.id()), expected_login);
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
    for provider in SupportedProvider::ALL {
        let path = format!("/api/providers/{}/history", provider.id());
        let (status, body) = http_req(port, Method::GET, &path, None).await;
        let expected = if provider.descriptor().capabilities.history_hide_enabled() {
            StatusCode::OK
        } else {
            StatusCode::CONFLICT
        };
        assert_eq!(status, expected, "{path}: {body}");
    }

    for (provider, dto) in SupportedProvider::ALL
        .into_iter()
        .zip(snapshot_providers.iter())
    {
        let desc = provider.descriptor();
        let (expected_routing, expected_room_routing) = match provider {
            SupportedProvider::Agy => (BotRouting::DeskMcpTools, BotRouting::DeskMcpTools),
            SupportedProvider::Claude | SupportedProvider::Codex => {
                (BotRouting::ResponseTags, BotRouting::DeskMcpTools)
            }
            SupportedProvider::Grok => (BotRouting::ResponseTags, BotRouting::ResponseTags),
            #[cfg(feature = "synthetic-provider")]
            SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
                (BotRouting::ResponseTags, BotRouting::ResponseTags)
            }
        };
        assert_eq!(desc.capabilities.bot_routing, expected_routing);
        assert!(
            !(desc.capabilities.text_only_one_shot
                && desc.capabilities.display_only_text.is_some())
        );
        if provider == SupportedProvider::Agy {
            assert!(desc.capabilities.supports_display_text(true));
            assert!(!desc.capabilities.text_only_one_shot);
        }
        assert_eq!(desc.capabilities.room_routing, expected_room_routing);
        assert_eq!(
            dto["capabilities"]["routingTools"],
            json!(expected_routing == BotRouting::DeskMcpTools)
        );
        assert_eq!(dto["displayName"], desc.display_name);
        assert_eq!(dto["limitScope"], desc.limit_scope.as_str());
        assert_eq!(dto["usageMode"], desc.capabilities.usage_mode.as_str());
        assert_eq!(
            dto["usageTokens"],
            json!({
                "inputIncludesCacheWrites":
                    desc.capabilities.usage_tokens.input_includes_cache_writes,
                "reasoningOutsideOutput":
                    desc.capabilities.usage_tokens.reasoning_outside_output,
            })
        );
        assert_eq!(dto["minUsageIntervalSecs"], desc.min_usage_interval_secs);
        for (field, declared) in [
            (
                "interactiveQuestion",
                desc.capabilities.interactive_question,
            ),
            ("subagentStop", desc.capabilities.subagent_stop),
            ("historyHide", desc.capabilities.history_hide_enabled()),
            ("hooks", desc.capabilities.hooks),
            ("skillsMcp", provider.supports_skills_mcp()),
            (
                "sessionWorkToolsMcp",
                provider.supports_session_work_tools_mcp(),
            ),
            ("skillSwitches", desc.capabilities.skill_switches),
            ("mcpSse", desc.capabilities.mcp_sse.is_native()),
            (
                "mcpSseInstalls",
                desc.capabilities.mcp_sse.attaches_installs(false),
            ),
        ] {
            assert_eq!(
                dto["capabilities"][field],
                declared,
                "{} {field}",
                provider.id()
            );
        }
        assert_eq!(
            dto["botBindingHarness"],
            provider.provider_id().registration().bot_binding_harness
        );
        assert_eq!(dto["skillsDir"], json!(desc.skills.user_dir));
        assert_eq!(dto["projectSkillsDir"], json!(desc.skills.project_dir));
        assert_eq!(dto["subagentDir"], json!(desc.skills.subagent_dir));
        assert_eq!(dto["subagentFormat"], json!(desc.skills.subagent_format));
        assert_eq!(
            dto["capabilities"]["visualDecision"],
            json!(desc.models.visual_decision)
        );
        assert_eq!(dto["setupLabel"], desc.setup.label);
        assert_eq!(dto["setupSubtitle"], desc.setup.subtitle);
        assert_eq!(
            dto["loginDeferredToSession"],
            match desc.setup.login_verification {
                LoginVerification::CliStatusCommand | LoginVerification::NotRequired => false,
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

    let golden_raw = include_str!("../fixtures/snapshot_providers.golden.json");
    let golden: Value = serde_json::from_str(golden_raw).expect("parse golden fixture");
    let fresh_root = unique_temp_dir("snapshot-golden");
    let fresh_srv = spawn_test_server(&fresh_root, None).await;
    let (fresh_st, fresh_snapshot) =
        http_req(fresh_srv.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(fresh_st, StatusCode::OK);
    let is_synthetic_id = |id: &str| {
        cfg!(feature = "synthetic-provider") && matches!(id, "synthetic" | "synthetic-local")
    };
    let fresh_providers: Vec<&Value> = fresh_snapshot["providers"]
        .as_array()
        .expect("fresh providers array")
        .iter()
        .filter(|p| p["id"].as_str().is_none_or(|id| !is_synthetic_id(id)))
        .collect();
    let golden_providers: Vec<&Value> = golden["providers"]
        .as_array()
        .expect("golden providers array")
        .iter()
        .collect();
    assert_eq!(fresh_providers, golden_providers);
    let dtos_value = serde_json::to_value(
        all_provider_dtos(None, &[])
            .into_iter()
            .filter(|dto| !is_synthetic_id(dto.id.as_str()))
            .collect::<Vec<_>>(),
    )
    .expect("serialize dtos");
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
                LoginVerification::CliStatusCommand | LoginVerification::NotRequired => false,
                LoginVerification::DeferredToSession => true,
            }
        );
        assert_eq!(check["sdkRequired"], desc.setup.sdk_required);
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
                service_tier: None,
                instructions: &empty_instructions,
                handoff_context: None,
                permission,
                isolation: IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: Some(attachment.clone()),
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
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
                SupportedProvider::Grok => {
                    let args = &transport.spawn_spec().args;
                    assert!(!args.iter().any(|a| {
                        a == "--mcp-config" || a.contains("mcp_servers.afdesk_work_items")
                    }));
                }
                #[cfg(feature = "synthetic-provider")]
                SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
                    let args = &transport.spawn_spec().args;
                    assert!(!args.iter().any(|a| {
                        a == "--mcp-config" || a.contains("mcp_servers.afdesk_work_items")
                    }));
                }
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
            service_tier: None,
            instructions: &empty_instructions,
            handoff_context: None,
            permission: attended_readonly,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(attachment.clone()),
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: (!provider.supports_skills_mcp()).then(|| {
                af_desk_server::providers::SkillMcpAttachment {
                    server_name: "isolated_catalog".to_string(),
                    command: PathBuf::from("unused"),
                    args: Vec::new(),
                    allowed_tool_names: vec!["skill_read".to_string()],
                    mcp_config_path: None,
                }
            }),
            external_mcp: None,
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
                        .any(|a| a.contains("mcp__afdesk_work_items__desk_session_work_items_list"))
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
            SupportedProvider::Grok => {
                let TurnTransport::AcpSession { plan, spawn, .. } = &ro_transport else {
                    panic!("expected ACP transport");
                };
                assert!(!provider.todo_tracking_capability().scoped_mcp);
                assert!(!provider.supports_skills_mcp());
                assert!(!provider.supports_session_work_tools_mcp());
                assert!(plan.skill_mcp.is_none() && plan.session_work_items_mcp.is_none());
                assert!(!spawn.env.contains_key(&attachment.token_env_var));
                assert!(!spawn.args.iter().any(|arg| arg.contains(&attachment.url)
                    || arg.contains(&attachment.token)
                    || arg.contains("isolated_catalog")));
                assert!(
                    ro_transport
                        .spawn_spec()
                        .args
                        .windows(2)
                        .any(|w| w == ["--deny", "Edit"])
                );
            }
            #[cfg(feature = "synthetic-provider")]
            SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
                assert!(
                    ro_transport
                        .spawn_spec()
                        .args
                        .iter()
                        .any(|a| a == "--no-tools")
                );
            }
        }
    }
}

#[test]
fn claude_readonly_session_work_items_allowed_tools_use_underscores() {
    let empty_instructions = TurnInstructions::compose(
        None,
        EffectiveInstructions::load(Path::new("/nonexistent-conformance"), None),
    );
    let env = AccountRuntimeEnv::default();
    let attachment = SessionWorkItemsMcpAttachment {
        url: "http://127.0.0.1:4317/mcp".to_string(),
        token: "conformance-wi-ro-token".to_string(),
        server_name: af_desk_server::work_items::SESSION_WORK_ITEMS_MCP_SERVER_NAME.to_string(),
        token_env_var: af_desk_server::work_items::SESSION_WORK_ITEMS_TOKEN_ENV_VAR.to_string(),
        allowed_tool_names: af_desk_server::work_items::SESSION_WORK_ITEMS_MCP_TOOLS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        mcp_config_path: Some(PathBuf::from("/tmp/afdesk-work-items-claude-ro-test.json")),
    };
    let attended_readonly = ResolvedPermission::from_parts(
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
        false,
    );
    let transport = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "readonly work items check",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &empty_instructions,
        handoff_context: None,
        permission: attended_readonly,
        isolation: IsolationScope::Session,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: Some(attachment),
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let args = &transport.spawn_spec().args;
    assert!(
        args.windows(2)
            .any(|w| w[0] == "--permission-mode" && w[1] == "dontAsk"),
        "readonly claude session must keep --permission-mode dontAsk: {args:?}"
    );
    let allowed_idx = args
        .iter()
        .position(|a| a == "--allowedTools")
        .expect("claude readonly session must pass --allowedTools");
    let entries: Vec<&str> = args[allowed_idx + 1]
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    for expected in [
        "mcp__afdesk_work_items__desk_session_work_items_list",
        "mcp__afdesk_work_items__desk_session_work_items_upsert",
        "mcp__afdesk_work_items__desk_session_work_items_transition",
    ] {
        assert!(
            entries.contains(&expected),
            "expected {expected} in --allowedTools, got {entries:?}"
        );
    }
    let work_item_entries: std::collections::BTreeSet<&str> = entries
        .iter()
        .copied()
        .filter(|entry| entry.starts_with("mcp__afdesk_work_items__"))
        .collect();
    let expected_work_item_entries: std::collections::BTreeSet<&str> = [
        "mcp__afdesk_work_items__desk_session_work_items_list",
        "mcp__afdesk_work_items__desk_session_work_items_upsert",
        "mcp__afdesk_work_items__desk_session_work_items_transition",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        work_item_entries, expected_work_item_entries,
        "afdesk_work_items prefix set must be exactly the 3 expected tools: {entries:?}"
    );
    assert!(
        !entries
            .iter()
            .any(|entry| entry.starts_with("mcp__afdesk_work_items__desk.")),
        "dotted work_items names must not remain in --allowedTools: {entries:?}"
    );
    assert!(
        !entries.contains(&"mcp__afdesk_work_items"),
        "server-wide wildcard must not be granted for afdesk_work_items: {entries:?}"
    );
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
            image_number: None,
        },
        af_desk_server::chat_attachments::SavedChatAttachment {
            id: "id2".to_string(),
            name: "notes.txt".to_string(),
            mime_type: "text/plain".to_string(),
            size_bytes: 32,
            path: txt_path.clone(),
            is_image: false,
            image_number: None,
        },
    ];
    let instructions = TurnInstructions::empty();
    let env = AccountRuntimeEnv::default();

    let codex_fresh = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "inspect screenshot",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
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
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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
    assert_eq!(codex_fresh_args.last().map(String::as_str), Some("-"));
    assert!(
        codex_fresh
            .spawn_spec()
            .input
            .as_deref()
            .expect("prompt")
            .contains(&png_path.display().to_string())
    );

    let codex_resume = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "follow up on image",
        resume_token: Some("thread-resume-1"),
        model: None,
        effort: None,
        service_tier: None,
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
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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

    let no_tools_bot = ResolvedPermission::for_bot(ToolProfile::NoTools);
    let no_tools_unattended = ResolvedPermission::from_parts(
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
        true,
    );
    let real_att_root =
        std::env::temp_dir().join(format!("af-prov-conf-att-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&real_att_root).expect("mkdir real att root");
    let real_txt_path = real_att_root.join("id2-notes.txt");
    std::fs::write(&real_txt_path, "sample note").expect("write real txt");
    let real_attachments = vec![
        attachments[0].clone(),
        af_desk_server::chat_attachments::SavedChatAttachment {
            path: real_txt_path.clone(),
            ..attachments[1].clone()
        },
    ];
    let url_prompt = "summarize https://example.com/spec";
    for (prompt, permission, sent, shell_off, web_search_off, attachment_mcp_on) in [
        (
            "describe",
            no_tools_bot,
            &real_attachments[..1],
            true,
            true,
            false,
        ),
        (
            "describe",
            no_tools_bot,
            &real_attachments[..],
            true,
            true,
            true,
        ),
        (
            url_prompt,
            no_tools_bot,
            &real_attachments[..1],
            true,
            false,
            false,
        ),
        (
            url_prompt,
            no_tools_bot,
            &real_attachments[..],
            true,
            false,
            true,
        ),
        (
            url_prompt,
            no_tools_unattended,
            &real_attachments[..],
            true,
            true,
            false,
        ),
    ] {
        let codex_no_tools = SupportedProvider::Codex.launch(&TurnRequest {
            prompt,
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: sent,
            extra_readable_dirs: std::slice::from_ref(&real_att_root),
            cwd: None,
        });
        let args = &codex_no_tools.spawn_spec().args;
        for (off, expected) in [
            ("features.shell_tool=false", shell_off),
            ("features.unified_exec=false", shell_off),
            ("web_search=\"disabled\"", web_search_off),
            ("--search", !web_search_off),
        ] {
            assert_eq!(
                args.iter().any(|arg| arg == off),
                expected,
                "codex NoTools {prompt:?} {:?} {off}: {args:?}",
                permission.policy()
            );
        }
        assert!(
            !args.iter().any(|arg| arg == "--add-dir"),
            "codex NoTools must not pass --add-dir even with extra_readable_dirs: {args:?}"
        );
        assert_eq!(
            args.iter()
                .any(|arg| arg.contains("mcp_servers.afdesk_attachments.enabled_tools=")),
            attachment_mcp_on,
            "codex NoTools {prompt:?} {:?} attachment MCP: {args:?}",
            permission.policy()
        );
    }
    let _ = std::fs::remove_dir_all(&real_att_root);

    let no_tools_request = TurnRequest {
        prompt: "describe image",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &attachments,
        extra_readable_dirs: &[std::path::PathBuf::from("/tmp/unrelated-skills")],
        cwd: None,
    };
    for provider in [SupportedProvider::Agy, SupportedProvider::Grok] {
        let TurnTransport::AcpSession { spawn, plan } = provider.launch(&no_tools_request) else {
            panic!("expected ACP for {provider:?}");
        };
        assert!(plan.extra_readable_dirs.is_empty());
        assert!(
            !spawn
                .args
                .iter()
                .any(|arg| arg.contains("unrelated-skills"))
        );
        assert_eq!(plan.attachments.len(), attachments.len());
        assert!(plan.external_mcp.is_none());
    }
    let claude_no_tools = SupportedProvider::Claude.launch(&no_tools_request);
    let claude_args = &claude_no_tools.spawn_spec().args;
    assert!(
        !claude_args
            .iter()
            .any(|arg| arg.contains("unrelated-skills")),
        "{claude_args:?}"
    );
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
    assert!(claude_args.iter().any(|arg| arg == "-p"));
    let claude_prompt = claude_no_tools
        .spawn_spec()
        .input
        .as_deref()
        .expect("prompt");
    assert!(claude_prompt.contains("[Attached files]"));
    assert!(claude_prompt.contains(&png_path.display().to_string()));

    let agy_transport = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "inspect ui",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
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
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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

    let bww = af_desk_server::providers::resolve_bot_turn_permission(
        af_desk_server::providers::BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: af_desk_server::providers::BotWriteMode::WorkspaceWrite,
            context: af_desk_server::providers::BotTurnContext::Direct,
            cwd_kind: af_desk_server::workspace_isolation::BotCwdKind::Isolated,
        },
    )
    .permission;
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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: bww,
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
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

#[test]
fn claude_bot_allowed_tools_normalizes_external_mcp_tool_names() {
    use af_desk_server::providers::{
        ExternalMcpAttachment, ExternalMcpServer, ExternalMcpTransport,
    };

    let server = |server_name: &str, risk_tier: &str, tools: &[&str]| ExternalMcpServer {
        install_id: format!("install-{server_name}"),
        server_name: server_name.to_string(),
        display_name: server_name.to_string(),
        risk_tier: risk_tier.to_string(),
        discovered_tool_names: tools.iter().map(ToString::to_string).collect(),
        transport: ExternalMcpTransport::Stdio {
            command: "npx".to_string(),
            args: vec![],
            env: Default::default(),
            secret_env_keys: vec![],
            cwd: None,
        },
    };
    let attachment = ExternalMcpAttachment {
        servers: vec![
            server(
                "docs",
                "read_only",
                &["search.docs", "get_issue", "list.v2.items"],
            ),
            server("fs", "mutating_requires_approval", &["write.file"]),
            server("bare", "read_only", &[]),
        ],
        mcp_config_path: None,
    };
    assert_eq!(
        attachment.claude_bot_allowed_tools(),
        vec![
            "mcp__docs__search_docs".to_string(),
            "mcp__docs__get_issue".to_string(),
            "mcp__docs__list_v2_items".to_string(),
            "mcp__bare".to_string(),
        ]
    );
}

const PARITY_BOT_ID: &str = "q6-parity-claude-bot";

async fn stored_disabled_providers(port: u16) -> Value {
    let (st, settings) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{settings}");
    settings["providers"]["disabled"].clone()
}

async fn web_path_toggle(port: u16, provider_id: &str, enabled: bool) -> (StatusCode, Value) {
    let current: Vec<String> = stored_disabled_providers(port)
        .await
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let next: Vec<String> = if enabled {
        current.into_iter().filter(|id| id != provider_id).collect()
    } else if current.iter().any(|id| id == provider_id) {
        current
    } else {
        current
            .into_iter()
            .chain(std::iter::once(provider_id.to_string()))
            .collect()
    };
    web_path_patch_disabled(port, json!(next)).await
}

async fn web_path_patch_disabled(port: u16, disabled: Value) -> (StatusCode, Value) {
    http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": disabled } })),
    )
    .await
}

async fn gpui_path_toggle(port: u16, provider_id: &str, enabled: bool) -> (StatusCode, Value) {
    http_req(
        port,
        Method::PATCH,
        &format!("/api/providers/{provider_id}"),
        Some(json!({ "enabled": enabled })),
    )
    .await
}

fn assert_toggle_ok(label: &str, resp: (StatusCode, Value)) {
    assert_eq!(resp.0, StatusCode::OK, "{label}: {}", resp.1);
}

async fn last_bot_assistant_after(port: u16, before: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, body) = http_req(
            port,
            Method::GET,
            &format!("/api/bots/{PARITY_BOT_ID}/messages"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let assistants: Vec<Value> = body["messages"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|m| m["role"] == "assistant")
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if assistants.len() > before
            && let Some(last) = assistants.last()
            && matches!(last["phase"].as_str(), Some("done" | "failed"))
        {
            return last.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "bot {PARITY_BOT_ID} did not settle: {body}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn bot_assistant_count(port: u16) -> usize {
    let (st, body) = http_req(
        port,
        Method::GET,
        &format!("/api/bots/{PARITY_BOT_ID}/messages"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    body["messages"]
        .as_array()
        .map(|arr| arr.iter().filter(|m| m["role"] == "assistant").count())
        .unwrap_or_default()
}

async fn provider_disable_observation(srv: &RunningServer, repo_dir: &Path) -> Value {
    let port = srv.port();
    let (stored, (snap_st, snapshot), (prov_st, providers), before) = tokio::join!(
        stored_disabled_providers(port),
        http_req(port, Method::GET, "/api/snapshot", None),
        http_req(port, Method::GET, "/api/providers", None),
        bot_assistant_count(port),
    );
    assert_eq!(snap_st, StatusCode::OK, "{snapshot}");
    assert_eq!(prov_st, StatusCode::OK, "{providers}");
    let cwd = repo_dir.display().to_string();
    let sessions_fut =
        futures_util::future::join_all(["claude", "claude-code", "codex"].into_iter().map(
            |requested| {
                let cwd = cwd.clone();
                async move {
                    let (st, created) = http_req(
                        port,
                        Method::POST,
                        "/api/sessions",
                        Some(json!({
                            "provider": requested,
                            "text": format!("q6 parity probe for {requested}"),
                            "cwd": cwd
                        })),
                    )
                    .await;
                    (requested, st, created)
                }
            },
        ));
    let bot_path = format!("/api/bots/{PARITY_BOT_ID}/messages");
    let bot_fut = http_req(
        port,
        Method::POST,
        &bot_path,
        Some(json!({ "content": "q6 parity bot probe" })),
    );
    let (session_results, (bot_st, sent)) = tokio::join!(sessions_fut, bot_fut);
    let bot = if bot_st == StatusCode::CREATED {
        let settled = last_bot_assistant_after(port, before).await;
        json!({ "status": bot_st.as_u16(), "phase": settled["phase"], "reasonCode": settled["reasonCode"] })
    } else {
        json!({ "status": bot_st.as_u16(), "code": sent["error"]["code"] })
    };
    let mut sessions = serde_json::Map::new();
    for (requested, st, created) in session_results {
        if let Some(sid) = created["sessionId"].as_str() {
            wait_for_session_idle_and_slot_release(srv, sid).await;
        }
        sessions.insert(
            requested.to_string(),
            json!({ "status": st.as_u16(), "code": created["error"]["code"] }),
        );
    }
    json!({
        "stored": stored,
        "snapshot": snapshot["settings"]["providers"]["disabled"],
        "providers": providers,
        "sessions": sessions,
        "bot": bot,
    })
}

async fn spawn_parity_server(
    root: &Path,
    seeded_settings: Option<Value>,
) -> (RunningServer, PathBuf) {
    if let Some(seed) = seeded_settings {
        fs::create_dir_all(root.join("data")).expect("data dir");
        fs::write(
            root.join("data").join("settings.json"),
            serde_json::to_string(&seed).expect("serialize seeded settings"),
        )
        .expect("write seeded settings");
    }
    let srv = spawn_test_server(root, None).await;
    let fake_cli = root.join("ok-cli");
    build_universal_fake_cli(&fake_cli, &FakeCliSpec::default());
    srv.set_test_provider_bin(Some(fake_cli));
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git dir");
    let (st, bot) = http_req(
        srv.port(),
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": PARITY_BOT_ID,
            "slug": PARITY_BOT_ID,
            "displayName": "Q6 Parity Bot",
            "agentHarness": "claude",
            "instructionsMd": "Q6 provider disable parity probe"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    (srv, repo_dir)
}

#[tokio::test]
async fn provider_disable_web_and_gpui_paths_store_and_enforce_identically() {
    let root = unique_temp_dir("q6-parity");
    let (srv, repo_dir) = spawn_parity_server(&root, None).await;
    let port = srv.port();

    let baseline = provider_disable_observation(&srv, &repo_dir).await;
    assert_eq!(baseline["stored"], json!([]), "{baseline}");
    assert_eq!(baseline["snapshot"], json!([]), "{baseline}");
    for requested in ["claude", "claude-code", "codex"] {
        assert_eq!(
            baseline["sessions"][requested],
            json!({ "status": 201, "code": null }),
            "{baseline}"
        );
    }
    assert_eq!(baseline["bot"]["status"], 201, "{baseline}");
    assert_ne!(
        baseline["bot"]["reasonCode"], "provider_disabled",
        "{baseline}"
    );

    for id in KNOWN_PROVIDER_IDS {
        assert_toggle_ok("web off", web_path_toggle(port, id, false).await);
        let web_off = stored_disabled_providers(port).await;
        let (_, web_single) =
            http_req(port, Method::GET, &format!("/api/providers/{id}"), None).await;
        assert_toggle_ok("web on", web_path_toggle(port, id, true).await);
        let web_on = stored_disabled_providers(port).await;
        let (st, gpui_off_resp) = gpui_path_toggle(port, id, false).await;
        assert_eq!(st, StatusCode::OK, "{gpui_off_resp}");
        let gpui_off = stored_disabled_providers(port).await;
        let (_, gpui_single) =
            http_req(port, Method::GET, &format!("/api/providers/{id}"), None).await;
        assert_toggle_ok("gpui on", gpui_path_toggle(port, id, true).await);
        let gpui_on = stored_disabled_providers(port).await;
        assert_eq!(web_off, json!([id]), "web off {id}");
        assert_eq!(web_off, gpui_off, "stored disabled list diverges for {id}");
        assert_eq!(gpui_off_resp["disabled"], gpui_off, "{gpui_off_resp}");
        assert_eq!(web_single, gpui_single, "provider read diverges for {id}");
        assert_eq!(
            web_single,
            json!({ "id": id, "enabled": false, "disabled": true })
        );
        assert_eq!(web_on, json!([]), "web on {id}");
        assert_eq!(gpui_on, json!([]), "gpui on {id}");
    }

    assert_toggle_ok(
        "web off claude",
        web_path_toggle(port, "claude", false).await,
    );
    let web_off = provider_disable_observation(&srv, &repo_dir).await;
    assert_toggle_ok("web on claude", web_path_toggle(port, "claude", true).await);
    let web_on = provider_disable_observation(&srv, &repo_dir).await;
    assert_toggle_ok(
        "gpui off claude",
        gpui_path_toggle(port, "claude", false).await,
    );
    let gpui_off = provider_disable_observation(&srv, &repo_dir).await;
    assert_toggle_ok(
        "gpui on claude",
        gpui_path_toggle(port, "claude", true).await,
    );
    let gpui_on = provider_disable_observation(&srv, &repo_dir).await;

    assert_eq!(web_off, gpui_off, "disabled observation diverges");
    assert_eq!(web_on, baseline, "web enable must restore baseline");
    assert_eq!(gpui_on, baseline, "gpui enable must restore baseline");
    assert_eq!(gpui_off["stored"], json!(["claude"]), "{gpui_off}");
    assert_eq!(gpui_off["snapshot"], json!(["claude"]), "{gpui_off}");
    for requested in ["claude", "claude-code"] {
        assert_eq!(
            gpui_off["sessions"][requested],
            json!({ "status": 409, "code": "provider_disabled" }),
            "{gpui_off}"
        );
    }
    assert_eq!(
        gpui_off["sessions"]["codex"],
        json!({ "status": 201, "code": null }),
        "{gpui_off}"
    );
    assert_eq!(
        gpui_off["bot"],
        json!({ "status": 201, "phase": "failed", "reasonCode": "provider_disabled" }),
        "{gpui_off}"
    );

    assert_toggle_ok("web off", web_path_toggle(port, "claude", false).await);
    assert_toggle_ok("gpui on", gpui_path_toggle(port, "claude", true).await);
    assert_eq!(
        provider_disable_observation(&srv, &repo_dir).await,
        baseline,
        "web disable then gpui enable must restore baseline"
    );
    assert_toggle_ok("gpui off", gpui_path_toggle(port, "claude", false).await);
    assert_toggle_ok("web on", web_path_toggle(port, "claude", true).await);
    assert_eq!(
        provider_disable_observation(&srv, &repo_dir).await,
        baseline,
        "gpui disable then web enable must restore baseline"
    );

    for (first, second) in [("claude", "gemini"), ("gemini", "claude")] {
        assert_toggle_ok("web first", web_path_toggle(port, first, false).await);
        assert_toggle_ok("web second", web_path_toggle(port, second, false).await);
        let web_pair = stored_disabled_providers(port).await;
        assert_toggle_ok("web reset", web_path_patch_disabled(port, json!([])).await);
        assert_toggle_ok("gpui first", gpui_path_toggle(port, first, false).await);
        assert_toggle_ok("gpui second", gpui_path_toggle(port, second, false).await);
        let gpui_pair = stored_disabled_providers(port).await;
        assert_toggle_ok("gpui reset a", gpui_path_toggle(port, first, true).await);
        assert_toggle_ok("gpui reset b", gpui_path_toggle(port, second, true).await);
        assert_toggle_ok("mixed first", web_path_toggle(port, first, false).await);
        assert_toggle_ok("mixed second", gpui_path_toggle(port, second, false).await);
        let mixed_pair = stored_disabled_providers(port).await;
        assert_toggle_ok(
            "mixed reset",
            web_path_patch_disabled(port, json!([])).await,
        );
        assert_eq!(web_pair, json!([first, second]));
        assert_eq!(web_pair, gpui_pair, "order diverges for {first},{second}");
        assert_eq!(
            web_pair, mixed_pair,
            "mixed order diverges for {first},{second}"
        );
    }

    let (st, web_dup) = web_path_patch_disabled(port, json!(["gemini", "gemini"])).await;
    assert_eq!(st, StatusCode::OK, "{web_dup}");
    let web_dup_stored = stored_disabled_providers(port).await;
    assert_toggle_ok("dup reset", web_path_patch_disabled(port, json!([])).await);
    assert_toggle_ok("gpui dup 1", gpui_path_toggle(port, "gemini", false).await);
    let (st, gpui_dup) = gpui_path_toggle(port, "gemini", false).await;
    assert_eq!(st, StatusCode::OK, "{gpui_dup}");
    let gpui_dup_stored = stored_disabled_providers(port).await;
    assert_toggle_ok(
        "gpui dup reset",
        gpui_path_toggle(port, "gemini", true).await,
    );
    assert_eq!(web_dup_stored, json!(["gemini"]));
    assert_eq!(web_dup["providers"]["disabled"], json!(["gemini"]));
    assert_eq!(gpui_dup["disabled"], json!(["gemini"]));
    assert_eq!(web_dup_stored, gpui_dup_stored);

    for alias in ["claude-code", "Claude", "CLAUDE", "antigravity"] {
        let (web_st, web_resp) = web_path_patch_disabled(port, json!([alias])).await;
        let web_stored = stored_disabled_providers(port).await;
        let (gpui_st, gpui_resp) = gpui_path_toggle(port, alias, false).await;
        let gpui_stored = stored_disabled_providers(port).await;
        assert_eq!(web_st, StatusCode::BAD_REQUEST, "web {alias}: {web_resp}");
        assert_eq!(
            gpui_st,
            StatusCode::BAD_REQUEST,
            "gpui {alias}: {gpui_resp}"
        );
        assert_eq!(
            web_resp["error"]["code"], "invalid_provider_id",
            "{web_resp}"
        );
        assert_eq!(
            gpui_resp["error"]["code"], "unknown_provider",
            "{gpui_resp}"
        );
        assert_eq!(web_stored, json!([]), "web {alias} must not store");
        assert_eq!(gpui_stored, json!([]), "gpui {alias} must not store");
    }
    assert_eq!(
        provider_disable_observation(&srv, &repo_dir).await,
        baseline,
        "refused aliases must leave policy at baseline"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn provider_disable_path_divergence_red_list_on_legacy_settings() {
    let agy_root = unique_temp_dir("q6-red-agy-ro");
    let (srv, _) = spawn_parity_server(
        &agy_root,
        Some(json!({
            "providers": { "default": "agy", "disabled": [] },
            "autonomy": { "default": "read_only" }
        })),
    )
    .await;
    let port = srv.port();
    let (web_st, web_resp) = web_path_toggle(port, "claude", false).await;
    let web_stored = stored_disabled_providers(port).await;
    let (gpui_st, gpui_resp) = gpui_path_toggle(port, "claude", false).await;
    let gpui_stored = stored_disabled_providers(port).await;
    assert_eq!(
        (web_st, web_resp["error"]["code"].clone(), web_stored),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            json!("capability_unavailable"),
            json!([])
        ),
        "red list Q6-R1 changed: web disable under legacy agy+read_only defaults; once both paths agree move this case into provider_disable_web_and_gpui_paths_store_and_enforce_identically: {web_resp}"
    );
    assert_eq!(
        (gpui_st, gpui_stored),
        (StatusCode::OK, json!(["claude"])),
        "red list Q6-R1 changed: gpui disable under legacy agy+read_only defaults: {gpui_resp}"
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&agy_root);

    let alias_root = unique_temp_dir("q6-red-alias");
    let (srv, _) = spawn_parity_server(
        &alias_root,
        Some(json!({ "providers": { "disabled": ["claude-code"] } })),
    )
    .await;
    let port = srv.port();
    assert_eq!(
        stored_disabled_providers(port).await,
        json!(["claude-code"])
    );
    let (web_st, web_resp) = web_path_toggle(port, "gemini", false).await;
    let web_stored = stored_disabled_providers(port).await;
    let (gpui_st, gpui_resp) = gpui_path_toggle(port, "gemini", false).await;
    let gpui_stored = stored_disabled_providers(port).await;
    assert_eq!(
        (web_st, web_resp["error"]["code"].clone(), web_stored),
        (
            StatusCode::BAD_REQUEST,
            json!("invalid_provider_id"),
            json!(["claude-code"])
        ),
        "red list Q6-R2 changed: web disable with a stored legacy alias; once both paths agree move this case into provider_disable_web_and_gpui_paths_store_and_enforce_identically: {web_resp}"
    );
    assert_eq!(
        (gpui_st, gpui_stored),
        (StatusCode::OK, json!(["claude-code", "gemini"])),
        "red list Q6-R2 changed: gpui disable with a stored legacy alias: {gpui_resp}"
    );
    let (gpui_st, gpui_on) = gpui_path_toggle(port, "claude", true).await;
    let (_, claude_read) = http_req(port, Method::GET, "/api/providers/claude", None).await;
    assert_eq!(
        (
            gpui_st,
            gpui_on["enabled"].clone(),
            stored_disabled_providers(port).await,
            claude_read
        ),
        (
            StatusCode::OK,
            json!(true),
            json!(["claude-code", "gemini"]),
            json!({ "id": "claude", "enabled": false, "disabled": true })
        ),
        "red list Q6-R3 changed: gpui enable reports enabled while a stored legacy alias keeps claude disabled: {gpui_on}"
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&alias_root);
}

#[test]
fn synthetic_provider_feature_is_off_in_default_and_release_manifests() {
    #[cfg(not(feature = "synthetic-provider"))]
    {
        assert!(SupportedProvider::from_id("synthetic").is_err());
        assert!(SupportedProvider::from_id("synthetic-cli").is_err());
        assert!(
            all_provider_dtos(None, &[])
                .iter()
                .all(|dto| dto.id != "synthetic")
        );
    }
    let server_rs_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("server-rs root");
    for rel in [
        "crates/af-policy/Cargo.toml",
        "crates/af-protocol/Cargo.toml",
        "crates/af-desk-db/Cargo.toml",
        "crates/af-desk-server/Cargo.toml",
    ] {
        let raw = fs::read_to_string(server_rs_root.join(rel)).expect("read manifest");
        let mut in_features = false;
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                in_features = trimmed == "[features]";
                continue;
            }
            if in_features && trimmed.starts_with("default") {
                assert!(
                    !trimmed.contains("synthetic-provider"),
                    "{rel} enables synthetic-provider by default: {trimmed}"
                );
            }
        }
    }
    let providers_src =
        fs::read_to_string(server_rs_root.join("crates/af-policy/src/providers.rs"))
            .expect("read providers.rs");
    assert!(
        providers_src.contains("all(feature = \"synthetic-provider\", not(debug_assertions))"),
        "release builds must refuse synthetic-provider at compile time"
    );
}

#[path = "../property/routes.rs"]
mod property_routes;

#[path = "../support/limit_resume.rs"]
mod limit_resume;

#[test]
fn codex_attachment_mcp_document_extraction_and_limits() {
    use std::io::{BufRead, BufReader, Write};

    let root = Path::new("/tmp").join(format!("af-documents-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    struct Documents(PathBuf);
    impl Drop for Documents {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _documents = Documents(root.clone());
    let work = root.join("parts");
    let pack = |name: &str, parts: &[(&str, &[u8])]| {
        let mut cmd = Command::new("/usr/bin/zip");
        cmd.current_dir(&work)
            .args(["-q", "-X", "-9"])
            .arg(root.join(name));
        for (path, bytes) in parts {
            let target = work.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, bytes).unwrap();
            cmd.arg(path);
        }
        assert!(cmd.status().unwrap().success());
    };
    let doc = "word/document.xml";
    let body = r#"<w:document xmlns:w="urn:w" xmlns:mc="urn:mc"><w:body><w:p><w:r><w:t>첨부 &amp; text</w:t></w:r><w:tabs><w:tab/></w:tabs><mc:AlternateContent><mc:Choice><w:r><w:t>&#33;</w:t><w:tab/><w:t>&#x65;nd</w:t></w:r></mc:Choice><mc:Fallback><w:p><w:r><w:t>duplicate</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent></w:p></w:body></w:document>"#.as_bytes();
    pack("report.docx", &[(doc, body)]);
    let strings = "xl/sharedStrings.xml";
    let sheet = "xl/worksheets/sheet1.xml";
    pack("book.xlsx", &[
        (strings, b"<sst><si><t>Price</t><rPh><t>ruby</t></rPh></si></sst>"),
        (sheet, br#"<worksheet><sheetData><row><c t="s"><v>0</v></c><c t="s"/><c><v>42</v></c><c t="inlineStr"><is><t>USD</t></is></c></row></sheetData></worksheet>"#)
    ]);
    let slide = |n| {
        format!(
            r#"<p:sld xmlns:p="urn:p" xmlns:a="urn:a" xmlns:mc="urn:mc"><a:p><a:r><a:t>Slide</a:t></a:r><a:tabLst><a:tab/></a:tabLst><a:r><a:t> {n}</a:t></a:r><mc:Fallback><a:t>duplicate</a:t></mc:Fallback></a:p></p:sld>"#
        )
    };
    pack(
        "slides.pptx",
        &[
            ("ppt/slides/slide10.xml", slide(10).as_bytes()),
            ("ppt/slides/slide2.xml", slide(2).as_bytes()),
        ],
    );
    pack(
        "bomb.docx",
        &[(
            doc,
            format!("<document>{}</document>", "x".repeat(1 << 20)).as_bytes(),
        )],
    );
    let mut big = vec![0u8; 270_000 * 64];
    for (i, chunk) in big.chunks_exact_mut(64).enumerate() {
        chunk[..4].copy_from_slice(&(i as u32).to_le_bytes());
    }
    pack("expanded.docx", &[(doc, &big)]);
    pack(
        "media.docx",
        &[
            (doc, body),
            ("word/media/big", &big),
            ("word/settings.xml", &vec![b'x'; 100 << 10]),
        ],
    );
    drop(big);
    let alter = |source: &str, target: &str, local: Option<usize>, central: usize, data: &[u8]| {
        let mut raw = fs::read(root.join(source)).unwrap();
        let start = raw.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
        assert_eq!(raw[start + 10], 8);
        let at = start + central;
        raw[at..at + data.len()].copy_from_slice(data);
        if let Some(at) = local {
            raw[at..at + data.len()].copy_from_slice(data);
        }
        fs::write(root.join(target), raw).unwrap();
    };
    alter(
        "bomb.docx",
        "forged.docx",
        Some(22),
        24,
        &64u32.to_le_bytes(),
    );
    alter("report.docx", "encrypted.docx", None, 8, &[1]);
    alter("report.docx", "escape.docx", None, 46, b"../x/");
    alter(
        "report.docx",
        "link.docx",
        None,
        40,
        &0o120777u16.to_le_bytes(),
    );
    alter("report.docx", "crc.docx", Some(14), 16, &[0; 4]);
    alter("report.docx", "zip64.docx", None, 24, &[255; 4]);
    let mut count = fs::read(root.join("report.docx")).unwrap();
    let end = count.len() - 22;
    count[end + 8..end + 12].copy_from_slice(&[1, 2, 1, 2]);
    fs::write(root.join("count.docx"), count).unwrap();
    pack(
        "output.xlsx",
        &[
            (
                strings,
                format!("<sst><si><t>{}</t></si></sst>", "x".repeat(4096)).as_bytes(),
            ),
            (
                sheet,
                format!(
                    "<worksheet><row>{}</row></worksheet>",
                    r#"<c t="s"><v>0</v></c>"#.repeat(513)
                )
                .as_bytes(),
            ),
        ],
    );
    pack(
        "deep.docx",
        &[(
            doc,
            format!(
                "<document>{}{}</document>",
                "<p>".repeat(65),
                "</p>".repeat(65)
            )
            .as_bytes(),
        )],
    );
    pack("entity.docx",&[(doc,br#"<!DOCTYPE document [<!ENTITY e SYSTEM "file:///outside">]><document><t>&e;</t></document>"#)]);
    pack("broken.docx", &[(doc, b"<document>")]);
    fs::remove_dir_all(work).unwrap();
    fs::write(root.join("memo.rtf"), br"{\rtf1 note}").unwrap();
    fs::write(root.join("broken.pdf"), b"%PDF-1.7\nbroken").unwrap();
    fs::write(root.join("other.zip"), b"unsupported").unwrap();
    fs::File::create(root.join("large.txt"))
        .unwrap()
        .set_len((8 << 20) + 1)
        .unwrap();
    let stream = "BT /F1 12 Tf 30 80 Td (PDF proof) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        &format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ),
    ];
    let mut pdf = String::from("   %PDF-1.4\n");
    let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        xref.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    pdf.push_str(&format!(
        "{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        pdf.len()
    ));
    fs::write(root.join("report.pdf"), pdf).unwrap();
    let files: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| {
            let file = entry.unwrap();
            let name = file.file_name().into_string().unwrap();
            af_desk_server::chat_attachments::SavedChatAttachment {
                id: name.clone(),
                name,
                path: file.path(),
                mime_type: "application/octet-stream".into(),
                size_bytes: file.metadata().unwrap().len() as usize,
                is_image: false,
                image_number: None,
            }
        })
        .collect();
    let transport = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "read these documents",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &TurnInstructions::empty(),
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &AccountRuntimeEnv::default(),
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &files,
        extra_readable_dirs: std::slice::from_ref(&root),
        cwd: Some(&root),
    });
    let args = &transport.spawn_spec().args;
    assert!(!args.iter().any(|arg| arg == "--add-dir"));
    for flag in [
        "features.shell_tool=false",
        "features.unified_exec=false",
        r#"mcp_servers.afdesk_attachments.enabled_tools=["read_attachment_file"]"#,
    ] {
        assert!(args.windows(2).any(|pair| pair == ["-c", flag]), "{flag}");
    }
    let raw = args
        .iter()
        .find_map(|s| s.strip_prefix("mcp_servers.afdesk_attachments.args="))
        .unwrap();
    let mcp_args: Vec<String> = serde_json::from_str(raw).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.args(mcp_args);
    let outside = root.join("outside.txt");
    fs::write(&outside, "private-value").unwrap();
    symlink(&outside, root.join("alias.txt")).unwrap();
    symlink(&root, root.join("alias")).unwrap();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut call = |args: Value| {
        let request = json!({"jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":"read_attachment_file", "arguments":args}});
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert!(!line.contains("private-value"));
        let reply: Value = serde_json::from_str(&line).unwrap();
        let result = &reply["result"];
        assert_eq!(
            result["isError"],
            result["structuredContent"]["ok"] == false
        );
        result["structuredContent"].clone()
    };
    for (name, expected) in [
        ("report.pdf", "PDF proof"),
        ("report.docx", "첨부 & text!\tend"),
        ("media.docx", "첨부 & text!\tend"),
        ("memo.rtf", r"{\rtf1 note}"),
        ("book.xlsx", "Price\t\t42\tUSD"),
        ("slides.pptx", "Slide 2\n\nSlide 10"),
    ] {
        let reply = call(json!({"path":name}));
        assert_eq!(
            reply["data"]["content"].as_str().map(str::trim),
            Some(expected),
            "{name}: {reply}"
        );
        assert_eq!(
            reply["data"]["byteLen"],
            fs::metadata(root.join(name)).unwrap().len()
        );
    }
    let registered = root.join("report.docx");
    for path in [&registered, &registered.canonicalize().unwrap()] {
        assert_eq!(
            call(json!({"path": path}))["data"]["content"],
            "첨부 & text!\tend"
        );
    }
    let page = call(json!({"path":"report.docx","offset":1,"limit":3}));
    assert_eq!(page["data"]["content"], "부 &");
    assert_eq!(page["data"]["nextOffset"], 4);
    for (code, files) in [
        (
            "ATTACHMENT_LIMIT_EXCEEDED",
            &[
                "bomb.docx",
                "forged.docx",
                "expanded.docx",
                "output.xlsx",
                "deep.docx",
                "count.docx",
            ][..],
        ),
        ("ATTACHMENT_TOO_LARGE", &["large.txt"]),
        (
            "ATTACHMENT_UNSUPPORTED_FORMAT",
            &["other.zip", "encrypted.docx", "zip64.docx"],
        ),
        (
            "ATTACHMENT_PARSE_FAILED",
            &["broken.pdf", "broken.docx", "entity.docx", "crc.docx"],
        ),
        (
            "ATTACHMENT_BOUNDARY_DENIED",
            &["escape.docx", "link.docx", "../outside.txt"],
        ),
    ] {
        for name in files {
            let reply = call(json!({"path":name}));
            assert_eq!(reply["error"]["code"], code, "{name}: {reply}");
        }
    }
    for path in [
        outside,
        root.join("absent.txt"),
        root.join("alias.txt"),
        root.join("alias/report.docx"),
    ] {
        assert_eq!(
            call(json!({"path":path}))["error"]["code"],
            "ATTACHMENT_BOUNDARY_DENIED"
        );
    }
    for args in [
        json!({"path":"report.pdf","limit":0}),
        json!({"path":""}),
        json!({"offset":-1}),
    ] {
        assert_eq!(call(args)["error"]["code"], "ATTACHMENT_INVALID_ARGUMENTS");
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}
