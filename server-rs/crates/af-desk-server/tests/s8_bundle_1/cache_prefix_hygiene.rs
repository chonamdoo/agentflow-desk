use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::migrate::DeskDb;
use af_desk_db::rooms::RoomExecutionSnapshot;
use af_desk_db::write_usage::RecordTurnUsageInput;
use af_desk_server::agent_instructions::{
    AUTO_SKILLS_REMINDER_HEADER, AUTO_SKILLS_SECTION_HEADER, persist_session_skill_receipts,
};
use af_desk_server::bot_chat_runner::should_reseed_bot_resume;
use af_desk_server::providers::claude::ClaudeAdapter;
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, TurnInstructions, TurnLauncher,
    TurnRequest, TurnTransport,
};
use af_desk_server::room_runner::{
    RoomRolePromptParams, append_room_hop_budget_notice, build_room_role_prompt,
};
use af_desk_server::session_runner::{
    CliTurnInvocationInput, ToolProfile, TurnPermissionPolicy, build_cli_turn_invocation,
    current_utc_date_instruction, extract_cli_usage_snapshot, prepare_session_turn_context,
};
use serde_json::json;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn cli_flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

fn claude_launch_args(
    prompt: &str,
    instructions: &TurnInstructions,
    resume: Option<&str>,
) -> (Vec<String>, String) {
    let env = AccountRuntimeEnv::default();
    let transport = ClaudeAdapter.launch(&TurnRequest {
        prompt,
        resume_token: resume,
        model: Some("claude-sonnet-5-5"),
        effort: None,
        service_tier: None,
        instructions,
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
    match transport {
        TurnTransport::OneShotCli { spawn, .. } => (spawn.args, spawn.input.expect("claude input")),
        other => panic!("expected OneShotCli for Claude, got {other:?}"),
    }
}

#[test]
fn room_role_prompt_is_byte_identical_across_consecutive_hops_and_budget_lives_at_user_tail() {
    let bot_a = json!({ "botId": "bot-a", "displayName": "Alpha", "role": "architect" });
    let bot_b = json!({ "botId": "bot-b", "displayName": "Beta", "role": "reviewer" });
    let bots_by_id = HashMap::from([
        ("bot-a".to_string(), bot_a.clone()),
        ("bot-b".to_string(), bot_b),
    ]);
    let members = vec!["bot-a".to_string(), "bot-b".to_string()];

    let make_snapshot = |hops: i64| RoomExecutionSnapshot {
        room_id: "room-cache".to_string(),
        name: "Cache Room".to_string(),
        mode: "coordinator".to_string(),
        coordinator_bot_id: Some("bot-a".to_string()),
        state: "TURN_ACTIVE".to_string(),
        turn_owner: Some("bot-a".to_string()),
        turn_seq: hops + 1,
        hops,
        max_hops: 6,
        standup_next_index: 0,
        pending_pipeline_index: 0,
        active_chain_id: Some("chain-1".to_string()),
        taint: 0,
        active_chain_tokens_used: 0,
        active_chain_token_budget: 50_000,
        members: members.clone(),
        messages: Vec::new(),
        chain_visits: BTreeMap::new(),
    };

    let snap_hop1 = make_snapshot(0);
    let snap_hop2 = make_snapshot(1);
    let snap_hop3 = make_snapshot(2);

    let role_hop1 = build_room_role_prompt(&RoomRolePromptParams {
        bot: &bot_a,
        instructions: Some("Keep answers concise."),
        shared_instructions: None,
        snapshot: &snap_hop1,
        active_members: &members,
        bots_by_id: &bots_by_id,
        mode_contract: "Coordinator contract",
        tools_guidance: None,
    });
    let role_hop2 = build_room_role_prompt(&RoomRolePromptParams {
        bot: &bot_a,
        instructions: Some("Keep answers concise."),
        shared_instructions: None,
        snapshot: &snap_hop2,
        active_members: &members,
        bots_by_id: &bots_by_id,
        mode_contract: "Coordinator contract",
        tools_guidance: None,
    });
    let role_hop3 = build_room_role_prompt(&RoomRolePromptParams {
        bot: &bot_a,
        instructions: Some("Keep answers concise."),
        shared_instructions: None,
        snapshot: &snap_hop3,
        active_members: &members,
        bots_by_id: &bots_by_id,
        mode_contract: "Coordinator contract",
        tools_guidance: None,
    });

    assert_eq!(role_hop1.as_bytes(), role_hop2.as_bytes());
    assert_eq!(role_hop2.as_bytes(), role_hop3.as_bytes());
    assert!(!role_hop1.contains("remaining hops"));

    let prompt_hop1 = append_room_hop_budget_notice("Discuss the rollout plan.", 5);
    let prompt_hop2 = append_room_hop_budget_notice("Follow up on Beta's review.", 4);

    let inst_hop1 = TurnInstructions::empty().with_section(&role_hop1);
    let inst_hop2 = TurnInstructions::empty().with_section(&role_hop2);

    let (args_hop1, user1) = claude_launch_args(&prompt_hop1, &inst_hop1, None);
    let (args_hop2, user2) = claude_launch_args(&prompt_hop2, &inst_hop2, None);

    let sys1 = cli_flag_value(&args_hop1, "--append-system-prompt").expect("sys1");
    let sys2 = cli_flag_value(&args_hop2, "--append-system-prompt").expect("sys2");
    assert_eq!(sys1.as_bytes(), sys2.as_bytes());
    assert!(!sys1.contains("remaining hops"));

    assert!(
        user1.ends_with("[Room Turn Budget]\nremaining hops: 5"),
        "{user1}"
    );
    assert!(
        user2.ends_with("[Room Turn Budget]\nremaining hops: 4"),
        "{user2}"
    );
}

#[tokio::test]
async fn resumed_claude_session_keeps_append_system_prompt_byte_identical_when_topic_changes() {
    let root = std::env::temp_dir().join(format!("af-cache-hygiene-{}", uuid::Uuid::new_v4()));
    let data_dir = root.join("data");
    let workspace = root.join("workspace");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(workspace.join("app/src/main")).expect("workspace dir");
    fs::write(
        workspace.join("build.gradle.kts"),
        "plugins { id(\"com.android.application\") }\n",
    )
    .expect("gradle");
    fs::write(workspace.join("app/src/main/Main.kt"), "fun main() {}\n").expect("kotlin");

    let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("db"));
    let (proj, _) = db
        .create_project(&json!({
            "name": "KotlinCacheApp",
            "path": workspace.display().to_string(),
        }))
        .expect("project");
    let (mut session, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "pm",
                "cwd": workspace.display().to_string(),
                "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("session");

    let turn1 = prepare_session_turn_context(
        &db,
        &data_dir,
        &session,
        &session.cwd,
        "Plan the Kotlin coroutine state holder",
    )
    .await;
    assert!(
        !turn1
            .instructions
            .as_deref()
            .expect("turn1 system")
            .contains(AUTO_SKILLS_SECTION_HEADER),
        "ADR-0015 PR-5: Claude static system prompt must not carry dynamic auto-skills"
    );
    assert!(
        !turn1
            .instructions
            .as_deref()
            .expect("turn1 system")
            .contains("Current UTC date:"),
        "static system prompt must not carry dynamic UTC date"
    );
    assert!(
        turn1.effective_prompt.contains(AUTO_SKILLS_SECTION_HEADER),
        "turn 1 must carry auto-skills in user turn layer: {}",
        turn1.effective_prompt
    );
    assert!(
        turn1
            .effective_prompt
            .ends_with("Plan the Kotlin coroutine state holder"),
        "{}",
        turn1.effective_prompt
    );
    assert!(
        turn1
            .effective_prompt
            .contains(&current_utc_date_instruction()),
        "{}",
        turn1.effective_prompt
    );
    persist_session_skill_receipts(&data_dir, &session.id, &turn1.loaded_receipt)
        .expect("persist turn1 receipts");

    session.resume_token = Some("claude-resumed-session-1".to_string());

    let turn2_coding = prepare_session_turn_context(
        &db,
        &data_dir,
        &session,
        &session.cwd,
        "Continue implementing the ViewModel state flow",
    )
    .await;
    let turn3_review = prepare_session_turn_context(
        &db,
        &data_dir,
        &session,
        &session.cwd,
        "/skill:code-review Please do a code review and review PR diff for regressions",
    )
    .await;

    let inv1 = build_cli_turn_invocation(&CliTurnInvocationInput {
        provider: "claude",
        prompt: &turn1.effective_prompt,
        resume_token: None,
        model: Some("claude-sonnet-5-5"),
        effort: None,
        agy_env: None,
        role_prompt: turn1.instructions.as_deref(),
        handoff_context: None,
        tool_profile: ToolProfile::WriteWorker,
        permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
    });
    let inv2 = build_cli_turn_invocation(&CliTurnInvocationInput {
        provider: "claude",
        prompt: &turn2_coding.effective_prompt,
        resume_token: session.resume_token.as_deref(),
        model: Some("claude-sonnet-5-5"),
        effort: None,
        agy_env: None,
        role_prompt: turn2_coding.instructions.as_deref(),
        handoff_context: None,
        tool_profile: ToolProfile::WriteWorker,
        permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
    });
    let inv3 = build_cli_turn_invocation(&CliTurnInvocationInput {
        provider: "claude",
        prompt: &turn3_review.effective_prompt,
        resume_token: session.resume_token.as_deref(),
        model: Some("claude-sonnet-5-5"),
        effort: None,
        agy_env: None,
        role_prompt: turn3_review.instructions.as_deref(),
        handoff_context: None,
        tool_profile: ToolProfile::WriteWorker,
        permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
    });

    let sys1 = cli_flag_value(&inv1.args, "--append-system-prompt").expect("sys1");
    let sys2 = cli_flag_value(&inv2.args, "--append-system-prompt").expect("sys2");
    let sys3 = cli_flag_value(&inv3.args, "--append-system-prompt").expect("sys3");
    assert_eq!(sys1.as_bytes(), sys2.as_bytes());
    assert_eq!(sys2.as_bytes(), sys3.as_bytes());
    assert!(!sys1.contains(AUTO_SKILLS_SECTION_HEADER));
    assert!(!sys2.contains(AUTO_SKILLS_SECTION_HEADER));
    assert!(!sys3.contains(AUTO_SKILLS_SECTION_HEADER));
    assert!(!sys3.contains("Task kind: code_review"));

    let prompt1 = inv1.input.as_deref().expect("prompt1");
    let prompt2 = inv2.input.as_deref().expect("prompt2");
    let prompt3 = inv3.input.as_deref().expect("prompt3");
    assert!(prompt1.contains(AUTO_SKILLS_SECTION_HEADER), "{prompt1}");
    assert!(
        !prompt1.contains("code-generation-discipline@sha256:")
            && !prompt1.contains("coding-and-review-principles@sha256:")
            && prompt1.contains("android-clean-architecture@sha256:"),
        "{prompt1}"
    );
    assert!(prompt2.contains(AUTO_SKILLS_REMINDER_HEADER), "{prompt2}");
    assert!(!prompt2.contains(AUTO_SKILLS_SECTION_HEADER), "{prompt2}");
    assert!(prompt3.contains(AUTO_SKILLS_SECTION_HEADER), "{prompt3}");
    assert!(prompt3.contains("code-review@sha256:"), "{prompt3}");
    assert_eq!(
        format!("{sys3}\n{prompt3}")
            .matches(AUTO_SKILLS_SECTION_HEADER)
            .count(),
        1,
        "T3 review switch must inject auto-skills exactly once (zero system+user duplication)"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn claude_multistep_stream_json_extracts_last_context_count_and_ephemeral_tiers() {
    let stdout = [
        json!({
            "type": "system",
            "subtype": "init",
            "model": "claude-sonnet-5-5"
        }),
        json!({
            "type": "assistant",
            "message": {
                "id": "msg_step_1",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 1_000,
                    "output_tokens": 400,
                    "cache_read_input_tokens": 26_000,
                    "cache_creation_input_tokens": 4_000,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 1_000,
                        "ephemeral_1h_input_tokens": 3_000
                    }
                }
            }
        }),
        json!({
            "type": "assistant",
            "message": {
                "id": "msg_step_2",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 1_000,
                    "output_tokens": 500,
                    "cache_read_input_tokens": 28_000,
                    "cache_creation_input_tokens": 4_000,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 1_000,
                        "ephemeral_1h_input_tokens": 3_000
                    }
                }
            }
        }),
        json!({
            "type": "assistant",
            "message": {
                "id": "msg_step_3",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 1_000,
                    "output_tokens": 600,
                    "cache_read_input_tokens": 30_000,
                    "cache_creation_input_tokens": 4_000,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 1_000,
                        "ephemeral_1h_input_tokens": 3_000
                    }
                }
            }
        }),
        json!({
            "type": "result",
            "result": "done",
            "usage": {
                "input_tokens": 3_000,
                "output_tokens": 1_500,
                "cache_read_input_tokens": 90_000,
                "cache_creation_input_tokens": 12_000,
                "cache_creation": {
                    "ephemeral_5m_input_tokens": 3_000,
                    "ephemeral_1h_input_tokens": 9_000
                }
            }
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");

    let snap = extract_cli_usage_snapshot("claude", &stdout).expect("snapshot");
    assert_eq!(snap.input_tokens, 3_000);
    assert_eq!(snap.output_tokens, 1_500);
    assert_eq!(snap.cache_read_tokens, 90_000);
    assert_eq!(snap.cache_write_tokens, 12_000);
    assert_eq!(snap.api_request_count(), Some(3));
    assert_eq!(snap.last_context_tokens(), Some(35_000));
    assert_eq!(snap.peak_context_tokens(), Some(35_000));
    assert_eq!(snap.cache_write_5m_tokens(), Some(3_000));
    assert_eq!(snap.cache_write_1h_tokens(), Some(9_000));

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-multi:conv-multi".to_string(),
        turn_id: "turn-multi".to_string(),
        thread_id: "conv-multi".to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: snap.input_tokens,
        output_tokens: snap.output_tokens,
        cache_read_tokens: snap.cache_read_tokens,
        cache_write_tokens: snap.cache_write_tokens,
        api_request_count: snap.api_request_count(),
        last_context_tokens: snap.last_context_tokens(),
        cache_write_5m_tokens: snap.cache_write_5m_tokens(),
        cache_write_1h_tokens: snap.cache_write_1h_tokens(),
        ts: Some("2026-12-03T10:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("persist");

    let measured = db
        .latest_bot_conversation_input_tokens("bot-multi", "conv-multi")
        .expect("latest tokens");
    assert_eq!(measured, 35_000);
    assert!(
        !should_reseed_bot_resume(measured, 200_000),
        "3-step 35K context turn summing to 105K must not falsely trigger 90K reseed"
    );

    let flat_stdout = [
        json!({
            "type": "assistant",
            "message": {
                "usage": {
                    "input_tokens": 500,
                    "output_tokens": 200,
                    "cache_read_input_tokens": 10_000,
                    "cache_creation_input_tokens": 4_200
                }
            }
        }),
        json!({
            "type": "result",
            "result": "ok",
            "usage": {
                "input_tokens": 500,
                "output_tokens": 200,
                "cache_read_input_tokens": 10_000,
                "cache_creation_input_tokens": 4_200
            }
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");

    let flat_snap = extract_cli_usage_snapshot("claude", &flat_stdout).expect("flat snapshot");
    assert_eq!(flat_snap.api_request_count(), Some(1));
    assert_eq!(flat_snap.last_context_tokens(), Some(14_700));
    assert_eq!(flat_snap.cache_write_5m_tokens(), Some(4_200));
    assert_eq!(flat_snap.cache_write_1h_tokens(), Some(0));
}

#[test]
fn claude_assistant_usage_deduplicates_message_ids_and_excludes_sidechains_from_last_context() {
    let stdout = [
        json!({
            "type": "assistant",
            "parent_tool_use_id": null,
            "message": {
                "id": "msg_main_1",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 1_000,
                    "output_tokens": 200,
                    "cache_read_input_tokens": 28_000,
                    "cache_creation_input_tokens": 2_000,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 500,
                        "ephemeral_1h_input_tokens": 1_500
                    }
                }
            }
        }),
        json!({
            "type": "assistant",
            "parent_tool_use_id": null,
            "message": {
                "id": "msg_main_1",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 1_000,
                    "output_tokens": 200,
                    "cache_read_input_tokens": 28_000,
                    "cache_creation_input_tokens": 2_000,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 500,
                        "ephemeral_1h_input_tokens": 1_500
                    }
                }
            }
        }),
        json!({
            "type": "assistant",
            "parent_tool_use_id": "toolu_subagent_1",
            "message": {
                "id": "msg_sub_1",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 500,
                    "output_tokens": 100,
                    "cache_read_input_tokens": 7_000,
                    "cache_creation_input_tokens": 500,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 500,
                        "ephemeral_1h_input_tokens": 0
                    }
                }
            }
        }),
        json!({
            "type": "assistant",
            "parent_tool_use_id": null,
            "message": {
                "id": "msg_main_2",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 1_200,
                    "output_tokens": 300,
                    "cache_read_input_tokens": 32_000,
                    "cache_creation_input_tokens": 1_800,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 800,
                        "ephemeral_1h_input_tokens": 1_000
                    }
                }
            }
        }),
        json!({
            "type": "assistant",
            "parent_tool_use_id": "toolu_subagent_2",
            "message": {
                "id": "msg_sub_2",
                "model": "claude-sonnet-5-5",
                "usage": {
                    "input_tokens": 400,
                    "output_tokens": 80,
                    "cache_read_input_tokens": 5_000,
                    "cache_creation_input_tokens": 600,
                    "cache_creation": {
                        "ephemeral_5m_input_tokens": 600,
                        "ephemeral_1h_input_tokens": 0
                    }
                }
            }
        }),
        json!({
            "type": "result",
            "result": "done",
            "usage": {
                "input_tokens": 3_100,
                "output_tokens": 680,
                "cache_read_input_tokens": 72_000,
                "cache_creation_input_tokens": 4_900
            }
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");

    let snap = extract_cli_usage_snapshot("claude", &stdout).expect("snapshot");
    assert_eq!(snap.api_request_count(), Some(4));
    assert_eq!(snap.last_context_tokens(), Some(35_000));
    assert_eq!(snap.peak_context_tokens(), Some(35_000));
    assert_eq!(snap.cache_write_5m_tokens(), Some(2_400));
    assert_eq!(snap.cache_write_1h_tokens(), Some(2_500));
}
