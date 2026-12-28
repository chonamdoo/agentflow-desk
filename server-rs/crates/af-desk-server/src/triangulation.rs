use std::collections::HashSet;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use af_desk_db::models::RateLimitWindowRecord;
use serde_json::{Value, json};

use crate::agy_routing::{
    MAX_TRIANGULATION_EVIDENCE_REFS, MAX_TRIANGULATION_REF_CHARS, SUBMIT_TRIANGULATION_VOTE_TOOL,
    TriangulationVoteCall, bounded_trimmed_text, redact_clean_text,
    validate_triangulation_vote_args,
};
use crate::decision_evidence::{
    CardEvidence, CardTriangulation, EvidenceClaim, EvidenceItem, MAX_RECOMMENDATION_REASON_CHARS,
    OptionClaims, TriangulationEvidenceCheck, TriangulationVote, UnverifiedItem,
};
use crate::file_line_check::check_single_file_line;
use crate::oncall_repro_switch::{CLASS_B_OFF_ENV, is_class_b_off_value};
use crate::providers::{BotRouting, SupportedProvider};

pub mod runtime;
pub use runtime::{
    AutoRoomTriangulationRequest, HostSecondVoteRunner, SECOND_VOTE_TIMEOUT, TriangulationContext,
    build_second_vote_transport, extract_genui_block_input, extract_room_card_input,
    handle_bot_genui_triangulate, handle_room_card_triangulate, merge_genui_block_triangulation,
    spawn_auto_room_card_triangulation,
};

pub type RawSecondVote = TriangulationVoteCall;

pub const AUTO_TRIANGULATION_ACTION_KINDS: [&str; 2] =
    ["start_coding_new_branch", "create_new_project"];
pub const QUOTA_GUARD_THRESHOLD_PERCENT: f64 = 90.0;
pub const MAX_CMD_REF_CHARS: usize = 120;
pub const TRIANGULATION_UNSHIP_MIN_CARDS: usize = 200;
pub const TRIANGULATION_UNSHIP_SPLIT_RATE: f64 = 0.02;
pub const TRIANGULATION_FORBIDDEN_WORDS: [&str; 2] = ["확신", "정답"];
pub const LABEL_MANUAL_BUTTON: &str = "교차 확인";

const TAG_OPEN: &str = "<triangulation_vote>";
const TAG_CLOSE: &str = "</triangulation_vote>";

pub fn is_triangulation_disabled() -> bool {
    is_class_b_off_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

pub fn is_triangulation_owner_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:")
        || actor.starts_with("ssh_attach:")
        || actor == "mobile:standard"
}

#[cfg(any(test, feature = "test-support"))]
pub fn outcome_display_label(outcome: &str) -> Option<&'static str> {
    match outcome {
        "agree" => Some("합의"),
        "split" => Some("갈림"),
        "abstain" => Some("교차 확인 실패"),
        _ => None,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn independence_display_label(independence: &str) -> Option<&'static str> {
    match independence {
        "cross_provider" => Some("다른 프로바이더 교차 확인"),
        "same_provider" => Some("같은 프로바이더 확인"),
        _ => None,
    }
}

#[cfg(test)]
pub fn is_agreement_outcome(outcome: &str) -> bool {
    outcome == "agree"
}

#[cfg(any(test, feature = "test-support"))]
pub fn contains_forbidden_wording(text: &str) -> bool {
    TRIANGULATION_FORBIDDEN_WORDS
        .iter()
        .any(|w| text.contains(w))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionCandidate {
    pub account_id: String,
    pub provider: SupportedProvider,
    pub priority: i64,
    pub created_at: String,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

pub fn collect_usable_subscription_providers(
    accounts: &[Value],
    is_available: &impl Fn(SupportedProvider) -> bool,
) -> Vec<SubscriptionCandidate> {
    let txt = |a: &Value, k: &str| {
        let s = a.get(k)?.as_str()?.trim();
        (!s.is_empty()).then(|| s.to_string())
    };
    let mut raw: Vec<SubscriptionCandidate> = accounts
        .iter()
        .filter_map(|acc| {
            let active = acc.get("archivedAt").is_none_or(Value::is_null)
                && acc.get("enabled").and_then(Value::as_bool) == Some(true);
            let auth = acc.get("authMode")?.as_str()?.trim();
            if !active || !matches!(auth, "subscription_cli" | "host_cli_login") {
                return None;
            }
            let provider = SupportedProvider::from_id(acc.get("providerKind")?.as_str()?).ok()?;
            is_available(provider).then_some(())?;
            let priority = acc
                .get("priority")
                .and_then(Value::as_i64)
                .unwrap_or(i64::MAX);
            Some(SubscriptionCandidate {
                account_id: txt(acc, "id")?,
                provider,
                priority,
                created_at: txt(acc, "createdAt").unwrap_or_default(),
                default_model: txt(acc, "defaultModel"),
                default_effort: crate::bot_chat_runner::normalize_valid_effort(
                    acc.get("defaultEffort").and_then(Value::as_str),
                ),
            })
        })
        .collect();
    raw.sort_by(|a, b| {
        (a.priority, &a.created_at, &a.account_id).cmp(&(b.priority, &b.created_at, &b.account_id))
    });
    let mut seen = HashSet::new();
    raw.into_iter()
        .filter(|c| seen.insert(c.provider))
        .collect()
}

pub fn max_active_used_percent(
    windows: &[RateLimitWindowRecord],
    provider: SupportedProvider,
) -> Option<f64> {
    let mut max: Option<f64> = None;
    for w in windows {
        let status = w.status.trim().to_ascii_lowercase();
        let active = !w.stale && !matches!(status.as_str(), "stale" | "expired");
        if !active || SupportedProvider::from_id(&w.provider).ok() != Some(provider) {
            continue;
        }
        if let Some(v) = w.used_percent {
            if v.is_infinite() && v.is_sign_positive() {
                return Some(f64::INFINITY);
            }
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            max = Some(max.map_or(v, |m| m.max(v)));
        }
    }
    max
}

pub fn has_high_stakes_action(action_kinds: &[String]) -> bool {
    action_kinds
        .iter()
        .any(|k| AUTO_TRIANGULATION_ACTION_KINDS.contains(&k.trim()))
}

#[derive(Debug, Clone)]
pub struct TriangulationPlanInput<'a> {
    pub class_b_off: bool,
    pub has_valid_proposer_recommendation: bool,
    pub option_action_kinds: &'a [String],
    pub proposer_provider: Option<SupportedProvider>,
    pub usable_providers: &'a [SubscriptionCandidate],
    pub rate_limit_windows: &'a [RateLimitWindowRecord],
    pub requested_manual: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriangulationPlan {
    Off(&'static str, bool),
    ManualFallback(&'static str),
    Run {
        mode: &'static str,
        independence: &'static str,
        source: String,
        checker: SubscriptionCandidate,
    },
}

pub fn plan_triangulation(input: &TriangulationPlanInput<'_>) -> TriangulationPlan {
    use TriangulationPlan as P;
    let run = |mode, independence, source, checker| P::Run {
        mode,
        independence,
        source,
        checker,
    };
    if input.class_b_off {
        return P::Off("class_b_off", false);
    }
    if !input.has_valid_proposer_recommendation {
        return P::Off("no_proposer_recommendation", false);
    }
    let mut seen_providers = HashSet::new();
    let unique: Vec<&SubscriptionCandidate> = input
        .usable_providers
        .iter()
        .filter(|c| seen_providers.insert(c.provider))
        .collect();
    if unique.is_empty() {
        return P::Off("no_usable_subscription", false);
    }
    let cross_checker = if unique.len() >= 2 {
        input
            .proposer_provider
            .and_then(|proposer| unique.iter().copied().find(|c| c.provider != proposer))
    } else {
        None
    };
    let Some(checker) = cross_checker.cloned() else {
        let c = unique[0].clone();
        return if input.requested_manual {
            run("manual", "same_provider", "paraphrase".into(), c)
        } else {
            P::Off("single_subscription_default_off", true)
        };
    };
    let src = format!("provider:{}", checker.provider.id());
    if input.requested_manual {
        return run("manual", "cross_provider", src, checker);
    }
    if !has_high_stakes_action(input.option_action_kinds) {
        return P::ManualFallback("non_high_stakes_action");
    }
    match max_active_used_percent(input.rate_limit_windows, checker.provider) {
        Some(pct) if (0.0..QUOTA_GUARD_THRESHOLD_PERCENT).contains(&pct) => {
            run("auto", "cross_provider", src, checker)
        }
        Some(_) => P::ManualFallback("quota_guard_exceeded"),
        None => P::ManualFallback("quota_data_missing"),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TriangulationOptionInput {
    pub option_id: String,
    pub action_kind: Option<String>,
    pub label: String,
    pub description: Option<String>,
    pub claims: OptionClaims,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriangulationCardInput {
    pub question: String,
    pub options: Vec<TriangulationOptionInput>,
    pub evidence: CardEvidence,
    pub proposer_provider: Option<SupportedProvider>,
    pub repo_root: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedSecondVoteInput {
    pub question: String,
    pub options: Vec<TriangulationOptionInput>,
    pub unverified: Vec<UnverifiedItem>,
    pub allowed_option_ids: Vec<String>,
    pub independence: String,
}

pub fn sanitize_second_vote_input(
    card: &TriangulationCardInput,
    independence: &str,
) -> SanitizedSecondVoteInput {
    let is_rec_leak = |u: &UnverifiedItem| {
        u.field
            .as_deref()
            .is_some_and(|f| f.trim().eq_ignore_ascii_case("recommendation"))
            || u.code
                .as_deref()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("option_mismatch"))
    };
    let unverified = card
        .evidence
        .unverified
        .iter()
        .filter(|u| !is_rec_leak(u))
        .cloned()
        .collect();
    let allowed_option_ids = card.options.iter().map(|o| o.option_id.clone()).collect();
    SanitizedSecondVoteInput {
        question: card.question.clone(),
        options: card.options.clone(),
        unverified,
        allowed_option_ids,
        independence: independence.into(),
    }
}

pub fn format_evidence_ref(item: &EvidenceItem) -> Option<String> {
    match item.kind.trim() {
        "file_line" => {
            let (p, l) = (item.path.as_deref()?.trim(), item.line?);
            let ok_end = item.line_end.is_none_or(|e| e >= l);
            (!p.is_empty() && l > 0 && ok_end).then(|| canonical_file_ref(p, l, item.line_end))
        }
        "command_output" => {
            let cmd = bounded_trimmed_text(item.command.as_deref()?, MAX_CMD_REF_CHARS);
            (!cmd.is_empty()).then(|| format!("cmd:{cmd}"))
        }
        "measured_value" => {
            let m = item.metric.as_deref()?.trim();
            let v = item.value.as_deref()?.trim();
            (!m.is_empty() && !v.is_empty()).then(|| format!("metric:{m}={v}"))
        }
        "link" => {
            let u = item.url.as_deref()?.trim();
            (!u.is_empty()).then(|| format!("link:{u}"))
        }
        "conversation_ref" => {
            let id = item.message_id.as_deref()?.trim();
            (!id.is_empty()).then(|| format!("{CONV_VERIFIED_PREFIX}{id}"))
        }
        _ => None,
    }
}

pub fn build_second_vote_prompt(input: &SanitizedSecondVoteInput, use_mcp_tool: bool) -> String {
    let fc = |cs: &[EvidenceClaim]| -> Vec<Value> {
        cs.iter()
            .map(|c| {
                let refs: Vec<String> = c.evidence.iter().filter_map(format_evidence_ref).collect();
                json!({ "text": c.text, "evidenceRefs": refs })
            })
            .collect()
    };
    let opts: Vec<Value> = input
        .options
        .iter()
        .map(|o| {
            json!({
                "optionId": o.option_id, "label": o.label, "description": o.description,
                "impact": fc(&o.claims.impact), "pros": fc(&o.claims.pros), "cons": fc(&o.claims.cons),
            })
        })
        .collect();
    let unv: Vec<Value> = input
        .unverified
        .iter()
        .map(|u| json!({ "text": u.text, "optionId": u.option_id, "field": u.field }))
        .collect();
    let pack = json!({ "question": input.question, "options": opts, "unverified": unv });
    let stance = if input.independence == "same_provider" {
        "Re-read the decision problem below from a skeptical refuter stance. Challenge assumptions and verify whether the listed evidence supports each option."
    } else {
        "Independently evaluate the decision options below using only the listed options and evidence pack."
    };
    let contract = if use_mcp_tool {
        format!(
            "Call `{SUBMIT_TRIANGULATION_VOTE_TOOL}` once with `optionId`, `reason`, and `evidenceRefs`. Do not emit raw XML tags."
        )
    } else {
        "Respond with one <triangulation_vote>{\"optionId\":\"...\",\"reason\":\"...\",\"evidenceRefs\":[\"...\"]}</triangulation_vote> tag.".into()
    };
    let ids = input.allowed_option_ids.join(", ");
    format!("{stance}\nAllowed optionIds: {ids}\n{contract}\n\n[Decision Pack]\n{pack}")
}

pub trait SecondVoteRunner: Send + Sync {
    fn request_vote<'a>(
        &'a self,
        checker: &'a SubscriptionCandidate,
        input: &'a SanitizedSecondVoteInput,
    ) -> Pin<Box<dyn Future<Output = Result<RawSecondVote, String>> + Send + 'a>>;
}

pub fn parse_triangulation_vote_tag(
    raw_text: &str,
    allowed_option_ids: &[String],
) -> Result<RawSecondVote, String> {
    let start = raw_text
        .find(TAG_OPEN)
        .ok_or("missing <triangulation_vote> tag")?;
    let rest = &raw_text[start + TAG_OPEN.len()..];
    let end = rest
        .find(TAG_CLOSE)
        .ok_or("unterminated <triangulation_vote> tag")?;
    let parsed: Value = serde_json::from_str(rest[..end].trim()).map_err(|e| e.to_string())?;
    let obj = parsed
        .as_object()
        .ok_or("vote payload must be a JSON object")?;
    validate_triangulation_vote_args(obj, allowed_option_ids)
}

pub fn extract_second_vote_from_turn_output(
    provider: SupportedProvider,
    text: &str,
    mcp_vote: Option<TriangulationVoteCall>,
    allowed_option_ids: &[String],
) -> Result<RawSecondVote, String> {
    match provider.descriptor().capabilities.bot_routing {
        BotRouting::DeskMcpTools => match mcp_vote {
            Some(c) if allowed_option_ids.iter().any(|id| id == &c.option_id) => Ok(c),
            _ => Err("agy_triangulation_tool_not_called".into()),
        },
        BotRouting::ResponseTags => parse_triangulation_vote_tag(text, allowed_option_ids),
    }
}

fn parse_file_ref_str(raw: &str) -> Option<(String, u32, Option<u32>)> {
    let (path, lines) = raw.trim().strip_prefix("file:")?.rsplit_once(':')?;
    if path.is_empty() || lines.is_empty() {
        return None;
    }
    match lines.split_once('-') {
        Some((s, e)) => Some((path.into(), s.parse().ok()?, Some(e.parse().ok()?))),
        None => Some((path.into(), lines.parse().ok()?, None)),
    }
}

fn canonical_file_ref(path: &str, line: u32, line_end: Option<u32>) -> String {
    match line_end {
        Some(end) if end != line => format!("file:{path}:{line}-{end}"),
        _ => format!("file:{path}:{line}"),
    }
}

pub fn run_evidence_check(
    items: &[EvidenceItem],
    extra_refs: &[String],
    repo_root: Option<&Path>,
) -> TriangulationEvidenceCheck {
    let root = repo_root.and_then(|r| fs::canonicalize(r).ok());
    let (mut seen, mut verified, mut failed) = (HashSet::new(), Vec::new(), Vec::new());
    let mut record = |key: String, p: &str, l: u32, e: Option<u32>| {
        if seen.insert(key.clone()) {
            match check_single_file_line(p, l, e, root.as_deref()) {
                Ok(()) => verified.push(key),
                Err(code) => failed.push(format!("{key} ({code})")),
            }
        }
    };
    for item in items.iter().filter(|i| i.kind.trim() == "file_line") {
        let p = item.path.as_deref().unwrap_or_default().trim();
        let l = item.line.unwrap_or(0);
        record(canonical_file_ref(p, l, item.line_end), p, l, item.line_end);
    }
    for raw in extra_refs
        .iter()
        .map(|s| s.trim())
        .filter(|s| s.starts_with("file:"))
    {
        match parse_file_ref_str(raw) {
            Some((p, l, e)) => record(canonical_file_ref(&p, l, e), &p, l, e),
            None => record(raw.into(), "", 0, None),
        }
    }
    TriangulationEvidenceCheck { verified, failed }
}

const CONV_REF_MARKER: &str = "conv:";
const CONV_VERIFIED_PREFIX: &str = "conv:verified:";
const CONV_DISPLAY_LABELS: [&str; 2] = ["대화 인용", "삭제된 인용"];

fn without_unverified_conv_refs(
    raw_refs: &[String],
    allowed_conv: &HashSet<String>,
) -> Vec<String> {
    raw_refs
        .iter()
        .filter_map(|raw| {
            let trimmed = raw.trim();
            if allowed_conv.contains(trimmed) {
                return Some(trimmed.to_string());
            }
            let ascii_projection: String = raw
                .chars()
                .filter(|ch| ch.is_ascii() && !ch.is_ascii_control())
                .map(|ch| ch.to_ascii_lowercase())
                .collect();
            let forged = ascii_projection.contains(CONV_REF_MARKER)
                || CONV_DISPLAY_LABELS.contains(&trimmed);
            (!forged).then(|| raw.clone())
        })
        .collect()
}

fn sanitize_vote_refs(raw_refs: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    raw_refs
        .iter()
        .map(|r| bounded_trimmed_text(&redact_clean_text(r), MAX_TRIANGULATION_REF_CHARS))
        .filter(|r| !r.is_empty() && seen.insert(r.clone()))
        .take(MAX_TRIANGULATION_EVIDENCE_REFS)
        .collect()
}

pub fn has_valid_proposer_recommendation(card: &TriangulationCardInput) -> bool {
    let Some(rec) = card.evidence.recommendation.as_ref() else {
        return false;
    };
    let rec_opt_id = rec.option_id.trim();
    let rec_reason = bounded_trimmed_text(
        &redact_clean_text(&rec.reason),
        MAX_RECOMMENDATION_REASON_CHARS,
    );
    !rec_opt_id.is_empty()
        && card.options.iter().any(|opt| opt.option_id == rec_opt_id)
        && !rec_reason.is_empty()
        && !rec.evidence.is_empty()
}

pub async fn run_triangulation(
    card: &TriangulationCardInput,
    plan: &TriangulationPlan,
    runner: &dyn SecondVoteRunner,
) -> Option<CardTriangulation> {
    let TriangulationPlan::Run {
        mode,
        independence,
        source,
        checker,
    } = plan
    else {
        return None;
    };
    if !has_valid_proposer_recommendation(card) {
        return None;
    }
    let rec = card.evidence.recommendation.as_ref()?;
    let sanitized = sanitize_second_vote_input(card, independence);
    let rec_opt_id = rec.option_id.trim();
    let rec_reason = bounded_trimmed_text(
        &redact_clean_text(&rec.reason),
        MAX_RECOMMENDATION_REASON_CHARS,
    );
    let p_refs: Vec<String> = rec
        .evidence
        .iter()
        .filter_map(format_evidence_ref)
        .collect();
    let proposer_vote = TriangulationVote {
        source: "proposer".into(),
        option_id: rec_opt_id.into(),
        reason: rec_reason,
        evidence_refs: sanitize_vote_refs(&p_refs),
    };
    let allowed_conv: HashSet<String> = card
        .options
        .iter()
        .flat_map(|o| [&o.claims.impact, &o.claims.pros, &o.claims.cons])
        .flatten()
        .flat_map(|c| &c.evidence)
        .chain(&rec.evidence)
        .filter_map(format_evidence_ref)
        .filter(|r| r.starts_with(CONV_VERIFIED_PREFIX))
        .collect();
    let (mut votes, mut extra_refs) = (vec![proposer_vote.clone()], Vec::new());
    let outcome = match runner.request_vote(checker, &sanitized).await {
        Ok(raw) => {
            let opt_id = raw.option_id.trim();
            let clean = redact_clean_text(&raw.reason);
            let reason = bounded_trimmed_text(&clean, MAX_RECOMMENDATION_REASON_CHARS);
            if sanitized.allowed_option_ids.iter().any(|id| id == opt_id) && !reason.is_empty() {
                let agrees = opt_id == proposer_vote.option_id;
                let refs = sanitize_vote_refs(&without_unverified_conv_refs(
                    &raw.evidence_refs,
                    &allowed_conv,
                ));
                extra_refs = refs.clone();
                votes.push(TriangulationVote {
                    source: source.clone(),
                    option_id: opt_id.into(),
                    reason,
                    evidence_refs: refs,
                });
                if agrees { "agree" } else { "split" }
            } else {
                "abstain"
            }
        }
        Err(_) => "abstain",
    };
    let items: Vec<EvidenceItem> = card
        .options
        .iter()
        .flat_map(|o| [&o.claims.impact, &o.claims.pros, &o.claims.cons])
        .flatten()
        .flat_map(|c| &c.evidence)
        .chain(&rec.evidence)
        .cloned()
        .collect();
    Some(CardTriangulation {
        mode: (*mode).into(),
        independence: (*independence).into(),
        votes,
        outcome: outcome.into(),
        evidence_check: run_evidence_check(&items, &extra_refs, card.repo_root.as_deref()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_line_check::MAX_EVIDENCE_CHECK_FILE_BYTES;
    use SupportedProvider as Prov;
    use TriangulationPlan as Plan;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    const HI: &str = "start_coding_new_branch";

    struct Fake(
        Mutex<Vec<SanitizedSecondVoteInput>>,
        Result<RawSecondVote, String>,
    );

    impl Fake {
        fn ok(opt: &str, reason: &str, refs: &[&str]) -> Self {
            let evidence_refs = refs.iter().map(|s| (*s).into()).collect();
            let v = RawSecondVote {
                option_id: opt.into(),
                reason: reason.into(),
                evidence_refs,
            };
            Self(Mutex::new(Vec::new()), Ok(v))
        }
        fn calls(&self) -> usize {
            self.0.lock().expect("cap").len()
        }
    }

    impl SecondVoteRunner for Fake {
        fn request_vote<'a>(
            &'a self,
            _: &'a SubscriptionCandidate,
            input: &'a SanitizedSecondVoteInput,
        ) -> Pin<Box<dyn Future<Output = Result<RawSecondVote, String>> + Send + 'a>> {
            self.0.lock().expect("cap").push(input.clone());
            let out = self.1.clone();
            Box::pin(async move { out })
        }
    }

    fn sub(id: &str, kind: &str, prio: i64) -> Value {
        json!({ "id": id, "providerKind": kind, "authMode": "subscription_cli", "enabled": true, "priority": prio, "createdAt": "2026-01-01", "archivedAt": null })
    }

    fn subs(rows: &[(&str, &str, i64)]) -> Vec<SubscriptionCandidate> {
        let vals: Vec<Value> = rows.iter().map(|&(i, k, p)| sub(i, k, p)).collect();
        collect_usable_subscription_providers(&vals, &|_| true)
    }

    fn win(p: &str, pct: Option<f64>, stale: bool) -> RateLimitWindowRecord {
        RateLimitWindowRecord {
            account_id: p.into(),
            account_label: None,
            provider: p.into(),
            window_id: "5h".into(),
            label: "5h".into(),
            status: if stale { "stale" } else { "active" }.into(),
            used_percent: pct,
            used_percent_at: None,
            resets_at: None,
            window_minutes: None,
            observed_at: "2026-12-06T00:00:00Z".into(),
            stale,
            session_id: None,
        }
    }

    fn fl(path: &str, line: u32, end: Option<u32>) -> EvidenceItem {
        EvidenceItem {
            kind: "file_line".into(),
            path: Some(path.into()),
            line: Some(line),
            line_end: end,
            ..Default::default()
        }
    }

    fn sample_card(with_rec: bool) -> TriangulationCardInput {
        let claims = serde_json::from_value(json!({
            "pros": [{ "text": "Scoped", "evidence": [{ "kind": "file_line", "path": "src/ok.rs", "line": 2 }] }]
        }))
        .expect("claims");
        let rec_v = with_rec.then(|| {
            json!({ "optionId": "opt-1", "reason": "LEAK_ANCHOR", "evidence": [{ "kind": "file_line", "path": "src/ok.rs", "line": 1 }] })
        });
        let evidence = serde_json::from_value(json!({
            "recommendation": rec_v,
            "unverified": [
                { "text": "LEAK_PB", "optionId": "opt-1", "field": "recommendation", "origin": "host" },
                { "text": "LEAK_CASE", "optionId": "opt-1", "field": " Recommendation ", "origin": "host" },
                { "text": "LEAK_MISMATCH", "optionId": "opt-9", "origin": "host", "code": " OPTION_MISMATCH " },
                { "text": "KEEP_C", "optionId": "opt-1", "field": "cons", "origin": "agent" }
            ]
        }))
        .expect("ev");
        let opt = |id: &str, act: &str, claims| TriangulationOptionInput {
            option_id: id.into(),
            action_kind: Some(act.into()),
            label: id.into(),
            claims,
            ..Default::default()
        };
        TriangulationCardInput {
            question: "Choose".into(),
            options: vec![
                opt("opt-1", HI, claims),
                opt("opt-2", "dismiss", OptionClaims::default()),
            ],
            evidence,
            proposer_provider: Some(Prov::Claude),
            repo_root: None,
        }
    }

    fn plan(
        u: &[SubscriptionCandidate],
        act: &str,
        w: &[RateLimitWindowRecord],
        f: (bool, bool, bool),
    ) -> Plan {
        plan_triangulation(&TriangulationPlanInput {
            has_valid_proposer_recommendation: f.0,
            class_b_off: f.1,
            requested_manual: f.2,
            option_action_kinds: &[act.into()],
            proposer_provider: Some(Prov::Claude),
            usable_providers: u,
            rate_limit_windows: w,
        })
    }

    #[tokio::test]
    async fn t01_t02_t03_anchoring_split_and_abstain() {
        let u = subs(&[("a1", "claude", 1), ("a2", "codex", 2)]);
        let card = sample_card(true);
        let w = [win("codex", Some(30.0), false)];
        let p = plan(&u, HI, &w, (true, false, false));

        let r1 = Fake::ok("opt-1", "Matches", &["file:src/ok.rs:2"]);
        let ok = run_triangulation(&card, &p, &r1).await.expect("agree");
        assert!(ok.outcome == "agree" && is_agreement_outcome(&ok.outcome));
        let cap = r1.0.lock().expect("cap")[0].clone();
        assert!(
            !cap.unverified
                .iter()
                .any(|x| x.field.as_deref() == Some("recommendation"))
        );
        for mcp in [false, true] {
            let t = build_second_vote_prompt(&cap, mcp);
            assert!(
                !t.contains("LEAK_ANCHOR")
                    && !t.contains("LEAK_PB")
                    && !t.contains("LEAK_CASE")
                    && !t.contains("LEAK_MISMATCH")
                    && t.contains("KEEP_C")
            );
        }

        let mut padded_rec = sample_card(true);
        padded_rec
            .evidence
            .recommendation
            .as_mut()
            .expect("rec")
            .option_id = " opt-1 ".into();
        let r_pad = Fake::ok("opt-1", "Matches", &[]);
        let pad_out = run_triangulation(&padded_rec, &p, &r_pad)
            .await
            .expect("pad");
        assert_eq!(
            (
                pad_out.outcome.as_str(),
                pad_out.votes[0].option_id.as_str()
            ),
            ("agree", "opt-1")
        );

        for mutate in [
            |c: &mut TriangulationCardInput| {
                c.evidence.recommendation.as_mut().expect("r").option_id = "opt-99".into();
            },
            |c: &mut TriangulationCardInput| {
                c.evidence.recommendation.as_mut().expect("r").reason = "   ".into();
            },
            |c: &mut TriangulationCardInput| {
                c.evidence
                    .recommendation
                    .as_mut()
                    .expect("r")
                    .evidence
                    .clear();
            },
        ] {
            let mut bad_card = sample_card(true);
            mutate(&mut bad_card);
            let z = Fake::ok("opt-1", "unused", &[]);
            assert!(run_triangulation(&bad_card, &p, &z).await.is_none() && z.calls() == 0);
        }

        let r2 = Fake::ok("opt-2", "Safer", &[]);
        let sp = run_triangulation(&card, &p, &r2).await.expect("split");
        let sp_t = (sp.outcome.as_str(), sp.votes.len(), r2.calls());
        assert_eq!(sp_t, ("split", 2, 1));
        assert!(!is_agreement_outcome("split") && outcome_display_label("split") == Some("갈림"));

        let no_rec = sample_card(false);
        for m in [false, true] {
            let off = plan(&u, HI, &w, (false, false, m));
            let z = Fake::ok("opt-1", "x", &[]);
            assert_eq!(off, Plan::Off("no_proposer_recommendation", false));
            assert!(run_triangulation(&no_rec, &off, &z).await.is_none() && z.calls() == 0);
        }

        let bads = [
            Fake(Mutex::new(Vec::new()), Err("to".into())),
            Fake::ok("opt-x", "Bad", &[]),
            Fake::ok("opt-1", " ", &[]),
        ];
        for r in bads {
            let ab = run_triangulation(&card, &p, &r).await.expect("abstain");
            assert_eq!((ab.outcome.as_str(), ab.votes.len()), ("abstain", 1));
            assert!(!is_agreement_outcome(&ab.outcome));
            assert_eq!(outcome_display_label(&ab.outcome), Some("교차 확인 실패"));
        }
    }

    #[test]
    fn t04_t05_trigger_dedup_tie_break_class_b_off_and_quota_guard() {
        let accs = [
            sub("c1", "claude", 1),
            sub("c2", "claude", 2),
            json!({ "id": "k1", "providerKind": "codex", "authMode": "api_key", "enabled": true, "priority": 1 }),
            json!({ "id": "d1", "providerKind": "agy", "authMode": "subscription_cli", "enabled": false, "priority": 1 }),
        ];
        assert_eq!(
            collect_usable_subscription_providers(&accs, &|_| true).len(),
            1
        );
        let three = subs(&[
            ("id-z", "codex", 1),
            ("id-a", "agy", 1),
            ("id-m", "claude", 1),
        ]);
        let wins = [
            win("agy", Some(20.0), false),
            win("codex", Some(20.0), false),
        ];
        let auto = |u: &[SubscriptionCandidate], k: &str, w: &[RateLimitWindowRecord]| {
            plan(u, k, w, (true, false, false))
        };
        for (kind, ok) in [
            (HI, true),
            ("create_new_project", true),
            ("save_research_artifact", false),
            ("generate_wireframe_preview", false),
            ("continue_with_bot", false),
            ("dismiss", false),
        ] {
            let r = auto(&three, kind, &wins);
            if ok {
                assert!(
                    matches!(r, Plan::Run { mode: "auto", independence: "cross_provider", ref checker, .. } if checker.account_id == "id-a")
                );
            } else {
                assert_eq!(r, Plan::ManualFallback("non_high_stakes_action"));
            }
        }
        assert_eq!(
            plan(&three, HI, &wins, (true, true, true)),
            Plan::Off("class_b_off", false)
        );
        assert!(is_class_b_off_value(Some("1")));

        let two = subs(&[("a1", "claude", 1), ("a2", "codex", 2)]);
        let cw = |p, s| win("codex", p, s);
        let r89 = auto(&two, HI, &[cw(Some(89.0), false)]);
        assert!(matches!(r89, Plan::Run { mode: "auto", .. }));
        let (qg, qm) = ("quota_guard_exceeded", "quota_data_missing");
        let mut expired = cw(Some(10.0), false);
        expired.status = "expired".into();
        let q_cases = [
            (vec![cw(Some(90.0), false)], qg),
            (vec![cw(Some(40.0), false), cw(Some(95.0), false)], qg),
            (
                vec![cw(Some(20.0), false), cw(Some(f64::INFINITY), false)],
                qg,
            ),
            (vec![], qm),
            (vec![cw(Some(10.0), true)], qm),
            (vec![expired], qm),
            (vec![cw(None, false)], qm),
            (vec![cw(Some(20.0), false), cw(Some(-1.0), false)], qm),
            (vec![cw(Some(20.0), false), cw(Some(f64::NAN), false)], qm),
            (
                vec![cw(Some(20.0), false), cw(Some(f64::NEG_INFINITY), false)],
                qm,
            ),
        ];
        for (w, reason) in q_cases {
            assert_eq!(auto(&two, HI, &w), Plan::ManualFallback(reason));
        }

        let dup_claude = vec![
            SubscriptionCandidate {
                account_id: "c1".into(),
                provider: Prov::Claude,
                priority: 1,
                created_at: "2026-01-01".into(),
                default_model: None,
                default_effort: None,
            },
            SubscriptionCandidate {
                account_id: "c2".into(),
                provider: Prov::Claude,
                priority: 2,
                created_at: "2026-01-02".into(),
                default_model: None,
                default_effort: None,
            },
        ];
        assert_eq!(
            auto(&dup_claude, HI, &[win("claude", Some(10.0), false)]),
            Plan::Off("single_subscription_default_off", true)
        );
        assert!(matches!(
            plan(&dup_claude, HI, &[], (true, false, true)),
            Plan::Run { mode: "manual", independence: "same_provider", ref source, .. } if source == "paraphrase"
        ));
        let no_proposer = |manual| {
            plan_triangulation(&TriangulationPlanInput {
                class_b_off: false,
                has_valid_proposer_recommendation: true,
                option_action_kinds: &[HI.into()],
                proposer_provider: None,
                usable_providers: &two,
                rate_limit_windows: &[cw(Some(10.0), false)],
                requested_manual: manual,
            })
        };
        assert_eq!(
            no_proposer(false),
            Plan::Off("single_subscription_default_off", true)
        );
        assert!(matches!(
            no_proposer(true),
            Plan::Run { mode: "manual", independence: "same_provider", ref source, .. } if source == "paraphrase"
        ));
    }

    #[test]
    fn t06_t07_single_sub_agy_boundary_evidence_guards_and_wording() {
        let one = subs(&[("g1", "agy", 1)]);
        let w10 = [win("agy", Some(10.0), false)];
        let off1 = plan(&one, HI, &w10, (true, false, false));
        assert_eq!(off1, Plan::Off("single_subscription_default_off", true));
        let man = plan(&one, "save_research_artifact", &[], (true, false, true));
        assert!(
            matches!(man, Plan::Run { mode: "manual", independence: "same_provider", ref source, .. } if source == "paraphrase")
        );
        let sp_lbl = independence_display_label("same_provider");
        assert_eq!(sp_lbl, Some("같은 프로바이더 확인"));
        assert!(!Prov::Agy.descriptor().capabilities.text_only_one_shot);

        let card = sample_card(true);
        let s_in = sanitize_second_vote_input(&card, "same_provider");
        let c_in = sanitize_second_vote_input(&card, "cross_provider");
        let sp = build_second_vote_prompt(&s_in, true);
        let cp = build_second_vote_prompt(&c_in, false);
        assert_ne!(sp, build_second_vote_prompt(&c_in, true));
        let texts = [
            outcome_display_label("agree").expect("a"),
            outcome_display_label("split").expect("s"),
            outcome_display_label("abstain").expect("x"),
            sp_lbl.expect("sp"),
            independence_display_label("cross_provider").expect("cp"),
            LABEL_MANUAL_BUTTON,
            &sp,
            &cp,
        ];
        assert!(texts.into_iter().all(|t| !contains_forbidden_wording(t)));
        assert!(contains_forbidden_wording("확신") && contains_forbidden_wording("정답"));

        let ids = &s_in.allowed_option_ids;
        let ext = |p, t, m| extract_second_vote_from_turn_output(p, t, m, ids);
        let tag = "<triangulation_vote>{\"optionId\":\"opt-1\",\"reason\":\"tag\",\"evidenceRefs\":[]}</triangulation_vote>";
        let v = |id: &str| TriangulationVoteCall {
            option_id: id.into(),
            reason: "ok".into(),
            evidence_refs: vec![],
        };
        assert!(ext(Prov::Agy, tag, None).is_err());
        assert_eq!(
            ext(Prov::Agy, "", Some(v("opt-2"))).expect("agy").option_id,
            "opt-2"
        );
        assert!(ext(Prov::Agy, "", Some(v("opt-9"))).is_err());
        assert!(ext(Prov::Claude, tag, None).is_ok());
        let ok_a = ["desktop_owner:h", "ssh_attach:s", "mobile:standard"];
        let no_a = ["mobile:readonly", "channel:ext"];
        assert!(ok_a.into_iter().all(is_triangulation_owner_actor));
        assert!(no_a.into_iter().all(|a| !is_triangulation_owner_actor(a)));

        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("af-dc2-ev-{}-{ns}", std::process::id()));
        let (repo, out, sent) = (base.join("r"), base.join("out.txt"), base.join("no_exec"));
        fs::create_dir_all(repo.join("src")).expect("src");
        fs::create_dir_all(repo.join(".git")).expect(".git");
        let big = vec![b'x'; (MAX_EVIDENCE_CHECK_FILE_BYTES + 1) as usize];
        for (p, d) in [
            (repo.join("src/ok.rs"), b"a\nb\nc\n".as_slice()),
            (repo.join("src/big.rs"), &big),
            (repo.join(".git/config"), b"[core]\n"),
            (repo.join(".env"), b"S=1\n"),
            (out.clone(), b"secret\n"),
        ] {
            fs::write(p, d).expect("w");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&out, repo.join("src/esc.rs")).expect("symlink");
            std::os::unix::fs::symlink(repo.join("src/ok.rs"), repo.join("src/in_repo_link.rs"))
                .expect("in-repo symlink");
            std::os::unix::fs::symlink(
                base.join("does_not_exist.txt"),
                repo.join("src/dangling.rs"),
            )
            .expect("dangling symlink");
        }

        assert!(format_evidence_ref(&fl("src/ok.rs", 3, Some(1))).is_none());
        let bad_cases = [
            ("src/ok.rs", 99, "line_out_of_range"),
            ("src/big.rs", 1, "too_large"),
            ("../out.txt", 1, "path_escape"),
            (r"..\out.txt", 1, "path_escape"),
            (r"src\ok.rs", 1, "invalid_format"),
            ("src/esc.rs", 1, "path_escape"),
            ("src/in_repo_link.rs", 1, "path_escape"),
            ("src/dangling.rs", 1, "path_escape"),
            (".git/config", 1, "forbidden_path"),
            ("./.git/config", 1, "forbidden_path"),
            (".env", 1, "forbidden_path"),
        ];
        let mut items = vec![
            fl("src/ok.rs", 1, Some(3)),
            fl("./src/ok.rs", 2, None),
            fl("src/ok.rs", 3, None),
            fl("src/ok.rs", 3, Some(1)),
        ];
        items.extend(bad_cases.iter().map(|&(p, l, _)| fl(p, l, None)));
        items.push(EvidenceItem {
            kind: "command_output".into(),
            command: Some(format!("touch {}", sent.display())),
            output: Some("ok".into()),
            ..Default::default()
        });
        let chk = run_evidence_check(&items, &[], Some(&repo));
        assert_eq!(
            chk.verified,
            vec![
                "file:src/ok.rs:1-3",
                "file:./src/ok.rs:2",
                "file:src/ok.rs:3"
            ]
        );
        assert!(
            chk.failed
                .contains(&"file:src/ok.rs:3-1 (invalid_format)".to_string())
        );
        for (p, l, code) in bad_cases {
            let exp = format!("file:{p}:{l} ({code})");
            assert!(chk.failed.contains(&exp), "missing {exp}");
        }
        assert!(!sent.exists());
        let nr = run_evidence_check(&items[..1], &[], None);
        assert_eq!(nr.failed, vec!["file:src/ok.rs:1-3 (no_repo_root)"]);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn canonical_wire_labels_reject_whitespace_and_case_variants() {
        assert_eq!(outcome_display_label("agree"), Some("합의"));
        assert_eq!(outcome_display_label("split"), Some("갈림"));
        assert_eq!(outcome_display_label("abstain"), Some("교차 확인 실패"));
        for bad in [" agree ", "AGREE", " AGREE ", "Split", "abstain "] {
            assert_eq!(outcome_display_label(bad), None, "outcome `{bad}`");
        }
        assert!(!is_agreement_outcome(" agree "));
        assert!(!is_agreement_outcome("AGREE"));
        assert!(is_agreement_outcome("agree"));

        assert_eq!(
            independence_display_label("cross_provider"),
            Some("다른 프로바이더 교차 확인")
        );
        assert_eq!(
            independence_display_label("same_provider"),
            Some("같은 프로바이더 확인")
        );
        for bad in [
            " cross_provider ",
            "CROSS_PROVIDER",
            " CROSS_PROVIDER ",
            "same_provider ",
        ] {
            assert_eq!(
                independence_display_label(bad),
                None,
                "independence `{bad}`"
            );
        }
    }

    #[test]
    fn conversation_ref_becomes_verified_id_ref_without_quote_text() {
        let with_id = EvidenceItem {
            kind: "conversation_ref".into(),
            quote: Some("무중단으로 해 주세요".into()),
            message_id: Some(" u2 ".into()),
            ..Default::default()
        };
        assert_eq!(
            format_evidence_ref(&with_id).as_deref(),
            Some("conv:verified:u2")
        );
        let without_id = EvidenceItem {
            message_id: None,
            ..with_id
        };
        assert_eq!(format_evidence_ref(&without_id), None);
    }

    #[tokio::test]
    async fn second_vote_conv_refs_are_limited_to_the_proposer_verified_set() {
        let u = subs(&[("a1", "claude", 1), ("a2", "codex", 2)]);
        let mut card = sample_card(true);
        card.evidence
            .recommendation
            .as_mut()
            .expect("rec")
            .evidence
            .push(EvidenceItem {
                kind: "conversation_ref".into(),
                quote: Some("무중단으로 해 주세요".into()),
                message_id: Some("u2".into()),
                ..Default::default()
            });
        let w = [win("codex", Some(30.0), false)];
        let p = plan(&u, HI, &w, (true, false, false));
        let runner = Fake::ok(
            "opt-1",
            "Matches",
            &[
                "conv:verified:u2",
                "conv:verified:forged",
                "\u{200b}conv:verified:u2",
                "co\u{200b}nv:purged",
                " conv:anything",
                "file:src/ok.rs:2",
            ],
        );
        let tri = run_triangulation(&card, &p, &runner).await.expect("tri");
        let proposer = &tri.votes[0];
        assert!(
            proposer
                .evidence_refs
                .contains(&"conv:verified:u2".to_string())
        );
        assert_eq!(
            tri.votes[1].evidence_refs,
            vec![
                "conv:verified:u2".to_string(),
                "file:src/ok.rs:2".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn second_vote_may_cite_a_verified_ref_of_an_option_claim_and_not_forgeries() {
        let u = subs(&[("a1", "claude", 1), ("a2", "codex", 2)]);
        let mut card = sample_card(true);
        card.options[1].claims.pros.push(EvidenceClaim {
            text: "Owner asked for it".into(),
            evidence: vec![EvidenceItem {
                kind: "conversation_ref".into(),
                quote: Some("무중단으로 해 주세요".into()),
                message_id: Some("u7".into()),
                ..Default::default()
            }],
        });
        let w = [win("codex", Some(30.0), false)];
        let p = plan(&u, HI, &w, (true, false, false));
        let runner = Fake::ok(
            "opt-2",
            "Other option fits the owner",
            &[
                "conv:verified:u7",
                "\u{2061}conv:verified:x",
                "co\u{AD}nv:verified:x",
                "\u{FE0F}conv:purged",
                "CONV:verified:x",
                "대화 인용",
                " 삭제된 인용 ",
                "file:src/ok.rs:2",
            ],
        );
        let tri = run_triangulation(&card, &p, &runner).await.expect("tri");
        assert_eq!(tri.outcome, "split");
        assert_eq!(
            tri.votes[1].evidence_refs,
            vec![
                "conv:verified:u7".to_string(),
                "file:src/ok.rs:2".to_string()
            ]
        );
    }
}
