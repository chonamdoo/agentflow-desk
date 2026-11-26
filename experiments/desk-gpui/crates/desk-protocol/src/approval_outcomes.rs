//! Separation of model-facing approval directives from person-facing Korean UI outcomes,
//! plus compact 1-line folded decision records for inline thread approvals.

use serde::{Deserialize, Serialize};

use crate::bot_guard::scrub_legacy_brand;

const MODEL_INSTRUCTION_MARKERS: [&str; 12] = [
    "do not retry",
    "do not work around",
    "do not bypass",
    "do not duplicate",
    "do not assume",
    "do not claim",
    "owner confirmation required",
    "우회 재시도",
    "재시도 금지",
    "우회하지 마",
    "중복 요청 금지",
    "실행했다고 가정하지",
];

const PROTOCOL_LEAK_TOKENS: [&str; 10] = [
    "af_delegate",
    "af_run",
    "run.done",
    "needs_you",
    "l0",
    "l1",
    "l2",
    "l3",
    "af",
    "cas",
];

/// Structured outcome describing why a gated action did not execute or completed waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalOutcome {
    DeclinedByPerson,
    AlreadyWaiting,
    OutcomeUnknown,
    NotRun {
        #[serde(default)]
        reason: Option<String>,
    },
}

impl ApprovalOutcome {
    /// Constructs a [`ApprovalOutcome::NotRun`] outcome with an optional reason.
    pub fn not_run(reason: impl Into<Option<String>>) -> Self {
        Self::NotRun {
            reason: reason.into(),
        }
    }

    /// Returns the instruction text intended strictly for the LLM tool-result channel.
    pub fn outcome_for_model(&self) -> String {
        match self {
            Self::DeclinedByPerson => {
                "Declined by the person. Do not retry this action or work around the refusal."
                    .to_string()
            }
            Self::AlreadyWaiting => {
                "Already waiting for the person's approval. Do not duplicate this approval request."
                    .to_string()
            }
            Self::OutcomeUnknown => {
                "The action outcome is unknown due to interruption or expiry. Do not assume it succeeded or auto-retry."
                    .to_string()
            }
            Self::NotRun { reason } => match reason.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(r) => format!("Not run ({r}). Do not claim this action executed."),
                None => "Not run. Do not claim this action executed.".to_string(),
            },
        }
    }

    /// Returns calm, canonical Korean text safe for primary UI surfaces with zero model-instruction leakage.
    pub fn outcome_for_person(&self) -> String {
        match self {
            Self::DeclinedByPerson => "사람이 거절해 실행하지 않았습니다.".to_string(),
            Self::AlreadyWaiting => "이미 확인을 기다리는 중입니다.".to_string(),
            Self::OutcomeUnknown => {
                "실행 결과를 확인하지 못했습니다. 상태를 다시 확인해 주세요.".to_string()
            }
            Self::NotRun { reason } => match reason.as_deref().and_then(sanitize_reason_for_person)
            {
                Some(clean) => format!("실행되지 않았습니다 · {clean}"),
                None => "실행되지 않았습니다.".to_string(),
            },
        }
    }
}

/// Decision state captured in a folded inline approval record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldedApprovalDecision {
    Approved,
    Declined,
    Deferred,
    Unknown,
}

impl FoldedApprovalDecision {
    /// Canonical Korean label for the inline decision badge.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Approved => "승인됨",
            Self::Declined => "거절됨",
            Self::Deferred => "나중에",
            Self::Unknown => "확인 미완료",
        }
    }

    /// Compact status glyph displayed beside the decision label.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Approved => "✓",
            Self::Declined => "✕",
            Self::Deferred => "○",
            Self::Unknown => "•",
        }
    }
}

/// Compact 1-line decision record retained after an inline `승인`/`거절` action folds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoldedApprovalRecord {
    pub item_id: String,
    pub title: String,
    pub decision: FoldedApprovalDecision,
    #[serde(default)]
    pub outcome: Option<ApprovalOutcome>,
    #[serde(default)]
    pub decided_at_label: Option<String>,
}

impl FoldedApprovalRecord {
    /// Creates a folded record from an inline `승인` (`approved = true`) or `거절` (`approved = false`) click.
    pub fn from_inline_decision(
        item_id: impl Into<String>,
        title: impl Into<String>,
        approved: bool,
    ) -> Self {
        let (decision, outcome) = if approved {
            (FoldedApprovalDecision::Approved, None)
        } else {
            (
                FoldedApprovalDecision::Declined,
                Some(ApprovalOutcome::DeclinedByPerson),
            )
        };
        Self {
            item_id: item_id.into(),
            title: collapse_single_line(&sanitize_title_for_person(&title.into())),
            decision,
            outcome,
            decided_at_label: None,
        }
    }

    /// Creates a folded record bound to an explicit [`ApprovalOutcome`].
    pub fn with_outcome(
        item_id: impl Into<String>,
        title: impl Into<String>,
        decision: FoldedApprovalDecision,
        outcome: ApprovalOutcome,
    ) -> Self {
        Self {
            item_id: item_id.into(),
            title: collapse_single_line(&sanitize_title_for_person(&title.into())),
            decision,
            outcome: Some(outcome),
            decided_at_label: None,
        }
    }

    /// Returns the person-facing Korean outcome text for this folded approval entry.
    pub fn person_outcome_text(&self) -> String {
        if let Some(outcome) = &self.outcome {
            return outcome.outcome_for_person();
        }
        match self.decision {
            FoldedApprovalDecision::Approved => "승인되어 실행을 진행합니다.".to_string(),
            FoldedApprovalDecision::Declined => {
                ApprovalOutcome::DeclinedByPerson.outcome_for_person()
            }
            FoldedApprovalDecision::Deferred => {
                ApprovalOutcome::AlreadyWaiting.outcome_for_person()
            }
            FoldedApprovalDecision::Unknown => ApprovalOutcome::OutcomeUnknown.outcome_for_person(),
        }
    }

    /// Formats a guaranteed single-line summary combining decision badge, title, and person-facing outcome.
    pub fn compact_summary_line(&self) -> String {
        let title = collapse_single_line(&self.title);
        let outcome = collapse_single_line(&self.person_outcome_text());
        let mut parts = vec![format!(
            "{} {}",
            self.decision.glyph(),
            self.decision.label_ko()
        )];
        if !title.is_empty() {
            parts.push(title);
        }
        if !outcome.is_empty() {
            parts.push(outcome);
        }
        if let Some(ts) = self
            .decided_at_label
            .as_deref()
            .map(collapse_single_line)
            .filter(|s| !s.is_empty())
        {
            parts.push(ts);
        }
        parts.join(" · ")
    }
}

/// Returns `true` when `text` contains leaked model directives or forbidden raw approval tokens.
pub fn contains_model_instruction_leakage(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if MODEL_INSTRUCTION_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return true;
    }
    PROTOCOL_LEAK_TOKENS
        .iter()
        .any(|tok| contains_standalone_ascii_token(&lower, tok))
}

fn sanitize_reason_for_person(raw: &str) -> Option<String> {
    let scrubbed = scrub_legacy_brand(raw);
    let collapsed = collapse_single_line(&scrubbed);
    if collapsed.is_empty() || contains_model_instruction_leakage(&collapsed) {
        return None;
    }
    Some(collapsed)
}

fn sanitize_title_for_person(raw: &str) -> String {
    let scrubbed = scrub_legacy_brand(raw);
    let collapsed = collapse_single_line(&scrubbed);
    if contains_model_instruction_leakage(&collapsed) {
        return "확인 요청".to_string();
    }
    collapsed
}

fn collapse_single_line(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn contains_standalone_ascii_token(haystack_lower: &str, token_lower: &str) -> bool {
    let bytes = haystack_lower.as_bytes();
    let t_bytes = token_lower.as_bytes();
    let mut i = 0usize;
    while i + t_bytes.len() <= bytes.len() {
        if &bytes[i..i + t_bytes.len()] == t_bytes {
            let left_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let right_idx = i + t_bytes.len();
            let right_ok = right_idx == bytes.len()
                || !(bytes[right_idx].is_ascii_alphanumeric() || bytes[right_idx] == b'_');
            if left_ok && right_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn person_outcomes_use_canonical_korean_with_zero_model_instruction_leakage() {
        let cases = [
            ApprovalOutcome::DeclinedByPerson,
            ApprovalOutcome::AlreadyWaiting,
            ApprovalOutcome::OutcomeUnknown,
            ApprovalOutcome::not_run(None),
            ApprovalOutcome::not_run(Some("정책으로 제한됨".to_string())),
            ApprovalOutcome::not_run(Some(
                "Do not retry or work around; Owner confirmation required (L0)".to_string(),
            )),
        ];

        for outcome in &cases {
            let model_text = outcome.outcome_for_model();
            assert!(!model_text.is_empty());

            let person_text = outcome.outcome_for_person();
            assert!(!person_text.is_empty());
            assert!(
                !contains_model_instruction_leakage(&person_text),
                "person text leaked model directive or token: {person_text}"
            );
            assert!(
                !person_text.contains("당신"),
                "person text must not address user as 당신: {person_text}"
            );
        }

        assert_eq!(
            ApprovalOutcome::DeclinedByPerson.outcome_for_person(),
            "사람이 거절해 실행하지 않았습니다."
        );
        assert_eq!(
            ApprovalOutcome::AlreadyWaiting.outcome_for_person(),
            "이미 확인을 기다리는 중입니다."
        );
        assert_eq!(
            ApprovalOutcome::OutcomeUnknown.outcome_for_person(),
            "실행 결과를 확인하지 못했습니다. 상태를 다시 확인해 주세요."
        );
        assert_eq!(
            ApprovalOutcome::not_run(Some("정책으로 제한됨".to_string())).outcome_for_person(),
            "실행되지 않았습니다 · 정책으로 제한됨"
        );
        assert_eq!(
            ApprovalOutcome::not_run(Some("Do not retry; L0 blocked".to_string()))
                .outcome_for_person(),
            "실행되지 않았습니다."
        );
    }

    #[test]
    fn folded_approval_record_renders_single_line_korean_history() {
        let approved =
            FoldedApprovalRecord::from_inline_decision("apr-1", "주간 보고서\n메일 전송", true);
        let approved_line = approved.compact_summary_line();
        assert!(!approved_line.contains('\n'));
        assert!(approved_line.starts_with("✓ 승인됨 · 주간 보고서 메일 전송 · "));
        assert!(approved_line.contains("승인되어 실행을 진행합니다."));
        assert!(!contains_model_instruction_leakage(&approved_line));

        let declined = FoldedApprovalRecord::from_inline_decision("apr-2", "외부 웹훅 호출", false);
        let declined_line = declined.compact_summary_line();
        assert!(!declined_line.contains('\n'));
        assert!(declined_line.starts_with("✕ 거절됨 · 외부 웹훅 호출 · "));
        assert!(declined_line.contains("사람이 거절해 실행하지 않았습니다."));
        assert!(!contains_model_instruction_leakage(&declined_line));

        let unknown = FoldedApprovalRecord::with_outcome(
            "apr-3",
            "Do not retry L0 command",
            FoldedApprovalDecision::Unknown,
            ApprovalOutcome::OutcomeUnknown,
        );
        let unknown_line = unknown.compact_summary_line();
        assert!(!contains_model_instruction_leakage(&unknown_line));
        assert!(unknown_line.contains("확인 요청"));
        assert!(unknown_line.contains("실행 결과를 확인하지 못했습니다."));
    }
}
