use std::collections::BTreeMap;

use af_desk_db::DeskDb;
use af_desk_db::decision_metrics::DecisionCardMetricsRow;
use af_desk_db::rusqlite::OptionalExtension;
use af_desk_db::write::now_millis;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub use crate::agy_routing::ActionProposalSpec;
use crate::decision_evidence::{
    CardEvidence, EvidenceClaim, EvidenceNormalizationSummary, GENUI_CONTAINER_PATHS,
    RecommendationOutcome, evidence_rejected_card, genui_block_kind, resolve_genui_options_key,
};
use crate::decision_grounding::GroundingSummary;
use crate::mcp_schema_compat::is_class_b_disabled;
use crate::session_genui_blocks::SessionGenuiBlocks;

pub const UNSHIP_TRIGGER: &str = "Remove, once the tool-output storage proposal has been decided: decision_metrics.rs and its export in lib.rs; features/read_api/decision_metrics.rs and its registration in features/read_api/mod.rs and routes_batch1/mod.rs; every record call in the session, room and bot paths; the summary extensions (EvidenceNormalizationSummary.claims_total and extra / SummaryExtra, GroundingSummary.moved_codes, SessionGenuiBlocks.stats); af-desk-db decision_metrics.rs with session_item_before and RoomBotTurnOutcome.created_card_ids if nothing else reads them; tests/s8_bundle_5/dc4_decision_metrics_e2e.rs and its s8_bundle_5.rs registration; and add a migration that drops decision_card_metrics. After removal the behavior must equal AFDESK_B_OFF=1, which disables recording and the API until then.";

pub const SURFACE_SESSION: &str = "session";
pub const SURFACE_BOT: &str = "bot";
pub const SURFACE_ROOM: &str = "room";

const KNOWN_EVIDENCE_KINDS: [&str; 5] = [
    "file_line",
    "command_output",
    "measured_value",
    "link",
    "conversation_ref",
];
const CLAIM_FIELDS: [&str; 3] = ["impact", "pros", "cons"];

pub fn is_enabled() -> bool {
    !is_class_b_disabled()
}

pub fn decision_card_key(surface: &str, scope_id: &str, id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(surface.as_bytes());
    hasher.update([0u8]);
    hasher.update(scope_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(id.as_bytes());
    hasher
        .finalize()
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardMetrics {
    pub option_count: i64,
    pub claims_total: i64,
    pub claims_grounded: i64,
    pub unverified_count: i64,
    pub unverified_overflow: i64,
    pub evidence_dropped: i64,
    pub grounding_skipped: i64,
    pub recommendation_state: &'static str,
    pub codes: BTreeMap<String, i64>,
    pub kinds: BTreeMap<String, i64>,
}

#[derive(Default)]
struct CardShape {
    option_count: usize,
    claims_grounded: usize,
    unverified_overflow: usize,
    kinds: BTreeMap<String, i64>,
}

impl CardShape {
    fn note_kind(&mut self, kind: &str) {
        let key = if KNOWN_EVIDENCE_KINDS.contains(&kind) {
            kind
        } else {
            "other"
        };
        *self.kinds.entry(key.to_string()).or_insert(0) += 1;
    }

    fn note_json_claims(&mut self, list: Option<&Value>) {
        let Some(Value::Array(claims)) = list else {
            return;
        };
        for claim in claims {
            let evidence = claim.get("evidence").and_then(Value::as_array);
            let Some(evidence) = evidence.filter(|items| !items.is_empty()) else {
                continue;
            };
            self.claims_grounded += 1;
            for item in evidence {
                self.note_kind(item.get("kind").and_then(Value::as_str).unwrap_or_default());
            }
        }
    }

    fn note_json_recommendation_evidence(&mut self, recommendation: Option<&Value>) {
        let Some(Value::Array(evidence)) = recommendation.and_then(|r| r.get("evidence")) else {
            return;
        };
        for item in evidence {
            self.note_kind(item.get("kind").and_then(Value::as_str).unwrap_or_default());
        }
    }

    fn note_typed_claims(&mut self, claims: &[EvidenceClaim]) {
        for claim in claims.iter().filter(|c| !c.evidence.is_empty()) {
            self.claims_grounded += 1;
            for item in &claim.evidence {
                self.note_kind(&item.kind);
            }
        }
    }
}

fn container_ref<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Map<String, Value>> {
    let mut cur = root;
    for key in path {
        cur = cur.as_object()?.get(*key)?;
    }
    cur.as_object()
}

fn block_decision_kind(block: &Value) -> Option<String> {
    let kind = genui_block_kind(block.as_object()?)?;
    matches!(kind.as_str(), "choice_list" | "form").then_some(kind)
}

fn block_shape(block: &Value, allow_options: bool) -> CardShape {
    let mut shape = CardShape::default();
    let mut options_counted = false;
    for path in GENUI_CONTAINER_PATHS {
        let Some(container) = container_ref(block, path) else {
            continue;
        };
        if let Some(key) = resolve_genui_options_key(container, allow_options)
            && let Some(Value::Array(options)) = container.get(key)
        {
            if !options_counted {
                options_counted = true;
                shape.option_count = options.len();
            }
            for option in options {
                for field in CLAIM_FIELDS {
                    shape.note_json_claims(option.get(field));
                }
            }
        }
        for field in CLAIM_FIELDS {
            shape.note_json_claims(container.get(field));
        }
        shape.note_json_recommendation_evidence(container.get("recommendation"));
        shape.unverified_overflow += container
            .get("unverifiedOverflow")
            .and_then(Value::as_u64)
            .map_or(0, |n| n as usize);
    }
    shape
}

fn recommendation_state(
    normalization: &EvidenceNormalizationSummary,
    grounding: &GroundingSummary,
) -> &'static str {
    if grounding.recommendation_removed {
        return "removed";
    }
    match normalization.recommendation {
        RecommendationOutcome::None => "none",
        RecommendationOutcome::Kept => "kept",
        RecommendationOutcome::RemovedNoEvidence | RecommendationOutcome::RemovedOptionMismatch => {
            "removed"
        }
    }
}

fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn assemble(
    normalization: &EvidenceNormalizationSummary,
    grounding: &GroundingSummary,
    shape: CardShape,
) -> CardMetrics {
    let mut codes: BTreeMap<String, i64> = BTreeMap::new();
    for (code, count) in normalization
        .extra
        .moved_codes
        .iter()
        .chain(grounding.moved_codes.iter())
    {
        *codes.entry((*code).to_string()).or_insert(0) += to_i64(*count);
    }
    CardMetrics {
        option_count: to_i64(shape.option_count),
        claims_total: to_i64(normalization.claims_total),
        claims_grounded: to_i64(shape.claims_grounded),
        unverified_count: to_i64(normalization.moved + grounding.moved),
        unverified_overflow: to_i64(shape.unverified_overflow),
        evidence_dropped: to_i64(normalization.dropped_evidence + grounding.dropped_evidence),
        grounding_skipped: to_i64(grounding.grounding_skipped),
        recommendation_state: recommendation_state(normalization, grounding),
        codes,
        kinds: shape.kinds,
    }
}

fn is_rejected_container(evidence: &CardEvidence) -> bool {
    *evidence == evidence_rejected_card()
}

impl CardMetrics {
    pub fn from_block(
        block: &Value,
        normalization: &EvidenceNormalizationSummary,
        grounding: &GroundingSummary,
    ) -> Option<Self> {
        let kind = block_decision_kind(block)?;
        let shape = block_shape(block, kind != "form");
        Some(assemble(normalization, grounding, shape))
    }

    pub fn from_proposal(spec: &ActionProposalSpec) -> Self {
        let mut shape = CardShape {
            option_count: spec.options.len(),
            ..CardShape::default()
        };
        for option in &spec.options {
            shape.note_typed_claims(&option.impact);
            shape.note_typed_claims(&option.pros);
            shape.note_typed_claims(&option.cons);
        }
        if let Some(evidence) = spec.evidence.as_deref() {
            shape.unverified_overflow = evidence.unverified_overflow as usize;
            if let Some(recommendation) = &evidence.recommendation {
                for item in &recommendation.evidence {
                    shape.note_kind(&item.kind);
                }
            }
        }
        let mut metrics = assemble(
            &spec.evidence_summary,
            &spec.evidence_summary.extra.grounding,
            shape,
        );
        if spec.evidence.as_deref().is_some_and(is_rejected_container) {
            metrics.unverified_count = 1;
            metrics.unverified_overflow = 0;
            metrics.recommendation_state = "none";
            metrics.codes = BTreeMap::from([("evidence_rejected".to_string(), 1)]);
        }
        metrics
    }

    fn into_row(self, card_key: String, surface: &str, created_at: i64) -> DecisionCardMetricsRow {
        DecisionCardMetricsRow {
            card_key,
            surface: surface.to_string(),
            created_at,
            option_count: self.option_count,
            claims_total: self.claims_total,
            claims_grounded: self.claims_grounded,
            unverified_count: self.unverified_count,
            unverified_overflow: self.unverified_overflow,
            evidence_dropped: self.evidence_dropped,
            grounding_skipped: self.grounding_skipped,
            recommendation_state: self.recommendation_state.to_string(),
            codes: self.codes,
            kinds: self.kinds,
        }
    }
}

pub fn session_card_metrics(blocks: &SessionGenuiBlocks) -> Vec<(u64, CardMetrics)> {
    blocks
        .entries
        .iter()
        .zip(&blocks.stats)
        .filter_map(|(entry, stats)| {
            let fence_index = entry.get("fenceIndex").and_then(Value::as_u64)?;
            let block = entry.get("block")?;
            let metrics = CardMetrics::from_block(block, &stats.normalization, &stats.grounding)?;
            Some((fence_index, metrics))
        })
        .collect()
}

pub fn record_card_created(
    db: &DeskDb,
    enabled: bool,
    surface: &str,
    scope_id: &str,
    card_id: &str,
    metrics: CardMetrics,
) -> bool {
    if !enabled {
        return false;
    }
    let key = decision_card_key(surface, scope_id, card_id);
    let row = metrics.into_row(key, surface, now_millis());
    match db.insert_decision_card_metrics(&row) {
        Ok(inserted) => inserted,
        Err(err) => {
            eprintln!("decision metrics: creation record failed: {err}");
            false
        }
    }
}

pub fn record_session_cards(
    db: &DeskDb,
    enabled: bool,
    session_id: &str,
    item_id: &str,
    cards: Vec<(u64, CardMetrics)>,
) {
    for (fence_index, metrics) in cards {
        record_card_created(
            db,
            enabled,
            SURFACE_SESSION,
            session_id,
            &format!("{item_id}:{fence_index}"),
            metrics,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Selection {
    index: Option<usize>,
    recommended: Option<bool>,
}

fn record_selection(
    db: &DeskDb,
    surface: &str,
    scope_id: &str,
    card_id: &str,
    selection: Selection,
) -> bool {
    let key = decision_card_key(surface, scope_id, card_id);
    let recorded = db.record_decision_card_selection(
        &key,
        now_millis(),
        selection.index.map(to_i64),
        selection.recommended,
    );
    match recorded {
        Ok(updated) => updated,
        Err(err) => {
            eprintln!("decision metrics: selection record failed: {err}");
            false
        }
    }
}

#[derive(Default)]
struct OptionRef {
    id: String,
    name: String,
}

fn trimmed_non_empty(map: &Map<String, Value>, field: &str) -> Option<String> {
    map.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn block_options(block: &Value) -> Vec<OptionRef> {
    let Some(kind) = block_decision_kind(block) else {
        return Vec::new();
    };
    for path in GENUI_CONTAINER_PATHS {
        let Some(container) = container_ref(block, path) else {
            continue;
        };
        let Some(key) = resolve_genui_options_key(container, kind != "form") else {
            continue;
        };
        let Some(Value::Array(options)) = container.get(key) else {
            continue;
        };
        return options
            .iter()
            .map(|option| {
                let Some(option) = option.as_object() else {
                    return OptionRef::default();
                };
                let id = trimmed_non_empty(option, "id").unwrap_or_default();
                let name = trimmed_non_empty(option, "title")
                    .or_else(|| trimmed_non_empty(option, "label"))
                    .unwrap_or_else(|| id.clone());
                OptionRef { id, name }
            })
            .collect();
    }
    Vec::new()
}

fn block_recommended_option_id(block: &Value) -> Option<String> {
    GENUI_CONTAINER_PATHS.iter().find_map(|path| {
        let rec = container_ref(block, path)?
            .get("recommendation")?
            .as_object()?;
        trimmed_non_empty(rec, "optionId")
    })
}

fn selection_for_option(
    options: &[OptionRef],
    index: Option<usize>,
    recommended: Option<String>,
) -> Selection {
    let recommended = match (index, recommended) {
        (Some(i), Some(rec)) => options.get(i).map(|option| option.id == rec),
        _ => None,
    };
    Selection { index, recommended }
}

fn session_selection(preceding_item: &Value, text: &str) -> Option<(u64, Selection)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut entries: Vec<(u64, &Value)> = preceding_item
        .get("genuiBlocks")?
        .as_array()?
        .iter()
        .filter_map(|entry| Some((entry.get("fenceIndex")?.as_u64()?, entry.get("block")?)))
        .collect();
    entries.sort_by_key(|(fence_index, _)| *fence_index);
    entries.into_iter().find_map(|(fence_index, block)| {
        let options = block_options(block);
        let index = options
            .iter()
            .position(|option| !option.name.is_empty() && option.name == text)?;
        let selection =
            selection_for_option(&options, Some(index), block_recommended_option_id(block));
        Some((fence_index, selection))
    })
}

struct PrecedingItem {
    item_id: String,
    item: Value,
}

const PRECEDING_ASSISTANT_ITEM_SQL: &str =
    "SELECT id, CASE WHEN kind = 'assistant_message' THEN data END FROM items
     WHERE session_id = ?1
       AND position < (SELECT position FROM items WHERE session_id = ?1 AND id = ?2)
     ORDER BY position DESC
     LIMIT 1";

fn preceding_session_item(
    db: &DeskDb,
    session_id: &str,
    new_item_id: &str,
) -> Option<PrecedingItem> {
    let (item_id, raw) = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    PRECEDING_ASSISTANT_ITEM_SQL,
                    af_desk_db::rusqlite::params![session_id, new_item_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .optional()?)
        })
        .ok()??;
    let item = serde_json::from_str(&raw?).ok()?;
    Some(PrecedingItem { item_id, item })
}

pub fn record_session_selection(
    db: &DeskDb,
    enabled: bool,
    session_id: &str,
    new_item_id: &str,
    text: &str,
) -> bool {
    if !enabled {
        return false;
    }
    let Some(preceding) = preceding_session_item(db, session_id, new_item_id) else {
        return false;
    };
    let Some((fence_index, selection)) = session_selection(&preceding.item, text) else {
        return false;
    };
    record_selection(
        db,
        SURFACE_SESSION,
        session_id,
        &format!("{}:{fence_index}", preceding.item_id),
        selection,
    )
}

const SESSION_DECISION_ITEMS_SQL: &str = "SELECT id, data FROM items
     WHERE session_id = ?1 AND kind = 'assistant_message'
     ORDER BY position DESC
     LIMIT 200";

fn session_decision_card_keys(db: &DeskDb, session_id: &str) -> Vec<String> {
    let rows = db.with_conn(|conn| {
        let mut stmt = conn.prepare(SESSION_DECISION_ITEMS_SQL)?;
        let rows = stmt
            .query_map([session_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    });
    let Ok(rows) = rows else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for (item_id, raw) in rows {
        let Ok(item) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(entries) = item.get("genuiBlocks").and_then(Value::as_array) else {
            continue;
        };
        for entry in entries {
            let Some(fence_index) = entry.get("fenceIndex").and_then(Value::as_u64) else {
                continue;
            };
            let Some(block) = entry.get("block") else {
                continue;
            };
            if block_decision_kind(block).is_some() {
                keys.push(decision_card_key(
                    SURFACE_SESSION,
                    session_id,
                    &format!("{item_id}:{fence_index}"),
                ));
            }
        }
    }
    keys
}

pub fn record_session_revert(
    db: &DeskDb,
    enabled: bool,
    session_id: &str,
    target_cp_ms: i64,
) -> bool {
    if !enabled {
        return false;
    }
    let card_keys = session_decision_card_keys(db, session_id);
    let (card_key, already_reverted) =
        match db.latest_selected_decision_card_since(&card_keys, target_cp_ms) {
            Ok(Some(found)) => found,
            Ok(None) => return false,
            Err(err) => {
                eprintln!("decision metrics: revert lookup failed: {err}");
                return false;
            }
        };
    if already_reverted {
        return false;
    }
    match db.record_decision_card_revert(&card_key, now_millis()) {
        Ok(updated) => updated,
        Err(err) => {
            eprintln!("decision metrics: revert record failed: {err}");
            false
        }
    }
}

pub fn record_room_selection(
    db: &DeskDb,
    enabled: bool,
    room_id: &str,
    card: &Value,
    option_id: Option<&str>,
) -> bool {
    if !enabled {
        return false;
    }
    let Some(card_id) = card.get("cardId").and_then(Value::as_str) else {
        return false;
    };
    let option_ids: Vec<String> = card
        .get("optionsJson")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str::<Vec<Value>>(raw).ok())
        .unwrap_or_default()
        .iter()
        .map(|option| {
            option
                .get("optionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    let index = option_id.and_then(|id| option_ids.iter().position(|candidate| candidate == id));
    let recommended = card
        .get("evidenceJson")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|evidence| {
            evidence
                .get("recommendation")?
                .get("optionId")?
                .as_str()
                .map(ToString::to_string)
        });
    let recommended = match (index, recommended) {
        (Some(_), Some(rec)) => option_id.map(|id| id == rec),
        _ => None,
    };
    record_selection(
        db,
        SURFACE_ROOM,
        room_id,
        card_id,
        Selection { index, recommended },
    )
}

pub fn record_bot_selection(
    db: &DeskDb,
    enabled: bool,
    bot_id: &str,
    block_id: &str,
    block: &Value,
    values: &Value,
) -> bool {
    if !enabled {
        return false;
    }
    let options = block_options(block);
    let matches: Vec<usize> = values
        .as_object()
        .into_iter()
        .flat_map(Map::values)
        .filter_map(Value::as_str)
        .filter_map(|value| {
            (!value.is_empty())
                .then(|| options.iter().position(|option| option.id == value))
                .flatten()
        })
        .collect();
    let index = (matches.len() == 1).then(|| matches[0]);
    let selection = selection_for_option(&options, index, block_recommended_option_id(block));
    record_selection(db, SURFACE_BOT, bot_id, block_id, selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy_routing::redact_clean_text;
    use crate::decision_evidence::normalize_genui_block_agent_input;
    use crate::decision_grounding::FileLineGrounder;
    use crate::mcp_schema_compat::is_class_b_disabled_values;
    use serde_json::json;

    fn open_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db")
    }

    fn normalized(mut block: Value) -> (Value, EvidenceNormalizationSummary, GroundingSummary) {
        let normalization = normalize_genui_block_agent_input(&mut block, &redact_clean_text);
        let grounding = FileLineGrounder::new(None).ground_genui_block(&mut block);
        (block, normalization, grounding)
    }

    fn card_row(db: &DeskDb, key: &str) -> Option<(i64, Option<i64>, Option<i64>)> {
        db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT option_count, selected_index, selected_is_recommended
                 FROM decision_card_metrics WHERE card_key = ?1",
            )?;
            let mut rows = stmt.query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.next().transpose()?)
        })
        .expect("row")
    }

    fn row_count(db: &DeskDb) -> i64 {
        db.with_conn(|conn| {
            Ok(
                conn.query_row("SELECT COUNT(*) FROM decision_card_metrics", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .expect("count")
    }

    fn sample_metrics(options: i64) -> CardMetrics {
        CardMetrics {
            option_count: options,
            claims_total: 2,
            claims_grounded: 1,
            unverified_count: 1,
            unverified_overflow: 0,
            evidence_dropped: 1,
            grounding_skipped: 0,
            recommendation_state: "none",
            codes: BTreeMap::from([("no_evidence".to_string(), 1)]),
            kinds: BTreeMap::from([("link".to_string(), 1)]),
        }
    }

    #[test]
    fn t_met_key_is_a_fixed_truncated_sha256_of_nul_joined_parts() {
        assert_eq!(
            decision_card_key("session", "s1", "item-1:0"),
            "6b4c86a5ddae0b61460d738b82725ab5"
        );
        let key = decision_card_key("room", "r1", "c1");
        assert_eq!(key.len(), 32);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(key, decision_card_key("bot", "r1", "c1"));
        assert_ne!(key, decision_card_key("room", "r1c", "1"));
        assert_eq!(key, decision_card_key("room", "r1", "c1"));
    }

    #[test]
    fn t_met_off_injected_values_gate_every_record_function() {
        let enabled_for = |afdesk: Option<&str>, legacy: Option<&str>| {
            !is_class_b_disabled_values(afdesk, legacy)
        };
        assert!(!enabled_for(Some("1"), None));
        assert!(!enabled_for(None, Some("1")));
        assert!(enabled_for(None, None));
        let db = open_db();
        let off = enabled_for(Some("1"), None);
        let on = enabled_for(None, None);
        assert!(!record_card_created(
            &db,
            off,
            SURFACE_BOT,
            "b",
            "blk",
            sample_metrics(2)
        ));
        assert_eq!(row_count(&db), 0);
        assert!(record_card_created(
            &db,
            on,
            SURFACE_BOT,
            "b",
            "blk",
            sample_metrics(2)
        ));
        assert_eq!(row_count(&db), 1);
        let block = json!({ "kind": "choice_list", "options": [{ "id": "a", "title": "A" }] });
        assert!(!record_bot_selection(
            &db,
            off,
            "b",
            "blk",
            &block,
            &json!({ "pick": "a" })
        ));
        let key = decision_card_key(SURFACE_BOT, "b", "blk");
        assert_eq!(card_row(&db, &key).expect("row").1, None);
        assert!(record_bot_selection(
            &db,
            on,
            "b",
            "blk",
            &block,
            &json!({ "pick": "a" })
        ));
        assert_eq!(card_row(&db, &key).expect("row").1, Some(0));
        assert!(!record_session_selection(&db, off, "s", "i", "A"));
        assert!(!record_room_selection(&db, off, "r", &json!({}), Some("a")));
    }

    #[test]
    fn t_met_record_computes_counts_codes_and_kinds_from_the_final_card() {
        let (block, normalization, grounding) = normalized(json!({
            "kind": "choice_list",
            "options": [
                {
                    "id": "a", "title": "A",
                    "pros": [
                        { "text": "linked", "evidence": [{ "kind": "link", "url": "https://example.com/x" }] },
                        { "text": "bare" }
                    ],
                    "cons": [{ "text": "ghost", "evidence": [{ "kind": "file_line", "path": "src/ghost.rs", "line": 1 }] }]
                },
                { "id": "b", "title": "B" }
            ],
            "recommendation": { "optionId": "a", "reason": "r", "evidence": [{ "kind": "link", "url": "https://example.com/y" }] }
        }));
        let metrics = CardMetrics::from_block(&block, &normalization, &grounding).expect("metrics");
        assert_eq!(metrics.option_count, 2);
        assert_eq!(metrics.claims_total, 3);
        assert_eq!(metrics.claims_grounded, 1);
        assert_eq!(metrics.unverified_count, 2);
        assert_eq!(metrics.evidence_dropped, 1);
        assert_eq!(metrics.recommendation_state, "kept");
        assert_eq!(
            metrics.codes,
            BTreeMap::from([
                ("file_not_found".to_string(), 1),
                ("no_evidence".to_string(), 1)
            ])
        );
        assert_eq!(
            metrics.kinds,
            BTreeMap::from([("link".to_string(), 2)]),
            "claim evidence plus recommendation evidence, nothing from moved claims"
        );
    }

    #[test]
    fn t_met_record_counts_unverified_before_the_display_cap_and_skips_non_decision_blocks() {
        let pros: Vec<Value> = (0..3).map(|i| json!({ "text": format!("p{i}") })).collect();
        let options: Vec<Value> = (0..6)
            .map(|i| json!({ "id": format!("o{i}"), "title": format!("O{i}"), "pros": pros, "cons": pros, "impact": pros }))
            .collect();
        let (block, normalization, grounding) = normalized(json!({
            "kind": "choice_list", "options": options
        }));
        let metrics = CardMetrics::from_block(&block, &normalization, &grounding).expect("metrics");
        assert_eq!(metrics.unverified_count, 54);
        assert_eq!(metrics.unverified_overflow, 30);
        assert_eq!(metrics.codes.get("no_evidence"), Some(&54));
        assert_eq!(
            metrics.codes.values().sum::<i64>(),
            metrics.unverified_count
        );
        let metric_card = json!({ "kind": "metric_card", "options": [{ "id": "a" }] });
        assert!(
            CardMetrics::from_block(
                &metric_card,
                &EvidenceNormalizationSummary::default(),
                &GroundingSummary::default()
            )
            .is_none()
        );
    }

    #[test]
    fn t_met_record_rejected_evidence_is_counted_as_evidence_rejected() {
        let claims: Vec<Value> = (0..4).map(|i| json!({ "text": format!("c{i}") })).collect();
        let (block, normalization, grounding) = normalized(json!({
            "kind": "choice_list",
            "options": [{ "id": "a", "title": "A", "pros": claims }]
        }));
        let metrics = CardMetrics::from_block(&block, &normalization, &grounding).expect("metrics");
        assert_eq!(metrics.codes.get("evidence_rejected"), Some(&1));
        assert_eq!(metrics.unverified_count, 1);
        assert_eq!(metrics.claims_grounded, 0);
    }

    #[test]
    fn t_met_record_persists_only_counts_and_closed_keys() {
        let db = open_db();
        let secret = "sentinel-claim-text-92f1";
        let (block, normalization, grounding) = normalized(json!({
            "kind": "choice_list", "title": "sentinel-title-77aa",
            "options": [{
                "id": "sentinel-option-id", "title": "sentinel-option-title",
                "pros": [{ "text": secret, "evidence": [{ "kind": "link", "url": "https://sentinel.example/path" }] }]
            }]
        }));
        let metrics = CardMetrics::from_block(&block, &normalization, &grounding).expect("metrics");
        assert!(record_card_created(
            &db,
            true,
            SURFACE_SESSION,
            "sentinel-session",
            "sentinel-item:0",
            metrics
        ));
        let dump: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT json_object('k', card_key, 's', surface, 'c', codes_json, 'n', kinds_json, 'r', recommendation_state) FROM decision_card_metrics",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("dump");
        for forbidden in ["sentinel", "example"] {
            assert!(!dump.contains(forbidden), "{dump}");
        }
        assert!(dump.contains("link"), "{dump}");
    }

    #[test]
    fn t_met_select_session_matches_trimmed_option_name_on_the_preceding_item() {
        let preceding = json!({
            "id": "item-1",
            "genuiBlocks": [
                { "fenceIndex": 3, "blockId": "item-1:3", "block": {
                    "kind": "choice_list",
                    "options": [{ "id": "x", "title": "Shared" }, { "id": "y", "title": "Other" }],
                    "recommendation": { "optionId": "y", "reason": "r" }
                } },
                { "fenceIndex": 1, "blockId": "item-1:1", "block": {
                    "kind": "choice_list",
                    "options": [{ "id": "p", "label": "Shared" }, { "id": "q" }],
                    "recommendation": { "optionId": "p", "reason": "r" }
                } }
            ]
        });
        let (fence, selection) = session_selection(&preceding, "  Shared \n").expect("selection");
        assert_eq!(fence, 1, "lowest fenceIndex wins when two blocks match");
        assert_eq!(selection.index, Some(0));
        assert_eq!(selection.recommended, Some(true));
        let (fence, selection) = session_selection(&preceding, "Other").expect("selection");
        assert_eq!((fence, selection.index), (3, Some(1)));
        assert_eq!(selection.recommended, Some(true));
        let (_, by_id) = session_selection(&preceding, "q").expect("id is the last fallback");
        assert_eq!(by_id.index, Some(1));
        assert_eq!(by_id.recommended, Some(false));
        assert!(session_selection(&preceding, "something else").is_none());
        assert!(session_selection(&preceding, "   ").is_none());
        assert!(session_selection(&json!({ "id": "plain" }), "Shared").is_none());
    }

    #[test]
    fn t_met_select_session_ignores_form_blocks_and_nameless_options() {
        let preceding = json!({
            "genuiBlocks": [
                { "fenceIndex": 0, "block": { "kind": "form", "options": [{ "id": "x", "title": "Shared" }] } },
                { "fenceIndex": 1, "block": { "kind": "choice_list", "options": [{}, { "id": "b" }] } }
            ]
        });
        assert!(session_selection(&preceding, "Shared").is_none());
        assert_eq!(
            session_selection(&preceding, "b").map(|(fence, s)| (fence, s.index)),
            Some((1, Some(1)))
        );
    }

    fn room_spec_args() -> Value {
        json!({
            "reason": "Pick next",
            "options": [{ "optionId": "opt-1", "actionKind": "dismiss", "label": "Save",
                          "pros": [{ "text": "1" }, { "text": "2" }, { "text": "3" }, { "text": "4" }] }]
        })
    }

    #[test]
    fn t_met_record_room_shrunk_evidence_is_counted_as_evidence_rejected() {
        let spec = crate::agy_routing::validate_action_proposal_with_mode(
            &room_spec_args(),
            crate::decision_evidence::EvidenceStrictness::ShrinkEvidence,
        )
        .expect("shrunk spec");
        let metrics = CardMetrics::from_proposal(&spec);
        assert_eq!(metrics.unverified_count, 1);
        assert_eq!(metrics.codes.get("evidence_rejected"), Some(&1));
        assert_eq!(metrics.codes.len(), 1);
        assert_eq!(metrics.recommendation_state, "none");
    }

    #[test]
    fn t_met_record_room_oversize_replacement_overrides_stale_grounding_counts() {
        let mut spec = crate::agy_routing::validate_action_proposal_with_mode(
            &json!({
                "reason": "Pick next",
                "options": [{ "optionId": "opt-1", "actionKind": "dismiss", "label": "Save",
                              "pros": [{ "text": "Backed", "evidence": [{ "kind": "file_line", "path": "missing.rs", "line": 1 }] }] }]
            }),
            crate::decision_evidence::EvidenceStrictness::ShrinkEvidence,
        )
        .expect("spec");
        let oversize = (0..24)
            .map(|i| crate::decision_evidence::UnverifiedItem {
                text: "x".repeat(1000 + i),
                option_id: None,
                field: None,
                origin: "agent".to_string(),
                code: None,
            })
            .collect();
        spec.evidence = Some(Box::new(CardEvidence {
            unverified: oversize,
            ..CardEvidence::default()
        }));
        FileLineGrounder::new(None).ground_action_proposal(&mut spec);
        assert!(spec.evidence.as_deref().is_some_and(is_rejected_container));
        let metrics = CardMetrics::from_proposal(&spec);
        assert_eq!(metrics.unverified_count, 1);
        assert_eq!(
            metrics.codes,
            BTreeMap::from([("evidence_rejected".to_string(), 1)])
        );
        assert_eq!(metrics.recommendation_state, "none");
        assert_eq!(metrics.unverified_overflow, 0);
    }

    #[test]
    fn t_met_select_preceding_item_query_uses_the_position_index_without_scans() {
        let db = open_db();
        let plan = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(&format!(
                    "EXPLAIN QUERY PLAN {PRECEDING_ASSISTANT_ITEM_SQL}"
                ))?;
                let rows = stmt
                    .query_map(["s", "i"], |r| r.get::<_, String>(3))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows.join(" | "))
            })
            .expect("plan");
        assert!(plan.contains("SEARCH items USING"), "{plan}");
        assert!(plan.contains("items_session_position"), "{plan}");
        assert!(!plan.contains("SCAN"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }

    #[test]
    fn t_met_select_bot_index_counts_against_the_original_options_array() {
        let db = open_db();
        let block = json!({
            "kind": "choice_list",
            "options": [{ "title": "X" }, { "id": "b", "title": "B" }]
        });
        assert!(record_card_created(
            &db,
            true,
            SURFACE_BOT,
            "bot-1",
            "blk-x",
            sample_metrics(2)
        ));
        assert!(record_bot_selection(
            &db,
            true,
            "bot-1",
            "blk-x",
            &block,
            &json!({ "choice": "b" })
        ));
        let row = card_row(&db, &decision_card_key(SURFACE_BOT, "bot-1", "blk-x")).expect("row");
        assert_eq!(row.1, Some(1));
    }

    #[test]
    fn t_met_select_bot_requires_exactly_one_option_id_value() {
        let db = open_db();
        let block = json!({
            "kind": "choice_list",
            "content": { "options": [{ "id": "a", "title": "A" }, { "id": "b", "title": "B" }],
                         "recommendation": { "optionId": "b", "reason": "r" } }
        });
        for (idx, (values, expected_index, expected_rec)) in [
            (
                json!({ "choice": "b", "note": "free text" }),
                Some(1),
                Some(1),
            ),
            (json!({ "choice": "a", "other": "b" }), None, None),
            (json!({ "note": "nothing matches" }), None, None),
            (json!({ "choice": "a" }), Some(0), Some(0)),
        ]
        .into_iter()
        .enumerate()
        {
            let block_id = format!("blk-{idx}");
            assert!(record_card_created(
                &db,
                true,
                SURFACE_BOT,
                "bot-1",
                &block_id,
                sample_metrics(2)
            ));
            assert!(record_bot_selection(
                &db, true, "bot-1", &block_id, &block, &values
            ));
            let row =
                card_row(&db, &decision_card_key(SURFACE_BOT, "bot-1", &block_id)).expect("row");
            assert_eq!(row.1, expected_index, "{values}");
            assert_eq!(row.2, expected_rec, "{values}");
        }
    }

    #[test]
    fn t_met_select_only_the_first_selection_counts() {
        let db = open_db();
        let block = json!({ "kind": "choice_list", "options": [{ "id": "a" }, { "id": "b" }] });
        assert!(record_card_created(
            &db,
            true,
            SURFACE_BOT,
            "bot-1",
            "blk",
            sample_metrics(2)
        ));
        assert!(record_bot_selection(
            &db,
            true,
            "bot-1",
            "blk",
            &block,
            &json!({ "c": "a" })
        ));
        assert!(!record_bot_selection(
            &db,
            true,
            "bot-1",
            "blk",
            &block,
            &json!({ "c": "b" })
        ));
        let row = card_row(&db, &decision_card_key(SURFACE_BOT, "bot-1", "blk")).expect("row");
        assert_eq!(row.1, Some(0));
    }

    #[test]
    fn t_met_route_room_uses_option_id_position_and_recommendation_from_the_card() {
        let db = open_db();
        let card = json!({
            "cardId": "card-1",
            "optionsJson": "[{\"optionId\":\"x\"},{\"optionId\":\"y\"}]",
            "evidenceJson": "{\"recommendation\":{\"optionId\":\"y\",\"reason\":\"r\",\"evidence\":[]}}"
        });
        assert!(record_card_created(
            &db,
            true,
            SURFACE_ROOM,
            "room-1",
            "card-1",
            sample_metrics(2)
        ));
        assert!(record_room_selection(&db, true, "room-1", &card, Some("x")));
        let row = card_row(&db, &decision_card_key(SURFACE_ROOM, "room-1", "card-1")).expect("row");
        assert_eq!((row.1, row.2), (Some(0), Some(0)));

        let unknown = json!({ "cardId": "card-2", "optionsJson": "[{\"optionId\":\"x\"}]", "evidenceJson": "{}" });
        assert!(record_card_created(
            &db,
            true,
            SURFACE_ROOM,
            "room-1",
            "card-2",
            sample_metrics(1)
        ));
        assert!(record_room_selection(
            &db,
            true,
            "room-1",
            &unknown,
            Some("nope")
        ));
        let row = card_row(&db, &decision_card_key(SURFACE_ROOM, "room-1", "card-2")).expect("row");
        assert_eq!((row.1, row.2), (None, None));
    }
}
