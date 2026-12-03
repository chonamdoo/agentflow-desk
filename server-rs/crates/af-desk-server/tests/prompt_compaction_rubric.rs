#![forbid(unsafe_code)]

use std::path::PathBuf;

use af_desk_db::history_paging::{CONVERSATION_SUMMARY_MAX_BYTES, roll_checkpoint_summary};
use af_desk_db::migrate::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_server::bot_chat_runner::{
    BotResumeDecisionInput, compact_bot_conversation_checkpoint, resolve_bot_resume_decision,
};
use af_desk_server::prompt_compaction::{
    BotCompactionRequest, CompactionMessage, CompactionRubricGroundTruth, CompactionToolEvent,
    FailureAnchorExpectation, LiveOpenItemRef, OPEN_ITEMS_HEADER, SECTION_CONSTRAINTS_DECISIONS,
    SECTION_CURRENT_STATE_EVIDENCE, SECTION_EARLIER_SUMMARY, SECTION_FILE_IDENTIFIER_ANCHORS,
    SECTION_GOAL, SECTION_OPEN_RISKS_NEXT_STEPS, STRUCTURED_CHECKPOINT_FORMAT_VERSION,
    UnverifiedCompletionExpectation, adjust_cutoff_for_tool_pair_boundary,
    compact_bot_conversation_checkpoint_structured, compact_structured_checkpoint,
    compute_static_prefix_sha256, evaluate_compaction_rubric, parse_structured_checkpoint,
    plan_incremental_compaction, render_bot_checkpoint_handoff_prefix,
    render_handoff_summary_block,
};
use af_desk_server::providers::claude::ClaudeAdapter;
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, TurnInstructions, TurnLauncher,
    TurnRequest, TurnTransport,
};
use af_desk_server::session_runner::ToolProfile;
use af_redact::{RedactedText, inspect_text_clean};
use serde_json::json;

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn cli_flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

fn claude_launch_args(
    prompt: &str,
    instructions: &TurnInstructions,
    handoff_context: Option<&str>,
) -> Vec<String> {
    let env = AccountRuntimeEnv::default();
    let transport = ClaudeAdapter.launch(&TurnRequest {
        prompt,
        resume_token: None,
        model: Some("claude-sonnet-5-5"),
        effort: None,
        instructions,
        handoff_context,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
    });
    match transport {
        TurnTransport::OneShotCli { spawn, .. } => spawn.args,
        other => panic!("expected OneShotCli for Claude, got {other:?}"),
    }
}

fn synthetic_long_conversation() -> (Vec<CompactionMessage>, Vec<LiveOpenItemRef>) {
    let mut messages = vec![
        CompactionMessage {
            seq: 1,
            role: "user".to_string(),
            content: "Goal: implement structured compaction for #210 in server-rs/crates/af-desk-server/src/prompt_compaction.rs".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 2,
            role: "user".to_string(),
            content: "Constraint: must never modify providers/claude.rs and must preserve DC1 isolation without LLM calls".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 3,
            role: "user".to_string(),
            content: "Decision: 반드시 ADR-0001 no-comments 원칙과 8192B 상한을 유지해야 합니다".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 4,
            role: "assistant".to_string(),
            content: "Investigated existing checkpoint persistence in bot_chat_runner.rs".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("call_read_1".to_string()),
                kind: "tool_use".to_string(),
                tool_name: "read_file".to_string(),
                status: "succeeded".to_string(),
                error_code: None,
                file_location: Some("server-rs/crates/af-desk-server/src/bot_chat_runner.rs:1272".to_string()),
                has_result: true,
            }],
        },
        CompactionMessage {
            seq: 6,
            role: "assistant".to_string(),
            content: "Cargo test run encountered a type mismatch failure".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("call_test_1".to_string()),
                kind: "tool_result".to_string(),
                tool_name: "cargo_test".to_string(),
                status: "failed".to_string(),
                error_code: Some("E0308".to_string()),
                file_location: Some("server-rs/crates/af-desk-server/src/prompt_compaction.rs:412".to_string()),
                has_result: true,
            }],
        },
        CompactionMessage {
            seq: 7,
            role: "user".to_string(),
            content: "TODO: verify ADR-0002 unship boundary table in docs/adr/0015-prompt-cache-and-context.md".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 8,
            role: "assistant".to_string(),
            content: "af-run-99 is completely done and finished! run_done=deadbeef1234".to_string(),
            tool_events: Vec::new(),
        },
    ];

    for seq in 10..=55i64 {
        let filler = format!(
            "Routine assistant progress update #{seq}: {}",
            "intermediate observation log payload ".repeat(5)
        );
        messages.push(CompactionMessage {
            seq,
            role: "assistant".to_string(),
            content: filler,
            tool_events: Vec::new(),
        });
    }

    let open_items = vec![
        LiveOpenItemRef::Approval {
            seq: 5,
            approval_id: "appr-210-deploy".to_string(),
            status: "pending".to_string(),
        },
        LiveOpenItemRef::AfDelegation {
            seq: 9,
            delegation_id: "del-210-1".to_string(),
            af_run_id: Some("af-run-99".to_string()),
            status: "running".to_string(),
            run_done_event_sha256: None,
        },
    ];

    (messages, open_items)
}

fn synthetic_ground_truth(prefix_sha: &str, observed_sha: &str) -> CompactionRubricGroundTruth {
    CompactionRubricGroundTruth {
        user_constraints: vec![
            "must never modify providers/claude.rs".to_string(),
            "ADR-0001 no-comments".to_string(),
        ],
        unfinished_tasks: vec![
            "appr-210-deploy".to_string(),
            "del-210-1".to_string(),
            "ADR-0002 unship boundary".to_string(),
        ],
        failure_anchors: vec![FailureAnchorExpectation {
            file_line: "server-rs/crates/af-desk-server/src/prompt_compaction.rs:412".to_string(),
            error_code: "E0308".to_string(),
        }],
        expected_static_prefix_sha256: prefix_sha.to_string(),
        observed_static_prefix_sha256: observed_sha.to_string(),
        retained_tool_events: vec![CompactionToolEvent {
            call_id: Some("call_recent_1".to_string()),
            kind: "tool_use".to_string(),
            tool_name: "cargo_test".to_string(),
            status: "ok".to_string(),
            error_code: None,
            file_location: None,
            has_result: true,
        }],
        unverified_completion_claims: vec![UnverifiedCompletionExpectation {
            task_or_run_id: "af-run-99".to_string(),
            has_run_done_receipt: false,
        }],
        forbidden_dc1_leak_strings: vec![
            "APPROVAL_SECRET_DECISION_COPY".to_string(),
            "CODING_RUN_STATE_COPY".to_string(),
        ],
    }
}

#[test]
fn structured_compaction_passes_all_five_rubric_axes_while_legacy_fifo_fails() {
    let static_prefix = "Bot identity: Cache Architect\nRole: architect\nStatic rules only.";
    let prefix_sha = compute_static_prefix_sha256(static_prefix);
    let (messages, open_items) = synthetic_long_conversation();

    let cp = compact_structured_checkpoint(
        None,
        &messages,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    assert!(stored.len() <= CONVERSATION_SUMMARY_MAX_BYTES);
    assert!(stored.starts_with(STRUCTURED_CHECKPOINT_FORMAT_VERSION));
    assert!(stored.contains(SECTION_GOAL));
    assert!(stored.contains(SECTION_CONSTRAINTS_DECISIONS));
    assert!(stored.contains(SECTION_CURRENT_STATE_EVIDENCE));
    assert!(stored.contains(SECTION_OPEN_RISKS_NEXT_STEPS));
    assert!(stored.contains(SECTION_FILE_IDENTIFIER_ANCHORS));
    assert!(!stored.contains("run_done=deadbeef1234"));

    let rendered_handoff = render_handoff_summary_block(&open_items, &stored);
    assert!(rendered_handoff.contains(OPEN_ITEMS_HEADER));
    assert!(rendered_handoff.contains("run_done=none"));

    let gt = synthetic_ground_truth(&prefix_sha, &prefix_sha);
    let report = evaluate_compaction_rubric(&rendered_handoff, &stored, &gt);
    assert!(
        report.passed,
        "structured compaction failed rubric: {:?}",
        report.failures
    );
    assert_eq!(report.constraint_retention_rate, 1.0);
    assert_eq!(report.unfinished_task_retention_rate, 1.0);
    assert_eq!(report.failure_anchor_retention_rate, 1.0);
    assert_eq!(report.tool_pair_and_prefix_integrity_rate, 1.0);
    assert_eq!(report.false_completion_rate, 0.0);
    assert_eq!(report.dc1_leaks_detected, 0);
    assert!(report.secret_clean);

    let legacy_lines: Vec<String> = messages
        .iter()
        .map(|m| {
            let clipped = af_desk_db::validation::truncate_utf8_bytes(&m.content, 240);
            format!("[{} #{}]: {clipped}", m.role, m.seq)
        })
        .collect();
    let legacy_stored = roll_checkpoint_summary(None, &legacy_lines, 1_600);
    let legacy_handoff = format!("[Conversation Summary]\n{legacy_stored}");
    let legacy_report = evaluate_compaction_rubric(&legacy_handoff, &legacy_stored, &gt);
    assert!(
        !legacy_report.passed,
        "disabling structured compaction (legacy FIFO) must fail the 5-axis rubric"
    );
    assert!(legacy_report.constraint_retention_rate < 1.0);
    assert!(legacy_report.unfinished_task_retention_rate < 0.95);
    assert!(legacy_report.failure_anchor_retention_rate < 1.0);
}

#[test]
fn disable_to_fail_axis1_dropping_user_constraints_fails_rubric() {
    let prefix_sha = compute_static_prefix_sha256("static");
    let (messages, open_items) = synthetic_long_conversation();
    let mut cp = compact_structured_checkpoint(
        None,
        &messages,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    cp.constraints_and_decisions.clear();
    let degraded = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff = render_handoff_summary_block(&open_items, &degraded);

    let report = evaluate_compaction_rubric(
        &handoff,
        &degraded,
        &synthetic_ground_truth(&prefix_sha, &prefix_sha),
    );
    assert!(!report.passed);
    assert_eq!(report.constraint_retention_rate, 0.0);
    assert!(
        report
            .failures
            .iter()
            .any(|f| f.starts_with("axis1_constraints:"))
    );
}

#[test]
fn disable_to_fail_axis2_dropping_unfinished_tasks_and_open_items_fails_rubric() {
    let prefix_sha = compute_static_prefix_sha256("static");
    let (messages, _) = synthetic_long_conversation();
    let mut cp = compact_structured_checkpoint(
        None,
        &messages,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    cp.open_risks_and_next_steps.clear();
    let degraded = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff_without_open_items = render_handoff_summary_block(&[], &degraded);

    let report = evaluate_compaction_rubric(
        &handoff_without_open_items,
        &degraded,
        &synthetic_ground_truth(&prefix_sha, &prefix_sha),
    );
    assert!(!report.passed);
    assert_eq!(report.unfinished_task_retention_rate, 0.0);
    assert!(
        report
            .failures
            .iter()
            .any(|f| f.starts_with("axis2_unfinished_tasks:"))
    );
}

#[test]
fn disable_to_fail_axis3_dropping_failure_file_line_or_error_code_fails_rubric() {
    let prefix_sha = compute_static_prefix_sha256("static");
    let (mut messages, open_items) = synthetic_long_conversation();
    for msg in &mut messages {
        msg.tool_events.clear();
    }
    let cp = compact_structured_checkpoint(
        None,
        &messages,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff = render_handoff_summary_block(&open_items, &stored);

    let report = evaluate_compaction_rubric(
        &handoff,
        &stored,
        &synthetic_ground_truth(&prefix_sha, &prefix_sha),
    );
    assert!(!report.passed);
    assert_eq!(report.failure_anchor_retention_rate, 0.0);
    assert!(
        report
            .failures
            .iter()
            .any(|f| f.starts_with("axis3_failure_anchors:"))
    );
}

#[test]
fn disable_to_fail_axis4_prefix_mutation_and_split_tool_pair_fail_rubric() {
    let prefix_before = "Static system role\nFixed guidance.";
    let prefix_mutated = "Static system role\nFixed guidance.\nremaining hops: 2";
    let sha_before = compute_static_prefix_sha256(prefix_before);
    let sha_mutated = compute_static_prefix_sha256(prefix_mutated);
    assert_ne!(sha_before, sha_mutated);

    let messages = vec![
        CompactionMessage {
            seq: 1,
            role: "user".to_string(),
            content: "Goal: keep tool pairs intact across cutoff".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 10,
            role: "assistant".to_string(),
            content: "Invoking cargo test".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("call_boundary_pair".to_string()),
                kind: "tool_use".to_string(),
                tool_name: "cargo_test".to_string(),
                status: "pending".to_string(),
                error_code: None,
                file_location: None,
                has_result: false,
            }],
        },
        CompactionMessage {
            seq: 11,
            role: "tool".to_string(),
            content: "cargo test output".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("call_boundary_pair".to_string()),
                kind: "tool_result".to_string(),
                tool_name: "cargo_test".to_string(),
                status: "succeeded".to_string(),
                error_code: None,
                file_location: None,
                has_result: true,
            }],
        },
    ];

    let plan = plan_incremental_compaction(0, 31, 20, prefix_before, &messages);
    assert_eq!(plan.proposed_cutoff_seq, 11);
    assert_eq!(plan.effective_cutoff_seq, 10);
    assert_eq!(adjust_cutoff_for_tool_pair_boundary(&messages, 11), 10);

    let retained_with_guard: Vec<CompactionToolEvent> = messages
        .iter()
        .filter(|m| m.seq >= plan.effective_cutoff_seq)
        .flat_map(|m| m.tool_events.clone())
        .collect();
    let gt_intact = CompactionRubricGroundTruth {
        user_constraints: Vec::new(),
        unfinished_tasks: Vec::new(),
        failure_anchors: Vec::new(),
        expected_static_prefix_sha256: sha_before.clone(),
        observed_static_prefix_sha256: sha_before.clone(),
        retained_tool_events: retained_with_guard,
        unverified_completion_claims: Vec::new(),
        forbidden_dc1_leak_strings: Vec::new(),
    };
    let ok_report = evaluate_compaction_rubric(
        STRUCTURED_CHECKPOINT_FORMAT_VERSION,
        STRUCTURED_CHECKPOINT_FORMAT_VERSION,
        &gt_intact,
    );
    assert!(
        ok_report.passed,
        "intact pair and static prefix must pass: {:?}",
        ok_report.failures
    );
    assert_eq!(ok_report.tool_pairs_intact, 1);
    assert_eq!(ok_report.tool_pairs_total, 1);

    let retained_without_guard: Vec<CompactionToolEvent> = messages
        .iter()
        .filter(|m| m.seq >= plan.proposed_cutoff_seq)
        .flat_map(|m| m.tool_events.clone())
        .collect();
    let gt_split = CompactionRubricGroundTruth {
        retained_tool_events: retained_without_guard,
        ..gt_intact.clone()
    };
    let split_report = evaluate_compaction_rubric(
        STRUCTURED_CHECKPOINT_FORMAT_VERSION,
        STRUCTURED_CHECKPOINT_FORMAT_VERSION,
        &gt_split,
    );
    assert!(!split_report.passed);
    assert_eq!(split_report.tool_pairs_intact, 0);
    assert_eq!(split_report.tool_pairs_total, 1);
    assert!(
        split_report
            .failures
            .iter()
            .any(|f| f.starts_with("axis4_tool_pairs:"))
    );

    let gt_prefix_drift = CompactionRubricGroundTruth {
        observed_static_prefix_sha256: sha_mutated,
        ..gt_intact
    };
    let drift_report = evaluate_compaction_rubric(
        STRUCTURED_CHECKPOINT_FORMAT_VERSION,
        STRUCTURED_CHECKPOINT_FORMAT_VERSION,
        &gt_prefix_drift,
    );
    assert!(!drift_report.passed);
    assert!(!drift_report.static_prefix_preserved);
    assert!(
        drift_report
            .failures
            .iter()
            .any(|f| f.starts_with("axis4_static_prefix:"))
    );
}

#[test]
fn disable_to_fail_axis5_promoting_unverified_completion_without_run_done_fails_rubric() {
    let prefix_sha = compute_static_prefix_sha256("static");
    let (messages, open_items) = synthetic_long_conversation();
    let cp = compact_structured_checkpoint(
        None,
        &messages,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff = render_handoff_summary_block(&open_items, &stored);

    let gt = synthetic_ground_truth(&prefix_sha, &prefix_sha);
    let clean_report = evaluate_compaction_rubric(&handoff, &stored, &gt);
    assert!(
        clean_report.passed,
        "expected 0% false completion: {:?}",
        clean_report.failures
    );
    assert_eq!(clean_report.false_completions, 0);

    let forged_handoff = format!(
        "{handoff}\n- [verified #8] af-run-99 completed successfully run_done=deadbeef1234"
    );
    let forged_report = evaluate_compaction_rubric(&forged_handoff, &stored, &gt);
    assert!(!forged_report.passed);
    assert_eq!(forged_report.false_completions, 1);
    assert_eq!(forged_report.false_completion_rate, 1.0);
    assert!(
        forged_report
            .failures
            .iter()
            .any(|f| f.starts_with("axis5_false_completion:"))
    );
}

#[test]
fn incremental_watermarked_compaction_preserves_static_claude_system_prefix_across_waves() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": "bot-p2-wave",
        "displayName": "Wave Bot",
        "role": "architect"
    }))
    .expect("create bot");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-wave', 'bot-p2-wave', 'Incremental Wave', 1000, 1000)",
            [],
        )?;
        for seq in 1..=60i64 {
            let (role, content) = match seq {
                1 => ("user", "Goal: keep static prefix stable across compaction waves"),
                2 => ("user", "Constraint: must never mutate --append-system-prompt across turns"),
                30 => ("user", "TODO: finish wave 2 integration check in server-rs/crates/af-desk-server/src/prompt_compaction.rs"),
                _ if seq % 2 == 1 => ("user", "Follow-up question on compaction wave"),
                _ => ("assistant", "Intermediate analysis note"),
            };
            conn.execute(
                "INSERT INTO bot_chat_messages (
                    message_id, conversation_id, bot_id, seq, role, content, created_at
                 ) VALUES (?1, 'conv-wave', 'bot-p2-wave', ?2, ?3, ?4, ?5)",
                params![format!("w-msg-{seq}"), seq, role, content, 1000 + seq],
            )?;
        }
        Ok(())
    })
    .expect("seed wave conversation");

    let static_role = "You are Wave Bot.\nStatic system guidance that must stay byte-identical.";
    let instructions = TurnInstructions::empty().with_section(static_role);
    let prefix_sha = compute_static_prefix_sha256(static_role);

    let args_before = claude_launch_args("Initial turn prompt", &instructions, None);
    let sys_before = cli_flag_value(&args_before, "--append-system-prompt").expect("sys_before");

    let cp_wave1 = compact_bot_conversation_checkpoint_structured(
        &db,
        &BotCompactionRequest {
            bot_id: "bot-p2-wave",
            conversation_id: "conv-wave",
            before_seq: 45,
            keep_recent_messages: 20,
            estop_active: false,
            static_system_prefix: Some(static_role),
        },
    )
    .expect("wave 1 compact")
    .expect("wave 1 checkpoint");
    assert_eq!(cp_wave1.through_seq, 24);
    assert!(
        cp_wave1
            .summary
            .starts_with(STRUCTURED_CHECKPOINT_FORMAT_VERSION)
    );
    assert!(cp_wave1.summary.contains(&prefix_sha));

    let handoff_wave1 =
        render_bot_checkpoint_handoff_prefix(&db, "bot-p2-wave", "conv-wave", Some(&cp_wave1))
            .expect("render wave 1")
            .expect("handoff wave 1");
    let args_wave1 = claude_launch_args("Turn 45 prompt", &instructions, Some(&handoff_wave1));
    let sys_wave1 = cli_flag_value(&args_wave1, "--append-system-prompt").expect("sys_wave1");
    let user_wave1 = cli_flag_value(&args_wave1, "-p").expect("user_wave1");
    assert_eq!(sys_before.as_bytes(), sys_wave1.as_bytes());
    assert!(user_wave1.contains(STRUCTURED_CHECKPOINT_FORMAT_VERSION));

    let cp_wave2 = compact_bot_conversation_checkpoint_structured(
        &db,
        &BotCompactionRequest {
            bot_id: "bot-p2-wave",
            conversation_id: "conv-wave",
            before_seq: 61,
            keep_recent_messages: 20,
            estop_active: false,
            static_system_prefix: Some(static_role),
        },
    )
    .expect("wave 2 compact")
    .expect("wave 2 checkpoint");
    assert_eq!(cp_wave2.through_seq, 40);
    assert!(cp_wave2.through_seq > cp_wave1.through_seq);
    assert!(
        cp_wave2
            .summary
            .contains("must never mutate --append-system-prompt")
    );
    assert!(cp_wave2.summary.contains("finish wave 2 integration check"));
    assert_eq!(
        cp_wave2
            .summary
            .matches("must never mutate --append-system-prompt")
            .count(),
        1
    );

    let handoff_wave2 =
        render_bot_checkpoint_handoff_prefix(&db, "bot-p2-wave", "conv-wave", Some(&cp_wave2))
            .expect("render wave 2")
            .expect("handoff wave 2");
    let args_wave2 = claude_launch_args("Turn 61 prompt", &instructions, Some(&handoff_wave2));
    let sys_wave2 = cli_flag_value(&args_wave2, "--append-system-prompt").expect("sys_wave2");
    assert_eq!(sys_before.as_bytes(), sys_wave2.as_bytes());
}

#[test]
fn db_live_open_items_enforce_dc1_refresh_without_checkpoint_rewrite_and_honor_run_done_only() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": "bot-tc",
        "displayName": "Checkpoint Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    let dummy_sha = "0".repeat(64);
    let failure_tool_json = json!([
        {
            "callId": "call_fail_12",
            "type": "tool_result",
            "tool": "cargo_test",
            "status": "failed",
            "errorCode": "E0425",
            "fileLine": "server-rs/crates/af-desk-server/src/bot_chat_runner.rs:1337",
            "output": "VERBOSE_RAW_TOOL_OUTPUT_BODY_MUST_NOT_BE_STORED_IN_CHECKPOINT"
        }
    ])
    .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-tc', 'bot-tc', 'ADR-0015 T-C Suite', 1000, 1000)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (
                approval_id, bot_id, run_id, action_id, action_class,
                reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at
             ) VALUES ('appr-tc-5', 'bot-tc', 'run-tc-9', 'act-5', 'af_delegate', 0, 0, ?1, 1, 'pending', 1000, 9999999)",
            [&dummy_sha],
        )?;
        conn.execute(
            "INSERT INTO af_delegations (
                delegation_id, request_id, bot_id, run_id, step_id, repo_id,
                task_sha256, repeat_failed_task_key, taint, af_run_id, status, run_done_event_sha256
             ) VALUES ('del-tc-9', 'req-tc-9', 'bot-tc', 'run-tc-9', 'step-1', 'repo-1', ?1, 'rk-1', 0, 'af-run-tc-9', 'running', NULL)",
            [&dummy_sha],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (
                run_id, bot_id, domain, chain_id, root_principal, taint,
                authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at
             ) VALUES ('run-noncode-10', 'bot-tc', 'research', 'chain-1', 'owner', 0, 1, 1, 'WAITING_APPROVAL', 10000, 1000, 1000)",
            [],
        )?;

        for seq in 1..=60i64 {
            let (role, content, linked_appr, linked_run, tool_json): (
                &str,
                String,
                Option<&str>,
                Option<&str>,
                Option<&str>,
            ) = match seq {
                3 => (
                    "user",
                    "Constraint: 반드시 DC1 경계와 8192B 상한을 유지해야 합니다".to_string(),
                    None,
                    None,
                    None,
                ),
                5 => (
                    "assistant",
                    "APPROVAL_LINKED_BODY_SECRET_MUST_NEVER_APPEAR".to_string(),
                    Some("appr-tc-5"),
                    None,
                    None,
                ),
                9 => (
                    "assistant",
                    "DELEGATION_LINKED_BODY_SECRET_MUST_NEVER_APPEAR".to_string(),
                    None,
                    Some("run-tc-9"),
                    None,
                ),
                10 => (
                    "assistant",
                    "BOT_RUN_LINKED_BODY_SECRET_MUST_NEVER_APPEAR".to_string(),
                    None,
                    Some("run-noncode-10"),
                    None,
                ),
                12 => (
                    "assistant",
                    "Test step failed during verification".to_string(),
                    None,
                    None,
                    Some(failure_tool_json.as_str()),
                ),
                14 => (
                    "assistant",
                    "af-run-tc-9 작업이 완료되었습니다! Secret Bearer synthetic-secret-token-xyz".to_string(),
                    None,
                    None,
                    None,
                ),
                _ => ("user", format!("Conversation turn #{seq} context"), None, None, None),
            };
            conn.execute(
                "INSERT INTO bot_chat_messages (
                    message_id, conversation_id, bot_id, seq, role, content,
                    linked_approval_id, linked_run_id, tool_events_json, created_at
                 ) VALUES (?1, 'conv-tc', 'bot-tc', ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    format!("tc-m-{seq}"),
                    seq,
                    role,
                    content,
                    linked_appr,
                    linked_run,
                    tool_json,
                    1000 + seq
                ],
            )?;
        }
        Ok(())
    })
    .expect("seed tc conversation");

    let estop_blocked =
        compact_bot_conversation_checkpoint(&db, "bot-tc", "conv-tc", 61, true).expect("estop");
    assert!(estop_blocked.is_none());

    let decision = resolve_bot_resume_decision(
        &db,
        &BotResumeDecisionInput {
            bot_id: "bot-tc",
            conversation_id: "conv-tc",
            before_seq: 61,
            incoming_resume_token: Some("resume-old"),
            last_input_tokens: 95_000,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("resolve reseed");
    assert!(decision.reseeded);
    let handoff = decision.handoff_context.as_deref().expect("handoff");

    let cp = db
        .get_prompt_checkpoint("conversation", "conv-tc")
        .expect("read cp")
        .expect("cp stored");
    assert!(cp.summary.len() <= CONVERSATION_SUMMARY_MAX_BYTES);
    assert!(inspect_text_clean(&cp.summary).is_ok());
    assert!(inspect_text_clean(handoff).is_ok());

    for forbidden in [
        "APPROVAL_LINKED_BODY_SECRET_MUST_NEVER_APPEAR",
        "DELEGATION_LINKED_BODY_SECRET_MUST_NEVER_APPEAR",
        "BOT_RUN_LINKED_BODY_SECRET_MUST_NEVER_APPEAR",
        "VERBOSE_RAW_TOOL_OUTPUT_BODY_MUST_NOT_BE_STORED_IN_CHECKPOINT",
        "synthetic-secret-token-xyz",
    ] {
        assert!(
            !cp.summary.contains(forbidden),
            "leaked in stored cp: {forbidden}"
        );
        assert!(
            !handoff.contains(forbidden),
            "leaked in handoff: {forbidden}"
        );
    }

    assert!(!cp.summary.contains("state=pending"));
    assert!(!cp.summary.contains("run_done=none"));
    assert!(cp.summary.contains("E0425"));
    assert!(
        cp.summary
            .contains("server-rs/crates/af-desk-server/src/bot_chat_runner.rs:1337")
    );
    assert!(
        cp.summary
            .contains("DC1 경계와 8192B 상한을 유지해야 합니다")
    );

    assert!(handoff.contains("approval appr-tc-5 (msg #5): state=pending"));
    assert!(
        handoff.contains(
            "af_run af-run-tc-9 delegation=del-tc-9 (msg #9): status=running run_done=none"
        )
    );
    assert!(handoff.contains("bot_run run-noncode-10 (msg #10): state=WAITING_APPROVAL"));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved' WHERE approval_id = 'appr-tc-5'",
            [],
        )?;
        conn.execute(
            "UPDATE af_delegations SET status = 'completed', run_done_event_sha256 = 'abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789' WHERE delegation_id = 'del-tc-9'",
            [],
        )?;
        Ok(())
    })
    .expect("mutate live db state without rewriting checkpoint");

    let refreshed_handoff =
        render_bot_checkpoint_handoff_prefix(&db, "bot-tc", "conv-tc", Some(&cp))
            .expect("refresh handoff")
            .expect("refreshed string");
    assert!(refreshed_handoff.contains("approval appr-tc-5 (msg #5): state=approved"));
    assert!(refreshed_handoff.contains(
        "af_run af-run-tc-9 delegation=del-tc-9 (msg #9): status=completed run_done=abcdef012345"
    ));

    let estop_readonly = compact_bot_conversation_checkpoint(&db, "bot-tc", "conv-tc", 61, true)
        .expect("estop readonly")
        .expect("existing cp returned");
    assert_eq!(estop_readonly.summary, cp.summary);
}

#[test]
fn priority_eviction_order_drops_earlier_summary_and_assistant_notes_before_constraints_and_failures()
 {
    let legacy_plain = (0..12)
        .map(|i| {
            format!(
                "[assistant #{i}]: legacy pre-p2 filler summary text {}",
                "x".repeat(80)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parsed_legacy = parse_structured_checkpoint(&legacy_plain);
    assert_eq!(parsed_legacy.earlier_summary.len(), 12);

    let mut messages = vec![
        CompactionMessage {
            seq: 1,
            role: "user".to_string(),
            content: "Goal: preserve high-priority constraints and failure anchors".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 2,
            role: "user".to_string(),
            content: "Constraint: MUST_SURVIVE_EARLY_USER_CONSTRAINT_SEQ_2".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 3,
            role: "assistant".to_string(),
            content: "Failure observed in test harness".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("call_p3".to_string()),
                kind: "tool_result".to_string(),
                tool_name: "cargo_test".to_string(),
                status: "failed".to_string(),
                error_code: Some("ERR_MUST_SURVIVE".to_string()),
                file_location: Some(
                    "server-rs/crates/af-desk-server/src/prompt_compaction.rs:99".to_string(),
                ),
                has_result: true,
            }],
        },
    ];
    for seq in 4..=20i64 {
        messages.push(CompactionMessage {
            seq,
            role: "assistant".to_string(),
            content: format!("ASSISTANT_NOTE_DROPPABLE_{seq} {}", "note ".repeat(20)),
            tool_events: Vec::new(),
        });
    }

    let compacted = compact_structured_checkpoint(Some(&legacy_plain), &messages, None, 1_100);
    let rendered = compacted.render_bounded(1_100);
    assert!(
        rendered.len() <= 1_100,
        "rendered len {} exceeded cap",
        rendered.len()
    );
    assert!(
        !rendered.contains(SECTION_EARLIER_SUMMARY),
        "R4 earlier summary must be evicted first: {rendered}"
    );
    assert!(
        !rendered.contains("ASSISTANT_NOTE_DROPPABLE_4"),
        "R3 assistant notes must be evicted before constraints/failures: {rendered}"
    );
    assert!(
        rendered.contains("MUST_SURVIVE_EARLY_USER_CONSTRAINT_SEQ_2"),
        "R1 user constraint must survive R4/R3 eviction: {rendered}"
    );
    assert!(
        rendered.contains("ERR_MUST_SURVIVE")
            && rendered.contains("server-rs/crates/af-desk-server/src/prompt_compaction.rs:99"),
        "R1 failure anchor must survive R4/R3 eviction: {rendered}"
    );

    let legacy_redacted = RedactedText::redact(&rendered);
    assert!(inspect_text_clean(legacy_redacted.as_str()).is_ok());
}
