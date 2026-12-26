#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use af_desk_db::bot_policy::{
    ActionClass, ActionTarget, AutonomyLevel, BotCapability, BotState, COMPUTER_APP_CAPABILITY,
    DecisionEffect, GENERAL_APPROVAL_TTL_SEC, HIGH_RISK_APPROVAL_TTL_SEC, PolicySnapshot,
    RegisteredTool, TargetKind, ToolEnvelopeV1, ToolRoute, classify_computer_app_write, decide,
    extract_computer_app_bundle_ids, is_computer_app_bundle_allowed, is_valid_bundle_id,
};
use af_desk_db::tool_schema::{builtin_tool_input_schema, validate_args};
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::{ConsumeBotApprovalInput, ProposeBotToolInput};
use af_desk_db::{DbError, DeskDb};
use serde_json::json;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn make_computer_snapshot(
    level: AutonomyLevel,
    capabilities: Vec<BotCapability>,
    estop: bool,
) -> PolicySnapshot {
    PolicySnapshot {
        bot_id: "bot_cu".to_string(),
        bot_state: BotState::Active,
        autonomy_level: level,
        policy_epoch: 1,
        binding_generation: Some(1),
        estop,
        chain_authority_ceiling: AutonomyLevel::L3,
        capabilities,
        connections: Vec::new(),
        guards: Vec::new(),
        guard_remaining_by_key: BTreeMap::new(),
        known_recipients: Vec::new(),
        scoped_write_external_targets: Vec::new(),
        allowed_repos: Vec::new(),
        credential_grants: Vec::new(),
        registered_tools: vec![
            RegisteredTool {
                tool: "computer_click".to_string(),
                class: ActionClass::WriteScoped,
                reversible: true,
                route: Some(ToolRoute::Host),
                schema_sha256: None,
                connector_id: None,
                guard_key: None,
            },
            RegisteredTool {
                tool: "computer_activate_app".to_string(),
                class: ActionClass::WriteExternal,
                reversible: true,
                route: Some(ToolRoute::Host),
                schema_sha256: None,
                connector_id: None,
                guard_key: None,
            },
        ],
    }
}

fn make_computer_envelope(
    tool: &str,
    class: ActionClass,
    bundle_id: &str,
    taint: bool,
) -> ToolEnvelopeV1 {
    ToolEnvelopeV1 {
        action_id: "act-1".to_string(),
        bot_id: "bot_cu".to_string(),
        run_id: "run-1".to_string(),
        chain_id: "chain-1".to_string(),
        tool: tool.to_string(),
        class,
        route: ToolRoute::Host,
        reversible: Some(true),
        target: ActionTarget {
            kind: TargetKind::App,
            value: bundle_id.to_string(),
            url_sha256: None,
            element_sha256: None,
        },
        amount: None,
        payload_sha256: sha256_lower_hex(b"computer-action"),
        taint,
        policy_epoch: 1,
        binding_generation: Some(1),
        schema_sha256: None,
        tool_manifest_sha256: None,
        credential_id: None,
        in_room_handoff: None,
    }
}

#[test]
fn tool_schema_validates_types_enums_ranges_required_and_additional_properties() {
    let schema = json!({
        "type": "object",
        "required": ["orderId", "amount", "reason"],
        "properties": {
            "orderId": { "type": "string", "minLength": 3, "maxLength": 16 },
            "amount": { "type": "number", "exclusiveMinimum": 0, "maximum": 500 },
            "retries": { "type": "integer", "minimum": 0, "exclusiveMaximum": 5 },
            "reason": { "type": "string", "enum": ["Damaged", "WrongItem"] },
            "dryRun": { "type": "boolean" },
            "note": { "type": ["string", "null"], "maxLength": 4 },
            "tags": {
                "type": "array",
                "minItems": 1,
                "maxItems": 3,
                "items": { "type": "string", "minLength": 2 }
            }
        },
        "additionalProperties": false
    });

    assert!(
        validate_args(
            &json!({
                "orderId": "A-100",
                "amount": 125.5,
                "retries": 2,
                "reason": "Damaged",
                "dryRun": false,
                "note": null,
                "tags": ["qa", "urgent"]
            }),
            &schema
        )
        .is_ok()
    );

    assert!(
        validate_args(
            &json!({
                "orderId": "A-100",
                "amount": 500,
                "retries": 0,
                "reason": "WrongItem",
                "note": "한글확인"
            }),
            &schema
        )
        .is_ok()
    );

    let missing_err = validate_args(&json!({ "orderId": "A-100" }), &schema).unwrap_err();
    assert!(
        missing_err
            .issues
            .iter()
            .any(|i| i.path == "$.amount" && i.reason.contains("required"))
    );
    assert!(
        missing_err
            .issues
            .iter()
            .any(|i| i.path == "$.reason" && i.reason.contains("required"))
    );

    let bad_enum = validate_args(
        &json!({ "orderId": "A-100", "amount": 10, "reason": "Other" }),
        &schema,
    )
    .unwrap_err();
    assert_eq!(bad_enum.issues.len(), 1);
    assert_eq!(bad_enum.issues[0].path, "$.reason");
    assert!(bad_enum.issues[0].reason.contains("enum"));

    let bad_ranges = validate_args(
        &json!({
            "orderId": "ab",
            "amount": 0,
            "retries": 5,
            "reason": "Damaged",
            "note": "다섯글자임",
            "tags": ["x"]
        }),
        &schema,
    )
    .unwrap_err();
    assert!(bad_ranges.issues.iter().any(|i| i.path == "$.orderId"));
    assert!(bad_ranges.issues.iter().any(|i| i.path == "$.amount"));
    assert!(bad_ranges.issues.iter().any(|i| i.path == "$.retries"));
    assert!(bad_ranges.issues.iter().any(|i| i.path == "$.note"));
    assert!(bad_ranges.issues.iter().any(|i| i.path == "$.tags[0]"));

    let bad_float_for_int = validate_args(
        &json!({
            "orderId": "A-100",
            "amount": 10,
            "retries": 1.5,
            "reason": "Damaged"
        }),
        &schema,
    )
    .unwrap_err();
    assert_eq!(bad_float_for_int.issues[0].path, "$.retries");
    assert!(bad_float_for_int.issues[0].reason.contains("integer"));

    let bad_extra = validate_args(
        &json!({
            "orderId": "A-100",
            "amount": 10,
            "reason": "Damaged",
            "unexpected": true
        }),
        &schema,
    )
    .unwrap_err();
    assert_eq!(bad_extra.issues.len(), 1);
    assert_eq!(bad_extra.issues[0].path, "$.unexpected");
    assert!(bad_extra.issues[0].reason.contains("additional"));

    let bad_array_len = validate_args(
        &json!({
            "orderId": "A-100",
            "amount": 10,
            "reason": "Damaged",
            "tags": []
        }),
        &schema,
    )
    .unwrap_err();
    assert_eq!(bad_array_len.issues[0].path, "$.tags");
    assert!(bad_array_len.issues[0].reason.contains("minItems"));

    let schema_add_typed = json!({
        "type": "object",
        "properties": { "known": { "type": "string" } },
        "additionalProperties": { "type": "integer", "minimum": 1 }
    });
    assert!(validate_args(&json!({ "known": "ok", "extra": 3 }), &schema_add_typed).is_ok());
    let bad_add_typed = validate_args(
        &json!({ "known": "ok", "extra": "wrong" }),
        &schema_add_typed,
    )
    .unwrap_err();
    assert_eq!(bad_add_typed.issues[0].path, "$.extra");

    let click_schema = builtin_tool_input_schema("computer_click").expect("computer_click schema");
    assert!(
        validate_args(
            &json!({ "bundleId": "com.apple.Safari", "x": 120.0, "y": 40.0, "button": "left" }),
            &click_schema
        )
        .is_ok()
    );
    assert!(
        validate_args(
            &json!({ "bundleId": "com.apple.Safari", "button": "middle" }),
            &click_schema
        )
        .is_err()
    );
}

#[test]
fn write_bots_rejects_malformed_args_before_intent_or_approval_creation() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-guard",
        "slug": "bot-guard",
        "displayName": "Guard Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");

    let custom_schema = json!({
        "type": "object",
        "required": ["orderId", "amount"],
        "properties": {
            "orderId": { "type": "string", "minLength": 2 },
            "amount": { "type": "number", "exclusiveMinimum": 0, "maximum": 500 }
        },
        "additionalProperties": false
    });

    let err = db
        .evaluate_and_gate_bot_tool_action_with_schema(
            ProposeBotToolInput {
                bot_id: "bot-guard",
                run_id: None,
                step_id: None,
                turn_key: "tk-bad-schema",
                slot: 0,
                tool_name: "refund.issue",
                caller_action_class: Some("financial"),
                caller_reversible: Some(false),
                route: ToolRoute::Host,
                target: ActionTarget {
                    kind: TargetKind::Recipient,
                    value: "cust@example.com".to_string(),
                    url_sha256: None,
                    element_sha256: None,
                },
                args: &json!({ "orderId": "A-1", "amount": 900, "extra": 1 }),
                schema_sha256: None,
                tool_manifest_sha256: None,
                credential_id: None,
                amount: None,
                tainted: false,
                in_room_handoff: None,
                registered_tools: &[],
                known_recipients: &[],
                scoped_write_external_targets: &[],
                allowed_repos: &[],
                credential_grants: &[],
                chain_authority_ceiling: None,
                channel: Some("desktop"),
                skill_binding: None,
            },
            Some(&custom_schema),
        )
        .unwrap_err();
    match err {
        DbError::InvalidInput { code, message } => {
            assert_eq!(code, "invalid_args");
            assert!(message.contains("$.amount"));
            assert!(message.contains("$.extra"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let builtin_err = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-guard",
            run_id: None,
            step_id: None,
            turn_key: "tk-bad-cu",
            slot: 0,
            tool_name: "computer_click",
            caller_action_class: Some("write_scoped"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::App,
                value: "com.apple.Safari".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "bundleId": "com.apple.Safari", "button": "middle" }),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &[],
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .unwrap_err();
    match builtin_err {
        DbError::InvalidInput { code, message } => {
            assert_eq!(code, "invalid_args");
            assert!(message.contains("$.button"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let (intent_count, approval_count, pending_count): (i64, i64, i64) = db
        .with_conn(|conn| {
            let ic: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_tool_intents WHERE bot_id = 'bot-guard'",
                [],
                |r| r.get(0),
            )?;
            let ac: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = 'bot-guard'",
                [],
                |r| r.get(0),
            )?;
            let pc: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_pending_actions WHERE bot_id = 'bot-guard'",
                [],
                |r| r.get(0),
            )?;
            Ok((ic, ac, pc))
        })
        .expect("count rows");
    assert_eq!(intent_count, 0);
    assert_eq!(approval_count, 0);
    assert_eq!(pending_count, 0);

    let ok_gate = db
        .evaluate_and_gate_bot_tool_action_with_schema(
            ProposeBotToolInput {
                bot_id: "bot-guard",
                run_id: None,
                step_id: None,
                turn_key: "tk-good-schema",
                slot: 0,
                tool_name: "refund.issue",
                caller_action_class: Some("financial"),
                caller_reversible: Some(false),
                route: ToolRoute::Host,
                target: ActionTarget {
                    kind: TargetKind::Recipient,
                    value: "cust@example.com".to_string(),
                    url_sha256: None,
                    element_sha256: None,
                },
                args: &json!({ "orderId": "A-100", "amount": 250 }),
                schema_sha256: None,
                tool_manifest_sha256: None,
                credential_id: None,
                amount: None,
                tainted: false,
                in_room_handoff: None,
                registered_tools: &[],
                known_recipients: &[],
                scoped_write_external_targets: &[],
                allowed_repos: &[],
                credential_grants: &[],
                chain_authority_ceiling: None,
                channel: Some("desktop"),
                skill_binding: None,
            },
            Some(&custom_schema),
        )
        .expect("valid args pass schema gate");
    assert_eq!(ok_gate["effect"], "ask");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-tamper', 'bot-guard', 'custom', 'chain-tamper', 'owner', 0, 2, 1, 'WAITING_APPROVAL', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES ('apr-tamper', 'bot-guard', 'run-tamper', 'act-tamper', 'write_external', 0, 0, ?1, 1, 'pending', 1, 9999999999999)",
            [&"a".repeat(64)],
        )?;
        conn.execute(
            "INSERT INTO bot_pending_actions (action_id, approval_id, bot_id, run_id, conversation_id, tool_name, action_class, target_kind, target_value, args_json, payload_sha256, policy_epoch, status, created_at, updated_at) \
             VALUES ('act-tamper', 'apr-tamper', 'bot-guard', 'run-tamper', NULL, 'computer_click', 'write_external', 'app', 'com.apple.Safari', '{\"bundleId\":\"com.apple.Safari\",\"button\":\"invalid\"}', ?1, 1, 'waiting', 1, 1)",
            [&"a".repeat(64)],
        )?;
        Ok(())
    })
    .expect("seed malformed pending approval");

    let consume_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: "bot-guard",
            approval_id: "apr-tamper",
            decision: "approve",
            run_id: Some("run-tamper"),
            step_id: None,
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: Some("desktop"),
            actor: "owner",
        })
        .unwrap_err();
    match consume_err {
        DbError::InvalidInput { code, message } => {
            assert_eq!(code, "invalid_args");
            assert!(message.contains("$.button"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let status_after: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = 'apr-tamper'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("read status");
    assert_eq!(status_after, "pending");
}

#[test]
fn computer_app_capability_bundle_scope_enforces_policy_taint_and_estop() {
    assert_eq!(ActionClass::ALL.len(), 12);
    assert!(is_valid_bundle_id("com.apple.Safari"));
    assert!(!is_valid_bundle_id(""));
    assert!(!is_valid_bundle_id("../bad"));
    assert!(!is_valid_bundle_id("com.apple..Safari"));

    assert_eq!(
        extract_computer_app_bundle_ids(r#"{"bundleIds":["com.apple.Safari","com.apple.Notes"]}"#),
        Some(vec![
            "com.apple.Safari".to_string(),
            "com.apple.Notes".to_string()
        ])
    );
    assert_eq!(
        extract_computer_app_bundle_ids(r#"{"bundleIds":"*"}"#),
        Some(vec!["*".to_string()])
    );
    assert_eq!(
        extract_computer_app_bundle_ids(r#"{"bundleIds":["*"]}"#),
        Some(vec!["*".to_string()])
    );
    assert_eq!(
        extract_computer_app_bundle_ids(r#"{"bundleIds":[]}"#),
        Some(Vec::new())
    );
    assert_eq!(extract_computer_app_bundle_ids(r#"{bad"#), None);
    assert_eq!(
        extract_computer_app_bundle_ids(r#"{"bundleIds":[123]}"#),
        None
    );
    assert_eq!(
        extract_computer_app_bundle_ids(r#"{"bundleIds":["../bad"]}"#),
        None
    );

    let safari_cap = vec![BotCapability {
        bot_id: "bot_cu".to_string(),
        capability: COMPUTER_APP_CAPABILITY.to_string(),
        scope_json: r#"{"bundleIds":["com.apple.Safari"]}"#.to_string(),
    }];
    assert!(is_computer_app_bundle_allowed(
        &safari_cap,
        "com.apple.Safari"
    ));
    assert!(!is_computer_app_bundle_allowed(
        &safari_cap,
        "com.apple.Terminal"
    ));
    assert_eq!(
        classify_computer_app_write(&safari_cap, "com.apple.Safari"),
        ActionClass::WriteScoped
    );
    assert_eq!(
        classify_computer_app_write(&safari_cap, "com.apple.Terminal"),
        ActionClass::WriteExternal
    );

    let l2_snap = make_computer_snapshot(AutonomyLevel::L2, safari_cap.clone(), false);
    let safari_click = make_computer_envelope(
        "computer_click",
        ActionClass::WriteScoped,
        "com.apple.Safari",
        false,
    );
    let allow_dec = decide(&safari_click, &l2_snap);
    assert_eq!(allow_dec.effect, DecisionEffect::Allow);
    assert_eq!(allow_dec.effective_class, ActionClass::WriteScoped);
    assert_eq!(allow_dec.reason_code, "matrix_write_scoped_in_scope");

    let term_click = make_computer_envelope(
        "computer_click",
        ActionClass::WriteScoped,
        "com.apple.Terminal",
        false,
    );
    let unreg_l2 = decide(&term_click, &l2_snap);
    assert_eq!(unreg_l2.effect, DecisionEffect::Ask);
    assert_eq!(unreg_l2.effective_class, ActionClass::WriteExternal);
    assert_eq!(unreg_l2.reason_code, "matrix_computer_app_out_of_scope");
    assert_eq!(unreg_l2.approval_ttl_sec, Some(GENERAL_APPROVAL_TTL_SEC));

    let l3_snap = make_computer_snapshot(AutonomyLevel::L3, safari_cap.clone(), false);
    let unreg_l3 = decide(&term_click, &l3_snap);
    assert_eq!(unreg_l3.effect, DecisionEffect::Ask);
    assert_eq!(unreg_l3.effective_class, ActionClass::WriteExternal);
    assert_eq!(unreg_l3.reason_code, "matrix_computer_app_out_of_scope");

    let unreg_activate = make_computer_envelope(
        "computer_activate_app",
        ActionClass::WriteExternal,
        "com.apple.Terminal",
        false,
    );
    let unreg_activate_l3 = decide(&unreg_activate, &l3_snap);
    assert_eq!(unreg_activate_l3.effect, DecisionEffect::Ask);
    assert_eq!(
        unreg_activate_l3.effective_class,
        ActionClass::WriteExternal
    );
    assert_eq!(
        unreg_activate_l3.reason_code,
        "matrix_computer_app_out_of_scope"
    );
    assert_eq!(
        unreg_activate_l3.approval_ttl_sec,
        Some(GENERAL_APPROVAL_TTL_SEC)
    );

    let reg_activate = make_computer_envelope(
        "computer_activate_app",
        ActionClass::WriteExternal,
        "com.apple.Safari",
        false,
    );
    let reg_activate_l3 = decide(&reg_activate, &l3_snap);
    assert_eq!(reg_activate_l3.effect, DecisionEffect::Allow);
    assert_eq!(reg_activate_l3.effective_class, ActionClass::WriteExternal);
    assert_eq!(reg_activate_l3.reason_code, "matrix_write_external_l3");

    let reg_activate_l2 = decide(&reg_activate, &l2_snap);
    assert_eq!(reg_activate_l2.effect, DecisionEffect::Ask);
    assert_eq!(reg_activate_l2.effective_class, ActionClass::WriteExternal);
    assert_eq!(reg_activate_l2.reason_code, "matrix_write_external_ask");

    let bad_bundle_activate = make_computer_envelope(
        "computer_activate_app",
        ActionClass::WriteExternal,
        "../bad/bundle",
        false,
    );
    let bad_activate_dec = decide(&bad_bundle_activate, &l3_snap);
    assert_eq!(bad_activate_dec.effect, DecisionEffect::Ask);
    assert_eq!(bad_activate_dec.effective_class, ActionClass::Destructive);
    assert_eq!(
        bad_activate_dec.approval_ttl_sec,
        Some(HIGH_RISK_APPROVAL_TTL_SEC)
    );

    let wildcard_caps = vec![BotCapability {
        bot_id: "bot_cu".to_string(),
        capability: COMPUTER_APP_CAPABILITY.to_string(),
        scope_json: r#"{"bundleIds":["*"]}"#.to_string(),
    }];
    let wildcard_snap = make_computer_snapshot(AutonomyLevel::L2, wildcard_caps, false);
    let wildcard_dec = decide(&term_click, &wildcard_snap);
    assert_eq!(wildcard_dec.effect, DecisionEffect::Allow);
    assert_eq!(wildcard_dec.effective_class, ActionClass::WriteScoped);

    let estop_snap = make_computer_snapshot(AutonomyLevel::L3, safari_cap.clone(), true);
    let estop_dec = decide(&safari_click, &estop_snap);
    assert_eq!(estop_dec.effect, DecisionEffect::Deny);
    assert_eq!(estop_dec.reason_code, "estop_active");

    let tainted_click = make_computer_envelope(
        "computer_click",
        ActionClass::WriteScoped,
        "com.apple.Safari",
        true,
    );
    let taint_dec = decide(&tainted_click, &l3_snap);
    assert_eq!(taint_dec.effect, DecisionEffect::Ask);
    assert_eq!(taint_dec.effective_class, ActionClass::WriteScoped);
    assert_eq!(taint_dec.reason_code, "matrix_write_scoped_ask");

    let bad_cap_snap = make_computer_snapshot(
        AutonomyLevel::L3,
        vec![BotCapability {
            bot_id: "bot_cu".to_string(),
            capability: COMPUTER_APP_CAPABILITY.to_string(),
            scope_json: "{broken".to_string(),
        }],
        false,
    );
    let bad_cap_dec = decide(&safari_click, &bad_cap_snap);
    assert_eq!(bad_cap_dec.effect, DecisionEffect::Ask);
    assert_eq!(bad_cap_dec.effective_class, ActionClass::Destructive);
    assert_eq!(
        bad_cap_dec.approval_ttl_sec,
        Some(HIGH_RISK_APPROVAL_TTL_SEC)
    );

    let bad_target = make_computer_envelope(
        "computer_click",
        ActionClass::WriteScoped,
        "../bad/bundle",
        false,
    );
    let bad_target_dec = decide(&bad_target, &l3_snap);
    assert_eq!(bad_target_dec.effect, DecisionEffect::Ask);
    assert_eq!(bad_target_dec.effective_class, ActionClass::Destructive);

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-cu-db",
        "slug": "bot-cu-db",
        "displayName": "CU Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create cu bot");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
             VALUES ('bot-cu-db', 'computer.app', '{\"bundleIds\":[\"com.apple.Safari\"]}')",
            [],
        )?;
        Ok(())
    })
    .expect("grant computer.app");

    let cu_tools = [RegisteredTool {
        tool: "computer_click".to_string(),
        class: ActionClass::WriteScoped,
        reversible: true,
        route: Some(ToolRoute::Host),
        schema_sha256: None,
        connector_id: None,
        guard_key: None,
    }];

    let allowed_db = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-cu-db",
            run_id: None,
            step_id: None,
            turn_key: "tk-cu-allow",
            slot: 0,
            tool_name: "computer_click",
            caller_action_class: Some("write_scoped"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::App,
                value: "com.apple.Safari".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "bundleId": "com.apple.Safari", "x": 10, "y": 20 }),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &cu_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .expect("allowed computer.app bundle");
    assert_eq!(allowed_db["effect"], "allow");
    assert_eq!(allowed_db["actionClass"], "write_scoped");

    let ask_db = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-cu-db",
            run_id: None,
            step_id: None,
            turn_key: "tk-cu-ask",
            slot: 0,
            tool_name: "computer_click",
            caller_action_class: Some("write_scoped"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::App,
                value: "com.apple.Terminal".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "bundleId": "com.apple.Terminal", "x": 10, "y": 20 }),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &cu_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .expect("unregistered computer.app bundle asks");
    assert_eq!(ask_db["effect"], "ask");
    assert_eq!(ask_db["actionClass"], "write_external");
}

#[test]
fn two_step_approval_rejects_pending_allows_approved_once_and_blocks_replay() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-2step",
        "slug": "bot-2step",
        "displayName": "TwoStep Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");

    let cu_tools = [RegisteredTool {
        tool: "computer_click".to_string(),
        class: ActionClass::WriteScoped,
        reversible: true,
        route: Some(ToolRoute::Host),
        schema_sha256: None,
        connector_id: None,
        guard_key: None,
    }];

    let gate = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-2step",
            run_id: None,
            step_id: None,
            turn_key: "tk-2step",
            slot: 0,
            tool_name: "computer_click",
            caller_action_class: Some("write_scoped"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::App,
                value: "com.apple.Safari".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "bundleId": "com.apple.Safari", "x": 10, "y": 20 }),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &cu_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .expect("ask gate");
    assert_eq!(gate["effect"], "ask");
    let approval_id = gate["approvalId"].as_str().expect("approvalId");
    let payload_sha = gate["payloadSha256"].as_str().expect("payloadSha256");
    let policy_epoch = gate["policyEpoch"].as_i64().expect("policyEpoch");
    let action_class = gate["actionClass"].as_str().expect("actionClass");

    let pending_err = db
        .consume_approved_bot_approval_once(
            "bot-2step",
            approval_id,
            action_class,
            payload_sha,
            policy_epoch,
            "bot-runtime",
        )
        .unwrap_err();
    match pending_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "approval_not_approved"),
        other => panic!("expected approval_not_approved, got {other:?}"),
    }

    let approved = db
        .approve_bot_approval_only("bot-2step", approval_id, "local-human")
        .expect("human approve");
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["approvedBy"], "local-human");
    assert!(approved["approvedAt"].as_i64().is_some());

    let second_approve = db
        .approve_bot_approval_only("bot-2step", approval_id, "local-human")
        .unwrap_err();
    match second_approve {
        DbError::Conflict { code, .. } => assert_eq!(code, "approval_not_pending_or_expired"),
        other => panic!("expected approval_not_pending_or_expired, got {other:?}"),
    }

    let bad_sha = "b".repeat(64);
    let mismatch_err = db
        .consume_approved_bot_approval_once(
            "bot-2step",
            approval_id,
            action_class,
            &bad_sha,
            policy_epoch,
            "bot-runtime",
        )
        .unwrap_err();
    match mismatch_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "approval_payload_mismatch"),
        other => panic!("expected approval_payload_mismatch, got {other:?}"),
    }

    let class_err = db
        .consume_approved_bot_approval_once(
            "bot-2step",
            approval_id,
            "financial",
            payload_sha,
            policy_epoch,
            "bot-runtime",
        )
        .unwrap_err();
    match class_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "approval_action_class_mismatch"),
        other => panic!("expected approval_action_class_mismatch, got {other:?}"),
    }

    let consumed = db
        .consume_approved_bot_approval_once(
            "bot-2step",
            approval_id,
            action_class,
            payload_sha,
            policy_epoch,
            "bot-runtime",
        )
        .expect("consume approved once");
    assert_eq!(consumed["status"], "consumed");
    assert_eq!(consumed["approvedBy"], "local-human");
    assert!(consumed["consumedAt"].as_i64().is_some());

    let replay_err = db
        .consume_approved_bot_approval_once(
            "bot-2step",
            approval_id,
            action_class,
            payload_sha,
            policy_epoch,
            "bot-runtime",
        )
        .unwrap_err();
    match replay_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "approval_not_approved_or_consumed"),
        other => panic!("expected approval_not_approved_or_consumed, got {other:?}"),
    }
}

#[test]
fn consume_rejects_tampered_pending_action_binding_columns() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let bot_id = "bot-pa-tamper";
    db.create_bot(&json!({
        "botId": bot_id,
        "slug": "bot-pa-tamper",
        "displayName": "Pending Action Tamper Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");
    let cu_tools = [RegisteredTool {
        tool: "computer_click".to_string(),
        class: ActionClass::WriteScoped,
        reversible: true,
        route: Some(ToolRoute::Host),
        schema_sha256: None,
        connector_id: None,
        guard_key: None,
    }];
    let cases = [
        (
            "UPDATE bot_pending_actions SET action_class = 'read' WHERE approval_id = ?1",
            "pending_action_class_mismatch",
        ),
        (
            "UPDATE bot_pending_actions SET payload_sha256 = 'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff' WHERE approval_id = ?1",
            "pending_action_payload_mismatch",
        ),
        (
            "UPDATE bot_pending_actions SET policy_epoch = policy_epoch + 1 WHERE approval_id = ?1",
            "pending_action_epoch_mismatch",
        ),
        (
            "UPDATE bot_pending_actions SET target_kind = '   ' WHERE approval_id = ?1",
            "pending_action_invalid_target",
        ),
        (
            "UPDATE bot_pending_actions SET updated_at = created_at - 1 WHERE approval_id = ?1",
            "pending_action_invalid_timestamps",
        ),
    ];
    for (idx, (sql, expected_code)) in cases.iter().enumerate() {
        let turn_key = format!("pa-tamper-{idx}");
        let res = db
            .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
                bot_id,
                run_id: None,
                step_id: None,
                turn_key: &turn_key,
                slot: 0,
                tool_name: "computer_click",
                caller_action_class: Some("write_scoped"),
                caller_reversible: Some(true),
                route: ToolRoute::Host,
                target: ActionTarget {
                    kind: TargetKind::App,
                    value: "com.apple.Safari".to_string(),
                    url_sha256: None,
                    element_sha256: None,
                },
                args: &json!({ "bundleId": "com.apple.Safari", "x": 10, "y": 20 }),
                schema_sha256: None,
                tool_manifest_sha256: None,
                credential_id: None,
                amount: None,
                tainted: false,
                in_room_handoff: None,
                registered_tools: &cu_tools,
                known_recipients: &[],
                scoped_write_external_targets: &[],
                allowed_repos: &[],
                credential_grants: &[],
                chain_authority_ceiling: None,
                channel: Some("desktop"),
                skill_binding: None,
            })
            .expect("eval gate");
        let approval_id = res["approvalId"].as_str().expect("approvalId");
        let payload_sha = res["payloadSha256"].as_str().expect("payloadSha256");
        let policy_epoch = res["policyEpoch"].as_i64().expect("policyEpoch");
        let action_class = res["actionClass"].as_str().expect("actionClass");
        db.approve_bot_approval_only(bot_id, approval_id, "local-human")
            .expect("approve");
        db.with_conn(|conn| {
            conn.execute(sql, [approval_id])?;
            Ok(())
        })
        .expect("tamper pending action");
        let err = db
            .consume_approved_bot_approval_once(
                bot_id,
                approval_id,
                action_class,
                payload_sha,
                policy_epoch,
                "bot-runtime",
            )
            .expect_err("tampered pending action must fail closed");
        match err {
            DbError::Conflict { code, .. } => assert_eq!(code, *expected_code),
            other => panic!("expected {expected_code}, got {other:?}"),
        }
    }
}

#[test]
fn computer_app_read_local_enforces_bundle_scope_and_estop() {
    let safari_cap = vec![BotCapability {
        bot_id: "bot_cu".to_string(),
        capability: COMPUTER_APP_CAPABILITY.to_string(),
        scope_json: r#"{"bundleIds":["com.apple.Safari"]}"#.to_string(),
    }];
    let make_read_snap = |level: AutonomyLevel, caps: Vec<BotCapability>, estop: bool| {
        let mut snap = make_computer_snapshot(level, caps, estop);
        snap.registered_tools.push(RegisteredTool {
            tool: "computer_get_app_state".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        });
        snap.registered_tools.push(RegisteredTool {
            tool: "fs.read".to_string(),
            class: ActionClass::ReadLocal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        });
        snap
    };

    let mail_read = make_computer_envelope(
        "computer_get_app_state",
        ActionClass::ReadLocal,
        "com.apple.mail",
        false,
    );
    let safari_read = make_computer_envelope(
        "computer_get_app_state",
        ActionClass::ReadLocal,
        "com.apple.Safari",
        false,
    );

    let l1_snap = make_read_snap(AutonomyLevel::L1, safari_cap.clone(), false);
    let out_l1 = decide(&mail_read, &l1_snap);
    assert_eq!(out_l1.effect, DecisionEffect::Ask);
    assert_eq!(out_l1.effective_class, ActionClass::ReadLocal);
    assert_eq!(out_l1.reason_code, "matrix_computer_app_read_out_of_scope");
    assert_eq!(out_l1.approval_ttl_sec, Some(GENERAL_APPROVAL_TTL_SEC));

    let l3_snap = make_read_snap(AutonomyLevel::L3, safari_cap.clone(), false);
    let out_l3 = decide(&mail_read, &l3_snap);
    assert_eq!(out_l3.effect, DecisionEffect::Ask);
    assert_eq!(out_l3.reason_code, "matrix_computer_app_read_out_of_scope");

    let in_l1 = decide(&safari_read, &l1_snap);
    assert_eq!(in_l1.effect, DecisionEffect::Allow);
    assert_eq!(in_l1.effective_class, ActionClass::ReadLocal);
    assert_eq!(in_l1.reason_code, "matrix_read_local");

    let l0_snap = make_read_snap(AutonomyLevel::L0, safari_cap.clone(), false);
    let in_l0 = decide(&safari_read, &l0_snap);
    assert_eq!(in_l0.effect, DecisionEffect::Ask);
    assert_eq!(in_l0.reason_code, "matrix_computer_app_read_l0");

    let wildcard_snap = make_read_snap(
        AutonomyLevel::L1,
        vec![BotCapability {
            bot_id: "bot_cu".to_string(),
            capability: COMPUTER_APP_CAPABILITY.to_string(),
            scope_json: r#"{"bundleIds":["*"]}"#.to_string(),
        }],
        false,
    );
    assert_eq!(
        decide(&mail_read, &wildcard_snap).effect,
        DecisionEffect::Allow
    );

    let estop_snap = make_read_snap(AutonomyLevel::L3, safari_cap, true);
    let estop_out = decide(&mail_read, &estop_snap);
    assert_eq!(estop_out.effect, DecisionEffect::Deny);
    assert_eq!(estop_out.reason_code, "estop_active");
    let estop_in = decide(&safari_read, &estop_snap);
    assert_eq!(estop_in.effect, DecisionEffect::Deny);
    assert_eq!(estop_in.reason_code, "estop_active");

    let bad_bundle_read = make_computer_envelope(
        "computer_get_app_state",
        ActionClass::ReadLocal,
        "../bad/bundle",
        false,
    );
    let bad_dec = decide(&bad_bundle_read, &l3_snap);
    assert_eq!(bad_dec.effect, DecisionEffect::Ask);
    assert_eq!(bad_dec.effective_class, ActionClass::Destructive);

    let mut path_read = make_computer_envelope("fs.read", ActionClass::ReadLocal, "unused", false);
    path_read.target = ActionTarget {
        kind: TargetKind::Path,
        value: "workspace/notes.md".to_string(),
        url_sha256: None,
        element_sha256: None,
    };
    assert_eq!(decide(&path_read, &l0_snap).effect, DecisionEffect::Allow);
}
