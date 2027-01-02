use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use af_desk_db_core::{DbError, DbHandle};

const DECISION_METRIC_SURFACES: [&str; 3] = ["session", "bot", "room"];
const DECISION_METRIC_RECOMMENDATION_STATES: [&str; 3] = ["none", "kept", "removed"];
const DECISION_METRIC_CODES: [&str; 7] = [
    "no_evidence",
    "invalid_evidence",
    "option_mismatch",
    "evidence_rejected",
    "file_not_found",
    "line_out_of_range",
    "quote_not_found",
];
const DECISION_METRIC_KINDS: [&str; 6] = [
    "file_line",
    "command_output",
    "measured_value",
    "link",
    "conversation_ref",
    "other",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionCardMetricsRow {
    pub card_key: String,
    pub surface: String,
    pub created_at: i64,
    pub option_count: i64,
    pub claims_total: i64,
    pub claims_grounded: i64,
    pub unverified_count: i64,
    pub unverified_overflow: i64,
    pub evidence_dropped: i64,
    pub grounding_skipped: i64,
    pub recommendation_state: String,
    pub codes: BTreeMap<String, i64>,
    pub kinds: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecisionMetricsSummary {
    pub card_count: i64,
    pub option_count_total: i64,
    pub claims_total: i64,
    pub claims_grounded: i64,
    pub unverified_count: i64,
    pub unverified_overflow_total: i64,
    pub evidence_dropped: i64,
    pub grounding_skipped_count: i64,
    pub recommendation_kept_count: i64,
    pub recommendation_removed_count: i64,
    pub codes: BTreeMap<String, i64>,
    pub kinds: BTreeMap<String, i64>,
    pub selected_count: i64,
    pub selected_index_counts: BTreeMap<i64, i64>,
    pub recommended_selected_count: i64,
    pub recommended_match_count: i64,
    pub reverted_count: i64,
}

fn invalid(code: &'static str, message: String) -> DbError {
    DbError::InvalidInput { code, message }
}

fn validate_row(row: &DecisionCardMetricsRow) -> Result<(), DbError> {
    if row.card_key.trim().is_empty() {
        return Err(invalid(
            "invalid_card_key",
            "card_key must not be empty".to_string(),
        ));
    }
    if !DECISION_METRIC_SURFACES.contains(&row.surface.as_str()) {
        return Err(invalid(
            "invalid_surface",
            format!("Unsupported decision metric surface: {}", row.surface),
        ));
    }
    if !DECISION_METRIC_RECOMMENDATION_STATES.contains(&row.recommendation_state.as_str()) {
        return Err(invalid(
            "invalid_recommendation_state",
            format!(
                "Unsupported recommendation state: {}",
                row.recommendation_state
            ),
        ));
    }
    let counts = [
        row.option_count,
        row.claims_total,
        row.claims_grounded,
        row.unverified_count,
        row.unverified_overflow,
        row.evidence_dropped,
        row.grounding_skipped,
    ];
    if counts.iter().any(|n| *n < 0)
        || row.codes.values().any(|n| *n < 0)
        || row.kinds.values().any(|n| *n < 0)
    {
        return Err(invalid(
            "invalid_metric_count",
            "decision metric counts must not be negative".to_string(),
        ));
    }
    if let Some(key) = row
        .codes
        .keys()
        .find(|k| !DECISION_METRIC_CODES.contains(&k.as_str()))
    {
        return Err(invalid(
            "invalid_metric_code",
            format!("Unsupported decision metric code key: {key}"),
        ));
    }
    if let Some(key) = row
        .kinds
        .keys()
        .find(|k| !DECISION_METRIC_KINDS.contains(&k.as_str()))
    {
        return Err(invalid(
            "invalid_metric_kind",
            format!("Unsupported decision metric kind key: {key}"),
        ));
    }
    Ok(())
}

fn sum_codes_json(
    conn: &Connection,
    since_ms: Option<i64>,
    surface: Option<&str>,
) -> Result<BTreeMap<String, i64>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT j.key, COALESCE(SUM(j.value), 0)
         FROM decision_card_metrics m, json_each(m.codes_json) j
         WHERE (?1 IS NULL OR m.created_at >= ?1)
           AND (?2 IS NULL OR m.surface = ?2)
         GROUP BY j.key",
    )?;
    let rows = stmt
        .query_map(params![since_ms, surface], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(rows)
}

fn sum_kinds_json(
    conn: &Connection,
    since_ms: Option<i64>,
    surface: Option<&str>,
) -> Result<BTreeMap<String, i64>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT j.key, COALESCE(SUM(j.value), 0)
         FROM decision_card_metrics m, json_each(m.kinds_json) j
         WHERE (?1 IS NULL OR m.created_at >= ?1)
           AND (?2 IS NULL OR m.surface = ?2)
         GROUP BY j.key",
    )?;
    let rows = stmt
        .query_map(params![since_ms, surface], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(rows)
}

fn count_selected_indices(
    conn: &Connection,
    since_ms: Option<i64>,
    surface: Option<&str>,
) -> Result<BTreeMap<i64, i64>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT m.selected_index, COUNT(*)
         FROM decision_card_metrics m
         WHERE m.selected_index IS NOT NULL
           AND (?1 IS NULL OR m.created_at >= ?1)
           AND (?2 IS NULL OR m.surface = ?2)
         GROUP BY m.selected_index",
    )?;
    let rows = stmt
        .query_map(params![since_ms, surface], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(rows)
}

pub trait DecisionMetricsExt {
    fn insert_decision_card_metrics(&self, row: &DecisionCardMetricsRow) -> Result<bool, DbError>;
    fn record_decision_card_selection(
        &self,
        card_key: &str,
        selected_at: i64,
        selected_index: Option<i64>,
        selected_is_recommended: Option<bool>,
    ) -> Result<bool, DbError>;
    fn latest_selected_decision_card_since(
        &self,
        card_keys: &[String],
        since_ms: i64,
    ) -> Result<Option<(String, bool)>, DbError>;
    fn record_decision_card_revert(
        &self,
        card_key: &str,
        reverted_at: i64,
    ) -> Result<bool, DbError>;
    fn decision_metrics_summary(
        &self,
        since_ms: Option<i64>,
        surface: Option<&str>,
    ) -> Result<DecisionMetricsSummary, DbError>;
}

impl DecisionMetricsExt for DbHandle {
    fn insert_decision_card_metrics(&self, row: &DecisionCardMetricsRow) -> Result<bool, DbError> {
        validate_row(row)?;
        let codes_json = serde_json::to_string(&row.codes)?;
        let kinds_json = serde_json::to_string(&row.kinds)?;
        self.with_conn(|conn| {
            let inserted = conn.execute(
                "INSERT INTO decision_card_metrics (
                    card_key, surface, created_at, option_count, claims_total, claims_grounded,
                    unverified_count, unverified_overflow, evidence_dropped, grounding_skipped,
                    recommendation_state, codes_json, kinds_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(card_key) DO NOTHING",
                params![
                    row.card_key,
                    row.surface,
                    row.created_at,
                    row.option_count,
                    row.claims_total,
                    row.claims_grounded,
                    row.unverified_count,
                    row.unverified_overflow,
                    row.evidence_dropped,
                    row.grounding_skipped,
                    row.recommendation_state,
                    codes_json,
                    kinds_json,
                ],
            )?;
            Ok(inserted == 1)
        })
    }

    fn record_decision_card_selection(
        &self,
        card_key: &str,
        selected_at: i64,
        selected_index: Option<i64>,
        selected_is_recommended: Option<bool>,
    ) -> Result<bool, DbError> {
        if selected_index.is_none() && selected_is_recommended.is_some() {
            return Err(invalid(
                "invalid_selection",
                "selected_is_recommended requires selected_index".to_string(),
            ));
        }
        if selected_index.is_some_and(|i| i < 0) {
            return Err(invalid(
                "invalid_selected_index",
                "selected_index must not be negative".to_string(),
            ));
        }
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE decision_card_metrics
                 SET selected_at = ?2, selected_index = ?3, selected_is_recommended = ?4
                 WHERE card_key = ?1 AND selected_at IS NULL",
                params![
                    card_key,
                    selected_at,
                    selected_index,
                    selected_is_recommended.map(i64::from),
                ],
            )?;
            Ok(updated == 1)
        })
    }

    fn latest_selected_decision_card_since(
        &self,
        card_keys: &[String],
        since_ms: i64,
    ) -> Result<Option<(String, bool)>, DbError> {
        if card_keys.is_empty() {
            return Ok(None);
        }
        let keys_json = serde_json::to_string(card_keys)?;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT card_key, (reverted_at IS NOT NULL)
                 FROM decision_card_metrics
                 WHERE card_key IN (SELECT value FROM json_each(?1))
                   AND selected_at IS NOT NULL
                   AND selected_at >= ?2
                 ORDER BY selected_at DESC, rowid DESC
                 LIMIT 1",
            )?;
            let mut rows = stmt.query_map(params![keys_json, since_ms], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })?;
            Ok(rows.next().transpose()?)
        })
    }

    fn record_decision_card_revert(
        &self,
        card_key: &str,
        reverted_at: i64,
    ) -> Result<bool, DbError> {
        if card_key.trim().is_empty() {
            return Err(invalid(
                "invalid_card_key",
                "card_key must not be empty".to_string(),
            ));
        }
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE decision_card_metrics
                 SET reverted_at = ?2
                 WHERE card_key = ?1
                   AND selected_at IS NOT NULL
                   AND reverted_at IS NULL",
                params![card_key, reverted_at],
            )?;
            Ok(updated == 1)
        })
    }

    fn decision_metrics_summary(
        &self,
        since_ms: Option<i64>,
        surface: Option<&str>,
    ) -> Result<DecisionMetricsSummary, DbError> {
        if let Some(s) = surface
            && !DECISION_METRIC_SURFACES.contains(&s)
        {
            return Err(invalid(
                "invalid_surface",
                format!("Unsupported decision metric surface: {s}"),
            ));
        }
        self.with_conn(|conn| {
            let mut summary = conn.query_row(
                "SELECT COUNT(*),
                        COALESCE(SUM(m.option_count), 0),
                        COALESCE(SUM(m.claims_total), 0),
                        COALESCE(SUM(m.claims_grounded), 0),
                        COALESCE(SUM(m.unverified_count), 0),
                        COALESCE(SUM(m.unverified_overflow), 0),
                        COALESCE(SUM(m.evidence_dropped), 0),
                        COALESCE(SUM(m.grounding_skipped), 0),
                        COALESCE(SUM(m.recommendation_state = 'kept'), 0),
                        COALESCE(SUM(m.recommendation_state = 'removed'), 0),
                        COALESCE(SUM(m.selected_at IS NOT NULL), 0),
                        COALESCE(SUM(m.selected_is_recommended IS NOT NULL), 0),
                        COALESCE(SUM(m.selected_is_recommended = 1), 0),
                        COALESCE(SUM(m.reverted_at IS NOT NULL), 0)
                 FROM decision_card_metrics m
                 WHERE (?1 IS NULL OR m.created_at >= ?1)
                   AND (?2 IS NULL OR m.surface = ?2)",
                params![since_ms, surface],
                |r| {
                    Ok(DecisionMetricsSummary {
                        card_count: r.get(0)?,
                        option_count_total: r.get(1)?,
                        claims_total: r.get(2)?,
                        claims_grounded: r.get(3)?,
                        unverified_count: r.get(4)?,
                        unverified_overflow_total: r.get(5)?,
                        evidence_dropped: r.get(6)?,
                        grounding_skipped_count: r.get(7)?,
                        recommendation_kept_count: r.get(8)?,
                        recommendation_removed_count: r.get(9)?,
                        selected_count: r.get(10)?,
                        recommended_selected_count: r.get(11)?,
                        recommended_match_count: r.get(12)?,
                        reverted_count: r.get(13)?,
                        ..DecisionMetricsSummary::default()
                    })
                },
            )?;
            summary.codes = sum_codes_json(conn, since_ms, surface)?;
            summary.kinds = sum_kinds_json(conn, since_ms, surface)?;
            summary.selected_index_counts = count_selected_indices(conn, since_ms, surface)?;
            Ok(summary)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_metrics_round_trips_on_in_memory_handle() {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch(
            "CREATE TABLE decision_card_metrics (
                card_key TEXT PRIMARY KEY,
                surface TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                option_count INTEGER NOT NULL,
                claims_total INTEGER NOT NULL,
                claims_grounded INTEGER NOT NULL,
                unverified_count INTEGER NOT NULL,
                unverified_overflow INTEGER NOT NULL,
                evidence_dropped INTEGER NOT NULL,
                grounding_skipped INTEGER NOT NULL,
                recommendation_state TEXT NOT NULL,
                codes_json TEXT NOT NULL,
                kinds_json TEXT NOT NULL,
                selected_at INTEGER,
                selected_index INTEGER,
                selected_is_recommended INTEGER,
                reverted_at INTEGER
            );",
        )
        .expect("schema");
        let handle = DbHandle::new(conn, None);
        let row = DecisionCardMetricsRow {
            card_key: "card-1".to_string(),
            surface: "session".to_string(),
            created_at: 1000,
            option_count: 2,
            claims_total: 3,
            claims_grounded: 2,
            unverified_count: 1,
            unverified_overflow: 0,
            evidence_dropped: 0,
            grounding_skipped: 0,
            recommendation_state: "kept".to_string(),
            codes: BTreeMap::from([("no_evidence".to_string(), 1)]),
            kinds: BTreeMap::from([("file_line".to_string(), 2)]),
        };
        assert!(handle.insert_decision_card_metrics(&row).expect("insert"));
        assert!(!handle.insert_decision_card_metrics(&row).expect("dup"));
        assert!(
            handle
                .record_decision_card_selection("card-1", 1050, Some(0), Some(true))
                .expect("select")
        );
        let summary = handle
            .decision_metrics_summary(Some(500), Some("session"))
            .expect("summary");
        assert_eq!(summary.card_count, 1);
        assert_eq!(summary.selected_count, 1);
        assert_eq!(summary.recommended_match_count, 1);
        assert_eq!(summary.codes.get("no_evidence"), Some(&1));
        assert_eq!(summary.kinds.get("file_line"), Some(&2));
    }
}
