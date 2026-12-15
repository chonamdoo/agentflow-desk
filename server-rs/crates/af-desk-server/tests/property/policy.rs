use af_desk_server::policy_shadow::{ExecutionAutonomyKind, autonomy_input_for_kind};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::*;
use serde_json::json;

use super::runner;

#[test]
fn property_p01_policy_matrix() {
    use AutonomyLevel::*;
    use ElevationGrant::*;
    use ExecutionAutonomyKind::*;
    let kinds = [
        SessionTurn,
        Automation,
        BotTurn,
        RoomTurn,
        Routine,
        WorkflowStep,
        BotOneShot,
        CodexTestImage,
        RoleWake,
        Triangulation,
    ];
    let grants = [
        Absent,
        RequestBody,
        MobileStandard,
        BotOrSessionToken,
        Owner,
    ];
    let levels = [ReadOnly, Supervised, WorkspaceAuto, Full];
    let finite = (0..kinds.len() as u64).flat_map(|kind| {
        (0..16).flat_map(move |stop| {
            (0..2).flat_map(move |disabled| {
                (0..5).flat_map(move |grant| {
                    (0..4).map(move |cap| [kind, stop, disabled, grant, cap * 341, 0, 0])
                })
            })
        })
    });
    runner::check(
        "P-01",
        finite
            .chain(
                (0..1024)
                    .flat_map(|caps| (0..2).map(move |blackbox| [0, 0, 0, 4, caps, blackbox, 0])),
            )
            .chain((0..8).map(|selection| [0, 0, 0, 4, 1023, 0, selection])),
        [10, 16, 2, 5, 1024, 2, 8],
        2048,
        |[kind, stops, disabled, grant, caps, blackbox, selection]| {
            let mut autonomy = autonomy_input_for_kind(
                kinds[kind as usize],
                &json!({}),
                grants[grant as usize],
                blackbox != 0,
            );
            let cap = |i: usize| levels[((caps >> (2 * i)) & 3) as usize];
            autonomy.requested = cap(0);
            autonomy.owner_cap = cap(1);
            autonomy.parent_cap = cap(2);
            autonomy.shape_cap = cap(3);
            autonomy.unattended_cap = cap(4);
            let requested = if selection & 1 == 0 {
                "requested"
            } else {
                "disallowed"
            };
            let ready = selection & 2 == 0;
            let switch = selection & 4 != 0;
            let target = ModelResolutionInput {
                provider: "codex".into(),
                requested_model: Some(requested.into()),
                default_model: Some("fallback".into()),
                requested_account: AccountCandidate {
                    account: "account".into(),
                    ready,
                },
                backup_switch_enabled: switch,
                backup_accounts: vec![AccountCandidate {
                    account: "backup".into(),
                    ready: true,
                }],
                allowlist: ["requested", "fallback"]
                    .into_iter()
                    .flat_map(|model| {
                        ["account", "backup"].map(|account| AllowlistEntry {
                            provider: "codex".into(),
                            model: model.into(),
                            account: account.into(),
                        })
                    })
                    .collect(),
            };
            let input = PolicyInput {
                stop: StopInput {
                    host_mode: if stops & 1 == 0 {
                        HostMode::Normal
                    } else {
                        HostMode::BootHold
                    },
                    estop: stops & 2 != 0,
                    scope_paused: stops & 4 != 0,
                    project_paused: stops & 8 != 0,
                },
                disabled_providers: if disabled == 1 {
                    vec!["codex".into()]
                } else {
                    vec![]
                },
                target: PolicyModelTarget::Provider(target),
                protected_paths: ProtectedPathInput::default(),
                autonomy,
                provider_contract: Default::default(),
            };
            let decision = effective_policy(&input);
            if stops != 0 || disabled != 0 {
                if !matches!(decision, PolicyDecision::Deny(_))
                    || step_approval_decision(false).advances()
                {
                    return Err(format!("stop or rejection advanced: {decision:?}"));
                }
            } else if requested == "disallowed" || (!ready && !switch) {
                let reason = if requested == "disallowed" {
                    PolicyDenyReason::ModelNotAllowed
                } else {
                    PolicyDenyReason::AccountUnavailable
                };
                if decision != PolicyDecision::Deny(reason) {
                    return Err(format!("unexpected model resolution: {decision:?}"));
                }
            } else {
                let mut expected = cap(0).min(cap(1)).min(cap(2)).min(cap(3));
                if !autonomy.attended {
                    expected = expected.min(cap(4));
                }
                if autonomy.grant != Owner {
                    expected = expected.min(Supervised);
                }
                if autonomy.is_blackbox {
                    expected = expected.min(WorkspaceAuto);
                }
                match decision {
                    PolicyDecision::Allow {
                        resolved_model: Some(ref resolved),
                        autonomy,
                        ..
                    } if autonomy == expected
                        && resolved.provider == "codex"
                        && resolved.model == requested
                        && resolved.account == if ready { "account" } else { "backup" }
                        && resolved.used_backup != ready => {}
                    _ => {
                        return Err(format!(
                            "expected {expected:?} and the requested model, got {decision:?}"
                        ));
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn property_p04_binding_provenance() {
    use af_desk_db::DeskDb;
    use af_desk_server::policy_shadow::{BotRoomAutonomyParams, build_bot_or_room_autonomy_input};
    use af_desk_server::session_runner::TurnPermissionPolicy;
    let actors = ["desktop_owner:local", "mobile:standard", "bot:member"];
    let finite = (0..3).flat_map(|actor| (0..2).map(move |shared| [actor, shared]));
    runner::check("P-04", finite, [3, 2], 0, |[actor, shared]| {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
        let source = json!({"harness":"codex","model":"old","authMode":"host_cli_login"});
        let target = json!({"model":"new","harness":"codex","authMode":"host_cli_login"});
        db.upsert_provider_binding("a", &source).unwrap();
        db.upsert_provider_binding("b", &target).unwrap();
        let bot = db.create_bot(&json!({"botId":"bot-prop","slug":"bot-prop","displayName":"Property bot","role":"developer","bindingId":"a","writeMode":"workspace_write"})).unwrap();
        let generation = bot["bindingGeneration"].as_i64().unwrap();
        let epoch = bot["policyEpoch"].as_i64().unwrap();
        let actor_id = actors[actor as usize];
        let seq = db.head_seq().unwrap();
        let (binding, event_type) = if shared == 0 {
            db.switch_bot_binding_as("bot-prop", "b", generation, Some(actor_id))
                .unwrap();
            ("b", "bot.binding.switched")
        } else {
            db.upsert_provider_binding_as("a", &target, Some(actor_id))
                .unwrap();
            ("a", "bot.binding.changed")
        };
        let state = db.get_bot("bot-prop").unwrap();
        let events = db.list_events_after(seq, 32).unwrap();
        let input = build_bot_or_room_autonomy_input(BotRoomAutonomyParams {
            db: &db,
            settings: &json!({}),
            bot_id: "bot-prop",
            provider: "codex",
            model: Some("new"),
            permission_policy: TurnPermissionPolicy::BotWorkspaceWrite,
            parent_policy: None,
            attended: true,
            caller_grant: ElevationGrant::Owner,
        });
        let expected = if actor == 0 {
            AutonomyLevel::WorkspaceAuto
        } else {
            AutonomyLevel::Supervised
        };
        if db
            .get_policy_flag("bot_write_mode_actor:bot-prop")
            .unwrap()
            .as_deref()
            != Some(actor_id)
            || state["bindingGeneration"] != generation + 1
            || state["policyEpoch"] != epoch + 1
            || state["bindingId"] != binding
            || effective_autonomy(&input).0 != expected
            || events
                .iter()
                .filter(|ev| {
                    ev.event_type == event_type
                        && ev.payload["botId"] == "bot-prop"
                        && ev.payload["bindingId"] == binding
                })
                .count()
                != 1
        {
            return Err(format!(
                "binding {binding}, actor {actor_id}, state {state}, events {events:?}"
            ));
        }
        Ok(())
    });
}

#[test]
fn property_p03_allowed_tools() {
    use af_desk_server::providers::{
        ExternalMcpAttachment, ExternalMcpServer, ExternalMcpTransport,
    };
    runner::check("P-03", (0..70).map(|n| [n]), [128], 16, |[n]| {
        let tool = "x".repeat(n as usize);
        let server = ExternalMcpServer {
            install_id: "ext".into(),
            server_name: "ext".into(),
            display_name: "ext".into(),
            risk_tier: "read_only".into(),
            discovered_tool_names: vec![
                "a.b".into(),
                "a_b".into(),
                "safe.read".into(),
                tool.clone(),
            ],
            transport: ExternalMcpTransport::Stdio {
                command: "fixture".into(),
                args: vec![],
                env: Default::default(),
                secret_env_keys: vec![],
                cwd: None,
            },
        };
        let actual = ExternalMcpAttachment {
            servers: vec![server],
            mcp_config_path: None,
        }
        .claude_bot_allowed_tools();
        let mut expected = vec!["mcp__ext__safe_read".to_owned()];
        let qualified = format!("mcp__ext__{tool}");
        if !tool.is_empty() && qualified.len() <= 64 {
            expected.push(qualified);
        }
        if actual != expected {
            return Err(format!("expected {expected:?}, got {actual:?}"));
        }
        Ok(())
    });
}
