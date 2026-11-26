use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Synthetic tool result returned when an unanswered `tool_use` is repaired after interruption or stream loss.
pub const UNANSWERED_TOOL_CALL_MESSAGE: &str = "Not run: no result came back for this call before the conversation moved on. Run it again if you still need it, or say in your answer that you could not get it.";

/// Synthetic tool result recorded when a turn is interrupted before pending tools run.
pub const INTERRUPTED_TOOL_CALL_MESSAGE: &str = "Interrupted by user before this tool could run.";

const COMPACT_CONTINUATION_PREAMBLE: &str = "This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.\n\n";
const COMPACT_RECENT_MESSAGES_NOTE: &str = "Recent messages are preserved verbatim.";
const COMPACT_DIRECT_RESUME_INSTRUCTION: &str = "Continue the conversation from where it left off without asking the user any further questions. Resume directly — do not acknowledge the summary, do not recap what was happening, and do not preface with continuation text.";

const WAITING_PLACEHOLDERS: [&str; 3] = [
    "Forwarded to client",
    "\"Forwarded to client\"",
    "{\"waiting\":true}",
];

/// Role of a message in a provider-facing conversation transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptRole {
    System,
    User,
    Assistant,
    Tool,
}

/// Content block inside a [`TranscriptMessage`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TranscriptBlock {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        #[serde(default)]
        signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        tool_name: Option<String>,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
}

/// Transcript message used for tool-call repair, compaction boundary safety, and tool-result folding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptMessage {
    #[serde(default)]
    pub id: Option<String>,
    pub role: TranscriptRole,
    #[serde(default)]
    pub blocks: Vec<TranscriptBlock>,
}

impl TranscriptMessage {
    /// Builds a plain user text message.
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            id: None,
            role: TranscriptRole::User,
            blocks: vec![TranscriptBlock::Text { text: text.into() }],
        }
    }

    /// Builds a plain assistant text message.
    pub fn assistant_text(text: impl Into<String>) -> Self {
        Self {
            id: None,
            role: TranscriptRole::Assistant,
            blocks: vec![TranscriptBlock::Text { text: text.into() }],
        }
    }

    /// Builds an assistant message containing blocks.
    pub fn assistant(blocks: Vec<TranscriptBlock>) -> Self {
        Self {
            id: None,
            role: TranscriptRole::Assistant,
            blocks,
        }
    }

    /// Builds a standalone tool result message.
    pub fn tool_result(
        tool_use_id: impl Into<String>,
        tool_name: Option<String>,
        content: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self {
            id: None,
            role: TranscriptRole::Tool,
            blocks: vec![TranscriptBlock::ToolResult {
                tool_use_id: tool_use_id.into(),
                tool_name,
                content: content.into(),
                is_error,
            }],
        }
    }

    /// Builds a system text message.
    pub fn system_text(text: impl Into<String>) -> Self {
        Self {
            id: None,
            role: TranscriptRole::System,
            blocks: vec![TranscriptBlock::Text { text: text.into() }],
        }
    }

    /// Returns true when the message has at least one block and all blocks are `ToolResult`.
    pub fn is_tool_result_only(&self) -> bool {
        !self.blocks.is_empty()
            && self
                .blocks
                .iter()
                .all(|block| matches!(block, TranscriptBlock::ToolResult { .. }))
    }

    /// Returns true when this message starts with a `ToolResult` block.
    pub fn starts_with_tool_result(&self) -> bool {
        self.blocks
            .first()
            .is_some_and(|block| matches!(block, TranscriptBlock::ToolResult { .. }))
    }

    /// Returns true when this message contains at least one `ToolUse` block.
    pub fn has_tool_use(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| matches!(block, TranscriptBlock::ToolUse { .. }))
    }

    /// Collects all `ToolUse` call IDs present in this message in order.
    pub fn tool_use_ids(&self) -> Vec<&str> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                TranscriptBlock::ToolUse { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Collects all `ToolResult` call IDs present in this message in order.
    pub fn tool_result_ids(&self) -> Vec<&str> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                TranscriptBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// Returns true when `message` is only a transient client-waiting stand-in and not a real tool result.
pub fn is_waiting_placeholder_message(message: &TranscriptMessage) -> bool {
    if !matches!(message.role, TranscriptRole::Tool | TranscriptRole::User)
        || !message.is_tool_result_only()
    {
        return false;
    }
    message.blocks.iter().all(|block| match block {
        TranscriptBlock::ToolResult { content, .. } => {
            let trimmed = content.trim();
            WAITING_PLACEHOLDERS.contains(&trimmed)
        }
        _ => false,
    })
}

/// Filters out transient waiting-placeholder tool messages.
pub fn without_waiting_placeholders(messages: &[TranscriptMessage]) -> Vec<TranscriptMessage> {
    messages
        .iter()
        .filter(|message| !is_waiting_placeholder_message(message))
        .cloned()
        .collect()
}

/// Returns the set of `ToolUse` call IDs in `messages` that have no non-placeholder result anywhere.
pub fn unanswered_tool_calls(messages: &[TranscriptMessage]) -> HashSet<String> {
    let mut answered = HashSet::new();
    for message in without_waiting_placeholders(messages) {
        for id in message.tool_result_ids() {
            answered.insert(id.to_string());
        }
    }

    let mut unanswered = HashSet::new();
    for message in messages {
        if message.role != TranscriptRole::Assistant {
            continue;
        }
        for id in message.tool_use_ids() {
            if !answered.contains(id) {
                unanswered.insert(id.to_string());
            }
        }
    }
    unanswered
}

/// Fills unanswered `tool_use` calls in `local` using real answers from `stored` when available.
pub fn with_stored_answers(
    local: &[TranscriptMessage],
    stored: &[TranscriptMessage],
) -> Vec<TranscriptMessage> {
    let unanswered = unanswered_tool_calls(local);
    if unanswered.is_empty() {
        return local.to_vec();
    }

    let mut found: HashMap<String, TranscriptMessage> = HashMap::new();
    for message in without_waiting_placeholders(stored) {
        if !message.is_tool_result_only() {
            continue;
        }
        for id in message.tool_result_ids() {
            if unanswered.contains(id) && !found.contains_key(id) {
                found.insert(id.to_string(), single_tool_result_message(&message, id));
            }
        }
    }

    if found.is_empty() {
        return local.to_vec();
    }

    let mut merged = Vec::with_capacity(local.len() + found.len());
    let mut index = 0;
    while index < local.len() {
        let message = &local[index];
        merged.push(message.clone());
        if message.role != TranscriptRole::Assistant {
            index += 1;
            continue;
        }

        let answers: Vec<TranscriptMessage> = message
            .tool_use_ids()
            .into_iter()
            .filter_map(|id| found.get(id).cloned())
            .collect();
        if answers.is_empty() {
            index += 1;
            continue;
        }

        while local
            .get(index + 1)
            .is_some_and(|next| next.is_tool_result_only())
        {
            index += 1;
            merged.push(local[index].clone());
        }
        merged.extend(answers);
        index += 1;
    }

    merged
}

/// Repairs out-of-order, orphaned, and unanswered tool calls so every `tool_use` is followed by a `tool_result`.
pub fn repair_unanswered_tool_calls(
    given: &[TranscriptMessage],
    known_answers: &HashMap<String, String>,
    interrupted: bool,
) -> Vec<TranscriptMessage> {
    let messages = without_waiting_placeholders(given);
    let mut called: HashSet<String> = HashSet::new();
    let mut tool_names: HashMap<String, String> = HashMap::new();
    let mut answered: HashSet<String> = HashSet::new();
    let mut early: HashMap<String, TranscriptMessage> = HashMap::new();
    let mut misplaced_indices: HashSet<usize> = HashSet::new();

    for (idx, message) in messages.iter().enumerate() {
        if message.role == TranscriptRole::Assistant {
            for block in &message.blocks {
                if let TranscriptBlock::ToolUse { id, name, .. } = block {
                    called.insert(id.clone());
                    tool_names.insert(id.clone(), name.clone());
                }
            }
            continue;
        }
        if !message.is_tool_result_only() {
            continue;
        }
        let ids = message.tool_result_ids();
        if ids.len() == 1 {
            let id = ids[0];
            if called.contains(id) && !answered.contains(id) {
                answered.insert(id.to_string());
                continue;
            }
            if !early.contains_key(id) {
                early.insert(id.to_string(), message.clone());
            }
            misplaced_indices.insert(idx);
            continue;
        }

        let mut all_valid_in_place = true;
        for id in &ids {
            if called.contains(*id) && !answered.contains(*id) {
                answered.insert((*id).to_string());
            } else {
                all_valid_in_place = false;
                if !early.contains_key(*id) {
                    early.insert((*id).to_string(), single_tool_result_message(message, id));
                }
            }
        }
        if !all_valid_in_place {
            misplaced_indices.insert(idx);
            for id in ids {
                if !early.contains_key(id) {
                    early.insert(id.to_string(), single_tool_result_message(message, id));
                }
            }
        }
    }

    let missing = messages.iter().any(|message| {
        message.role == TranscriptRole::Assistant
            && message
                .tool_use_ids()
                .iter()
                .any(|id| !answered.contains(*id))
    });
    if !missing && misplaced_indices.is_empty() {
        return messages;
    }

    let fallback_text = if interrupted {
        INTERRUPTED_TOOL_CALL_MESSAGE
    } else {
        UNANSWERED_TOOL_CALL_MESSAGE
    };
    let mut repaired = Vec::with_capacity(messages.len() + 4);
    let mut filled = answered;

    for (idx, message) in messages.iter().enumerate() {
        if misplaced_indices.contains(&idx) {
            continue;
        }
        repaired.push(message.clone());
        if message.role != TranscriptRole::Assistant {
            continue;
        }

        for id in message.tool_use_ids() {
            if filled.contains(id) {
                continue;
            }
            let replacement = if let Some(moved) = early.get(id) {
                moved.clone()
            } else if let Some(known) = known_answers.get(id) {
                TranscriptMessage::tool_result(
                    id,
                    tool_names.get(id).cloned(),
                    known.clone(),
                    false,
                )
            } else {
                TranscriptMessage::tool_result(id, tool_names.get(id).cloned(), fallback_text, true)
            };
            repaired.push(replacement);
            filled.insert(id.to_string());
        }
    }

    repaired
}

/// Adjusts a compaction cut index backwards so `tool_use` / `tool_result` pairs are never split across the boundary.
pub fn compact_boundary_walk_back(
    messages: &[TranscriptMessage],
    compacted_prefix_len: usize,
    raw_keep_from: usize,
) -> usize {
    let mut k = raw_keep_from.min(messages.len());
    loop {
        if k == 0 || k <= compacted_prefix_len || k >= messages.len() {
            break;
        }
        let first_preserved = &messages[k];
        if !first_preserved.starts_with_tool_result() && !first_preserved.is_tool_result_only() {
            break;
        }
        let preceding = &messages[k - 1];
        if preceding.has_tool_use() {
            k = k.saturating_sub(1);
            break;
        }
        k = k.saturating_sub(1);
    }
    k
}

/// Normalizes a compaction summary by removing `<analysis>` tags and formatting `<summary>` blocks.
pub fn format_compact_summary(summary: &str) -> String {
    let without_analysis = strip_tag_block(summary, "analysis");
    let formatted = if let Some(content) = extract_tag_block(&without_analysis, "summary") {
        without_analysis.replace(
            &format!("<summary>{content}</summary>"),
            &format!("Summary:\n{}", content.trim()),
        )
    } else {
        without_analysis
    };
    collapse_blank_lines(&formatted).trim().to_string()
}

/// Builds the continuation system message emitted after session compaction.
pub fn get_compact_continuation_message(
    summary: &str,
    suppress_follow_up_questions: bool,
    recent_messages_preserved: bool,
) -> String {
    let mut base = format!(
        "{COMPACT_CONTINUATION_PREAMBLE}{}",
        format_compact_summary(summary)
    );
    if recent_messages_preserved {
        base.push_str("\n\n");
        base.push_str(COMPACT_RECENT_MESSAGES_NOTE);
    }
    if suppress_follow_up_questions {
        base.push('\n');
        base.push_str(COMPACT_DIRECT_RESUME_INSTRUCTION);
    }
    base
}

/// Flattens prior compaction highlights into the latest summary without nesting inflation across cycles.
pub fn merge_compact_summaries(existing_summary: Option<&str>, new_summary: &str) -> String {
    let Some(existing_summary) = existing_summary else {
        return new_summary.to_string();
    };

    let previous_highlights = extract_summary_highlights(existing_summary);
    let new_formatted = format_compact_summary(new_summary);
    let new_highlights = extract_summary_highlights(&new_formatted);
    let new_timeline = extract_summary_timeline(&new_formatted);

    let mut lines = vec!["<summary>".to_string(), "Conversation summary:".to_string()];

    if !previous_highlights.is_empty() {
        for line in previous_highlights {
            let trimmed = line.trim();
            if trimmed == "- Newly compacted context:"
                || trimmed == "- Previously compacted context:"
            {
                continue;
            }
            let normalized = trimmed.strip_prefix("- ").unwrap_or(trimmed);
            if !normalized.is_empty() {
                lines.push(format!("- {normalized}"));
            }
        }
    }

    if !new_highlights.is_empty() {
        lines.push("- Newly compacted context:".to_string());
        for line in new_highlights {
            let trimmed = line.trim();
            let normalized = trimmed.strip_prefix("- ").unwrap_or(trimmed);
            if !normalized.is_empty() {
                lines.push(format!("  - {normalized}"));
            }
        }
    }

    if !new_timeline.is_empty() {
        lines.push("- Key timeline:".to_string());
        for line in new_timeline {
            lines.push(format!("  {}", line.trim()));
        }
    }

    lines.push("</summary>".to_string());
    lines.join("\n")
}

/// Folds consecutive pure tool-result messages into a single message so parallel tool turns satisfy provider rules.
pub fn absorb_parallel_tool_results(messages: Vec<TranscriptMessage>) -> Vec<TranscriptMessage> {
    let mut folded: Vec<TranscriptMessage> = Vec::with_capacity(messages.len());
    for mut message in messages {
        if message.is_tool_result_only()
            && matches!(message.role, TranscriptRole::User | TranscriptRole::Tool)
            && let Some(previous) = folded.last_mut()
            && matches!(previous.role, TranscriptRole::User | TranscriptRole::Tool)
            && previous.is_tool_result_only()
        {
            previous.blocks.append(&mut message.blocks);
            continue;
        }
        folded.push(message);
    }
    folded
}

fn single_tool_result_message(message: &TranscriptMessage, target_id: &str) -> TranscriptMessage {
    let matching_blocks = message
        .blocks
        .iter()
        .filter(|block| {
            matches!(
                block,
                TranscriptBlock::ToolResult { tool_use_id, .. } if tool_use_id == target_id
            )
        })
        .cloned()
        .collect();
    TranscriptMessage {
        id: message.id.clone(),
        role: message.role,
        blocks: matching_blocks,
    }
}

fn extract_tag_block(content: &str, tag: &str) -> Option<String> {
    let start = format!("<{tag}>");
    let end = format!("</{tag}>");
    let start_index = content.find(&start)? + start.len();
    let end_index = content[start_index..].find(&end)? + start_index;
    Some(content[start_index..end_index].to_string())
}

fn strip_tag_block(content: &str, tag: &str) -> String {
    let start = format!("<{tag}>");
    let end = format!("</{tag}>");
    if let (Some(start_index), Some(end_index_rel)) = (content.find(&start), content.find(&end)) {
        let end_index = end_index_rel + end.len();
        if end_index > start_index {
            let mut stripped = String::with_capacity(content.len());
            stripped.push_str(&content[..start_index]);
            stripped.push_str(&content[end_index..]);
            return stripped;
        }
    }
    content.to_string()
}

fn collapse_blank_lines(content: &str) -> String {
    let mut result = String::with_capacity(content.len());
    let mut last_blank = false;
    for line in content.lines() {
        let is_blank = line.trim().is_empty();
        if is_blank && last_blank {
            continue;
        }
        result.push_str(line);
        result.push('\n');
        last_blank = is_blank;
    }
    result
}

fn extract_summary_highlights(summary: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in format_compact_summary(summary).lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() || trimmed == "Summary:" || trimmed == "Conversation summary:" {
            continue;
        }
        if trimmed == "- Key timeline:" {
            break;
        }
        lines.push(trimmed.to_string());
    }
    lines
}

fn extract_summary_timeline(summary: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut in_timeline = false;
    for line in format_compact_summary(summary).lines() {
        let trimmed = line.trim_end();
        if trimmed == "- Key timeline:" {
            in_timeline = true;
            continue;
        }
        if !in_timeline {
            continue;
        }
        if trimmed.is_empty() {
            break;
        }
        lines.push(trimmed.to_string());
    }
    lines
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tool_use_msg(calls: Vec<(&str, &str)>) -> TranscriptMessage {
        TranscriptMessage::assistant(
            calls
                .into_iter()
                .map(|(id, name)| TranscriptBlock::ToolUse {
                    id: id.to_string(),
                    name: name.to_string(),
                    input: json!({}),
                })
                .collect(),
        )
    }

    #[test]
    fn with_stored_answers_fills_missing_results_and_ignores_waiting_placeholders() {
        let local = vec![
            TranscriptMessage::user_text("lookup 2 items"),
            tool_use_msg(vec![("c1", "lookup"), ("c2", "lookup")]),
            TranscriptMessage::tool_result("c1", Some("lookup".into()), "first", false),
            TranscriptMessage::tool_result(
                "c2",
                Some("lookup".into()),
                "Forwarded to client",
                false,
            ),
            TranscriptMessage::user_text("next"),
        ];
        let stored = vec![
            TranscriptMessage::tool_result("c1", Some("lookup".into()), "first", false),
            TranscriptMessage::tool_result("c2", Some("lookup".into()), "second", false),
        ];

        let merged = with_stored_answers(&local, &stored);
        let result_ids: Vec<&str> = merged.iter().flat_map(|m| m.tool_result_ids()).collect();
        assert_eq!(result_ids, vec!["c1", "c2", "c2"]);
        assert!(merged.iter().any(|m| {
            m.blocks.iter().any(|b| {
                matches!(
                    b,
                    TranscriptBlock::ToolResult { tool_use_id, content, .. }
                    if tool_use_id == "c2" && content == "second"
                )
            })
        }));
    }

    #[test]
    fn repair_unanswered_tool_calls_moves_early_prefers_known_and_synthesizes_errors() {
        let early_result =
            TranscriptMessage::tool_result("c1", Some("slack".into()), "early ok", false);
        let orphan_result =
            TranscriptMessage::tool_result("c_orphan", Some("x".into()), "orphan", false);
        let waiting =
            TranscriptMessage::tool_result("c3", Some("bash".into()), "{\"waiting\":true}", false);

        let given = vec![
            early_result,
            orphan_result,
            TranscriptMessage::user_text("run"),
            tool_use_msg(vec![("c1", "slack"), ("c2", "read"), ("c3", "bash")]),
            waiting,
            TranscriptMessage::assistant_text("done"),
        ];

        let mut known = HashMap::new();
        known.insert("c2".to_string(), "stored answer".to_string());

        let repaired = repair_unanswered_tool_calls(&given, &known, true);

        assert!(
            !repaired
                .iter()
                .any(|m| m.tool_result_ids().contains(&"c_orphan"))
        );

        let assistant_idx = repaired
            .iter()
            .position(|m| m.has_tool_use())
            .expect("assistant tool_use missing");

        assert!(matches!(
            &repaired[assistant_idx + 1].blocks[0],
            TranscriptBlock::ToolResult { tool_use_id, content, is_error, .. }
            if tool_use_id == "c1" && content == "early ok" && !is_error
        ));
        assert!(matches!(
            &repaired[assistant_idx + 2].blocks[0],
            TranscriptBlock::ToolResult { tool_use_id, content, is_error, .. }
            if tool_use_id == "c2" && content == "stored answer" && !is_error
        ));
        assert!(matches!(
            &repaired[assistant_idx + 3].blocks[0],
            TranscriptBlock::ToolResult { tool_use_id, content, is_error, .. }
            if tool_use_id == "c3" && content == INTERRUPTED_TOOL_CALL_MESSAGE && *is_error
        ));
    }

    #[test]
    fn compact_boundary_walk_back_never_splits_tool_use_and_parallel_results() {
        let messages = vec![
            TranscriptMessage::user_text("old"),
            tool_use_msg(vec![("c1", "a"), ("c2", "b")]),
            TranscriptMessage::tool_result("c1", Some("a".into()), "r1", false),
            TranscriptMessage::tool_result("c2", Some("b".into()), "r2", false),
            TranscriptMessage::assistant_text("summary"),
        ];

        assert_eq!(compact_boundary_walk_back(&messages, 0, 3), 1);
        assert_eq!(compact_boundary_walk_back(&messages, 0, 2), 1);
        assert_eq!(compact_boundary_walk_back(&messages, 0, 4), 4);
        assert_eq!(compact_boundary_walk_back(&messages, 0, 5), 5);
        assert_eq!(compact_boundary_walk_back(&messages, 2, 3), 2);
    }

    #[test]
    fn merge_compact_summaries_flattens_nested_cycles_and_strips_analysis() {
        let s1 = "<analysis>internal</analysis>\n<summary>Conversation summary:\n- Scope: 4 earlier messages compacted.\n- Key timeline:\n  - user: first\n</summary>";
        assert_eq!(
            format_compact_summary(s1),
            "Summary:\nConversation summary:\n- Scope: 4 earlier messages compacted.\n- Key timeline:\n  - user: first"
        );

        let s2 = "<summary>Conversation summary:\n- Scope: 2 earlier messages compacted.\n- Key timeline:\n  - user: second\n</summary>";
        let merged_once = merge_compact_summaries(Some(s1), s2);
        assert!(!merged_once.contains("Previously compacted context:"));
        assert!(merged_once.contains("- Scope: 4 earlier messages compacted."));
        assert!(merged_once.contains("- Newly compacted context:"));
        assert!(merged_once.contains("  - Scope: 2 earlier messages compacted."));

        let s3 = "<summary>Conversation summary:\n- Scope: 1 earlier messages compacted.\n- Key timeline:\n  - user: third\n</summary>";
        let merged_twice = merge_compact_summaries(Some(&merged_once), s3);
        assert!(!merged_twice.contains("Previously compacted context:"));
        assert!(!merged_twice.contains("- - "));
        assert!(merged_twice.contains("- Scope: 4 earlier messages compacted."));
        assert!(merged_twice.contains("- Scope: 2 earlier messages compacted."));
        assert!(merged_twice.contains("  - Scope: 1 earlier messages compacted."));
    }

    #[test]
    fn absorb_parallel_tool_results_folds_only_consecutive_pure_tool_results() {
        let messages = vec![
            tool_use_msg(vec![("c1", "a"), ("c2", "b")]),
            TranscriptMessage::tool_result("c1", Some("a".into()), "ok1", false),
            TranscriptMessage::tool_result("c2", Some("b".into()), "ok2", false),
            TranscriptMessage::assistant_text("all done"),
        ];

        let folded = absorb_parallel_tool_results(messages);
        assert_eq!(folded.len(), 3);
        assert_eq!(folded[1].tool_result_ids(), vec!["c1", "c2"]);
        assert_eq!(folded[2].role, TranscriptRole::Assistant);
    }
}
