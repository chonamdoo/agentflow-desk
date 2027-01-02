#![deny(unused_variables)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use af_protocol::ProviderAccountCapabilities;
use af_protocol::session_todos::{TodoCaptureKind, TodoNativeAvailability, TodoTrackingCapability};
use serde_json::json;

use super::{
    AccountIdentityProbeContext, AccountLogoutGuard, AccountRuntimeEnv, BotRouting, Capabilities,
    CliMemory, DEFAULT_LOGOUT_UNSUPPORTED_MESSAGE, ExternalMcpAttachment, ExternalMcpHttpKind,
    ExternalMcpServer, ExternalMcpTransport, FallbackTodoMcpAttachment, InstructionPolicy,
    IsolationScope, LoginVerification, McpSseSupport, ModelPolicy, OfficialVersionSource,
    ProviderAdapter, ProviderDescriptor, QuotaRefreshPolicy, ReadOnlyMcpAttachment,
    ResolvedPermission, RouteAccountLogoutOutcome, RouteAccountLogoutRequest,
    SessionWorkItemsMcpAttachment, SkillMcpAttachment, SkillSpec, SkillTransport,
    SupportedProvider, TurnInstructions, TurnOutput, TurnRequest, TurnTransport,
    VisualDecisionSupport, has_guardable_hook_sources, has_guardable_settings_dirs,
    validate_account_descriptor_invariants,
};
use crate::chat_attachments::SavedChatAttachment;
use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
use crate::setup_status::SetupProbeEnv;

pub const UNVERIFIABLE_OPEN_CAPABILITIES: &[(&str, &str)] = &[
    (
        "text_only_one_shot",
        "NoTools·UnattendedReject 턴 인자만으로는 실제 CLI가 도구를 쓰지 않고 텍스트만 돌려주는지 확인하지 못한다",
    ),
    (
        "per_account_usage_source",
        "계정별 사용량 조회는 외부 CLI 실행이나 원격 응답을 해석하므로 네트워크와 바이너리 없이 기본 None 반환과 구분하지 못한다",
    ),
    (
        "reports_compaction",
        "압축 알림 방출 여부는 실제 CLI 스트림·런타임이 만드는 이벤트를 받아야 확인한다",
    ),
    (
        "quota_refresh",
        "min_usage_interval_secs 설정만 정적으로 확인하며 실제 한도 창 조회는 외부 CLI나 원격 응답이 필요하다",
    ),
    (
        "visual_decision",
        "images와 VisualDecisionSupport 조합만 정적으로 확인하며 실제 화면 판독은 모델 호출이 필요하다",
    ),
    (
        "live_todo_stream",
        "할 일 추적 메타데이터만 정적으로 확인하며 실제 진행 항목 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "live_subagent_stream",
        "team.records 연결만 정적으로 확인하며 실제 하위 작업자 스트림 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "subagents",
        "team.records 연결만 정적으로 확인하며 실제 하위 작업자 생성·종료는 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "interactive_question",
        "상호작용 제어 채널 연결만 정적으로 확인하며 질문 이벤트 왕복은 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "auto_fallback",
        "auto_fallback_priority 설정만 정적으로 확인하며 한도 초과 시 실제 전환은 런타임 통합 실행이 필요하다",
    ),
    (
        "latest_version_check",
        "설치 방식과 version_source 설정만 정적으로 확인하며 원격 릴리스·레지스트리 응답은 네트워크 없이 확인하지 못한다",
    ),
];

fn is_plain_relative_dir(dir: &str) -> bool {
    !dir.is_empty()
        && !dir.starts_with('/')
        && !dir.contains('\0')
        && Path::new(dir)
            .components()
            .all(|comp| matches!(comp, Component::Normal(_)))
}

fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
        && name != "."
        && name != ".."
}

fn has_valid_version_source(source: OfficialVersionSource) -> bool {
    match source {
        OfficialVersionSource::NpmRegistry { package, .. } => !package.trim().is_empty(),
        OfficialVersionSource::GithubReleases { owner, repo, .. } => {
            !owner.trim().is_empty() && !repo.trim().is_empty()
        }
        OfficialVersionSource::CliCheckJson { argv } => !argv.is_empty(),
        OfficialVersionSource::None => false,
    }
}

fn transport_contains_needle(transport: &TurnTransport, needle: &str) -> bool {
    match transport {
        TurnTransport::OneShotCli {
            spawn,
            interactive_control,
            ..
        } => {
            spawn.args.iter().any(|arg| arg.contains(needle))
                || spawn
                    .input
                    .as_deref()
                    .is_some_and(|text| text.contains(needle))
                || interactive_control
                    .as_ref()
                    .is_some_and(|control| control.initial_user_message.contains(needle))
        }
        TurnTransport::AcpSession { spawn, plan } => {
            spawn.args.iter().any(|arg| arg.contains(needle))
                || plan.prompt.contains(needle)
                || plan
                    .fallback_prompt
                    .as_deref()
                    .is_some_and(|text| text.contains(needle))
        }
    }
}

fn transport_carries_interactive_prompt(transport: &TurnTransport) -> bool {
    match transport {
        TurnTransport::OneShotCli {
            interactive_control,
            ..
        } => interactive_control.is_some(),
        TurnTransport::AcpSession { plan, .. } => plan.dialect.allows_interactive_prompts(),
    }
}

fn transport_args_equal(left: &TurnTransport, right: &TurnTransport) -> bool {
    match (left, right) {
        (
            TurnTransport::OneShotCli { spawn: a, .. },
            TurnTransport::OneShotCli { spawn: b, .. },
        ) => a.args == b.args,
        (
            TurnTransport::AcpSession {
                spawn: sa,
                plan: pa,
            },
            TurnTransport::AcpSession {
                spawn: sb,
                plan: pb,
            },
        ) => {
            sa.args == sb.args
                && pa.permission_policy == pb.permission_policy
                && pa.tool_profile == pb.tool_profile
        }
        _ => false,
    }
}

fn base_probe_request<'a>(
    permission: ResolvedPermission,
    isolation: IsolationScope,
    instructions: &'a TurnInstructions,
    account_env: &'a AccountRuntimeEnv,
    cwd: &'a Path,
) -> TurnRequest<'a> {
    TurnRequest {
        prompt: "af-probe-prompt",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions,
        handoff_context: None,
        permission,
        isolation,
        account_env,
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
        cwd: Some(cwd),
    }
}

fn record_unwired(problems: &mut Vec<String>, id: &str, capability: &str, detail: &str) {
    problems.push(format!(
        "{id} {capability} is open without wiring: {detail}"
    ));
}

pub async fn capability_wiring_problems_for_adapter<A: ProviderAdapter + Sync>(
    adapter: &A,
    data_dir: &Path,
) -> Vec<String> {
    let desc = &A::DESCRIPTOR;
    let id = desc.id;
    let caps = desc.capabilities;
    let account_caps = A::ACCOUNT_CAPABILITIES;
    let todo_caps = A::TODO_TRACKING_CAPABILITY;
    let mut problems = Vec::new();

    let instructions = TurnInstructions::empty();
    let account_env = AccountRuntimeEnv::default();
    let cwd = data_dir;
    let profile_dir = data_dir.join("probe-profile");
    let empty_bin_dir = data_dir.join("empty-bin");
    let _ = std::fs::create_dir_all(&profile_dir);
    let _ = std::fs::create_dir_all(&empty_bin_dir);
    let probe_env = SetupProbeEnv::for_isolated_path(
        empty_bin_dir,
        data_dir.to_path_buf(),
        Duration::from_secs(1),
    );

    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let auto_edit = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let full_bypass = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );
    let read_only = ResolvedPermission::from_parts(
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
        false,
    );

    if caps.room_routing == BotRouting::DeskMcpTools {
        let cfg_path = data_dir.join("probe-ro-mcp.json");
        let cfg_text = cfg_path.display().to_string();
        let mut req = base_probe_request(
            read_only,
            IsolationScope::Bot,
            &instructions,
            &account_env,
            cwd,
        );
        req.readonly_mcp = Some(ReadOnlyMcpAttachment {
            url: "http://127.0.0.1:9/ro".to_string(),
            token: "probe-token".to_string(),
            server_name: "af_probe_ro".to_string(),
            allowed_tool_names: vec!["desk_room_history".to_string()],
            mcp_config_path: Some(cfg_path),
            pm_swarm: None,
        });
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => {
                transport_contains_needle(&transport, "af_probe_ro")
                    || transport_contains_needle(&transport, &cfg_text)
            }
            TurnTransport::AcpSession { plan, .. } => plan.readonly_mcp.is_some(),
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "room_routing",
                "bot launch dropped readonly_mcp",
            );
        }
    }

    if caps.auto_fallback && caps.auto_fallback_priority.is_none() {
        record_unwired(
            &mut problems,
            id,
            "auto_fallback",
            "auto_fallback_priority is None",
        );
    }

    if caps.af_coding_delegation {
        let worker = desc.af_worker;
        let has_model_flag = worker
            .model_flag
            .is_some_and(|flag| !flag.trim().is_empty());
        let bypass_args: Vec<String> = worker
            .exec_args
            .full_bypass
            .iter()
            .map(|arg| (*arg).to_string())
            .collect();
        if !has_model_flag {
            record_unwired(
                &mut problems,
                id,
                "af_coding_delegation",
                "af_worker.model_flag is missing",
            );
        }
        if bypass_args.is_empty() {
            record_unwired(
                &mut problems,
                id,
                "af_coding_delegation",
                "af_worker.exec_args.full_bypass is empty",
            );
        } else if !(worker.non_interactive_exec_args)(&bypass_args) {
            record_unwired(
                &mut problems,
                id,
                "af_coding_delegation",
                "non_interactive_exec_args rejected af_worker.exec_args.full_bypass",
            );
        } else {
            let mut req = base_probe_request(
                supervised,
                IsolationScope::AfWorker,
                &instructions,
                &account_env,
                cwd,
            );
            req.prompt = "af-probe-worker-prompt";
            match adapter.launch(&req) {
                TurnTransport::OneShotCli { spawn, .. } => {
                    let mut args = spawn.args;
                    match adapter.format_headless_worker_args(&mut args, spawn.input, &bypass_args)
                    {
                        Ok(()) => {
                            let has_prompt = args
                                .iter()
                                .any(|arg| arg.contains("af-probe-worker-prompt"));
                            let has_bypass = bypass_args.iter().all(|flag| args.contains(flag));
                            if !has_prompt || !has_bypass {
                                record_unwired(
                                    &mut problems,
                                    id,
                                    "af_coding_delegation",
                                    "format_headless_worker_args dropped prompt or exec_args",
                                );
                            }
                        }
                        Err(err) => {
                            record_unwired(&mut problems, id, "af_coding_delegation", err);
                        }
                    }
                }
                TurnTransport::AcpSession { .. } => {
                    record_unwired(
                        &mut problems,
                        id,
                        "af_coding_delegation",
                        "AfWorker launch returned AcpSession",
                    );
                }
            }
        }
    }

    if let Some(display) = caps.display_only_text
        && display.effort.trim().is_empty()
    {
        record_unwired(
            &mut problems,
            id,
            "display_text",
            "display_only_text.effort is empty",
        );
    }

    if caps.supports_session_continuation {
        let mut req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.resume_token = Some("af-probe-resume-token");
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { spawn, .. } => {
                spawn.args.iter().any(|arg| arg == "af-probe-resume-token")
            }
            TurnTransport::AcpSession { plan, .. } => {
                plan.resume_session_id.as_deref() == Some("af-probe-resume-token")
            }
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "supports_session_continuation",
                "launch dropped resume_token",
            );
        }
    }

    if caps.live_todo_stream.is_supported()
        && (todo_caps.native_availability != TodoNativeAvailability::Available
            || todo_caps.capture_kind == TodoCaptureKind::None)
    {
        record_unwired(
            &mut problems,
            id,
            "live_todo_stream",
            "TODO_TRACKING_CAPABILITY does not declare available capture",
        );
    }

    if caps.live_subagent_stream.is_supported() && desc.team.records.is_none() {
        record_unwired(
            &mut problems,
            id,
            "live_subagent_stream",
            "team.records is None",
        );
    }

    if caps.subagents && desc.team.records.is_none() {
        record_unwired(&mut problems, id, "subagents", "team.records is None");
    }

    if caps.live_tool_approval {
        let req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        let transport = adapter.launch(&req);
        if !transport_carries_interactive_prompt(&transport) {
            record_unwired(
                &mut problems,
                id,
                "live_tool_approval",
                "supervised launch has no interactive approval channel",
            );
        }
    }

    if caps.auto_edit_tool_approval {
        let req = base_probe_request(
            auto_edit,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        let transport = adapter.launch(&req);
        if !caps.live_tool_approval || !transport_carries_interactive_prompt(&transport) {
            record_unwired(
                &mut problems,
                id,
                "auto_edit_tool_approval",
                "requires live_tool_approval and interactive WorkspaceAutoEdit launch",
            );
        }
    }

    if caps.interactive_question {
        let req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        let transport = adapter.launch(&req);
        if !transport_carries_interactive_prompt(&transport) {
            record_unwired(
                &mut problems,
                id,
                "interactive_question",
                "supervised launch has no interactive control channel",
            );
        }
    }

    if caps.fork_handoff {
        let mut req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.handoff_context = Some("af-probe-handoff-marker");
        let transport = adapter.launch(&req);
        if !transport_contains_needle(&transport, "af-probe-handoff-marker") {
            record_unwired(
                &mut problems,
                id,
                "fork_handoff",
                "launch dropped handoff_context",
            );
        }
    }

    if caps.images {
        let image_path = data_dir.join("af-probe-image.png");
        let _ = std::fs::write(&image_path, b"png");
        let canonical_image_text = std::fs::canonicalize(&image_path)
            .unwrap_or_else(|_| image_path.clone())
            .display()
            .to_string();
        let image_text = image_path.display().to_string();
        let attachments = [SavedChatAttachment {
            id: "probe-img".to_string(),
            name: "af-probe-image.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 3,
            path: image_path,
            is_image: true,
            image_number: Some(1),
        }];
        let mut req = base_probe_request(
            full_bypass,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.attachments = &attachments;
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => {
                transport_contains_needle(&transport, &image_text)
                    || transport_contains_needle(&transport, &canonical_image_text)
            }
            TurnTransport::AcpSession { plan, .. } => {
                plan.attachments
                    .iter()
                    .any(|att| att.is_image && att.path == attachments[0].path)
                    || transport_contains_needle(&transport, &image_text)
                    || transport_contains_needle(&transport, &canonical_image_text)
            }
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "images",
                "launch dropped image attachment",
            );
        }
    }

    if caps.plan_mode {
        let ro_req = base_probe_request(
            read_only,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        let full_req = base_probe_request(
            full_bypass,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        let ro_transport = adapter.launch(&ro_req);
        let full_transport = adapter.launch(&full_req);
        if transport_args_equal(&ro_transport, &full_transport) {
            record_unwired(
                &mut problems,
                id,
                "plan_mode",
                "ReadOnly launch matches FullBypass launch",
            );
        }
    }

    if caps.subagent_stop
        && !matches!(
            desc.turn.output,
            TurnOutput::Stream(dialect) if dialect.supports_subagent_stop()
        )
    {
        record_unwired(
            &mut problems,
            id,
            "subagent_stop",
            "turn output dialect does not support subagent stop",
        );
    }

    if caps.history_hide
        && !matches!(
            desc.turn.output,
            TurnOutput::Stream(dialect) if dialect.supports_history_hide()
        )
    {
        record_unwired(
            &mut problems,
            id,
            "history_hide",
            "turn output dialect does not support history hide",
        );
    }

    if caps.hooks && (desc.hooks.sources.is_empty() || !has_guardable_hook_sources(desc)) {
        record_unwired(
            &mut problems,
            id,
            "hooks",
            "hooks.sources is empty or contains non-guardable paths",
        );
    }

    if caps.skill_switches && desc.skills.override_store.is_none() {
        record_unwired(
            &mut problems,
            id,
            "skill_switches",
            "skills.override_store is None",
        );
    }

    if caps.mcp_sse != McpSseSupport::Unsupported {
        let cfg_path = data_dir.join("probe-sse-mcp.json");
        let cfg_text = cfg_path.display().to_string();
        let probe_kind = match caps.mcp_sse {
            McpSseSupport::Native => ExternalMcpHttpKind::Sse,
            McpSseSupport::ServerRelay => ExternalMcpHttpKind::StreamableHttp,
            McpSseSupport::Unsupported => ExternalMcpHttpKind::Sse,
        };
        let mut req = base_probe_request(
            full_bypass,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.external_mcp = Some(ExternalMcpAttachment {
            servers: vec![ExternalMcpServer {
                install_id: "probe-sse".to_string(),
                server_name: "af_probe_sse".to_string(),
                display_name: "Probe SSE".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["ping".to_string()],
                transport: ExternalMcpTransport::Http {
                    transport_kind: probe_kind,
                    url: "http://127.0.0.1:9/sse".to_string(),
                    headers: BTreeMap::new(),
                    secret_header_keys: Vec::new(),
                },
            }],
            mcp_config_path: Some(cfg_path),
        });
        let transport = adapter.launch(&req);
        let wired = caps.mcp_sse.attaches_installs(false)
            && match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_sse")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan
                    .external_mcp
                    .as_ref()
                    .is_some_and(|ext| ext.servers.iter().any(|s| s.server_name == "af_probe_sse")),
            };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "mcp_sse",
                "launch dropped SSE external_mcp attachment",
            );
        }
    }

    if !caps.forbids_supervised_mutating_mcp {
        let cfg_path = data_dir.join("probe-mut-mcp.json");
        let cfg_text = cfg_path.display().to_string();
        let mut req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.external_mcp = Some(ExternalMcpAttachment {
            servers: vec![ExternalMcpServer {
                install_id: "probe-mut".to_string(),
                server_name: "af_probe_mut".to_string(),
                display_name: "Probe Mutating".to_string(),
                risk_tier: "mutating_requires_approval".to_string(),
                discovered_tool_names: vec!["write".to_string()],
                transport: ExternalMcpTransport::Stdio {
                    command: "echo".to_string(),
                    args: vec!["ok".to_string()],
                    env: BTreeMap::new(),
                    secret_env_keys: Vec::new(),
                    cwd: None,
                },
            }],
            mcp_config_path: Some(cfg_path),
        });
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => {
                transport_contains_needle(&transport, "af_probe_mut")
                    || transport_contains_needle(&transport, &cfg_text)
            }
            TurnTransport::AcpSession { plan, .. } => plan
                .external_mcp
                .as_ref()
                .is_some_and(|ext| ext.servers.iter().any(|s| s.server_name == "af_probe_mut")),
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "forbids_supervised_mutating_mcp",
                "supervised launch dropped mutating external_mcp attachment",
            );
        }
    }

    if let CliMemory::AutoSaves {
        turn_off,
        drops_resume,
    } = caps.cli_memory
    {
        let fresh_req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        let mut fresh_transport = adapter.launch(&fresh_req);
        if turn_off(&mut fresh_transport).is_err() {
            record_unwired(
                &mut problems,
                id,
                "cli_memory",
                "turn_off failed on a fresh turn",
            );
        }
        if drops_resume {
            let mut resumed_req = base_probe_request(
                supervised,
                IsolationScope::Session,
                &instructions,
                &account_env,
                cwd,
            );
            resumed_req.resume_token = Some("af-probe-resume-token");
            let mut resumed_transport = adapter.launch(&resumed_req);
            if turn_off(&mut resumed_transport).is_ok() {
                record_unwired(
                    &mut problems,
                    id,
                    "cli_memory",
                    "drops_resume is true but turn_off accepted a resumed turn",
                );
            }
        }
    }

    if let Err(err) = validate_account_descriptor_invariants(desc, account_caps) {
        record_unwired(&mut problems, id, "account_capabilities", err);
    }

    if account_caps.official_login {
        let payload = adapter.build_login_command_payload("af-probe-acc", data_dir, None);
        let valid = desc.setup.login_verification != LoginVerification::NotRequired
            && desc.setup.local_login_interaction.is_some()
            && !desc.setup.login_args.is_empty()
            && payload.as_ref().is_some_and(|body| {
                body["command"]
                    .as_str()
                    .is_some_and(|c| !c.trim().is_empty())
                    && body["argv"].as_array().is_some_and(|argv| !argv.is_empty())
            });
        if !valid {
            record_unwired(
                &mut problems,
                id,
                "official_login",
                "login command payload or setup spec is incomplete",
            );
        }
    }

    if account_caps.identity_verification {
        let account = json!({
            "id": "af-probe-acc",
            "providerKind": id,
            "profileIsolation": "host_default",
        });
        let outcome = adapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir,
                account_id: "af-probe-acc",
                account: &account,
                profile_dir: None,
                auth_generation: 0,
                probe_env: &probe_env,
            })
            .await;
        let is_unimplemented_default = outcome.snapshot.is_none()
            && outcome.failure_class.is_none()
            && outcome.error_message.is_none();
        if is_unimplemented_default {
            record_unwired(
                &mut problems,
                id,
                "identity_verification",
                "probe_account_identity returned the unimplemented default outcome",
            );
        }
    }

    if account_caps.isolated_multi_profile {
        let env_key = desc.account_env.profile_dir.env_var_name();
        let profile_text = profile_dir.display().to_string();
        let payload =
            adapter.build_login_command_payload("af-probe-acc", data_dir, Some(&profile_dir));
        let login_ok = !env_key.is_empty()
            && payload.as_ref().is_some_and(|body| {
                body["env"][env_key].as_str() == Some(profile_text.as_str())
                    && body["envKeys"]
                        .as_array()
                        .is_some_and(|keys| keys.iter().any(|k| k.as_str() == Some(env_key)))
            });
        let mut isolated_env = AccountRuntimeEnv::default();
        if !env_key.is_empty() {
            isolated_env
                .env
                .insert(env_key.to_string(), profile_text.clone());
        }
        let launch_req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &isolated_env,
            cwd,
        );
        let launch_env_ok = !env_key.is_empty()
            && adapter
                .launch(&launch_req)
                .account_runtime_env()
                .env
                .get(env_key)
                .map(String::as_str)
                == Some(profile_text.as_str());
        if !login_ok || !launch_env_ok {
            record_unwired(
                &mut problems,
                id,
                "isolated_multi_profile",
                "profile_dir env missing from login payload or launch env",
            );
        }
    }

    if account_caps.individual_logout {
        let account = json!({
            "id": "af-probe-acc",
            "providerKind": id,
            "profileIsolation": "host_default",
        });
        let guard = AccountLogoutGuard::none();
        let outcome = adapter
            .logout_account_for_route(&RouteAccountLogoutRequest {
                data_dir,
                account_id: "af-probe-acc",
                account: &account,
                isolated: false,
                profile_dir: None,
                probe_env: &probe_env,
                guard: &guard,
            })
            .await;
        if !account_caps.isolated_multi_profile
            || matches!(
                outcome,
                RouteAccountLogoutOutcome::Unsupported(ref msg)
                    if msg == DEFAULT_LOGOUT_UNSUPPORTED_MESSAGE
            )
        {
            record_unwired(
                &mut problems,
                id,
                "individual_logout",
                "logout_account_for_route returned the unimplemented default",
            );
        }
    }

    if account_caps.concurrent_multi_account && !account_caps.supports_multi_account() {
        record_unwired(
            &mut problems,
            id,
            "concurrent_multi_account",
            "missing required multi-account capabilities",
        );
    }

    if account_caps.latest_version_check {
        let ok = desc.cli_update.latest_version_check
            && desc
                .cli_update
                .install_methods
                .iter()
                .any(|method| has_valid_version_source(method.version_source));
        if !ok {
            record_unwired(
                &mut problems,
                id,
                "latest_version_check",
                "cli_update has no valid version source",
            );
        }
    }

    if desc.models.reasoning_effort {
        let mut req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.effort = Some("high");
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => transport_contains_needle(&transport, "high"),
            TurnTransport::AcpSession { plan, .. } => plan.effort.as_deref() == Some("high"),
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "reasoning_effort",
                "launch dropped effort",
            );
        }
    }

    if desc.models.visual_decision == VisualDecisionSupport::EveryModel
        && (!caps.images || !desc.models.visual_decision.supports("af-probe-model"))
    {
        record_unwired(
            &mut problems,
            id,
            "visual_decision",
            "EveryModel requires images: true",
        );
    }

    if desc.quota_refresh != QuotaRefreshPolicy::NotTracked && desc.min_usage_interval_secs == 0 {
        record_unwired(
            &mut problems,
            id,
            "quota_refresh",
            "min_usage_interval_secs is 0",
        );
    }

    if let Some(sync) = desc.cli_sync
        && (!has_guardable_settings_dirs(desc) || !is_plain_file_name(sync.file_name))
    {
        record_unwired(
            &mut problems,
            id,
            "cli_sync",
            "user_dir or file_name is invalid",
        );
    }

    if desc.config_root.is_some() && !has_guardable_settings_dirs(desc) {
        record_unwired(&mut problems, id, "config_root", "dir is not guardable");
    }

    if let Some(dir) = desc.skills.user_dir
        && !is_plain_relative_dir(dir)
    {
        record_unwired(
            &mut problems,
            id,
            "skills.user_dir",
            "dir is not a plain relative path",
        );
    }

    if let Some(dir) = desc.skills.project_dir
        && !is_plain_relative_dir(dir)
    {
        record_unwired(
            &mut problems,
            id,
            "skills.project_dir",
            "dir is not a plain relative path",
        );
    }

    if let Some(dir) = desc.skills.subagent_dir
        && (!is_plain_relative_dir(dir) || desc.skills.subagent_format.extension().is_none())
    {
        record_unwired(
            &mut problems,
            id,
            "skills.subagent_dir",
            "dir is invalid or subagent_format has no extension",
        );
    }

    if A::SKILL_TRANSPORT != SkillTransport::Host {
        let cfg_path = data_dir.join("probe-skill-mcp.json");
        let cfg_text = cfg_path.display().to_string();
        let mut req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.skill_mcp = Some(SkillMcpAttachment {
            server_name: "af_probe_skill".to_string(),
            command: PathBuf::from("echo"),
            args: vec!["ok".to_string()],
            allowed_tool_names: vec!["skill_read".to_string()],
            mcp_config_path: Some(cfg_path),
        });
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => {
                transport_contains_needle(&transport, "af_probe_skill")
                    || transport_contains_needle(&transport, &cfg_text)
            }
            TurnTransport::AcpSession { plan, .. } => plan.skill_mcp.is_some(),
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "skill_transport",
                "launch dropped skill_mcp attachment",
            );
        }
    }

    if A::SUPPORTS_SESSION_WORK_TOOLS_MCP {
        let cfg_path = data_dir.join("probe-work-mcp.json");
        let cfg_text = cfg_path.display().to_string();
        let mut req = base_probe_request(
            supervised,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.session_work_items_mcp = Some(SessionWorkItemsMcpAttachment {
            url: "http://127.0.0.1:9/work".to_string(),
            token: "probe-token".to_string(),
            server_name: "af_probe_work".to_string(),
            token_env_var: "AF_PROBE_WORK_TOKEN".to_string(),
            allowed_tool_names: vec!["desk_session_work_items_list".to_string()],
            mcp_config_path: Some(cfg_path),
        });
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => {
                transport_contains_needle(&transport, "af_probe_work")
                    || transport_contains_needle(&transport, &cfg_text)
            }
            TurnTransport::AcpSession { plan, .. } => plan.session_work_items_mcp.is_some(),
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "session_work_tools_mcp",
                "launch dropped session_work_items_mcp attachment",
            );
        }
    }

    if todo_caps.scoped_mcp {
        let cfg_path = data_dir.join("probe-todo-mcp.json");
        let cfg_text = cfg_path.display().to_string();
        let mut req = base_probe_request(
            auto_edit,
            IsolationScope::Session,
            &instructions,
            &account_env,
            cwd,
        );
        req.fallback_todo_mcp = Some(FallbackTodoMcpAttachment {
            url: "http://127.0.0.1:9/todo".to_string(),
            token: "probe-token".to_string(),
            server_name: "af_probe_todo".to_string(),
            token_env_var: "AF_PROBE_TODO_TOKEN".to_string(),
            allowed_tool_names: vec!["desk_todo_set".to_string()],
            mcp_config_path: Some(cfg_path),
        });
        let transport = adapter.launch(&req);
        let wired = match &transport {
            TurnTransport::OneShotCli { .. } => {
                transport_contains_needle(&transport, "af_probe_todo")
                    || transport_contains_needle(&transport, &cfg_text)
            }
            TurnTransport::AcpSession { plan, .. } => plan.fallback_todo_mcp.is_some(),
        };
        if !wired {
            record_unwired(
                &mut problems,
                id,
                "todo_scoped_mcp",
                "launch dropped fallback_todo_mcp attachment",
            );
        }
    }

    problems
}

pub async fn all_registered_capability_wiring_problems(data_dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for provider in SupportedProvider::ALL {
        problems.extend(provider.capability_wiring_problems(data_dir).await);
    }
    problems
}

pub fn closed_capabilities(provider: SupportedProvider) -> Vec<&'static str> {
    let ProviderDescriptor {
        models,
        instructions,
        skills,
        capabilities,
        quota_refresh,
        cli_sync,
        config_root,
        id: _,
        aliases: _,
        binary_name: _,
        display_name: _,
        setup: _,
        limit_scope: _,
        min_usage_interval_secs: _,
        login_store: _,
        login_dir_rule: _,
        account_env: _,
        turn: _,
        af_worker: _,
        isolation_args: _,
        unrecorded_worker: _,
        cli_update: _,
        team: _,
        hooks: _,
    } = *provider.descriptor();
    let ModelPolicy {
        reasoning_effort,
        visual_decision,
        boxing_decision: _,
        refresh: _,
        strict_live_effort_validation: _,
    } = models;
    let InstructionPolicy {
        reports_compaction,
        channel: _,
        handoff_on_resume: _,
        session_self_read_root_files: _,
        bot_self_read_root_files: _,
    } = instructions;
    let SkillSpec {
        user_dir,
        project_dir,
        subagent_dir,
        extra_user_dirs: _,
        user_command_dirs: _,
        project_command_dirs: _,
        subagent_format: _,
        override_store: _,
    } = skills;
    let Capabilities {
        room_routing,
        auto_fallback,
        af_coding_delegation,
        text_only_one_shot,
        supports_session_continuation,
        live_todo_stream,
        live_subagent_stream,
        live_tool_approval,
        interactive_question,
        subagents,
        fork_handoff,
        images,
        plan_mode,
        subagent_stop,
        history_hide,
        hooks,
        skill_switches,
        mcp_sse,
        forbids_supervised_mutating_mcp,
        cli_memory,
        auto_edit_tool_approval,
        bot_routing: _,
        auto_fallback_priority: _,
        supports_isolated_bot_resume: _,
        read_only: _,
        usage_mode: _,
        usage_tokens: _,
        config_dir_override: _,
        display_only_text: _,
    } = capabilities;
    let ProviderAccountCapabilities {
        official_login,
        identity_verification,
        isolated_multi_profile,
        individual_logout,
        concurrent_multi_account,
        per_account_usage_source,
        latest_version_check,
        opt_in_auto_update: _,
    } = provider.account_capabilities();
    let TodoTrackingCapability {
        scoped_mcp,
        native_availability: _,
        capture_kind: _,
        can_disable_native: _,
    } = provider.todo_tracking_capability();
    [
        ("room_routing", room_routing == BotRouting::DeskMcpTools),
        ("auto_fallback", auto_fallback),
        ("af_coding_delegation", af_coding_delegation),
        ("text_only_one_shot", text_only_one_shot),
        ("display_text", capabilities.supports_display_text(true)),
        (
            "supports_session_continuation",
            supports_session_continuation,
        ),
        ("live_todo_stream", live_todo_stream.is_supported()),
        ("live_subagent_stream", live_subagent_stream.is_supported()),
        ("live_tool_approval", live_tool_approval),
        ("auto_edit_tool_approval", auto_edit_tool_approval),
        ("interactive_question", interactive_question),
        ("subagents", subagents),
        ("fork_handoff", fork_handoff),
        ("images", images),
        ("plan_mode", plan_mode),
        ("subagent_stop", subagent_stop),
        ("history_hide", history_hide),
        ("hooks", hooks),
        ("skill_switches", skill_switches),
        ("mcp_sse", mcp_sse != McpSseSupport::Unsupported),
        (
            "forbids_supervised_mutating_mcp",
            !forbids_supervised_mutating_mcp,
        ),
        ("cli_memory", !matches!(cli_memory, CliMemory::Unknown)),
        ("official_login", official_login),
        ("identity_verification", identity_verification),
        ("isolated_multi_profile", isolated_multi_profile),
        ("individual_logout", individual_logout),
        ("concurrent_multi_account", concurrent_multi_account),
        ("per_account_usage_source", per_account_usage_source),
        ("latest_version_check", latest_version_check),
        ("reasoning_effort", reasoning_effort),
        (
            "visual_decision",
            visual_decision == VisualDecisionSupport::EveryModel,
        ),
        (
            "quota_refresh",
            quota_refresh != QuotaRefreshPolicy::NotTracked,
        ),
        ("reports_compaction", reports_compaction),
        ("cli_sync", cli_sync.is_some()),
        ("config_root", config_root.is_some()),
        ("skills.user_dir", user_dir.is_some()),
        ("skills.project_dir", project_dir.is_some()),
        ("skills.subagent_dir", subagent_dir.is_some()),
        (
            "skill_transport",
            provider.skill_transport() != SkillTransport::Host,
        ),
        (
            "session_work_tools_mcp",
            provider.supports_session_work_tools_mcp(),
        ),
        ("todo_scoped_mcp", scoped_mcp),
    ]
    .into_iter()
    .filter(|(_, open)| !open)
    .map(|(capability, _)| capability)
    .collect()
}

const GAP_LIST_GUIDE: &str = "tools/provider-capability-gaps.txt (ADR-0013 §2.9)";

fn is_issue_number(field: &str) -> bool {
    field.strip_prefix('#').is_some_and(|number| {
        number.starts_with(|first: char| ('1'..='9').contains(&first))
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

pub fn capability_gap_problems(list: &str) -> Vec<String> {
    let closed: BTreeSet<(&str, &str)> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| {
            closed_capabilities(provider)
                .into_iter()
                .map(move |capability| (provider.id(), capability))
        })
        .collect();
    let mut listed = BTreeSet::new();
    let mut problems = Vec::new();
    if !list.is_empty() && !list.ends_with('\n') {
        problems.push("the last line has no line break".to_string());
    }
    for line in list.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [provider, capability, issue] = fields[..] else {
            problems.push(format!("not `<provider> <capability> #<issue>`: {line}"));
            continue;
        };
        if !is_issue_number(issue) {
            problems.push(format!("not an issue number: {line}"));
        }
        if !listed.insert((provider, capability)) {
            problems.push(format!("{provider} {capability} is listed twice"));
        }
    }
    problems.extend(closed.difference(&listed).map(|(provider, capability)| {
        format!(
            "{provider} {capability} is closed without an issue number; add a line to {GAP_LIST_GUIDE}"
        )
    }));
    problems.extend(listed.difference(&closed).map(|(provider, capability)| {
        format!("{provider} {capability} is not closed; remove its line from {GAP_LIST_GUIDE}")
    }));
    problems
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "synthetic-provider"))]
    #[test]
    fn every_closed_capability_of_every_registered_provider_names_an_issue() {
        use super::{
            GAP_LIST_GUIDE, UNVERIFIABLE_OPEN_CAPABILITIES,
            all_registered_capability_wiring_problems, capability_gap_problems,
        };

        let gaps = include_str!("../../../../../tools/provider-capability-gaps.txt");
        assert_eq!(capability_gap_problems(gaps), Vec::<String>::new());

        let probe_root = std::env::temp_dir().join(format!("af-cap-wiring-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&probe_root);
        std::fs::create_dir_all(&probe_root).expect("probe root");
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("tokio runtime");
        let wiring_problems = rt.block_on(all_registered_capability_wiring_problems(&probe_root));
        let _ = std::fs::remove_dir_all(&probe_root);
        assert_eq!(wiring_problems, Vec::<String>::new());
        assert!(!UNVERIFIABLE_OPEN_CAPABILITIES.is_empty());
        assert!(
            UNVERIFIABLE_OPEN_CAPABILITIES
                .iter()
                .all(|(name, reason)| !name.is_empty() && !reason.is_empty())
        );

        let format = "not `<provider> <capability> #<issue>`: ";
        let no_line_break = format!("{gaps}claude images #1");
        for (list, problem) in [
            (format!("{gaps}\n"), format.to_string()),
            (
                format!("{gaps}claude images\n"),
                format!("{format}claude images"),
            ),
            (
                format!("{gaps}claude images #0\n"),
                "not an issue number: claude images #0".to_string(),
            ),
            (
                format!("{no_line_break}\n{no_line_break}\n"),
                "claude images is listed twice".to_string(),
            ),
            (
                format!("{no_line_break}\n"),
                format!("claude images is not closed; remove its line from {GAP_LIST_GUIDE}"),
            ),
            (no_line_break, "the last line has no line break".to_string()),
        ] {
            let found = capability_gap_problems(&list);
            assert!(found.contains(&problem), "{problem}: {found:#?}");
        }
    }
}
