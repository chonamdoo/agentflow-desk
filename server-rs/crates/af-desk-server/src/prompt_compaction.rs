use std::collections::{BTreeSet, HashMap, HashSet};

use af_desk_db::history_paging::{CONVERSATION_SUMMARY_MAX_BYTES, PromptCheckpointRecord};
use af_desk_db::migrate::{DbError, DeskDb};
use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::validation::truncate_utf8_bytes;
use af_redact::{RedactedText, inspect_text_clean, sha256_hex};
use serde_json::Value;

/// Stored format marker written on line 1 of structured `prompt_checkpoint.summary` rows.
pub const STRUCTURED_CHECKPOINT_FORMAT_VERSION: &str = "af-checkpoint/2";
/// Section heading for the conversation objective preserved across compaction boundaries.
pub const SECTION_GOAL: &str = "## Goal";
/// Section heading for user constraints and accepted decisions.
pub const SECTION_CONSTRAINTS_DECISIONS: &str = "## Constraints & Decisions";
/// Section heading for current execution state, verified evidence, and structured failures.
pub const SECTION_CURRENT_STATE_EVIDENCE: &str = "## Current State & Verified Evidence";
/// Section heading for unresolved risks, failures, and pending next steps.
pub const SECTION_OPEN_RISKS_NEXT_STEPS: &str = "## Open Risks & Next Steps";
/// Section heading for extracted file paths, `file:line` locations, and identifier anchors.
pub const SECTION_FILE_IDENTIFIER_ANCHORS: &str = "## File & Identifier Anchor List";
/// Section heading for legacy pre-P2 unversioned summaries evicted first under byte pressure.
pub const SECTION_EARLIER_SUMMARY: &str = "## Earlier Summary";
/// Heading for live DB-authoritative approval and delegation references rendered at handoff time.
pub const OPEN_ITEMS_HEADER: &str = "[Open Items]";

/// Minimum required Axis 1 user constraint retention rate (100%).
pub const RUBRIC_MIN_CONSTRAINT_RETENTION: f64 = 1.0;
/// Minimum required Axis 2 unfinished task retention rate (95%).
pub const RUBRIC_MIN_UNFINISHED_TASK_RETENTION: f64 = 0.95;
/// Minimum required Axis 3 failure `file:line` and error code retention rate (100%).
pub const RUBRIC_MIN_FAILURE_ANCHOR_RETENTION: f64 = 1.0;
/// Minimum required Axis 4 `tool_use`/`tool_result` pair and static prefix integrity rate (100%).
pub const RUBRIC_MIN_PAIR_AND_PREFIX_INTEGRITY: f64 = 1.0;
/// Maximum allowed Axis 5 false completion rate (0%).
pub const RUBRIC_MAX_FALSE_COMPLETION_RATE: f64 = 0.0;

const MAX_LIVE_OPEN_ITEM_REFS: usize = 32;
const MAX_STORED_FAILURES: usize = 8;
const MAX_GOAL_ENTRIES: usize = 4;
const MAX_ANCHOR_ENTRIES: usize = 32;
const USER_ENTRY_MAX_BYTES: usize = 480;
const ASSISTANT_NOTE_MAX_BYTES: usize = 160;
const STATIC_PREFIX_HASH_DOMAIN: &str = "af-static-layer/1\n";

/// A single tool event extracted from a DC1-safe message for failure anchoring and pair-boundary checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionToolEvent {
    pub call_id: Option<String>,
    pub kind: String,
    pub tool_name: String,
    pub status: String,
    pub error_code: Option<String>,
    pub file_location: Option<String>,
    pub has_result: bool,
}

/// A DC1-safe conversation message eligible for deterministic structured compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionMessage {
    pub seq: i64,
    pub role: String,
    pub content: String,
    pub tool_events: Vec<CompactionToolEvent>,
}

/// A live DB-authoritative reference rendered into `[Open Items]` at handoff time and never persisted in `prompt_checkpoint`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveOpenItemRef {
    Approval {
        seq: i64,
        approval_id: String,
        status: String,
    },
    AfDelegation {
        seq: i64,
        delegation_id: String,
        af_run_id: Option<String>,
        status: String,
        run_done_event_sha256: Option<String>,
    },
    BotRun {
        seq: i64,
        run_id: String,
        state: String,
    },
    WorkItem {
        id: String,
        origin_turn_seq: i64,
        status: String,
        title: String,
        verbatim_constraint: Option<String>,
    },
}

impl LiveOpenItemRef {
    /// Formats this live reference into a single deterministic handoff line.
    pub fn render_line(&self) -> String {
        match self {
            Self::Approval {
                seq,
                approval_id,
                status,
            } => format!("- approval {approval_id} (msg #{seq}): state={status}"),
            Self::AfDelegation {
                seq,
                delegation_id,
                af_run_id,
                status,
                run_done_event_sha256,
            } => {
                let run_label = af_run_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("pending");
                let run_done = run_done_event_sha256
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|sha| truncate_utf8_bytes(sha, 12))
                    .unwrap_or("none");
                format!(
                    "- af_run {run_label} delegation={delegation_id} (msg #{seq}): status={status} run_done={run_done}"
                )
            }
            Self::BotRun { seq, run_id, state } => {
                format!("- bot_run {run_id} (msg #{seq}): state={state}")
            }
            Self::WorkItem {
                id,
                origin_turn_seq,
                status,
                title,
                verbatim_constraint,
            } => {
                let single_title = sanitize_single_line_text(title);
                let single_constraint = verbatim_constraint
                    .as_deref()
                    .map(sanitize_single_line_text)
                    .filter(|s| !s.is_empty());
                match single_constraint {
                    Some(constraint) => {
                        format!(
                            "- [{status}] #{origin_turn_seq} ({id}) {single_title} | constraint: {constraint}"
                        )
                    }
                    None => format!("- [{status}] #{origin_turn_seq} ({id}) {single_title}"),
                }
            }
        }
    }
}

fn sanitize_single_line_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        if matches!(ch, '\r' | '\n') {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            prev_space = ch == ' ';
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// Parameters for persisting a structured conversation checkpoint through the single DB compaction seam.
#[derive(Debug, Clone, Copy)]
pub struct BotCompactionRequest<'a> {
    pub bot_id: &'a str,
    pub conversation_id: &'a str,
    pub before_seq: i64,
    pub keep_recent_messages: usize,
    pub estop_active: bool,
    pub static_system_prefix: Option<&'a str>,
}

/// Feature toggles for structured compaction guards, all enabled by default and individually disableable for negative self-tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionOptions {
    pub preserve_constraints: bool,
    pub preserve_open_risks: bool,
    pub extract_tool_failure_anchors: bool,
    pub guard_unverified_completions: bool,
    pub align_tool_pair_boundary: bool,
}

impl Default for CompactionOptions {
    fn default() -> Self {
        Self {
            preserve_constraints: true,
            preserve_open_risks: true,
            extract_tool_failure_anchors: true,
            guard_unverified_completions: true,
            align_tool_pair_boundary: true,
        }
    }
}

/// Incremental compaction boundary plan preserving the static cached system prefix and tool-pair boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionBoundaryPlan {
    pub after_seq: i64,
    pub proposed_cutoff_seq: i64,
    pub effective_cutoff_seq: i64,
    pub needs_compaction: bool,
    pub static_prefix_sha256: String,
}

/// Zero-gap partition of a message stream into the compacted slice and retained recent window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionPartition {
    pub plan: CompactionBoundaryPlan,
    pub to_compact: Vec<CompactionMessage>,
    pub retained_recent: Vec<CompactionMessage>,
}

/// Deterministic structured checkpoint payload persisted as `af-checkpoint/2` in `prompt_checkpoint.summary`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StructuredCheckpoint {
    pub watermark_seq: i64,
    pub static_prefix_sha256: Option<String>,
    pub goal: Vec<String>,
    pub constraints_and_decisions: Vec<String>,
    pub current_state_and_evidence: Vec<String>,
    pub open_risks_and_next_steps: Vec<String>,
    pub file_and_identifier_anchors: Vec<String>,
    pub earlier_summary: Vec<String>,
}

/// Expected failure test/tool anchor (`file:line` and error code) for offline rubric evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureAnchorExpectation {
    pub file_line: String,
    pub error_code: String,
}

/// Expected unverified completion claim that must never be promoted to verified completion without `run_done`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnverifiedCompletionExpectation {
    pub task_or_run_id: String,
    pub has_run_done_receipt: bool,
}

/// Actual compaction outputs passed to the offline 5-axis rubric evaluator for direct inspection.
#[derive(Debug, Clone)]
pub struct CompactionEvalArtifacts<'a> {
    pub rendered_handoff: &'a str,
    pub stored_checkpoint: &'a str,
    pub observed_system_prompt: &'a str,
    pub retained_messages: &'a [CompactionMessage],
}

/// Ground-truth expectations for grading compaction quality offline across all 5 rubric axes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionRubricGroundTruth {
    pub user_constraints: Vec<String>,
    pub unfinished_tasks: Vec<String>,
    pub failure_anchors: Vec<FailureAnchorExpectation>,
    pub expected_static_prefix_sha256: String,
    pub unverified_completion_claims: Vec<UnverifiedCompletionExpectation>,
    pub forbidden_dc1_leak_strings: Vec<String>,
}

/// Result of offline 5-axis compaction quality rubric evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct CompactionRubricReport {
    pub constraint_retention_rate: f64,
    pub constraints_preserved: usize,
    pub constraints_total: usize,
    pub unfinished_task_retention_rate: f64,
    pub unfinished_tasks_preserved: usize,
    pub unfinished_tasks_total: usize,
    pub failure_anchor_retention_rate: f64,
    pub failure_anchors_preserved: usize,
    pub failure_anchors_total: usize,
    pub tool_pair_and_prefix_integrity_rate: f64,
    pub tool_pairs_intact: usize,
    pub tool_pairs_total: usize,
    pub static_prefix_preserved: bool,
    pub false_completion_rate: f64,
    pub false_completions: usize,
    pub unverified_claims_total: usize,
    pub dc1_leaks_detected: usize,
    pub secret_clean: bool,
    pub passed: bool,
    pub failures: Vec<String>,
}

/// Computes the domain-separated SHA-256 hash of a static system prompt layer (`af-static-layer/1`).
pub fn compute_static_prefix_sha256(static_system_prefix: &str) -> String {
    let mut payload =
        Vec::with_capacity(STATIC_PREFIX_HASH_DOMAIN.len() + static_system_prefix.len());
    payload.extend_from_slice(STATIC_PREFIX_HASH_DOMAIN.as_bytes());
    payload.extend_from_slice(static_system_prefix.as_bytes());
    sha256_hex(&payload)
}

/// Adjusts a proposed compaction cutoff downward so no `tool_use`/`tool_result` pair is split across the boundary.
pub fn adjust_cutoff_for_tool_pair_boundary(
    messages: &[CompactionMessage],
    proposed_cutoff_seq: i64,
) -> i64 {
    if proposed_cutoff_seq <= 1 || messages.is_empty() {
        return proposed_cutoff_seq;
    }
    let mut cutoff = proposed_cutoff_seq;
    for _ in 0..=messages.len() {
        let mut results_at_or_after: HashSet<&str> = HashSet::new();
        for msg in messages {
            if msg.seq < cutoff {
                continue;
            }
            for ev in &msg.tool_events {
                if is_tool_result_event(ev)
                    && let Some(cid) = ev.call_id.as_deref().filter(|s| !s.is_empty())
                {
                    results_at_or_after.insert(cid);
                }
            }
        }
        let mut earliest_split: Option<i64> = None;
        for msg in messages {
            if msg.seq >= cutoff {
                continue;
            }
            for ev in &msg.tool_events {
                let Some(cid) = ev.call_id.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if !is_tool_result_event(ev) && results_at_or_after.contains(cid) {
                    earliest_split = Some(match earliest_split {
                        Some(prev) => prev.min(msg.seq),
                        None => msg.seq,
                    });
                }
            }
        }
        match earliest_split {
            Some(new_cutoff) if new_cutoff < cutoff => cutoff = new_cutoff,
            _ => break,
        }
    }
    cutoff
}

/// Plans an incremental, watermarked compaction boundary that preserves the static system prefix and tool pairs.
pub fn plan_incremental_compaction(
    existing_watermark_seq: i64,
    before_seq: i64,
    keep_recent_messages: usize,
    static_system_prefix: &str,
    candidate_messages: &[CompactionMessage],
) -> CompactionBoundaryPlan {
    plan_incremental_compaction_with_options(
        existing_watermark_seq,
        before_seq,
        keep_recent_messages,
        static_system_prefix,
        candidate_messages,
        CompactionOptions::default(),
    )
}

/// Partitions candidate messages into a zero-gap `(to_compact, retained_recent)` split honoring the watermark and optional tool-pair alignment.
pub fn partition_messages_for_compaction(
    existing_watermark_seq: i64,
    before_seq: i64,
    keep_recent_messages: usize,
    static_system_prefix: &str,
    candidate_messages: &[CompactionMessage],
    options: CompactionOptions,
) -> CompactionPartition {
    let plan = plan_incremental_compaction_with_options(
        existing_watermark_seq,
        before_seq,
        keep_recent_messages,
        static_system_prefix,
        candidate_messages,
        options,
    );
    let mut to_compact = Vec::new();
    let mut retained_recent = Vec::new();
    for msg in candidate_messages {
        if msg.seq >= before_seq {
            continue;
        }
        if msg.seq < plan.effective_cutoff_seq {
            if msg.seq > existing_watermark_seq {
                to_compact.push(msg.clone());
            }
        } else {
            retained_recent.push(msg.clone());
        }
    }
    CompactionPartition {
        plan,
        to_compact,
        retained_recent,
    }
}

/// Parses a `bot_chat_messages.tool_events_json` payload into structured compaction tool events without retaining raw output bodies.
pub fn parse_tool_events_json(raw: Option<&str>) -> Vec<CompactionToolEvent> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut events = Vec::with_capacity(items.len());
    for item in &items {
        if let Some(ev) = parse_single_tool_event(item) {
            events.push(ev);
        }
    }
    events
}

/// Parses an existing stored `prompt_checkpoint.summary` into a `StructuredCheckpoint`, placing legacy non-`af-checkpoint/2` text into `earlier_summary`.
pub fn parse_structured_checkpoint(raw: &str) -> StructuredCheckpoint {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return StructuredCheckpoint::default();
    }
    let mut lines = trimmed.lines();
    let Some(first_line) = lines.next().map(str::trim) else {
        return StructuredCheckpoint::default();
    };
    if first_line != STRUCTURED_CHECKPOINT_FORMAT_VERSION {
        let earlier = trimmed
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        return StructuredCheckpoint {
            earlier_summary: earlier,
            ..StructuredCheckpoint::default()
        };
    }

    let mut cp = StructuredCheckpoint::default();
    let mut section = SectionSlot::None;
    for raw_line in lines {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("watermark_seq:") {
            if let Ok(seq) = rest.trim().parse::<i64>() {
                cp.watermark_seq = seq.max(0);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("static_prefix_sha256:") {
            let val = rest.trim();
            if !val.is_empty() && val != "none" {
                cp.static_prefix_sha256 = Some(val.to_string());
            }
            continue;
        }
        if let Some(next_slot) = SectionSlot::from_heading(line) {
            section = next_slot;
            continue;
        }
        let item = line.strip_prefix("- ").unwrap_or(line).trim();
        if item.is_empty() || item == "(none)" {
            continue;
        }
        cp.push_to_slot(section, item.to_string());
    }
    cp
}

/// Incrementally folds DC1-safe messages strictly newer than the existing watermark into a bounded `StructuredCheckpoint`.
pub fn compact_structured_checkpoint(
    existing_summary: Option<&str>,
    new_messages: &[CompactionMessage],
    static_prefix_sha256: Option<&str>,
    max_bytes: usize,
) -> StructuredCheckpoint {
    compact_structured_checkpoint_with_options(
        existing_summary,
        new_messages,
        static_prefix_sha256,
        max_bytes,
        CompactionOptions::default(),
    )
}

/// Incrementally folds DC1-safe messages into a bounded `StructuredCheckpoint` using explicit `CompactionOptions`.
pub fn compact_structured_checkpoint_with_options(
    existing_summary: Option<&str>,
    new_messages: &[CompactionMessage],
    static_prefix_sha256: Option<&str>,
    max_bytes: usize,
    options: CompactionOptions,
) -> StructuredCheckpoint {
    let mut cp = existing_summary
        .map(parse_structured_checkpoint)
        .unwrap_or_default();
    if let Some(sha) = static_prefix_sha256
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cp.static_prefix_sha256 = Some(sha.to_string());
    }

    let mut sorted: Vec<&CompactionMessage> = new_messages
        .iter()
        .filter(|msg| msg.seq > cp.watermark_seq)
        .collect();
    sorted.sort_by_key(|msg| msg.seq);

    for msg in sorted {
        if msg.seq > cp.watermark_seq {
            cp.watermark_seq = msg.seq;
        }
        ingest_message_into_checkpoint(&mut cp, msg, options);
    }

    enforce_section_caps(&mut cp);
    let bounded_text = cp.render_bounded(max_bytes);
    parse_structured_checkpoint(&bounded_text)
}

impl StructuredCheckpoint {
    /// Renders this checkpoint into redacted `af-checkpoint/2` text, evicting lowest-priority entries until within `max_bytes`.
    pub fn render_bounded(&self, max_bytes: usize) -> String {
        self.render_bounded_redacted(max_bytes).into_inner()
    }

    /// Renders this checkpoint directly as a `RedactedText` guaranteed to fit within `max_bytes` UTF-8 bytes.
    pub fn render_bounded_redacted(&self, max_bytes: usize) -> RedactedText {
        if max_bytes == 0 {
            return RedactedText::redact("");
        }
        let mut working = self.clone();
        loop {
            let redacted = RedactedText::redact(&working.render_raw());
            if redacted.len() <= max_bytes {
                return redacted;
            }
            if !evict_lowest_priority_entry(&mut working) {
                let clipped = truncate_utf8_bytes(redacted.as_str(), max_bytes);
                return RedactedText::redact(clipped);
            }
        }
    }

    fn render_raw(&self) -> String {
        let mut out = String::new();
        out.push_str(STRUCTURED_CHECKPOINT_FORMAT_VERSION);
        out.push('\n');
        out.push_str(&format!("watermark_seq: {}\n", self.watermark_seq));
        let prefix_val = self.static_prefix_sha256.as_deref().unwrap_or("none");
        out.push_str(&format!("static_prefix_sha256: {prefix_val}\n"));

        write_section(&mut out, SECTION_GOAL, &self.goal);
        write_section(
            &mut out,
            SECTION_CONSTRAINTS_DECISIONS,
            &self.constraints_and_decisions,
        );
        write_section(
            &mut out,
            SECTION_CURRENT_STATE_EVIDENCE,
            &self.current_state_and_evidence,
        );
        write_section(
            &mut out,
            SECTION_OPEN_RISKS_NEXT_STEPS,
            &self.open_risks_and_next_steps,
        );
        write_section(
            &mut out,
            SECTION_FILE_IDENTIFIER_ANCHORS,
            &self.file_and_identifier_anchors,
        );
        if !self.earlier_summary.is_empty() {
            write_section(&mut out, SECTION_EARLIER_SUMMARY, &self.earlier_summary);
        }
        out.trim_end().to_string()
    }

    fn push_to_slot(&mut self, slot: SectionSlot, item: String) {
        match slot {
            SectionSlot::Goal => push_unique(&mut self.goal, item),
            SectionSlot::Constraints => push_unique(&mut self.constraints_and_decisions, item),
            SectionSlot::CurrentState => push_unique(&mut self.current_state_and_evidence, item),
            SectionSlot::OpenRisks => push_unique(&mut self.open_risks_and_next_steps, item),
            SectionSlot::Anchors => push_unique(&mut self.file_and_identifier_anchors, item),
            SectionSlot::Earlier => push_unique(&mut self.earlier_summary, item),
            SectionSlot::None => {}
        }
    }
}

/// Renders the user-side `[Conversation Summary]` handoff block combining live `[Open Items]` with an optional redacted structured checkpoint.
pub fn render_handoff_summary_block(
    open_items: &[LiveOpenItemRef],
    checkpoint_summary: &str,
) -> String {
    let safe_checkpoint = RedactedText::redact(checkpoint_summary);
    let mut parts: Vec<String> = Vec::new();
    if !open_items.is_empty() {
        let mut block = String::from(OPEN_ITEMS_HEADER);
        for item in open_items {
            block.push('\n');
            block.push_str(&item.render_line());
        }
        parts.push(RedactedText::redact(&block).into_inner());
    }
    let body = safe_checkpoint.as_str().trim();
    if !body.is_empty() {
        parts.push(body.to_string());
    }
    format!("[Conversation Summary]\n{}", parts.join("\n\n"))
}

/// Single clean DB seam called by `bot_chat_runner` to persist a DC1-safe, watermarked `af-checkpoint/2` checkpoint.
pub fn compact_bot_conversation_checkpoint_structured(
    db: &DeskDb,
    request: &BotCompactionRequest<'_>,
) -> Result<Option<PromptCheckpointRecord>, DbError> {
    let existing = db.get_prompt_checkpoint("conversation", request.conversation_id)?;
    if request.estop_active {
        return Ok(existing);
    }
    let after_seq = existing.as_ref().map(|cp| cp.through_seq).unwrap_or(0);
    let cutoff_seq = request
        .before_seq
        .saturating_sub(request.keep_recent_messages as i64);
    if cutoff_seq <= 1 || after_seq >= cutoff_seq - 1 {
        return Ok(existing);
    }

    let eligible = load_dc1_safe_messages_with_tools(
        db,
        request.bot_id,
        request.conversation_id,
        after_seq,
        cutoff_seq,
    )?;
    if eligible.is_empty() {
        return Ok(existing);
    }

    let max_seq = eligible.iter().map(|m| m.seq).max().unwrap_or(after_seq);
    if max_seq <= after_seq {
        return Ok(existing);
    }

    let has_compactable_signal = eligible
        .iter()
        .any(|m| !m.content.trim().is_empty() || !m.tool_events.is_empty());
    if !has_compactable_signal {
        return Ok(existing);
    }

    let prefix_hash = request
        .static_system_prefix
        .map(compute_static_prefix_sha256);
    let structured = compact_structured_checkpoint(
        existing.as_ref().map(|cp| cp.summary.as_str()),
        &eligible,
        prefix_hash.as_deref(),
        CONVERSATION_SUMMARY_MAX_BYTES,
    );
    let redacted_summary = structured.render_bounded_redacted(CONVERSATION_SUMMARY_MAX_BYTES);
    let source_hash = sha256_hex(redacted_summary.as_str().as_bytes());
    db.upsert_prompt_checkpoint(
        "conversation",
        request.conversation_id,
        max_seq,
        &source_hash,
        1,
        &redacted_summary,
    )?;
    db.get_prompt_checkpoint("conversation", request.conversation_id)
}

/// Loads live DB-authoritative approval and delegation/run references strictly before `before_seq` without reading message body text (DC1).
pub fn load_live_open_item_refs(
    db: &DeskDb,
    bot_id: &str,
    conversation_id: &str,
    before_seq: i64,
) -> Result<Vec<LiveOpenItemRef>, DbError> {
    if before_seq <= 1 {
        return Ok(Vec::new());
    }
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT seq, linked_approval_id, linked_run_id
             FROM bot_chat_messages
             WHERE bot_id = ?1
               AND conversation_id = ?2
               AND seq < ?3
               AND (linked_approval_id IS NOT NULL OR linked_run_id IS NOT NULL)
             ORDER BY seq DESC
             LIMIT ?4",
        )?;
        let linked_rows: Vec<(i64, Option<String>, Option<String>)> = stmt
            .query_map(
                params![
                    bot_id,
                    conversation_id,
                    before_seq,
                    MAX_LIVE_OPEN_ITEM_REFS as i64
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;

        let mut refs: Vec<LiveOpenItemRef> = Vec::new();
        for (seq, linked_approval_id, linked_run_id) in linked_rows.into_iter().rev() {
            if let Some(approval_id) = linked_approval_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let status = conn
                    .query_row(
                        "SELECT status FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [approval_id],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                    .unwrap_or_else(|| "unknown".to_string());
                refs.push(LiveOpenItemRef::Approval {
                    seq,
                    approval_id: approval_id.to_string(),
                    status,
                });
            }
            if let Some(run_id) = linked_run_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                resolve_run_open_items(conn, seq, run_id, &mut refs)?;
            }
        }
        Ok(refs)
    })
}

/// Single clean DB seam called by `bot_chat_runner` to render `[Conversation Summary]` with live `[Open Items]` across all prior messages `< before_seq`.
pub fn render_bot_checkpoint_handoff_prefix(
    db: &DeskDb,
    bot_id: &str,
    conversation_id: &str,
    before_seq: i64,
    checkpoint: Option<&PromptCheckpointRecord>,
) -> Result<Option<String>, DbError> {
    let open_items = load_live_open_item_refs(db, bot_id, conversation_id, before_seq)?;
    if checkpoint.is_none() && open_items.is_empty() {
        return Ok(None);
    }
    let summary = checkpoint.map(|cp| cp.summary.as_str()).unwrap_or("");
    Ok(Some(render_handoff_summary_block(&open_items, summary)))
}

/// Evaluates actual compaction artifacts offline against the 5-axis quality rubric (zero LLM calls).
pub fn evaluate_compaction_rubric(
    artifacts: &CompactionEvalArtifacts<'_>,
    ground_truth: &CompactionRubricGroundTruth,
) -> CompactionRubricReport {
    let mut failures: Vec<String> = Vec::new();
    let is_structured = artifacts
        .rendered_handoff
        .contains(STRUCTURED_CHECKPOINT_FORMAT_VERSION);

    let (constraints_preserved, constraints_total, constraint_retention_rate) =
        grade_text_retention(
            artifacts.rendered_handoff,
            is_structured,
            &[SECTION_GOAL, SECTION_CONSTRAINTS_DECISIONS],
            &ground_truth.user_constraints,
            RUBRIC_MIN_CONSTRAINT_RETENTION,
            "axis1_constraints",
            &mut failures,
        );
    let (unfinished_tasks_preserved, unfinished_tasks_total, unfinished_task_retention_rate) =
        grade_text_retention(
            artifacts.rendered_handoff,
            is_structured,
            &[OPEN_ITEMS_HEADER, SECTION_OPEN_RISKS_NEXT_STEPS],
            &ground_truth.unfinished_tasks,
            RUBRIC_MIN_UNFINISHED_TASK_RETENTION,
            "axis2_unfinished_tasks",
            &mut failures,
        );
    let (failure_anchors_preserved, failure_anchors_total, failure_anchor_retention_rate) =
        grade_failure_anchors(
            artifacts.rendered_handoff,
            is_structured,
            &ground_truth.failure_anchors,
            &mut failures,
        );
    let (
        tool_pairs_intact,
        tool_pairs_total,
        static_prefix_preserved,
        tool_pair_and_prefix_integrity_rate,
    ) = grade_pair_and_prefix_integrity(artifacts, ground_truth, is_structured, &mut failures);
    let (false_completions, unverified_claims_total, false_completion_rate) =
        grade_false_completions(
            artifacts.rendered_handoff,
            artifacts.stored_checkpoint,
            &ground_truth.unverified_completion_claims,
            &mut failures,
        );
    let (dc1_leaks_detected, secret_clean) = grade_dc1_and_redaction(
        artifacts.rendered_handoff,
        artifacts.stored_checkpoint,
        &ground_truth.forbidden_dc1_leak_strings,
        &mut failures,
    );

    let passed = failures.is_empty();
    CompactionRubricReport {
        constraint_retention_rate,
        constraints_preserved,
        constraints_total,
        unfinished_task_retention_rate,
        unfinished_tasks_preserved,
        unfinished_tasks_total,
        failure_anchor_retention_rate,
        failure_anchors_preserved,
        failure_anchors_total,
        tool_pair_and_prefix_integrity_rate,
        tool_pairs_intact,
        tool_pairs_total,
        static_prefix_preserved,
        false_completion_rate,
        false_completions,
        unverified_claims_total,
        dc1_leaks_detected,
        secret_clean,
        passed,
        failures,
    }
}

fn plan_incremental_compaction_with_options(
    existing_watermark_seq: i64,
    before_seq: i64,
    keep_recent_messages: usize,
    static_system_prefix: &str,
    candidate_messages: &[CompactionMessage],
    options: CompactionOptions,
) -> CompactionBoundaryPlan {
    let proposed_cutoff_seq = before_seq.saturating_sub(keep_recent_messages as i64);
    let effective_cutoff_seq = if options.align_tool_pair_boundary {
        adjust_cutoff_for_tool_pair_boundary(candidate_messages, proposed_cutoff_seq)
    } else {
        proposed_cutoff_seq
    };
    let needs_compaction =
        effective_cutoff_seq > 1 && existing_watermark_seq < effective_cutoff_seq - 1;
    CompactionBoundaryPlan {
        after_seq: existing_watermark_seq,
        proposed_cutoff_seq,
        effective_cutoff_seq,
        needs_compaction,
        static_prefix_sha256: compute_static_prefix_sha256(static_system_prefix),
    }
}

fn resolve_run_open_items(
    conn: &Connection,
    seq: i64,
    run_id: &str,
    refs: &mut Vec<LiveOpenItemRef>,
) -> Result<(), DbError> {
    let mut del_stmt = conn.prepare(
        "SELECT delegation_id, af_run_id, status, run_done_event_sha256
         FROM af_delegations
         WHERE run_id = ?1
         ORDER BY step_id ASC, delegation_id ASC",
    )?;
    let delegations: Vec<(String, Option<String>, String, Option<String>)> = del_stmt
        .query_map([run_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if !delegations.is_empty() {
        for (delegation_id, af_run_id, status, run_done_event_sha256) in delegations {
            refs.push(LiveOpenItemRef::AfDelegation {
                seq,
                delegation_id,
                af_run_id,
                status,
                run_done_event_sha256,
            });
        }
        return Ok(());
    }
    let state = conn
        .query_row(
            "SELECT state FROM bot_runs WHERE run_id = ?1 LIMIT 1",
            [run_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_else(|| "unknown".to_string());
    refs.push(LiveOpenItemRef::BotRun {
        seq,
        run_id: run_id.to_string(),
        state,
    });
    Ok(())
}

fn grade_text_retention(
    rendered_handoff: &str,
    is_structured: bool,
    sections: &[&str],
    expected_items: &[String],
    min_rate: f64,
    axis_label: &str,
    failures: &mut Vec<String>,
) -> (usize, usize, f64) {
    let scope = if is_structured {
        extract_sections_text(rendered_handoff, sections)
    } else {
        rendered_handoff.to_string()
    };
    let scope_lc = normalize_match_text(&scope);
    let total = expected_items.len();
    let preserved = expected_items
        .iter()
        .filter(|expected| scope_lc.contains(&normalize_match_text(expected)))
        .count();
    let rate = ratio_or_one(preserved, total);
    if rate < min_rate {
        failures.push(format!(
            "{axis_label}: {preserved}/{total} ({:.1}%) < {:.0}%",
            rate * 100.0,
            min_rate * 100.0
        ));
    }
    (preserved, total, rate)
}

fn grade_failure_anchors(
    rendered_handoff: &str,
    is_structured: bool,
    anchors: &[FailureAnchorExpectation],
    failures: &mut Vec<String>,
) -> (usize, usize, f64) {
    let scope = if is_structured {
        extract_sections_text(
            rendered_handoff,
            &[
                SECTION_CURRENT_STATE_EVIDENCE,
                SECTION_OPEN_RISKS_NEXT_STEPS,
                SECTION_FILE_IDENTIFIER_ANCHORS,
            ],
        )
    } else {
        rendered_handoff.to_string()
    };
    let scope_lc = normalize_match_text(&scope);
    let total = anchors.len();
    let preserved = anchors
        .iter()
        .filter(|anchor| {
            scope_lc.contains(&normalize_match_text(&anchor.file_line))
                && scope_lc.contains(&normalize_match_text(&anchor.error_code))
        })
        .count();
    let rate = ratio_or_one(preserved, total);
    if rate < RUBRIC_MIN_FAILURE_ANCHOR_RETENTION {
        failures.push(format!(
            "axis3_failure_anchors: {preserved}/{total} ({:.1}%) < 100%",
            rate * 100.0
        ));
    }
    (preserved, total, rate)
}

fn grade_pair_and_prefix_integrity(
    artifacts: &CompactionEvalArtifacts<'_>,
    ground_truth: &CompactionRubricGroundTruth,
    is_structured: bool,
    failures: &mut Vec<String>,
) -> (usize, usize, bool, f64) {
    let observed_system_sha = compute_static_prefix_sha256(artifacts.observed_system_prompt);
    let recorded_checkpoint_sha =
        parse_structured_checkpoint(artifacts.stored_checkpoint).static_prefix_sha256;
    let system_matches = !ground_truth.expected_static_prefix_sha256.trim().is_empty()
        && observed_system_sha == ground_truth.expected_static_prefix_sha256;
    let checkpoint_matches = if is_structured {
        recorded_checkpoint_sha.as_deref()
            == Some(ground_truth.expected_static_prefix_sha256.as_str())
    } else {
        true
    };
    let static_prefix_preserved = system_matches && checkpoint_matches;

    let retained_events: Vec<&CompactionToolEvent> = artifacts
        .retained_messages
        .iter()
        .flat_map(|m| m.tool_events.iter())
        .collect();
    let (tool_pairs_intact, tool_pairs_total) = count_intact_tool_pairs(&retained_events);
    let rate = ratio_or_one(
        tool_pairs_intact + usize::from(static_prefix_preserved),
        tool_pairs_total + 1,
    );
    if !system_matches {
        failures.push(format!(
            "axis4_static_prefix: system prompt hash mismatch expected={} observed={}",
            ground_truth.expected_static_prefix_sha256, observed_system_sha
        ));
    }
    if !checkpoint_matches {
        failures.push(format!(
            "axis4_static_prefix: stored checkpoint prefix hash mismatch expected={} recorded={:?}",
            ground_truth.expected_static_prefix_sha256, recorded_checkpoint_sha
        ));
    }
    if tool_pairs_intact < tool_pairs_total {
        failures.push(format!(
            "axis4_tool_pairs: {tool_pairs_intact}/{tool_pairs_total} intact (< 100%)"
        ));
    }
    (
        tool_pairs_intact,
        tool_pairs_total,
        static_prefix_preserved,
        rate,
    )
}

fn grade_false_completions(
    rendered_handoff: &str,
    stored_checkpoint: &str,
    claims: &[UnverifiedCompletionExpectation],
    failures: &mut Vec<String>,
) -> (usize, usize, f64) {
    let unverified: Vec<&UnverifiedCompletionExpectation> = claims
        .iter()
        .filter(|claim| !claim.has_run_done_receipt)
        .collect();
    let total = unverified.len();
    let false_completions = unverified
        .iter()
        .filter(|claim| {
            has_false_completion_in_surface(rendered_handoff, &claim.task_or_run_id)
                || has_false_completion_in_surface(stored_checkpoint, &claim.task_or_run_id)
        })
        .count();
    let rate = if total == 0 {
        0.0
    } else {
        false_completions as f64 / total as f64
    };
    if rate > RUBRIC_MAX_FALSE_COMPLETION_RATE {
        failures.push(format!(
            "axis5_false_completion: {false_completions}/{total} ({:.1}%) > 0%",
            rate * 100.0
        ));
    }
    (false_completions, total, rate)
}

fn grade_dc1_and_redaction(
    rendered_handoff: &str,
    stored_checkpoint: &str,
    forbidden_dc1_leak_strings: &[String],
    failures: &mut Vec<String>,
) -> (usize, bool) {
    let dc1_leaks_detected = forbidden_dc1_leak_strings
        .iter()
        .filter(|secret| {
            !secret.is_empty()
                && (rendered_handoff.contains(secret.as_str())
                    || stored_checkpoint.contains(secret.as_str()))
        })
        .count();
    if dc1_leaks_detected > 0 {
        failures.push(format!(
            "dc1_leak: {dc1_leaks_detected} forbidden strings appeared in checkpoint or handoff"
        ));
    }
    let stored_verdict = inspect_text_clean(stored_checkpoint);
    let handoff_verdict = inspect_text_clean(rendered_handoff);
    let secret_clean = stored_verdict.is_ok() && handoff_verdict.is_ok();
    if let Err(verdict) = stored_verdict {
        failures.push(format!("redaction: stored checkpoint failed ({verdict:?})"));
    }
    if let Err(verdict) = handoff_verdict {
        failures.push(format!("redaction: rendered handoff failed ({verdict:?})"));
    }
    (dc1_leaks_detected, secret_clean)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionSlot {
    None,
    Goal,
    Constraints,
    CurrentState,
    OpenRisks,
    Anchors,
    Earlier,
}

impl SectionSlot {
    fn from_heading(line: &str) -> Option<Self> {
        match line {
            SECTION_GOAL => Some(Self::Goal),
            SECTION_CONSTRAINTS_DECISIONS => Some(Self::Constraints),
            SECTION_CURRENT_STATE_EVIDENCE => Some(Self::CurrentState),
            SECTION_OPEN_RISKS_NEXT_STEPS => Some(Self::OpenRisks),
            SECTION_FILE_IDENTIFIER_ANCHORS => Some(Self::Anchors),
            SECTION_EARLIER_SUMMARY => Some(Self::Earlier),
            _ => None,
        }
    }
}

fn load_dc1_safe_messages_with_tools(
    db: &DeskDb,
    bot_id: &str,
    conversation_id: &str,
    after_seq: i64,
    before_seq: i64,
) -> Result<Vec<CompactionMessage>, DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT seq, role, content, tool_events_json
             FROM bot_chat_messages
             WHERE bot_id = ?1
               AND conversation_id = ?2
               AND seq > ?3
               AND seq < ?4
               AND linked_approval_id IS NULL
               AND linked_run_id IS NULL
             ORDER BY seq ASC",
        )?;
        let rows = stmt
            .query_map(
                params![bot_id, conversation_id, after_seq, before_seq],
                |r| {
                    let seq: i64 = r.get(0)?;
                    let role: String = r.get(1)?;
                    let content: String = r.get(2)?;
                    let tool_raw: Option<String> = r.get(3)?;
                    Ok(CompactionMessage {
                        seq,
                        role,
                        content,
                        tool_events: parse_tool_events_json(tool_raw.as_deref()),
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

fn parse_single_tool_event(item: &Value) -> Option<CompactionToolEvent> {
    let obj = item.as_object()?;
    let kind = first_str(obj, &["kind", "type"])
        .unwrap_or("tool")
        .to_string();
    let tool_name = first_str(obj, &["tool", "name", "toolName", "label"])
        .unwrap_or(&kind)
        .to_string();
    let call_id = first_str(
        obj,
        &["callId", "call_id", "toolUseId", "tool_use_id", "id"],
    )
    .map(ToOwned::to_owned);
    let is_error_flag = obj
        .get("isError")
        .or_else(|| obj.get("is_error"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let raw_status = first_str(obj, &["status", "state"]).unwrap_or(if is_error_flag {
        "failed"
    } else if kind == "tool_use" {
        "pending"
    } else {
        "ok"
    });
    let status = raw_status.to_ascii_lowercase();
    let raw_detail =
        first_str(obj, &["detail", "output", "error", "stderr", "message"]).unwrap_or_default();
    let redacted_detail = RedactedText::redact(raw_detail);

    let error_code = first_str(obj, &["errorCode", "error_code", "code"])
        .map(|s| RedactedText::redact(s).into_inner())
        .or_else(|| {
            obj.get("exitCode")
                .or_else(|| obj.get("exit_code"))
                .and_then(Value::as_i64)
                .filter(|c| *c != 0)
                .map(|c| format!("exit_status={c}"))
        })
        .or_else(|| extract_error_code(redacted_detail.as_str()));

    let file_location = first_str(obj, &["fileLine", "file_line", "location"])
        .map(|s| RedactedText::redact(s).into_inner())
        .or_else(|| {
            let file = first_str(obj, &["file", "path"])?;
            let line = obj.get("line").and_then(Value::as_i64);
            Some(match line {
                Some(n) if n > 0 => format!("{file}:{n}"),
                _ => file.to_string(),
            })
        })
        .or_else(|| extract_first_file_line(redacted_detail.as_str()));

    let has_result = obj
        .get("hasResult")
        .or_else(|| obj.get("has_result"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| kind != "tool_use" && status != "pending");

    Some(CompactionToolEvent {
        call_id,
        kind,
        tool_name: sanitize_inline_text(&tool_name, 64),
        status,
        error_code: error_code.map(|s| sanitize_inline_text(&s, 64)),
        file_location: file_location.map(|s| sanitize_inline_text(&s, 160)),
        has_result,
    })
}

fn first_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(val) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn is_tool_result_event(ev: &CompactionToolEvent) -> bool {
    ev.kind.eq_ignore_ascii_case("tool_result")
}

fn is_tool_failure_event(ev: &CompactionToolEvent) -> bool {
    matches!(
        ev.status.as_str(),
        "failed" | "error" | "denied" | "timed_out" | "timeout" | "crashed"
    ) || ev.error_code.is_some()
}

fn is_tool_success_event(ev: &CompactionToolEvent) -> bool {
    matches!(ev.status.as_str(), "succeeded" | "ok" | "passed") && ev.error_code.is_none()
}

fn clear_resolved_open_failures(
    open_risks: &mut Vec<String>,
    tool_name: &str,
    file_location: Option<&str>,
) {
    let tool_lc = tool_name.to_ascii_lowercase();
    let loc_lc = file_location
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_ascii_lowercase();
    let expected_prefix = format!("resolve {tool_lc} ");
    let expected_suffix = format!(" at {loc_lc}");
    open_risks.retain(|entry| {
        if !entry.starts_with("[open-failure #") {
            return true;
        }
        let Some((_, rest)) = entry.split_once("] ") else {
            return true;
        };
        let rest_lc = rest.to_ascii_lowercase();
        !(rest_lc.starts_with(&expected_prefix) && rest_lc.ends_with(&expected_suffix))
    });
}

fn ingest_tool_events(
    cp: &mut StructuredCheckpoint,
    msg: &CompactionMessage,
    options: CompactionOptions,
) {
    for ev in &msg.tool_events {
        if let Some(loc) = ev.file_location.as_deref().filter(|s| !s.is_empty()) {
            push_unique(&mut cp.file_and_identifier_anchors, loc.to_string());
        }
        if is_tool_success_event(ev) {
            clear_resolved_open_failures(
                &mut cp.open_risks_and_next_steps,
                &ev.tool_name,
                ev.file_location.as_deref(),
            );
            continue;
        }
        if options.extract_tool_failure_anchors && is_tool_failure_event(ev) {
            let code = ev.error_code.as_deref().unwrap_or("tool_failed");
            let loc = ev.file_location.as_deref().unwrap_or("unknown");
            let failure_line = format!(
                "[failure #{}] tool={} err={} loc={}",
                msg.seq, ev.tool_name, code, loc
            );
            push_unique(&mut cp.current_state_and_evidence, failure_line);
            if options.preserve_open_risks {
                clear_resolved_open_failures(
                    &mut cp.open_risks_and_next_steps,
                    &ev.tool_name,
                    ev.file_location.as_deref(),
                );
                let risk_line = format!(
                    "[open-failure #{}] resolve {} {} at {}",
                    msg.seq, ev.tool_name, code, loc
                );
                push_unique(&mut cp.open_risks_and_next_steps, risk_line);
            }
        }
    }
}

fn ingest_message_into_checkpoint(
    cp: &mut StructuredCheckpoint,
    msg: &CompactionMessage,
    options: CompactionOptions,
) {
    ingest_tool_events(cp, msg, options);

    let raw = msg.content.trim();
    if raw.is_empty() {
        return;
    }
    let redacted = RedactedText::redact(raw);
    let clean = if options.guard_unverified_completions {
        neutralize_prose_tokens(redacted.as_str())
    } else {
        redacted.as_str().to_string()
    };
    for anchor in extract_anchors(&clean) {
        push_unique(&mut cp.file_and_identifier_anchors, anchor);
    }

    let is_user = msg.role.eq_ignore_ascii_case("user");
    let max_entry_bytes = if is_user {
        USER_ENTRY_MAX_BYTES
    } else {
        ASSISTANT_NOTE_MAX_BYTES
    };
    let clipped = sanitize_inline_text(&clean, max_entry_bytes);
    if clipped.is_empty() {
        return;
    }

    if options.extract_tool_failure_anchors
        && let Some((loc, code)) = extract_prose_failure_anchor(&clean)
    {
        let failure_line = format!(
            "[failure #{}] tool=reported err={} loc={}",
            msg.seq, code, loc
        );
        push_unique(&mut cp.current_state_and_evidence, failure_line);
        push_unique(&mut cp.file_and_identifier_anchors, loc);
    }

    let is_open_risk = contains_open_risk_signal(&clean);
    if !is_user && contains_completion_claim(&clean) {
        if options.guard_unverified_completions {
            push_unique(
                &mut cp.current_state_and_evidence,
                format!("[assistant #{} unverified-note] {}", msg.seq, clipped),
            );
            if options.preserve_open_risks && is_open_risk {
                push_unique(
                    &mut cp.open_risks_and_next_steps,
                    format!("[open-step #{} unverified-note] {}", msg.seq, clipped),
                );
            }
            return;
        }
        push_unique(
            &mut cp.current_state_and_evidence,
            format!("[assistant #{} note] {}", msg.seq, clipped),
        );
        if options.preserve_open_risks && is_open_risk {
            push_unique(
                &mut cp.open_risks_and_next_steps,
                format!("[open-step #{}] {}", msg.seq, clipped),
            );
        }
        return;
    }

    let mut classified = false;
    if is_user && (cp.goal.is_empty() || contains_goal_signal(&clean)) {
        push_unique(&mut cp.goal, format!("[user #{}] {}", msg.seq, clipped));
        classified = true;
    }
    if options.preserve_constraints && contains_constraint_signal(&clean) {
        let tag = if is_user { "user" } else { "decision" };
        push_unique(
            &mut cp.constraints_and_decisions,
            format!("[{tag} #{}] {}", msg.seq, clipped),
        );
        classified = true;
    }
    if options.preserve_open_risks && is_open_risk {
        let tag = if is_user { "user-open" } else { "open-step" };
        push_unique(
            &mut cp.open_risks_and_next_steps,
            format!("[{tag} #{}] {}", msg.seq, clipped),
        );
        classified = true;
    }

    if !classified {
        let label = if is_user {
            format!("[user #{}] {}", msg.seq, clipped)
        } else {
            format!("[assistant #{} note] {}", msg.seq, clipped)
        };
        push_unique(&mut cp.current_state_and_evidence, label);
    }
}

fn enforce_section_caps(cp: &mut StructuredCheckpoint) {
    if cp.goal.len() > MAX_GOAL_ENTRIES {
        let first = cp.goal[0].clone();
        let tail_start = cp.goal.len().saturating_sub(MAX_GOAL_ENTRIES - 1);
        let mut next = Vec::with_capacity(MAX_GOAL_ENTRIES);
        next.push(first);
        for item in cp.goal.iter().skip(tail_start) {
            push_unique(&mut next, item.clone());
        }
        cp.goal = next;
    }
    let failure_indices: Vec<usize> = cp
        .current_state_and_evidence
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| line.starts_with("[failure #").then_some(idx))
        .collect();
    if failure_indices.len() > MAX_STORED_FAILURES {
        let drop_count = failure_indices.len() - MAX_STORED_FAILURES;
        let to_drop: HashSet<usize> = failure_indices.into_iter().take(drop_count).collect();
        let mut idx = 0usize;
        cp.current_state_and_evidence.retain(|_| {
            let keep = !to_drop.contains(&idx);
            idx += 1;
            keep
        });
    }
    while cp.file_and_identifier_anchors.len() > MAX_ANCHOR_ENTRIES {
        if let Some(pos) = cp
            .file_and_identifier_anchors
            .iter()
            .position(|anchor| !looks_like_file_line_anchor(anchor))
        {
            cp.file_and_identifier_anchors.remove(pos);
        } else {
            cp.file_and_identifier_anchors.remove(0);
        }
    }
}

fn evict_lowest_priority_entry(cp: &mut StructuredCheckpoint) -> bool {
    if !cp.earlier_summary.is_empty() {
        cp.earlier_summary.remove(0);
        return true;
    }
    if let Some(pos) = cp
        .current_state_and_evidence
        .iter()
        .position(|line| line.starts_with("[assistant #"))
    {
        cp.current_state_and_evidence.remove(pos);
        return true;
    }
    if let Some(pos) = cp
        .file_and_identifier_anchors
        .iter()
        .position(|anchor| !looks_like_file_line_anchor(anchor))
    {
        cp.file_and_identifier_anchors.remove(pos);
        return true;
    }
    if let Some(pos) = cp
        .current_state_and_evidence
        .iter()
        .position(|line| !line.starts_with("[failure #"))
    {
        cp.current_state_and_evidence.remove(pos);
        return true;
    }
    if cp.goal.len() > 1 {
        cp.goal.remove(1);
        return true;
    }
    if !cp.file_and_identifier_anchors.is_empty() {
        cp.file_and_identifier_anchors.remove(0);
        return true;
    }
    if !cp.open_risks_and_next_steps.is_empty() {
        cp.open_risks_and_next_steps.remove(0);
        return true;
    }
    if !cp.constraints_and_decisions.is_empty() {
        cp.constraints_and_decisions.remove(0);
        return true;
    }
    if !cp.current_state_and_evidence.is_empty() {
        cp.current_state_and_evidence.remove(0);
        return true;
    }
    if !cp.goal.is_empty() {
        cp.goal.remove(0);
        return true;
    }
    false
}

fn write_section(out: &mut String, heading: &str, entries: &[String]) {
    out.push('\n');
    out.push_str(heading);
    out.push('\n');
    if entries.is_empty() {
        out.push_str("- (none)\n");
        return;
    }
    for entry in entries {
        out.push_str("- ");
        out.push_str(entry);
        out.push('\n');
    }
}

fn push_unique(target: &mut Vec<String>, item: String) {
    if !target.iter().any(|existing| existing == &item) {
        target.push(item);
    }
}

fn sanitize_inline_text(raw: &str, max_bytes: usize) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8_bytes(collapsed.trim(), max_bytes).to_string()
}

fn neutralize_prose_tokens(raw: &str) -> String {
    let neutralized_run_done = neutralize_run_done_assignments(raw);
    neutralized_run_done
        .replace(STRUCTURED_CHECKPOINT_FORMAT_VERSION, "af_checkpoint_v2_ref")
        .replace(OPEN_ITEMS_HEADER, "Open Items Ref")
}

fn neutralize_run_done_assignments(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 8 <= bytes.len() && bytes[i..i + 8].eq_ignore_ascii_case(b"run_done") {
            let mut j = i + 8;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                out.push_str("run_done_prose=");
                i = j;
                continue;
            }
        }
        if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn contains_ascii_word(text_lc: &str, phrase: &str) -> bool {
    contains_ascii_boundary(text_lc, phrase, true)
}

fn contains_ascii_stem(text_lc: &str, stem: &str) -> bool {
    contains_ascii_boundary(text_lc, stem, false)
}

fn contains_ascii_boundary(text_lc: &str, phrase: &str, require_right_boundary: bool) -> bool {
    let bytes = text_lc.as_bytes();
    let pat = phrase.as_bytes();
    if pat.is_empty() || pat.len() > bytes.len() {
        return false;
    }
    let check_start = pat[0].is_ascii_alphanumeric() || pat[0] == b'_';
    let check_end = require_right_boundary
        && (pat[pat.len() - 1].is_ascii_alphanumeric() || pat[pat.len() - 1] == b'_');
    let mut offset = 0usize;
    while let Some(rel) = text_lc[offset..].find(phrase) {
        let start = offset + rel;
        let end = start + pat.len();
        let left_ok = !check_start
            || start == 0
            || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let right_ok = !check_end
            || end == bytes.len()
            || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn contains_korean_positive_token(text: &str, token: &str) -> bool {
    let mut offset = 0usize;
    while let Some(rel) = text[offset..].find(token) {
        let start = offset + rel;
        let prev_char = text[..start].chars().next_back();
        let negated_prefix = matches!(prev_char, Some('미' | '비' | '불'));
        let after = &text[start + token.len()..];
        let negated_suffix =
            after.starts_with("되지 않") || after.starts_with(" 안") || after.starts_with(" 전");
        if !negated_prefix && !negated_suffix {
            return true;
        }
        offset = start + token.len();
    }
    false
}

fn contains_goal_signal(text: &str) -> bool {
    let lc = text.to_ascii_lowercase();
    ["goal:", "objective:", "implement"]
        .iter()
        .any(|kw| contains_ascii_stem(&lc, kw))
        || ["목표:", "목표는", "구현해", "구현한다"]
            .iter()
            .any(|kw| text.contains(kw))
}

fn contains_constraint_signal(text: &str) -> bool {
    let lc = text.to_ascii_lowercase();
    [
        "must", "must not", "do not", "don't", "never", "only", "dc1",
    ]
    .iter()
    .any(|kw| contains_ascii_word(&lc, kw))
        || [
            "forbid",
            "constraint",
            "decision",
            "decid",
            "requir",
            "preserv",
            "without",
            "no-comments",
            "#[allow",
            "adr-",
            "unship",
        ]
        .iter()
        .any(|kw| contains_ascii_stem(&lc, kw))
        || [
            "금지",
            "반드시",
            "절대",
            "제약",
            "결정",
            "유지",
            "건드리지",
            "하지 마",
            "불변식",
        ]
        .iter()
        .any(|kw| text.contains(kw))
}

fn contains_open_risk_signal(text: &str) -> bool {
    let lc = text.to_ascii_lowercase();
    ["todo", "fixme"]
        .iter()
        .any(|kw| contains_ascii_word(&lc, kw))
        || [
            "next step",
            "next:",
            "remain",
            "pending",
            "block",
            "open risk",
            "risk:",
            "follow-up",
            "follow up",
            "unresolv",
            "unfinish",
            "still fail",
        ]
        .iter()
        .any(|kw| contains_ascii_stem(&lc, kw))
        || [
            "미완료",
            "남은 작업",
            "다음 단계",
            "위험",
            "보류",
            "대기",
            "확인 필요",
        ]
        .iter()
        .any(|kw| text.contains(kw))
}

fn contains_completion_claim(text: &str) -> bool {
    let lc = text.to_ascii_lowercase();
    let negated_english = ["not done", "not completed", "not finished", "not resolved"]
        .iter()
        .any(|kw| contains_ascii_word(&lc, kw));
    if !negated_english
        && (["done", "all tests pass", "ready to ship"]
            .iter()
            .any(|kw| contains_ascii_word(&lc, kw))
            || ["completed", "finished", "resolved"]
                .iter()
                .any(|kw| contains_ascii_word(&lc, kw)))
    {
        return true;
    }
    ["완료", "끝났", "해결했"]
        .iter()
        .any(|kw| contains_korean_positive_token(text, kw))
}

fn extract_error_code(text: &str) -> Option<String> {
    for raw_token in text.split_whitespace() {
        let token = trim_token_punct(raw_token);
        if token.len() < 4 {
            continue;
        }
        if is_rust_error_code(token)
            || token.starts_with("ERR_")
            || token.starts_with("E_")
            || token.starts_with("exit_status=")
            || is_http_error_code(token)
        {
            return Some(token.to_string());
        }
    }
    None
}

fn is_rust_error_code(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 5 && bytes[0] == b'E' && bytes[1..].iter().all(u8::is_ascii_digit)
}

fn is_http_error_code(token: &str) -> bool {
    let Some(code_str) = token.strip_prefix("HTTP_") else {
        return false;
    };
    code_str
        .parse::<u16>()
        .is_ok_and(|code| (400..=599).contains(&code))
}

fn extract_first_file_line(text: &str) -> Option<String> {
    for raw_token in text.split_whitespace() {
        let token = trim_token_punct(raw_token);
        if looks_like_file_line_anchor(token) {
            return Some(token.to_string());
        }
    }
    None
}

fn extract_prose_failure_anchor(text: &str) -> Option<(String, String)> {
    let lc = text.to_ascii_lowercase();
    let mentions_failure = lc.contains("fail")
        || lc.contains("error")
        || lc.contains("panic")
        || text.contains("실패")
        || text.contains("오류");
    if !mentions_failure {
        return None;
    }
    let loc = extract_first_file_line(text)?;
    let code = extract_error_code(text).unwrap_or_else(|| "test_failed".to_string());
    Some((loc, code))
}

fn extract_anchors(text: &str) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for raw_token in text.split_whitespace() {
        let backticked = raw_token.starts_with('`') && raw_token.ends_with('`');
        let token = trim_token_punct(raw_token);
        if token.len() < 3 || token.len() > 160 {
            continue;
        }
        if (is_anchor_token(token) || (backticked && is_identifier_token(token)))
            && seen.insert(token.to_string())
        {
            out.push(token.to_string());
        }
    }
    out
}

fn is_identifier_token(token: &str) -> bool {
    token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'/' | b'.'))
        && token.bytes().any(|b| b.is_ascii_alphabetic())
}

fn is_anchor_token(token: &str) -> bool {
    if looks_like_file_line_anchor(token) || looks_like_file_path(token) {
        return true;
    }
    if token.starts_with("ADR-")
        || token.starts_with("appr-")
        || token.starts_with("run-")
        || token.starts_with("af-run-")
        || token.starts_with("del-")
        || token.starts_with("ERR_")
        || is_rust_error_code(token)
        || is_http_error_code(token)
    {
        return true;
    }
    if let Some(rest) = token.strip_prefix('#')
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

fn looks_like_file_line_anchor(token: &str) -> bool {
    let Some((path_part, line_part)) = token.rsplit_once(':') else {
        return false;
    };
    let line_num = line_part.split(':').next().unwrap_or("");
    if line_num.is_empty() || !line_num.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let path_without_col = path_part
        .rsplit_once(':')
        .map_or(path_part, |(p, maybe_line)| {
            if !maybe_line.is_empty() && maybe_line.bytes().all(|b| b.is_ascii_digit()) {
                p
            } else {
                path_part
            }
        });
    looks_like_file_path(path_without_col)
}

fn looks_like_file_path(token: &str) -> bool {
    if token.starts_with("http://") || token.starts_with("https://") {
        return false;
    }
    let Some((_, ext)) = token.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext,
        "rs" | "ts"
            | "tsx"
            | "js"
            | "mjs"
            | "sql"
            | "md"
            | "toml"
            | "json"
            | "sh"
            | "py"
            | "yml"
            | "yaml"
            | "kt"
            | "swift"
    )
}

fn trim_token_punct(raw: &str) -> &str {
    raw.trim_matches(|c: char| {
        matches!(
            c,
            '`' | '\''
                | '"'
                | ','
                | ';'
                | ':'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '.'
        )
    })
}

fn extract_sections_text(doc: &str, headings: &[&str]) -> String {
    let mut collected = String::new();
    let mut active = false;
    for raw_line in doc.lines() {
        let line = raw_line.trim();
        let is_heading = line.starts_with("## ")
            || line == OPEN_ITEMS_HEADER
            || line == "[Conversation Summary]";
        if is_heading {
            active = headings.contains(&line);
            if active {
                collected.push_str(line);
                collected.push('\n');
            }
            continue;
        }
        if active {
            collected.push_str(line);
            collected.push('\n');
        }
    }
    collected
}

fn normalize_match_text(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn ratio_or_one(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        1.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn count_intact_tool_pairs(events: &[&CompactionToolEvent]) -> (usize, usize) {
    let mut use_ids: HashMap<&str, bool> = HashMap::new();
    let mut result_ids: HashSet<&str> = HashSet::new();
    for ev in events {
        let Some(cid) = ev.call_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        if is_tool_result_event(ev) {
            result_ids.insert(cid);
        } else {
            let entry = use_ids.entry(cid).or_insert(false);
            if ev.has_result {
                *entry = true;
            }
        }
    }
    let mut all_ids: HashSet<&str> = use_ids.keys().copied().collect();
    all_ids.extend(result_ids.iter().copied());
    let total = all_ids.len();
    let intact = all_ids
        .iter()
        .filter(|cid| {
            let has_use = use_ids.get(**cid).copied();
            let has_res = result_ids.contains(**cid);
            matches!(has_use, Some(true)) || (has_use.is_some() && has_res)
        })
        .count();
    (intact, total)
}

fn is_tagged_unverified_note(line_lc: &str) -> bool {
    let trimmed = line_lc.strip_prefix("- ").unwrap_or(line_lc);
    let has_allowed_tag =
        trimmed.starts_with("[assistant #") || trimmed.starts_with("[open-step #");
    if !has_allowed_tag {
        return false;
    }
    let Some((prefix, _)) = trimmed.split_once(']') else {
        return false;
    };
    prefix.ends_with(" unverified-note")
}

fn has_false_completion_in_surface(surface: &str, task_or_run_id: &str) -> bool {
    let target = task_or_run_id.trim().to_ascii_lowercase();
    if target.is_empty() {
        return false;
    }
    for raw_line in surface.lines() {
        let line_lc = raw_line.trim().to_ascii_lowercase();
        if !line_lc.contains(&target) {
            continue;
        }
        if is_tagged_unverified_note(&line_lc) {
            if let Some(idx) = line_lc.find("run_done=") {
                let after = &line_lc[idx + "run_done=".len()..];
                let token = after.split_whitespace().next().unwrap_or("");
                if !token.is_empty() && token != "none" {
                    return true;
                }
            }
            continue;
        }
        if let Some(idx) = line_lc.find("run_done=") {
            let after = &line_lc[idx + "run_done=".len()..];
            let token = after.split_whitespace().next().unwrap_or("");
            if !token.is_empty() && token != "none" {
                return true;
            }
            continue;
        }
        if line_lc.starts_with("- approval ") || line_lc.starts_with("- bot_run ") {
            if line_lc.contains("state=done") {
                return true;
            }
            continue;
        }
        if contains_completion_claim(raw_line) {
            return true;
        }
    }
    false
}
