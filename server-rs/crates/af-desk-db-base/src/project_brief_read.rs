use std::collections::{BTreeMap, BTreeSet};

use af_skill_bundle::qa_summary::{
    QaAttemptState, QaIntegrity, QaOverallVerdict, QaRequestInput, QaRequestState,
    QaRequestSummary, QaVerdict, build_qa_request_summary,
};
use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, ToSql, params, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use af_desk_db_core::{DbError, PROJECT_SELECT, ScopedQaQueryStats, row_to_project};

use crate::BaseDb;
use af_desk_db_core::models::ProjectRecord;
use af_skill_bundle::qa_summary::{QaAttemptInput, QaPlatform};

pub struct ProjectBriefQaHooks {
    pub load_qa_attempts_for_request: fn(&Connection, &str) -> Result<Vec<QaAttemptInput>, DbError>,
    pub parse_required_platforms: fn(&str) -> Vec<QaPlatform>,
    pub resolve_bot_capability_readable_project_ids:
        fn(&Connection, &str, &str) -> Result<BTreeSet<String>, DbError>,
    pub resolve_bot_qa_readable_project_ids:
        fn(&Connection, &str) -> Result<BTreeSet<String>, DbError>,
}

const MIN_OPEN_INBOX_LIMIT: usize = 1;
const MAX_OPEN_INBOX_LIMIT: usize = 20;

/// Access outcome for scoped project QA brief queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectQaReadAccess {
    Allowed,
    Forbidden,
}

/// Latest QA summary for a project together with its update timestamp and strict pass flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedProjectQaBrief {
    pub summary: QaRequestSummary,
    pub updated_at: Option<String>,
    pub qa_all_required_pass: bool,
}

/// Scoped latest project QA lookup result carrying access status, optional brief, and query stats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedProjectQaOutcome {
    pub access: ProjectQaReadAccess,
    pub brief: Option<ScopedProjectQaBrief>,
    pub stats: ScopedQaQueryStats,
}

/// Scoped read-only projection of an open inbox item belonging to a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedOpenInboxItem {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub priority: String,
    pub notify: String,
    pub title: String,
    pub request_id: Option<String>,
    pub session_id: Option<String>,
    pub updated_at: String,
}

/// Verified sealed `af_run` receipt metadata read from `bot_deliverables` or, for coding delegations, `af_run_seals`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SealedAfRunReceiptInfo {
    pub deliverable_id: String,
    pub af_run_id: String,
    pub sealed_sha256: String,
    pub artifact_sha256: Option<String>,
    pub sealed_at: Option<String>,
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

fn append_af_run_seal_receipts(
    conn: &Connection,
    project_id: &str,
    wanted: &BTreeSet<String>,
    out: &mut BTreeMap<String, SealedAfRunReceiptInfo>,
) -> Result<(), DbError> {
    let unsealed: Vec<&String> = wanted.iter().filter(|id| !out.contains_key(*id)).collect();
    if unsealed.is_empty()
        || !table_exists(conn, "af_run_seals")?
        || !table_exists(conn, "af_delegations")?
    {
        return Ok(());
    }
    let seal_placeholders: String = (0..unsealed.len())
        .map(|idx| format!("?{}", idx + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let seal_sql = format!(
        "SELECT s.delegation_id, s.af_run_id, s.artifact_sha256, s.sealed_at \
         FROM af_run_seals s \
         INNER JOIN af_delegations del ON del.delegation_id = s.delegation_id \
         WHERE del.repo_id = ?1 \
           AND del.status = 'DONE_VERIFIED' \
           AND s.af_run_id IN ({seal_placeholders}) \
         ORDER BY s.sealed_at DESC, s.delegation_id DESC"
    );
    let mut seal_params: Vec<&dyn ToSql> = Vec::with_capacity(unsealed.len() + 1);
    seal_params.push(&project_id as &dyn ToSql);
    for id in &unsealed {
        seal_params.push(*id as &dyn ToSql);
    }
    let mut seal_stmt = conn.prepare(&seal_sql)?;
    let seal_rows = seal_stmt.query_map(rusqlite::params_from_iter(seal_params), |r| {
        let delegation_id: String = r.get(0)?;
        let af_run_id: String = r.get(1)?;
        let artifact_sha256: String = r.get(2)?;
        let sealed_at_raw: SqlValue = r.get(3)?;
        Ok(SealedAfRunReceiptInfo {
            deliverable_id: format!("af_run_seal:{delegation_id}"),
            af_run_id,
            sealed_sha256: artifact_sha256.clone(),
            artifact_sha256: Some(artifact_sha256),
            sealed_at: format_sealed_at(sealed_at_raw),
        })
    })?;
    for row in seal_rows {
        let receipt = row?;
        out.entry(receipt.af_run_id.clone()).or_insert(receipt);
    }
    Ok(())
}

/// Computes `(capability = 'project.read' scope) intersect (registered non-archived projects)` on every call.
pub fn resolve_bot_project_readable_ids_with(
    conn: &Connection,
    bot_id: &str,
    resolve_cap: fn(&Connection, &str, &str) -> Result<BTreeSet<String>, DbError>,
) -> Result<BTreeSet<String>, DbError> {
    resolve_cap(conn, bot_id, "project.read")
}

type LatestQaRequestRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

fn parse_optional_non_empty(raw: Option<String>) -> Option<String> {
    raw.and_then(|s| {
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

fn format_sealed_at(raw: SqlValue) -> Option<String> {
    match raw {
        SqlValue::Integer(ms) => DateTime::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339()),
        SqlValue::Text(s) => parse_optional_non_empty(Some(s)),
        _ => None,
    }
}

fn extract_json_scope_project_id(parsed: &Value) -> Option<String> {
    let candidates = [
        parsed
            .get("metadata")
            .and_then(|m| m.get("repoId").or_else(|| m.get("projectId")))
            .and_then(Value::as_str),
        parsed
            .get("metadata")
            .and_then(|m| m.get("repo_id").or_else(|| m.get("project_id")))
            .and_then(Value::as_str),
        parsed
            .get("repoId")
            .or_else(|| parsed.get("projectId"))
            .and_then(Value::as_str),
        parsed
            .get("repo_id")
            .or_else(|| parsed.get("project_id"))
            .and_then(Value::as_str),
    ];
    for candidate in candidates.into_iter().flatten() {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn extract_matched_af_run_id(
    project_id: &str,
    delegation_repo_id: Option<&str>,
    external_effect_ref: Option<&str>,
    validators_json: Option<&str>,
    wanted: &BTreeSet<String>,
) -> Option<String> {
    if let Some(repo) = delegation_repo_id.map(str::trim).filter(|s| !s.is_empty())
        && repo != project_id
    {
        return None;
    }

    let parsed_validators = validators_json.and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    if let Some(parsed) = parsed_validators.as_ref()
        && let Some(json_project) = extract_json_scope_project_id(parsed)
        && json_project != project_id
    {
        return None;
    }

    if let Some(ext) = external_effect_ref.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((ref_project, ref_run)) = ext.split_once(':') {
            if ref_project != project_id {
                return None;
            }
            if wanted.contains(ref_run) {
                return Some(ref_run.to_string());
            }
        } else if wanted.contains(ext) {
            return Some(ext.to_string());
        }
    }

    let parsed = parsed_validators?;
    let candidates = [
        parsed
            .get("metadata")
            .and_then(|m| m.get("afRunId"))
            .and_then(Value::as_str),
        parsed.get("afRunId").and_then(Value::as_str),
        parsed.get("af_run_id").and_then(Value::as_str),
    ];
    for candidate in candidates.into_iter().flatten() {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() && wanted.contains(trimmed) {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn latest_project_qa_outcome(
    conn: &Connection,
    project_id: &str,
    mut stats: ScopedQaQueryStats,
    hooks: &ProjectBriefQaHooks,
) -> Result<ScopedProjectQaOutcome, DbError> {
    let req_row: Option<LatestQaRequestRow> = conn
        .query_row(
            "SELECT request_id, commit_sha, suite_id, suite_version, required_platforms_json, \
             state, approved_at, updated_at \
             FROM qa_requests \
             WHERE project_id = ?1 AND kind = 'af_run' \
             ORDER BY created_at DESC, rowid DESC \
             LIMIT 1",
            [project_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;

    let Some((
        request_id,
        commit_sha,
        suite_id,
        suite_version,
        required_platforms_json,
        state_raw,
        approved_at,
        updated_at_raw,
    )) = req_row
    else {
        return Ok(ScopedProjectQaOutcome {
            access: ProjectQaReadAccess::Allowed,
            brief: None,
            stats,
        });
    };

    let Some(request_state) = QaRequestState::parse(&state_raw) else {
        return Err(DbError::Conflict {
            code: "invalid_qa_request_state",
            message: format!("Unknown QA request state '{state_raw}'"),
        });
    };

    stats.attempts_queries = 1;
    let attempts = (hooks.load_qa_attempts_for_request)(conn, &request_id)?;
    let summary = build_qa_request_summary(&QaRequestInput {
        request_id,
        commit_sha,
        suite_id,
        suite_version,
        required_platforms: (hooks.parse_required_platforms)(&required_platforms_json),
        request_state,
        execution_approved: approved_at.as_deref().is_some_and(|s| !s.trim().is_empty()),
        attempts,
    });
    let qa_all_required_pass = matches!(summary.overall.verdict, QaOverallVerdict::Pass)
        && !summary.platforms.is_empty()
        && summary.platforms.iter().all(|p| {
            p.state == QaAttemptState::Reported
                && p.verdict == Some(QaVerdict::Pass)
                && p.integrity == QaIntegrity::Ok
        });

    Ok(ScopedProjectQaOutcome {
        access: ProjectQaReadAccess::Allowed,
        brief: Some(ScopedProjectQaBrief {
            summary,
            updated_at: parse_optional_non_empty(updated_at_raw),
            qa_all_required_pass,
        }),
        stats,
    })
}

fn open_inbox_items(
    conn: &Connection,
    project_id: &str,
    limit: usize,
) -> Result<Vec<ScopedOpenInboxItem>, DbError> {
    let cap = limit.clamp(MIN_OPEN_INBOX_LIMIT, MAX_OPEN_INBOX_LIMIT) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, kind, status, priority, notify, title, request_id, session_id, updated_at \
         FROM inbox_items \
         WHERE status = 'open' AND project_id = ?1 \
         ORDER BY updated_at DESC, id DESC \
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![project_id, cap], |r| {
        Ok(ScopedOpenInboxItem {
            id: r.get(0)?,
            kind: r.get(1)?,
            status: r.get(2)?,
            priority: r.get(3)?,
            notify: r.get(4)?,
            title: r.get(5)?,
            request_id: r.get(6)?,
            session_id: r.get(7)?,
            updated_at: r.get(8)?,
        })
    })?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

fn active_project_if_allowed(
    conn: &Connection,
    allowed: &BTreeSet<String>,
    project_id: &str,
) -> Result<Option<ProjectRecord>, DbError> {
    if !allowed.contains(project_id) {
        return Ok(None);
    }
    let sql = format!("{PROJECT_SELECT} WHERE id = ?1 AND archived_at IS NULL LIMIT 1");
    conn.query_row(&sql, [project_id], row_to_project)
        .optional()
        .map_err(DbError::from)
}

impl BaseDb<'_> {
    /// Returns the active registered project only when `bot_id` holds `project.read` scope for `project_id`.
    pub fn check_bot_project_readable_with(
        &self,
        bot_id: &str,
        project_id: &str,
        hooks: &ProjectBriefQaHooks,
    ) -> Result<Option<ProjectRecord>, DbError> {
        self.with_conn(|conn| {
            let readable = resolve_bot_project_readable_ids_with(
                conn,
                bot_id,
                hooks.resolve_bot_capability_readable_project_ids,
            )?;
            active_project_if_allowed(conn, &readable, project_id)
        })
    }

    /// Returns the active registered project only when `project_id` is in the role-granted `allowed` set.
    pub fn check_role_project_readable(
        &self,
        allowed: &BTreeSet<String>,
        project_id: &str,
    ) -> Result<Option<ProjectRecord>, DbError> {
        self.with_conn(|conn| active_project_if_allowed(conn, allowed, project_id))
    }

    /// Reads the latest scoped QA request summary for `project_id` without lease sweeps or `qa_artifacts` queries.
    pub fn get_scoped_latest_project_qa_brief_with(
        &self,
        bot_id: &str,
        project_id: &str,
        hooks: &ProjectBriefQaHooks,
    ) -> Result<ScopedProjectQaOutcome, DbError> {
        self.with_conn(|conn| {
            let readable = (hooks.resolve_bot_qa_readable_project_ids)(conn, bot_id)?;
            let stats = ScopedQaQueryStats::default();
            if !readable.contains(project_id) {
                return Ok(ScopedProjectQaOutcome {
                    access: ProjectQaReadAccess::Forbidden,
                    brief: None,
                    stats,
                });
            }
            latest_project_qa_outcome(conn, project_id, stats, hooks)
        })
    }

    /// Reads the latest QA request summary for `project_id` for an already-authorized role caller.
    pub fn get_latest_project_qa_brief_with(
        &self,
        project_id: &str,
        hooks: &ProjectBriefQaHooks,
    ) -> Result<ScopedProjectQaOutcome, DbError> {
        self.with_conn(|conn| {
            latest_project_qa_outcome(conn, project_id, ScopedQaQueryStats::default(), hooks)
        })
    }

    /// Lists open inbox items for `project_id` after verifying `project.read` scope; returns `None` when unreadable.
    pub fn list_scoped_open_inbox_items_with(
        &self,
        bot_id: &str,
        project_id: &str,
        limit: usize,
        hooks: &ProjectBriefQaHooks,
    ) -> Result<Option<Vec<ScopedOpenInboxItem>>, DbError> {
        self.with_conn(|conn| {
            let readable = resolve_bot_project_readable_ids_with(
                conn,
                bot_id,
                hooks.resolve_bot_capability_readable_project_ids,
            )?;
            if !readable.contains(project_id) {
                return Ok(None);
            }
            open_inbox_items(conn, project_id, limit).map(Some)
        })
    }

    /// Lists open inbox items for `project_id` for an already-authorized role caller.
    pub fn list_project_open_inbox_items(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<ScopedOpenInboxItem>, DbError> {
        self.with_conn(|conn| open_inbox_items(conn, project_id, limit))
    }

    /// Reads sealed `af_run` deliverable receipts scoped to `project_id` matching `af_run_ids` from `bot_deliverables` in pure read-only mode.
    pub fn list_sealed_af_run_receipts(
        &self,
        project_id: &str,
        af_run_ids: &[String],
    ) -> Result<BTreeMap<String, SealedAfRunReceiptInfo>, DbError> {
        let project_id = project_id.trim();
        if project_id.is_empty() {
            return Ok(BTreeMap::new());
        }
        let wanted: BTreeSet<String> = af_run_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .collect();
        if wanted.is_empty() {
            return Ok(BTreeMap::new());
        }
        let scoped_refs: Vec<String> = wanted
            .iter()
            .map(|id| format!("{project_id}:{id}"))
            .collect();

        self.with_conn(|conn| {
            let has_table: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'bot_deliverables' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            if has_table.is_none() {
                let mut out = BTreeMap::new();
                append_af_run_seal_receipts(conn, project_id, &wanted, &mut out)?;
                return Ok(out);
            }

            let has_delegations = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'af_delegations' LIMIT 1",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
                .is_some();

            let wanted_placeholders: String = (0..wanted.len())
                .map(|idx| format!("?{}", idx + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let scoped_placeholders: String = (0..scoped_refs.len())
                .map(|idx| format!("?{}", wanted.len() + idx + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let (select_repo, join_clause) = if has_delegations {
                (
                    "del.repo_id",
                    "LEFT JOIN af_delegations del ON del.run_id = d.run_id AND del.step_id = d.step_id",
                )
            } else {
                ("NULL AS repo_id", "")
            };
            let sql = format!(
                "SELECT d.deliverable_id, d.external_effect_ref, d.validators_json, d.sealed_sha256, \
                        d.artifact_sha256, d.sealed_at, {select_repo} \
                 FROM bot_deliverables d \
                 {join_clause} \
                 WHERE d.type = 'af_run' \
                   AND d.receipt_state = 'SEALED' \
                   AND d.superseded_by IS NULL \
                   AND d.sealed_sha256 IS NOT NULL \
                   AND trim(d.sealed_sha256) != '' \
                   AND ( \
                     d.external_effect_ref IN ({wanted_placeholders}) \
                     OR d.external_effect_ref IN ({scoped_placeholders}) \
                     OR ( \
                       d.validators_json IS NOT NULL \
                       AND json_valid(d.validators_json) \
                       AND COALESCE( \
                         json_extract(d.validators_json, '$.metadata.afRunId'), \
                         json_extract(d.validators_json, '$.afRunId'), \
                         json_extract(d.validators_json, '$.af_run_id') \
                       ) IN ({wanted_placeholders}) \
                     ) \
                   ) \
                 ORDER BY COALESCE(d.sealed_at, 0) DESC, d.deliverable_id DESC"
            );
            let mut params_vec: Vec<&dyn ToSql> = Vec::with_capacity(wanted.len() + scoped_refs.len());
            for id in &wanted {
                params_vec.push(id as &dyn ToSql);
            }
            for scoped in &scoped_refs {
                params_vec.push(scoped as &dyn ToSql);
            }
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(params_vec), |r| {
                let deliverable_id: String = r.get(0)?;
                let external_effect_ref: Option<String> = r.get(1)?;
                let validators_json: Option<String> = r.get(2)?;
                let sealed_sha256: String = r.get(3)?;
                let artifact_sha256: Option<String> = r.get(4)?;
                let sealed_at: SqlValue = r.get(5)?;
                let delegation_repo_id: Option<String> = r.get(6)?;
                Ok((
                    deliverable_id,
                    external_effect_ref,
                    validators_json,
                    sealed_sha256,
                    artifact_sha256,
                    sealed_at,
                    delegation_repo_id,
                ))
            })?;

            let mut out = BTreeMap::new();
            for row in rows {
                let (
                    deliverable_id,
                    external_effect_ref,
                    validators_json,
                    sealed_sha256,
                    artifact_sha256,
                    sealed_at_raw,
                    delegation_repo_id,
                ) = row?;
                let Some(af_run_id) = extract_matched_af_run_id(
                    project_id,
                    delegation_repo_id.as_deref(),
                    external_effect_ref.as_deref(),
                    validators_json.as_deref(),
                    &wanted,
                ) else {
                    continue;
                };
                out.entry(af_run_id.clone()).or_insert(SealedAfRunReceiptInfo {
                    deliverable_id,
                    af_run_id,
                    sealed_sha256: sealed_sha256.trim().to_string(),
                    artifact_sha256: parse_optional_non_empty(artifact_sha256),
                    sealed_at: format_sealed_at(sealed_at_raw),
                });
            }

            let missing: Vec<String> = wanted
                .iter()
                .filter(|id| !out.contains_key(*id))
                .cloned()
                .collect();
            if !missing.is_empty() && has_delegations {
                let join_placeholders: String = (0..missing.len())
                    .map(|idx| format!("?{}", idx + 2))
                    .collect::<Vec<_>>()
                    .join(", ");
                let join_sql = format!(
                    "SELECT d.deliverable_id, del.af_run_id, d.sealed_sha256, d.artifact_sha256, d.sealed_at \
                     FROM bot_deliverables d \
                     INNER JOIN af_delegations del ON del.run_id = d.run_id AND del.step_id = d.step_id \
                     WHERE d.type = 'af_run' \
                       AND d.receipt_state = 'SEALED' \
                       AND d.superseded_by IS NULL \
                       AND d.sealed_sha256 IS NOT NULL \
                       AND trim(d.sealed_sha256) != '' \
                       AND del.repo_id = ?1 \
                       AND del.af_run_id IN ({join_placeholders}) \
                     ORDER BY COALESCE(d.sealed_at, 0) DESC, d.deliverable_id DESC"
                );
                let mut join_params: Vec<&dyn ToSql> = Vec::with_capacity(missing.len() + 1);
                join_params.push(&project_id as &dyn ToSql);
                for id in &missing {
                    join_params.push(id as &dyn ToSql);
                }
                let mut join_stmt = conn.prepare(&join_sql)?;
                let join_rows = join_stmt.query_map(
                    rusqlite::params_from_iter(join_params),
                    |r| {
                        let deliverable_id: String = r.get(0)?;
                        let af_run_id: String = r.get(1)?;
                        let sealed_sha256: String = r.get(2)?;
                        let artifact_sha256: Option<String> = r.get(3)?;
                        let sealed_at_raw: SqlValue = r.get(4)?;
                        Ok(SealedAfRunReceiptInfo {
                            deliverable_id,
                            af_run_id,
                            sealed_sha256: sealed_sha256.trim().to_string(),
                            artifact_sha256: parse_optional_non_empty(artifact_sha256),
                            sealed_at: format_sealed_at(sealed_at_raw),
                        })
                    },
                )?;
                for row in join_rows {
                    let receipt = row?;
                    out.entry(receipt.af_run_id.clone()).or_insert(receipt);
                }
            }

            append_af_run_seal_receipts(conn, project_id, &wanted, &mut out)?;
            Ok(out)
        })
    }
}
