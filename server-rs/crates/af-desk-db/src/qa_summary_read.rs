use std::collections::BTreeSet;

use af_skill_bundle::qa_summary::{
    QaAttemptInput, QaAttemptState, QaPlatform, QaRequestInput, QaRequestState, QaRequestSummary,
    QaTestResultInput, QaVerdict, assert_safe_qa_request_id, build_qa_request_summary,
};
use rusqlite::{Connection, OptionalExtension, ToSql};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};

/// Observable query counters used to verify scoped denial performs zero attempt/artifact queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedQaQueryStats {
    pub attempts_queries: usize,
    pub artifacts_queries: usize,
}

fn resolve_canonical_bot_id_opt(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<String>, DbError> {
    conn.query_row(
        "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 LIMIT 1",
        [bot_id],
        |r| r.get(0),
    )
    .optional()
    .map_err(DbError::from)
}

/// Parses a capability scope JSON object against currently registered active project IDs.
pub fn parse_project_scope(scope_json: &str, registered: &BTreeSet<String>) -> BTreeSet<String> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(scope_json) else {
        return BTreeSet::new();
    };
    let mut allowed = BTreeSet::new();
    if map.get("allRegistered").and_then(Value::as_bool) == Some(true) {
        allowed.extend(registered.iter().cloned());
        return allowed;
    }
    if let Some(pid) = map.get("projectId").and_then(Value::as_str)
        && registered.contains(pid)
    {
        allowed.insert(pid.to_string());
    }
    if let Some(arr) = map.get("projectIds").and_then(Value::as_array) {
        for item in arr {
            if let Some(pid) = item.as_str()
                && registered.contains(pid)
            {
                allowed.insert(pid.to_string());
            }
        }
    }
    allowed
}

/// Computes `(capability scope) intersect (currently registered active projects)` on every call.
pub fn resolve_bot_capability_readable_project_ids(
    conn: &Connection,
    bot_id: &str,
    capability: &str,
) -> Result<BTreeSet<String>, DbError> {
    let mut registered = BTreeSet::new();
    {
        let mut stmt = conn.prepare("SELECT id FROM projects WHERE archived_at IS NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows {
            registered.insert(row?);
        }
    }
    if registered.is_empty() {
        return Ok(BTreeSet::new());
    }

    let Some(canonical_bot_id) = resolve_canonical_bot_id_opt(conn, bot_id)? else {
        return Ok(BTreeSet::new());
    };

    let mut readable = BTreeSet::new();
    let mut stmt = conn.prepare(
        "SELECT scope_json FROM bot_capabilities WHERE bot_id = ?1 AND capability = ?2",
    )?;
    let rows = stmt.query_map([canonical_bot_id.as_str(), capability], |r| {
        r.get::<_, String>(0)
    })?;
    for row in rows {
        let scope_json = row?;
        readable.extend(parse_project_scope(&scope_json, &registered));
    }
    Ok(readable)
}

/// Computes `(qa.read scope) intersect (currently registered active projects)` on every call.
pub fn resolve_bot_qa_readable_project_ids(
    conn: &Connection,
    bot_id: &str,
) -> Result<BTreeSet<String>, DbError> {
    resolve_bot_capability_readable_project_ids(conn, bot_id, "qa.read")
}

pub(crate) fn parse_required_platforms(raw_json: &str) -> Vec<QaPlatform> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .filter_map(QaPlatform::parse)
        .collect()
}

fn parse_string_list(raw_json: Option<&str>) -> Vec<String> {
    let Some(raw) = raw_json else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect()
}

fn parse_test_results(raw_json: Option<&str>) -> Vec<QaTestResultInput> {
    let Some(raw) = raw_json else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(status) = obj
            .get("status")
            .or_else(|| obj.get("verdict"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        out.push(QaTestResultInput {
            id: id.to_string(),
            status: status.to_string(),
        });
    }
    out
}

pub(crate) fn load_qa_attempts_for_request(
    conn: &Connection,
    request_id: &str,
) -> Result<Vec<QaAttemptInput>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT platform, attempt, state, verdict, code, built_commit_sha, \
         required_test_ids_json, tests_json, result_sha256, failed_step, summary_json \
         FROM qa_attempts WHERE request_id = ?1 ORDER BY platform ASC, attempt DESC",
    )?;
    let attempt_rows = stmt.query_map([request_id], |r| {
        let plat_raw: String = r.get(0)?;
        let attempt: i64 = r.get(1)?;
        let att_state_raw: String = r.get(2)?;
        let verdict_raw: Option<String> = r.get(3)?;
        let code: Option<String> = r.get(4)?;
        let built_commit_sha: Option<String> = r.get(5)?;
        let req_tests_raw: Option<String> = r.get(6)?;
        let tests_raw: Option<String> = r.get(7)?;
        let result_sha256: Option<String> = r.get(8)?;
        let failed_step: Option<String> = r.get(9)?;
        let summary_raw: Option<String> = r.get(10)?;
        Ok((
            plat_raw,
            attempt,
            att_state_raw,
            verdict_raw,
            code,
            built_commit_sha,
            req_tests_raw,
            tests_raw,
            result_sha256,
            failed_step,
            summary_raw,
        ))
    })?;

    let mut attempts = Vec::new();
    for row in attempt_rows {
        let (
            plat_raw,
            attempt,
            att_state_raw,
            verdict_raw,
            code,
            built_commit_sha,
            req_tests_raw,
            tests_raw,
            result_sha256,
            failed_step,
            summary_raw,
        ) = row?;
        let Some(platform) = QaPlatform::parse(&plat_raw) else {
            continue;
        };
        attempts.push(QaAttemptInput {
            platform,
            attempt,
            state: QaAttemptState::parse(&att_state_raw),
            verdict: verdict_raw.as_deref().map(QaVerdict::parse),
            code,
            built_commit_sha,
            required_test_ids: parse_string_list(req_tests_raw.as_deref()),
            tests: parse_test_results(tests_raw.as_deref()),
            result_sha256,
            has_failed_step: failed_step.as_deref().is_some_and(|s| !s.trim().is_empty()),
            has_summary_payload: summary_raw
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        });
    }
    Ok(attempts)
}

type QaRequestHeaderRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
);

impl DeskDb {
    /// Reads a scoped QA request summary and returns query counts; never reads `qa_artifacts`.
    pub fn get_scoped_qa_request_summary_with_stats(
        &self,
        bot_id: &str,
        request_id: &str,
    ) -> Result<(Option<QaRequestSummary>, ScopedQaQueryStats), DbError> {
        if let Err(code) = assert_safe_qa_request_id(request_id) {
            return Err(DbError::InvalidInput {
                code,
                message: "Invalid QA request identifier".to_string(),
            });
        }

        self.with_conn(|conn| {
            let readable = resolve_bot_qa_readable_project_ids(conn, bot_id)?;
            let mut stats = ScopedQaQueryStats::default();

            let req_row: Option<QaRequestHeaderRow> = if readable.is_empty() {
                conn.query_row(
                    "SELECT request_id, commit_sha, suite_id, suite_version, required_platforms_json, state, approved_at \
                     FROM qa_requests WHERE request_id = ?1 AND 1 = 0 LIMIT 1",
                    [request_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )
                .optional()?
            } else {
                let placeholders: Vec<String> =
                    (0..readable.len()).map(|idx| format!("?{}", idx + 2)).collect();
                let sql = format!(
                    "SELECT request_id, commit_sha, suite_id, suite_version, required_platforms_json, state, approved_at \
                     FROM qa_requests WHERE request_id = ?1 AND project_id IN ({}) LIMIT 1",
                    placeholders.join(", ")
                );
                let mut params_vec: Vec<&dyn ToSql> = Vec::with_capacity(1 + readable.len());
                params_vec.push(&request_id);
                for pid in &readable {
                    params_vec.push(pid);
                }
                conn.query_row(&sql, rusqlite::params_from_iter(params_vec), |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                })
                .optional()?
            };

            let Some((
                found_id,
                commit_sha,
                suite_id,
                suite_version,
                required_platforms_json,
                state_raw,
                approved_at,
            )) = req_row
            else {
                return Ok((None, stats));
            };

            let Some(request_state) = QaRequestState::parse(&state_raw) else {
                return Err(DbError::Conflict {
                    code: "invalid_qa_request_state",
                    message: format!("Unknown QA request state '{state_raw}'"),
                });
            };

            stats.attempts_queries = 1;
            let attempts = load_qa_attempts_for_request(conn, &found_id)?;

            let summary = build_qa_request_summary(&QaRequestInput {
                request_id: found_id,
                commit_sha,
                suite_id,
                suite_version,
                required_platforms: parse_required_platforms(&required_platforms_json),
                request_state,
                execution_approved: approved_at.as_deref().is_some_and(|s| !s.trim().is_empty()),
                attempts,
            });
            Ok((Some(summary), stats))
        })
    }

    /// Reads a scoped QA request summary for `bot_id`.
    pub fn get_scoped_qa_request_summary(
        &self,
        bot_id: &str,
        request_id: &str,
    ) -> Result<Option<QaRequestSummary>, DbError> {
        let (summary, _) = self.get_scoped_qa_request_summary_with_stats(bot_id, request_id)?;
        Ok(summary)
    }

    /// Reads the bot's active bound provider harness without creating turn context rows.
    pub fn get_active_bot_binding_harness(&self, bot_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT pb.harness FROM bots b \
                 INNER JOIN provider_bindings pb ON pb.binding_id = b.binding_id \
                 WHERE b.bot_id = ?1 OR b.slug = ?1 LIMIT 1",
                [bot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }
}
