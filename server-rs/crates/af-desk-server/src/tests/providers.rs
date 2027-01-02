use af_protocol::providers::LimitScope;
use serde_json::{Value, json};

use crate::agy_routing::test_client::call_named;
use crate::agy_routing::{
    PROPOSE_NEXT_ACTIONS_TOOL, RoomRouteSpec, RoutingCall, RoutingMcpServer, RoutingToolset,
};
use crate::cli_turn_types::{CliUsageSnapshot, ToolProfile, TurnPermissionPolicy};
pub use crate::providers::codex::ingest_codex_value;
use crate::providers::{IsolationScope, ResolvedPermission, SupportedProvider, UsageMode};

#[test]
fn context_window_matches_execution_when_id_and_resolved_id_disagree_on_1m() {
    let models = crate::model_discovery::with_model_traits(
        SupportedProvider::Claude,
        vec![
            json!({ "id": "claude-opus-4-6[1m]", "resolvedId": "claude-opus-4-6" }),
            json!({ "id": "opus[1m]", "resolvedId": "claude-opus-4-6" }),
            json!({ "id": "default[1m]", "resolvedId": "claude-opus-4-6" }),
            json!({ "id": "default", "resolvedId": "claude-opus-4-6[1m]" }),
            json!({ "id": "claude-opus-4-6", "resolvedId": "claude-opus-4-6" }),
        ],
    );

    for (index, exec_model, expected_tokens) in [
        (0, "claude-opus-4-6[1m]", 1_000_000_i64),
        (1, "opus[1m]", 1_000_000_i64),
        (2, "default[1m]", 1_000_000_i64),
        (4, "claude-opus-4-6", 200_000_i64),
    ] {
        let ui_window = models[index]["contextWindow"]
            .as_i64()
            .expect("ui contextWindow");
        let db_window = af_desk_db::resolve_known_model_context_window("claude", Some(exec_model))
            .expect("db contextWindow");
        let runtime_window = crate::bot_chat_runner::model_context_window_for_id(Some(exec_model));
        assert_eq!(ui_window, expected_tokens, "index {index}");
        assert_eq!(ui_window, db_window, "index {index}");
        assert_eq!(ui_window, runtime_window, "index {index}");
        assert_eq!(models[index]["family"], "claude", "index {index}");
    }

    assert_eq!(
        af_desk_db::resolve_known_model_context_window("claude", Some("default")),
        None
    );
    let default_resolved = models[3]["resolvedId"].as_str().expect("resolvedId");
    let default_ui_window = models[3]["contextWindow"]
        .as_i64()
        .expect("default ui contextWindow");
    assert_eq!(default_ui_window, 1_000_000_i64);
    assert_eq!(
        af_desk_db::resolve_known_model_context_window("claude", Some(default_resolved)),
        Some(default_ui_window)
    );
    assert_eq!(models[3]["family"], "claude");
}

#[test]
fn ingest_codex_detects_compaction_events_across_top_level_payload_and_msg_envelopes() {
    for sample in [
        json!({ "type": "compact_boundary" }),
        json!({ "type": "context_compacted" }),
        json!({ "type": "turn.compacted" }),
        json!({ "payload": { "type": "compact_boundary" } }),
        json!({ "payload": { "type": "context_compacted" } }),
        json!({ "payload": { "type": "turn.compacted" } }),
        json!({ "msg": { "type": "compact_boundary" } }),
        json!({ "msg": { "type": "context_compacted" } }),
        json!({ "msg": { "type": "turn.compacted" } }),
    ] {
        let mut snap = CliUsageSnapshot::default();
        let mut saw_completed = false;
        ingest_codex_value(&sample, &mut snap, &mut saw_completed);
        assert!(
            snap.compact_boundary_seen(),
            "expected compact_boundary_seen for sample {sample}"
        );
    }

    let mut normal_snap = CliUsageSnapshot::default();
    let mut saw_completed = false;
    ingest_codex_value(
        &json!({
            "msg": {
                "type": "token_count",
                "info": {
                    "last_token_usage": {
                        "input_tokens": 180_000,
                        "cached_input_tokens": 120_000,
                        "output_tokens": 500
                    }
                }
            }
        }),
        &mut normal_snap,
        &mut saw_completed,
    );
    assert!(!normal_snap.compact_boundary_seen());
    ingest_codex_value(
        &json!({
            "msg": {
                "type": "token_count",
                "info": {
                    "last_token_usage": {
                        "input_tokens": 45_000,
                        "cached_input_tokens": 20_000,
                        "output_tokens": 300
                    }
                }
            }
        }),
        &mut normal_snap,
        &mut saw_completed,
    );
    assert!(!normal_snap.compact_boundary_seen());
    assert_eq!(normal_snap.peak_context_tokens(), Some(180_000));
    assert_eq!(normal_snap.last_context_tokens(), Some(45_000));
    assert!(crate::work_items::detect_context_token_drop(
        normal_snap.peak_context_tokens().unwrap(),
        normal_snap.last_context_tokens().unwrap()
    ));
}

#[test]
fn declared_fields_match_the_rules_the_current_consumers_apply() {
    let db = af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open db");
    for provider in SupportedProvider::ALL {
        let descriptor = provider.descriptor();
        let dto = descriptor.to_dto(true);
        assert_eq!(dto.limit_scope, descriptor.limit_scope.as_str());
        assert_eq!(dto.usage_mode, descriptor.capabilities.usage_mode.as_str());
        assert_eq!(
            dto.usage_tokens.input_includes_cache_writes,
            descriptor
                .capabilities
                .usage_tokens
                .input_includes_cache_writes
        );
        assert_eq!(
            dto.usage_tokens.reasoning_outside_output,
            descriptor
                .capabilities
                .usage_tokens
                .reasoning_outside_output
        );
        assert_eq!(
            dto.min_usage_interval_secs,
            descriptor.min_usage_interval_secs
        );
        assert_eq!(
            provider.min_usage_fetch_interval_secs(),
            descriptor.min_usage_interval_secs
        );
        assert_eq!(
            dto.capabilities.interactive_question,
            descriptor.capabilities.interactive_question
        );
        assert_eq!(
            dto.capabilities.subagent_stop,
            descriptor.capabilities.subagent_stop
        );
        assert_eq!(
            dto.capabilities.history_hide,
            descriptor.capabilities.history_hide_enabled()
        );
        assert_eq!(dto.capabilities.hooks, descriptor.capabilities.hooks);
        assert_eq!(
            dto.capabilities.skill_switches,
            descriptor.capabilities.skill_switches
        );
        assert_eq!(
            dto.bot_binding_harness,
            provider.provider_id().registration().bot_binding_harness
        );
        assert_eq!(dto.skills_dir.as_deref(), descriptor.skills.user_dir);
        assert_eq!(
            dto.project_skills_dir.as_deref(),
            descriptor.skills.project_dir
        );
        assert_eq!(dto.subagent_dir.as_deref(), descriptor.skills.subagent_dir);
        assert_eq!(dto.subagent_format, descriptor.skills.subagent_format);
        assert_eq!(
            dto.capabilities.mcp_sse,
            descriptor.capabilities.mcp_sse.is_native()
        );
        assert_eq!(
            dto.capabilities.visual_decision,
            descriptor.models.visual_decision
        );

        for model in [
            "opus",
            "sonnet",
            "claude-haiku-5-5",
            "gpt-5.4",
            "never-seen",
        ] {
            for window in ["weekly-opus", "seven_day_haiku", "5h", "model:never-seen"] {
                let scope = window
                    .strip_prefix("model:")
                    .filter(|_| descriptor.limit_scope != LimitScope::Account)
                    .or_else(|| descriptor.limit_scope.model_scope(window));
                assert_eq!(
                    af_protocol::providers::window_covers_model(provider.id(), window, model),
                    scope.is_some_and(|scope| model.contains(scope)),
                    "{} {window} {model}",
                    provider.id()
                );
            }
            assert_eq!(
                af_desk_db::resolve_known_model_context_window(provider.id(), Some(model)),
                af_protocol::providers::model_traits(model).context_window,
                "{} {model}",
                provider.id()
            );
        }
        for window in ["weekly", "5h", "weekly-opus", "weekly-sonnet"] {
            if descriptor.limit_scope.model_scope(window).is_some() {
                assert!(!crate::account_failover::is_account_wide_window_id(
                    provider.id(),
                    window
                ));
            }
        }
        for model in ["gemini-4-neon", "claude-opus-4-6", "never-seen"] {
            assert_eq!(
                provider.supports_visual_decision(model),
                crate::bot_chat_runner::visual_decision::supported_subscription(
                    &af_desk_db::write_sessions::ChatTurnModel {
                        provider: provider.id().to_string(),
                        model: model.to_string(),
                        account_id: None,
                        effort: None,
                        clear_effort: false,
                        service_tier: None,
                        clear_service_tier: false,
                        subscription_only: true,
                        preserve_account_if_same_provider: false,
                    }
                ),
                "{} {model}",
                provider.id()
            );
        }

        let sid = format!("declared-usage-{}", provider.id());
        db.record_turn_usage(af_desk_db::RecordTurnUsageInput {
            session_id: sid.clone(),
            turn_id: "turn-1".to_string(),
            thread_id: "thread-1".to_string(),
            project_id: None,
            provider: provider.id().to_string(),
            account_id: None,
            model: "test-model".to_string(),
            role: "worker".to_string(),
            source: "session".to_string(),
            automation_id: None,
            input_tokens: 100,
            output_tokens: 20,
            cache_read_tokens: 0,
            cache_write_tokens: 30,
            reasoning_tokens: 15,
            reported_cost_usd: None,
            ts: Some("2026-12-22T00:00:00Z".to_string()),
            turn_kind: None,
            api_request_count: None,
            last_context_tokens: None,
            cache_write_5m_tokens: None,
            cache_write_1h_tokens: None,
            idle_gap_ms: None,
            prefix_sha256: None,
            peak_context_tokens: None,
            started_at: None,
            usage_observed: true,
            initiator_kind: af_desk_db::UsageInitiatorKind::Owner,
            ..Default::default()
        })
        .expect("record turn usage");
        let summary = db.usage_session(&sid).expect("usage summary");
        let expected_input = if descriptor
            .capabilities
            .usage_tokens
            .input_includes_cache_writes
        {
            70
        } else {
            100
        };
        let expected_total = expected_input
            + 20
            + 30
            + if descriptor
                .capabilities
                .usage_tokens
                .reasoning_outside_output
            {
                15
            } else {
                0
            };
        assert_eq!(
            summary.totals.input_tokens,
            expected_input,
            "{}",
            provider.id()
        );
        assert_eq!(
            summary.totals.total_tokens,
            expected_total,
            "{}",
            provider.id()
        );

        let expected_min_interval = match provider {
            SupportedProvider::Agy => crate::account_auth_runtime::AGY_USAGE_MIN_INTERVAL_SECS,
            SupportedProvider::Claude | SupportedProvider::Codex | SupportedProvider::Grok => {
                crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS
            }
            #[cfg(feature = "synthetic-provider")]
            _ => crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        };
        assert_eq!(
            descriptor.min_usage_interval_secs,
            expected_min_interval,
            "{}",
            provider.id()
        );

        let (
            expected_usage_mode,
            expected_question,
            expected_subagent_stop,
            expected_history_hide,
            expected_hooks,
            expected_skill_switches,
        ) = match provider {
            SupportedProvider::Claude => (UsageMode::PerTurnDelta, true, true, false, true, true),
            SupportedProvider::Codex => {
                (UsageMode::CumulativeThread, false, false, true, true, true)
            }
            SupportedProvider::Agy => (
                UsageMode::DeduplicatedAcpSession,
                true,
                false,
                true,
                true,
                false,
            ),
            SupportedProvider::Grok => (UsageMode::PerTurnDelta, true, true, false, true, false),
            #[cfg(feature = "synthetic-provider")]
            _ => (UsageMode::PerTurnDelta, false, false, false, false, false),
        };
        assert_eq!(descriptor.capabilities.usage_mode, expected_usage_mode);
        assert_eq!(
            descriptor.capabilities.interactive_question,
            expected_question
        );
        assert_eq!(
            descriptor.capabilities.subagent_stop,
            expected_subagent_stop
        );
        assert_eq!(descriptor.capabilities.history_hide, expected_history_hide);
        assert_eq!(descriptor.capabilities.hooks, expected_hooks);
        assert_eq!(
            descriptor.capabilities.skill_switches,
            expected_skill_switches
        );
    }
}

#[cfg(test)]
#[test]
fn declared_feature_flags_match_what_each_feature_does_today() {
    let home = std::env::temp_dir().join(format!("af-declared-{}", uuid::Uuid::new_v4()));
    for skills in [
        ".claude/skills",
        ".codex/skills",
        ".gemini/antigravity-cli/skills",
    ] {
        let skill = home.join(skills).join("probe");
        std::fs::create_dir_all(&skill).expect("skill dir");
        std::fs::write(skill.join("SKILL.md"), "---\nname: probe\n---\n").expect("skill");
    }
    for (path, switched_off) in [
        (
            ".claude/settings.json",
            r#"{"skillOverrides":{"probe":"off"}}"#,
        ),
        (
            ".codex/config.toml",
            "[[skills.config]]\nname = \"probe\"\nenabled = false\n",
        ),
    ] {
        std::fs::write(home.join(path), switched_off).expect("switch");
    }
    let skills = crate::agent_instructions::discover_agent_skills_with_overrides(&home, None, None);
    let hooks = crate::agent_instructions::discover_hooks_with_sources(&home, None, None, None);
    let _ = std::fs::remove_dir_all(&home);
    assert!(skills.iter().any(|skill| skill["enabled"] == true));

    let db = af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open db");
    let coordinator = crate::subagent_control::SubagentControlCoordinator::default();
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let declared = provider.descriptor().capabilities;
        assert_eq!(
            skills
                .iter()
                .any(|skill| skill["provider"] == id && skill["enabled"] == false),
            declared.skill_switches,
            "{id} skills"
        );
        assert_eq!(
            hooks["sources"]
                .as_array()
                .expect("hook sources")
                .iter()
                .any(|source| source["provider"] == id),
            declared.hooks,
            "{id} hooks"
        );

        let session = db
            .create_session(
                &json!({"provider": id, "cwd": "/tmp"}),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create session")
            .0;
        assert_eq!(session.provider, id);
        let questions = [json!({
            "id": "q1",
            "question": "Which?",
            "options": [{"label": "A"}, {"label": "B"}],
        })];
        let ask = |provider_asks_questions: fn(&str) -> bool| {
            let refused = db
                .create_live_session_user_question_unless_estopped(
                    &af_desk_db::CreateLiveSessionQuestionInput {
                        session_id: &session.id,
                        turn_id: "turn-1",
                        request_id: "request-1",
                        title: "title",
                        body: "body",
                        questions: &questions,
                        provider_asks_questions,
                    },
                )
                .expect_err("the session has no turn to attach a question to");
            matches!(
                refused,
                af_desk_db::DbError::Conflict {
                    code: "unsupported_provider",
                    ..
                }
            )
        };
        assert_eq!(
            !ask(crate::providers::feature_flags::asks_interactive_questions),
            declared.interactive_question,
            "{id} question"
        );
        assert!(!ask(|_| true), "{id} question follows the caller's flag");

        assert_eq!(
            coordinator.register_local_agent_handle_for_provider_check(session.id.clone(), id),
            declared.subagent_stop,
            "{id} subagent stop"
        );
    }
}

#[test]
fn interactive_supervised_external_mcp_excludes_mutating_only_for_codex() {
    let installs = vec![
        json!({
            "installId": "ext-ro",
            "name": "ext-ro",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "riskTier": "read_only",
            "transport": "stdio",
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "/usr/bin/true",
                "args": []
            },
            "targetProviders": ["claude", "codex", "agy"],
            "targetBotIds": []
        }),
        json!({
            "installId": "ext-mut",
            "name": "ext-mut",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "riskTier": "mutating_requires_approval",
            "transport": "stdio",
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "/usr/bin/true",
                "args": []
            },
            "targetProviders": ["claude", "codex", "agy"],
            "targetBotIds": []
        }),
        json!({
            "installId": "ext-http-mut",
            "name": "ext-http-mut",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "riskTier": "mutating_requires_approval",
            "transport": "streamable-http",
            "specWithoutSecrets": {
                "type": "streamable-http",
                "url": "https://mcp.example.test/http"
            },
            "targetProviders": ["claude", "codex", "agy"],
            "targetBotIds": []
        }),
        json!({
            "installId": "ext-missing-risk",
            "name": "ext-missing-risk",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "transport": "stdio",
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "/usr/bin/true",
                "args": []
            },
            "targetProviders": ["claude", "codex", "agy"],
            "targetBotIds": []
        }),
        json!({
            "installId": "ext-unknown-risk",
            "name": "ext-unknown-risk",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "riskTier": "custom_unknown",
            "transport": "stdio",
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "/usr/bin/true",
                "args": []
            },
            "targetProviders": ["claude", "codex", "agy"],
            "targetBotIds": []
        }),
    ];
    let interactive_sup = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let unattended_sup = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        true,
    );
    let auto_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );

    let ids = |provider: SupportedProvider, perm: ResolvedPermission| -> Vec<String> {
        crate::mcp_marketplace_runtime::build_external_mcp_servers_from_installs_with_class_b_off(
            &installs,
            None,
            provider,
            IsolationScope::Session,
            perm,
            None,
            false,
        )
        .into_iter()
        .map(|srv| srv.install_id)
        .collect()
    };

    assert_eq!(
        ids(SupportedProvider::Codex, interactive_sup),
        vec!["ext-ro".to_string()],
        "codex interactive supervised must keep read_only external MCP and exclude mutating, streamable-http, missing, and unknown risk tiers"
    );
    let expected_all = vec![
        "ext-ro".to_string(),
        "ext-mut".to_string(),
        "ext-http-mut".to_string(),
        "ext-missing-risk".to_string(),
        "ext-unknown-risk".to_string(),
    ];
    assert_eq!(
        ids(SupportedProvider::Claude, interactive_sup),
        expected_all,
        "claude interactive supervised must keep read_only and mutating external MCP"
    );
    assert_eq!(
        ids(SupportedProvider::Agy, interactive_sup),
        expected_all,
        "agy interactive supervised must keep read_only and mutating external MCP"
    );
    assert_eq!(
        ids(SupportedProvider::Codex, auto_perm),
        expected_all,
        "codex auto must keep read_only and mutating external MCP"
    );
    assert!(
        ids(SupportedProvider::Codex, unattended_sup).is_empty(),
        "codex unattended supervised must not attach external MCP"
    );
}

#[tokio::test]
async fn r3_12_mcp_proposal_chains_through_the_room_pipeline_with_conversation_grounding() {
    let db = std::sync::Arc::new(
        af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("db"),
    );
    let room_id = "room-r3-12";
    af_desk_db::test_support::seed_room_bots(&db, &["bot-a"]);
    db.create_or_upsert_p4_room(&json!({
        "roomId": room_id,
        "name": room_id,
        "mode": "coordinator",
        "memberBotIds": ["bot-a"],
        "starterPrompt": "go"
    }))
    .expect("room");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO p4_room_messages
                (msg_id, room_id, chain_id, origin_class, author_ref, taint, body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order)
             VALUES ('owner-msg-1', ?1, NULL, 'owner', 'a', 0, 'ref', '모바일 먼저 출시합니다', 'sha', NULL, 1, 1)",
            af_desk_db::rusqlite::params![room_id],
        )?;
        Ok(())
    })
    .expect("owner message");
    let data_dir = std::env::temp_dir().join(format!("af-r3-12-{}", std::process::id()));
    let scope = crate::decision_grounding::RoomGroundingScope::new(
        std::sync::Arc::clone(&db),
        data_dir,
        room_id.to_string(),
    );
    let server = RoutingMcpServer::start(RoutingToolset::Room(RoomRouteSpec {
        enable_room_route: true,
        handoff_targets: vec!["bot-b".to_string()],
        allow_complete: true,
        allow_summary: true,
        allow_readonly_lookup: false,
        allow_action_proposal: true,
        grounding: Some(scope.clone()),
    }))
    .await
    .expect("start");
    server.decision_gate().open();
    let reply = call_named(
        &server,
        PROPOSE_NEXT_ACTIONS_TOOL,
        &json!({
            "reason": "R3-12 room MCP conversation grounding",
            "options": [{
                "optionId": "opt-1",
                "actionKind": "dismiss",
                "label": "Hold",
                "pros": [{
                    "text": "Owner said mobile first",
                    "evidence": [{ "kind": "conversation_ref", "quote": "모바일 먼저 출시" }]
                }],
                "cons": [{
                    "text": "Forged owner statement",
                    "evidence": [{ "kind": "conversation_ref", "quote": "웹은 다음 분기에 출시합니다" }]
                }]
            }]
        }),
    )
    .await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let call = server.close_and_take().expect("recorded");
    match &call {
        RoutingCall::Room(route) => {
            let proposal = route.action_proposal.as_ref().expect("proposal");
            assert!(
                proposal.grounded,
                "the MCP handler must ground the proposal"
            );
            assert_eq!(
                proposal.options[0].pros[0].evidence[0]
                    .message_id
                    .as_deref(),
                Some("owner-msg-1")
            );
            assert!(proposal.options[0].cons.is_empty());
            let ev = proposal.evidence.as_ref().expect("unverified evidence");
            assert_eq!(ev.unverified[0].code.as_deref(), Some("quote_not_found"));
        }
        other => panic!("unexpected call: {other:?}"),
    }
    let (_, insert) =
        crate::room_runner::parse_and_ground_room_response(&scope, "agy", "", Some(call)).await;
    let insert = insert.expect("proposal insert");
    let options: Value = serde_json::from_str(&insert.options_json).expect("options json");
    let filled = &options[0]["pros"][0]["evidence"][0];
    assert_eq!(filled["messageId"], "owner-msg-1");
    assert_eq!(filled["quote"], "모바일 먼저 출시");
    assert!(options[0].get("cons").is_none_or(|c| c == &json!([])));
    let evidence: Value =
        serde_json::from_str(insert.evidence_json.as_deref().expect("evidence json"))
            .expect("evidence json");
    assert_eq!(evidence["unverified"][0]["code"], "quote_not_found");
    assert_eq!(evidence["unverified"][0]["origin"], "host");
}
