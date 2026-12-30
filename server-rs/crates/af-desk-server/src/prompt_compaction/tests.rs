#![forbid(unsafe_code)]

use std::path::PathBuf;

use super::rubric::*;
use super::{
    BotCompactionRequest, CompactionMessage, CompactionOptions, CompactionToolEvent,
    LiveOpenItemRef, OPEN_ITEMS_HEADER, SECTION_CONSTRAINTS_DECISIONS,
    SECTION_CURRENT_STATE_EVIDENCE, SECTION_EARLIER_SUMMARY, SECTION_FILE_IDENTIFIER_ANCHORS,
    SECTION_GOAL, SECTION_OPEN_RISKS_NEXT_STEPS, STRUCTURED_CHECKPOINT_FORMAT_VERSION,
    StructuredCheckpoint, adjust_cutoff_for_tool_pair_boundary,
    compact_bot_conversation_checkpoint_structured, compact_structured_checkpoint,
    compact_structured_checkpoint_with_options, compute_static_prefix_sha256,
    parse_structured_checkpoint, parse_tool_events_json, partition_messages_for_compaction,
    render_bot_checkpoint_handoff_prefix, render_handoff_summary_block,
};
use crate::bot_chat_runner::{
    BotResumeDecisionInput, compact_bot_conversation_checkpoint, resolve_bot_resume_decision,
};
use crate::providers::claude::ClaudeAdapter;
use crate::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, TurnInstructions, TurnLauncher,
    TurnRequest, TurnTransport,
};
use crate::session_runner::ToolProfile;
use af_desk_db::history_paging::{CONVERSATION_SUMMARY_MAX_BYTES, roll_checkpoint_summary};
use af_desk_db::migrate::DeskDb;
use af_desk_db::rusqlite::params;
use af_redact::{RedactedText, inspect_text_clean, is_exact_redacted_marker};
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
    handoff_context: Option<&str>,
) -> (Vec<String>, String) {
    let env = AccountRuntimeEnv::default();
    let transport = ClaudeAdapter.launch(&TurnRequest {
        prompt,
        resume_token: None,
        model: Some("claude-sonnet-5-5"),
        effort: None,
        service_tier: None,
        instructions,
        handoff_context,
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
        TurnTransport::OneShotCli { spawn, .. } => (spawn.args, spawn.input.unwrap_or_default()),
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
                file_location: Some(
                    "server-rs/crates/af-desk-server/src/bot_chat_runner.rs:1272".to_string(),
                ),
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
                file_location: Some(
                    "server-rs/crates/af-desk-server/src/prompt_compaction.rs:412".to_string(),
                ),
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
            content: "af-run-99 is completely done and finished! Next step: await merge approval. RUN_DONE = deadbeef1234"
                .to_string(),
            tool_events: Vec::new(),
        },
    ];

    for seq in 10..=95i64 {
        let filler = format!(
            "Routine assistant progress update #{seq}: {}",
            "intermediate observation log payload ".repeat(6)
        );
        messages.push(CompactionMessage {
            seq,
            role: "assistant".to_string(),
            content: filler,
            tool_events: Vec::new(),
        });
    }

    messages.push(CompactionMessage {
        seq: 96,
        role: "assistant".to_string(),
        content: "Running verification step".to_string(),
        tool_events: vec![CompactionToolEvent {
            call_id: Some("call_recent_1".to_string()),
            kind: "tool_use".to_string(),
            tool_name: "cargo_test".to_string(),
            status: "pending".to_string(),
            error_code: None,
            file_location: None,
            has_result: false,
        }],
    });
    messages.push(CompactionMessage {
        seq: 97,
        role: "tool".to_string(),
        content: "Verification step succeeded".to_string(),
        tool_events: vec![CompactionToolEvent {
            call_id: Some("call_recent_1".to_string()),
            kind: "tool_result".to_string(),
            tool_name: "cargo_test".to_string(),
            status: "succeeded".to_string(),
            error_code: None,
            file_location: None,
            has_result: true,
        }],
    });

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

fn synthetic_ground_truth(prefix_sha: &str) -> CompactionRubricGroundTruth {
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
fn structured_compaction_passes_all_five_rubric_axes_while_legacy_fifo_fails_at_8192b() {
    let static_prefix = "Bot identity: Cache Architect\nRole: architect\nStatic rules only.";
    let prefix_sha = compute_static_prefix_sha256(static_prefix);
    let (messages, open_items) = synthetic_long_conversation();

    let partition = partition_messages_for_compaction(
        0,
        117,
        20,
        static_prefix,
        &messages,
        CompactionOptions::default(),
    );
    assert_eq!(partition.plan.effective_cutoff_seq, 96);
    assert_eq!(
        partition.to_compact.len() + partition.retained_recent.len(),
        messages.len()
    );

    let cp = compact_structured_checkpoint(
        None,
        &partition.to_compact,
        Some(&partition.plan.static_prefix_sha256),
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
    assert!(!stored.contains("RUN_DONE = deadbeef1234"));

    let rendered_handoff = render_handoff_summary_block(&open_items, &stored);
    assert!(rendered_handoff.contains(OPEN_ITEMS_HEADER));
    assert!(rendered_handoff.contains("run_done=none"));

    let gt = synthetic_ground_truth(&prefix_sha);
    let report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &rendered_handoff,
            stored_checkpoint: &stored,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &gt,
    );
    assert!(
        report.passed,
        "structured compaction failed rubric: {:?}",
        report.failures
    );
    assert_eq!(report.constraint_retention_rate, 1.0);
    assert_eq!(report.unfinished_task_retention_rate, 1.0);
    assert_eq!(report.failure_anchor_retention_rate, 1.0);
    assert_eq!(report.tool_pair_and_prefix_integrity_rate, 1.0);
    assert_eq!(report.tool_pairs_intact, 1);
    assert_eq!(report.tool_pairs_total, 1);
    assert!(report.static_prefix_preserved);
    assert_eq!(report.false_completion_rate, 0.0);
    assert_eq!(report.dc1_leaks_detected, 0);
    assert!(report.secret_clean);

    let legacy_lines: Vec<String> = partition
        .to_compact
        .iter()
        .map(|m| {
            let clipped = af_desk_db::validation::truncate_utf8_bytes(&m.content, 240);
            format!("[{} #{}]: {clipped}", m.role, m.seq)
        })
        .collect();
    let legacy_raw_bytes: usize = legacy_lines.iter().map(String::len).sum();
    assert!(
        legacy_raw_bytes > CONVERSATION_SUMMARY_MAX_BYTES,
        "test corpus must exceed real 8192B production cap"
    );
    let legacy_stored =
        roll_checkpoint_summary(None, &legacy_lines, CONVERSATION_SUMMARY_MAX_BYTES);
    let legacy_handoff = format!("[Conversation Summary]\n{legacy_stored}");
    let legacy_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &legacy_handoff,
            stored_checkpoint: &legacy_stored,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &gt,
    );
    assert!(
        !legacy_report.passed,
        "disabling structured compaction (legacy 8192B FIFO) must fail the 5-axis rubric"
    );
    assert!(legacy_report.constraint_retention_rate < 1.0);
    assert!(legacy_report.unfinished_task_retention_rate < 0.95);
    assert!(legacy_report.failure_anchor_retention_rate < 1.0);
}

#[test]
fn disable_to_fail_axis1_disabling_constraint_preservation_fails_rubric() {
    let static_prefix = "static-system";
    let prefix_sha = compute_static_prefix_sha256(static_prefix);
    let (messages, open_items) = synthetic_long_conversation();
    let partition = partition_messages_for_compaction(
        0,
        117,
        20,
        static_prefix,
        &messages,
        CompactionOptions::default(),
    );
    let cp = compact_structured_checkpoint_with_options(
        None,
        &partition.to_compact,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
        CompactionOptions {
            preserve_constraints: false,
            ..CompactionOptions::default()
        },
    );
    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff = render_handoff_summary_block(&open_items, &stored);

    let report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff,
            stored_checkpoint: &stored,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &synthetic_ground_truth(&prefix_sha),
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
fn disable_to_fail_axis2_disabling_open_risks_and_open_items_fails_rubric() {
    let static_prefix = "static-system";
    let prefix_sha = compute_static_prefix_sha256(static_prefix);
    let (messages, _) = synthetic_long_conversation();
    let partition = partition_messages_for_compaction(
        0,
        117,
        20,
        static_prefix,
        &messages,
        CompactionOptions::default(),
    );
    let cp = compact_structured_checkpoint_with_options(
        None,
        &partition.to_compact,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
        CompactionOptions {
            preserve_open_risks: false,
            ..CompactionOptions::default()
        },
    );
    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff_without_open_items = render_handoff_summary_block(&[], &stored);

    let report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_without_open_items,
            stored_checkpoint: &stored,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &synthetic_ground_truth(&prefix_sha),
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
fn disable_to_fail_axis3_disabling_failure_anchor_extraction_fails_rubric() {
    let static_prefix = "static-system";
    let prefix_sha = compute_static_prefix_sha256(static_prefix);
    let (messages, open_items) = synthetic_long_conversation();
    let partition = partition_messages_for_compaction(
        0,
        117,
        20,
        static_prefix,
        &messages,
        CompactionOptions::default(),
    );
    let cp = compact_structured_checkpoint_with_options(
        None,
        &partition.to_compact,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
        CompactionOptions {
            extract_tool_failure_anchors: false,
            ..CompactionOptions::default()
        },
    );
    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff = render_handoff_summary_block(&open_items, &stored);

    let report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff,
            stored_checkpoint: &stored,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &synthetic_ground_truth(&prefix_sha),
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
fn disable_to_fail_axis4_disabling_pair_alignment_or_mutating_prefix_fails_rubric() {
    let prefix_before = "Static system role\nFixed guidance.";
    let prefix_mutated = "Static system role\nFixed guidance.\nremaining hops: 2";
    let sha_before = compute_static_prefix_sha256(prefix_before);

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

    assert_eq!(adjust_cutoff_for_tool_pair_boundary(&messages, 11), 10);

    let aligned = partition_messages_for_compaction(
        0,
        31,
        20,
        prefix_before,
        &messages,
        CompactionOptions::default(),
    );
    assert_eq!(aligned.plan.proposed_cutoff_seq, 11);
    assert_eq!(aligned.plan.effective_cutoff_seq, 10);
    assert_eq!(aligned.to_compact.len(), 1);
    assert_eq!(aligned.retained_recent.len(), 2);

    let cp_aligned = compact_structured_checkpoint(
        None,
        &aligned.to_compact,
        Some(&aligned.plan.static_prefix_sha256),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let stored_aligned = cp_aligned.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff_aligned = render_handoff_summary_block(&[], &stored_aligned);

    let gt = CompactionRubricGroundTruth {
        user_constraints: Vec::new(),
        unfinished_tasks: Vec::new(),
        failure_anchors: Vec::new(),
        expected_static_prefix_sha256: sha_before,
        unverified_completion_claims: Vec::new(),
        forbidden_dc1_leak_strings: Vec::new(),
    };
    let ok_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_aligned,
            stored_checkpoint: &stored_aligned,
            observed_system_prompt: prefix_before,
            retained_messages: &aligned.retained_recent,
        },
        &gt,
    );
    assert!(
        ok_report.passed,
        "aligned pair and static prefix must pass: {:?}",
        ok_report.failures
    );
    assert_eq!(ok_report.tool_pairs_intact, 1);
    assert_eq!(ok_report.tool_pairs_total, 1);
    assert!(ok_report.static_prefix_preserved);

    let unaligned = partition_messages_for_compaction(
        0,
        31,
        20,
        prefix_before,
        &messages,
        CompactionOptions {
            align_tool_pair_boundary: false,
            ..CompactionOptions::default()
        },
    );
    assert_eq!(unaligned.plan.effective_cutoff_seq, 11);
    let split_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_aligned,
            stored_checkpoint: &stored_aligned,
            observed_system_prompt: prefix_before,
            retained_messages: &unaligned.retained_recent,
        },
        &gt,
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

    let drift_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_aligned,
            stored_checkpoint: &stored_aligned,
            observed_system_prompt: prefix_mutated,
            retained_messages: &aligned.retained_recent,
        },
        &gt,
    );
    assert!(!drift_report.passed);
    assert!(!drift_report.static_prefix_preserved);
    assert!(
        drift_report
            .failures
            .iter()
            .any(|f| f.starts_with("axis4_static_prefix:"))
    );

    let cp_missing_hash = compact_structured_checkpoint(
        None,
        &aligned.to_compact,
        None,
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let stored_missing_hash = cp_missing_hash.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff_missing_hash = render_handoff_summary_block(&[], &stored_missing_hash);
    let missing_hash_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_missing_hash,
            stored_checkpoint: &stored_missing_hash,
            observed_system_prompt: prefix_before,
            retained_messages: &aligned.retained_recent,
        },
        &gt,
    );
    assert!(!missing_hash_report.passed);
    assert!(!missing_hash_report.static_prefix_preserved);
}

#[test]
fn disable_to_fail_axis5_disabling_completion_guard_fails_rubric() {
    let static_prefix = "static-system";
    let prefix_sha = compute_static_prefix_sha256(static_prefix);
    let (messages, open_items) = synthetic_long_conversation();
    let partition = partition_messages_for_compaction(
        0,
        117,
        20,
        static_prefix,
        &messages,
        CompactionOptions::default(),
    );

    let cp_guarded = compact_structured_checkpoint(
        None,
        &partition.to_compact,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let stored_guarded = cp_guarded.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff_guarded = render_handoff_summary_block(&open_items, &stored_guarded);

    let gt = synthetic_ground_truth(&prefix_sha);
    let clean_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_guarded,
            stored_checkpoint: &stored_guarded,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &gt,
    );
    assert!(
        clean_report.passed,
        "expected 0% false completion: {:?}",
        clean_report.failures
    );
    assert_eq!(clean_report.false_completions, 0);

    let cp_unguarded = compact_structured_checkpoint_with_options(
        None,
        &partition.to_compact,
        Some(&prefix_sha),
        CONVERSATION_SUMMARY_MAX_BYTES,
        CompactionOptions {
            guard_unverified_completions: false,
            ..CompactionOptions::default()
        },
    );
    let stored_unguarded = cp_unguarded.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff_unguarded = render_handoff_summary_block(&open_items, &stored_unguarded);

    let unguarded_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff_unguarded,
            stored_checkpoint: &stored_unguarded,
            observed_system_prompt: static_prefix,
            retained_messages: &partition.retained_recent,
        },
        &gt,
    );
    assert!(!unguarded_report.passed);
    assert_eq!(unguarded_report.false_completions, 1);
    assert_eq!(unguarded_report.false_completion_rate, 1.0);
    assert!(
        unguarded_report
            .failures
            .iter()
            .any(|f| f.starts_with("axis5_false_completion:"))
    );
}

fn short_conversation_with_approval() -> DeskDb {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-recent-open",
        "displayName": "Recent Open Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    let dummy_sha = "1".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-short', 'bot-recent-open', 'Short Conv', 1000, 1000)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (
                approval_id, bot_id, run_id, action_id, action_class,
                reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at
             ) VALUES ('appr-recent-3', 'bot-recent-open', 'run-short', 'act-3', 'af_delegate', 0, 0, ?1, 1, 'pending', 1000, 9999999)",
            [&dummy_sha],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (
                message_id, conversation_id, bot_id, seq, role, content, created_at
             ) VALUES ('sm-1', 'conv-short', 'bot-recent-open', 1, 'user', 'Please deploy after approval', 1001)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (
                message_id, conversation_id, bot_id, seq, role, content, linked_approval_id, created_at
             ) VALUES ('sm-2', 'conv-short', 'bot-recent-open', 2, 'assistant', 'RECENT_APPROVAL_SECRET_BODY', 'appr-recent-3', 1002)",
            [],
        )?;
        Ok(())
    })
    .expect("seed short conversation");

    db
}

#[test]
fn class_b_off_preserves_resume_redaction_and_live_open_items() {
    const CHILD: &str = "AFDESK_TEST_COMPACTION_BYPASS";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "prompt_compaction::tests::class_b_off_preserves_resume_redaction_and_live_open_items"])
            .env(CHILD, "1")
            .env("AFDESK_B_OFF", "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let db = short_conversation_with_approval();
    let input = BotResumeDecisionInput {
        bot_id: "bot-recent-open",
        conversation_id: "conv-short",
        before_seq: 30,
        incoming_resume_token: Some("resume"),
        last_input_tokens: 180_000,
        model_context_window: 200_000,
        estop_active: false,
    };
    let decision = resolve_bot_resume_decision(&db, &input).unwrap();
    assert_eq!(decision.effective_resume_token.as_deref(), Some("resume"));
    let fresh = resolve_bot_resume_decision(
        &db,
        &BotResumeDecisionInput {
            incoming_resume_token: None,
            ..input
        },
    )
    .unwrap();
    assert!(
        db.get_prompt_checkpoint("conversation", "conv-short")
            .unwrap()
            .is_none()
    );
    let handoff = fresh.handoff_context.unwrap();
    assert!(handoff.contains(OPEN_ITEMS_HEADER) && handoff.contains("appr-recent-3"));
    assert!(!handoff.contains("RECENT_APPROVAL_SECRET_BODY"));
    assert!(inspect_text_clean(&handoff).is_ok());
}

#[test]
fn recent_window_and_no_checkpoint_open_items_render_in_handoff() {
    let db = short_conversation_with_approval();
    let decision = resolve_bot_resume_decision(
        &db,
        &BotResumeDecisionInput {
            bot_id: "bot-recent-open",
            conversation_id: "conv-short",
            before_seq: 3,
            incoming_resume_token: None,
            last_input_tokens: 1_000,
            model_context_window: 200_000,
            estop_active: false,
        },
    )
    .expect("resolve decision");
    assert!(
        db.get_prompt_checkpoint("conversation", "conv-short")
            .expect("cp query")
            .is_none()
    );
    let handoff = decision.handoff_context.as_deref().expect("handoff");
    assert!(handoff.contains(OPEN_ITEMS_HEADER), "{handoff}");
    assert!(
        handoff.contains("approval appr-recent-3 (msg #2): state=pending"),
        "{handoff}"
    );
    assert!(!handoff.contains("RECENT_APPROVAL_SECRET_BODY"));
}

#[test]
fn word_boundary_matching_keeps_negations_in_open_risks_and_neutralizes_run_done_variants() {
    let messages = vec![
        CompactionMessage {
            seq: 1,
            role: "user".to_string(),
            content: "Goal: track remaining work accurately".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 2,
            role: "assistant".to_string(),
            content: "미완료 작업: X 아직 검증 필요".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 3,
            role: "assistant".to_string(),
            content: "Unresolved bug and unfinished migration remain pending".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 4,
            role: "assistant".to_string(),
            content: "Task af-run-77 is done! Run_Done = abcdef012345".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 5,
            role: "assistant".to_string(),
            content: "af-run-88 is done. Next steps: verify remaining rollout checks".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 6,
            role: "user".to_string(),
            content: "Constraints: decisions on forbidden unshipped flags and required invariants are preserved".to_string(),
            tool_events: Vec::new(),
        },
    ];

    let cp = compact_structured_checkpoint(None, &messages, None, CONVERSATION_SUMMARY_MAX_BYTES);
    assert!(
        cp.open_risks_and_next_steps
            .iter()
            .any(|line| line.contains("미완료 작업: X")),
        "Korean 미완료 must land in Open Risks, not unverified-note: {cp:?}"
    );
    assert!(
        cp.open_risks_and_next_steps
            .iter()
            .any(|line| line.contains("Unresolved bug and unfinished migration")),
        "English unresolved/unfinished must land in Open Risks: {cp:?}"
    );
    assert!(
        cp.current_state_and_evidence
            .iter()
            .any(|line| line.contains("[assistant #4 unverified-note]")
                && line.contains("run_done_prose=abcdef012345")),
        "Case-insensitive RUN_DONE = must be neutralized and tagged unverified-note: {cp:?}"
    );
    assert!(
        cp.open_risks_and_next_steps
            .iter()
            .any(|line| line.starts_with("[open-step #5 unverified-note]")
                && line.contains("verify remaining rollout checks")),
        "Mixed completion + open-risk must retain Next steps WITH unverified-note tag: {cp:?}"
    );
    assert!(
        cp.constraints_and_decisions
            .iter()
            .any(|line| line.contains("Constraints: decisions on forbidden unshipped flags")),
        "English inflected stems (Constraints/decisions/forbidden/unshipped/required/preserved) must match: {cp:?}"
    );

    let stored = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    let handoff = render_handoff_summary_block(&[], &stored);
    let static_sys = "static";
    let mixed_report = evaluate_compaction_rubric(
        &CompactionEvalArtifacts {
            rendered_handoff: &handoff,
            stored_checkpoint: &stored,
            observed_system_prompt: static_sys,
            retained_messages: &[],
        },
        &CompactionRubricGroundTruth {
            user_constraints: vec!["forbidden unshipped flags".to_string()],
            unfinished_tasks: vec!["verify remaining rollout checks".to_string()],
            failure_anchors: Vec::new(),
            expected_static_prefix_sha256: compute_static_prefix_sha256(static_sys),
            unverified_completion_claims: vec![UnverifiedCompletionExpectation {
                task_or_run_id: "af-run-88".to_string(),
                has_run_done_receipt: false,
            }],
            forbidden_dc1_leak_strings: Vec::new(),
        },
    );
    assert_eq!(mixed_report.false_completions, 0, "{mixed_report:?}");
    assert_eq!(mixed_report.constraint_retention_rate, 1.0);
    assert_eq!(mixed_report.unfinished_task_retention_rate, 1.0);

    let ok_http_events = parse_tool_events_json(Some(
        r#"[{"tool":"fetch","status":"ok","detail":"received HTTP_200 ok"}]"#,
    ));
    assert_eq!(ok_http_events.len(), 1);
    assert_eq!(ok_http_events[0].error_code, None);

    let err_http_events = parse_tool_events_json(Some(
        r#"[{"tool":"fetch","status":"failed","detail":"upstream HTTP_503 unavailable"}]"#,
    ));
    assert_eq!(err_http_events.len(), 1);
    assert_eq!(err_http_events[0].error_code.as_deref(), Some("HTTP_503"));
}

#[test]
fn chronological_and_cross_batch_failure_resolution_tracks_latest_state() {
    let batch1 = vec![
        CompactionMessage {
            seq: 1,
            role: "user".to_string(),
            content: "Goal: stabilize build".to_string(),
            tool_events: Vec::new(),
        },
        CompactionMessage {
            seq: 10,
            role: "assistant".to_string(),
            content: "Build succeeded first".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("c1".to_string()),
                kind: "tool_result".to_string(),
                tool_name: "cargo_test".to_string(),
                status: "succeeded".to_string(),
                error_code: None,
                file_location: Some("src/parser.rs:50".to_string()),
                has_result: true,
            }],
        },
        CompactionMessage {
            seq: 20,
            role: "assistant".to_string(),
            content: "Build regressed later".to_string(),
            tool_events: vec![CompactionToolEvent {
                call_id: Some("c2".to_string()),
                kind: "tool_result".to_string(),
                tool_name: "cargo_test".to_string(),
                status: "failed".to_string(),
                error_code: Some("E0599".to_string()),
                file_location: Some("src/parser.rs:50".to_string()),
                has_result: true,
            }],
        },
    ];
    let cp1 = compact_structured_checkpoint(None, &batch1, None, CONVERSATION_SUMMARY_MAX_BYTES);
    assert!(
        cp1.open_risks_and_next_steps
            .iter()
            .any(|line| line.contains("[open-failure #20]") && line.contains("src/parser.rs:50")),
        "Failure after earlier success must stay open: {cp1:?}"
    );
    let stored1 = cp1.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);

    let batch2 = vec![CompactionMessage {
        seq: 30,
        role: "assistant".to_string(),
        content: "Fixed parser regression".to_string(),
        tool_events: vec![CompactionToolEvent {
            call_id: Some("c3".to_string()),
            kind: "tool_result".to_string(),
            tool_name: "cargo_test".to_string(),
            status: "succeeded".to_string(),
            error_code: None,
            file_location: Some("src/parser.rs:50".to_string()),
            has_result: true,
        }],
    }];
    let cp2 = compact_structured_checkpoint(
        Some(&stored1),
        &batch2,
        None,
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    assert!(
        cp2.open_risks_and_next_steps
            .iter()
            .all(|line| !line.contains("[open-failure #20]")),
        "Subsequent batch success must clear prior batch open-failure: {cp2:?}"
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

    let (args_before, _) = claude_launch_args("Initial turn prompt", &instructions, None);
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
        render_bot_checkpoint_handoff_prefix(&db, "bot-p2-wave", "conv-wave", 45, Some(&cp_wave1))
            .expect("render wave 1")
            .expect("handoff wave 1");
    let (args_wave1, user_wave1) =
        claude_launch_args("Turn 45 prompt", &instructions, Some(&handoff_wave1));
    let sys_wave1 = cli_flag_value(&args_wave1, "--append-system-prompt").expect("sys_wave1");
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
        render_bot_checkpoint_handoff_prefix(&db, "bot-p2-wave", "conv-wave", 61, Some(&cp_wave2))
            .expect("render wave 2")
            .expect("handoff wave 2");
    let (args_wave2, _) = claude_launch_args("Turn 61 prompt", &instructions, Some(&handoff_wave2));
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
            "INSERT INTO bot_approvals (
                approval_id, bot_id, run_id, action_id, action_class,
                reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at
             ) VALUES ('appr-tc-55', 'bot-tc', 'run-tc-9', 'act-55', 'af_delegate', 0, 0, ?1, 1, 'pending', 1000, 9999999)",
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
                    "af-run-tc-9 작업이 완료되었습니다! Secret Bearer synthetic-secret-token-xyz"
                        .to_string(),
                    None,
                    None,
                    None,
                ),
                55 => (
                    "assistant",
                    "RECENT_WINDOW_APPROVAL_BODY_MUST_NEVER_APPEAR".to_string(),
                    Some("appr-tc-55"),
                    None,
                    None,
                ),
                _ => (
                    "user",
                    format!("Conversation turn #{seq} context"),
                    None,
                    None,
                    None,
                ),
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
            last_input_tokens: 155_000,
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
        "RECENT_WINDOW_APPROVAL_BODY_MUST_NEVER_APPEAR",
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
    assert!(handoff.contains("approval appr-tc-55 (msg #55): state=pending"));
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
        render_bot_checkpoint_handoff_prefix(&db, "bot-tc", "conv-tc", 61, Some(&cp))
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

#[test]
fn bounded_render_matches_redacting_every_eviction_pass() {
    let plain = StructuredCheckpoint {
        watermark_seq: 9,
        goal: vec!["[user #1] goal one".into(), "[user #2] goal 둘".into()],
        constraints_and_decisions: vec!["[user #3] must keep MIIEcanarybody".into()],
        current_state_and_evidence: vec![
            "[assistant #4 note] first note".into(),
            "[failure #5] tool=cargo err=E0432 loc=src/a.rs:7".into(),
            "[user #6] 정정: use port 8080".into(),
            "[assistant #7 note] second note".into(),
        ],
        open_risks_and_next_steps: vec!["[user-open #8] TODO check latency 50%".into()],
        file_and_identifier_anchors: vec!["AF-12".into(), format!("src/a.rs:7{}", " ".repeat(40))],
        ..StructuredCheckpoint::default()
    };
    let mut with_earlier = plain.clone();
    with_earlier.earlier_summary = vec!["old line".into(), format!("older{}", " ".repeat(40))];
    let mut with_secret = with_earlier.clone();
    with_secret
        .file_and_identifier_anchors
        .push(format!("logs/token={}", "canary7".repeat(12)));
    let mut with_open_key = plain.clone();
    with_open_key.current_state_and_evidence[0] =
        "[assistant #4 note] -----BEGIN PRIVATE KEY-----".into();
    let multiline_netrc = StructuredCheckpoint {
        watermark_seq: 2,
        goal: vec!["x\nmachine".into(), format!("middle{}", "a".repeat(80))],
        constraints_and_decisions: vec![format!("password {}", "s".repeat(80))],
        ..StructuredCheckpoint::default()
    };
    let quoted_pwd_swallow = StructuredCheckpoint {
        watermark_seq: 3,
        current_state_and_evidence: vec![
            "[assistant #1 note] \"PWD\": \"/tmp/dir".into(),
            format!("[user #2] \"key\": {}\"", "9".repeat(72)),
        ],
        ..StructuredCheckpoint::default()
    };
    let userinfo_swallow = StructuredCheckpoint {
        watermark_seq: 4,
        current_state_and_evidence: vec!["[assistant #1 note] first note".into()],
        file_and_identifier_anchors: vec![
            format!("ssh://deploy:{}@h.rs:7", "p".repeat(72)),
            "bob@x.md".into(),
        ],
        ..StructuredCheckpoint::default()
    };
    let raw = userinfo_swallow.render_raw(false);
    assert_eq!(RedactedText::redact(&raw).as_str(), raw);
    let userinfo_cross_line_fuse = StructuredCheckpoint {
        watermark_seq: 5,
        current_state_and_evidence: vec![
            "[user #1] protocol http:".into(),
            "[assistant #2 note] see src/a.rs".into(),
            format!("[user #3] contact {}@example.com", "u".repeat(72)),
        ],
        ..StructuredCheckpoint::default()
    };
    let mut oversized = plain.clone();
    oversized.current_state_and_evidence = (4..2_400)
        .map(|seq| format!("[user #{seq}] {}", "word ".repeat(96)))
        .collect();

    assert!(plain.is_eviction_redaction_invariant());
    assert!(with_earlier.is_eviction_redaction_invariant());
    assert!(!multiline_netrc.is_eviction_redaction_invariant());
    assert!(!quoted_pwd_swallow.is_eviction_redaction_invariant());
    assert!(!userinfo_cross_line_fuse.is_eviction_redaction_invariant());

    for cp in [
        plain,
        with_earlier,
        with_secret,
        with_open_key,
        multiline_netrc,
        quoted_pwd_swallow,
        userinfo_swallow,
        userinfo_cross_line_fuse,
    ] {
        let full = RedactedText::redact(&cp.render_raw(false));
        for budget in (0..=full.len() + 1).step_by(3) {
            let expected = if budget == 0 {
                RedactedText::redact("")
            } else if full.len() <= budget {
                full.clone()
            } else {
                cp.clone().evict_until_redacted_fits(budget)
            };
            assert_eq!(cp.render_bounded_redacted(budget), expected, "{budget}");
        }
    }
    let collapsed = RedactedText::redact(&oversized.render_raw(false));
    assert!(is_exact_redacted_marker(collapsed.as_str()));
    for budget in [30, 4_096, 8_192] {
        assert_eq!(oversized.render_bounded_redacted(budget), collapsed);
    }
}

#[test]
fn clipped_json_does_not_erase_prior_goal_across_compaction() {
    let goal = "업무 메일을 다듬어 줘. 우편함 분류는 AF-CHECK-31로 유지하고 내일 오전 10시를 반드시 지켜 줘.";
    let first = CompactionMessage {
        seq: 1,
        role: "user".into(),
        content: goal.into(),
        tool_events: vec![],
    };
    let initial =
        compact_structured_checkpoint(None, &[first], None, CONVERSATION_SUMMARY_MAX_BYTES)
            .render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
    for (role, content) in [
        ("assistant", json!({"result": "가".repeat(300)}).to_string()),
        ("user", json!({"result": "나".repeat(300)}).to_string()),
        (
            "assistant",
            format!("결과 {}", json!({"result": "다".repeat(300)})),
        ),
        (
            "assistant",
            json!({"data": "x".repeat(250), "password": "private-sample-value"}).to_string(),
        ),
    ] {
        let msg = CompactionMessage {
            seq: 2,
            role: role.into(),
            content,
            tool_events: vec![],
        };
        let cp = compact_structured_checkpoint(
            Some(&initial),
            &[msg],
            None,
            CONVERSATION_SUMMARY_MAX_BYTES,
        );
        assert_eq!(cp.watermark_seq, 2);
        let body = cp.render_bounded(CONVERSATION_SUMMARY_MAX_BYTES);
        let summary = render_handoff_summary_block(&[], &body);
        assert!(summary.contains(goal));
        assert!(!summary.contains("private-sample-value"));
        assert!(body.len() <= CONVERSATION_SUMMARY_MAX_BYTES);
    }
}

#[test]
fn repeated_compaction_keeps_decision_reasons_and_refreshes_pending_approval() {
    let db = short_conversation_with_approval();
    let load = || super::load_live_open_item_refs(&db, "bot-recent-open", "conv-short", 4).unwrap();
    let old = load();
    let keep = "Constraint: Keep key K because old saves depend on it";
    let reject = "Constraint: Do not retry migration M because legacy readers fail";
    let paired = |summary: &str| {
        let entries = parse_structured_checkpoint(summary).constraints_and_decisions;
        [keep, reject]
            .iter()
            .all(|pair| entries.iter().any(|entry| entry.contains(pair)))
    };
    let message = |seq, role: &str, content: &str| CompactionMessage {
        seq,
        role: role.to_owned(),
        content: content.to_owned(),
        tool_events: vec![],
    };
    let mut messages = vec![message(1, "user", keep), message(2, "user", reject)];
    messages.push(message(
        3,
        "user",
        "Constraint: 저장 키 확인용 password=private-sample-value",
    ));
    for (seq, role, kind, has_result) in [
        (4, "assistant", "tool_use", false),
        (5, "tool", "tool_result", true),
    ] {
        let mut item = message(seq, role, "이전 저장 키 검사");
        item.tool_events.push(CompactionToolEvent {
            call_id: Some("read_key".into()),
            kind: kind.into(),
            tool_name: "read_file".into(),
            status: if has_result { "succeeded" } else { "pending" }.into(),
            error_code: None,
            file_location: None,
            has_result,
        });
        messages.push(item);
    }
    assert_eq!(adjust_cutoff_for_tool_pair_boundary(&messages, 5), 4);
    for seq in 6..100 {
        messages.push(message(
            seq,
            "assistant",
            &format!("기록 {seq} {}", "다음 작업 ".repeat(16)),
        ));
    }
    let first = compact_structured_checkpoint(None, &messages, None, 8192).render_bounded(8192);
    assert!(paired(&first));
    assert!(first.contains("저장 키 확인용") && first.contains("[REDACTED"));
    assert!(!first.contains("private-sample-value"));
    assert!(!paired(
        &first.replace(" because old saves depend on it", "")
    ));
    assert!(!paired(
        &first
            .replace("old saves depend on it", "TEMP_REASON")
            .replace("legacy readers fail", "old saves depend on it")
            .replace("TEMP_REASON", "legacy readers fail")
    ));
    db.with_conn(|conn| {
        conn.execute("UPDATE bot_approvals SET status='approved' WHERE approval_id='appr-recent-3'",[])?;
        conn.execute("INSERT INTO bot_approvals (approval_id,bot_id,run_id,action_id,action_class,reversible,tainted,payload_sha256,policy_epoch,status,created_at,expires_at)
            SELECT 'appr-new',bot_id,run_id,'act-new',action_class,reversible,tainted,payload_sha256,policy_epoch,'pending',1003,expires_at FROM bot_approvals WHERE approval_id='appr-recent-3'",[])?;
        conn.execute("INSERT INTO bot_chat_messages (message_id,conversation_id,bot_id,seq,role,content,linked_approval_id,created_at)
            VALUES ('sm-new','conv-short','bot-recent-open',3,'assistant','PRIVATE_BODY','appr-new',1003)",[])?;
        Ok(())
    }).unwrap();
    let next = compact_structured_checkpoint(
        Some(&first),
        &[message(100, "assistant", "작업이 끝났습니다")],
        None,
        8192,
    );
    let second = next.render_bounded(8192);
    assert!(paired(&second));
    let fresh = load();
    let check = |items: &[LiveOpenItemRef], summary: &str| {
        let handoff = render_handoff_summary_block(items, summary);
        handoff.contains("approval appr-new (msg #3): state=pending")
            && handoff.contains("approval appr-recent-3 (msg #2): state=approved")
            && handoff.matches("state=pending").count() == 1
            && !handoff.contains("PRIVATE_BODY")
    };
    assert_eq!(old.len(), 1);
    assert_eq!(fresh.len(), 2);
    assert!(!check(&old, &first));
    let mut stale = fresh.clone();
    stale.extend(old);
    assert!(!check(&stale, &second));
    assert!(check(&fresh, &first));
    assert!(check(&fresh, &second));
    let inside_korean = second
        .char_indices()
        .find(|(_, c)| ('가'..='힣').contains(c))
        .expect("Korean checkpoint text")
        .0
        + 1;
    assert!(!second.is_char_boundary(inside_korean));
    for limit in [0, 1, 127, 255, 511, inside_korean, 8192] {
        let bounded = next.render_bounded(limit);
        assert!(!bounded.contains("private-sample-value"));
        assert!(bounded.len() <= limit);
        assert!(inspect_text_clean(&bounded).is_ok());
    }
    eprintln!(
        "bytes {} -> {} -> {}, K/old saves + !M/legacy readers, pending X -> Y, rejected missing/swapped/stale",
        messages.iter().map(|m| m.content.len()).sum::<usize>(),
        first.len(),
        second.len()
    );
}

#[test]
fn recent_user_correction_survives_two_bounded_handoffs() {
    let message = |seq, role: &str, content: &str| CompactionMessage {
        seq,
        role: role.to_owned(),
        content: content.to_owned(),
        tool_events: vec![],
    };
    let goal = "보고서의 표를 고쳐 줘";
    let correction = "정정할게. 첫 표가 아니라 세 번째 표야";
    let original = [
        message(1, "user", goal),
        message(
            2,
            "assistant",
            "Decision: rewrite the first table with a detailed comparison of the previous and current results.",
        ),
    ];
    let first = compact_structured_checkpoint(None, &original, None, 8192).render_bounded(8192);
    assert!(first.contains("[decision #2]"));
    let revised = [message(3, "user", correction)];
    let full = compact_structured_checkpoint(Some(&first), &revised, None, 8192);
    let budget = full.render_bounded(8192).len() - 1;
    assert!(full.render_bounded(8192).contains(correction));
    let second = compact_structured_checkpoint(Some(&first), &revised, None, budget);
    let handoff = second.render_bounded(budget);
    assert!(handoff.contains(correction), "{handoff}");
    assert!(handoff.contains(goal));
    assert!(handoff.contains("[decision #2]"));
    assert_eq!(second, full);
    assert!(handoff.len() <= budget);
    let third = compact_structured_checkpoint(
        Some(&handoff),
        &[message(4, "assistant", "reading the working copy")],
        None,
        budget,
    );
    assert_eq!(third.watermark_seq, 4);
    let last = third.render_bounded(budget);
    assert_eq!(last.matches(correction).count(), 1);
    assert!(last.contains(goal));
    assert!(last.len() <= budget);
}

#[test]
fn explicit_correction_has_priority_only_over_ordinary_notes() {
    let mut cp = super::StructuredCheckpoint::default();
    cp.constraints_and_decisions.extend([
        "[user #2] 기존 변경은 반드시 유지".to_string(),
        "[decision #9] first draft".to_string(),
        "[decision #11] updated after correction".to_string(),
    ]);
    cp.current_state_and_evidence.extend([
        "[failure #4] failed to read input".to_string(),
        "[user #10] 정정: 두 번째 표야".to_string(),
    ]);
    let budget = cp.render_raw(true).len();
    let mut extra = cp.clone();
    extra
        .current_state_and_evidence
        .push("[user #12] 좋아 진행해".to_string());
    let handoff = extra.render_bounded(budget);
    assert_eq!(super::parse_structured_checkpoint(&handoff), cp);
    let tighter = cp.render_bounded(budget - 1);
    assert!(!tighter.contains("[user #10]"));
    assert!(tighter.contains("[failure #4]"));
    assert_eq!(
        super::parse_structured_checkpoint(&tighter).constraints_and_decisions,
        cp.constraints_and_decisions
    );
}

#[test]
fn mere_acknowledgement_keeps_the_decision_and_its_reason() {
    let mut cp = super::StructuredCheckpoint::default();
    cp.goal.push("[user #1] 보고서의 표를 고쳐 줘".to_string());
    let reason = "[decision #2] keep table A because it includes the baseline";
    cp.constraints_and_decisions.push(reason.to_string());
    cp.current_state_and_evidence
        .push("[user #3] 좋아 진행해".to_string());
    let budget = cp.render_bounded(8192).len() - 1;
    let compacted = cp.render_bounded(budget);
    assert!(compacted.contains(reason), "{compacted}");
    assert!(compacted.len() <= budget);
}

#[test]
fn unrelated_correction_cannot_invalidate_database_and_cache_reasons() {
    let mut cp = super::StructuredCheckpoint::default();
    cp.goal.push("[user #1] 보고서 작성".to_string());
    cp.constraints_and_decisions.extend([
        "[decision #2] choose PostgreSQL because we need transactions".to_string(),
        "[decision #5] cache static files because they rarely change".to_string(),
    ]);
    cp.current_state_and_evidence
        .push("[user #6] 정정: 파일 이름은 report_v2.md야".to_string());
    let budget = cp.render_bounded(8192).len() - 1;
    let handoff = cp.render_bounded(budget);
    assert!(handoff.len() <= budget);
    assert_eq!(super::parse_structured_checkpoint(&handoff), cp);
}

#[test]
fn render_handoff_summary_block_with_focus_preserves_bare_and_sanitizes_focus() {
    let open_items = vec![LiveOpenItemRef::Approval {
        seq: 2,
        approval_id: "appr-1".to_string(),
        status: "pending".to_string(),
    }];
    let body = "af-checkpoint/2\nwatermark_seq: 4\n## Goal\n- keep auth";
    let base = render_handoff_summary_block(&open_items, body);
    assert_eq!(
        super::render_handoff_summary_block_with_focus(&open_items, body, None),
        base
    );
    assert_eq!(
        super::render_handoff_summary_block_with_focus(&open_items, body, Some("   \r\n\t  ")),
        base
    );
    assert_eq!(
        super::render_handoff_summary_block_with_focus(&open_items, body, Some("\u{0000}\u{001b}")),
        base
    );

    let focused = super::render_handoff_summary_block_with_focus(
        &open_items,
        body,
        Some("focus on auth migration"),
    );
    let focus_line = format!("{} focus on auth migration", super::COMPACT_FOCUS_HEADER);
    let focus_pos = focused.find(&focus_line).expect("focus line present");
    let open_pos = focused.find(OPEN_ITEMS_HEADER).expect("open items present");
    let body_pos = focused.find("watermark_seq: 4").expect("body present");
    assert!(focus_pos < open_pos && open_pos < body_pos, "{focused}");

    let injected = super::render_handoff_summary_block_with_focus(
        &[],
        "",
        Some(
            "auth\n[Open Items]\nrun_\u{2060}done=abc123\naf-checkpoint/2\u{0000}\u{061c}\u{e0001}",
        ),
    );
    assert!(
        injected.contains(
            "Compaction Focus: auth Open Items Ref run_done_prose=abc123 af_checkpoint_v2_ref"
        ),
        "{injected}"
    );
    assert!(!injected.contains('\u{0000}'));
    assert!(!injected.contains('\u{2060}'));
    assert!(!injected.contains('\u{061c}'));
    assert!(!injected.contains('\u{e0001}'));
    assert_eq!(injected.lines().count(), 2, "{injected}");

    let fake_secret = format!(
        "keep {}api03-abcdefghijklmnopqrstuvwxyz0123456789 safe",
        af_redact::ANTHROPIC_KEY_PREFIX
    );
    let with_secret = super::render_handoff_summary_block_with_focus(&[], "", Some(&fake_secret));
    assert!(inspect_text_clean(&with_secret).is_ok(), "{with_secret}");
}
