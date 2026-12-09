use af_desk_db::DbError;
use af_desk_db::DeskDb;
use af_desk_db::decision_metrics::DecisionMetricsSummary;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::json_response_opts;

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path != "/decision-metrics/summary" {
        return None;
    }
    let enabled = crate::decision_metrics::is_enabled();
    let raw_query = ctx.raw_query.map(ToString::to_string);
    let res = run_db(ctx.db, move |db| {
        summary_payload(db, enabled, raw_query.as_deref())
    })
    .await;
    Some(match res {
        Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, ctx),
    })
}

pub(crate) fn summary_payload(
    db: &DeskDb,
    enabled: bool,
    raw_query: Option<&str>,
) -> Result<Value, DbError> {
    if !enabled {
        return Err(DbError::NotFound {
            code: "decision_metrics_disabled",
            message: "Decision metrics are disabled".to_string(),
        });
    }
    let query = parse_query_map(raw_query);
    let since = match query
        .get("since")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(raw.parse::<i64>().map_err(|_| DbError::InvalidInput {
            code: "invalid_since",
            message: "since must be an integer millisecond timestamp".to_string(),
        })?),
        None => None,
    };
    let surface = query
        .get("surface")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    if let Some(s) = surface
        && !matches!(s, "session" | "bot" | "room")
    {
        return Err(DbError::InvalidInput {
            code: "invalid_surface",
            message: "surface must be one of: session, bot, room".to_string(),
        });
    }
    let summary = db.decision_metrics_summary(since, surface)?;
    Ok(summary_json(&summary))
}

fn ratio(numerator: i64, denominator: i64) -> Value {
    if denominator <= 0 {
        Value::Null
    } else {
        json!(numerator as f64 / denominator as f64)
    }
}

fn summary_json(summary: &DecisionMetricsSummary) -> Value {
    let kinds_total: i64 = summary.kinds.values().sum();
    let command_output = summary.kinds.get("command_output").copied().unwrap_or(0);
    json!({
        "cardCount": summary.card_count,
        "claimsTotal": summary.claims_total,
        "claimsGrounded": summary.claims_grounded,
        "unverifiedCount": summary.unverified_count,
        "unverifiedPerCard": ratio(summary.unverified_count, summary.card_count),
        "evidenceDropped": summary.evidence_dropped,
        "codes": summary.codes,
        "kinds": summary.kinds,
        "kindsTotal": kinds_total,
        "commandOutputCount": command_output,
        "commandOutputRatio": ratio(command_output, kinds_total),
        "selectedCount": summary.selected_count,
        "recommendedSelectedCount": summary.recommended_selected_count,
        "recommendedMatchCount": summary.recommended_match_count,
        "recommendedMatchRate": ratio(
            summary.recommended_match_count,
            summary.recommended_selected_count
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_desk_db::decision_metrics::DecisionCardMetricsRow;
    use std::collections::BTreeMap;

    fn row(key: &str, surface: &str, created_at: i64, unverified: i64) -> DecisionCardMetricsRow {
        DecisionCardMetricsRow {
            card_key: key.to_string(),
            surface: surface.to_string(),
            created_at,
            option_count: 2,
            claims_total: 4,
            claims_grounded: 3,
            unverified_count: unverified,
            unverified_overflow: 0,
            evidence_dropped: 1,
            grounding_skipped: 0,
            recommendation_state: "kept".to_string(),
            codes: BTreeMap::from([("file_not_found".to_string(), unverified)]),
            kinds: BTreeMap::from([
                ("command_output".to_string(), 1),
                ("file_line".to_string(), 3),
            ]),
        }
    }

    fn seeded() -> DeskDb {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        for r in [
            row("k1", "session", 100, 1),
            row("k2", "room", 200, 3),
            row("k3", "session", 300, 2),
        ] {
            assert!(db.insert_decision_card_metrics(&r).expect("insert"));
        }
        assert!(
            db.record_decision_card_selection("k1", 150, Some(0), Some(true))
                .expect("select")
        );
        assert!(
            db.record_decision_card_selection("k3", 350, Some(1), Some(false))
                .expect("select")
        );
        assert!(
            db.record_decision_card_selection("k2", 250, None, None)
                .expect("select")
        );
        db
    }

    #[test]
    fn t_met_api_aggregates_seeded_rows_with_filters() {
        let db = seeded();
        let all = summary_payload(&db, true, None).expect("all");
        assert_eq!(all["cardCount"], 3);
        assert_eq!(all["claimsTotal"], 12);
        assert_eq!(all["claimsGrounded"], 9);
        assert_eq!(all["unverifiedCount"], 6);
        assert_eq!(all["unverifiedPerCard"], 2.0);
        assert_eq!(all["codes"]["file_not_found"], 6);
        assert_eq!(all["kinds"]["file_line"], 9);
        assert_eq!(all["kindsTotal"], 12);
        assert_eq!(all["commandOutputCount"], 3);
        assert_eq!(all["commandOutputRatio"], 0.25);
        assert_eq!(all["selectedCount"], 3);
        assert_eq!(all["recommendedSelectedCount"], 2);
        assert_eq!(all["recommendedMatchCount"], 1);
        assert_eq!(all["recommendedMatchRate"], 0.5);

        let sessions = summary_payload(&db, true, Some("surface=session")).expect("session");
        assert_eq!(sessions["cardCount"], 2);
        let recent = summary_payload(&db, true, Some("since=250&surface=session")).expect("since");
        assert_eq!(recent["cardCount"], 1);
        assert_eq!(recent["unverifiedCount"], 2);

        let empty = summary_payload(&db, true, Some("since=9999")).expect("empty");
        assert_eq!(empty["cardCount"], 0);
        assert_eq!(empty["codes"], json!({}));
        assert_eq!(empty["unverifiedPerCard"], Value::Null);
        assert_eq!(empty["recommendedMatchRate"], Value::Null);
    }

    #[test]
    fn t_met_api_rejects_bad_queries_and_reports_disabled_as_not_found() {
        let db = seeded();
        for (query, code) in [
            ("since=abc", "invalid_since"),
            ("since=1.5", "invalid_since"),
            ("surface=pm", "invalid_surface"),
        ] {
            match summary_payload(&db, true, Some(query)) {
                Err(DbError::InvalidInput { code: got, .. }) => assert_eq!(got, code, "{query}"),
                other => panic!("{query}: {other:?}"),
            }
        }
        match summary_payload(&db, false, None) {
            Err(DbError::NotFound { code, .. }) => assert_eq!(code, "decision_metrics_disabled"),
            other => panic!("{other:?}"),
        }
    }
}
