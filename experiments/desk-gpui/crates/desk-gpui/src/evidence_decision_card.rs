use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use desk_protocol::decision_evidence::{
    EVIDENCE_OUTPUT_DISPLAY_LINES, MAX_EVIDENCE_LINE, MAX_TRIANGULATION_CHECK_REFS,
    MAX_TRIANGULATION_EVIDENCE_REFS, MAX_TRIANGULATION_VOTES, TRIANGULATION_BUTTON_LABEL,
    TriangulationMode, TriangulationOutcome, canonical_triangulation_source,
    cleaned_conversation_quote, validate_file_line_path, validate_readonly_web_url,
};
use desk_protocol::{
    CardEvidence, EvidenceClaim, EvidenceItem, GenUiOption, OptionClaims, Recommendation,
    RoomActionKind, RoomActionProposalOption, RoomCardEvidenceState, RoomOwnerCard, UnverifiedItem,
};
use gpui::{
    Bounds, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels,
    Stateful, StatefulInteractiveElement, Styled, div, px, rgb, rgba,
};

use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, dashed_unfilled_pill, genui, neutral_chip, radius,
    space, status_pill, type_scale, well_surface,
};

pub type GenUiLayoutProbe = Arc<Mutex<BTreeMap<String, Bounds<Pixels>>>>;

pub const EVIDENCE_PROVENANCE_NOTICE_KO: &str = "에이전트 제시 근거 · 호스트는 형식만 확인";
pub const EVIDENCE_PROVENANCE_NOTICE_HOST_KO: &str =
    "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인";
const MAX_CONVERSATION_QUOTE_CHIP_CHARS: usize = 80;
pub const ROOM_MISSING_EVIDENCE_NOTICE_KO: &str = "근거 미제시";
pub const SECTION_IMPACT_KO: &str = "영향 범위";
pub const SECTION_PROS_KO: &str = "장점";
pub const SECTION_CONS_KO: &str = "단점";
pub const RECOMMENDATION_BADGE_KO: &str = "추천";
pub const UNVERIFIED_HEADING_KO: &str = "[미확인]";
pub const TRIANGULATION_SPLIT_BADGE_KO: &str = "교차 확인 선택";
pub const TRIANGULATION_SOURCE_PROPOSER_KO: &str = "제안자";
pub const TRIANGULATION_SOURCE_PARAPHRASE_KO: &str = "재질의 확인";
pub const TRIANGULATION_SOURCE_FALLBACK_KO: &str = "확인자";
pub const TRIANGULATION_DIFF_CHIP_KO: &str = "차이";
pub const TRIANGULATION_CHECK_VERIFIED_CHIP_KO: &str = "파일";
pub const TRIANGULATION_CHECK_FAILED_CHIP_KO: &str = "불일치";
pub const TRIANGULATION_IN_FLIGHT_KO: &str = "교차 확인 중…";

const MAX_SOURCE_CHIP_OPTION_CHARS: usize = 18;
const MAX_UNKNOWN_KIND_CHIP_CHARS: usize = 24;
const MAX_VOTE_PROVIDER_CHARS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceChipView {
    pub kind_label: String,
    pub primary_line: String,
    pub wrap_primary: bool,
    pub title_line: Option<String>,
    pub output_lines: Vec<String>,
    pub note_line: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedClaimView {
    pub text: String,
    pub evidence: Vec<EvidenceChipView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendationView {
    pub option_label: String,
    pub reason: String,
    pub evidence: Vec<EvidenceChipView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnverifiedRowView {
    pub source_chip: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriangulationRefView {
    pub text: String,
    pub is_diff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriangulationVoteView {
    pub source_label: String,
    pub option_id: String,
    pub option_label: String,
    pub reason: String,
    pub evidence_refs: Vec<TriangulationRefView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriangulationView {
    pub outcome: TriangulationOutcome,
    pub outcome_label: String,
    pub independence_label: Option<String>,
    pub votes: Vec<TriangulationVoteView>,
    pub split_option_ids: Vec<String>,
    pub verified_refs: Vec<String>,
    pub failed_refs: Vec<String>,
    pub evidence_check_summary: Option<String>,
}

#[derive(Clone, Copy)]
pub struct GenUiDecisionEvidenceRef<'a> {
    pub evidence: &'a CardEvidence,
    pub block_claims: &'a OptionClaims,
}

pub struct RoomDecisionEvidenceContext {
    pub state: RoomCardEvidenceState,
    pub labels: HashMap<String, String>,
    pub evidence: CardEvidence,
    pub option_claims: BTreeMap<String, OptionClaims>,
}

fn has_valid_evidence_object(card: &RoomOwnerCard) -> bool {
    match card.evidence_json.as_ref() {
        Some(serde_json::Value::Object(_)) => true,
        Some(serde_json::Value::String(raw)) => serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .is_some_and(|v| v.is_object()),
        _ => false,
    }
}

impl RoomDecisionEvidenceContext {
    pub fn from_card(
        card: &RoomOwnerCard,
        options: &[(RoomActionKind, RoomActionProposalOption)],
    ) -> Self {
        let raw_state = card.evidence_state();
        let mut state = if raw_state == RoomCardEvidenceState::MissingEvidence
            && !has_valid_evidence_object(card)
        {
            RoomCardEvidenceState::Legacy
        } else {
            raw_state
        };
        let mut labels = HashMap::new();
        let mut option_claims = BTreeMap::new();
        let evidence = if state == RoomCardEvidenceState::Present {
            for (kind, opt) in options {
                let key = sanitize_single_line_text(&opt.option_id);
                if !key.is_empty() {
                    labels
                        .entry(key)
                        .or_insert_with(|| kind.display_label().to_string());
                }
            }
            for (raw_id, claims) in card.parsed_option_claims() {
                let key = sanitize_single_line_text(&raw_id);
                if !key.is_empty() {
                    option_claims.entry(key).or_insert(claims);
                }
            }
            card.parsed_evidence()
        } else {
            CardEvidence::default()
        };
        if state == RoomCardEvidenceState::Present {
            let has_claims = option_claims.iter().any(|(key, claims)| {
                labels.contains_key(key) && claims_have_renderable_items(claims)
            });
            let has_rec = valid_recommended_option_id(&evidence, &labels).is_some();
            let has_unverified = evidence
                .unverified
                .iter()
                .any(|item| format_unverified_row(item, &labels).is_some())
                || evidence.unverified_overflow > 0
                || evidence.grounding_skipped > 0;
            let has_tri = build_triangulation_view(&evidence, &labels).is_some();
            if !has_claims && !has_rec && !has_unverified && !has_tri {
                state = if has_valid_evidence_object(card) {
                    RoomCardEvidenceState::MissingEvidence
                } else {
                    RoomCardEvidenceState::Legacy
                };
            }
        }
        Self {
            state,
            labels,
            evidence,
            option_claims,
        }
    }

    pub fn recommended_option_id(&self) -> Option<String> {
        valid_recommended_option_id(&self.evidence, &self.labels)
    }

    pub fn split_option_ids(&self) -> HashSet<String> {
        valid_split_option_ids(&self.evidence, &self.labels)
    }

    pub fn can_trigger_manual_triangulation(&self) -> bool {
        can_trigger_manual_triangulation(&self.evidence, &self.labels)
    }
}

fn is_hidden(ch: char) -> bool {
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

fn clean_chars(raw: &str, nl_space: bool) -> String {
    raw.chars()
        .map(|c| {
            if c == '\t' || (nl_space && matches!(c, '\n' | '\r')) {
                ' '
            } else {
                c
            }
        })
        .filter(|&c| !c.is_control() && !is_hidden(c))
        .collect()
}

pub fn sanitize_single_line_text(raw: &str) -> String {
    clean_chars(raw, true).trim().to_string()
}

pub fn format_command_output_lines(raw: &str) -> Vec<String> {
    let norm = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = norm
        .split('\n')
        .map(|l| clean_chars(l, false).trim_end().to_string())
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    if lines.len() > EVIDENCE_OUTPUT_DISPLAY_LINES {
        lines.truncate(EVIDENCE_OUTPUT_DISPLAY_LINES);
        if let Some(last) = lines.last_mut()
            && !last.ends_with('…')
        {
            last.push('…');
        }
    }
    lines
}

fn trunc(raw: &str, max: usize) -> String {
    if raw.chars().count() <= max {
        return raw.to_string();
    }
    format!(
        "{}…",
        raw.chars().take(max.saturating_sub(1)).collect::<String>()
    )
}

fn opt_clean(v: Option<&String>) -> Option<String> {
    v.map(|s| sanitize_single_line_text(s))
        .filter(|s| !s.is_empty())
}

fn label_for(labels: &HashMap<String, String>, id: String) -> String {
    opt_clean(labels.get(&id)).unwrap_or(id)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BlockProvenance {
    HostStored,
    #[default]
    ClientParsed,
}

pub fn evidence_provenance_notice_ko(provenance: BlockProvenance) -> &'static str {
    match provenance {
        BlockProvenance::HostStored => EVIDENCE_PROVENANCE_NOTICE_HOST_KO,
        BlockProvenance::ClientParsed => EVIDENCE_PROVENANCE_NOTICE_KO,
    }
}

pub fn evidence_notice_probe_key(block_id: &str, provenance: BlockProvenance) -> String {
    format!(
        "genui-evidence-notice:{block_id}:{}",
        evidence_provenance_notice_ko(provenance)
    )
}

pub struct EvidenceNotice {
    pub provenance: BlockProvenance,
    pub probe: Option<(GenUiLayoutProbe, String)>,
}

impl EvidenceNotice {
    pub fn new(provenance: BlockProvenance) -> Self {
        Self {
            provenance,
            probe: None,
        }
    }

    pub fn probed(
        provenance: BlockProvenance,
        probe: Option<GenUiLayoutProbe>,
        block_id: &str,
    ) -> Self {
        Self {
            provenance,
            probe: probe.map(|p| (p, block_id.to_string())),
        }
    }
}

pub fn is_safe_evidence_link_url(raw: &str) -> bool {
    validate_readonly_web_url(raw).is_ok()
}

pub fn format_evidence_item(item: &EvidenceItem) -> Option<EvidenceChipView> {
    let mut c = EvidenceChipView {
        kind_label: String::new(),
        primary_line: String::new(),
        wrap_primary: false,
        title_line: None,
        output_lines: Vec::new(),
        note_line: opt_clean(item.note.as_ref()),
    };
    match item.kind.as_str() {
        "file_line" => {
            let p = item.path.as_deref().and_then(validate_file_line_path)?;
            let l = item.line.filter(|n| (1..=MAX_EVIDENCE_LINE).contains(n))?;
            c.kind_label = "파일".into();
            c.primary_line = match item.line_end {
                Some(e) if e > l && e <= MAX_EVIDENCE_LINE => format!("{p}:{l}-{e}"),
                Some(e) if e == l => format!("{p}:{l}"),
                Some(_) => return None,
                None => format!("{p}:{l}"),
            };
        }
        "command_output" => {
            let cmd = opt_clean(item.command.as_ref())?;
            let out = item
                .output
                .as_deref()
                .map(format_command_output_lines)
                .filter(|v| !v.is_empty())?;
            c.kind_label = "명령".into();
            c.primary_line = format!("$ {cmd}");
            c.output_lines = out;
        }
        "measured_value" => {
            let (m, v) = (
                opt_clean(item.metric.as_ref())?,
                opt_clean(item.value.as_ref())?,
            );
            c.kind_label = "실측".into();
            c.primary_line = format!("{m} = {v}");
        }
        "conversation_ref" => {
            let quote = item
                .quote
                .as_deref()
                .map(cleaned_conversation_quote)
                .filter(|q| !q.is_empty())?;
            c.kind_label = "대화".into();
            c.wrap_primary = true;
            c.primary_line = format!("“{}”", trunc(&quote, MAX_CONVERSATION_QUOTE_CHIP_CHARS));
        }
        "link" => {
            let u = item
                .url
                .as_deref()
                .filter(|s| is_safe_evidence_link_url(s))?;
            c.kind_label = "링크".into();
            c.primary_line = sanitize_single_line_text(u);
            c.title_line = opt_clean(item.title.as_ref());
        }
        raw => {
            let k = sanitize_single_line_text(raw);
            if k.is_empty() {
                return None;
            }
            c.kind_label = trunc(&k, MAX_UNKNOWN_KIND_CHIP_CHARS);
        }
    }
    Some(c)
}

pub fn format_claims(claims: &[EvidenceClaim]) -> Vec<FormattedClaimView> {
    claims
        .iter()
        .filter_map(|c| {
            let text = sanitize_single_line_text(&c.text);
            let evidence: Vec<_> = c.evidence.iter().filter_map(format_evidence_item).collect();
            (!text.is_empty() && !evidence.is_empty())
                .then_some(FormattedClaimView { text, evidence })
        })
        .collect()
}

pub fn build_recommendation_view(
    rec: &Recommendation,
    labels: &HashMap<String, String>,
) -> Option<RecommendationView> {
    let id = sanitize_single_line_text(&rec.option_id);
    let reason = sanitize_single_line_text(&rec.reason);
    let evidence: Vec<_> = rec
        .evidence
        .iter()
        .filter_map(format_evidence_item)
        .collect();
    if id.is_empty() || reason.is_empty() || evidence.is_empty() || !labels.contains_key(&id) {
        return None;
    }
    Some(RecommendationView {
        option_label: label_for(labels, id),
        reason,
        evidence,
    })
}

pub fn valid_recommended_option_id(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
) -> Option<String> {
    evidence.recommendation.as_ref().and_then(|r| {
        build_recommendation_view(r, labels)?;
        Some(sanitize_single_line_text(&r.option_id))
    })
}

pub fn format_unverified_row(
    item: &UnverifiedItem,
    labels: &HashMap<String, String>,
) -> Option<UnverifiedRowView> {
    let base = sanitize_single_line_text(&item.text);
    if base.is_empty() {
        return None;
    }
    let opt = opt_clean(item.option_id.as_ref())
        .map(|id| trunc(&label_for(labels, id), MAX_SOURCE_CHIP_OPTION_CHARS));
    let fld = match item.field.as_deref() {
        Some("impact") => Some(SECTION_IMPACT_KO),
        Some("pros") => Some(SECTION_PROS_KO),
        Some("cons") => Some(SECTION_CONS_KO),
        Some("recommendation") => Some(RECOMMENDATION_BADGE_KO),
        _ => None,
    };
    let source_chip = match (opt, fld) {
        (Some(o), Some(f)) => Some(format!("{o} · {f}")),
        (Some(o), None) => Some(o),
        (None, Some(f)) => Some(f.into()),
        (None, None) => None,
    };
    let text = match item.code.as_deref() {
        Some("invalid_evidence") => format!("{base} (근거 형식 오류)"),
        Some("option_mismatch") => format!("{base} (추천 대상 옵션 없음)"),
        Some("evidence_rejected") => format!("{base} (근거 구조 오류로 전체 제외)"),
        Some("file_not_found") => format!("{base} (파일 없음)"),
        Some("line_out_of_range") => format!("{base} (줄 범위 밖)"),
        Some("quote_not_found") => format!("{base} (대화에 없음)"),
        _ => base,
    };
    Some(UnverifiedRowView { source_chip, text })
}

pub fn format_unverified_overflow(overflow: u32) -> Option<String> {
    (overflow > 0).then(|| format!("외 {overflow}건"))
}

pub fn format_grounding_skipped(skipped: u32) -> Option<String> {
    (skipped > 0).then(|| format!("검사 생략 {skipped}건"))
}

pub fn format_triangulation_source_label(raw: &str) -> String {
    match canonical_triangulation_source(raw) {
        Some("proposer") => TRIANGULATION_SOURCE_PROPOSER_KO.into(),
        Some("paraphrase") => TRIANGULATION_SOURCE_PARAPHRASE_KO.into(),
        Some(valid) => match valid.strip_prefix("provider:") {
            Some(id) => format!("{} 확인", trunc(id, MAX_VOTE_PROVIDER_CHARS)),
            None => TRIANGULATION_SOURCE_FALLBACK_KO.into(),
        },
        None => TRIANGULATION_SOURCE_FALLBACK_KO.into(),
    }
}

pub fn format_evidence_check_summary(verified: usize, failed: usize) -> Option<String> {
    match (verified, failed) {
        (0, 0) => None,
        (v, 0) => Some(format!("파일 확인 {v}건")),
        (0, f) => Some(format!("파일 불일치 {f}건")),
        (v, f) => Some(format!("파일 확인 {v}건 · 파일 불일치 {f}건")),
    }
}

pub const VOTE_REF_PURGED_CONVERSATION_KO: &str = "삭제된 인용";
pub const VOTE_REF_CONVERSATION_KO: &str = "대화 인용";

pub fn format_vote_ref(raw: &str) -> String {
    let clean = sanitize_single_line_text(raw);
    if clean == "conv:purged" {
        VOTE_REF_PURGED_CONVERSATION_KO.to_string()
    } else if clean.starts_with("conv:") {
        VOTE_REF_CONVERSATION_KO.to_string()
    } else {
        clean
    }
}

pub fn dedup_vote_refs(items: &[String], max_items: usize) -> Vec<String> {
    dedup_refs_with(items, max_items, format_vote_ref)
}

fn dedup_clean_refs(items: &[String], max_items: usize) -> Vec<String> {
    dedup_refs_with(items, max_items, sanitize_single_line_text)
}

fn dedup_refs_with(items: &[String], max_items: usize, display: fn(&str) -> String) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in items {
        if out.len() >= max_items {
            break;
        }
        let clean = display(raw);
        if !clean.is_empty() && seen.insert(clean.clone()) {
            out.push(clean);
        }
    }
    out
}

pub fn build_triangulation_view(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
) -> Option<TriangulationView> {
    if labels.is_empty() {
        return None;
    }
    let tri = evidence.triangulation.as_ref()?;
    if !tri.is_renderable() {
        return None;
    }
    let outcome = tri.parsed_outcome()?;
    let has_proposer_rec = valid_recommended_option_id(evidence, labels).is_some();

    let mut filtered = Vec::with_capacity(MAX_TRIANGULATION_VOTES);
    let mut has_proposer_vote = false;
    let mut has_verifier_vote = false;
    for vote in &tri.votes {
        if filtered.len() >= MAX_TRIANGULATION_VOTES {
            break;
        }
        let opt_id = sanitize_single_line_text(&vote.option_id);
        if opt_id.is_empty() || !labels.contains_key(&opt_id) {
            continue;
        }
        if vote.source == "proposer" {
            if has_proposer_vote {
                continue;
            }
            has_proposer_vote = true;
        } else {
            if has_verifier_vote {
                continue;
            }
            has_verifier_vote = true;
        }
        let reason = sanitize_single_line_text(&vote.reason);
        let refs = dedup_vote_refs(&vote.evidence_refs, MAX_TRIANGULATION_EVIDENCE_REFS);
        filtered.push((vote, opt_id, reason, refs));
    }

    if !has_proposer_rec && !has_proposer_vote {
        return None;
    }
    match outcome {
        TriangulationOutcome::Agree => {
            if filtered.len() != MAX_TRIANGULATION_VOTES || filtered[0].1 != filtered[1].1 {
                return None;
            }
        }
        TriangulationOutcome::Split => {
            if filtered.len() != MAX_TRIANGULATION_VOTES || filtered[0].1 == filtered[1].1 {
                return None;
            }
        }
        TriangulationOutcome::Abstain => {}
    }

    let ref_sets: Vec<HashSet<&str>> = filtered
        .iter()
        .map(|(_, _, _, list)| list.iter().map(String::as_str).collect())
        .collect();
    let diff_refs: HashSet<String> =
        if outcome == TriangulationOutcome::Split && ref_sets.len() == MAX_TRIANGULATION_VOTES {
            filtered
                .iter()
                .flat_map(|(_, _, _, list)| list.iter())
                .filter(|r| ref_sets.iter().any(|s| !s.contains(r.as_str())))
                .cloned()
                .collect()
        } else {
            HashSet::new()
        };

    let mut votes = Vec::with_capacity(filtered.len());
    let mut split_option_ids = Vec::new();
    for (vote, opt_id, reason, refs) in filtered {
        let option_label = label_for(labels, opt_id.clone());
        if outcome == TriangulationOutcome::Split && !split_option_ids.contains(&opt_id) {
            split_option_ids.push(opt_id.clone());
        }
        let evidence_refs = refs
            .into_iter()
            .map(|text| {
                let is_diff = outcome == TriangulationOutcome::Split && diff_refs.contains(&text);
                TriangulationRefView { text, is_diff }
            })
            .collect();
        votes.push(TriangulationVoteView {
            source_label: format_triangulation_source_label(&vote.source),
            option_id: opt_id,
            option_label,
            reason,
            evidence_refs,
        });
    }

    let verified_refs =
        dedup_clean_refs(&tri.evidence_check.verified, MAX_TRIANGULATION_CHECK_REFS);
    let failed_refs = dedup_clean_refs(&tri.evidence_check.failed, MAX_TRIANGULATION_CHECK_REFS);
    let evidence_check_summary =
        format_evidence_check_summary(verified_refs.len(), failed_refs.len());

    Some(TriangulationView {
        outcome,
        outcome_label: outcome.display_label().into(),
        independence_label: tri.independence_label().map(str::to_string),
        votes,
        split_option_ids,
        verified_refs,
        failed_refs,
        evidence_check_summary,
    })
}

pub fn valid_split_option_ids(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
) -> HashSet<String> {
    build_triangulation_view(evidence, labels)
        .map(|v| v.split_option_ids.into_iter().collect())
        .unwrap_or_default()
}

pub fn can_trigger_manual_triangulation(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
) -> bool {
    if labels.is_empty() || valid_recommended_option_id(evidence, labels).is_none() {
        return false;
    }
    match &evidence.triangulation {
        None => true,
        Some(tri) => {
            if tri.parsed_mode() == Some(TriangulationMode::Off) {
                return false;
            }
            match build_triangulation_view(evidence, labels) {
                None => true,
                Some(view) => view.outcome == TriangulationOutcome::Abstain,
            }
        }
    }
}

pub fn build_genui_option_labels(options: &[GenUiOption]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for o in options {
        let key = sanitize_single_line_text(&o.id);
        if !key.is_empty() {
            map.entry(key).or_insert_with(|| o.title.clone());
        }
    }
    map
}

fn claims_have_renderable_items(claims: &OptionClaims) -> bool {
    !format_claims(&claims.impact).is_empty()
        || !format_claims(&claims.pros).is_empty()
        || !format_claims(&claims.cons).is_empty()
}

pub fn genui_choice_has_evidence(
    options: &[GenUiOption],
    ev: GenUiDecisionEvidenceRef<'_>,
) -> bool {
    let labels = build_genui_option_labels(options);
    valid_recommended_option_id(ev.evidence, &labels).is_some()
        || ev
            .evidence
            .unverified
            .iter()
            .any(|item| format_unverified_row(item, &labels).is_some())
        || ev.evidence.unverified_overflow > 0
        || build_triangulation_view(ev.evidence, &labels).is_some()
        || claims_have_renderable_items(ev.block_claims)
        || options.iter().any(|o| {
            !format_claims(&o.impact).is_empty()
                || !format_claims(&o.pros).is_empty()
                || !format_claims(&o.cons).is_empty()
        })
}

pub fn genui_form_has_evidence(ev: GenUiDecisionEvidenceRef<'_>) -> bool {
    !ev.block_claims.is_empty()
        || !ev.evidence.unverified.is_empty()
        || ev.evidence.unverified_overflow > 0
}

#[derive(Clone, Copy)]
enum Tone {
    Ui,
    Xs2,
    Xs3,
    Mono,
}

fn col(g: f32) -> Div {
    div().w_full().flex().flex_col().gap(px(g))
}

fn wrap_row(g: f32) -> Div {
    div().w_full().flex().flex_wrap().gap(px(g))
}

fn well_sm(p: &ThemePalette) -> Div {
    well_surface(p)
        .w_full()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
}

fn clamp1(el: Div) -> Div {
    el.overflow_hidden().line_clamp(1).text_ellipsis()
}

fn tbox(s: String, tone: Tone, c: u32) -> Div {
    let (fam, sz, lh) = match tone {
        Tone::Ui => (type_scale::FONT_SANS, type_scale::UI, type_scale::LH_UI),
        Tone::Xs2 => (type_scale::FONT_SANS, type_scale::XS2, type_scale::LH_XS2),
        Tone::Xs3 => (type_scale::FONT_SANS, type_scale::XS3, type_scale::LH_XS3),
        Tone::Mono => (MONO_FONT_FAMILY, type_scale::XS2, type_scale::LH_XS2),
    };
    div()
        .font_family(fam)
        .text_size(px(sz))
        .line_height(px(lh))
        .text_color(rgb(c))
        .child(s)
}

fn flex_ui(s: String, c: u32) -> Div {
    tbox(s, Tone::Ui, c)
        .flex_1()
        .min_w(px(space::S9U))
        .max_w_full()
}

fn mono(s: String, c: u32) -> Div {
    clamp1(tbox(s, Tone::Mono, c).w_full())
}

fn flex_mono(s: String, c: u32) -> Div {
    div()
        .flex_1()
        .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
        .max_w_full()
        .overflow_hidden()
        .child(mono(s, c))
}

pub fn render_recommendation_badge(p: &ThemePalette) -> Div {
    tbox(RECOMMENDATION_BADGE_KO.into(), Tone::Xs2, p.fg)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S1_5U))
        .py(px(space::S0_5U))
        .rounded(px(radius::PILL))
        .bg(p.tint_bg(p.ember))
        .border_1()
        .border_color(p.tint_border(p.ember))
        .font_weight(FontWeight::SEMIBOLD)
}

pub fn render_split_choice_badge(p: &ThemePalette) -> Div {
    status_pill(p, "⇄", TRIANGULATION_SPLIT_BADGE_KO, StatusTone::Needs)
}

pub fn render_option_decision_badges(
    is_recommended: bool,
    is_split_choice: bool,
    p: &ThemePalette,
) -> Div {
    let mut row = div()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1U));
    if is_recommended {
        row = row.child(render_recommendation_badge(p));
    }
    if is_split_choice {
        row = row.child(render_split_choice_badge(p));
    }
    row
}

fn render_triangulation_ref_row(r: &TriangulationRefView, p: &ThemePalette) -> Div {
    if r.is_diff {
        wrap_row(space::S1_5U)
            .items_center()
            .child(status_pill(
                p,
                "!",
                TRIANGULATION_DIFF_CHIP_KO,
                StatusTone::Needs,
            ))
            .child(flex_mono(r.text.clone(), p.fg))
    } else {
        mono(r.text.clone(), p.fg3)
    }
}

pub fn render_triangulation_block(tri: &TriangulationView, p: &ThemePalette) -> Div {
    let (outcome_pill, border_color) = match tri.outcome {
        TriangulationOutcome::Agree => (
            status_pill(p, "⇄", tri.outcome_label.clone(), StatusTone::Human),
            p.tint_border(p.human),
        ),
        TriangulationOutcome::Split => (
            status_pill(p, "!", tri.outcome_label.clone(), StatusTone::Needs),
            p.tint_border(p.needs),
        ),
        TriangulationOutcome::Abstain => (
            dashed_unfilled_pill(p, "!", tri.outcome_label.clone()),
            rgba(p.line2),
        ),
    };
    let mut head = wrap_row(space::S1_5U).items_center().child(outcome_pill);
    if let Some(ind) = &tri.independence_label {
        head = head.child(neutral_chip(p, ind.clone()));
    }
    let mut block = col(space::S2U)
        .p(px(space::S2_5U))
        .mb(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(rgb(p.s2))
        .border_1()
        .border_color(border_color)
        .child(head);
    if !tri.votes.is_empty() {
        let is_split = tri.outcome == TriangulationOutcome::Split;
        let votes_col = col(space::S1_5U).children(tri.votes.iter().map(|v| {
            let mut row_head = wrap_row(space::S1_5U)
                .items_center()
                .child(neutral_chip(p, v.source_label.clone()));
            if !v.option_label.is_empty() {
                row_head = row_head
                    .child(flex_ui(v.option_label.clone(), p.fg).font_weight(FontWeight::SEMIBOLD));
            }
            let mut body = col(space::S1U).child(row_head);
            if !v.reason.is_empty() {
                body = body.child(tbox(v.reason.clone(), Tone::Ui, p.fg2).w_full());
            }
            if !v.evidence_refs.is_empty() {
                let refs = col(space::S1U).children(
                    v.evidence_refs
                        .iter()
                        .map(|r| render_triangulation_ref_row(r, p)),
                );
                body = body.child(refs);
            }
            let well = well_sm(p).child(body);
            if is_split {
                well.border_color(p.tint_border(p.needs))
            } else {
                well
            }
        }));
        block = block.child(votes_col);
    }
    if let Some(summary) = &tri.evidence_check_summary {
        let mut chk_col = col(space::S1U).child(
            tbox(summary.clone(), Tone::Xs2, p.fg3)
                .w_full()
                .font_weight(FontWeight::SEMIBOLD),
        );
        for r in &tri.verified_refs {
            chk_col = chk_col.child(
                wrap_row(space::S1_5U)
                    .items_center()
                    .child(neutral_chip(p, TRIANGULATION_CHECK_VERIFIED_CHIP_KO))
                    .child(flex_mono(r.clone(), p.fg2)),
            );
        }
        for r in &tri.failed_refs {
            chk_col = chk_col.child(
                wrap_row(space::S1_5U)
                    .items_center()
                    .child(status_pill(
                        p,
                        "!",
                        TRIANGULATION_CHECK_FAILED_CHIP_KO,
                        StatusTone::Failed,
                    ))
                    .child(flex_mono(r.clone(), p.fg2)),
            );
        }
        block = block.child(chk_col);
    }
    block
}

pub fn render_triangulation_section(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
    p: &ThemePalette,
) -> Option<Div> {
    build_triangulation_view(evidence, labels).map(|v| render_triangulation_block(&v, p))
}

pub fn render_triangulation_action_button(
    id: impl Into<ElementId>,
    enabled: bool,
    p: &ThemePalette,
) -> Stateful<Div> {
    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::S1U))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .child(TRIANGULATION_BUTTON_LABEL);
    if enabled {
        btn = btn
            .bg(rgb(p.s2))
            .hover(|s| s.bg(rgb(p.s3)))
            .border_color(rgba(p.line2))
            .text_color(rgb(p.fg2))
            .cursor_pointer();
    } else {
        btn = btn
            .bg(rgb(p.sunk))
            .border_color(rgba(p.line))
            .text_color(rgb(p.fg4));
    }
    btn
}

pub fn render_triangulation_action_row(
    id: impl Into<ElementId>,
    enabled: bool,
    triangulating: bool,
    p: &ThemePalette,
    on_trigger: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Div {
    let control = if triangulating {
        status_pill(p, "●", TRIANGULATION_IN_FLIGHT_KO, StatusTone::Running).into_any_element()
    } else {
        let can_fire = enabled && on_trigger.is_some();
        let mut btn = render_triangulation_action_button(id, can_fire, p);
        if can_fire && let Some(cb) = on_trigger {
            btn = btn.on_click(move |_, _, _| cb());
        }
        btn.into_any_element()
    };
    wrap_row(space::S1_5U)
        .mt(px(space::S2U))
        .items_center()
        .child(control)
}

fn render_evidence_chip(chip: &EvidenceChipView, p: &ThemePalette, indented: bool) -> Div {
    let mut surf = well_sm(p)
        .flex()
        .flex_wrap()
        .items_start()
        .gap(px(space::S1_5U))
        .child(neutral_chip(p, chip.kind_label.clone()));
    let has_body = chip.title_line.is_some()
        || !chip.primary_line.is_empty()
        || !chip.output_lines.is_empty()
        || chip.note_line.is_some();
    if has_body {
        let mut body = div()
            .flex_1()
            .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
            .max_w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U));
        if let Some(t) = &chip.title_line {
            body = body.child(clamp1(tbox(t.clone(), Tone::Xs2, p.fg3).w_full()));
        }
        if !chip.primary_line.is_empty() {
            body = body.child(if chip.wrap_primary {
                tbox(chip.primary_line.clone(), Tone::Xs2, p.fg2)
                    .w_full()
                    .overflow_hidden()
                    .line_clamp(2)
                    .text_ellipsis()
            } else {
                mono(chip.primary_line.clone(), p.fg2)
            });
        }
        if !chip.output_lines.is_empty() {
            let out = div()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(chip.output_lines.iter().map(|l| mono(l.clone(), p.fg2)));
            body = body.child(out);
        }
        if let Some(n) = &chip.note_line {
            body = body.child(tbox(n.clone(), Tone::Xs2, p.fg3).w_full());
        }
        surf = surf.child(body);
    }
    if indented {
        div().w_full().pl(px(space::S3U)).child(surf)
    } else {
        surf
    }
}

fn render_recommendation_block(rec: &RecommendationView, p: &ThemePalette) -> Div {
    let title = clamp1(flex_ui(rec.option_label.clone(), p.fg)).font_weight(FontWeight::SEMIBOLD);
    let head = wrap_row(space::S1_5U)
        .items_center()
        .child(render_recommendation_badge(p))
        .child(title);
    let mut block = col(space::S1_5U)
        .p(px(space::S2_5U))
        .mb(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(p.tint_bg(p.ember))
        .border_1()
        .border_color(p.tint_border(p.ember))
        .child(head)
        .child(tbox(rec.reason.clone(), Tone::Ui, p.fg).w_full());
    if let Some(ev) = render_recommendation_chip_views(&rec.evidence, p) {
        block = block.child(ev);
    }
    block
}

pub fn render_recommendation_chip_views(
    chips: &[EvidenceChipView],
    p: &ThemePalette,
) -> Option<Div> {
    (!chips.is_empty())
        .then(|| col(space::S1U).children(chips.iter().map(|c| render_evidence_chip(c, p, false))))
}

pub fn recommendation_evidence_chips(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
) -> Vec<EvidenceChipView> {
    evidence
        .recommendation
        .as_ref()
        .and_then(|r| build_recommendation_view(r, labels))
        .map(|rec| rec.evidence)
        .unwrap_or_default()
}

pub fn render_room_evidence_header(
    state: RoomCardEvidenceState,
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
    p: &ThemePalette,
) -> Option<Div> {
    match state {
        RoomCardEvidenceState::Legacy => None,
        RoomCardEvidenceState::MissingEvidence => Some(well_sm(p).child(clamp1(
            tbox(ROOM_MISSING_EVIDENCE_NOTICE_KO.into(), Tone::Xs2, p.fg3).w_full(),
        ))),
        RoomCardEvidenceState::Present => render_genui_evidence_header(
            evidence,
            true,
            EvidenceNotice::new(BlockProvenance::HostStored),
            labels,
            p,
        ),
    }
}

pub fn render_genui_evidence_header(
    evidence: &CardEvidence,
    has_evidence: bool,
    notice: EvidenceNotice,
    labels: &HashMap<String, String>,
    p: &ThemePalette,
) -> Option<Div> {
    render_evidence_header(evidence, has_evidence, true, notice, labels, p)
}

pub fn render_evidence_header(
    evidence: &CardEvidence,
    has_evidence: bool,
    include_recommendation: bool,
    notice_spec: EvidenceNotice,
    labels: &HashMap<String, String>,
    p: &ThemePalette,
) -> Option<Div> {
    if !has_evidence {
        return None;
    }
    let EvidenceNotice { provenance, probe } = notice_spec;
    let notice = tbox(
        evidence_provenance_notice_ko(provenance).into(),
        Tone::Xs3,
        p.fg3,
    )
    .w_full()
    .mb(px(space::S1U));
    let mut header = div().w_full().flex().flex_col().child(notice);
    if let Some((probe, block_id)) = probe {
        let key = evidence_notice_probe_key(&block_id, provenance);
        header = header.on_children_prepainted(move |children, _, _| {
            if let Some(bounds) = children.first().copied()
                && let Ok(mut map) = probe.lock()
            {
                map.insert(key.clone(), bounds);
            }
        });
    }
    if include_recommendation
        && let Some(rec) = evidence
            .recommendation
            .as_ref()
            .and_then(|r| build_recommendation_view(r, labels))
    {
        header = header.child(render_recommendation_block(&rec, p));
    }
    if let Some(tri_el) = render_triangulation_section(evidence, labels, p) {
        header = header.child(tri_el);
    }
    Some(header)
}

pub fn render_option_claims_section(claims: &OptionClaims, p: &ThemePalette) -> Option<Div> {
    let groups = [
        (SECTION_IMPACT_KO, "◇", p.fg3, format_claims(&claims.impact)),
        (
            SECTION_PROS_KO,
            "+",
            p.diff_add,
            format_claims(&claims.pros),
        ),
        (
            SECTION_CONS_KO,
            "−",
            p.diff_del,
            format_claims(&claims.cons),
        ),
    ];
    if groups.iter().all(|(_, _, _, list)| list.is_empty()) {
        return None;
    }
    let mut box_el = col(space::S1_5U).mt(px(space::S2U));
    for (label, glyph, color, list) in &groups {
        if list.is_empty() {
            continue;
        }
        let heading = tbox((*label).into(), Tone::Xs2, p.fg3)
            .w_full()
            .font_weight(FontWeight::SEMIBOLD);
        let sec = col(space::S1U)
            .child(heading)
            .children(list.iter().map(|c| {
                let g = tbox((*glyph).into(), Tone::Ui, *color)
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD);
                let row = div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(space::S1_5U))
                    .child(g)
                    .child(flex_ui(c.text.clone(), p.fg2));
                col(space::S1U).child(row).children(
                    c.evidence
                        .iter()
                        .map(|ch| render_evidence_chip(ch, p, true)),
                )
            }));
        box_el = box_el.child(sec);
    }
    Some(box_el)
}

pub fn render_unverified_section_with_heading(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
    p: &ThemePalette,
    heading: &str,
    grounding_skipped: u32,
) -> Option<Div> {
    render_unverified_section_probed(evidence, labels, p, heading, grounding_skipped, None)
}

pub fn render_unverified_section_probed(
    evidence: &CardEvidence,
    labels: &HashMap<String, String>,
    p: &ThemePalette,
    heading: &str,
    grounding_skipped: u32,
    heading_probe: Option<(GenUiLayoutProbe, String)>,
) -> Option<Div> {
    let heading = heading.trim();
    let skipped = format_grounding_skipped(grounding_skipped);
    let rows: Vec<_> = evidence
        .unverified
        .iter()
        .filter_map(|i| format_unverified_row(i, labels))
        .collect();
    let overflow = format_unverified_overflow(evidence.unverified_overflow);
    let shows_heading = !heading.is_empty() && (!rows.is_empty() || overflow.is_some());
    if !shows_heading && skipped.is_none() {
        return None;
    }
    let mut head = wrap_row(space::S1_5U).w_full().items_center();
    if shows_heading {
        head = head.child(dashed_unfilled_pill(p, "?", heading.to_string()));
        if let Some((probe, key)) = heading_probe {
            head = head.on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first().copied()
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert(key.clone(), bounds);
                }
            });
        }
    }
    if let Some(note) = skipped {
        head = head.child(tbox(note, Tone::Xs2, p.fg3));
    }
    let mut sec = col(space::S1_5U)
        .mt(px(space::S3U))
        .pt(px(space::S2_5U))
        .border_t_1()
        .border_color(rgba(p.line))
        .child(head)
        .children(rows.into_iter().map(|r| {
            match r.source_chip {
                Some(src) => wrap_row(space::S1_5U)
                    .items_start()
                    .child(neutral_chip(p, src))
                    .child(flex_ui(r.text, p.fg3)),
                None => tbox(r.text, Tone::Ui, p.fg3).w_full(),
            }
        }));
    if let Some(line) = overflow {
        sec = sec.child(tbox(line, Tone::Xs2, p.fg3).w_full());
    }
    Some(sec)
}
