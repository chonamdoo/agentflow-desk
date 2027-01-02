use af_desk_server::model_discovery::{DiscoveryBatch, DiscoveryFailure};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::capability_gaps::{capability_gap_problems, closed_capabilities};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, by, call, item};

const LOCAL: SupportedProvider = SupportedProvider::SyntheticLocal;
const WITH_LOGIN: SupportedProvider = SupportedProvider::Synthetic;
const NO_LOGIN_COMMAND: &str = "Synthetic Local runs without a login command";
const CAPABILITY_GAPS: &str = include_str!("../../../../../tools/provider-capability-gaps.txt");

#[test]
fn a_newly_registered_provider_must_name_an_issue_for_each_closed_capability() {
    let gaps: Vec<String> = [WITH_LOGIN, LOCAL]
        .into_iter()
        .flat_map(|provider| {
            closed_capabilities(provider)
                .into_iter()
                .map(move |capability| format!("{} {capability}", provider.id()))
        })
        .collect();
    assert_eq!(capability_gap_problems(CAPABILITY_GAPS).len(), gaps.len());

    let numbered: String = gaps.iter().map(|gap| format!("{gap} #1\n")).collect();
    assert_eq!(
        capability_gap_problems(&format!("{CAPABILITY_GAPS}{numbered}")),
        Vec::<String>::new()
    );
}

fn fake_turn_off_always_fails(
    _transport: &mut af_desk_server::providers::TurnTransport,
) -> Result<(), af_desk_server::providers::ProviderError> {
    Err(af_desk_server::providers::cli_memory_not_off())
}

struct FakeUnwiredAdapter;

impl af_desk_server::providers::PermissionMapping for FakeUnwiredAdapter {
    type Plan = ();

    fn permission_plan(&self, _permission: af_desk_server::providers::ResolvedPermission) {}
}

impl af_desk_server::providers::TurnLauncher for FakeUnwiredAdapter {
    fn launch(
        &self,
        _request: &af_desk_server::providers::TurnRequest<'_>,
    ) -> af_desk_server::providers::TurnTransport {
        af_desk_server::providers::TurnTransport::OneShotCli {
            spawn: af_desk_server::providers::ProcessSpec {
                input: Some("constant".to_string()),
                args: vec!["-p".to_string()],
                env: std::collections::BTreeMap::new(),
                env_remove: Vec::new(),
                login_guard: af_desk_server::providers::login_dirs::LoginDirGuard::Unguarded,
                settings_at: None,
                write_boundary: Default::default(),
            },
            dialect: af_desk_server::providers::StreamDialect::CodexJsonl,
            startup_timeout: af_desk_server::providers::StartupTimeout::Standard,
            interactive_control: None,
        }
    }
}

impl af_desk_server::providers::SetupProbe for FakeUnwiredAdapter {
    async fn probe(
        &self,
        _env: &af_desk_server::setup_status::SetupProbeEnv,
    ) -> af_desk_server::setup_status::SetupCheck {
        af_desk_server::setup_status::SetupCheck {
            id: "fake-unwired".to_string(),
            label: "Fake Unwired".to_string(),
            state: "unknown".to_string(),
            installed: false,
            version: None,
            executable_path: None,
            logged_in: None,
            auth_method: None,
            account: None,
            login_expires_at: None,
            login_deferred_to_session: false,
            sdk_required: false,
            message: String::new(),
            detail: None,
            fix: None,
            duration_ms: 0,
            broken: Vec::new(),
        }
    }
}

impl af_desk_server::providers::ModelDiscoverer for FakeUnwiredAdapter {
    async fn discover(
        &self,
        _ctx: &af_desk_server::providers::DiscoveryContext<'_>,
    ) -> Result<DiscoveryBatch, DiscoveryFailure> {
        Ok(DiscoveryBatch::from_models(Vec::new()))
    }
}

impl af_desk_server::providers::QuotaProbe for FakeUnwiredAdapter {
    async fn probe_quota(
        &self,
        _data_dir: &std::path::Path,
        _home: &std::path::Path,
        _env_path: Option<&str>,
        _account: Option<&Value>,
    ) -> Option<Vec<af_desk_server::cli_turn_types::CliRateLimitWindow>> {
        None
    }
}

impl af_desk_server::providers::ProviderAdapter for FakeUnwiredAdapter {
    const ORCHESTRATION_TRANSPORT: af_desk_server::providers::OrchestrationTransport =
        af_desk_server::providers::OrchestrationTransport::StreamJson;
    const ACCOUNT_CAPABILITIES: af_protocol::ProviderAccountCapabilities =
        af_protocol::ProviderAccountCapabilities {
            official_login: true,
            identity_verification: true,
            isolated_multi_profile: true,
            individual_logout: true,
            concurrent_multi_account: true,
            per_account_usage_source: true,
            latest_version_check: true,
            opt_in_auto_update: false,
        };
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Unavailable,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        };
    const DESCRIPTOR: af_desk_server::providers::ProviderDescriptor =
        af_desk_server::providers::ProviderDescriptor {
            id: "fake-unwired",
            aliases: &[],
            binary_name: "fake-unwired",
            display_name: "Fake Unwired",
            setup: af_desk_server::providers::SetupSpec {
                label: "Fake Unwired",
                subtitle: "unwired test adapter",
                install: af_desk_server::providers::InstallHint {
                    command: "false",
                    docs_url: None,
                },
                login_command: "",
                login_args: &[],
                local_login_interaction: None,
                remote_login_args: &[],
                remote_login_interaction: None,
                login_verification: af_desk_server::providers::LoginVerification::NotRequired,
                legacy_account_aliases: &[],
                oauth_origins: &[],
                device_verification_origins: &[],
                sdk_required: false,
            },
            instructions: af_desk_server::providers::InstructionPolicy {
                channel: af_desk_server::providers::InstructionChannel::FirstTurnPrompt,
                handoff_on_resume: false,
                reports_compaction: true,
                session_self_read_root_files: &[],
                bot_self_read_root_files: &[],
            },
            models: af_desk_server::providers::ModelPolicy {
                refresh: af_desk_server::providers::ModelRefreshPolicy::ManualOnly,
                reasoning_effort: true,
                strict_live_effort_validation: false,
                visual_decision: af_desk_server::providers::VisualDecisionSupport::EveryModel,
                boxing_decision: af_desk_server::providers::VisualDecisionSupport::Unsupported,
            },
            quota_refresh: af_desk_server::providers::QuotaRefreshPolicy::ManualOnly,
            limit_scope: af_protocol::providers::LimitScope::Account,
            min_usage_interval_secs: 0,
            cli_sync: Some(af_desk_server::providers::CliSyncSpec {
                user_dir: "bad/dir",
                file_name: "../AGENTS.md",
                project_legacy_file: None,
            }),
            config_root: Some(af_desk_server::providers::ConfigRootSpec {
                dir: "bad/config",
                blocked_files: &[],
                editable_files: &[],
                write_root: af_protocol::policy::ConfigWriteRoot::Home,
            }),
            team: af_desk_server::providers::team_records::TeamSpec::NONE,
            login_store: None,
            login_dir_rule: af_desk_server::providers::login_dirs::LoginDirRule::NoFileTools,
            account_env: af_desk_server::providers::AccountEnvSpec {
                catalog_env_prefixes: &[],
                profile_dir: af_desk_server::providers::ProfileDirEnv::Custom(""),
                isolated_extra_env: &[],
                subscription_env_removals: &[],
                isolated_only_subscription_removals: &[],
                subscription_guard: af_desk_server::providers::SubscriptionGuard::Off,
                api_key: af_desk_server::providers::ApiKeyEnv {
                    api_key_var: "",
                    base_url_var: None,
                    clear_vars_without_endpoint: &[],
                    always_clear_vars: &[],
                },
            },
            turn: af_desk_server::providers::TurnSpec {
                startup_timeout: af_desk_server::providers::StartupTimeout::Standard,
                output: af_desk_server::providers::TurnOutput::Stream(
                    af_desk_server::providers::StreamDialect::CodexJsonl,
                ),
            },
            capabilities: af_desk_server::providers::Capabilities {
                room_routing: af_desk_server::providers::BotRouting::DeskMcpTools,
                bot_routing: af_desk_server::providers::BotRouting::DeskMcpTools,
                auto_fallback: true,
                auto_fallback_priority: None,
                af_coding_delegation: true,
                text_only_one_shot: true,
                display_only_text: Some(af_desk_server::providers::display_text::DisplayOnlyText {
                    effort: "",
                }),
                supports_isolated_bot_resume: false,
                supports_session_continuation: true,
                read_only: af_desk_server::providers::ReadOnlySupport::Native,
                usage_mode: af_protocol::providers::UsageMode::PerTurnDelta,
                usage_tokens: af_protocol::providers::UsageTokenOverlap::NONE,
                live_todo_stream: af_desk_server::providers::StructuredProgressSupport::Supported,
                live_subagent_stream:
                    af_desk_server::providers::StructuredProgressSupport::Supported,
                deliver_now: false,
                live_tool_approval: true,
                auto_edit_tool_approval: true,
                interactive_question: true,
                subagents: true,
                fork_handoff: true,
                images: true,
                plan_mode: true,
                subagent_stop: true,
                history_hide: true,
                isolated_history: false,
                hooks: true,
                mcp_transport: af_desk_server::providers::SkillTransport::Stdio,
                skills_mcp: true,
                session_work_tools_mcp: false,
                skill_switches: true,
                mcp_sse: af_desk_server::providers::McpSseSupport::Native,
                forbids_supervised_mutating_mcp: false,
                config_dir_override: true,
                cli_memory: af_desk_server::providers::CliMemory::AutoSaves {
                    turn_off: fake_turn_off_always_fails,
                    drops_resume: true,
                },
            },
            af_worker: af_desk_server::providers::AfWorkerSpec {
                exec_args: af_desk_server::providers::WorkerExecArgs::NONE,
                managed_cost_unobserved: false,
                model_flag: None,
                effort_arg: af_desk_server::providers::EffortArgFormat::None,
                non_interactive_exec_args:
                    af_desk_server::providers::never_non_interactive_exec_args,
            },
            isolation_args: af_desk_server::providers::IsolationArgs {
                session: &[],
                bot_extra: &[],
                af_worker: &[],
            },
            skills: af_desk_server::providers::SkillSpec {
                user_dir: Some("/abs/skills"),
                extra_user_dirs: &[],
                project_dir: Some("../skills"),
                user_command_dirs: &[],
                project_command_dirs: &[],
                subagent_dir: Some(".fake/agents"),
                subagent_format: af_desk_server::providers::SubagentFormat::None,
                override_store: None,
            },
            hooks: af_desk_server::providers::HookSpec::NONE,
            unrecorded_worker: false,
            cli_update: af_desk_server::providers::CliUpdateSpec {
                managed_local_cli: false,
                latest_version_check: false,
                opt_in_auto_update: false,
                update_argv: &[],
                disable_auto_update_env: None,
                latest_version_source: None,
                install_methods: &[],
            },
        };

    async fn check_post_update_account_auth(
        &self,
        _input: af_desk_server::providers::PostUpdateAuthCheckInput,
    ) -> af_desk_server::provider_update_auto::AccountAuthCheckState {
        af_desk_server::provider_update_auto::AccountAuthCheckState::CheckFailed {
            reason_code: "unwired".to_string(),
        }
    }

    fn resolve_model_orchestration(
        &self,
        _query: &af_desk_server::providers::ModelOrchestrationQuery<'_>,
    ) -> af_protocol::pm_delegation::OrchestrationCapability {
        af_protocol::pm_delegation::OrchestrationCapability::UNKNOWN_FAIL_CLOSED
    }
}

#[tokio::test]
async fn fake_unwired_open_capabilities_fail_wiring_check_while_real_providers_pass() {
    use af_desk_server::providers::capability_gaps::{
        CapabilityVerification, PARTIAL_OPEN_CAPABILITIES, ProviderCapabilityKey,
        UNVERIFIABLE_OPEN_CAPABILITIES, capability_wiring_problems_for_adapter,
    };

    struct FakeConflictAdapter;

    impl af_desk_server::providers::PermissionMapping for FakeConflictAdapter {
        type Plan = ();

        fn permission_plan(&self, _permission: af_desk_server::providers::ResolvedPermission) {}
    }

    impl af_desk_server::providers::TurnLauncher for FakeConflictAdapter {
        fn launch(
            &self,
            request: &af_desk_server::providers::TurnRequest<'_>,
        ) -> af_desk_server::providers::TurnTransport {
            FakeUnwiredAdapter.launch(request)
        }
    }

    impl af_desk_server::providers::SetupProbe for FakeConflictAdapter {
        async fn probe(
            &self,
            env: &af_desk_server::setup_status::SetupProbeEnv,
        ) -> af_desk_server::setup_status::SetupCheck {
            FakeUnwiredAdapter.probe(env).await
        }
    }

    impl af_desk_server::providers::ModelDiscoverer for FakeConflictAdapter {
        async fn discover(
            &self,
            ctx: &af_desk_server::providers::DiscoveryContext<'_>,
        ) -> Result<DiscoveryBatch, DiscoveryFailure> {
            FakeUnwiredAdapter.discover(ctx).await
        }
    }

    impl af_desk_server::providers::QuotaProbe for FakeConflictAdapter {
        async fn probe_quota(
            &self,
            data_dir: &std::path::Path,
            home: &std::path::Path,
            env_path: Option<&str>,
            account: Option<&Value>,
        ) -> Option<Vec<af_desk_server::cli_turn_types::CliRateLimitWindow>> {
            FakeUnwiredAdapter
                .probe_quota(data_dir, home, env_path, account)
                .await
        }
    }

    impl af_desk_server::providers::ProviderAdapter for FakeConflictAdapter {
        const ORCHESTRATION_TRANSPORT: af_desk_server::providers::OrchestrationTransport =
            af_desk_server::providers::OrchestrationTransport::StreamJson;
        const ACCOUNT_CAPABILITIES: af_protocol::ProviderAccountCapabilities =
            af_protocol::ProviderAccountCapabilities {
                official_login: false,
                identity_verification: false,
                isolated_multi_profile: false,
                individual_logout: false,
                concurrent_multi_account: true,
                per_account_usage_source: false,
                latest_version_check: false,
                opt_in_auto_update: false,
            };
        const DESCRIPTOR: af_desk_server::providers::ProviderDescriptor =
            af_desk_server::providers::ProviderDescriptor {
                id: "fake-conflict",
                capabilities: af_desk_server::providers::Capabilities {
                    images: false,
                    room_routing: af_desk_server::providers::BotRouting::ResponseTags,
                    auto_fallback: false,
                    af_coding_delegation: false,
                    text_only_one_shot: false,
                    display_only_text: None,
                    supports_session_continuation: false,
                    live_todo_stream:
                        af_desk_server::providers::StructuredProgressSupport::Unsupported,
                    live_subagent_stream:
                        af_desk_server::providers::StructuredProgressSupport::Unsupported,
                    deliver_now: false,
                    live_tool_approval: false,
                    auto_edit_tool_approval: false,
                    interactive_question: false,
                    subagents: false,
                    fork_handoff: false,
                    plan_mode: false,
                    subagent_stop: false,
                    history_hide: false,
                    isolated_history: false,
                    hooks: false,
                    skills_mcp: false,
                    session_work_tools_mcp: true,
                    skill_switches: false,
                    mcp_sse: af_desk_server::providers::McpSseSupport::Unsupported,
                    forbids_supervised_mutating_mcp: true,
                    cli_memory: af_desk_server::providers::CliMemory::NeverSaves,
                    ..FakeUnwiredAdapter::DESCRIPTOR.capabilities
                },
                cli_sync: None,
                config_root: None,
                skills: af_desk_server::providers::SkillSpec {
                    user_dir: None,
                    extra_user_dirs: &[],
                    project_dir: None,
                    user_command_dirs: &[],
                    project_command_dirs: &[],
                    subagent_dir: None,
                    subagent_format: af_desk_server::providers::SubagentFormat::None,
                    override_store: None,
                },
                quota_refresh: af_desk_server::providers::QuotaRefreshPolicy::NotTracked,
                models: af_desk_server::providers::ModelPolicy {
                    reasoning_effort: false,
                    ..FakeUnwiredAdapter::DESCRIPTOR.models
                },
                ..FakeUnwiredAdapter::DESCRIPTOR
            };

        async fn check_post_update_account_auth(
            &self,
            _input: af_desk_server::providers::PostUpdateAuthCheckInput,
        ) -> af_desk_server::provider_update_auto::AccountAuthCheckState {
            af_desk_server::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "unwired".to_string(),
            }
        }

        fn resolve_model_orchestration(
            &self,
            _query: &af_desk_server::providers::ModelOrchestrationQuery<'_>,
        ) -> af_protocol::pm_delegation::OrchestrationCapability {
            af_protocol::pm_delegation::OrchestrationCapability::UNKNOWN_FAIL_CLOSED
        }
    }

    struct ProbeRootGuard(std::path::PathBuf);
    impl Drop for ProbeRootGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let probe_root = std::env::temp_dir().join(format!("af-fake-wiring-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&probe_root);
    std::fs::create_dir_all(&probe_root).expect("probe root");
    let _guard = ProbeRootGuard(probe_root.clone());

    let found = capability_wiring_problems_for_adapter(&FakeUnwiredAdapter, &probe_root).await;
    let mut expected_unwired = vec![
        "room_routing",
        "auto_fallback",
        "af_coding_delegation",
        "text_only_one_shot",
        "display_text",
        "supports_session_continuation",
        "live_todo_stream",
        "live_subagent_stream",
        "subagents",
        "live_tool_approval",
        "auto_edit_tool_approval",
        "interactive_question",
        "fork_handoff",
        "images",
        "plan_mode",
        "subagent_stop",
        "history_hide",
        "hooks",
        "skill_switches",
        "mcp_sse",
        "forbids_supervised_mutating_mcp",
        "cli_memory",
        "official_login",
        "identity_verification",
        "isolated_multi_profile",
        "individual_logout",
        "latest_version_check",
        "reasoning_effort",
        "quota_refresh",
        "cli_sync",
        "config_root",
        "skills.user_dir",
        "skills.project_dir",
        "skills.subagent_dir",
        "skills_mcp",
    ];
    if !af_desk_server::mcp_schema_compat::is_class_b_off() {
        expected_unwired.push("todo_scoped_mcp");
    }
    for capability in expected_unwired {
        let prefix = format!("fake-unwired {capability} is open without wiring:");
        assert!(
            found.iter().any(|entry| entry.starts_with(&prefix)),
            "missing wiring failure for {capability}: {found:#?}"
        );
    }

    let conflict_found =
        capability_wiring_problems_for_adapter(&FakeConflictAdapter, &probe_root).await;
    for capability in [
        "concurrent_multi_account",
        "visual_decision",
        "session_work_tools_mcp",
    ] {
        let prefix = format!("fake-conflict {capability} is open without wiring:");
        assert!(
            conflict_found
                .iter()
                .any(|entry| entry.starts_with(&prefix)),
            "missing conflict failure for {capability}: {conflict_found:#?}"
        );
    }

    for (desc, issues, skills) in [
        (
            <FakeUnwiredAdapter as af_desk_server::providers::ProviderAdapter>::DESCRIPTOR,
            &found,
            true,
        ),
        (
            <FakeConflictAdapter as af_desk_server::providers::ProviderAdapter>::DESCRIPTOR,
            &conflict_found,
            false,
        ),
    ] {
        let advertised = desc.to_dto(true).capabilities;
        assert_eq!(advertised.skills_mcp, skills);
        assert_eq!(advertised.session_work_tools_mcp, !skills);
        let closed = if skills {
            "session_work_tools_mcp"
        } else {
            "skills_mcp"
        };
        assert!(
            !issues
                .iter()
                .any(|issue| issue.starts_with(&format!("{} {closed} ", desc.id)))
        );
    }

    for provider in SupportedProvider::ALL {
        let problems = provider.capability_wiring_problems(&probe_root).await;
        if provider == WITH_LOGIN {
            assert_eq!(
                problems,
                vec![
                    "synthetic af_coding_delegation is open without wiring: af_worker.exec_args.full_bypass is empty"
                        .to_string(),
                    "synthetic forbids_supervised_mutating_mcp is open without wiring: requires live_tool_approval, interactive approval channel, and mutating external_mcp attachment"
                        .to_string(),
                ]
            );
        } else if provider == LOCAL {
            assert_eq!(
                problems,
                vec![
                    "synthetic-local forbids_supervised_mutating_mcp is open without wiring: requires live_tool_approval, interactive approval channel, and mutating external_mcp attachment"
                        .to_string(),
                ]
            );
        } else {
            assert_eq!(problems, Vec::<String>::new(), "{}", provider.id());
        }
    }

    assert_eq!(
        PARTIAL_OPEN_CAPABILITIES.len() + UNVERIFIABLE_OPEN_CAPABILITIES.len(),
        ProviderCapabilityKey::ALL
            .iter()
            .filter(|key| !matches!(key.verification(), CapabilityVerification::Checked))
            .count()
    );
    assert!(
        UNVERIFIABLE_OPEN_CAPABILITIES
            .iter()
            .any(|(name, reason)| *name == "reports_compaction" && !reason.is_empty())
    );
}

#[tokio::test]
async fn a_provider_without_a_login_is_ready_once_installed_and_never_offers_a_login_command() {
    let install = Install::existing_before_the_provider_was_registered(LOCAL, "no-login");
    let db = install.open_db();
    db.with_conn(|conn| {
        for provider in [LOCAL, WITH_LOGIN] {
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, created_at, updated_at) \
                 VALUES (?1, ?2, ?2, 'subscription_cli', 1, 'host_default', 't', 't')",
                af_desk_db::rusqlite::params![format!("acc-{}", provider.id()), provider.id()],
            )?;
        }
        Ok(())
    })
    .expect("seed accounts");
    drop(db);
    let srv = install.boot().await;

    let (status, setup) = call(srv.port(), Method::GET, "/api/setup/status", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    assert_eq!(setup["ready"], true, "{setup}");
    let check = by(&setup["checks"], |row| row["id"] == LOCAL.id()).expect("local check");
    assert_eq!(check["installed"], true, "{check}");
    assert_eq!(check["state"], "ok", "{check}");
    assert_eq!(check["loginDeferredToSession"], false, "{check}");
    assert_eq!(check["loggedIn"], Value::Null, "{check}");
    assert_eq!(check["fix"], Value::Null, "{check}");

    let (_, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    let (_, listed) = call(
        srv.port(),
        Method::GET,
        "/api/providers/contracts",
        Value::Null,
    )
    .await;
    for (provider, login_command) in [
        (LOCAL, Value::Null),
        (WITH_LOGIN, json!("synthetic-cli login")),
    ] {
        let sent = by(&snapshot["providers"], |row| row["id"] == provider.id())
            .expect("provider in snapshot");
        assert_eq!(sent["loginCommand"], login_command, "{sent}");
        let contract = by(&listed["contracts"], |row| row["id"] == provider.id())
            .expect("provider in contracts");
        let has_login = !login_command.is_null();
        assert_eq!(contract["auth"]["allowsCliLogin"], has_login, "{contract}");
        assert_eq!(
            contract["auth"]["allowsUnauthenticatedLocal"], !has_login,
            "{contract}"
        );
    }

    for (path, code) in [
        ("/api/setup/login/ID", "unknown_tool"),
        (
            "/api/provider-accounts/acc-ID/login-command",
            "unknown_provider",
        ),
    ] {
        let (status, refused) = call(
            srv.port(),
            Method::POST,
            &path.replace("ID", LOCAL.id()),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{path}: {refused}");
        assert_eq!(
            refused["error"]["message"], NO_LOGIN_COMMAND,
            "{path}: {refused}"
        );
        let (status, offered) = call(
            srv.port(),
            Method::POST,
            &path.replace("ID", WITH_LOGIN.id()),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {offered}");
        assert_eq!(
            offered["command"], "synthetic-cli login",
            "{path}: {offered}"
        );
    }

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn an_auth_failure_of_a_provider_without_a_login_does_not_tell_the_owner_to_log_in() {
    let install = Install::whose_cli_prints(
        LOCAL,
        "no-login-auth-failure",
        r#"{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired, please log in","session_id":"local-s-1","api_error_status":401}"#,
    );
    let srv = install.boot().await;

    let snapshot = install
        .first_turn(srv.port(), LOCAL.id())
        .await
        .expect("turn");
    let error = &item(&snapshot, "error").expect("error item")["error"];
    assert_eq!(error["code"], "auth_required", "{error}");
    let message = error["message"].as_str().expect("message");
    assert!(message.contains("로그인 명령이 없습니다"), "{message}");
    assert!(!message.contains("설정에서 로그인"), "{message}");

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_provider_without_price_limits_mcp_or_tools_answers_and_reports_each_as_unknown() {
    let install = Install::whose_cli_prints(
        LOCAL,
        "no-extras",
        r#"{"type":"result","result":"first answer","session_id":"local-s-1","usage":{"input_tokens":12,"output_tokens":3}}"#,
    );
    let db = install.open_db();
    db.upsert_mcp_install(&json!({
        "installId": "ext-local",
        "catalogId": "custom",
        "name": "Ext Local",
        "publisher": "test",
        "trustTier": "community_pinned",
        "category": "dev_code",
        "transport": "stdio",
        "riskTier": "read_only",
        "pinnedVersion": "1.0.0",
        "enabled": true,
        "ownerConfirmed": true,
        "specWithoutSecrets": {"type": "stdio", "command": "echo", "args": ["ok"]},
        "targetProviders": [LOCAL.id()],
        "targetBotIds": []
    }))
    .expect("install mcp");
    let (_, ext_local_cas) = db
        .get_mcp_install_with_snapshot("ext-local")
        .expect("cas snapshot");
    db.record_mcp_install_test_result(
        "ext-local",
        true,
        None,
        Some(&"b".repeat(64)),
        &[json!({"name": "ping_ext", "description": "Ping"})],
        &ext_local_cas,
    )
    .expect("mark mcp tested")
    .expect("cas match");
    drop(db);
    let srv = install.boot().await;

    let snapshot = install
        .first_turn(srv.port(), LOCAL.id())
        .await
        .expect("turn");
    let answer = item(&snapshot, "assistant_message").expect("answer");
    assert!(answer.to_string().contains("first answer"), "{answer}");
    let args = install.turn_args();
    let flags: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| arg.starts_with("--"))
        .collect();
    assert!(flags.contains(&"--no-tools"), "{args:?}");
    assert!(!flags.iter().any(|flag| flag.contains("mcp")), "{args:?}");

    let sid = snapshot["session"]["id"].as_str().expect("session id");
    let (_, usage) = call(
        srv.port(),
        Method::GET,
        &format!("/api/usage/sessions/{sid}"),
        Value::Null,
    )
    .await;
    assert_eq!(usage["totals"]["turns"], 1, "{usage}");
    assert_eq!(usage["totals"]["inputTokens"], 12, "{usage}");
    assert_eq!(usage["totals"]["costStatus"], "unknown", "{usage}");
    assert_eq!(usage["totals"]["resolvedCostUsd"], Value::Null, "{usage}");
    assert_eq!(usage["totals"]["unpricedTurns"], 1, "{usage}");

    let (_, limits) = call(
        srv.port(),
        Method::GET,
        "/api/usage/limits?headroom=new_task",
        Value::Null,
    )
    .await;
    assert!(
        by(&limits["windows"], |row| row["provider"] == LOCAL.id()).is_none(),
        "{limits}"
    );
    let headroom = by(&limits["headroom"]["candidates"], |row| {
        row["provider"] == LOCAL.id()
    })
    .expect("headroom candidate");
    assert_eq!(headroom["eligibility"], "blocked", "{headroom}");
    assert_eq!(headroom["reason"], "not_tracked", "{headroom}");
    assert_eq!(
        headroom["limitingRemainingPercent"],
        Value::Null,
        "{headroom}"
    );

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn custom_mcp_install_attaches_only_after_connection_test_across_all_providers() {
    use af_desk_server::mcp_marketplace_runtime::{
        ExternalMcpScope, maybe_prepare_external_mcp_installs_with_class_b_off,
    };
    use af_desk_server::providers::{IsolationScope, ResolvedPermission};
    use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};

    let install = Install::existing_before_the_provider_was_registered(
        WITH_LOGIN,
        "custom-mcp-connection-gate",
    );
    let srv = install.boot().await;
    let state = srv.state();
    let db = std::sync::Arc::clone(state.db.as_ref().expect("db"));
    let vault = std::sync::Arc::clone(&state.vault);
    let data_dir = install.root.join("data");

    let mcp_script = install.root.join("fake-custom-mcp.sh");
    std::fs::write(
        &mcp_script,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"custom-gate-mcp","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping_custom","description":"Ping","inputSchema":{"type":"object","properties":{}}}]}}\n'
      exit 0 ;;
  esac
done
"#,
    )
    .expect("write fake mcp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mcp_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake mcp");
    }

    let (st, created) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": mcp_script.display().to_string(),
                "args": []
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["install"]["lastTestOk"], Value::Null, "{created}");
    assert_eq!(
        created["install"]["riskTier"], "mutating_requires_approval",
        "{created}"
    );
    assert!(SupportedProvider::ALL.len() >= 4);

    let full_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );
    for provider in SupportedProvider::ALL {
        let before = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            before.is_none(),
            "untested custom MCP must not attach for {}",
            provider.id()
        );
    }

    let (test_st, tested) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/installs/custom-unseen-gate/test",
        json!({}),
    )
    .await;
    assert_eq!(test_st, StatusCode::OK, "{tested}");
    assert_eq!(tested["install"]["lastTestOk"], true, "{tested}");

    for provider in SupportedProvider::ALL {
        let after = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await
        .unwrap_or_else(|| panic!("tested custom MCP must attach for {}", provider.id()));
        assert_eq!(after.attachment.servers.len(), 1);
        assert_eq!(after.attachment.servers[0].install_id, "custom-unseen-gate");
    }

    let (re_st, reinstalled) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": mcp_script.display().to_string(),
                "args": ["--updated"]
            }
        }),
    )
    .await;
    assert_eq!(re_st, StatusCode::CREATED, "{reinstalled}");
    assert_eq!(
        reinstalled["install"]["lastTestOk"],
        Value::Null,
        "{reinstalled}"
    );
    for provider in SupportedProvider::ALL {
        let after_update = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            after_update.is_none(),
            "updated custom MCP must wait for re-test for {}",
            provider.id()
        );
    }

    let (no_args_st, no_args_installed) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "spec": {
                "type": "stdio",
                "command": mcp_script.display().to_string()
            },
            "secrets": { "API_TOKEN": "token-v1" }
        }),
    )
    .await;
    assert_eq!(no_args_st, StatusCode::CREATED, "{no_args_installed}");
    assert_eq!(
        no_args_installed["install"]["specWithoutSecrets"]["args"],
        json!([]),
        "{no_args_installed}"
    );
    assert_eq!(
        no_args_installed["install"]["lastTestOk"],
        Value::Null,
        "{no_args_installed}"
    );

    let (test2_st, tested2) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/installs/custom-unseen-gate/test",
        json!({}),
    )
    .await;
    assert_eq!(test2_st, StatusCode::OK, "{tested2}");
    assert_eq!(tested2["install"]["lastTestOk"], true, "{tested2}");

    for provider in SupportedProvider::ALL {
        let attached = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await
        .unwrap_or_else(|| {
            panic!(
                "tested custom MCP without args must attach for {}",
                provider.id()
            )
        });
        assert_eq!(attached.attachment.servers.len(), 1);
        assert_eq!(
            attached.attachment.servers[0].install_id,
            "custom-unseen-gate"
        );
    }

    let (secret_st, secret_reinstalled) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "spec": {
                "type": "stdio",
                "command": mcp_script.display().to_string()
            },
            "secrets": { "API_TOKEN": "token-v2" }
        }),
    )
    .await;
    assert_eq!(secret_st, StatusCode::CREATED, "{secret_reinstalled}");
    assert_eq!(
        secret_reinstalled["install"]["lastTestOk"],
        Value::Null,
        "{secret_reinstalled}"
    );
    assert_eq!(
        secret_reinstalled["install"]["lastToolCount"],
        Value::Null,
        "{secret_reinstalled}"
    );
    assert_eq!(
        secret_reinstalled["install"]["toolManifestSha256"],
        Value::Null,
        "{secret_reinstalled}"
    );
    assert_eq!(
        secret_reinstalled["install"]["discoveredTools"],
        json!([]),
        "{secret_reinstalled}"
    );
    let rotated_key = secret_reinstalled["install"]["vaultRefs"]["API_TOKEN"]
        .as_str()
        .expect("rotated vaultRef")
        .strip_prefix("vault:")
        .expect("vault: prefix");
    let api_token_suffix = format!(
        ".{}",
        &af_desk_db::write::sha256_lower_hex(b"API_TOKEN")[..24]
    );
    assert!(
        rotated_key.starts_with("mcp.custom-unseen-gate.env.")
            && rotated_key.ends_with(&api_token_suffix),
        "{rotated_key}"
    );
    assert_eq!(
        vault.get_secret(rotated_key).as_deref().map(String::as_str),
        Some("token-v2")
    );
    for provider in SupportedProvider::ALL {
        let after_secret_change = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            after_secret_change.is_none(),
            "secret rotation must require re-test for {}",
            provider.id()
        );
    }

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}
