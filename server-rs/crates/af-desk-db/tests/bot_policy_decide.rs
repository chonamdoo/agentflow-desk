#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use af_desk_db::bot_policy::{
    ActionAmount, ActionClass, ActionTarget, AutonomyLevel, BotCapability, BotConnection, BotGuard,
    BotState, CredentialGrant, DecisionEffect, GENERAL_APPROVAL_TTL_SEC, GuardMode,
    HIGH_RISK_APPROVAL_TTL_SEC, PolicyDecision, PolicySnapshot, RegisteredTool, TargetKind,
    ToolEnvelopeV1, ToolRoute, decide, extract_write_scope_patterns, matches_normalized_glob,
    normalize_workspace_path,
};

fn sha_fill(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn default_target(cls: ActionClass) -> ActionTarget {
    let (kind, value) = match cls {
        ActionClass::ReadLocal => (TargetKind::Path, "workspace/notes.md"),
        ActionClass::ReadRemoteVerified => (TargetKind::Connector, "conn_docs:doc-1"),
        ActionClass::ReadRemote => (TargetKind::Origin, "https://docs.example.com"),
        ActionClass::DraftLocal => (TargetKind::Path, "workspace/draft.md"),
        ActionClass::WriteScoped => (TargetKind::Path, "workspace/out.md"),
        ActionClass::WriteExternal => (TargetKind::Connector, "notion:page-1"),
        ActionClass::AfDelegate => (TargetKind::Repo, "repo-alpha"),
        ActionClass::CredentialFill => (TargetKind::Origin, "https://app.example.com"),
        ActionClass::Send => (TargetKind::Recipient, "alice@example.com"),
        ActionClass::BotContact => (TargetKind::Bot, "bot_helper"),
        ActionClass::Financial => (TargetKind::Recipient, "vendor@example.com"),
        ActionClass::Destructive => (TargetKind::Path, "workspace/archive.tar"),
    };
    ActionTarget {
        kind,
        value: value.to_string(),
        url_sha256: None,
        element_sha256: None,
    }
}

fn tool_for_class(cls: ActionClass) -> &'static str {
    match cls {
        ActionClass::ReadLocal => "fs.read",
        ActionClass::ReadRemoteVerified => "mcp.docs.read",
        ActionClass::ReadRemote => "net.fetch",
        ActionClass::DraftLocal => "doc.draft",
        ActionClass::WriteScoped => "fs.write",
        ActionClass::WriteExternal => "mcp.notion.write",
        ActionClass::AfDelegate => "af.delegate",
        ActionClass::CredentialFill => "browser.fill",
        ActionClass::Send => "mail.send",
        ActionClass::BotContact => "room.contact",
        ActionClass::Financial => "pay.charge",
        ActionClass::Destructive => "sys.delete",
    }
}

fn route_for_class(cls: ActionClass) -> ToolRoute {
    match cls {
        ActionClass::ReadRemoteVerified | ActionClass::WriteExternal => ToolRoute::McpNative,
        ActionClass::AfDelegate => ToolRoute::AfDelegate,
        _ => ToolRoute::Host,
    }
}

fn base_registered_tools() -> Vec<RegisteredTool> {
    vec![
        RegisteredTool {
            tool: "fs.read".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "mcp.docs.read".to_string(),
            class: ActionClass::ReadRemoteVerified,
            reversible: true,
            route: Some(ToolRoute::McpNative),
            schema_sha256: Some(sha_fill('7')),
            connector_id: Some("conn_docs".to_string()),
            guard_key: None,
        },
        RegisteredTool {
            tool: "net.fetch".to_string(),
            class: ActionClass::ReadRemote,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "doc.draft".to_string(),
            class: ActionClass::DraftLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "fs.write".to_string(),
            class: ActionClass::WriteScoped,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "mcp.notion.write".to_string(),
            class: ActionClass::WriteExternal,
            reversible: true,
            route: Some(ToolRoute::McpNative),
            schema_sha256: Some(sha_fill('8')),
            connector_id: Some("conn_notion".to_string()),
            guard_key: None,
        },
        RegisteredTool {
            tool: "af.delegate".to_string(),
            class: ActionClass::AfDelegate,
            reversible: true,
            route: Some(ToolRoute::AfDelegate),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "browser.fill".to_string(),
            class: ActionClass::CredentialFill,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "mail.send".to_string(),
            class: ActionClass::Send,
            reversible: false,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: Some("send:email".to_string()),
        },
        RegisteredTool {
            tool: "room.contact".to_string(),
            class: ActionClass::BotContact,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: Some("bot_contact".to_string()),
        },
        RegisteredTool {
            tool: "pay.charge".to_string(),
            class: ActionClass::Financial,
            reversible: false,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: Some("financial".to_string()),
        },
        RegisteredTool {
            tool: "sys.delete".to_string(),
            class: ActionClass::Destructive,
            reversible: false,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: Some("destructive".to_string()),
        },
    ]
}

fn make_snapshot() -> PolicySnapshot {
    let mut guard_remaining_by_key = BTreeMap::new();
    guard_remaining_by_key.insert("send:email".to_string(), 5);
    guard_remaining_by_key.insert("bot_contact".to_string(), 5);

    PolicySnapshot {
        bot_id: "bot_primary".to_string(),
        bot_state: BotState::Active,
        autonomy_level: AutonomyLevel::L0,
        policy_epoch: 1,
        binding_generation: Some(1),
        estop: false,
        chain_authority_ceiling: AutonomyLevel::L3,
        capabilities: vec![BotCapability {
            bot_id: "bot_primary".to_string(),
            capability: "fs.write".to_string(),
            scope_json: r#"{"glob":"workspace/**"}"#.to_string(),
        }],
        connections: vec![
            BotConnection {
                bot_id: "bot_primary".to_string(),
                connector_id: "conn_docs".to_string(),
                tool_manifest_sha256: sha_fill('1'),
                verified_read_only: true,
                vault_ref: None,
            },
            BotConnection {
                bot_id: "bot_primary".to_string(),
                connector_id: "conn_notion".to_string(),
                tool_manifest_sha256: sha_fill('1'),
                verified_read_only: false,
                vault_ref: Some("vault:notion-tok".to_string()),
            },
        ],
        guards: vec![
            BotGuard {
                bot_id: "bot_primary".to_string(),
                guard: "send:email".to_string(),
                mode: GuardMode::AskEveryTime,
                daily_cap: None,
                per_action_cap_minor: None,
                tz: "UTC".to_string(),
            },
            BotGuard {
                bot_id: "bot_primary".to_string(),
                guard: "bot_contact".to_string(),
                mode: GuardMode::AskEveryTime,
                daily_cap: None,
                per_action_cap_minor: None,
                tz: "UTC".to_string(),
            },
            BotGuard {
                bot_id: "bot_primary".to_string(),
                guard: "financial".to_string(),
                mode: GuardMode::AskEveryTime,
                daily_cap: None,
                per_action_cap_minor: None,
                tz: "UTC".to_string(),
            },
            BotGuard {
                bot_id: "bot_primary".to_string(),
                guard: "destructive".to_string(),
                mode: GuardMode::AskEveryTime,
                daily_cap: None,
                per_action_cap_minor: None,
                tz: "UTC".to_string(),
            },
        ],
        guard_remaining_by_key,
        known_recipients: vec!["alice@example.com".to_string()],
        scoped_write_external_targets: vec!["notion:page-1".to_string()],
        allowed_repos: vec!["repo-alpha".to_string()],
        credential_grants: vec![CredentialGrant {
            bot_id: "bot_primary".to_string(),
            credential_id: "cred_1".to_string(),
            origin: "https://app.example.com".to_string(),
        }],
        registered_tools: base_registered_tools(),
    }
}

fn make_envelope(cls: ActionClass) -> ToolEnvelopeV1 {
    let schema_sha256 = match cls {
        ActionClass::ReadRemoteVerified => Some(sha_fill('7')),
        ActionClass::WriteExternal => Some(sha_fill('8')),
        _ => None,
    };
    let tool_manifest_sha256 = match cls {
        ActionClass::ReadRemoteVerified | ActionClass::WriteExternal => Some(sha_fill('1')),
        _ => None,
    };
    ToolEnvelopeV1 {
        action_id: format!("act_{}", cls.as_str()),
        bot_id: "bot_primary".to_string(),
        run_id: "run_1".to_string(),
        chain_id: "chain_1".to_string(),
        tool: tool_for_class(cls).to_string(),
        class: cls,
        route: route_for_class(cls),
        reversible: Some(!matches!(
            cls,
            ActionClass::Send | ActionClass::Financial | ActionClass::Destructive
        )),
        target: default_target(cls),
        amount: None,
        payload_sha256: sha_fill('a'),
        taint: false,
        policy_epoch: 1,
        binding_generation: Some(1),
        schema_sha256,
        tool_manifest_sha256,
        credential_id: if cls == ActionClass::CredentialFill {
            Some("cred_1".to_string())
        } else {
            None
        },
        in_room_handoff: None,
    }
}

fn expected_clean_effect(
    cls: ActionClass,
    level: AutonomyLevel,
    guard_mode: GuardMode,
) -> DecisionEffect {
    if guard_mode == GuardMode::Deny
        && matches!(
            cls,
            ActionClass::Send
                | ActionClass::BotContact
                | ActionClass::Financial
                | ActionClass::Destructive
        )
    {
        return DecisionEffect::Deny;
    }
    match cls {
        ActionClass::ReadLocal | ActionClass::ReadRemoteVerified => DecisionEffect::Allow,
        ActionClass::ReadRemote | ActionClass::DraftLocal => {
            if level >= AutonomyLevel::L1 {
                DecisionEffect::Allow
            } else {
                DecisionEffect::Ask
            }
        }
        ActionClass::WriteScoped
        | ActionClass::WriteExternal
        | ActionClass::AfDelegate
        | ActionClass::CredentialFill => {
            if level >= AutonomyLevel::L2 {
                DecisionEffect::Allow
            } else {
                DecisionEffect::Ask
            }
        }
        ActionClass::Send | ActionClass::BotContact => {
            if guard_mode == GuardMode::DailyAllowance {
                DecisionEffect::Allow
            } else {
                DecisionEffect::Ask
            }
        }
        ActionClass::Financial | ActionClass::Destructive => DecisionEffect::Ask,
    }
}

fn expected_tainted_effect(
    cls: ActionClass,
    level: AutonomyLevel,
    guard_mode: GuardMode,
) -> DecisionEffect {
    if guard_mode == GuardMode::Deny
        && matches!(
            cls,
            ActionClass::Send
                | ActionClass::BotContact
                | ActionClass::Financial
                | ActionClass::Destructive
        )
    {
        return DecisionEffect::Deny;
    }
    let eff_level = level.min(AutonomyLevel::L1);
    match cls {
        ActionClass::ReadLocal | ActionClass::ReadRemoteVerified => DecisionEffect::Allow,
        ActionClass::ReadRemote | ActionClass::DraftLocal => {
            if eff_level >= AutonomyLevel::L1 {
                DecisionEffect::Allow
            } else {
                DecisionEffect::Ask
            }
        }
        ActionClass::WriteScoped
        | ActionClass::WriteExternal
        | ActionClass::AfDelegate
        | ActionClass::CredentialFill
        | ActionClass::Send
        | ActionClass::BotContact
        | ActionClass::Financial
        | ActionClass::Destructive => DecisionEffect::Ask,
    }
}

#[test]
fn full_12_classes_x_l0_l3_x_guard_modes_x_taint_matrix() {
    let guard_modes = [
        GuardMode::AskEveryTime,
        GuardMode::DailyAllowance,
        GuardMode::Deny,
    ];
    for level in AutonomyLevel::ALL {
        for guard_mode in guard_modes {
            let high_risk_mode = if guard_mode == GuardMode::Deny {
                GuardMode::Deny
            } else {
                GuardMode::AskEveryTime
            };
            let mut snap = make_snapshot();
            snap.autonomy_level = level;
            snap.guards = vec![
                BotGuard {
                    bot_id: "bot_primary".to_string(),
                    guard: "send:email".to_string(),
                    mode: guard_mode,
                    daily_cap: (guard_mode == GuardMode::DailyAllowance).then_some(5),
                    per_action_cap_minor: None,
                    tz: "UTC".to_string(),
                },
                BotGuard {
                    bot_id: "bot_primary".to_string(),
                    guard: "bot_contact".to_string(),
                    mode: guard_mode,
                    daily_cap: (guard_mode == GuardMode::DailyAllowance).then_some(5),
                    per_action_cap_minor: None,
                    tz: "UTC".to_string(),
                },
                BotGuard {
                    bot_id: "bot_primary".to_string(),
                    guard: "financial".to_string(),
                    mode: high_risk_mode,
                    daily_cap: None,
                    per_action_cap_minor: None,
                    tz: "UTC".to_string(),
                },
                BotGuard {
                    bot_id: "bot_primary".to_string(),
                    guard: "destructive".to_string(),
                    mode: high_risk_mode,
                    daily_cap: None,
                    per_action_cap_minor: None,
                    tz: "UTC".to_string(),
                },
            ];

            for cls in ActionClass::ALL {
                let clean_env = make_envelope(cls);
                let clean_dec = decide(&clean_env, &snap);
                assert_eq!(
                    clean_dec.effect,
                    expected_clean_effect(cls, level, guard_mode),
                    "clean mismatch for {cls:?} @ {level:?} with {guard_mode:?}: {clean_dec:?}"
                );
                if matches!(cls, ActionClass::Financial | ActionClass::Destructive) {
                    assert_ne!(clean_dec.effect, DecisionEffect::Allow);
                    if clean_dec.effect == DecisionEffect::Ask {
                        assert_eq!(clean_dec.approval_ttl_sec, Some(HIGH_RISK_APPROVAL_TTL_SEC));
                    }
                }

                let mut tainted_env = make_envelope(cls);
                tainted_env.taint = true;
                let tainted_dec = decide(&tainted_env, &snap);
                assert_eq!(
                    tainted_dec.effect,
                    expected_tainted_effect(cls, level, guard_mode),
                    "tainted mismatch for {cls:?} @ {level:?} with {guard_mode:?}: {tainted_dec:?}"
                );
                assert!(
                    tainted_dec.effect >= clean_dec.effect,
                    "taint weakened decision for {cls:?} @ {level:?}"
                );
            }
        }
    }
}

#[test]
fn enforces_estop_paused_archived_epoch_generation_and_precedence() {
    let mut snap = make_snapshot();
    snap.autonomy_level = AutonomyLevel::L3;
    let env = make_envelope(ActionClass::ReadLocal);
    assert_eq!(decide(&env, &snap).effect, DecisionEffect::Allow);

    let mut estop_snap = snap.clone();
    estop_snap.estop = true;
    let estop_dec = decide(&env, &estop_snap);
    assert_eq!(estop_dec.effect, DecisionEffect::Deny);
    assert_eq!(estop_dec.reason_code, "estop_active");

    let mut estopped_state_snap = snap.clone();
    estopped_state_snap.bot_state = BotState::Estopped;
    assert_eq!(
        decide(&env, &estopped_state_snap).reason_code,
        "estop_active"
    );

    let mut paused_snap = snap.clone();
    paused_snap.bot_state = BotState::Paused;
    let paused_dec = decide(&env, &paused_snap);
    assert_eq!(paused_dec.effect, DecisionEffect::Deny);
    assert_eq!(paused_dec.reason_code, "bot_paused");

    let mut archived_snap = snap.clone();
    archived_snap.bot_state = BotState::Archived;
    let archived_dec = decide(&env, &archived_snap);
    assert_eq!(archived_dec.effect, DecisionEffect::Deny);
    assert_eq!(archived_dec.reason_code, "bot_archived");

    let mut stale_epoch_env = env.clone();
    stale_epoch_env.policy_epoch = 99;
    let epoch_dec = decide(&stale_epoch_env, &snap);
    assert_eq!(epoch_dec.effect, DecisionEffect::Deny);
    assert_eq!(epoch_dec.reason_code, "stale_policy_epoch");

    let mut stale_gen_env = env.clone();
    stale_gen_env.binding_generation = Some(2);
    let gen_dec = decide(&stale_gen_env, &snap);
    assert_eq!(gen_dec.effect, DecisionEffect::Deny);
    assert_eq!(gen_dec.reason_code, "stale_binding_generation");

    let mut mismatch_bot_env = env.clone();
    mismatch_bot_env.bot_id = "other_bot".to_string();
    assert_eq!(
        decide(&mismatch_bot_env, &snap).reason_code,
        "bot_id_mismatch"
    );

    assert_eq!(
        decide(&stale_epoch_env, &estop_snap).reason_code,
        "estop_active"
    );
}

#[test]
fn enforces_taint_ceiling_and_room_handoff_and_single_approval_does_not_clear_taint() {
    let mut snap = make_snapshot();
    snap.autonomy_level = AutonomyLevel::L3;
    for guard in &mut snap.guards {
        if guard.guard == "send:email" || guard.guard == "bot_contact" {
            guard.mode = GuardMode::DailyAllowance;
            guard.daily_cap = Some(10);
        }
    }

    let mut tainted_write = make_envelope(ActionClass::WriteScoped);
    tainted_write.taint = true;
    let write_dec = decide(&tainted_write, &snap);
    assert_eq!(write_dec.effect, DecisionEffect::Ask);
    assert_eq!(write_dec.reason_code, "matrix_write_scoped_ask");

    let mut tainted_ext = make_envelope(ActionClass::WriteExternal);
    tainted_ext.taint = true;
    let ext_dec = decide(&tainted_ext, &snap);
    assert_eq!(ext_dec.effect, DecisionEffect::Ask);
    assert_eq!(ext_dec.reason_code, "matrix_write_external_ask");

    let mut tainted_contact = make_envelope(ActionClass::BotContact);
    tainted_contact.taint = true;
    let contact_dec = decide(&tainted_contact, &snap);
    assert_eq!(contact_dec.effect, DecisionEffect::Ask);
    assert_eq!(contact_dec.reason_code, "taint_blocks_auto:bot_contact");

    tainted_contact.in_room_handoff = Some(true);
    let in_room_dec = decide(&tainted_contact, &snap);
    assert_eq!(in_room_dec.effect, DecisionEffect::Allow);
    assert_eq!(in_room_dec.reason_code, "guard_daily_allowance:bot_contact");

    let subsequent_tainted_send = ToolEnvelopeV1 {
        taint: true,
        action_id: "act_after_one_approval".to_string(),
        ..make_envelope(ActionClass::Send)
    };
    let send_dec = decide(&subsequent_tainted_send, &snap);
    assert_eq!(send_dec.effect, DecisionEffect::Ask);
    assert_eq!(send_dec.reason_code, "taint_blocks_auto:send");
}

#[test]
fn fails_closed_on_unregistered_spoofed_route_and_schema_or_manifest_drift() {
    let mut snap = make_snapshot();
    snap.autonomy_level = AutonomyLevel::L3;

    let mut unknown = make_envelope(ActionClass::ReadLocal);
    unknown.tool = "evil.unregistered".to_string();
    let unknown_dec = decide(&unknown, &snap);
    assert_eq!(unknown_dec.effect, DecisionEffect::Ask);
    assert_eq!(unknown_dec.effective_class, ActionClass::Destructive);
    assert_eq!(
        unknown_dec.approval_ttl_sec,
        Some(HIGH_RISK_APPROVAL_TTL_SEC)
    );

    let mut spoofed_class = make_envelope(ActionClass::CredentialFill);
    spoofed_class.class = ActionClass::BotContact;
    let spoof_dec = decide(&spoofed_class, &snap);
    assert_eq!(spoof_dec.effect, DecisionEffect::Ask);
    assert_eq!(spoof_dec.effective_class, ActionClass::Destructive);
    assert_eq!(spoof_dec.approval_ttl_sec, Some(HIGH_RISK_APPROVAL_TTL_SEC));

    let mut spoofed_rev = make_envelope(ActionClass::Send);
    spoofed_rev.reversible = Some(true);
    let rev_dec = decide(&spoofed_rev, &snap);
    assert_eq!(rev_dec.effect, DecisionEffect::Ask);
    assert_eq!(rev_dec.effective_class, ActionClass::Destructive);

    let mut null_rev = make_envelope(ActionClass::DraftLocal);
    null_rev.reversible = None;
    let null_dec = decide(&null_rev, &snap);
    assert_eq!(null_dec.effect, DecisionEffect::Ask);
    assert_eq!(null_dec.effective_class, ActionClass::Destructive);

    let mut route_drift = make_envelope(ActionClass::ReadRemoteVerified);
    route_drift.route = ToolRoute::LocalShim;
    let route_dec = decide(&route_drift, &snap);
    assert_eq!(route_dec.effect, DecisionEffect::Ask);
    assert_eq!(route_dec.effective_class, ActionClass::Destructive);

    let mut schema_drift = make_envelope(ActionClass::WriteExternal);
    schema_drift.schema_sha256 = Some(sha_fill('9'));
    let schema_dec = decide(&schema_drift, &snap);
    assert_eq!(schema_dec.effect, DecisionEffect::Ask);
    assert_eq!(schema_dec.effective_class, ActionClass::Destructive);

    let mut missing_schema = make_envelope(ActionClass::WriteExternal);
    missing_schema.schema_sha256 = None;
    assert_eq!(
        decide(&missing_schema, &snap).effective_class,
        ActionClass::Destructive
    );

    let mut manifest_drift = make_envelope(ActionClass::ReadRemoteVerified);
    manifest_drift.tool_manifest_sha256 = Some(sha_fill('2'));
    let man_dec = decide(&manifest_drift, &snap);
    assert_eq!(man_dec.effect, DecisionEffect::Ask);
    assert_eq!(man_dec.effective_class, ActionClass::Destructive);

    let mut no_conn_snap = snap.clone();
    no_conn_snap.connections.clear();
    let conn_dec = decide(
        &make_envelope(ActionClass::ReadRemoteVerified),
        &no_conn_snap,
    );
    assert_eq!(conn_dec.effect, DecisionEffect::Ask);
    assert_eq!(conn_dec.effective_class, ActionClass::Destructive);

    let mut deny_financial = snap.clone();
    deny_financial.guards = vec![BotGuard {
        bot_id: "bot_primary".to_string(),
        guard: "financial".to_string(),
        mode: GuardMode::Deny,
        daily_cap: None,
        per_action_cap_minor: None,
        tz: "UTC".to_string(),
    }];
    let mut demoted_financial = make_envelope(ActionClass::Financial);
    demoted_financial.class = ActionClass::ReadLocal;
    demoted_financial.reversible = Some(true);
    let demoted_dec = decide(&demoted_financial, &deny_financial);
    assert_eq!(demoted_dec.effect, DecisionEffect::Deny);
    assert_eq!(demoted_dec.reason_code, "guard_deny:financial");
}

#[test]
fn enforces_capability_target_scope_and_guard_limits() {
    assert_eq!(
        normalize_workspace_path("./workspace/reports/q1.md").as_deref(),
        Some("workspace/reports/q1.md")
    );
    assert_eq!(normalize_workspace_path("/etc/passwd"), None);
    assert_eq!(normalize_workspace_path("workspace/../secret"), None);
    assert_eq!(normalize_workspace_path("workspace\\a.txt"), None);
    assert!(matches_normalized_glob(
        "workspace/reports/2026/q1.md",
        "workspace/reports/**"
    ));
    assert!(!matches_normalized_glob(
        "workspace/secrets/key.txt",
        "workspace/reports/**"
    ));
    assert_eq!(
        extract_write_scope_patterns(r#"{"prefix":"workspace/notes/"}"#),
        Some(vec!["workspace/notes/**".to_string()])
    );

    let mut snap = make_snapshot();
    snap.autonomy_level = AutonomyLevel::L3;
    snap.capabilities = vec![BotCapability {
        bot_id: "bot_primary".to_string(),
        capability: "fs.write".to_string(),
        scope_json: r#"{"glob":"workspace/reports/**"}"#.to_string(),
    }];

    let mut in_scope = make_envelope(ActionClass::WriteScoped);
    in_scope.target.value = "workspace/reports/q1.md".to_string();
    assert_eq!(decide(&in_scope, &snap).effect, DecisionEffect::Allow);

    let mut out_scope = make_envelope(ActionClass::WriteScoped);
    out_scope.target.value = "workspace/secrets/key.txt".to_string();
    let out_dec = decide(&out_scope, &snap);
    assert_eq!(out_dec.effect, DecisionEffect::Ask);
    assert_eq!(out_dec.reason_code, "matrix_write_scoped_out_of_scope");
    assert_eq!(out_dec.approval_ttl_sec, Some(GENERAL_APPROVAL_TTL_SEC));

    let mut traversal = make_envelope(ActionClass::WriteScoped);
    traversal.target.value = "workspace/reports/../../etc/passwd".to_string();
    let trav_dec = decide(&traversal, &snap);
    assert_eq!(trav_dec.effect, DecisionEffect::Ask);
    assert_eq!(trav_dec.effective_class, ActionClass::Destructive);
    assert_eq!(trav_dec.approval_ttl_sec, Some(HIGH_RISK_APPROVAL_TTL_SEC));

    let mut bad_scope_snap = snap.clone();
    bad_scope_snap.capabilities[0].scope_json = "{bad".to_string();
    let bad_scope_dec = decide(&in_scope, &bad_scope_snap);
    assert_eq!(bad_scope_dec.effective_class, ActionClass::Destructive);
    assert_eq!(bad_scope_dec.effect, DecisionEffect::Ask);

    let mut l2_snap = make_snapshot();
    l2_snap.autonomy_level = AutonomyLevel::L2;
    l2_snap.scoped_write_external_targets.clear();
    l2_snap.allowed_repos.clear();
    l2_snap.credential_grants.clear();
    assert_eq!(
        decide(&make_envelope(ActionClass::WriteExternal), &l2_snap).effect,
        DecisionEffect::Ask
    );
    assert_eq!(
        decide(&make_envelope(ActionClass::AfDelegate), &l2_snap).effect,
        DecisionEffect::Ask
    );
    assert_eq!(
        decide(&make_envelope(ActionClass::CredentialFill), &l2_snap).effect,
        DecisionEffect::Ask
    );

    let mut cap_snap = make_snapshot();
    cap_snap.autonomy_level = AutonomyLevel::L3;
    cap_snap.guards = vec![BotGuard {
        bot_id: "bot_primary".to_string(),
        guard: "send:email".to_string(),
        mode: GuardMode::DailyAllowance,
        daily_cap: Some(5),
        per_action_cap_minor: Some(100),
        tz: "UTC".to_string(),
    }];
    let mut capped_send = make_envelope(ActionClass::Send);
    capped_send.amount = Some(ActionAmount {
        currency: *b"USD",
        minor: 250,
    });
    let cap_dec = decide(&capped_send, &cap_snap);
    assert_eq!(cap_dec.effect, DecisionEffect::Ask);
    assert_eq!(
        cap_dec.reason_code,
        "guard_per_action_cap_exceeded:send:email"
    );

    let mut new_rcpt = make_envelope(ActionClass::Send);
    new_rcpt.target.value = "stranger@example.com".to_string();
    let rcpt_dec = decide(&new_rcpt, &cap_snap);
    assert_eq!(rcpt_dec.effect, DecisionEffect::Ask);
    assert_eq!(rcpt_dec.reason_code, "guard_new_recipient:send:email");

    let mut exhausted_snap = cap_snap.clone();
    exhausted_snap
        .guard_remaining_by_key
        .insert("send:email".to_string(), 0);
    let exh_dec = decide(&make_envelope(ActionClass::Send), &exhausted_snap);
    assert_eq!(exh_dec.effect, DecisionEffect::Ask);
    assert_eq!(exh_dec.reason_code, "guard_daily_cap_exhausted:send:email");

    let mut unverified_conn_snap = make_snapshot();
    unverified_conn_snap.connections[0].verified_read_only = false;
    let unv_dec = decide(
        &make_envelope(ActionClass::ReadRemoteVerified),
        &unverified_conn_snap,
    );
    assert_eq!(unv_dec.effect, DecisionEffect::Ask);
    assert_eq!(unv_dec.effective_class, ActionClass::ReadRemote);
}

#[test]
fn rejects_invalid_policy_inputs_and_proves_negative_guard_bypass_failures() {
    let mut snap = make_snapshot();
    snap.autonomy_level = AutonomyLevel::L3;

    let mut bad_sha_env = make_envelope(ActionClass::ReadLocal);
    bad_sha_env.payload_sha256 = "not-hex".to_string();
    assert_eq!(
        decide(&bad_sha_env, &snap).reason_code,
        "invalid_policy_input"
    );

    let mut bad_guard_snap = snap.clone();
    bad_guard_snap.guards.push(BotGuard {
        bot_id: "bot_primary".to_string(),
        guard: "financial".to_string(),
        mode: GuardMode::DailyAllowance,
        daily_cap: Some(5),
        per_action_cap_minor: None,
        tz: "UTC".to_string(),
    });
    assert_eq!(
        decide(&make_envelope(ActionClass::ReadLocal), &bad_guard_snap).reason_code,
        "invalid_policy_input"
    );

    let mut estop_snap = snap.clone();
    estop_snap.estop = true;
    assert_eq!(
        decide(&make_envelope(ActionClass::ReadLocal), &estop_snap).effect,
        DecisionEffect::Deny
    );
    estop_snap.estop = false;
    assert_ne!(
        decide(&make_envelope(ActionClass::ReadLocal), &estop_snap).effect,
        DecisionEffect::Deny
    );

    let mut tainted_ext = make_envelope(ActionClass::WriteExternal);
    tainted_ext.taint = true;
    assert_eq!(decide(&tainted_ext, &snap).effect, DecisionEffect::Ask);
    tainted_ext.taint = false;
    assert_eq!(decide(&tainted_ext, &snap).effect, DecisionEffect::Allow);

    let mut out_of_scope_write = make_envelope(ActionClass::WriteScoped);
    out_of_scope_write.target.value = "outside/file.md".to_string();
    assert_eq!(
        decide(&out_of_scope_write, &snap).effect,
        DecisionEffect::Ask
    );
    let mut widened_snap = snap.clone();
    widened_snap.capabilities[0].scope_json = r#"{"glob":"outside/**"}"#.to_string();
    assert_eq!(
        decide(&out_of_scope_write, &widened_snap).effect,
        DecisionEffect::Allow
    );

    let unreg_env = ToolEnvelopeV1 {
        tool: "unregistered.tool".to_string(),
        ..make_envelope(ActionClass::ReadLocal)
    };
    assert_eq!(decide(&unreg_env, &snap).effect, DecisionEffect::Ask);
    let mut registered_snap = snap.clone();
    registered_snap.registered_tools.push(RegisteredTool {
        tool: "unregistered.tool".to_string(),
        class: ActionClass::ReadLocal,
        reversible: true,
        route: Some(ToolRoute::Host),
        schema_sha256: None,
        connector_id: None,
        guard_key: None,
    });
    assert_eq!(
        decide(&unreg_env, &registered_snap).effect,
        DecisionEffect::Allow
    );

    let roundtrip_env: ToolEnvelopeV1 = serde_json::from_str(
        &serde_json::to_string(&make_envelope(ActionClass::Send)).expect("ser env"),
    )
    .expect("de env");
    let roundtrip_snap: PolicySnapshot =
        serde_json::from_str(&serde_json::to_string(&snap).expect("ser snap")).expect("de snap");
    let dec: PolicyDecision = decide(&roundtrip_env, &roundtrip_snap);
    let roundtrip_dec: PolicyDecision =
        serde_json::from_str(&serde_json::to_string(&dec).expect("ser dec")).expect("de dec");
    assert_eq!(dec, roundtrip_dec);
}
