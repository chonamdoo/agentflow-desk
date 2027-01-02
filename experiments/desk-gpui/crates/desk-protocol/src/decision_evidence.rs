use std::collections::HashSet;
use std::net::IpAddr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use url::{Host, Url};

use crate::genui::FORBIDDEN_TITLE_PHRASES;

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
pub const EVIDENCE_OUTPUT_DISPLAY_LINES: usize = 6;

pub const EVIDENCE_REJECTED_TEXT: &str = "제시된 근거의 구조가 규칙과 맞지 않아 제외했습니다";

pub const TRIANGULATION_FORBIDDEN_WORDS: [&str; 2] = ["확신", "정답"];
pub const TRIANGULATION_BUTTON_LABEL: &str = "교차 확인";
pub const MAX_TRIANGULATION_VOTES: usize = 2;
pub const MAX_TRIANGULATION_EVIDENCE_REFS: usize = 16;
pub const MAX_TRIANGULATION_REF_CHARS: usize = 512;
pub const MAX_TRIANGULATION_CHECK_REFS: usize = 128;
pub const MAX_TRIANGULATION_PROVIDER_ID_CHARS: usize = 64;
pub const MAX_TRIANGULATION_OPTION_ID_CHARS: usize = 128;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriangulationMode {
    Off,
    Auto,
    Manual,
}

impl TriangulationMode {
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw {
            "off" => Some(Self::Off),
            "auto" => Some(Self::Auto),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriangulationIndependence {
    CrossProvider,
    SameProvider,
}

impl TriangulationIndependence {
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw {
            "cross_provider" => Some(Self::CrossProvider),
            "same_provider" => Some(Self::SameProvider),
            _ => None,
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::CrossProvider => "다른 프로바이더 교차 확인",
            Self::SameProvider => "같은 프로바이더 확인",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriangulationOutcome {
    Agree,
    Split,
    Abstain,
}

impl TriangulationOutcome {
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw {
            "agree" => Some(Self::Agree),
            "split" => Some(Self::Split),
            "abstain" => Some(Self::Abstain),
            _ => None,
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Agree => "합의",
            Self::Split => "갈림",
            Self::Abstain => "교차 확인 실패",
        }
    }
}

pub fn contains_forbidden_triangulation_wording(text: &str) -> bool {
    TRIANGULATION_FORBIDDEN_WORDS
        .iter()
        .any(|w| text.contains(w))
}

pub fn is_valid_triangulation_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_TRIANGULATION_PROVIDER_ID_CHARS
        && !id.chars().any(char::is_whitespace)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !contains_forbidden_triangulation_wording(id)
        && !id.contains("검증됨")
        && !id.contains('✓')
        && !contains_forbidden_title_phrase(id)
}

pub fn canonical_triangulation_source(raw: &str) -> Option<&str> {
    if raw == "proposer" || raw == "paraphrase" {
        return Some(raw);
    }
    if let Some(id) = raw.strip_prefix("provider:")
        && is_valid_triangulation_provider_id(id)
    {
        return Some(raw);
    }
    None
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

impl CardTriangulation {
    pub fn parsed_mode(&self) -> Option<TriangulationMode> {
        TriangulationMode::from_wire(&self.mode)
    }

    pub fn parsed_independence(&self) -> Option<TriangulationIndependence> {
        TriangulationIndependence::from_wire(&self.independence)
    }

    pub fn parsed_outcome(&self) -> Option<TriangulationOutcome> {
        TriangulationOutcome::from_wire(&self.outcome)
    }

    pub fn is_active_mode(&self) -> bool {
        self.mode.is_empty()
            || matches!(
                self.parsed_mode(),
                Some(TriangulationMode::Auto | TriangulationMode::Manual)
            )
    }

    pub fn is_renderable(&self) -> bool {
        self.is_active_mode() && self.parsed_outcome().is_some()
    }

    pub fn is_agreement(&self) -> bool {
        self.is_renderable() && self.parsed_outcome() == Some(TriangulationOutcome::Agree)
    }

    pub fn outcome_label(&self) -> Option<&'static str> {
        self.is_renderable()
            .then(|| {
                self.parsed_outcome()
                    .map(TriangulationOutcome::display_label)
            })
            .flatten()
    }

    pub fn independence_label(&self) -> Option<&'static str> {
        self.is_renderable()
            .then(|| {
                self.parsed_independence()
                    .map(TriangulationIndependence::display_label)
            })
            .flatten()
    }

    fn split_vote_pair(&self) -> Option<[&TriangulationVote; 2]> {
        if !self.is_renderable() || self.parsed_outcome() != Some(TriangulationOutcome::Split) {
            return None;
        }
        let mut filtered: Vec<&TriangulationVote> = Vec::with_capacity(MAX_TRIANGULATION_VOTES);
        let mut has_proposer = false;
        let mut has_verifier = false;
        for vote in &self.votes {
            if filtered.len() >= MAX_TRIANGULATION_VOTES {
                break;
            }
            if vote.option_id.trim().is_empty() {
                continue;
            }
            if vote.source == "proposer" {
                if has_proposer {
                    continue;
                }
                has_proposer = true;
            } else {
                if has_verifier {
                    continue;
                }
                has_verifier = true;
            }
            filtered.push(vote);
        }
        if filtered.len() != MAX_TRIANGULATION_VOTES {
            return None;
        }
        let first_id = filtered[0].option_id.trim();
        let second_id = filtered[1].option_id.trim();
        if first_id == second_id {
            return None;
        }
        Some([filtered[0], filtered[1]])
    }

    pub fn split_option_ids(&self) -> Vec<&str> {
        let Some([first, second]) = self.split_vote_pair() else {
            return Vec::new();
        };
        vec![first.option_id.trim(), second.option_id.trim()]
    }

    pub fn split_diff_evidence_refs(&self) -> Vec<&str> {
        let Some(votes) = self.split_vote_pair() else {
            return Vec::new();
        };
        let ref_sets: Vec<HashSet<&str>> = votes
            .iter()
            .map(|v| {
                v.evidence_refs
                    .iter()
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .collect();
        let mut diff = Vec::new();
        for k in votes
            .iter()
            .flat_map(|v| v.evidence_refs.iter())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            if ref_sets.iter().any(|set| !set.contains(k)) && !diff.contains(&k) {
                diff.push(k);
            }
        }
        diff
    }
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
    pub fn has_renderable_triangulation(&self) -> bool {
        self.triangulation
            .as_ref()
            .is_some_and(CardTriangulation::is_renderable)
    }

    pub fn is_empty(&self) -> bool {
        self.recommendation.is_none()
            && self.unverified.is_empty()
            && self.unverified_overflow == 0
            && self.grounding_skipped == 0
            && !self.has_renderable_triangulation()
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

fn parse_evidence_items_lossy(value: Option<&Value>) -> Vec<EvidenceItem> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|ev| serde_json::from_value::<EvidenceItem>(ev.clone()).ok())
        .collect()
}

pub fn parse_claims_lossy(value: Option<&Value>) -> Vec<EvidenceClaim> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let text = obj.get("text").and_then(Value::as_str)?.to_string();
            let raw_ev = obj.get("evidence");
            let mut evidence = parse_evidence_items_lossy(raw_ev);
            if evidence.is_empty()
                && raw_ev
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
            {
                evidence.push(EvidenceItem::default());
            }
            Some(EvidenceClaim { text, evidence })
        })
        .collect()
}

fn parse_recommendation_lossy(value: Option<&Value>) -> Option<Recommendation> {
    let obj = value?.as_object()?;
    let option_id = obj
        .get("optionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let reason = obj.get("reason").and_then(Value::as_str)?.to_string();
    let evidence = parse_evidence_items_lossy(obj.get("evidence"));
    Some(Recommendation {
        option_id,
        reason,
        evidence,
    })
}

fn parse_unverified_lossy(value: Option<&Value>) -> Vec<UnverifiedItem> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let text = obj.get("text").and_then(Value::as_str)?.to_string();
            let option_id = obj
                .get("optionId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let field = obj
                .get("field")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let origin = obj
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let code = obj
                .get("code")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            Some(UnverifiedItem {
                text,
                option_id,
                field,
                origin,
                code,
            })
        })
        .collect()
}

pub(crate) fn deserialize_claims_lossy<'de, D>(
    deserializer: D,
) -> Result<Vec<EvidenceClaim>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(parse_claims_lossy(Some(&value)))
}

fn is_forbidden_lookup_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || octets[0] == 0
                || octets[0] >= 240
                || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 64)
                || (octets[0] == 192 && octets[1] == 0 && (octets[2] == 0 || octets[2] == 2))
                || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
                || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
                || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_lookup_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            let is_deprecated_v4_compat = segs[0] == 0
                && segs[1] == 0
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0
                && segs[5] == 0;
            let is_nat64_well_known = segs[0] == 0x0064
                && segs[1] == 0xff9b
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0
                && segs[5] == 0;
            let is_nat64_local = segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001;
            let is_6to4 = segs[0] == 0x2002;
            let is_teredo = segs[0] == 0x2001 && segs[1] == 0x0000;
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_deprecated_v4_compat
                || is_nat64_well_known
                || is_nat64_local
                || is_6to4
                || is_teredo
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
                || (segs[0] & 0xffc0) == 0xfec0
                || (segs[0] == 0x2001 && segs[1] == 0x0db8)
        }
    }
}

pub const HIDDEN_BIDI_NOTICE_KO: &str =
    "숨은 방향·제어 문자가 포함되어 <U+XXXX>로 표시했어요. 실행되는 원문 순서를 확인하세요.";

pub fn trim_ascii_whitespace(input: &str) -> &str {
    input.trim_matches(|ch: char| matches!(ch, ' ' | '\t' | '\r' | '\n'))
}

pub fn is_bidi_or_invisible_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

fn is_emoji_skin_tone_modifier(ch: char) -> bool {
    matches!(ch, '\u{1F3FB}'..='\u{1F3FF}')
}

fn is_emoji_zwj_left_modifier(ch: char) -> bool {
    ch == '\u{FE0F}' || is_emoji_skin_tone_modifier(ch)
}

fn is_supplementary_extended_pictographic(ch: char) -> bool {
    matches!(
        ch,
        '\u{1F004}'
            | '\u{1F0CF}'
            | '\u{1F170}'..='\u{1F171}'
            | '\u{1F17E}'..='\u{1F17F}'
            | '\u{1F18E}'
            | '\u{1F191}'..='\u{1F19A}'
            | '\u{1F201}'..='\u{1F202}'
            | '\u{1F21A}'
            | '\u{1F22F}'
            | '\u{1F232}'..='\u{1F23A}'
            | '\u{1F250}'..='\u{1F251}'
            | '\u{1F300}'..='\u{1F321}'
            | '\u{1F324}'..='\u{1F393}'
            | '\u{1F396}'..='\u{1F397}'
            | '\u{1F399}'..='\u{1F39B}'
            | '\u{1F39E}'..='\u{1F3F0}'
            | '\u{1F3F3}'..='\u{1F3F5}'
            | '\u{1F3F7}'..='\u{1F3FA}'
            | '\u{1F400}'..='\u{1F4FD}'
            | '\u{1F4FF}'..='\u{1F53D}'
            | '\u{1F549}'..='\u{1F54E}'
            | '\u{1F550}'..='\u{1F567}'
            | '\u{1F56F}'..='\u{1F570}'
            | '\u{1F573}'..='\u{1F57A}'
            | '\u{1F587}'
            | '\u{1F58A}'..='\u{1F58D}'
            | '\u{1F590}'
            | '\u{1F595}'..='\u{1F596}'
            | '\u{1F5A4}'..='\u{1F5A5}'
            | '\u{1F5A8}'
            | '\u{1F5B1}'..='\u{1F5B2}'
            | '\u{1F5BC}'
            | '\u{1F5C2}'..='\u{1F5C4}'
            | '\u{1F5D1}'..='\u{1F5D3}'
            | '\u{1F5DC}'..='\u{1F5DE}'
            | '\u{1F5E1}'
            | '\u{1F5E3}'
            | '\u{1F5E8}'
            | '\u{1F5EF}'
            | '\u{1F5F3}'
            | '\u{1F5FA}'..='\u{1F64F}'
            | '\u{1F680}'..='\u{1F6C5}'
            | '\u{1F6CB}'..='\u{1F6D2}'
            | '\u{1F6D5}'..='\u{1F6D8}'
            | '\u{1F6DC}'..='\u{1F6E5}'
            | '\u{1F6E9}'
            | '\u{1F6EB}'..='\u{1F6EC}'
            | '\u{1F6F0}'
            | '\u{1F6F3}'..='\u{1F6FC}'
            | '\u{1F7E0}'..='\u{1F7EB}'
            | '\u{1F7F0}'
            | '\u{1F90C}'..='\u{1F93A}'
            | '\u{1F93C}'..='\u{1F945}'
            | '\u{1F947}'..='\u{1F9FF}'
            | '\u{1FA70}'..='\u{1FA7C}'
            | '\u{1FA80}'..='\u{1FA8A}'
            | '\u{1FA8E}'..='\u{1FAC6}'
            | '\u{1FAC8}'
            | '\u{1FACD}'..='\u{1FADC}'
            | '\u{1FADF}'..='\u{1FAEA}'
            | '\u{1FAEF}'..='\u{1FAF8}'
    )
}

fn is_emoji_zwj_left_base(ch: char) -> bool {
    is_supplementary_extended_pictographic(ch) || matches!(ch, '\u{26D3}' | '\u{26F9}' | '\u{2764}')
}

fn is_emoji_zwj_right_base(ch: char) -> bool {
    is_supplementary_extended_pictographic(ch)
        || matches!(
            ch,
            '\u{2194}'
                ..='\u{2195}'
                    | '\u{2620}'
                    | '\u{2640}'
                    | '\u{2642}'
                    | '\u{2695}'
                    | '\u{2696}'
                    | '\u{26A7}'
                    | '\u{2708}'
                    | '\u{2744}'
                    | '\u{2764}'
                    | '\u{27A1}'
                    | '\u{2B1B}'
        )
}

fn regional_flag_tag_end(chars: &[char], start: usize) -> Option<usize> {
    const RGI_REGIONAL_FLAG_TAGS: [[char; 6]; 3] = [
        [
            '\u{E0067}',
            '\u{E0062}',
            '\u{E0065}',
            '\u{E006E}',
            '\u{E0067}',
            '\u{E007F}',
        ],
        [
            '\u{E0067}',
            '\u{E0062}',
            '\u{E0073}',
            '\u{E0063}',
            '\u{E0074}',
            '\u{E007F}',
        ],
        [
            '\u{E0067}',
            '\u{E0062}',
            '\u{E0077}',
            '\u{E006C}',
            '\u{E0073}',
            '\u{E007F}',
        ],
    ];
    if chars.get(start) != Some(&'\u{1F3F4}') {
        return None;
    }
    let rest = chars.get(start + 1..start + 7)?;
    RGI_REGIONAL_FLAG_TAGS
        .iter()
        .any(|seq| rest == seq)
        .then_some(start + 7)
}

fn is_valid_emoji_zwj(chars: &[char], idx: usize) -> bool {
    if chars.get(idx) != Some(&'\u{200D}') || idx == 0 {
        return false;
    }
    let Some(&next) = chars.get(idx + 1) else {
        return false;
    };
    if !is_emoji_zwj_right_base(next) {
        return false;
    }
    let prev = chars[idx - 1];
    let left_base = if is_emoji_zwj_left_modifier(prev) {
        if idx < 2 {
            return false;
        }
        chars[idx - 2]
    } else {
        prev
    };
    is_emoji_zwj_left_base(left_base)
        || (matches!(left_base, '\u{2640}' | '\u{2642}') && next == '\u{27A1}')
}

pub fn visualize_bidi_and_invisible_chars(input: &str) -> (String, bool) {
    if !input.chars().any(is_bidi_or_invisible_control) {
        return (input.to_string(), false);
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut changed = false;
    let mut idx = 0usize;
    while idx < chars.len() {
        if let Some(end) = regional_flag_tag_end(&chars, idx) {
            for &ch in &chars[idx..end] {
                out.push(ch);
            }
            idx = end;
            continue;
        }
        let ch = chars[idx];
        if ch == '\u{200D}' && is_valid_emoji_zwj(&chars, idx) {
            out.push(ch);
        } else if is_bidi_or_invisible_control(ch) {
            changed = true;
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("<U+{:04X}>", ch as u32));
        } else {
            out.push(ch);
        }
        idx += 1;
    }
    if changed {
        (out, true)
    } else {
        (input.to_string(), false)
    }
}

pub fn format_visible_bidi_and_invisible(input: &str) -> String {
    visualize_bidi_and_invisible_chars(input).0
}

pub fn contains_visible_bidi_or_invisible(input: &str) -> bool {
    visualize_bidi_and_invisible_chars(input).1
}

pub(crate) fn strip_untrusted_control_and_bidi_chars(
    value: &str,
    preserve_newlines: bool,
) -> String {
    value
        .chars()
        .filter(|&ch| {
            if is_bidi_or_invisible_control(ch) {
                return false;
            }
            if preserve_newlines {
                ch == '\n' || ch == '\t' || !ch.is_control()
            } else {
                !ch.is_control()
            }
        })
        .collect()
}

fn has_disallowed_control_or_hidden_char(raw: &str) -> bool {
    raw.chars()
        .any(|ch| ch.is_control() || is_bidi_or_invisible_control(ch))
}

fn clean_evidence_text(raw: &str, max_chars: usize, preserve_newlines: bool) -> String {
    let stripped = strip_untrusted_control_and_bidi_chars(raw, preserve_newlines);
    bounded_trimmed_text(&stripped, max_chars)
}

pub fn validate_readonly_web_url(raw: &str) -> Result<Url, String> {
    if has_disallowed_control_or_hidden_char(raw) {
        return Err("Control or hidden characters in URL are not allowed".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_EVIDENCE_URL_CHARS {
        return Err("`url` must be a non-empty URL up to 2048 characters".to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "Invalid URL".to_string())?;
    if parsed.as_str().len() > MAX_EVIDENCE_URL_CHARS {
        return Err("`url` must be a non-empty URL up to 2048 characters".to_string());
    }
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http and https URLs are allowed".to_string());
    }
    let after_scheme = trimmed
        .split_once(':')
        .map(|(_, rest)| rest.trim_start_matches(['/', '\\']))
        .unwrap_or("");
    let raw_authority = after_scheme
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or("");
    if raw_authority.contains('@') || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials in URL are not allowed".to_string());
    }
    let Some(host) = parsed.host() else {
        return Err("URL missing host".to_string());
    };
    match host {
        Host::Ipv4(v4) => {
            if is_forbidden_lookup_ip(IpAddr::V4(v4)) {
                return Err("Blocked loopback/private/link-local IPv4 host".to_string());
            }
        }
        Host::Ipv6(v6) => {
            if is_forbidden_lookup_ip(IpAddr::V6(v6)) {
                return Err("Blocked loopback/private/link-local IPv6 host".to_string());
            }
        }
        Host::Domain(dom) => {
            let lower = dom.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower.ends_with(".ts.net")
            {
                return Err("Blocked local or private hostname".to_string());
            }
        }
    }
    Ok(parsed)
}

fn bounded_trimmed_text(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    trimmed.chars().take(max_chars).collect()
}

fn contains_forbidden_title_phrase(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    FORBIDDEN_TITLE_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn reject_unknown_keys(
    map: &Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown key `{key}` in {context}"));
        }
    }
    Ok(())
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

fn validate_evidence_item_raw(raw: &Value, context: &str) -> Result<Option<EvidenceItem>, String> {
    let map = raw
        .as_object()
        .ok_or_else(|| format!("{context} must be an object"))?;
    reject_unknown_keys(map, &ALLOWED_EVIDENCE_KEYS, context)?;

    let kind = required_string_field(map, "kind", context)?.trim();

    let Ok(raw_note) = parse_optional_str_e_tier(map, "note") else {
        return Ok(None);
    };
    let note = raw_note
        .map(|s| clean_evidence_text(s, MAX_EVIDENCE_NOTE_CHARS, false))
        .filter(|s| !s.is_empty());

    match kind {
        "file_line" => {
            let Ok(Some(path_str)) = parse_optional_str_e_tier(map, "path") else {
                return Ok(None);
            };
            let Some(valid_path) = validate_file_line_path(path_str) else {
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
            let command = clean_evidence_text(cmd_str, MAX_EVIDENCE_COMMAND_CHARS, false);
            let output = clean_evidence_text(out_str, MAX_EVIDENCE_OUTPUT_CHARS, true);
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
            let metric = clean_evidence_text(metric_str, MAX_EVIDENCE_METRIC_CHARS, false);
            let value = clean_evidence_text(val_str, MAX_EVIDENCE_VALUE_CHARS, false);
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
            let Ok(parsed_url) = validate_readonly_web_url(url_str) else {
                return Ok(None);
            };
            let Ok(raw_title) = parse_optional_str_e_tier(map, "title") else {
                return Ok(None);
            };
            let title = raw_title
                .map(|s| clean_evidence_text(s, MAX_EVIDENCE_TITLE_CHARS, false))
                .filter(|s| !s.is_empty());
            Ok(Some(EvidenceItem {
                kind: "link".to_string(),
                url: Some(parsed_url.as_str().to_string()),
                title,
                note,
                ..Default::default()
            }))
        }
        _ => Ok(None),
    }
}

pub fn cleaned_conversation_quote(raw: &str) -> String {
    strip_untrusted_control_and_bidi_chars(raw, false)
        .trim()
        .to_string()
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
            .is_some_and(|q| !cleaned_conversation_quote(q).is_empty()),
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
        reject_unknown_keys(map, &ALLOWED_CLAIM_KEYS, &item_ctx)?;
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
            match validate_evidence_item_raw(ev_val, &ev_ctx)? {
                Some(ev) => valid_evidence.push(ev),
                None => acc.summary.dropped_evidence += 1,
            }
        }
        let cleaned_text = clean_evidence_text(raw_text, MAX_CLAIM_TEXT_CHARS, false);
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
            acc.summary.moved += 1;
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
        reject_unknown_keys(map, &ALLOWED_UNVERIFIED_KEYS, &ctx)?;
        let raw_text = required_string_field(map, "text", &ctx)?;
        let raw_option_id = optional_string_field(map, "optionId", &ctx)?;
        let raw_field_name = optional_string_field(map, "field", &ctx)?;
        let cleaned_text = clean_evidence_text(raw_text, MAX_CLAIM_TEXT_CHARS, false);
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
    reject_unknown_keys(map, &ALLOWED_RECOMMENDATION_KEYS, "recommendation")?;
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
        match validate_evidence_item_raw(ev_val, &ctx)? {
            Some(ev) => valid_evidence.push(ev),
            None => summary.dropped_evidence += 1,
        }
    }
    let cleaned_reason = clean_evidence_text(raw_reason, MAX_RECOMMENDATION_REASON_CHARS, false);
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
        summary.moved += 1;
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
        summary.moved += 1;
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
            &mut acc,
        )?;
        let pros =
            normalize_claim_list_raw(opt_map.get("pros"), Some(option_id), "pros", &ctx, &mut acc)?;
        let cons =
            normalize_claim_list_raw(opt_map.get("cons"), Some(option_id), "cons", &ctx, &mut acc)?;
        option_claims.push(OptionClaims { impact, pros, cons });
    }

    let agent_unverified = normalize_agent_unverified_raw(top_map.get("unverified"), &valid_ids)?;
    let mut rec_moved = Vec::new();
    let recommendation = normalize_recommendation_raw(
        top_map.get("recommendation"),
        &valid_ids,
        &mut rec_moved,
        &mut summary,
    )?;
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

fn non_empty_str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn is_optionless_genui_block(root: &Map<String, Value>) -> bool {
    let content_obj = root.get("content").and_then(Value::as_object);
    let raw_kind = non_empty_str_field(root, "kind")
        .or_else(|| non_empty_str_field(root, "componentType"))
        .or_else(|| content_obj.and_then(|c| non_empty_str_field(c, "kind")))
        .or_else(|| content_obj.and_then(|c| non_empty_str_field(c, "componentType")));
    raw_kind.is_some_and(|k| k.eq_ignore_ascii_case("form"))
}

fn resolve_genui_options_key(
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

fn container_has_any_evidence_field(container: &Map<String, Value>, allow_options: bool) -> bool {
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
                    &mut acc,
                )?;
                let pros = normalize_claim_list_raw(
                    opt_map.get("pros"),
                    id.as_deref(),
                    "pros",
                    &ctx,
                    &mut acc,
                )?;
                let cons = normalize_claim_list_raw(
                    opt_map.get("cons"),
                    id.as_deref(),
                    "cons",
                    &ctx,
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
        &mut block_acc,
    )?;
    let block_pros =
        normalize_claim_list_raw(container.get("pros"), None, "pros", "block", &mut block_acc)?;
    let block_cons =
        normalize_claim_list_raw(container.get("cons"), None, "cons", "block", &mut block_acc)?;
    let block_claims = OptionClaims {
        impact: block_impact,
        pros: block_pros,
        cons: block_cons,
    };

    if total_claims > MAX_BLOCK_CLAIMS {
        return Err(format!("GenUI block exceeds max {MAX_BLOCK_CLAIMS} claims"));
    }

    let agent_unverified = normalize_agent_unverified_raw(container.get("unverified"), &valid_ids)?;
    let mut rec_moved = Vec::new();
    let recommendation = normalize_recommendation_raw(
        container.get("recommendation"),
        &valid_ids,
        &mut rec_moved,
        &mut summary,
    )?;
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

pub fn normalize_genui_container_in_place(container: &mut Map<String, Value>) {
    normalize_genui_container_in_place_with_options(container, true);
}

pub(crate) fn normalize_genui_container_in_place_with_options(
    container: &mut Map<String, Value>,
    allow_options: bool,
) {
    if !container_has_any_evidence_field(container, allow_options) {
        return;
    }
    match try_normalize_genui_container_agent_input(container, allow_options) {
        Ok(normalized) => {
            apply_normalized_to_genui_container(container, &normalized, allow_options)
        }
        Err(_) => strip_genui_container_evidence(container, allow_options, true),
    }
}

pub fn normalize_genui_block_agent_input(block: &mut Value) {
    let Some(root) = block.as_object_mut() else {
        return;
    };
    let allow_options = !is_optionless_genui_block(root);
    let mut normalized_nested = false;
    if let Some(Value::Object(content)) = root.get_mut("content") {
        if let Some(Value::Object(nested_payload)) = content.get_mut("payload")
            && container_has_any_evidence_field(nested_payload, allow_options)
        {
            normalize_genui_container_in_place_with_options(nested_payload, allow_options);
            normalized_nested = true;
        }
        if container_has_any_evidence_field(content, allow_options) {
            normalize_genui_container_in_place_with_options(content, allow_options);
            normalized_nested = true;
        }
    }
    if let Some(Value::Object(payload)) = root.get_mut("payload")
        && container_has_any_evidence_field(payload, allow_options)
    {
        normalize_genui_container_in_place_with_options(payload, allow_options);
        normalized_nested = true;
    }
    if normalized_nested {
        strip_genui_container_evidence(root, allow_options, false);
    } else if container_has_any_evidence_field(root, allow_options) {
        normalize_genui_container_in_place_with_options(root, allow_options);
    }
}

fn parse_bounded_string_list_lossy(
    value: Option<&Value>,
    max_items: usize,
    max_chars: usize,
) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| v.as_str().map(|s| clean_evidence_text(s, max_chars, false)))
        .filter(|s| !s.is_empty())
        .take(max_items)
        .collect()
}

fn cap_triangulation_wire_token(raw: &str, invalid_marker: &str) -> String {
    if raw.len() > 32 {
        invalid_marker.to_string()
    } else {
        raw.to_string()
    }
}

fn sanitize_triangulation_vote(v: TriangulationVote) -> Option<TriangulationVote> {
    let source = canonical_triangulation_source(&v.source)
        .unwrap_or_default()
        .to_string();
    let option_id = clean_evidence_text(&v.option_id, MAX_TRIANGULATION_OPTION_ID_CHARS, false);
    let stripped_reason = strip_untrusted_control_and_bidi_chars(&v.reason, false);
    let reason = if contains_forbidden_title_phrase(&stripped_reason) {
        String::new()
    } else {
        bounded_trimmed_text(&stripped_reason, MAX_RECOMMENDATION_REASON_CHARS)
    };
    let evidence_refs: Vec<String> = v
        .evidence_refs
        .into_iter()
        .map(|s| clean_evidence_text(&s, MAX_TRIANGULATION_REF_CHARS, false))
        .filter(|s| !s.is_empty())
        .take(MAX_TRIANGULATION_EVIDENCE_REFS)
        .collect();
    if source.is_empty() && option_id.is_empty() && reason.is_empty() && evidence_refs.is_empty() {
        None
    } else {
        Some(TriangulationVote {
            source,
            option_id,
            reason,
            evidence_refs,
        })
    }
}

fn parse_triangulation_lossy(value: Option<&Value>) -> Option<CardTriangulation> {
    let obj = value?.as_object()?;
    let mode = match obj.get("mode") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => cap_triangulation_wire_token(s, "invalid"),
        Some(_) => return None,
    };
    let independence = match obj.get("independence") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => cap_triangulation_wire_token(s, ""),
        Some(_) => String::new(),
    };
    let outcome = match obj.get("outcome") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => cap_triangulation_wire_token(s, "invalid"),
        Some(_) => return None,
    };
    let votes = match obj.get("votes") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| {
                let map = v.as_object()?;
                let str_field = |k: &str| {
                    map.get(k)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                sanitize_triangulation_vote(TriangulationVote {
                    source: str_field("source"),
                    option_id: str_field("optionId"),
                    reason: str_field("reason"),
                    evidence_refs: parse_bounded_string_list_lossy(
                        map.get("evidenceRefs"),
                        MAX_TRIANGULATION_EVIDENCE_REFS,
                        MAX_TRIANGULATION_REF_CHARS,
                    ),
                })
            })
            .take(MAX_TRIANGULATION_VOTES)
            .collect(),
        _ => Vec::new(),
    };
    let evidence_check = obj
        .get("evidenceCheck")
        .and_then(Value::as_object)
        .map(|chk| TriangulationEvidenceCheck {
            verified: parse_bounded_string_list_lossy(
                chk.get("verified"),
                MAX_TRIANGULATION_CHECK_REFS,
                MAX_TRIANGULATION_REF_CHARS,
            ),
            failed: parse_bounded_string_list_lossy(
                chk.get("failed"),
                MAX_TRIANGULATION_CHECK_REFS,
                MAX_TRIANGULATION_REF_CHARS,
            ),
        })
        .unwrap_or_default();
    Some(CardTriangulation {
        mode,
        independence,
        votes,
        outcome,
        evidence_check,
    })
}

fn sanitize_stored_triangulation(mut tri: CardTriangulation) -> CardTriangulation {
    let clean_check = |items: Vec<String>| -> Vec<String> {
        items
            .into_iter()
            .map(|s| clean_evidence_text(&s, MAX_TRIANGULATION_REF_CHARS, false))
            .filter(|s| !s.is_empty())
            .take(MAX_TRIANGULATION_CHECK_REFS)
            .collect()
    };
    tri.mode = cap_triangulation_wire_token(&tri.mode, "invalid");
    tri.independence = cap_triangulation_wire_token(&tri.independence, "");
    tri.outcome = cap_triangulation_wire_token(&tri.outcome, "invalid");
    tri.votes = tri
        .votes
        .into_iter()
        .filter_map(sanitize_triangulation_vote)
        .take(MAX_TRIANGULATION_VOTES)
        .collect();
    tri.evidence_check = TriangulationEvidenceCheck {
        verified: clean_check(tri.evidence_check.verified),
        failed: clean_check(tri.evidence_check.failed),
    };
    tri
}

pub fn parse_card_evidence_from_container(container: &Map<String, Value>) -> CardEvidence {
    let recommendation = parse_recommendation_lossy(container.get("recommendation"));
    let unverified = parse_unverified_lossy(container.get("unverified"));
    let unverified_overflow = container
        .get("unverifiedOverflow")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let grounding_skipped = container
        .get("groundingSkipped")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let triangulation = parse_triangulation_lossy(container.get("triangulation"));
    CardEvidence {
        recommendation,
        unverified,
        unverified_overflow,
        grounding_skipped,
        triangulation,
    }
}

pub fn parse_block_claims_from_container(container: &Map<String, Value>) -> OptionClaims {
    OptionClaims {
        impact: parse_claims_lossy(container.get("impact")),
        pros: parse_claims_lossy(container.get("pros")),
        cons: parse_claims_lossy(container.get("cons")),
    }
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
        triangulation: raw_evidence
            .triangulation
            .map(sanitize_stored_triangulation),
    };

    (out_options, out_block, out_evidence)
}

pub fn filter_stored_claims_only(claims: &[EvidenceClaim]) -> Vec<EvidenceClaim> {
    let mut ignored = Vec::new();
    filter_stored_claims(claims, None, "claim", &mut ignored)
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
    use serde_json::json;

    use super::*;
    use crate::genui::{
        GENUI_FORBIDDEN_KINDS, GENUI_PRIVACY_REJECTED_KINDS, GenUiBlock, GenUiKind, GenUiOption,
    };
    use crate::rooms::{RoomCardEvidenceState, RoomOwnerCard};

    const VECTORS_JSON: &str =
        include_str!("../../../../../design/SPEC/fixtures/decision-evidence-vectors.json");

    #[test]
    fn p10_shared_json_vectors_match_protocol_implementation() {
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
            let res = normalize_room_evidence_agent_input(top, &pairs);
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
            normalize_genui_block_agent_input(&mut actual);
            assert_eq!(actual, case["expect"], "genui vector {name} mismatch");
        }
    }

    #[test]
    fn p01_p02_p03_p04_p05_p06_room_card_compatibility_and_stored_guard() {
        let legacy_array_card: RoomOwnerCard = serde_json::from_value(json!({
            "cardId": "card-leg-1",
            "kind": "action_proposal",
            "roomId": "room-1",
            "chainId": "chain-1",
            "reason": "Legacy",
            "optionsJson": r#"[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"Save"}]"#
        }))
        .expect("P01 array legacy deserialize");
        assert_eq!(legacy_array_card.parsed_evidence(), CardEvidence::default());
        assert_eq!(legacy_array_card.parsed_action_options().len(), 1);
        assert_eq!(
            legacy_array_card.evidence_state(),
            RoomCardEvidenceState::Legacy
        );

        let legacy_obj_card: RoomOwnerCard = serde_json::from_value(json!({
            "cardId": "card-leg-2",
            "kind": "action_proposal",
            "roomId": "room-1",
            "chainId": "chain-1",
            "reason": "Legacy obj",
            "optionsJson": { "options": [{ "optionId": "opt-1", "actionKind": "dismiss", "label": "Dismiss" }] }
        }))
        .expect("P01 object legacy deserialize");
        assert_eq!(legacy_obj_card.parsed_action_options().len(), 1);
        assert_eq!(
            legacy_obj_card.parsed_action_options()[0].action_kind,
            "dismiss"
        );
        assert_eq!(
            legacy_obj_card.evidence_state(),
            RoomCardEvidenceState::Legacy
        );

        let q3_empty_ev_card: RoomOwnerCard = serde_json::from_value(json!({
            "cardId": "card-q3",
            "kind": "action_proposal",
            "roomId": "room-1",
            "chainId": "chain-1",
            "reason": "New without evidence",
            "optionsJson": r#"[{"optionId":"opt-1","actionKind":"dismiss","label":"Dismiss"}]"#,
            "evidenceJson": "{}"
        }))
        .expect("Q3 empty envelope deserialize");
        assert_eq!(
            q3_empty_ev_card.evidence_state(),
            RoomCardEvidenceState::MissingEvidence
        );

        let q3_option_only_card: RoomOwnerCard = serde_json::from_value(json!({
            "cardId": "card-q3-option-only",
            "kind": "action_proposal",
            "roomId": "room-1",
            "chainId": "chain-1",
            "reason": "Option claims with empty evidence envelope",
            "optionsJson": serde_json::to_string(&json!([
                {
                    "optionId": "opt-1",
                    "actionKind": "save_research_artifact",
                    "label": "Save",
                    "pros": [{
                        "text": "Backed claim",
                        "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 1 }]
                    }]
                }
            ])).expect("opts json"),
            "evidenceJson": "{}"
        }))
        .expect("Q3 option-only envelope deserialize");
        assert_eq!(
            q3_option_only_card.evidence_state(),
            RoomCardEvidenceState::Present
        );

        let stored_example: RoomOwnerCard = serde_json::from_value(json!({
            "cardId": "card-p02",
            "kind": "action_proposal",
            "roomId": "room-1",
            "chainId": "chain-1",
            "reason": "Backed proposal",
            "optionsJson": serde_json::to_string(&json!([
                {
                    "optionId": "opt-1",
                    "actionKind": "start_coding_new_branch",
                    "label": "Start coding",
                    "impact": [{
                        "text": "Touches agy_routing.rs",
                        "evidence": [{ "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/agy_routing.rs", "line": 619, "lineEnd": 721, "futureField": true }]
                    }],
                    "pros": [{
                        "text": "Within body limit",
                        "evidence": [{ "kind": "measured_value", "metric": "MAX_REQUEST_BODY_BYTES", "value": "64 KiB" }]
                    }]
                },
                {
                    "optionId": "opt-2",
                    "actionKind": "save_research_artifact",
                    "label": "Save only"
                }
            ])).expect("opts json"),
            "evidenceJson": serde_json::to_string(&json!({
                "recommendation": {
                    "optionId": "opt-1",
                    "reason": "Focused change",
                    "evidence": [{ "kind": "file_line", "path": "server-rs/crates/af-desk-server/src/agy_routing.rs", "line": 619 }],
                    "extraRecField": "ignored"
                },
                "unverified": [
                    { "text": "Mobile check pending", "optionId": "opt-1", "field": "impact", "origin": "agent", "extraU": 1 },
                    { "text": "Review scope", "optionId": "opt-1", "field": "cons", "origin": "host", "code": "no_evidence" }
                ],
                "triangulation": {
                    "mode": "auto",
                    "independence": "cross_provider",
                    "votes": [{ "source": "proposer", "optionId": "opt-1", "reason": "ok", "evidenceRefs": ["file:a.rs:1"], "futureVote": 1 }],
                    "outcome": "agree",
                    "evidenceCheck": { "verified": ["file:a.rs:1"], "failed": [] },
                    "futureTri": "ok"
                },
                "futureTopField": 123
            })).expect("ev json"),
            "futureCardField": "ignored"
        }))
        .expect("P02 + P03 deserialize");

        assert_eq!(
            stored_example.evidence_state(),
            RoomCardEvidenceState::Present
        );
        let opts_with_claims = stored_example.parsed_action_options_with_claims();
        assert_eq!(opts_with_claims.len(), 2);
        assert_eq!(opts_with_claims[0].impact.len(), 1);
        assert_eq!(opts_with_claims[0].pros.len(), 1);
        let claims_map = stored_example.parsed_option_claims();
        assert_eq!(claims_map["opt-1"].impact.len(), 1);
        let ev = stored_example.parsed_evidence();
        assert_eq!(
            ev.recommendation.as_ref().map(|r| r.option_id.as_str()),
            Some("opt-1")
        );
        assert_eq!(ev.unverified.len(), 2);
        assert_eq!(
            ev.triangulation.as_ref().map(|t| t.outcome.as_str()),
            Some("agree")
        );

        let future_kind_and_unbacked: RoomOwnerCard = serde_json::from_value(json!({
            "cardId": "card-p04-p05-p06",
            "kind": "action_proposal",
            "roomId": "room-1",
            "chainId": "chain-1",
            "reason": "Stored guard tests",
            "optionsJson": serde_json::to_string(&json!([
                {
                    "optionId": "opt-1",
                    "actionKind": "save_research_artifact",
                    "label": "Save",
                    "impact": [{
                        "text": "Future evidence kind survives stored mode",
                        "evidence": [{ "kind": "future_kind", "note": "preserved note" }]
                    }],
                    "pros": [{ "text": "Unbacked stored pro", "evidence": [] }],
                    "cons": "not-an-array"
                }
            ])).expect("opts json")
        }))
        .expect("P04 P05 P06 deserialize");

        let guarded_opts = future_kind_and_unbacked.parsed_action_options_with_claims();
        assert_eq!(guarded_opts.len(), 1);
        assert_eq!(guarded_opts[0].impact.len(), 1);
        assert_eq!(guarded_opts[0].impact[0].evidence[0].kind, "future_kind");
        assert_eq!(
            guarded_opts[0].impact[0].evidence[0].note.as_deref(),
            Some("preserved note")
        );
        assert!(guarded_opts[0].pros.is_empty());
        assert!(guarded_opts[0].cons.is_empty());
        let guarded_ev = future_kind_and_unbacked.parsed_evidence();
        assert_eq!(guarded_ev.unverified.len(), 1);
        assert_eq!(guarded_ev.unverified[0].text, "Unbacked stored pro");
        assert_eq!(guarded_ev.unverified[0].origin, "host");
        assert_eq!(
            guarded_ev.unverified[0].code.as_deref(),
            Some("no_evidence")
        );
    }

    #[test]
    fn p06_p07_p08_p09_p11_genui_block_evidence_and_policy_invariance() {
        let malformed_opt: GenUiOption = serde_json::from_value(json!({
            "id": "a",
            "title": "Choice A",
            "pros": "malformed-string",
            "impact": 42,
            "unknownField": true
        }))
        .expect("P06 + P03 GenUiOption deserialize");
        assert_eq!(malformed_opt.id, "a");
        assert!(malformed_opt.pros.is_empty());
        assert!(malformed_opt.impact.is_empty());

        let spoofed_inline: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p07",
            "kind": "choice_list",
            "title": "Pick one",
            "content": {
                "options": [
                    {
                        "id": "a",
                        "title": "Option A",
                        "pros": [{ "text": "Fast", "evidence": [{ "kind": "measured_value", "metric": "ms", "value": "1" }] }]
                    }
                ],
                "unverified": [{ "text": "spoof", "origin": "host" }]
            }
        }))
        .expect("deserialize spoofed inline");
        let normalized_inline = spoofed_inline.with_agent_input_evidence_normalized();
        assert!(normalized_inline.options()[0].pros.is_empty());
        let inline_ev = normalized_inline.decision_evidence();
        assert_eq!(inline_ev.unverified.len(), 1);
        assert_eq!(inline_ev.unverified[0].origin, "host");
        assert_eq!(
            inline_ev.unverified[0].code.as_deref(),
            Some("evidence_rejected")
        );

        let spoofed_triangulation: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p07-tri",
            "kind": "choice_list",
            "title": "Pick one",
            "payload": {
                "options": [{ "id": "a", "title": "Option A" }],
                "triangulation": { "outcome": "agree" }
            }
        }))
        .expect("deserialize triangulation spoof");
        let normalized_tri = spoofed_triangulation.with_agent_input_evidence_normalized();
        let tri_ev = normalized_tri.decision_evidence();
        assert_eq!(tri_ev.triangulation, None);
        assert_eq!(tri_ev.unverified.len(), 1);
        assert_eq!(
            tri_ev.unverified[0].code.as_deref(),
            Some("evidence_rejected")
        );

        let form_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p08",
            "kind": "form",
            "title": "Submit details",
            "content": {
                "fields": [{ "id": "name", "label": "Name" }],
                "impact": [
                    { "text": "Creates record", "evidence": [{ "kind": "file_line", "path": "src/db.rs", "line": 10 }] },
                    { "text": "Unbacked form impact" }
                ],
                "recommendation": {
                    "optionId": "accept",
                    "reason": "Optionless rec until Q2",
                    "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }]
                }
            }
        }))
        .expect("P08 form block");
        assert_eq!(form_block.kind, GenUiKind::Form);
        assert_eq!(form_block.block_claims().impact.len(), 1);
        let form_ev = form_block.decision_evidence();
        assert_eq!(form_ev.recommendation, None);
        assert_eq!(form_ev.unverified.len(), 2);
        assert!(
            form_ev
                .unverified
                .iter()
                .any(|u| u.code.as_deref() == Some("option_mismatch"))
        );

        let plain_choice: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p09-a",
            "kind": "choice_list",
            "title": "Plan",
            "content": {
                "options": [
                    { "id": "a", "title": "Plan A" },
                    { "id": "b", "title": "Plan B" }
                ]
            }
        }))
        .expect("plain choice");
        let evidenced_choice: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p09-b",
            "kind": "choice_list",
            "title": "Plan",
            "content": {
                "options": [
                    {
                        "id": "a",
                        "title": "Plan A",
                        "impact": [{ "text": "Scope", "evidence": [{ "kind": "link", "url": "https://example.com/a" }] }],
                        "pros": [{ "text": "Unbacked pro" }],
                        "cons": "malformed"
                    },
                    { "id": "b", "title": "Plan B" }
                ],
                "recommendation": {
                    "optionId": "a",
                    "reason": "Backed",
                    "evidence": [{ "kind": "link", "url": "https://example.com/a" }]
                }
            }
        }))
        .expect("evidenced choice");
        assert_eq!(
            plain_choice.is_policy_allowed(),
            evidenced_choice.is_policy_allowed()
        );
        assert!(evidenced_choice.is_policy_allowed());

        for forbidden_kind in GENUI_FORBIDDEN_KINDS
            .iter()
            .chain(GENUI_PRIVACY_REJECTED_KINDS.iter())
        {
            let plain_forbidden: GenUiBlock = serde_json::from_value(json!({
                "blockId": format!("blk-p09-plain-{forbidden_kind}"),
                "kind": forbidden_kind,
                "title": "Status",
                "content": {
                    "options": [{ "id": "a", "title": "Option A" }]
                }
            }))
            .expect("plain forbidden block");
            let evidenced_forbidden: GenUiBlock = serde_json::from_value(json!({
                "blockId": format!("blk-p09-ev-{forbidden_kind}"),
                "kind": forbidden_kind,
                "title": "Status",
                "content": {
                    "options": [{
                        "id": "a",
                        "title": "Option A",
                        "pros": [{ "text": "Backed", "evidence": [{ "kind": "link", "url": "https://example.com/a" }] }]
                    }],
                    "recommendation": {
                        "optionId": "a",
                        "reason": "Backed",
                        "evidence": [{ "kind": "link", "url": "https://example.com/a" }]
                    },
                    "unverified": [{ "text": "Note", "origin": "agent" }]
                }
            }))
            .expect("evidenced forbidden block");
            assert!(!plain_forbidden.is_policy_allowed());
            assert_eq!(
                plain_forbidden.is_policy_allowed(),
                evidenced_forbidden.is_policy_allowed(),
                "P09 invariance failed for forbidden kind {forbidden_kind}"
            );
        }

        let plain_forbidden_label: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p09-label-plain",
            "kind": "choice_list",
            "title": "Pick",
            "content": { "options": [{ "id": "a", "title": "Approve now" }] }
        }))
        .expect("plain forbidden label");
        let evidenced_forbidden_label: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p09-label-ev",
            "kind": "choice_list",
            "title": "Pick",
            "content": {
                "options": [{
                    "id": "a",
                    "title": "Approve now",
                    "impact": [{ "text": "Scope", "evidence": [{ "kind": "file_line", "path": "src/a.rs", "line": 1 }] }]
                }]
            }
        }))
        .expect("evidenced forbidden label");
        assert!(!plain_forbidden_label.is_policy_allowed());
        assert_eq!(
            plain_forbidden_label.is_policy_allowed(),
            evidenced_forbidden_label.is_policy_allowed()
        );

        let opts = evidenced_choice.options();
        assert_eq!(opts.len(), 2);
        assert_eq!(opts[0].impact.len(), 1);
        assert!(opts[0].pros.is_empty());
        let ev = evidenced_choice.decision_evidence();
        assert_eq!(
            ev.recommendation.as_ref().map(|r| r.option_id.as_str()),
            Some("a")
        );
        assert_eq!(ev.unverified.len(), 1);
        assert_eq!(ev.unverified[0].text, "Unbacked pro");

        let payload_choice: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-p11-payload",
            "kind": "choice_list",
            "title": "Payload container",
            "payload": {
                "options": [
                    {
                        "id": "p1",
                        "title": "Payload Opt",
                        "pros": [{ "text": "Backed in payload", "evidence": [{ "kind": "measured_value", "metric": "ms", "value": "5" }] }]
                    }
                ],
                "recommendation": {
                    "optionId": "p1",
                    "reason": "Found in payload",
                    "evidence": [{ "kind": "measured_value", "metric": "ms", "value": "5" }]
                }
            }
        }))
        .expect("P11 payload choice");
        assert_eq!(payload_choice.options()[0].pros.len(), 1);
        assert_eq!(
            payload_choice
                .decision_evidence()
                .recommendation
                .as_ref()
                .map(|r| r.option_id.as_str()),
            Some("p1")
        );
    }

    #[test]
    fn content_payload_normalization_blocks_wire_promotion_bypass() {
        let mut wire = json!({
            "blockId": "blk-nested-payload",
            "kind": "choice_list",
            "title": "Nested payload wire",
            "triangulation": { "outcome": "agree" },
            "recommendation": { "optionId": "a", "reason": "outer", "evidence": [] },
            "unverified": [{ "text": "outer spoof", "origin": "host" }],
            "content": {
                "payload": {
                    "options": [{
                        "id": "a",
                        "title": "Option A",
                        "pros": [{ "text": "Backed", "evidence": [{ "kind": "measured_value", "metric": "m", "value": "1" }] }]
                    }],
                    "triangulation": { "outcome": "agree" },
                    "unverified": [{ "text": "spoof", "origin": "host", "code": "no_evidence" }]
                }
            }
        });
        normalize_genui_block_agent_input(&mut wire);
        assert!(wire.get("triangulation").is_none());
        assert!(wire.get("recommendation").is_none());
        assert!(wire.get("unverified").is_none());

        let promoted: GenUiBlock = serde_json::from_value(wire).expect("deserialize promoted wire");
        assert!(promoted.options()[0].pros.is_empty());
        let ev = promoted.decision_evidence();
        assert_eq!(ev.triangulation, None);
        assert_eq!(ev.unverified.len(), 1);
        assert_eq!(ev.unverified[0].code.as_deref(), Some("evidence_rejected"));

        let inline_nested: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-inline-nested",
            "kind": "choice_list",
            "title": "Inline nested payload",
            "content": {
                "payload": {
                    "options": [{ "id": "a", "title": "Option A" }],
                    "triangulation": { "outcome": "agree" }
                }
            }
        }))
        .expect("deserialize inline nested");
        let normalized = inline_nested.with_agent_input_evidence_normalized();
        assert_eq!(normalized.decision_evidence().triangulation, None);
        assert_eq!(
            normalized.decision_evidence().unverified[0].code.as_deref(),
            Some("evidence_rejected")
        );
        assert!(
            normalized
                .content
                .as_ref()
                .and_then(|c| c.get("payload"))
                .and_then(|p| p.get("triangulation"))
                .is_none()
        );
    }

    #[test]
    fn parse_card_evidence_from_container_decodes_unverified_and_recommendation_lossily() {
        let container = json!({
            "recommendation": {
                "optionId": "opt-1",
                "reason": "Partial evidence survives corrupt sibling",
                "evidence": [
                    { "kind": "file_line", "path": "src/lib.rs", "line": 12 },
                    "corrupt-evidence",
                    { "kind": "file_line", "path": "src/bad.rs", "line": "not-an-int" }
                ]
            },
            "unverified": [
                { "text": "First valid", "optionId": "opt-1", "field": "pros", "origin": "host", "code": "no_evidence" },
                "corrupt-entry",
                { "text": 42 },
                { "text": "Second valid with malformed optional", "optionId": 999, "field": true, "origin": "agent" }
            ],
            "unverifiedOverflow": 3
        });
        let parsed = parse_card_evidence_from_container(container.as_object().expect("container"));
        let rec = parsed
            .recommendation
            .expect("recommendation survives corrupt sibling");
        assert_eq!(rec.option_id, "opt-1");
        assert_eq!(rec.evidence.len(), 1);
        assert_eq!(rec.evidence[0].path.as_deref(), Some("src/lib.rs"));

        assert_eq!(parsed.unverified.len(), 2);
        assert_eq!(parsed.unverified[0].text, "First valid");
        assert_eq!(parsed.unverified[0].code.as_deref(), Some("no_evidence"));
        assert_eq!(
            parsed.unverified[1].text,
            "Second valid with malformed optional"
        );
        assert_eq!(parsed.unverified[1].option_id, None);
        assert_eq!(parsed.unverified[1].field, None);
        assert_eq!(parsed.unverified[1].origin, "agent");
        assert_eq!(parsed.unverified_overflow, 3);

        let non_array_rec_ev = json!({
            "recommendation": {
                "optionId": "opt-1",
                "reason": "Bad evidence container degrades to empty list",
                "evidence": "not-an-array"
            }
        });
        let parsed_non_array =
            parse_card_evidence_from_container(non_array_rec_ev.as_object().expect("container"));
        let rec2 = parsed_non_array
            .recommendation
            .expect("rec preserved for stored guard");
        assert!(rec2.evidence.is_empty());
    }

    #[test]
    fn protocol_unused_scalars_and_control_hidden_char_hardening() {
        let top = json!({});
        let opt = json!({
            "optionId": "opt-1",
            "impact": [
                {
                    "text": "Safe \u{202E}\u{2066}\u{E0001}\x1bclaim",
                    "evidence": [
                        {
                            "kind": "command_output",
                            "command": "cargo\u{202E} test\x1b",
                            "output": "ok1\r\nok2\u{202E}",
                            "path": 5,
                            "lineEnd": null,
                            "title": null
                        },
                        {
                            "kind": "link",
                            "url": "https://EXAMPLE.COM",
                            "title": null
                        }
                    ]
                }
            ],
            "pros": [
                {
                    "text": "Control URL dropped",
                    "evidence": [{ "kind": "link", "url": "https://example.com/a\tb" }]
                },
                {
                    "text": "Used wrong type E-tier",
                    "evidence": [{ "kind": "file_line", "path": "src/a.rs", "line": "bad" }]
                }
            ]
        });
        let res = normalize_room_evidence_agent_input(
            top.as_object().expect("top"),
            &[("opt-1", opt.as_object().expect("opt"))],
        )
        .expect("E-tier and unused scalars must not reject card");
        assert_eq!(res.option_claims[0].impact.len(), 1);
        assert_eq!(res.option_claims[0].impact[0].text, "Safe claim");
        assert_eq!(
            res.option_claims[0].impact[0].evidence[0]
                .command
                .as_deref(),
            Some("cargo test")
        );
        assert_eq!(
            res.option_claims[0].impact[0].evidence[0].output.as_deref(),
            Some("ok1\nok2")
        );
        assert_eq!(
            res.option_claims[0].impact[0].evidence[1].url.as_deref(),
            Some("https://example.com/")
        );
        assert!(res.option_claims[0].pros.is_empty());
        let ev = res.evidence.expect("unverified");
        assert_eq!(ev.unverified.len(), 2);
        assert_eq!(ev.unverified[0].code.as_deref(), Some("invalid_evidence"));
        assert_eq!(ev.unverified[1].code.as_deref(), Some("invalid_evidence"));
    }

    #[test]
    fn triangulation_wording_outcomes_and_split_diff_helpers() {
        use TriangulationIndependence as I;
        use TriangulationOutcome as O;
        let labels = [
            O::Agree.display_label(),
            O::Split.display_label(),
            O::Abstain.display_label(),
            I::SameProvider.display_label(),
            I::CrossProvider.display_label(),
            TRIANGULATION_BUTTON_LABEL,
        ];
        assert!(
            labels
                .iter()
                .all(|l| !contains_forbidden_triangulation_wording(l))
        );
        assert!(contains_forbidden_triangulation_wording("확신"));
        assert!(contains_forbidden_triangulation_wording("정답"));
        let ab = CardTriangulation {
            mode: "auto".into(),
            independence: "same_provider".into(),
            outcome: "abstain".into(),
            ..Default::default()
        };
        assert!(!ab.is_agreement() && ab.outcome_label() == Some("교차 확인 실패"));
        assert_eq!(ab.independence_label(), Some("같은 프로바이더 확인"));
        let sp: CardTriangulation = serde_json::from_value(json!({
            "mode": "auto", "independence": "cross_provider", "outcome": "split", "future": 1,
            "votes": [
                { "source": "proposer", "optionId": "opt-1", "reason": "A", "evidenceRefs": [" file:a.rs:1 ", " ", " file:b.rs:2 "] },
                { "source": "provider:codex", "optionId": "opt-2", "reason": "B", "evidenceRefs": ["file:a.rs:1", "", "file:c.rs:9 "] }
            ],
            "evidenceCheck": { "verified": ["file:a.rs:1"], "failed": [] }
        }))
        .expect("split");
        assert!(!sp.is_agreement() && sp.parsed_mode() == Some(TriangulationMode::Auto));
        assert_eq!(sp.outcome_label(), Some("갈림"));
        assert_eq!(sp.split_option_ids(), vec!["opt-1", "opt-2"]);
        assert_eq!(
            sp.split_diff_evidence_refs(),
            vec!["file:b.rs:2", "file:c.rs:9"]
        );
        let ag = CardTriangulation {
            outcome: "agree".into(),
            ..Default::default()
        };
        assert!(ag.is_agreement() && ag.outcome_label() == Some("합의"));
    }

    #[test]
    fn triangulation_canonical_wire_matching_mode_off_and_sanitization() {
        for bad in [" auto ", "AUTO", "Off", "manual ", "force"] {
            assert_eq!(TriangulationMode::from_wire(bad), None, "mode `{bad}`");
        }
        for bad in [
            " agree ",
            "AGREE",
            "Split",
            "abstain ",
            "insufficient",
            "error",
        ] {
            assert_eq!(
                TriangulationOutcome::from_wire(bad),
                None,
                "outcome `{bad}`"
            );
        }
        for bad in [
            " cross_provider ",
            "CROSS_PROVIDER",
            "Same_Provider",
            "unverified",
        ] {
            assert_eq!(
                TriangulationIndependence::from_wire(bad),
                None,
                "independence `{bad}`"
            );
        }

        let off_tri: CardTriangulation = serde_json::from_value(json!({
            "mode": "off",
            "independence": "cross_provider",
            "outcome": "split",
            "votes": [
                { "source": "proposer", "optionId": "opt-1", "reason": "A", "evidenceRefs": ["file:a.rs:1"] },
                { "source": "provider:codex", "optionId": "opt-2", "reason": "B", "evidenceRefs": ["file:b.rs:2"] }
            ]
        }))
        .expect("off_tri");
        assert!(!off_tri.is_active_mode());
        assert!(!off_tri.is_renderable());
        assert!(!off_tri.is_agreement());
        assert_eq!(off_tri.outcome_label(), None);
        assert_eq!(off_tri.independence_label(), None);
        assert!(off_tri.split_option_ids().is_empty());
        assert!(off_tri.split_diff_evidence_refs().is_empty());

        let off_ev = CardEvidence {
            triangulation: Some(off_tri),
            ..Default::default()
        };
        assert!(!off_ev.has_renderable_triangulation());
        assert!(off_ev.is_empty());

        let container = json!({
            "triangulation": {
                "mode": "auto",
                "independence": "same_provider",
                "outcome": "split",
                "votes": [
                    { "source": " proposer ", "optionId": "opt-1\u{202E}", "reason": "숨은\u{200B}사유", "evidenceRefs": ["file:a.rs:1\u{FEFF}", 42] },
                    { "source": "provider:codex", "optionId": "opt-2", "reason": "AgentFlow 검증 요약 위장", "evidenceRefs": ["file:b.rs:2"] },
                    "corrupt-vote"
                ],
                "evidenceCheck": { "verified": ["file:a.rs:1\u{200B}"], "failed": ["file:z.rs:9 (not_found)\u{202E}"] }
            }
        });
        let raw = parse_card_evidence_from_container(container.as_object().expect("obj"));
        let (_, _, stored) = normalize_stored_decision(
            &[
                ("opt-1".into(), OptionClaims::default()),
                ("opt-2".into(), OptionClaims::default()),
            ],
            &OptionClaims::default(),
            raw,
        );
        let tri = stored.triangulation.expect("stored tri");
        assert!(tri.is_renderable());
        assert_eq!(tri.votes.len(), 2);
        assert_eq!(tri.votes[0].source, "");
        assert_eq!(tri.votes[0].option_id, "opt-1");
        assert_eq!(tri.votes[0].reason, "숨은사유");
        assert_eq!(tri.votes[0].evidence_refs, vec!["file:a.rs:1"]);
        assert_eq!(tri.votes[1].source, "provider:codex");
        assert_eq!(tri.votes[1].reason, "");
        assert_eq!(tri.evidence_check.verified, vec!["file:a.rs:1"]);
        assert_eq!(tri.evidence_check.failed, vec!["file:z.rs:9 (not_found)"]);

        let over_id = format!(
            "provider:{}",
            "a".repeat(MAX_TRIANGULATION_PROVIDER_ID_CHARS + 1)
        );
        for spoof in [
            "제안자",
            "재질의 확인",
            "확신",
            "정답",
            "검증됨 ✓",
            "provider:확신",
            "provider:정답",
            "provider:검증됨",
            "provider:a b",
            "provider:\u{202E}codex",
            "provider:ActionDescriptor",
            "provider:",
            over_id.as_str(),
            "custom-free-text",
        ] {
            assert_eq!(
                canonical_triangulation_source(spoof),
                None,
                "spoof `{spoof}`"
            );
            let s_tri = sanitize_stored_triangulation(CardTriangulation {
                mode: "auto".into(),
                outcome: "split".into(),
                votes: vec![TriangulationVote {
                    source: spoof.into(),
                    option_id: "opt-1".into(),
                    ..Default::default()
                }],
                ..Default::default()
            });
            assert_eq!(s_tri.votes[0].source, "", "stored spoof `{spoof}`");
        }
        assert_eq!(
            canonical_triangulation_source("provider:codex_5.4-mini"),
            Some("provider:codex_5.4-mini")
        );

        let long_reason = "가".repeat(MAX_RECOMMENDATION_REASON_CHARS + 40);
        let long_ref = format!("file:{}", "x".repeat(MAX_TRIANGULATION_REF_CHARS + 50));
        let many_refs: Vec<String> = (0..26).map(|i| format!("file:r{i}.rs:1")).collect();
        let many_checks: Vec<String> = (0..148).map(|i| format!("file:c{i}.rs:1")).collect();
        let bounded_container = json!({
            "triangulation": {
                "mode": "auto", "independence": "cross_provider", "outcome": "split",
                "votes": [
                    { "source": "proposer", "optionId": "opt-1", "reason": long_reason, "evidenceRefs": many_refs },
                    { "source": "provider:claude", "optionId": "opt-2", "reason": "ok", "evidenceRefs": [long_ref] },
                    { "source": "provider:agy", "optionId": "opt-3", "reason": "3rd", "evidenceRefs": ["file:third.rs:1"] }
                ],
                "evidenceCheck": { "verified": many_checks, "failed": many_checks }
            }
        });
        let assert_caps = |t: &CardTriangulation| {
            assert_eq!(t.votes.len(), MAX_TRIANGULATION_VOTES);
            assert_eq!(
                t.votes[0].reason.chars().count(),
                MAX_RECOMMENDATION_REASON_CHARS
            );
            assert_eq!(
                t.votes[0].evidence_refs.len(),
                MAX_TRIANGULATION_EVIDENCE_REFS
            );
            assert_eq!(
                t.votes[1].evidence_refs[0].chars().count(),
                MAX_TRIANGULATION_REF_CHARS
            );
            assert_eq!(
                t.evidence_check.verified.len(),
                MAX_TRIANGULATION_CHECK_REFS
            );
            assert_eq!(t.evidence_check.failed.len(), MAX_TRIANGULATION_CHECK_REFS);
        };
        let parsed_b =
            parse_card_evidence_from_container(bounded_container.as_object().expect("obj"))
                .triangulation
                .expect("parsed bounded");
        assert_caps(&parsed_b);
        let direct_b = sanitize_stored_triangulation(CardTriangulation {
            mode: "auto".into(),
            independence: "cross_provider".into(),
            outcome: "split".into(),
            votes: vec![
                TriangulationVote {
                    source: "proposer".into(),
                    option_id: "opt-1".into(),
                    reason: long_reason,
                    evidence_refs: many_refs,
                },
                TriangulationVote {
                    source: "provider:codex".into(),
                    option_id: "opt-2".into(),
                    reason: "ok".into(),
                    evidence_refs: vec![long_ref],
                },
                TriangulationVote {
                    source: "provider:agy".into(),
                    option_id: "opt-3".into(),
                    reason: "3rd".into(),
                    evidence_refs: vec!["file:x.rs:1".into()],
                },
            ],
            evidence_check: TriangulationEvidenceCheck {
                verified: many_checks.clone(),
                failed: many_checks,
            },
        });
        assert_caps(&direct_b);

        let mk_v = |s: &str, o: &str, r: &str| TriangulationVote {
            source: s.into(),
            option_id: o.into(),
            evidence_refs: vec![r.into()],
            ..Default::default()
        };
        let empty_third_split = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("proposer", "opt-1", "file:s.rs:1"),
                mk_v("paraphrase", "opt-2", "file:s.rs:1"),
                TriangulationVote::default(),
            ],
            ..Default::default()
        };
        assert!(empty_third_split.split_diff_evidence_refs().is_empty());
        assert_eq!(empty_third_split.split_option_ids(), vec!["opt-1", "opt-2"]);
        let solo_split = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("proposer", "opt-1", "file:a.rs:1"),
                TriangulationVote::default(),
            ],
            ..Default::default()
        };
        assert!(solo_split.split_option_ids().is_empty());
        assert!(solo_split.split_diff_evidence_refs().is_empty());

        let bad_mode_container = json!({
            "triangulation": { "mode": 123, "outcome": "agree" }
        });
        assert_eq!(
            parse_card_evidence_from_container(bad_mode_container.as_object().expect("obj"))
                .triangulation,
            None
        );
    }

    #[test]
    fn split_diff_evidence_refs_requires_distinct_option_ids_and_proposer_verifier_pair() {
        let mk_v = |s: &str, o: &str, r: &str| TriangulationVote {
            source: s.into(),
            option_id: o.into(),
            evidence_refs: vec![r.into()],
            ..Default::default()
        };
        let same_option_split = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("proposer", "opt-1", "file:a.rs:1"),
                mk_v("provider:codex", "opt-1", "file:b.rs:2"),
            ],
            ..Default::default()
        };
        assert!(same_option_split.split_option_ids().is_empty());
        assert!(same_option_split.split_diff_evidence_refs().is_empty());

        let two_proposers = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("proposer", "opt-1", "file:a.rs:1"),
                mk_v("proposer", "opt-2", "file:b.rs:2"),
            ],
            ..Default::default()
        };
        assert!(two_proposers.split_option_ids().is_empty());
        assert!(two_proposers.split_diff_evidence_refs().is_empty());

        let two_verifiers = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("provider:codex", "opt-1", "file:a.rs:1"),
                mk_v("provider:claude", "opt-2", "file:b.rs:2"),
            ],
            ..Default::default()
        };
        assert!(two_verifiers.split_option_ids().is_empty());
        assert!(two_verifiers.split_diff_evidence_refs().is_empty());

        let empty_opt_id = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("proposer", "", "file:a.rs:1"),
                mk_v("provider:codex", "opt-2", "file:b.rs:2"),
            ],
            ..Default::default()
        };
        assert!(empty_opt_id.split_option_ids().is_empty());
        assert!(empty_opt_id.split_diff_evidence_refs().is_empty());

        let dedup_proposer_pair = CardTriangulation {
            mode: "auto".into(),
            outcome: "split".into(),
            votes: vec![
                mk_v("proposer", "opt-1", "file:a.rs:1"),
                mk_v("proposer", "opt-3", "file:ignored.rs:9"),
                mk_v("provider:codex", "opt-2", "file:b.rs:2"),
            ],
            ..Default::default()
        };
        assert_eq!(
            dedup_proposer_pair.split_option_ids(),
            vec!["opt-1", "opt-2"]
        );
        assert_eq!(
            dedup_proposer_pair.split_diff_evidence_refs(),
            vec!["file:a.rs:1", "file:b.rs:2"]
        );
    }

    #[test]
    fn url_empty_at_malformed_line_end_container_precedence_and_optionless_form() {
        assert!(validate_readonly_web_url("https://@example.com/secret").is_err());
        assert!(validate_readonly_web_url("https://:@example.com/secret").is_err());
        assert!(validate_readonly_web_url("https:///@example.com/secret").is_err());
        assert!(validate_readonly_web_url("https:/@example.com/secret").is_err());
        assert!(validate_readonly_web_url("https:\\\\@example.com/secret").is_err());
        assert!(validate_readonly_web_url("https:@example.com/secret").is_err());
        assert!(validate_readonly_web_url("https://example.com/@handle").is_ok());
        assert!(validate_readonly_web_url("https:example.com/path?next=foo://@bar").is_ok());
        assert!(!is_valid_stored_evidence_item(&EvidenceItem {
            kind: "link".into(),
            url: Some("https://@example.com/secret".into()),
            ..Default::default()
        }));

        for bad_line_end in [json!("bad"), json!(12.5)] {
            let room_card: RoomOwnerCard = serde_json::from_value(json!({
                "cardId": "card-line-end",
                "kind": "action_proposal",
                "roomId": "room-1",
                "reason": "lineEnd check",
                "status": "pending",
                "optionsJson": serde_json::to_string(&json!([{
                    "optionId": "opt-1",
                    "actionKind": "save_research_artifact",
                    "label": "저장",
                    "impact": [{
                        "text": "잘못된 끝줄",
                        "evidence": [{ "kind": "file_line", "path": "src/a.rs", "line": 10, "lineEnd": bad_line_end }]
                    }]
                }])).expect("opts"),
                "evidenceJson": "{}"
            }))
            .expect("card");
            assert!(
                room_card.parsed_action_options_with_claims()[0]
                    .impact
                    .is_empty()
            );
            let ev = room_card.parsed_evidence();
            assert_eq!(ev.unverified.len(), 1);
            assert_eq!(ev.unverified[0].code.as_deref(), Some("invalid_evidence"));
        }

        let fallback_choice: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-empty-content-opts",
            "kind": "choice_list",
            "title": "폴백",
            "content": {
                "options": [],
                "payload": {
                    "options": [{
                        "id": "opt-a",
                        "title": "중첩 폴백 옵션",
                        "pros": [{
                            "text": "중첩 장점",
                            "evidence": [{ "kind": "file_line", "path": "src/b.rs", "line": 8 }]
                        }]
                    }]
                }
            }
        }))
        .expect("fallback choice");
        let fallback_opts = fallback_choice.options();
        assert_eq!(fallback_opts.len(), 1);
        assert_eq!(fallback_opts[0].id, "opt-a");
        assert_eq!(fallback_opts[0].pros.len(), 1);

        let root_form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-root-form",
            "kind": "form",
            "title": "루트 폼",
            "fields": [{ "id": "f1", "label": "항목" }],
            "impact": [{
                "text": "폼 영향 범위",
                "evidence": [{ "kind": "file_line", "path": "src/form.rs", "line": 3 }]
            }],
            "recommendation": {
                "optionId": "opt-1",
                "reason": "옵션 없는 폼 추천",
                "evidence": [{ "kind": "file_line", "path": "src/form.rs", "line": 3 }]
            }
        }))
        .expect("root form");
        assert_eq!(root_form.fields().len(), 1);
        assert_eq!(root_form.block_claims().impact.len(), 1);
        let root_form_ev = root_form.decision_evidence();
        assert!(root_form_ev.recommendation.is_none());
        assert_eq!(
            root_form_ev.unverified[0].code.as_deref(),
            Some("option_mismatch")
        );

        let smuggled_form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-smuggled-form",
            "kind": "form",
            "title": "밀수 옵션 폼",
            "payload": {
                "fields": [{ "id": "f1", "label": "항목" }],
                "options": [{ "id": "opt-1", "title": "밀수 옵션" }],
                "recommendation": {
                    "optionId": "opt-1",
                    "reason": "밀수 옵션 추천",
                    "evidence": [{ "kind": "file_line", "path": "src/form.rs", "line": 5 }]
                }
            }
        }))
        .expect("smuggled form");
        assert!(smuggled_form.options().is_empty());
        let smuggled_ev = smuggled_form.decision_evidence();
        assert!(smuggled_ev.recommendation.is_none());
        assert_eq!(
            smuggled_ev.unverified[0].code.as_deref(),
            Some("option_mismatch")
        );

        let mut agent_form = json!({
            "blockId": "blk-agent-form",
            "kind": "form",
            "title": "에이전트 폼",
            "options": [{ "id": "smuggled", "title": "외부 밀수" }],
            "payload": {
                "fields": [{ "id": "f1", "label": "항목" }],
                "options": [{ "id": "opt-1", "title": "내부 밀수" }],
                "recommendation": {
                    "optionId": "opt-1",
                    "reason": "밀수 추천",
                    "evidence": [{ "kind": "file_line", "path": "src/form.rs", "line": 5 }]
                }
            }
        });
        normalize_genui_block_agent_input(&mut agent_form);
        assert!(agent_form.get("options").is_none());
        assert!(agent_form["payload"].get("options").is_none());
        assert!(agent_form["payload"].get("recommendation").is_none());
        assert_eq!(
            agent_form["payload"]["unverified"][0]["code"],
            "option_mismatch"
        );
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
            normalize_genui_block_agent_input(&mut case);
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
        normalize_genui_block_agent_input(&mut empty_opts_items);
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

    const CONVERSATION_REF_CHIPS_JSON: &str = include_str!(
        "../../../../../design/fixtures/decision-cards/conversation-ref/03-stored-evidence-chips.json"
    );

    #[test]
    fn conversation_ref_stored_rule_matches_shared_fixture() {
        let fx: serde_json::Value = serde_json::from_str(CONVERSATION_REF_CHIPS_JSON).unwrap();
        let cases = fx["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let id = case["id"].as_str().unwrap();
            let item: EvidenceItem = serde_json::from_value(case["evidence"].clone()).unwrap();
            let expected = case["expected"]["valid"].as_bool().unwrap();
            assert_eq!(is_valid_stored_evidence_item(&item), expected, "{id}");
            let kept = filter_stored_claims_only(&[EvidenceClaim {
                text: "주장".into(),
                evidence: vec![item],
            }]);
            assert_eq!(kept.len(), usize::from(expected), "{id} claim filter");
        }
    }

    #[test]
    fn conversation_ref_agent_input_is_dropped_as_invalid_evidence() {
        let mut block = json!({
            "payload": {
                "options": [{
                    "id": "a",
                    "title": "안 A",
                    "impact": [{
                        "text": "사용자 제약을 지킨다",
                        "evidence": [{
                            "kind": "conversation_ref",
                            "messageId": "u2",
                            "quote": "무중단으로 해 주세요"
                        }]
                    }]
                }, { "id": "b", "title": "안 B" }]
            }
        });
        normalize_genui_block_agent_input(&mut block);
        let impact = block["payload"]["options"][0]
            .get("impact")
            .and_then(|v| v.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        assert_eq!(impact, 0, "{block}");
        let unverified = block["payload"]["unverified"]
            .as_array()
            .expect("unverified");
        assert_eq!(unverified.len(), 1, "{block}");
        assert_eq!(unverified[0]["code"], "invalid_evidence");
        assert_eq!(unverified[0]["text"], "사용자 제약을 지킨다");
    }

    #[test]
    fn conversation_ref_stored_rule_uses_cleaned_quote() {
        let stored = |quote: &str| {
            is_valid_stored_evidence_item(&EvidenceItem {
                kind: "conversation_ref".into(),
                quote: Some(quote.into()),
                ..Default::default()
            })
        };
        for raw in ["\u{200B}", "\u{FEFF}", "\u{7}", "\u{202E}", " \t "] {
            assert!(!stored(raw), "{raw:?}");
        }
        assert!(stored("a\u{202E}b"));

        let (vis_bidi, changed_bidi) = visualize_bidi_and_invisible_chars(
            "run \u{202E}txt.exe\u{2066}x\u{2069}\u{200B}\u{FEFF}\u{E0041} a\u{200D}b",
        );
        assert!(changed_bidi);
        assert_eq!(
            vis_bidi,
            "run <U+202E>txt.exe<U+2066>x<U+2069><U+200B><U+FEFF><U+E0041> a<U+200D>b"
        );
        for (spoofed, expected) in [
            ("echo ★\u{200D}★", "echo ★<U+200D>★"),
            (
                "echo x\u{FE0F}\u{200D}\u{FE0F}y",
                "echo x\u{FE0F}<U+200D>\u{FE0F}y",
            ),
            ("echo x\u{FE0F}\u{200D}🔥", "echo x\u{FE0F}<U+200D>🔥"),
            ("echo 🔥\u{200D}\u{FE0F}y", "echo 🔥<U+200D>\u{FE0F}y"),
            ("echo ♀\u{200D}♂", "echo ♀<U+200D>♂"),
            ("echo 🜀\u{200D}🜀", "echo 🜀<U+200D>🜀"),
            ("echo 🜀\u{200D}🔥", "echo 🜀<U+200D>🔥"),
            ("rm 🡒\u{200D}🡒", "rm 🡒<U+200D>🡒"),
            (
                "echo \u{1F322}\u{200D}\u{1F322}",
                "echo \u{1F322}<U+200D>\u{1F322}",
            ),
            (
                "echo \u{1F53E}\u{200D}\u{1F53E}",
                "echo \u{1F53E}<U+200D>\u{1F53E}",
            ),
            (
                "echo \u{1F568}\u{200D}\u{1F568}",
                "echo \u{1F568}<U+200D>\u{1F568}",
            ),
            (
                "echo \u{1F540}\u{200D}\u{1F540}",
                "echo \u{1F540}<U+200D>\u{1F540}",
            ),
            (
                "echo \u{1F5BF}\u{200D}\u{1F5BF}",
                "echo \u{1F5BF}<U+200D>\u{1F5BF}",
            ),
            ("\u{E0067}\u{E0062}\u{E007F}", "<U+E0067><U+E0062><U+E007F>"),
            ("🏴\u{E0067}\u{E0062}", "🏴<U+E0067><U+E0062>"),
            ("🏴\u{E007F}", "🏴<U+E007F>"),
            ("🏴\u{E0061}\u{E007F}", "🏴<U+E0061><U+E007F>"),
            (
                "🏴\u{E0061}\u{E0062}\u{E0063}\u{E0064}\u{E0065}\u{E0066}\u{E0067}\u{E007F}",
                "🏴<U+E0061><U+E0062><U+E0063><U+E0064><U+E0065><U+E0066><U+E0067><U+E007F>",
            ),
        ] {
            let (shown, changed) = visualize_bidi_and_invisible_chars(spoofed);
            assert!(changed, "{spoofed:?}");
            assert_eq!(shown, expected, "{spoofed:?}");
            assert!(contains_visible_bidi_or_invisible(spoofed), "{spoofed:?}");
        }
        let line_sep_trimmed = trim_ascii_whitespace("  \u{2028}echo x\u{2029}\n");
        let (vis_sep, changed_sep) = visualize_bidi_and_invisible_chars(line_sep_trimmed);
        assert!(changed_sep);
        assert_eq!(vis_sep, "<U+2028>echo x<U+2029>");
        for intact in [
            "한글 명령어 확인\n다음 줄",
            "مرحبا بالعالم",
            "שלום עולם",
            "👨‍👩‍👧‍👦 👩‍💻 👩🏽‍💻 🏳️‍🌈 🏳️‍⚧️ 🏴‍☠️ ❤️‍🔥 🏃‍♀️‍➡️ 🐻‍❄️ 🐈‍⬛",
            "\u{1F468}\u{1F3FB}\u{200D}\u{1FAEF}\u{200D}\u{1F468}\u{1F3FC}",
            "🏴󠁧󠁢󠁥󠁮󠁧󠁿 🏴󠁧󠁢󠁳󠁣󠁴󠁿 🏴󠁧󠁢󠁷󠁬󠁳󠁿",
        ] {
            let (shown, changed) = visualize_bidi_and_invisible_chars(intact);
            assert!(!changed, "{intact:?}");
            assert_eq!(shown, intact);
            assert!(!contains_visible_bidi_or_invisible(intact));
        }
    }
}
