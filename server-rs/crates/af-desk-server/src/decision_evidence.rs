use std::collections::{BTreeMap, HashSet};

use af_redact::{
    SecretVerdict, inspect_chat_markdown_for_persistence, is_bidi_or_invisible_control,
    strip_untrusted_control_and_bidi_chars,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::agy_routing::{bounded_trimmed_text, reject_unknown_keys, validate_readonly_web_url};
use crate::decision_grounding::GroundingSummary;

pub const MAX_CLAIMS_PER_LIST: usize = 3;
pub const MAX_EVIDENCE_PER_CLAIM: usize = 2;
pub const MAX_CLAIM_TEXT_CHARS: usize = 200;
pub const MAX_RECOMMENDATION_REASON_CHARS: usize = 300;
pub const MAX_RECOMMENDATION_EVIDENCE: usize = 3;
pub const MAX_AGENT_UNVERIFIED_ITEMS: usize = 8;
pub const MAX_UNVERIFIED_ITEMS: usize = 24;
pub const MAX_EVIDENCE_PATH_CHARS: usize = 256;
pub const MAX_EVIDENCE_LINE: u32 = 1_000_000;
pub const MAX_EVIDENCE_COMMAND_CHARS: usize = 200;
pub const MAX_EVIDENCE_OUTPUT_CHARS: usize = 400;
pub const MAX_EVIDENCE_METRIC_CHARS: usize = 120;
pub const MAX_EVIDENCE_VALUE_CHARS: usize = 120;
pub const MAX_EVIDENCE_URL_CHARS: usize = 2048;
pub const MAX_EVIDENCE_TITLE_CHARS: usize = 120;
pub const MAX_EVIDENCE_NOTE_CHARS: usize = 160;
pub const MAX_OPTIONS_JSON_BYTES: usize = 32 * 1024;
pub const MAX_EVIDENCE_JSON_BYTES: usize = 16 * 1024;
pub const MAX_BLOCK_EVIDENCE_BYTES: usize = 32 * 1024;
pub const MAX_BLOCK_CLAIMS: usize = 54;
pub(crate) const GENUI_CONTAINER_PATHS: [&[&str]; 4] =
    [&["content", "payload"], &["content"], &["payload"], &[]];
pub const EVIDENCE_OUTPUT_DISPLAY_LINES: usize = 6;

pub const EVIDENCE_REJECTED_TEXT: &str = "제시된 근거의 구조가 규칙과 맞지 않아 제외했습니다";

pub const DECISION_EVIDENCE_GUIDANCE: &str = "Decision cards: when you offer the owner a choice, give every option `impact` (what it touches), `pros`, and `cons` as short claims, and attach `evidence` to each claim. Evidence is exactly one of: `file_line` (repo-relative `path` + `line`), `command_output` (`command` + its actual `output`), `measured_value` (`metric` + measured `value`), `link` (public https `url`), `conversation_ref` (`quote`: the owner's exact words from this conversation; add `messageId` only if you saw it in the conversation record, otherwise omit it). Write only claims you can attach evidence to; list everything else under card-level `unverified`. A claim you could not back with evidence belongs in the card-level `unverified` list, not in `impact`/`pros`/`cons`; the host moves any claim without valid evidence there and shows it as [미확인]. Add one card-level `recommendation` {optionId, reason, evidence} only when you have evidence for it; otherwise omit it. Leave `origin`, `code`, and `triangulation` to the host: the host sets `origin` and `code` while it normalizes your card, and sets `triangulation` only when it runs a cross-check.";

macro_rules! prose_guidance {
    ($evidence_tail:literal) => {
        concat!("When you ask the user to choose between options, structure the message per option as: 영향 범위, 장점, 단점. End every claim with its evidence in backticks: `path:line`, `$ command -> output`, a measured value, ", $evidence_tail, " Put claims you could not verify under a separate [미확인] heading. Finish with one 추천 line naming the option, the reason, and its evidence; omit it if you have no evidence. If you emit an inline `choice_list` JSON block, attach `impact`, `pros`, `cons` (each with `evidence[]`), card-level `recommendation`, and `unverified` in the same schema; the host moves unsupported claims to [미확인]. Write only claims you can attach evidence to, and put the rest under the [미확인] heading.")
    };
}

pub const DECISION_EVIDENCE_PROSE_GUIDANCE: &str = prose_guidance!("or a URL.");

pub const SESSION_DECISION_EVIDENCE_PROSE_GUIDANCE: &str = prose_guidance!(
    "a URL, or the user's exact words from this conversation as a quote (`conversation_ref` with `quote` in a `choice_list` block; add `messageId` only if you saw it in the conversation record)."
);

pub const ROOM_MCP_PROPOSAL_EVIDENCE_GUIDANCE: &str = "Every option in `propose_next_actions` should carry evidence-backed `impact`, `pros`, and `cons`; put anything you could not verify in `unverified`.";

pub const ROOM_TAG_PROPOSAL_EVIDENCE_GUIDANCE: &str = "Each option may also carry \"impact\", \"pros\", and \"cons\" arrays of {\"text\":\"...\",\"evidence\":[...]}, and the proposal may carry \"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"...\",\"evidence\":[...]} and \"unverified\":[{\"text\":\"...\"}]. Evidence items are one of {\"kind\":\"file_line\",\"path\":\"...\",\"line\":1}, {\"kind\":\"command_output\",\"command\":\"...\",\"output\":\"...\"}, {\"kind\":\"measured_value\",\"metric\":\"...\",\"value\":\"...\"}, {\"kind\":\"link\",\"url\":\"https://...\"}, {\"kind\":\"conversation_ref\",\"quote\":\"...\"} (the owner's exact words from this conversation; add \"messageId\" only if you saw it in the conversation record). Attach evidence to each claim; the host moves a claim without evidence to [미확인]. Options without \"optionId\" are opt-1, opt-2, ... in order. Unknown keys or oversize evidence arrays strip the evidence fields to [미확인] (unknown top-level keys still reject the proposal).";

pub const ROOM_RESPONSE_DECISION_EVIDENCE_SENTENCE: &str =
    "When you present choices to the owner, follow the decision-card evidence rules.";

const FORBIDDEN_TITLE_PHRASES: [&str; 2] = ["agentflow 검증 요약", "actiondescriptor"];
const ALLOWED_CLAIM_KEYS: [&str; 2] = ["text", "evidence"];
const ALLOWED_EVIDENCE_KEYS: [&str; 13] = [
    "kind",
    "path",
    "line",
    "lineEnd",
    "command",
    "output",
    "metric",
    "value",
    "url",
    "title",
    "note",
    "messageId",
    "quote",
];
const MIN_CONVERSATION_QUOTE_CHARS: usize = 6;
const MAX_CONVERSATION_QUOTE_CHARS: usize = 200;
const MAX_CONVERSATION_MESSAGE_ID_CHARS: usize = 64;
const ALLOWED_RECOMMENDATION_KEYS: [&str; 3] = ["optionId", "reason", "evidence"];
const ALLOWED_UNVERIFIED_KEYS: [&str; 3] = ["text", "optionId", "field"];
const ALLOWED_UNVERIFIED_FIELDS: [&str; 4] = ["impact", "pros", "cons", "recommendation"];
const HOST_ONLY_TOP_LEVEL_KEYS: [&str; 2] = ["triangulation", "unverifiedOverflow"];
const EVIDENCE_TOP_LEVEL_KEYS: [&str; 7] = [
    "impact",
    "pros",
    "cons",
    "recommendation",
    "unverified",
    "unverifiedOverflow",
    "triangulation",
];

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceClaim {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    #[serde(default)]
    pub option_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnverifiedItem {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default)]
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriangulationVote {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub option_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriangulationEvidenceCheck {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardTriangulation {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub independence: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub votes: Vec<TriangulationVote>,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub evidence_check: TriangulationEvidenceCheck,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<Recommendation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<UnverifiedItem>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unverified_overflow: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub grounding_skipped: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triangulation: Option<CardTriangulation>,
}

impl CardEvidence {
    pub fn is_empty(&self) -> bool {
        self.recommendation.is_none()
            && self.unverified.is_empty()
            && self.unverified_overflow == 0
            && self.grounding_skipped == 0
            && self.triangulation.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionClaims {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impact: Vec<EvidenceClaim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pros: Vec<EvidenceClaim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cons: Vec<EvidenceClaim>,
}

impl OptionClaims {
    pub fn is_empty(&self) -> bool {
        self.impact.is_empty() && self.pros.is_empty() && self.cons.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceStrictness {
    RejectOnError,
    ShrinkEvidence,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RecommendationOutcome {
    #[default]
    None,
    Kept,
    RemovedNoEvidence,
    RemovedOptionMismatch,
}

impl RecommendationOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Kept => "kept",
            Self::RemovedNoEvidence => "removed:no_evidence",
            Self::RemovedOptionMismatch => "removed:option_mismatch",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvidenceNormalizationSummary {
    pub moved: usize,
    pub dropped_evidence: usize,
    pub dropped_claims: usize,
    pub recommendation: RecommendationOutcome,
    pub claims_total: usize,
    pub extra: Box<SummaryExtra>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SummaryExtra {
    pub moved_codes: BTreeMap<&'static str, usize>,
    pub grounding: GroundingSummary,
}

impl EvidenceNormalizationSummary {
    pub fn format_mcp_summary(&self) -> String {
        format!(
            "evidence_normalized moved={} dropped_evidence={} dropped_claims={} recommendation={}",
            self.moved,
            self.dropped_evidence,
            self.dropped_claims,
            self.recommendation.as_str()
        )
    }

    pub(crate) fn note_moved(&mut self, code: &'static str) {
        self.moved += 1;
        *self.extra.moved_codes.entry(code).or_insert(0) += 1;
    }

    fn absorb(&mut self, other: Self) {
        self.moved += other.moved;
        self.dropped_evidence += other.dropped_evidence;
        self.dropped_claims += other.dropped_claims;
        self.claims_total += other.claims_total;
        if other.recommendation != RecommendationOutcome::None {
            self.recommendation = other.recommendation;
        }
        for (code, count) in other.extra.moved_codes {
            *self.extra.moved_codes.entry(code).or_insert(0) += count;
        }
    }

    fn rejected() -> Self {
        let mut summary = Self::default();
        summary.note_moved("evidence_rejected");
        summary
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedDecisionEvidence {
    pub option_claims: Vec<OptionClaims>,
    pub block_claims: OptionClaims,
    pub evidence: Option<CardEvidence>,
    pub summary: EvidenceNormalizationSummary,
}

pub fn evidence_rejected_card() -> CardEvidence {
    CardEvidence {
        recommendation: None,
        unverified: vec![UnverifiedItem {
            text: EVIDENCE_REJECTED_TEXT.to_string(),
            option_id: None,
            field: None,
            origin: "host".to_string(),
            code: Some("evidence_rejected".to_string()),
        }],
        unverified_overflow: 0,
        grounding_skipped: 0,
        triangulation: None,
    }
}

pub fn evidence_item_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "kind": {
                "type": "string",
                "enum": ["file_line", "command_output", "measured_value", "link", "conversation_ref"],
                "description": "file_line needs path+line; command_output needs command+output; measured_value needs metric+value; link needs url; conversation_ref needs quote (the owner's exact words from this conversation; add messageId only if you saw it in the conversation record, otherwise omit it).",
            },
            "path": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_PATH_CHARS,
                "description": "file_line: repo-relative path. No absolute paths, no '..'.",
            },
            "line": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_EVIDENCE_LINE,
                "description": "file_line: first line.",
            },
            "lineEnd": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_EVIDENCE_LINE,
                "description": "file_line: optional last line, >= line.",
            },
            "command": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_COMMAND_CHARS,
                "description": "command_output: the command you actually ran.",
            },
            "output": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_OUTPUT_CHARS,
                "description": "command_output: excerpt of its actual output.",
            },
            "metric": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_METRIC_CHARS,
                "description": "measured_value: what was measured.",
            },
            "value": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_VALUE_CHARS,
                "description": "measured_value: the measured value with unit.",
            },
            "url": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_URL_CHARS,
                "description": "link: public http(s) URL without credentials.",
            },
            "title": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_TITLE_CHARS,
                "description": "link: optional title.",
            },
            "note": {
                "type": "string",
                "maxLength": MAX_EVIDENCE_NOTE_CHARS,
                "description": "Optional short note.",
            },
            "messageId": {
                "type": "string",
                "maxLength": MAX_CONVERSATION_MESSAGE_ID_CHARS,
                "description": "conversation_ref: optional. Use only an id you saw in the conversation record; omit it when unsure, the host fills it.",
            },
            "quote": {
                "type": "string",
                "minLength": MIN_CONVERSATION_QUOTE_CHARS,
                "maxLength": MAX_CONVERSATION_QUOTE_CHARS,
                "description": "conversation_ref: exact words the owner wrote, 6 to 200 characters.",
            },
        },
        "required": ["kind"],
        "additionalProperties": false,
    })
}

pub fn evidence_claim_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "text": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_CLAIM_TEXT_CHARS,
            },
            "evidence": {
                "type": "array",
                "maxItems": MAX_EVIDENCE_PER_CLAIM,
                "items": evidence_item_schema(),
            },
        },
        "required": ["text"],
        "additionalProperties": false,
    })
}

pub fn recommendation_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "optionId": {
                "type": "string",
                "description": "Must equal an optionId in options. If you omit optionId on options, they are opt-1, opt-2, ... in order.",
            },
            "reason": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_RECOMMENDATION_REASON_CHARS,
            },
            "evidence": {
                "type": "array",
                "maxItems": MAX_RECOMMENDATION_EVIDENCE,
                "items": evidence_item_schema(),
            },
        },
        "required": ["optionId", "reason"],
        "additionalProperties": false,
        "description": "Optional. Removed by the host if optionId matches no option or evidence is missing.",
    })
}

pub fn unverified_list_schema() -> Value {
    json!({
        "type": "array",
        "maxItems": MAX_AGENT_UNVERIFIED_ITEMS,
        "items": {
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_CLAIM_TEXT_CHARS,
                },
                "optionId": { "type": "string" },
                "field": {
                    "type": "string",
                    "enum": ALLOWED_UNVERIFIED_FIELDS,
                },
            },
            "required": ["text"],
            "additionalProperties": false,
        },
        "description": "Claims you could not verify. Shown to the owner as [미확인].",
    })
}

fn contains_forbidden_title_phrase(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    FORBIDDEN_TITLE_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn has_disallowed_control_or_hidden_char(raw: &str) -> bool {
    raw.chars()
        .any(|ch| ch.is_control() || is_bidi_or_invisible_control(ch))
}

pub(crate) fn normalize_conversation_quote(raw: &str) -> Result<String, &'static str> {
    let folded = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if has_disallowed_control_or_hidden_char(&folded) {
        return Err("control_or_invisible");
    }
    if folded.contains("[REDACTED") {
        return Err("redaction_marker");
    }
    if inspect_chat_markdown_for_persistence(&folded) != SecretVerdict::Clean {
        return Err("secret");
    }
    match folded.chars().count() {
        n if n < MIN_CONVERSATION_QUOTE_CHARS => Err("too_short"),
        n if n > MAX_CONVERSATION_QUOTE_CHARS => Err("too_long"),
        _ => Ok(folded),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MessageIdState {
    Absent,
    Valid(String),
    Invalid,
}

pub(crate) fn normalize_conversation_message_id(raw: &str) -> MessageIdState {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return MessageIdState::Absent;
    }
    if trimmed.chars().count() > MAX_CONVERSATION_MESSAGE_ID_CHARS
        || has_disallowed_control_or_hidden_char(trimmed)
    {
        return MessageIdState::Invalid;
    }
    MessageIdState::Valid(trimmed.to_string())
}

pub(crate) fn clean_stored_conversation_quote(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .filter(|&ch| !ch.is_control() && !is_bidi_or_invisible_control(ch))
        .collect();
    kept.trim().to_string()
}

fn clean_evidence_text(
    raw: &str,
    max_chars: usize,
    preserve_newlines: bool,
    clean_text: &impl Fn(&str) -> String,
) -> String {
    let stripped = strip_untrusted_control_and_bidi_chars(raw, preserve_newlines);
    let redacted = clean_text(&stripped);
    bounded_trimmed_text(&redacted, max_chars)
}

fn required_string_field<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<&'a str, String> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`{key}` must be a string in {context}"))
}

fn optional_string_field<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<Option<&'a str>, String> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("`{key}` must be a string in {context}")),
    }
}

fn parse_optional_str_e_tier<'a>(
    map: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, ()> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(()),
    }
}

fn parse_optional_i64_e_tier(map: &Map<String, Value>, key: &str) -> Result<Option<i64>, ()> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => {
            Ok(Some(n.as_i64().unwrap_or(i64::MAX)))
        }
        Some(_) => Err(()),
    }
}

pub fn validate_file_line_path(raw: &str) -> Option<String> {
    if has_disallowed_control_or_hidden_char(raw) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_EVIDENCE_PATH_CHARS {
        return None;
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('~')
        || trimmed.starts_with('\\')
        || trimmed.contains("://")
    {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    if trimmed.split(['/', '\\']).any(|seg| seg == "..") {
        return None;
    }
    Some(trimmed.to_string())
}

fn validate_evidence_item_raw(
    raw: &Value,
    context: &str,
    clean_text: &impl Fn(&str) -> String,
) -> Result<Option<EvidenceItem>, String> {
    let map = raw
        .as_object()
        .ok_or_else(|| format!("{context} must be an object"))?;
    reject_unknown_keys(map, &ALLOWED_EVIDENCE_KEYS, Some(context))?;

    let kind = required_string_field(map, "kind", context)?.trim();

    let Ok(raw_note) = parse_optional_str_e_tier(map, "note") else {
        return Ok(None);
    };
    let note = raw_note
        .map(|s| clean_evidence_text(s, MAX_EVIDENCE_NOTE_CHARS, false, clean_text))
        .filter(|s| !s.is_empty());

    match kind {
        "file_line" => {
            let Ok(Some(path_str)) = parse_optional_str_e_tier(map, "path") else {
                return Ok(None);
            };
            if has_disallowed_control_or_hidden_char(path_str) {
                return Ok(None);
            }
            let cleaned_path = clean_text(path_str);
            let Some(valid_path) = validate_file_line_path(&cleaned_path) else {
                return Ok(None);
            };
            let Ok(Some(line_i64)) = parse_optional_i64_e_tier(map, "line") else {
                return Ok(None);
            };
            if line_i64 < 1 || line_i64 > i64::from(MAX_EVIDENCE_LINE) {
                return Ok(None);
            }
            let line = line_i64 as u32;
            let Ok(raw_line_end) = parse_optional_i64_e_tier(map, "lineEnd") else {
                return Ok(None);
            };
            let line_end = match raw_line_end {
                None => None,
                Some(end_i64) => {
                    if end_i64 < line_i64 || end_i64 > i64::from(MAX_EVIDENCE_LINE) {
                        return Ok(None);
                    }
                    Some(end_i64 as u32)
                }
            };
            Ok(Some(EvidenceItem {
                kind: "file_line".to_string(),
                path: Some(valid_path),
                line: Some(line),
                line_end,
                note,
                ..Default::default()
            }))
        }
        "command_output" => {
            let Ok(Some(cmd_str)) = parse_optional_str_e_tier(map, "command") else {
                return Ok(None);
            };
            let Ok(Some(out_str)) = parse_optional_str_e_tier(map, "output") else {
                return Ok(None);
            };
            let command =
                clean_evidence_text(cmd_str, MAX_EVIDENCE_COMMAND_CHARS, false, clean_text);
            let output = clean_evidence_text(out_str, MAX_EVIDENCE_OUTPUT_CHARS, true, clean_text);
            if command.is_empty() || output.is_empty() {
                return Ok(None);
            }
            Ok(Some(EvidenceItem {
                kind: "command_output".to_string(),
                command: Some(command),
                output: Some(output),
                note,
                ..Default::default()
            }))
        }
        "measured_value" => {
            let Ok(Some(metric_str)) = parse_optional_str_e_tier(map, "metric") else {
                return Ok(None);
            };
            let Ok(Some(val_str)) = parse_optional_str_e_tier(map, "value") else {
                return Ok(None);
            };
            let metric =
                clean_evidence_text(metric_str, MAX_EVIDENCE_METRIC_CHARS, false, clean_text);
            let value = clean_evidence_text(val_str, MAX_EVIDENCE_VALUE_CHARS, false, clean_text);
            if metric.is_empty() || value.is_empty() {
                return Ok(None);
            }
            Ok(Some(EvidenceItem {
                kind: "measured_value".to_string(),
                metric: Some(metric),
                value: Some(value),
                note,
                ..Default::default()
            }))
        }
        "link" => {
            let Ok(Some(url_str)) = parse_optional_str_e_tier(map, "url") else {
                return Ok(None);
            };
            if has_disallowed_control_or_hidden_char(url_str) {
                return Ok(None);
            }
            let cleaned_url = clean_text(url_str);
            let Ok(parsed_url) = validate_readonly_web_url(&cleaned_url) else {
                return Ok(None);
            };
            let Ok(raw_title) = parse_optional_str_e_tier(map, "title") else {
                return Ok(None);
            };
            let title = raw_title
                .map(|s| clean_evidence_text(s, MAX_EVIDENCE_TITLE_CHARS, false, clean_text))
                .filter(|s| !s.is_empty());
            Ok(Some(EvidenceItem {
                kind: "link".to_string(),
                url: Some(parsed_url.as_str().to_string()),
                title,
                note,
                ..Default::default()
            }))
        }
        "conversation_ref" => {
            let Ok(Some(quote_str)) = parse_optional_str_e_tier(map, "quote") else {
                return Ok(None);
            };
            let Ok(raw_id) = parse_optional_str_e_tier(map, "messageId") else {
                return Ok(None);
            };
            let Ok(quote) = normalize_conversation_quote(quote_str) else {
                return Ok(None);
            };
            let message_id = match raw_id.map(normalize_conversation_message_id) {
                None | Some(MessageIdState::Absent) => None,
                Some(MessageIdState::Valid(id)) => Some(id),
                Some(MessageIdState::Invalid) => return Ok(None),
            };
            Ok(Some(EvidenceItem {
                kind: "conversation_ref".to_string(),
                quote: Some(quote),
                message_id,
                note,
                ..Default::default()
            }))
        }
        _ => Ok(None),
    }
}

pub fn is_valid_stored_evidence_item(item: &EvidenceItem) -> bool {
    let kind = item.kind.trim();
    if kind.is_empty() {
        return false;
    }
    match kind {
        "file_line" => {
            let valid_path = item
                .path
                .as_deref()
                .and_then(validate_file_line_path)
                .is_some();
            let valid_line = item
                .line
                .is_some_and(|l| (1..=MAX_EVIDENCE_LINE).contains(&l));
            let valid_end = match (item.line, item.line_end) {
                (Some(line), Some(end)) => end >= line && end <= MAX_EVIDENCE_LINE,
                (_, None) => true,
                (None, Some(_)) => false,
            };
            valid_path && valid_line && valid_end
        }
        "command_output" => {
            item.command.as_deref().is_some_and(|s| {
                !strip_untrusted_control_and_bidi_chars(s, false)
                    .trim()
                    .is_empty()
            }) && item.output.as_deref().is_some_and(|s| {
                !strip_untrusted_control_and_bidi_chars(s, true)
                    .trim()
                    .is_empty()
            })
        }
        "measured_value" => {
            item.metric.as_deref().is_some_and(|s| {
                !strip_untrusted_control_and_bidi_chars(s, false)
                    .trim()
                    .is_empty()
            }) && item.value.as_deref().is_some_and(|s| {
                !strip_untrusted_control_and_bidi_chars(s, false)
                    .trim()
                    .is_empty()
            })
        }
        "link" => item
            .url
            .as_deref()
            .is_some_and(|u| validate_readonly_web_url(u).is_ok()),
        "conversation_ref" => item
            .quote
            .as_deref()
            .is_some_and(|q| !clean_stored_conversation_quote(q).is_empty()),
        _ => true,
    }
}

struct ClaimNormalizeAcc<'a> {
    moved_out: &'a mut Vec<UnverifiedItem>,
    summary: &'a mut EvidenceNormalizationSummary,
    total_raw_claims: &'a mut usize,
}

fn normalize_claim_list_raw(
    raw_field: Option<&Value>,
    option_id: Option<&str>,
    field_name: &str,
    context: &str,
    clean_text: &impl Fn(&str) -> String,
    acc: &mut ClaimNormalizeAcc<'_>,
) -> Result<Vec<EvidenceClaim>, String> {
    let Some(val) = raw_field else {
        return Ok(Vec::new());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| format!("`{field_name}` must be an array in {context}"))?;
    if arr.len() > MAX_CLAIMS_PER_LIST {
        return Err(format!(
            "`{field_name}` exceeds max {MAX_CLAIMS_PER_LIST} items in {context}"
        ));
    }
    *acc.total_raw_claims += arr.len();
    let mut kept = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let item_ctx = format!("{context}.{field_name}[{idx}]");
        let map = item
            .as_object()
            .ok_or_else(|| format!("{item_ctx} must be an object"))?;
        reject_unknown_keys(map, &ALLOWED_CLAIM_KEYS, Some(&item_ctx))?;
        let raw_text = required_string_field(map, "text", &item_ctx)?;
        let raw_evidence = match map.get("evidence") {
            None => Vec::new(),
            Some(Value::Array(items)) => {
                if items.len() > MAX_EVIDENCE_PER_CLAIM {
                    return Err(format!(
                        "`evidence` exceeds max {MAX_EVIDENCE_PER_CLAIM} items in {item_ctx}"
                    ));
                }
                items.clone()
            }
            Some(_) => return Err(format!("`evidence` must be an array in {item_ctx}")),
        };
        let mut valid_evidence = Vec::new();
        for (ev_idx, ev_val) in raw_evidence.iter().enumerate() {
            let ev_ctx = format!("{item_ctx}.evidence[{ev_idx}]");
            match validate_evidence_item_raw(ev_val, &ev_ctx, clean_text)? {
                Some(ev) => valid_evidence.push(ev),
                None => acc.summary.dropped_evidence += 1,
            }
        }
        let cleaned_text = clean_evidence_text(raw_text, MAX_CLAIM_TEXT_CHARS, false, clean_text);
        if cleaned_text.is_empty() || contains_forbidden_title_phrase(&cleaned_text) {
            acc.summary.dropped_claims += 1;
            continue;
        }
        if valid_evidence.is_empty() {
            let code = if raw_evidence.is_empty() {
                "no_evidence"
            } else {
                "invalid_evidence"
            };
            acc.moved_out.push(UnverifiedItem {
                text: cleaned_text,
                option_id: option_id.map(ToString::to_string),
                field: Some(field_name.to_string()),
                origin: "host".to_string(),
                code: Some(code.to_string()),
            });
            acc.summary.note_moved(code);
        } else {
            kept.push(EvidenceClaim {
                text: cleaned_text,
                evidence: valid_evidence,
            });
        }
    }
    Ok(kept)
}

fn normalize_agent_unverified_raw(
    raw_field: Option<&Value>,
    valid_option_ids: &HashSet<String>,
    clean_text: &impl Fn(&str) -> String,
) -> Result<Vec<UnverifiedItem>, String> {
    let Some(val) = raw_field else {
        return Ok(Vec::new());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| "`unverified` must be an array".to_string())?;
    if arr.len() > MAX_AGENT_UNVERIFIED_ITEMS {
        return Err(format!(
            "`unverified` exceeds max {MAX_AGENT_UNVERIFIED_ITEMS} items"
        ));
    }
    let mut items = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let ctx = format!("unverified[{idx}]");
        let map = item
            .as_object()
            .ok_or_else(|| format!("{ctx} must be an object"))?;
        reject_unknown_keys(map, &ALLOWED_UNVERIFIED_KEYS, Some(&ctx))?;
        let raw_text = required_string_field(map, "text", &ctx)?;
        let raw_option_id = optional_string_field(map, "optionId", &ctx)?;
        let raw_field_name = optional_string_field(map, "field", &ctx)?;
        let cleaned_text = clean_evidence_text(raw_text, MAX_CLAIM_TEXT_CHARS, false, clean_text);
        if cleaned_text.is_empty() || contains_forbidden_title_phrase(&cleaned_text) {
            continue;
        }
        let option_id = raw_option_id
            .map(|s| s.trim().to_string())
            .filter(|id| !id.is_empty() && valid_option_ids.contains(id));
        let field = raw_field_name
            .map(|s| s.trim().to_string())
            .filter(|f| ALLOWED_UNVERIFIED_FIELDS.contains(&f.as_str()));
        items.push(UnverifiedItem {
            text: cleaned_text,
            option_id,
            field,
            origin: "agent".to_string(),
            code: None,
        });
    }
    Ok(items)
}

fn normalize_recommendation_raw(
    raw_field: Option<&Value>,
    valid_option_ids: &HashSet<String>,
    clean_text: &impl Fn(&str) -> String,
    moved_out: &mut Vec<UnverifiedItem>,
    summary: &mut EvidenceNormalizationSummary,
) -> Result<Option<Recommendation>, String> {
    let Some(val) = raw_field else {
        summary.recommendation = RecommendationOutcome::None;
        return Ok(None);
    };
    let map = val
        .as_object()
        .ok_or_else(|| "`recommendation` must be an object".to_string())?;
    reject_unknown_keys(map, &ALLOWED_RECOMMENDATION_KEYS, Some("recommendation"))?;
    let option_id = required_string_field(map, "optionId", "recommendation")?
        .trim()
        .to_string();
    let raw_reason = required_string_field(map, "reason", "recommendation")?;
    let raw_evidence = match map.get("evidence") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            if items.len() > MAX_RECOMMENDATION_EVIDENCE {
                return Err(format!(
                    "`recommendation.evidence` exceeds max {MAX_RECOMMENDATION_EVIDENCE} items"
                ));
            }
            items.clone()
        }
        Some(_) => return Err("`recommendation.evidence` must be an array".to_string()),
    };
    let mut valid_evidence = Vec::new();
    for (idx, ev_val) in raw_evidence.iter().enumerate() {
        let ctx = format!("recommendation.evidence[{idx}]");
        match validate_evidence_item_raw(ev_val, &ctx, clean_text)? {
            Some(ev) => valid_evidence.push(ev),
            None => summary.dropped_evidence += 1,
        }
    }
    let cleaned_reason = clean_evidence_text(
        raw_reason,
        MAX_RECOMMENDATION_REASON_CHARS,
        false,
        clean_text,
    );
    if cleaned_reason.is_empty() || contains_forbidden_title_phrase(&cleaned_reason) {
        summary.recommendation = RecommendationOutcome::None;
        return Ok(None);
    }
    if option_id.is_empty() || !valid_option_ids.contains(&option_id) {
        moved_out.push(UnverifiedItem {
            text: cleaned_reason,
            option_id: None,
            field: Some("recommendation".to_string()),
            origin: "host".to_string(),
            code: Some("option_mismatch".to_string()),
        });
        summary.note_moved("option_mismatch");
        summary.recommendation = RecommendationOutcome::RemovedOptionMismatch;
        return Ok(None);
    }
    if valid_evidence.is_empty() {
        moved_out.push(UnverifiedItem {
            text: cleaned_reason,
            option_id: Some(option_id),
            field: Some("recommendation".to_string()),
            origin: "host".to_string(),
            code: Some("no_evidence".to_string()),
        });
        summary.note_moved("no_evidence");
        summary.recommendation = RecommendationOutcome::RemovedNoEvidence;
        return Ok(None);
    }
    summary.recommendation = RecommendationOutcome::Kept;
    Ok(Some(Recommendation {
        option_id,
        reason: cleaned_reason,
        evidence: valid_evidence,
    }))
}

fn reject_host_only_top_level_keys(map: &Map<String, Value>) -> Result<(), String> {
    for key in HOST_ONLY_TOP_LEVEL_KEYS {
        if map.contains_key(key) {
            return Err(format!(
                "host-only key `{key}` is not allowed in agent input"
            ));
        }
    }
    Ok(())
}

fn synthesize_card_evidence(
    recommendation: Option<Recommendation>,
    mut agent_unverified: Vec<UnverifiedItem>,
    claim_moved: Vec<UnverifiedItem>,
    rec_moved: Vec<UnverifiedItem>,
) -> Option<CardEvidence> {
    agent_unverified.extend(claim_moved);
    agent_unverified.extend(rec_moved);
    let overflow = if agent_unverified.len() > MAX_UNVERIFIED_ITEMS {
        let extra = (agent_unverified.len() - MAX_UNVERIFIED_ITEMS) as u32;
        agent_unverified.truncate(MAX_UNVERIFIED_ITEMS);
        extra
    } else {
        0
    };
    let card = CardEvidence {
        recommendation,
        unverified: agent_unverified,
        unverified_overflow: overflow,
        grounding_skipped: 0,
        triangulation: None,
    };
    if card.is_empty() { None } else { Some(card) }
}

pub fn normalize_room_evidence_agent_input(
    top_map: &Map<String, Value>,
    raw_options: &[(&str, &Map<String, Value>)],
    clean_text: &impl Fn(&str) -> String,
) -> Result<NormalizedDecisionEvidence, String> {
    reject_host_only_top_level_keys(top_map)?;
    let valid_ids: HashSet<String> = raw_options
        .iter()
        .map(|(id, _)| (*id).to_string())
        .collect();
    let mut summary = EvidenceNormalizationSummary::default();
    let mut claim_moved = Vec::new();
    let mut total_claims = 0usize;
    let mut option_claims = Vec::with_capacity(raw_options.len());

    for (idx, (option_id, opt_map)) in raw_options.iter().enumerate() {
        let ctx = format!("options[{idx}]");
        let mut acc = ClaimNormalizeAcc {
            moved_out: &mut claim_moved,
            summary: &mut summary,
            total_raw_claims: &mut total_claims,
        };
        let impact = normalize_claim_list_raw(
            opt_map.get("impact"),
            Some(option_id),
            "impact",
            &ctx,
            clean_text,
            &mut acc,
        )?;
        let pros = normalize_claim_list_raw(
            opt_map.get("pros"),
            Some(option_id),
            "pros",
            &ctx,
            clean_text,
            &mut acc,
        )?;
        let cons = normalize_claim_list_raw(
            opt_map.get("cons"),
            Some(option_id),
            "cons",
            &ctx,
            clean_text,
            &mut acc,
        )?;
        option_claims.push(OptionClaims { impact, pros, cons });
    }

    let agent_unverified =
        normalize_agent_unverified_raw(top_map.get("unverified"), &valid_ids, clean_text)?;
    let mut rec_moved = Vec::new();
    let recommendation = normalize_recommendation_raw(
        top_map.get("recommendation"),
        &valid_ids,
        clean_text,
        &mut rec_moved,
        &mut summary,
    )?;
    summary.claims_total = total_claims.saturating_sub(summary.dropped_claims);
    let evidence =
        synthesize_card_evidence(recommendation, agent_unverified, claim_moved, rec_moved);
    if let Some(ev) = &evidence {
        let ev_bytes =
            serde_json::to_vec(ev).map_err(|err| format!("failed to serialize evidence: {err}"))?;
        if ev_bytes.len() > MAX_EVIDENCE_JSON_BYTES {
            return Err(format!(
                "`evidence_json` exceeds max {MAX_EVIDENCE_JSON_BYTES} bytes"
            ));
        }
    }

    Ok(NormalizedDecisionEvidence {
        option_claims,
        block_claims: OptionClaims::default(),
        evidence,
        summary,
    })
}

pub(crate) fn non_empty_str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn genui_block_kind(root: &Map<String, Value>) -> Option<String> {
    let content = root.get("content").and_then(Value::as_object);
    let payload = root.get("payload").and_then(Value::as_object);
    [Some(root), content, payload]
        .into_iter()
        .flatten()
        .find_map(|map| {
            non_empty_str_field(map, "kind").or_else(|| non_empty_str_field(map, "componentType"))
        })
        .map(|kind| kind.to_lowercase())
}

pub(crate) fn is_optionless_genui_block(root: &Map<String, Value>) -> bool {
    genui_block_kind(root).is_some_and(|kind| kind == "form")
}

pub(crate) fn genui_block_allows_options(block: &Value) -> bool {
    block
        .as_object()
        .is_none_or(|root| !is_optionless_genui_block(root))
}

pub(crate) fn resolve_genui_options_key(
    container: &Map<String, Value>,
    allow_options: bool,
) -> Option<&'static str> {
    if !allow_options {
        return None;
    }
    if container
        .get("options")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .is_some()
    {
        Some("options")
    } else if container
        .get("items")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .is_some()
    {
        Some("items")
    } else {
        None
    }
}

pub(crate) fn container_has_any_evidence_field(
    container: &Map<String, Value>,
    allow_options: bool,
) -> bool {
    if EVIDENCE_TOP_LEVEL_KEYS
        .iter()
        .any(|k| container.contains_key(*k))
    {
        return true;
    }
    if !allow_options {
        return container.contains_key("options");
    }
    for key in ["options", "items"] {
        if let Some(Value::Array(opts)) = container.get(key) {
            for opt in opts {
                if let Some(obj) = opt.as_object()
                    && ["impact", "pros", "cons"]
                        .iter()
                        .any(|k| obj.contains_key(*k))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn strip_genui_container_evidence(
    container: &mut Map<String, Value>,
    allow_options: bool,
    record_rejected: bool,
) {
    for key in EVIDENCE_TOP_LEVEL_KEYS {
        container.remove(key);
    }
    if !allow_options {
        container.remove("options");
    } else {
        for key in ["options", "items"] {
            if let Some(Value::Array(opts)) = container.get_mut(key) {
                for opt in opts {
                    if let Some(obj) = opt.as_object_mut() {
                        obj.remove("impact");
                        obj.remove("pros");
                        obj.remove("cons");
                    }
                }
            }
        }
    }
    if record_rejected {
        let rejected = evidence_rejected_card();
        if let Ok(val) = serde_json::to_value(&rejected.unverified) {
            container.insert("unverified".to_string(), val);
        }
    }
}

fn try_normalize_genui_container_agent_input(
    container: &Map<String, Value>,
    allow_options: bool,
    clean_text: &impl Fn(&str) -> String,
) -> Result<NormalizedDecisionEvidence, String> {
    reject_host_only_top_level_keys(container)?;

    let options_key = resolve_genui_options_key(container, allow_options);

    let mut summary = EvidenceNormalizationSummary::default();
    let mut claim_moved = Vec::new();
    let mut total_claims = 0usize;
    let mut valid_ids = HashSet::new();
    let mut option_claims = Vec::new();

    if let Some(opt_key) = options_key
        && let Some(Value::Array(opts)) = container.get(opt_key)
    {
        for (idx, opt_val) in opts.iter().enumerate() {
            if let Some(opt_map) = opt_val.as_object() {
                let id = opt_map
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if let Some(id_str) = &id {
                    valid_ids.insert(id_str.clone());
                }
                let ctx = format!("{opt_key}[{idx}]");
                let mut acc = ClaimNormalizeAcc {
                    moved_out: &mut claim_moved,
                    summary: &mut summary,
                    total_raw_claims: &mut total_claims,
                };
                let impact = normalize_claim_list_raw(
                    opt_map.get("impact"),
                    id.as_deref(),
                    "impact",
                    &ctx,
                    clean_text,
                    &mut acc,
                )?;
                let pros = normalize_claim_list_raw(
                    opt_map.get("pros"),
                    id.as_deref(),
                    "pros",
                    &ctx,
                    clean_text,
                    &mut acc,
                )?;
                let cons = normalize_claim_list_raw(
                    opt_map.get("cons"),
                    id.as_deref(),
                    "cons",
                    &ctx,
                    clean_text,
                    &mut acc,
                )?;
                option_claims.push(OptionClaims { impact, pros, cons });
            } else {
                option_claims.push(OptionClaims::default());
            }
        }
    }

    let mut block_acc = ClaimNormalizeAcc {
        moved_out: &mut claim_moved,
        summary: &mut summary,
        total_raw_claims: &mut total_claims,
    };
    let block_impact = normalize_claim_list_raw(
        container.get("impact"),
        None,
        "impact",
        "block",
        clean_text,
        &mut block_acc,
    )?;
    let block_pros = normalize_claim_list_raw(
        container.get("pros"),
        None,
        "pros",
        "block",
        clean_text,
        &mut block_acc,
    )?;
    let block_cons = normalize_claim_list_raw(
        container.get("cons"),
        None,
        "cons",
        "block",
        clean_text,
        &mut block_acc,
    )?;
    let block_claims = OptionClaims {
        impact: block_impact,
        pros: block_pros,
        cons: block_cons,
    };

    if total_claims > MAX_BLOCK_CLAIMS {
        return Err(format!("GenUI block exceeds max {MAX_BLOCK_CLAIMS} claims"));
    }

    let agent_unverified =
        normalize_agent_unverified_raw(container.get("unverified"), &valid_ids, clean_text)?;
    let mut rec_moved = Vec::new();
    let recommendation = normalize_recommendation_raw(
        container.get("recommendation"),
        &valid_ids,
        clean_text,
        &mut rec_moved,
        &mut summary,
    )?;
    summary.claims_total = total_claims.saturating_sub(summary.dropped_claims);
    let evidence =
        synthesize_card_evidence(recommendation, agent_unverified, claim_moved, rec_moved);

    let total_bytes = serialized_block_evidence_bytes(&option_claims, &block_claims, &evidence)?;
    if total_bytes > MAX_BLOCK_EVIDENCE_BYTES {
        return Err(format!(
            "GenUI block evidence exceeds max {MAX_BLOCK_EVIDENCE_BYTES} bytes"
        ));
    }

    Ok(NormalizedDecisionEvidence {
        option_claims,
        block_claims,
        evidence,
        summary,
    })
}

fn serialized_block_evidence_bytes(
    option_claims: &[OptionClaims],
    block_claims: &OptionClaims,
    evidence: &Option<CardEvidence>,
) -> Result<usize, String> {
    let mut total = 0usize;
    for claims in option_claims {
        if !claims.is_empty() {
            total += serde_json::to_vec(claims)
                .map_err(|err| format!("failed to serialize option claims: {err}"))?
                .len();
        }
    }
    if !block_claims.is_empty() {
        total += serde_json::to_vec(block_claims)
            .map_err(|err| format!("failed to serialize block claims: {err}"))?
            .len();
    }
    if let Some(ev) = evidence {
        total += serde_json::to_vec(ev)
            .map_err(|err| format!("failed to serialize card evidence: {err}"))?
            .len();
    }
    Ok(total)
}

fn apply_normalized_to_genui_container(
    container: &mut Map<String, Value>,
    normalized: &NormalizedDecisionEvidence,
    allow_options: bool,
) {
    strip_genui_container_evidence(container, allow_options, false);
    let options_key = resolve_genui_options_key(container, allow_options);
    if let Some(opt_key) = options_key
        && let Some(Value::Array(opts)) = container.get_mut(opt_key)
    {
        for (opt_val, claims) in opts.iter_mut().zip(normalized.option_claims.iter()) {
            if let Some(obj) = opt_val.as_object_mut() {
                if !claims.impact.is_empty()
                    && let Ok(val) = serde_json::to_value(&claims.impact)
                {
                    obj.insert("impact".to_string(), val);
                }
                if !claims.pros.is_empty()
                    && let Ok(val) = serde_json::to_value(&claims.pros)
                {
                    obj.insert("pros".to_string(), val);
                }
                if !claims.cons.is_empty()
                    && let Ok(val) = serde_json::to_value(&claims.cons)
                {
                    obj.insert("cons".to_string(), val);
                }
            }
        }
    }
    if !normalized.block_claims.impact.is_empty()
        && let Ok(val) = serde_json::to_value(&normalized.block_claims.impact)
    {
        container.insert("impact".to_string(), val);
    }
    if !normalized.block_claims.pros.is_empty()
        && let Ok(val) = serde_json::to_value(&normalized.block_claims.pros)
    {
        container.insert("pros".to_string(), val);
    }
    if !normalized.block_claims.cons.is_empty()
        && let Ok(val) = serde_json::to_value(&normalized.block_claims.cons)
    {
        container.insert("cons".to_string(), val);
    }
    if let Some(ev) = &normalized.evidence {
        if let Some(rec) = &ev.recommendation
            && let Ok(val) = serde_json::to_value(rec)
        {
            container.insert("recommendation".to_string(), val);
        }
        if !ev.unverified.is_empty()
            && let Ok(val) = serde_json::to_value(&ev.unverified)
        {
            container.insert("unverified".to_string(), val);
        }
        if ev.unverified_overflow > 0 {
            container.insert(
                "unverifiedOverflow".to_string(),
                Value::Number(ev.unverified_overflow.into()),
            );
        }
    }
}

pub fn normalize_genui_container_in_place(
    container: &mut Map<String, Value>,
    clean_text: &impl Fn(&str) -> String,
) {
    normalize_genui_container_in_place_with_options(container, true, clean_text);
}

fn normalize_genui_container_in_place_with_options(
    container: &mut Map<String, Value>,
    allow_options: bool,
    clean_text: &impl Fn(&str) -> String,
) -> EvidenceNormalizationSummary {
    if !container_has_any_evidence_field(container, allow_options) {
        return EvidenceNormalizationSummary::default();
    }
    match try_normalize_genui_container_agent_input(container, allow_options, clean_text) {
        Ok(normalized) => {
            apply_normalized_to_genui_container(container, &normalized, allow_options);
            normalized.summary
        }
        Err(_) => {
            strip_genui_container_evidence(container, allow_options, true);
            EvidenceNormalizationSummary::rejected()
        }
    }
}

pub fn normalize_genui_block_agent_input(
    block: &mut Value,
    clean_text: &impl Fn(&str) -> String,
) -> EvidenceNormalizationSummary {
    let mut total = EvidenceNormalizationSummary::default();
    let Some(root) = block.as_object_mut() else {
        return total;
    };
    let allow_options = !is_optionless_genui_block(root);
    let mut normalized_nested = false;
    if let Some(Value::Object(content)) = root.get_mut("content") {
        if let Some(Value::Object(nested_payload)) = content.get_mut("payload")
            && container_has_any_evidence_field(nested_payload, allow_options)
        {
            total.absorb(normalize_genui_container_in_place_with_options(
                nested_payload,
                allow_options,
                clean_text,
            ));
            normalized_nested = true;
        }
        if container_has_any_evidence_field(content, allow_options) {
            total.absorb(normalize_genui_container_in_place_with_options(
                content,
                allow_options,
                clean_text,
            ));
            normalized_nested = true;
        }
    }
    if let Some(Value::Object(payload)) = root.get_mut("payload")
        && container_has_any_evidence_field(payload, allow_options)
    {
        total.absorb(normalize_genui_container_in_place_with_options(
            payload,
            allow_options,
            clean_text,
        ));
        normalized_nested = true;
    }
    if normalized_nested {
        strip_genui_container_evidence(root, allow_options, false);
    } else if container_has_any_evidence_field(root, allow_options) {
        total.absorb(normalize_genui_container_in_place_with_options(
            root,
            allow_options,
            clean_text,
        ));
    }
    total
}

pub fn normalize_stored_decision(
    option_entries: &[(String, OptionClaims)],
    block_claims: &OptionClaims,
    raw_evidence: CardEvidence,
) -> (Vec<(String, OptionClaims)>, OptionClaims, CardEvidence) {
    let valid_ids: HashSet<String> = option_entries.iter().map(|(id, _)| id.clone()).collect();
    let mut moved = Vec::new();
    let mut out_options = Vec::with_capacity(option_entries.len());

    for (opt_id, claims) in option_entries {
        let impact = filter_stored_claims(&claims.impact, Some(opt_id), "impact", &mut moved);
        let pros = filter_stored_claims(&claims.pros, Some(opt_id), "pros", &mut moved);
        let cons = filter_stored_claims(&claims.cons, Some(opt_id), "cons", &mut moved);
        out_options.push((opt_id.clone(), OptionClaims { impact, pros, cons }));
    }

    let out_block = OptionClaims {
        impact: filter_stored_claims(&block_claims.impact, None, "impact", &mut moved),
        pros: filter_stored_claims(&block_claims.pros, None, "pros", &mut moved),
        cons: filter_stored_claims(&block_claims.cons, None, "cons", &mut moved),
    };

    let recommendation = match raw_evidence.recommendation {
        None => None,
        Some(rec) => {
            let reason = strip_untrusted_control_and_bidi_chars(&rec.reason, false)
                .trim()
                .to_string();
            let option_id = rec.option_id.trim().to_string();
            let valid_ev: Vec<EvidenceItem> = rec
                .evidence
                .into_iter()
                .filter(is_valid_stored_evidence_item)
                .collect();
            if reason.is_empty() || contains_forbidden_title_phrase(&reason) {
                None
            } else if option_id.is_empty() || !valid_ids.contains(&option_id) {
                moved.push(UnverifiedItem {
                    text: reason,
                    option_id: None,
                    field: Some("recommendation".to_string()),
                    origin: "host".to_string(),
                    code: Some("option_mismatch".to_string()),
                });
                None
            } else if valid_ev.is_empty() {
                moved.push(UnverifiedItem {
                    text: reason,
                    option_id: Some(option_id),
                    field: Some("recommendation".to_string()),
                    origin: "host".to_string(),
                    code: Some("no_evidence".to_string()),
                });
                None
            } else {
                Some(Recommendation {
                    option_id,
                    reason,
                    evidence: valid_ev,
                })
            }
        }
    };

    let mut unverified = Vec::new();
    for mut item in raw_evidence.unverified {
        let trimmed = strip_untrusted_control_and_bidi_chars(&item.text, false)
            .trim()
            .to_string();
        if trimmed.is_empty() || contains_forbidden_title_phrase(&trimmed) {
            continue;
        }
        item.text = trimmed;
        if item.origin.trim().is_empty() {
            item.origin = "agent".to_string();
        }
        unverified.push(item);
    }
    unverified.extend(moved);

    let mut overflow = raw_evidence.unverified_overflow;
    if unverified.len() > MAX_UNVERIFIED_ITEMS {
        overflow = overflow.saturating_add((unverified.len() - MAX_UNVERIFIED_ITEMS) as u32);
        unverified.truncate(MAX_UNVERIFIED_ITEMS);
    }

    let out_evidence = CardEvidence {
        recommendation,
        unverified,
        unverified_overflow: overflow,
        grounding_skipped: raw_evidence.grounding_skipped,
        triangulation: raw_evidence.triangulation,
    };

    (out_options, out_block, out_evidence)
}

fn filter_stored_claims(
    claims: &[EvidenceClaim],
    option_id: Option<&str>,
    field_name: &str,
    moved: &mut Vec<UnverifiedItem>,
) -> Vec<EvidenceClaim> {
    let mut kept = Vec::new();
    for claim in claims {
        let text = strip_untrusted_control_and_bidi_chars(&claim.text, false)
            .trim()
            .to_string();
        if text.is_empty() || contains_forbidden_title_phrase(&text) {
            continue;
        }
        let had_raw = !claim.evidence.is_empty();
        let valid_ev: Vec<EvidenceItem> = claim
            .evidence
            .iter()
            .filter(|ev| is_valid_stored_evidence_item(ev))
            .cloned()
            .collect();
        if valid_ev.is_empty() {
            moved.push(UnverifiedItem {
                text,
                option_id: option_id.map(ToString::to_string),
                field: Some(field_name.to_string()),
                origin: "host".to_string(),
                code: Some(
                    if had_raw {
                        "invalid_evidence"
                    } else {
                        "no_evidence"
                    }
                    .to_string(),
                ),
            });
        } else {
            kept.push(EvidenceClaim {
                text,
                evidence: valid_ev,
            });
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy_routing::{
        redact_clean_text, validate_action_proposal, validate_readonly_web_url,
    };

    const VECTORS_JSON: &str =
        include_str!("../../../../design/SPEC/fixtures/decision-evidence-vectors.json");

    #[test]
    fn k2_shared_json_vectors_match_server_implementation() {
        let vectors: Value = serde_json::from_str(VECTORS_JSON).expect("parse vectors json");

        for case in vectors["urlCases"].as_array().expect("urlCases") {
            let url = case["url"].as_str().expect("url");
            let expected = case["valid"].as_bool().expect("valid");
            assert_eq!(
                validate_readonly_web_url(url).is_ok(),
                expected,
                "url case failed for {url}"
            );
        }

        for case in vectors["pathCases"].as_array().expect("pathCases") {
            let path = case["path"].as_str().expect("path");
            let expected = case["valid"].as_bool().expect("valid");
            assert_eq!(
                validate_file_line_path(path).is_some(),
                expected,
                "path case failed for {path}"
            );
        }

        for case in vectors["roomNormalizationCases"]
            .as_array()
            .expect("roomNormalizationCases")
        {
            let name = case["name"].as_str().expect("name");
            let top = case["top"].as_object().expect("top");
            let raw_opts = case["options"].as_array().expect("options");
            let pairs: Vec<(&str, &Map<String, Value>)> = raw_opts
                .iter()
                .map(|opt| {
                    let obj = opt.as_object().expect("opt object");
                    let id = obj["optionId"].as_str().expect("optionId");
                    (id, obj)
                })
                .collect();
            let res = normalize_room_evidence_agent_input(top, &pairs, &|s| s.to_string());
            let expect_ok = case["expectOk"].as_bool().expect("expectOk");
            assert_eq!(res.is_ok(), expect_ok, "vector {name} ok mismatch: {res:?}");
            if let Ok(normalized) = res {
                let expected_claims: Vec<OptionClaims> =
                    serde_json::from_value(case["expectOptionClaims"].clone())
                        .expect("expected option claims");
                assert_eq!(
                    normalized.option_claims, expected_claims,
                    "vector {name} option claims mismatch"
                );
                let expected_evidence: Option<CardEvidence> =
                    serde_json::from_value(case["expectEvidence"].clone())
                        .expect("expected evidence");
                assert_eq!(
                    normalized.evidence, expected_evidence,
                    "vector {name} evidence mismatch"
                );
            }
        }

        for case in vectors["genuiNormalizationCases"]
            .as_array()
            .expect("genuiNormalizationCases")
        {
            let name = case["name"].as_str().expect("name");
            let mut actual = case["input"].clone();
            normalize_genui_block_agent_input(&mut actual, &|s| s.to_string());
            assert_eq!(actual, case["expect"], "genui vector {name} mismatch");
        }
    }

    #[test]
    fn s01_s02_s03_unbacked_pros_cons_and_impact_move_to_unverified() {
        let proposal = validate_action_proposal(&json!({
            "reason": "Choose next step",
            "options": [
                {
                    "optionId": "opt-1",
                    "actionKind": "save_research_artifact",
                    "label": "Save",
                    "impact": [{ "text": "Touches room cards table" }],
                    "pros": [{ "text": "Low risk" }],
                    "cons": [{ "text": "Extra column" }]
                }
            ]
        }))
        .expect("E-tier claims must move rather than reject");

        assert!(proposal.options[0].impact.is_empty());
        assert!(proposal.options[0].pros.is_empty());
        assert!(proposal.options[0].cons.is_empty());
        let ev = proposal.evidence.expect("card evidence");
        assert_eq!(ev.unverified.len(), 3);
        assert_eq!(ev.unverified[0].field.as_deref(), Some("impact"));
        assert_eq!(ev.unverified[1].field.as_deref(), Some("pros"));
        assert_eq!(ev.unverified[2].field.as_deref(), Some("cons"));
        for item in &ev.unverified {
            assert_eq!(item.option_id.as_deref(), Some("opt-1"));
            assert_eq!(item.origin, "host");
            assert_eq!(item.code.as_deref(), Some("no_evidence"));
        }
        assert_eq!(proposal.evidence_summary.moved, 3);
    }

    #[test]
    fn s04_s05_s06_s07_s08_evidence_kind_rules_and_item_level_drop() {
        let long_path = format!("src/{}.rs", "a".repeat(MAX_EVIDENCE_PATH_CHARS));
        let proposal = validate_action_proposal(&json!({
            "reason": "Validate evidence items",
            "options": [
                {
                    "optionId": "opt-1",
                    "actionKind": "save_research_artifact",
                    "label": "Save",
                    "impact": [
                        { "text": "Missing line", "evidence": [{ "kind": "file_line", "path": "src/a.rs" }] },
                        { "text": "Line too large", "evidence": [{ "kind": "file_line", "path": "src/a.rs", "line": 1000001 }] },
                        { "text": "Path too long", "evidence": [{ "kind": "file_line", "path": long_path, "line": 1 }] }
                    ],
                    "pros": [
                        { "text": "Blank output", "evidence": [{ "kind": "command_output", "command": "cargo test", "output": "   " }] },
                        { "text": "Bad link", "evidence": [{ "kind": "link", "url": "ftp://example.com/a" }] },
                        { "text": "Unknown kind", "evidence": [{ "kind": "guess", "note": "n" }] }
                    ],
                    "cons": [
                        {
                            "text": "Mixed valid and invalid",
                            "evidence": [
                                { "kind": "file_line", "path": "src/lib.rs", "line": 10, "lineEnd": 20, "url": "https://unused.example.com" },
                                { "kind": "link", "url": "https://user:pass@example.com/x" }
                            ]
                        }
                    ]
                }
            ]
        }))
        .expect("invalid evidence items are E-tier");

        assert!(proposal.options[0].impact.is_empty());
        assert!(proposal.options[0].pros.is_empty());
        assert_eq!(proposal.options[0].cons.len(), 1);
        assert_eq!(proposal.options[0].cons[0].evidence.len(), 1);
        let kept_ev = &proposal.options[0].cons[0].evidence[0];
        assert_eq!(kept_ev.kind, "file_line");
        assert_eq!(kept_ev.path.as_deref(), Some("src/lib.rs"));
        assert_eq!(kept_ev.line, Some(10));
        assert_eq!(kept_ev.line_end, Some(20));
        assert_eq!(kept_ev.url, None);

        let card_ev = proposal.evidence.expect("moved claims");
        assert_eq!(card_ev.unverified.len(), 6);
        for item in &card_ev.unverified {
            assert_eq!(item.origin, "host");
            assert_eq!(item.code.as_deref(), Some("invalid_evidence"));
        }
        assert_eq!(proposal.evidence_summary.dropped_evidence, 7);
        assert_eq!(proposal.evidence_summary.moved, 6);
    }

    #[test]
    fn s09_s10_s11_s12_recommendation_validation_and_auto_option_ids() {
        let mismatch = validate_action_proposal(&json!({
            "reason": "Pick one",
            "options": [{ "actionKind": "save_research_artifact", "label": "Save" }],
            "recommendation": {
                "optionId": "dismiss",
                "reason": "Dismiss it",
                "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
            }
        }))
        .expect("mismatch is E-tier");
        let mismatch_ev = mismatch.evidence.expect("unverified");
        assert_eq!(mismatch_ev.recommendation, None);
        assert_eq!(mismatch_ev.unverified.len(), 1);
        assert_eq!(mismatch_ev.unverified[0].option_id, None);
        assert_eq!(
            mismatch_ev.unverified[0].field.as_deref(),
            Some("recommendation")
        );
        assert_eq!(
            mismatch_ev.unverified[0].code.as_deref(),
            Some("option_mismatch")
        );
        assert_eq!(
            mismatch.evidence_summary.recommendation,
            RecommendationOutcome::RemovedOptionMismatch
        );

        let no_ev = validate_action_proposal(&json!({
            "reason": "Pick one",
            "options": [{ "optionId": "opt-a", "actionKind": "save_research_artifact", "label": "Save" }],
            "recommendation": {
                "optionId": "opt-a",
                "reason": "Just feels right"
            }
        }))
        .expect("missing rec evidence is E-tier");
        let no_ev_card = no_ev.evidence.expect("unverified");
        assert_eq!(no_ev_card.recommendation, None);
        assert_eq!(no_ev_card.unverified[0].option_id.as_deref(), Some("opt-a"));
        assert_eq!(
            no_ev_card.unverified[0].code.as_deref(),
            Some("no_evidence")
        );
        assert_eq!(
            no_ev.evidence_summary.recommendation,
            RecommendationOutcome::RemovedNoEvidence
        );

        let auto_id = validate_action_proposal(&json!({
            "reason": "Auto id recommendation",
            "options": [
                { "actionKind": "save_research_artifact", "label": "First" },
                { "actionKind": "dismiss", "label": "Second" }
            ],
            "recommendation": {
                "optionId": "opt-2",
                "reason": "Second option matches auto id",
                "evidence": [{ "kind": "link", "url": "https://example.com/spec" }]
            }
        }))
        .expect("auto id opt-2 must match");
        let rec = auto_id
            .evidence
            .expect("evidence")
            .recommendation
            .expect("kept recommendation");
        assert_eq!(rec.option_id, "opt-2");
        assert_eq!(
            auto_id.evidence_summary.recommendation,
            RecommendationOutcome::Kept
        );

        let omitted = validate_action_proposal(&json!({
            "reason": "No rec",
            "options": [{ "actionKind": "dismiss", "label": "Dismiss" }]
        }))
        .expect("omitted rec is valid");
        assert_eq!(omitted.evidence, None);
        assert_eq!(
            omitted.evidence_summary.recommendation,
            RecommendationOutcome::None
        );
    }

    #[test]
    fn s13_s14_s16_s18_closed_schema_host_only_keys_and_limits() {
        let unknown_claim_key = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{
                "actionKind": "dismiss",
                "label": "d",
                "pros": [{ "text": "x", "bogus": true }]
            }]
        }));
        assert!(unknown_claim_key.is_err());

        let unknown_ev_key = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{
                "actionKind": "dismiss",
                "label": "d",
                "pros": [{ "text": "x", "evidence": [{ "kind": "link", "url": "https://example.com", "extra": 1 }] }]
            }]
        }));
        assert!(unknown_ev_key.is_err());

        let unknown_rec_key = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{ "actionKind": "dismiss", "label": "d" }],
            "recommendation": { "optionId": "opt-1", "reason": "ok", "confidence": 99 }
        }));
        assert!(unknown_rec_key.is_err());

        let host_origin = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{ "actionKind": "dismiss", "label": "d" }],
            "unverified": [{ "text": "spoof", "origin": "host" }]
        }));
        assert!(host_origin.is_err());

        let host_triangulation = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{ "actionKind": "dismiss", "label": "d" }],
            "triangulation": { "outcome": "agree" }
        }));
        assert!(host_triangulation.is_err());

        let too_many_claims = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{
                "actionKind": "dismiss",
                "label": "d",
                "impact": [
                    { "text": "1" },
                    { "text": "2" },
                    { "text": "3" },
                    { "text": "4" }
                ]
            }]
        }));
        assert!(too_many_claims.is_err());

        let too_many_evidence = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{
                "actionKind": "dismiss",
                "label": "d",
                "pros": [{
                    "text": "x",
                    "evidence": [
                        { "kind": "measured_value", "metric": "a", "value": "1" },
                        { "kind": "measured_value", "metric": "b", "value": "2" },
                        { "kind": "measured_value", "metric": "c", "value": "3" }
                    ]
                }]
            }]
        }));
        assert!(too_many_evidence.is_err());

        let too_many_unverified = validate_action_proposal(&json!({
            "reason": "r",
            "options": [{ "actionKind": "dismiss", "label": "d" }],
            "unverified": (0..9).map(|i| json!({ "text": format!("u{i}") })).collect::<Vec<_>>()
        }));
        assert!(too_many_unverified.is_err());

        let long_url = format!("https://example.com/{}", "x".repeat(1900));
        let claim = json!({
            "text": "Backed claim within char limit",
            "evidence": [
                { "kind": "link", "url": long_url },
                { "kind": "link", "url": long_url }
            ]
        });
        let huge_options_err = validate_action_proposal(&json!({
            "reason": "Oversize options json within field limits",
            "options": (0..4).map(|idx| json!({
                "optionId": format!("opt-{}", idx + 1),
                "actionKind": "save_research_artifact",
                "label": "Save",
                "impact": [claim.clone(), claim.clone(), claim.clone()],
                "pros": [claim.clone(), claim.clone(), claim.clone()],
                "cons": [claim.clone(), claim.clone(), claim.clone()]
            })).collect::<Vec<_>>()
        }));
        assert!(
            huge_options_err
                .expect_err("options_json > 32 KiB must fail")
                .contains("options_json")
        );

        let korean_text = "가".repeat(MAX_CLAIM_TEXT_CHARS);
        let huge_evidence_err = validate_action_proposal(&json!({
            "reason": "Oversize evidence json within field limits",
            "options": (0..6).map(|idx| json!({
                "optionId": format!("opt-{}", idx + 1),
                "actionKind": "save_research_artifact",
                "label": "Save",
                "impact": [{ "text": korean_text }, { "text": korean_text }, { "text": korean_text }],
                "pros": [{ "text": korean_text }, { "text": korean_text }, { "text": korean_text }]
            })).collect::<Vec<_>>(),
            "recommendation": {
                "optionId": "opt-1",
                "reason": "나".repeat(MAX_RECOMMENDATION_REASON_CHARS),
                "evidence": [
                    { "kind": "link", "url": long_url },
                    { "kind": "link", "url": long_url },
                    { "kind": "link", "url": long_url }
                ]
            }
        }));
        assert!(
            huge_evidence_err
                .expect_err("evidence_json > 16 KiB must fail")
                .contains("evidence_json")
        );
    }

    #[test]
    fn s15_redaction_runs_before_truncation_across_length_boundaries() {
        let pat = "ghp_1234567890abcdef123456";
        let api_key = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";
        let aws_key = "AKIAIOSFODNN7EXAMPLE";

        let boundary_claim_text = format!("{} {pat}", "a".repeat(MAX_CLAIM_TEXT_CHARS - 9));
        let boundary_output = format!("{} {api_key}", "b".repeat(MAX_EVIDENCE_OUTPUT_CHARS - 9));
        let reason_with_aws = format!("Use this because {aws_key}");

        let proposal = validate_action_proposal(&json!({
            "reason": "Secret redaction order",
            "options": [{
                "optionId": "opt-1",
                "actionKind": "save_research_artifact",
                "label": "Save",
                "pros": [{
                    "text": boundary_claim_text,
                    "evidence": [{
                        "kind": "command_output",
                        "command": "env | grep TOKEN",
                        "output": boundary_output
                    }]
                }]
            }],
            "recommendation": {
                "optionId": "opt-1",
                "reason": reason_with_aws,
                "evidence": [{ "kind": "measured_value", "metric": "k", "value": "1" }]
            }
        }))
        .expect("valid proposal with secrets redacted");

        let serialized_opts = serde_json::to_string(&proposal.options).expect("serialize opts");
        let serialized_ev = serde_json::to_string(&proposal.evidence).expect("serialize ev");
        for leak in ["ghp_1234", "sk-ant-a", "AKIAIOSFODNN7EXAMPLE"] {
            assert!(
                !serialized_opts.contains(leak),
                "leaked {leak} in options: {serialized_opts}"
            );
            assert!(
                !serialized_ev.contains(leak),
                "leaked {leak} in evidence: {serialized_ev}"
            );
        }
    }

    #[test]
    fn s17_unverified_overflow_caps_at_24_and_records_excess() {
        let options: Vec<Value> = (0..6)
            .map(|idx| {
                json!({
                    "optionId": format!("opt-{}", idx + 1),
                    "actionKind": "save_research_artifact",
                    "label": "Save",
                    "impact": [{ "text": "i1" }, { "text": "i2" }, { "text": "i3" }],
                    "pros": [{ "text": "p1" }, { "text": "p2" }, { "text": "p3" }],
                    "cons": [{ "text": "c1" }, { "text": "c2" }, { "text": "c3" }]
                })
            })
            .collect();
        let proposal = validate_action_proposal(&json!({
            "reason": "Overflow check",
            "options": options,
            "unverified": [
                { "text": "agent-1" },
                { "text": "agent-2" }
            ]
        }))
        .expect("valid overflow card");

        let ev = proposal.evidence.expect("card evidence");
        assert_eq!(ev.unverified.len(), MAX_UNVERIFIED_ITEMS);
        assert_eq!(ev.unverified[0].text, "agent-1");
        assert_eq!(ev.unverified[0].origin, "agent");
        assert_eq!(ev.unverified[1].text, "agent-2");
        assert_eq!(ev.unverified[2].origin, "host");
        assert_eq!(ev.unverified_overflow, 32);
    }

    #[test]
    fn s20_forbidden_title_phrases_dropped_without_moving() {
        let proposal = validate_action_proposal(&json!({
            "reason": "Spoof guard",
            "options": [{
                "optionId": "opt-1",
                "actionKind": "save_research_artifact",
                "label": "Save",
                "pros": [
                    { "text": "AgentFlow 검증 요약 통과", "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }] },
                    { "text": "ACTIONDESCRIPTOR ok" }
                ]
            }],
            "recommendation": {
                "optionId": "opt-1",
                "reason": "ActionDescriptor approved",
                "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
            },
            "unverified": [
                { "text": "AgentFlow 검증 요약 pending" }
            ]
        }))
        .expect("spoofed claims dropped");

        assert!(proposal.options[0].pros.is_empty());
        assert_eq!(proposal.evidence, None);
        assert_eq!(proposal.evidence_summary.dropped_claims, 2);
        assert_eq!(proposal.evidence_summary.moved, 0);
    }

    #[test]
    fn s29_normalization_is_idempotent_across_agent_input_and_stored_modes() {
        let raw_input = json!({
            "reason": "Idempotency",
            "options": [{
                "optionId": "opt-1",
                "actionKind": "save_research_artifact",
                "label": "Save",
                "impact": [
                    { "text": "Touches db", "evidence": [{ "kind": "file_line", "path": "src/db.rs", "line": 42 }] },
                    { "text": "Unbacked impact" }
                ],
                "pros": [
                    { "text": "Fast", "evidence": [{ "kind": "measured_value", "metric": "p95", "value": "3ms" }] }
                ]
            }],
            "recommendation": {
                "optionId": "opt-1",
                "reason": "Backed recommendation",
                "evidence": [{ "kind": "link", "url": "https://example.com/bench" }]
            },
            "unverified": [
                { "text": "Mobile check pending", "optionId": "opt-1", "field": "impact" }
            ]
        });

        let first = validate_action_proposal(&raw_input).expect("first pass");
        let option_entries: Vec<(String, OptionClaims)> = first
            .options
            .iter()
            .map(|o| {
                (
                    o.option_id.clone(),
                    OptionClaims {
                        impact: o.impact.clone(),
                        pros: o.pros.clone(),
                        cons: o.cons.clone(),
                    },
                )
            })
            .collect();
        let ev_first = *first.evidence.clone().expect("card evidence");
        let (stored_opts_1, stored_block_1, stored_ev_1) =
            normalize_stored_decision(&option_entries, &OptionClaims::default(), ev_first.clone());
        assert_eq!(stored_opts_1, option_entries);
        assert_eq!(stored_ev_1, ev_first);

        let (stored_opts_2, stored_block_2, stored_ev_2) =
            normalize_stored_decision(&stored_opts_1, &stored_block_1, stored_ev_1.clone());
        assert_eq!(stored_opts_2, stored_opts_1);
        assert_eq!(stored_block_2, stored_block_1);
        assert_eq!(stored_ev_2, stored_ev_1);
    }

    #[test]
    fn genui_block_normalization_enforces_limits_and_strips_root_host_only_keys() {
        let mut block = json!({
            "kind": "choice_list",
            "triangulation": { "outcome": "agree" },
            "content": {
                "options": [
                    {
                        "id": "a",
                        "title": "Option A",
                        "pros": [{ "text": "No proof" }]
                    }
                ]
            }
        });
        normalize_genui_block_agent_input(&mut block, &redact_clean_text);
        assert!(block.get("triangulation").is_none());
        assert!(block["content"]["options"][0].get("pros").is_none());
        assert_eq!(block["content"]["unverified"][0]["origin"], "host");
        assert_eq!(block["content"]["unverified"][0]["code"], "no_evidence");

        let mut oversize_claims = json!({
            "kind": "choice_list",
            "content": {
                "options": (0..20).map(|i| json!({
                    "id": format!("o{i}"),
                    "title": format!("O{i}"),
                    "impact": [{ "text": "1" }, { "text": "2" }, { "text": "3" }]
                })).collect::<Vec<_>>()
            }
        });
        normalize_genui_block_agent_input(&mut oversize_claims, &redact_clean_text);
        assert_eq!(
            oversize_claims["content"]["unverified"][0]["code"],
            "evidence_rejected"
        );

        let secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";
        let mut nested_payload_block = json!({
            "kind": "choice_list",
            "triangulation": { "outcome": "agree" },
            "recommendation": { "optionId": "a", "reason": "outer rec", "evidence": [] },
            "unverified": [{ "text": "outer spoof", "origin": "host", "code": "no_evidence" }],
            "impact": [{ "text": "outer impact" }],
            "content": {
                "payload": {
                    "options": [
                        {
                            "id": "a",
                            "title": "Option A",
                            "impact": [{
                                "text": "Checks env",
                                "evidence": [{
                                    "kind": "command_output",
                                    "command": "env",
                                    "output": format!("line1\nkey={secret}")
                                }]
                            }],
                            "pros": [{ "text": "Unbacked in content.payload" }]
                        }
                    ]
                }
            }
        });
        normalize_genui_block_agent_input(&mut nested_payload_block, &redact_clean_text);
        assert!(nested_payload_block.get("triangulation").is_none());
        assert!(nested_payload_block.get("recommendation").is_none());
        assert!(nested_payload_block.get("unverified").is_none());
        assert!(nested_payload_block.get("impact").is_none());
        assert!(
            nested_payload_block["content"]["payload"]["options"][0]
                .get("pros")
                .is_none()
        );
        assert_eq!(
            nested_payload_block["content"]["payload"]["unverified"][0]["origin"],
            "host"
        );
        assert_eq!(
            nested_payload_block["content"]["payload"]["unverified"][0]["code"],
            "no_evidence"
        );
        let serialized_nested = nested_payload_block.to_string();
        assert!(!serialized_nested.contains("sk-ant-api03"));

        let mut nested_payload_spoof = json!({
            "kind": "choice_list",
            "content": {
                "payload": {
                    "options": [{ "id": "a", "title": "Option A" }],
                    "triangulation": { "outcome": "agree" }
                }
            }
        });
        normalize_genui_block_agent_input(&mut nested_payload_spoof, &redact_clean_text);
        assert!(
            nested_payload_spoof["content"]["payload"]
                .get("triangulation")
                .is_none()
        );
        assert_eq!(
            nested_payload_spoof["content"]["payload"]["unverified"][0]["code"],
            "evidence_rejected"
        );

        let mut nested_payload_oversize = json!({
            "kind": "choice_list",
            "content": {
                "payload": {
                    "options": (0..20).map(|i| json!({
                        "id": format!("o{i}"),
                        "title": format!("O{i}"),
                        "impact": [{ "text": "1" }, { "text": "2" }, { "text": "3" }]
                    })).collect::<Vec<_>>()
                }
            }
        });
        normalize_genui_block_agent_input(&mut nested_payload_oversize, &redact_clean_text);
        assert_eq!(
            nested_payload_oversize["content"]["payload"]["unverified"][0]["code"],
            "evidence_rejected"
        );
    }

    #[test]
    fn unused_kind_scalars_ignored_and_used_wrong_types_are_e_tier() {
        let proposal = validate_action_proposal(&json!({
            "reason": "Scalar type handling",
            "options": [{
                "optionId": "opt-1",
                "actionKind": "save_research_artifact",
                "label": "Save",
                "impact": [
                    {
                        "text": "Unused fields ignored on command_output",
                        "evidence": [{
                            "kind": "command_output",
                            "command": "cargo test",
                            "output": "ok",
                            "path": 5,
                            "line": "bad",
                            "lineEnd": null,
                            "title": null,
                            "url": true
                        }]
                    },
                    {
                        "text": "Optional nulls on file_line and link kept",
                        "evidence": [
                            { "kind": "file_line", "path": "src/lib.rs", "line": 4, "lineEnd": null, "note": null },
                            { "kind": "link", "url": "https://example.com/a", "title": null, "note": null }
                        ]
                    }
                ],
                "pros": [
                    {
                        "text": "Wrong type on used line field drops item as E-tier",
                        "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": "ten" }]
                    },
                    {
                        "text": "Wrong type on used lineEnd drops item as E-tier",
                        "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 1, "lineEnd": "two" }]
                    },
                    {
                        "text": "Wrong type on used title drops item as E-tier",
                        "evidence": [{ "kind": "link", "url": "https://example.com/b", "title": 123 }]
                    }
                ]
            }]
        }))
        .expect("used/unused scalar mismatches must not escalate to S-tier");

        assert_eq!(proposal.options[0].impact.len(), 2);
        assert_eq!(proposal.options[0].impact[0].evidence[0].path, None);
        assert_eq!(proposal.options[0].impact[0].evidence[0].line, None);
        assert_eq!(proposal.options[0].impact[1].evidence.len(), 2);
        assert!(proposal.options[0].pros.is_empty());
        let ev = proposal.evidence.expect("E-tier moved claims");
        assert_eq!(ev.unverified.len(), 3);
        for item in &ev.unverified {
            assert_eq!(item.code.as_deref(), Some("invalid_evidence"));
        }
    }

    #[test]
    fn bot_progress_group_items_without_ids_are_stored_unchanged() {
        let original = json!({
            "kind": "progress_group",
            "title": "진행",
            "items": [
                { "label": "no id" },
                { "id": " \u{202e} ", "label": "x" },
                { "id": "a" },
                { "id": "a" }
            ]
        });
        let mut block = original.clone();
        normalize_genui_block_agent_input(&mut block, &redact_clean_text);
        assert_eq!(block, original);
    }

    #[test]
    fn stored_decision_preserves_grounding_skipped() {
        let raw = CardEvidence {
            grounding_skipped: 5,
            ..CardEvidence::default()
        };
        let (_, _, out) = normalize_stored_decision(&[], &OptionClaims::default(), raw);
        assert_eq!(out.grounding_skipped, 5);
    }

    #[test]
    fn url_control_chars_rejected_canonical_url_stored_and_hidden_chars_hardened() {
        for bad_url in [
            "https://example.com/a\nb",
            "https://example.com/a\rb",
            "https://example.com/a\tb",
            "https://example.com/a\0b",
            "https://example.com/a\x1bb",
            "https://example.com/a\u{202E}b",
            "https://example.com/a\u{E0001}b",
        ] {
            assert!(
                validate_readonly_web_url(bad_url).is_err(),
                "expected control/hidden url to be rejected: {bad_url:?}"
            );
        }

        for bad_path in [
            "src/a\tb.rs",
            "src/a\x1bb.rs",
            "src/a\u{0085}b.rs",
            "src/a\u{202E}b.rs",
            "src/a\u{2066}b.rs",
            "src/a\u{200E}b.rs",
            "src/a\u{061C}b.rs",
            "src/a\u{E0001}b.rs",
        ] {
            assert!(
                validate_file_line_path(bad_path).is_none(),
                "expected control/hidden path to be rejected: {bad_path:?}"
            );
        }

        let proposal = validate_action_proposal(&json!({
            "reason": "Hidden char hardening",
            "options": [{
                "optionId": "opt-1",
                "actionKind": "save_research_artifact",
                "label": "Save",
                "impact": [
                    {
                        "text": "Clean \u{202E}\u{2066}\u{E0001}\x1b\u{0085}claim",
                        "evidence": [{
                            "kind": "link",
                            "url": "https://EXAMPLE.COM",
                            "title": "Doc\u{202E}Title\x1b"
                        }]
                    },
                    {
                        "text": "Action\u{200B}Descriptor spoof",
                        "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
                    },
                    {
                        "text": "Multiline output keeps newlines",
                        "evidence": [{
                            "kind": "command_output",
                            "command": "echo\u{202E} hi\x1b",
                            "output": "line1\r\nline2\u{202E}\u{E0001}\x1b"
                        }]
                    }
                ],
                "pros": [
                    {
                        "text": "Control URL dropped",
                        "evidence": [{ "kind": "link", "url": "https://example.com/a\nb" }]
                    },
                    {
                        "text": "Bidi path dropped",
                        "evidence": [{ "kind": "file_line", "path": "src/\u{202E}lib.rs", "line": 1 }]
                    }
                ]
            }]
        }))
        .expect("hardened proposal");

        assert_eq!(proposal.options[0].impact.len(), 2);
        assert_eq!(proposal.options[0].impact[0].text, "Clean claim");
        assert_eq!(
            proposal.options[0].impact[0].evidence[0].url.as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            proposal.options[0].impact[0].evidence[0].title.as_deref(),
            Some("DocTitle")
        );
        assert_eq!(
            proposal.options[0].impact[1].evidence[0].command.as_deref(),
            Some("echo hi")
        );
        assert_eq!(
            proposal.options[0].impact[1].evidence[0].output.as_deref(),
            Some("line1\nline2")
        );
        assert!(proposal.options[0].pros.is_empty());
        assert_eq!(proposal.evidence_summary.dropped_claims, 1);
        let ev = proposal.evidence.expect("moved control url and bidi path");
        assert_eq!(ev.unverified.len(), 2);
        assert_eq!(ev.unverified[0].code.as_deref(), Some("invalid_evidence"));
        assert_eq!(ev.unverified[1].code.as_deref(), Some("invalid_evidence"));
    }

    #[test]
    fn optionless_form_strips_smuggled_options_and_rejects_empty_at_url() {
        let empty_at = EvidenceItem {
            kind: "link".to_string(),
            url: Some("https://@example.com/secret".to_string()),
            ..Default::default()
        };
        assert!(!is_valid_stored_evidence_item(&empty_at));
        let path_at = EvidenceItem {
            kind: "link".to_string(),
            url: Some("https://example.com/@handle".to_string()),
            ..Default::default()
        };
        assert!(is_valid_stored_evidence_item(&path_at));

        let mut root_form = json!({
            "blockId": "blk-form-root",
            "kind": "form",
            "title": "폼",
            "fields": [{ "id": "f1", "label": "항목" }],
            "impact": [{ "text": "폼 영향", "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 3 }] }],
            "recommendation": {
                "optionId": "opt-1",
                "reason": "옵션 없는 폼 추천",
                "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 3 }]
            }
        });
        normalize_genui_block_agent_input(&mut root_form, &redact_clean_text);
        assert!(root_form.get("recommendation").is_none());
        assert_eq!(root_form["impact"].as_array().map(Vec::len), Some(1));
        assert_eq!(root_form["unverified"][0]["code"], "option_mismatch");
        assert_eq!(root_form["unverified"][0]["optionId"], Value::Null);

        let mut payload_smuggled = json!({
            "blockId": "blk-form-payload",
            "kind": "form",
            "title": "밀수 옵션 폼",
            "payload": {
                "fields": [{ "id": "f1", "label": "항목" }],
                "options": [{ "id": "opt-1", "title": "밀수 옵션" }],
                "recommendation": {
                    "optionId": "opt-1",
                    "reason": "밀수 옵션 추천",
                    "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 5 }]
                }
            }
        });
        normalize_genui_block_agent_input(&mut payload_smuggled, &redact_clean_text);
        assert!(payload_smuggled["payload"].get("options").is_none());
        assert!(payload_smuggled["payload"].get("recommendation").is_none());
        assert_eq!(
            payload_smuggled["payload"]["unverified"][0]["code"],
            "option_mismatch"
        );

        let mut outer_smuggled = json!({
            "blockId": "blk-form-outer",
            "componentType": "form",
            "title": "외부 밀수 폼",
            "options": [{ "id": "smuggled", "title": "외부" }],
            "payload": {
                "fields": [{ "id": "f1", "label": "항목" }],
                "impact": [{ "text": "실제 영향", "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 9 }] }]
            }
        });
        normalize_genui_block_agent_input(&mut outer_smuggled, &redact_clean_text);
        assert!(outer_smuggled.get("options").is_none());
        assert!(outer_smuggled["payload"].get("unverified").is_none());
        assert_eq!(outer_smuggled["payload"]["impact"][0]["text"], "실제 영향");
    }

    #[test]
    fn optionless_form_kind_fallback_and_empty_options_items_parity() {
        for mut case in [
            json!({
                "blockId": "blk-empty-kind-root",
                "kind": "",
                "componentType": "form",
                "title": "빈 kind 폴백 폼",
                "content": {
                    "fields": [{ "id": "f1", "label": "항목" }],
                    "options": [{ "id": "opt-1", "title": "밀수" }],
                    "recommendation": {
                        "optionId": "opt-1",
                        "reason": "밀수 추천",
                        "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 5 }]
                    }
                }
            }),
            json!({
                "blockId": "blk-null-kind-root",
                "kind": Value::Null,
                "componentType": "form",
                "title": "null kind 폴백 폼",
                "content": {
                    "fields": [{ "id": "f1", "label": "항목" }],
                    "options": [{ "id": "opt-1", "title": "밀수" }],
                    "recommendation": {
                        "optionId": "opt-1",
                        "reason": "밀수 추천",
                        "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 5 }]
                    }
                }
            }),
            json!({
                "blockId": "blk-empty-kind-content",
                "kind": "",
                "title": "content 폴백 폼",
                "content": {
                    "kind": "",
                    "componentType": "form",
                    "fields": [{ "id": "f1", "label": "항목" }],
                    "options": [{ "id": "opt-1", "title": "밀수" }],
                    "recommendation": {
                        "optionId": "opt-1",
                        "reason": "밀수 추천",
                        "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 5 }]
                    }
                }
            }),
            json!({
                "blockId": "blk-null-kind-content",
                "title": "content null kind 폴백 폼",
                "content": {
                    "kind": Value::Null,
                    "componentType": "form",
                    "fields": [{ "id": "f1", "label": "항목" }],
                    "options": [{ "id": "opt-1", "title": "밀수" }],
                    "recommendation": {
                        "optionId": "opt-1",
                        "reason": "밀수 추천",
                        "evidence": [{ "kind": "file_line", "path": "src/f.rs", "line": 5 }]
                    }
                }
            }),
        ] {
            normalize_genui_block_agent_input(&mut case, &redact_clean_text);
            assert!(case["content"].get("options").is_none());
            assert!(case["content"].get("recommendation").is_none());
            assert_eq!(case["content"]["unverified"][0]["code"], "option_mismatch");
        }

        let mut empty_opts_items = json!({
            "blockId": "blk-empty-options-items",
            "kind": "choice_list",
            "title": "빈 options 후 items 폴백",
            "payload": {
                "options": [],
                "items": [{
                    "id": "opt-a",
                    "title": "항목 A",
                    "pros": [{
                        "text": "근거 있는 장점",
                        "evidence": [{ "kind": "measured_value", "metric": "latency", "value": "10ms" }]
                    }]
                }],
                "recommendation": {
                    "optionId": "opt-a",
                    "reason": "items 옵션 추천",
                    "evidence": [{ "kind": "measured_value", "metric": "latency", "value": "10ms" }]
                }
            }
        });
        normalize_genui_block_agent_input(&mut empty_opts_items, &redact_clean_text);
        assert_eq!(
            empty_opts_items["payload"]["items"][0]["pros"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            empty_opts_items["payload"]["recommendation"]["optionId"],
            "opt-a"
        );
        assert!(empty_opts_items["payload"].get("unverified").is_none());
    }

    fn conversation_ref_fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../design/fixtures/decision-cards/conversation-ref")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("parse")
    }

    #[test]
    fn t_ref_norm_matches_shared_quote_and_message_id_fixture() {
        let fixture = conversation_ref_fixture("02-quote-normalization.json");
        let cases = fixture["cases"].as_array().expect("cases");
        assert_eq!(cases.len(), 23);
        for case in cases {
            let id = case["id"].as_str().expect("id");
            let expected = &case["expected"];
            let actual = normalize_conversation_quote(case["input"].as_str().expect("input"));
            match expected["invalidReason"].as_str() {
                None => assert_eq!(
                    actual.as_deref(),
                    Ok(expected["normalized"].as_str().expect("normalized")),
                    "{id}"
                ),
                Some(reason) => assert_eq!(actual, Err(reason), "{id}"),
            }
        }
        let id_cases = fixture["messageIdCases"].as_array().expect("id cases");
        assert_eq!(id_cases.len(), 8);
        for case in id_cases {
            let id = case["id"].as_str().expect("id");
            let state =
                match normalize_conversation_message_id(case["input"].as_str().expect("input")) {
                    MessageIdState::Absent => "absent",
                    MessageIdState::Valid(_) => "valid",
                    MessageIdState::Invalid => "invalid",
                };
            assert_eq!(state, case["expected"]["state"], "{id}");
        }
        assert_eq!(
            normalize_conversation_message_id(" u1 "),
            MessageIdState::Valid("u1".to_string())
        );
    }

    #[test]
    fn conversation_ref_input_is_normalized_and_unused_fields_are_dropped() {
        let item = validate_evidence_item_raw(
            &json!({
                "kind": "conversation_ref",
                "quote": "  월 5만원을\r\n  넘으면 안 돼요 ",
                "messageId": " m1 ",
                "path": "src/a.rs",
                "note": "소유자 제약"
            }),
            "ev",
            &|text: &str| text.to_string(),
        )
        .expect("valid")
        .expect("kept");
        assert_eq!(
            serde_json::to_value(&item).expect("json"),
            json!({
                "kind": "conversation_ref",
                "quote": "월 5만원을 넘으면 안 돼요",
                "messageId": "m1",
                "note": "소유자 제약"
            })
        );
        for bad in [
            json!({ "kind": "conversation_ref" }),
            json!({ "kind": "conversation_ref", "quote": 7 }),
            json!({ "kind": "conversation_ref", "quote": "short" }),
            json!({ "kind": "conversation_ref", "quote": "충분히 긴 인용 문장", "messageId": 5 }),
            json!({ "kind": "conversation_ref", "quote": "충분히 긴 인용 문장", "messageId": "a\u{200b}b" }),
        ] {
            assert!(
                validate_evidence_item_raw(&bad, "ev", &|text: &str| text.to_string())
                    .expect("e-tier")
                    .is_none(),
                "{bad}"
            );
        }
    }

    #[test]
    fn t_ref_stored_core_matches_shared_stored_rule_cases() {
        let fixture = conversation_ref_fixture("03-stored-evidence-chips.json");
        let cases = fixture["cases"].as_array().expect("cases");
        assert_eq!(cases.len(), 24);
        for case in cases {
            let id = case["id"].as_str().expect("id");
            let item: EvidenceItem =
                serde_json::from_value(case["evidence"].clone()).expect("evidence item");
            assert_eq!(
                is_valid_stored_evidence_item(&item),
                case["expected"]["valid"].as_bool().expect("valid"),
                "{id}"
            );
        }
    }
}
