use std::collections::{HashMap, HashSet};
use std::path::Path;

use af_desk_db_core::{
    DbError, append_event_on_conn, check_secret_verdict, inspect_text_clean, new_uuid,
    normalize_provider_id, now_millis, sha256_lower_hex, with_write_tx,
};
use af_protocol::project_improvement::{
    IMPROVEMENT_APPROVAL_ID_PREFIX, ImprovementCandidateRisk, ImprovementMeasurementRecord,
    ImprovementReport, ImprovementReportStatus, Observation, RefutationVerdict,
    canonical_candidate_evidence_payload, is_full_commit_hex, is_improvement_approval_id,
    is_report_only_candidate_with_risk, is_sha256_hex, required_refutation_checks,
};
use af_redact::{
    inspect_chat_markdown_for_persistence, inspect_json_for_persistence,
    inspect_text_for_persistence,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::BotsDb;
use crate::bot_policy::GENERAL_APPROVAL_TTL_SEC;
use crate::read_bots::bot_flag_on_conn;
use crate::write_bots::ensure_not_estopped_on_conn;

pub const MAX_IMPROVEMENT_CANDIDATES_PER_REPORT: usize = 3;
pub const REFUTATION_LEASE_TIMEOUT_MS: i64 = 150_000;
const QUOTA_WINDOW_MAX_AGE_SECS: i64 = 86_400;
const QUOTA_FUTURE_SKEW_SECS: i64 = 300;
const METRIC_MATCH_EPSILON: f64 = 1e-6;

fn inspect_json_str_clean(raw: &str) -> Result<(), DbError> {
    check_secret_verdict(inspect_json_for_persistence(raw))
}

fn inspect_md_clean(raw: &str) -> Result<(), DbError> {
    check_secret_verdict(inspect_chat_markdown_for_persistence(raw))
}

fn inspect_string_slice_clean(items: &[String]) -> Result<(), DbError> {
    for item in items {
        inspect_text_clean(item)?;
        inspect_md_clean(item)?;
    }
    Ok(())
}

fn is_refutation_lease_expired(cand: &ImprovementCandidateRecord, now_ms: i64) -> bool {
    cand.reason_code.as_deref() == Some("refutation_running")
        && cand.review_turn_id.is_some()
        && now_ms.saturating_sub(cand.updated_at) >= REFUTATION_LEASE_TIMEOUT_MS
}

#[derive(Debug, Clone)]
pub struct CreateImprovementCandidateDbInput {
    pub candidate_id: String,
    pub check_scope: String,
    pub check_key: String,
    pub action_kind: String,
    pub target: String,
    pub task: String,
    pub risk: ImprovementCandidateRisk,
    pub base_sha: Option<String>,
    pub evidence_digest: String,
    pub measurement_ids: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub verified_evidence: Value,
    pub proposal_turn_id: Option<String>,
    pub proposer_id: String,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateImprovementReportDbInput<'a> {
    pub project_id: &'a str,
    pub bot_id: &'a str,
    pub conversation_id: &'a str,
    pub client_message_id: &'a str,
    pub payload_sha256: &'a str,
    pub status_code: ImprovementReportStatus,
    pub base_sha: Option<&'a str>,
    pub source_kind: &'a str,
    pub source_message_id: Option<&'a str>,
    pub proposal_turn_id: Option<&'a str>,
    pub report_json: &'a str,
    pub evidence_digest: &'a str,
    pub message_content: &'a str,
    pub candidates: &'a [CreateImprovementCandidateDbInput],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateImprovementReportDbOutcome {
    Created {
        report_id: String,
        revision: u64,
        message_id: String,
    },
    Replayed {
        report_id: String,
        revision: u64,
        message_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct ImprovementCandidateRecord {
    pub report_id: String,
    pub revision: u64,
    pub candidate_id: String,
    pub check_scope: String,
    pub check_key: String,
    pub action_kind: String,
    pub target: String,
    pub task: String,
    pub risk: ImprovementCandidateRisk,
    pub base_sha: Option<String>,
    pub evidence_digest: String,
    pub measurement_ids: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub verified_evidence: Value,
    pub proposal_turn_id: Option<String>,
    pub proposer_id: String,
    pub reviewer_id: Option<String>,
    pub review_turn_id: Option<String>,
    pub refutation_checks: Option<Vec<String>>,
    pub counter_evidence: Option<Vec<String>>,
    pub unchecked: Option<Vec<String>>,
    pub verdict: RefutationVerdict,
    pub reason_code: Option<String>,
    pub approval_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct ImprovementReportRecord {
    pub report_id: String,
    pub project_id: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub message_id: String,
    pub client_message_id: String,
    pub payload_sha256: String,
    pub revision: u64,
    pub status_code: ImprovementReportStatus,
    pub base_sha: Option<String>,
    pub source_kind: String,
    pub source_message_id: Option<String>,
    pub selected_candidate_id: Option<String>,
    pub proposal_turn_id: Option<String>,
    pub report_json: String,
    pub evidence_digest: String,
    pub source_evidence_invalidated: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub candidates: Vec<ImprovementCandidateRecord>,
}

#[derive(Debug, Clone)]
pub struct StartRefutationDbInput<'a> {
    pub project_id: &'a str,
    pub report_id: &'a str,
    pub candidate_id: &'a str,
    pub expected_revision: u64,
    pub client_message_id: &'a str,
    pub preferred_reviewer_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartRefutationDbOutcome {
    Started {
        report_id: String,
        candidate_id: String,
        review_turn_id: String,
        reviewer_id: String,
    },
    Replayed {
        report_id: String,
        candidate_id: String,
        review_turn_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct ApplyHostRefutationDbInput<'a> {
    pub project_id: &'a str,
    pub report_id: &'a str,
    pub candidate_id: &'a str,
    pub expected_revision: u64,
    pub base_sha: Option<&'a str>,
    pub evidence_digest: &'a str,
    pub proposer_id: &'a str,
    pub reviewer_id: &'a str,
    pub review_turn_id: &'a str,
    pub checks: &'a [String],
    pub evidence_refs: &'a [String],
    pub counter_evidence: &'a [String],
    pub unchecked: &'a [String],
    pub verdict_raw: &'a str,
    pub evidence_verified: bool,
}

pub struct FailImprovementRefutationDbInput<'a> {
    pub project_id: &'a str,
    pub report_id: &'a str,
    pub candidate_id: &'a str,
    pub reviewer_id: &'a str,
    pub review_turn_id: &'a str,
    pub reason_code: &'a str,
    pub detail: &'a str,
}

pub type ImprovementSourceMessageRow = (String, Option<String>, Option<String>, String);

fn not_found_report(msg: impl Into<String>) -> DbError {
    DbError::NotFound {
        code: "report_not_found",
        message: msg.into(),
    }
}

fn stale_report(msg: impl Into<String>) -> DbError {
    DbError::Conflict {
        code: "stale_report",
        message: msg.into(),
    }
}

fn parse_string_vec(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

fn parse_opt_string_vec(raw: Option<String>) -> Option<Vec<String>> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
}

fn read_candidate_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ImprovementCandidateRecord> {
    let risk_raw: String = row.get(8)?;
    let verdict_raw: String = row.get(21)?;
    let mids_raw: String = row.get(11)?;
    let erefs_raw: String = row.get(12)?;
    let vev_raw: String = row.get(13)?;
    let checks_raw: Option<String> = row.get(18)?;
    let counter_raw: Option<String> = row.get(19)?;
    let unchecked_raw: Option<String> = row.get(20)?;
    Ok(ImprovementCandidateRecord {
        report_id: row.get(0)?,
        revision: row.get::<_, i64>(1)?.max(1) as u64,
        candidate_id: row.get(2)?,
        check_scope: row.get(3)?,
        check_key: row.get(4)?,
        action_kind: row.get(5)?,
        target: row.get(6)?,
        task: row.get(7)?,
        risk: ImprovementCandidateRisk::parse_strict(&risk_raw)
            .unwrap_or(ImprovementCandidateRisk::High),
        base_sha: row.get(9)?,
        evidence_digest: row.get(10)?,
        measurement_ids: parse_string_vec(&mids_raw),
        evidence_refs: parse_string_vec(&erefs_raw),
        verified_evidence: serde_json::from_str(&vev_raw).unwrap_or(Value::Null),
        proposal_turn_id: row.get(14)?,
        proposer_id: row.get(15)?,
        reviewer_id: row.get(16)?,
        review_turn_id: row.get(17)?,
        refutation_checks: parse_opt_string_vec(checks_raw),
        counter_evidence: parse_opt_string_vec(counter_raw),
        unchecked: parse_opt_string_vec(unchecked_raw),
        verdict: RefutationVerdict::parse_strict(&verdict_raw)
            .unwrap_or(RefutationVerdict::NeedsCheck),
        reason_code: row.get(22)?,
        approval_id: row.get(23)?,
        created_at: row.get(24)?,
        updated_at: row.get(25)?,
    })
}

const CANDIDATE_SELECT_COLS: &str = "report_id, revision, candidate_id, check_scope, check_key, action_kind, target, task, risk, base_sha, evidence_digest, measurement_ids_json, evidence_refs_json, verified_evidence_json, proposal_turn_id, proposer_id, reviewer_id, review_turn_id, refutation_checks_json, counter_evidence_json, unchecked_json, verdict, reason_code, approval_id, created_at, updated_at";

fn list_candidates_on_conn(
    conn: &Connection,
    report_id: &str,
    revision: u64,
) -> Result<Vec<ImprovementCandidateRecord>, DbError> {
    let sql = format!(
        "SELECT {CANDIDATE_SELECT_COLS} FROM improvement_candidates WHERE report_id = ?1 AND revision = ?2 ORDER BY rowid ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![report_id, revision as i64], read_candidate_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn get_candidate_on_conn(
    conn: &Connection,
    report_id: &str,
    revision: u64,
    candidate_id: &str,
) -> Result<Option<ImprovementCandidateRecord>, DbError> {
    let sql = format!(
        "SELECT {CANDIDATE_SELECT_COLS} FROM improvement_candidates WHERE report_id = ?1 AND revision = ?2 AND candidate_id = ?3 LIMIT 1"
    );
    Ok(conn
        .query_row(
            &sql,
            params![report_id, revision as i64, candidate_id],
            read_candidate_row,
        )
        .optional()?)
}

fn is_source_message_alive_on_conn(
    conn: &Connection,
    source_message_id: Option<&str>,
    project_id: &str,
    bot_id: &str,
    conversation_id: &str,
) -> Result<bool, DbError> {
    let Some(src_mid) = source_message_id else {
        return Ok(true);
    };
    let alive: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_chat_messages WHERE message_id = ?1 AND conversation_id = ?2 AND bot_id = ?3 AND linked_project_id = ?4)",
        params![src_mid, conversation_id, bot_id, project_id],
        |row| row.get(0),
    )?;
    Ok(alive)
}

fn invalidate_candidates_for_deleted_source_on_conn(
    tx: &Connection,
    report_id: &str,
    revision: u64,
    now: i64,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE improvement_candidates \
         SET verdict = 'needs_check', reason_code = 'source_evidence_deleted', \
             verified_evidence_json = json_set(verified_evidence_json, '$.verified', json('false')), \
             updated_at = ?1 \
         WHERE report_id = ?2 AND revision = ?3",
        params![now, report_id, revision as i64],
    )?;
    Ok(())
}

fn get_report_on_conn(
    conn: &Connection,
    project_id: &str,
    report_id: &str,
) -> Result<ImprovementReportRecord, DbError> {
    let row = conn
        .query_row(
            "SELECT r.report_id, r.project_id, r.bot_id, r.conversation_id, r.message_id, r.client_message_id, r.payload_sha256, r.revision, r.status_code, r.base_sha, r.source_kind, r.source_message_id, r.selected_candidate_id, r.proposal_turn_id, r.report_json, r.evidence_digest, r.created_at, r.updated_at \
             FROM improvement_reports r \
             INNER JOIN bot_chat_messages m ON m.message_id = r.message_id \
             WHERE r.report_id = ?1 AND r.project_id = ?2 LIMIT 1",
            params![report_id, project_id],
            |row| {
                let status_raw: String = row.get(8)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?.max(1) as u64,
                    ImprovementReportStatus::parse_strict(&status_raw)
                        .unwrap_or(ImprovementReportStatus::Failed),
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, String>(10)?,
                    row.get::<_, Option<String>>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, Option<String>>(13)?,
                    row.get::<_, String>(14)?,
                    row.get::<_, String>(15)?,
                    row.get::<_, i64>(16)?,
                    row.get::<_, i64>(17)?,
                ))
            },
        )
        .optional()?;
    let Some((
        report_id,
        project_id,
        bot_id,
        conversation_id,
        message_id,
        client_message_id,
        payload_sha256,
        revision,
        status_code,
        base_sha,
        source_kind,
        source_message_id,
        selected_candidate_id,
        proposal_turn_id,
        report_json,
        evidence_digest,
        created_at,
        updated_at,
    )) = row
    else {
        return Err(not_found_report("Improvement report not found"));
    };
    let source_alive = is_source_message_alive_on_conn(
        conn,
        source_message_id.as_deref(),
        &project_id,
        &bot_id,
        &conversation_id,
    )?;
    let source_evidence_invalidated = !source_alive;
    let now = now_millis();
    let mut candidates = list_candidates_on_conn(conn, &report_id, revision)?;
    if source_evidence_invalidated {
        for cand in &mut candidates {
            cand.verdict = RefutationVerdict::NeedsCheck;
            cand.reason_code = Some("source_evidence_deleted".to_string());
            if let Some(obj) = cand.verified_evidence.as_object_mut() {
                obj.insert("verified".to_string(), Value::Bool(false));
            }
        }
    } else {
        let parsed_report = serde_json::from_str::<ImprovementReport>(&report_json).ok();
        for cand in &mut candidates {
            if is_refutation_lease_expired(cand, now) {
                cand.verdict = RefutationVerdict::NeedsCheck;
                cand.reason_code = Some("refutation_timed_out".to_string());
                continue;
            }
            if cand.verdict == RefutationVerdict::Proceed {
                let mut refs_ok = !cand.evidence_refs.is_empty();
                if refs_ok {
                    for ev_ref in &cand.evidence_refs {
                        if !has_verified_project_evidence_ref_for_check_on_conn(
                            conn,
                            &project_id,
                            &bot_id,
                            &conversation_id,
                            &cand.check_key,
                            ev_ref,
                            cand.base_sha.as_deref(),
                        )? {
                            refs_ok = false;
                            break;
                        }
                    }
                }
                let (digest_ok, measurements_ok) = if let Some(ref rep) = parsed_report {
                    let digest_ok = candidate_digest_matches_report(cand, rep, &project_id);
                    let measurements_ok = verify_candidate_measurements_on_conn(
                        conn,
                        &project_id,
                        &bot_id,
                        &conversation_id,
                        cand,
                        rep,
                    )?;
                    (digest_ok, measurements_ok)
                } else {
                    (false, false)
                };
                if !digest_ok {
                    cand.verdict = RefutationVerdict::NeedsCheck;
                    cand.reason_code = Some("stale_evidence".to_string());
                    if let Some(obj) = cand.verified_evidence.as_object_mut() {
                        obj.insert("verified".to_string(), Value::Bool(false));
                    }
                } else if !refs_ok || !measurements_ok {
                    cand.verdict = RefutationVerdict::NeedsCheck;
                    cand.reason_code = Some("source_evidence_deleted".to_string());
                    if let Some(obj) = cand.verified_evidence.as_object_mut() {
                        obj.insert("verified".to_string(), Value::Bool(false));
                    }
                }
            }
        }
    }
    Ok(ImprovementReportRecord {
        report_id,
        project_id,
        bot_id,
        conversation_id,
        message_id,
        client_message_id,
        payload_sha256,
        revision,
        status_code,
        base_sha,
        source_kind,
        source_message_id,
        selected_candidate_id,
        proposal_turn_id,
        report_json,
        evidence_digest,
        source_evidence_invalidated,
        created_at,
        updated_at,
        candidates,
    })
}

fn insert_candidate_row(
    tx: &Connection,
    report_id: &str,
    revision: u64,
    cand: &CreateImprovementCandidateDbInput,
    reason_override: Option<&str>,
    now: i64,
) -> Result<(), DbError> {
    if !is_sha256_hex(&cand.evidence_digest) {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "Invalid candidate evidence digest".to_string(),
        });
    }
    if let Some(sha) = cand.base_sha.as_deref()
        && !is_full_commit_hex(sha)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "Invalid candidate baseSha".to_string(),
        });
    }
    let mids_json = serde_json::to_string(&cand.measurement_ids)?;
    let erefs_json = serde_json::to_string(&cand.evidence_refs)?;
    let vev_json = serde_json::to_string(&cand.verified_evidence)?;
    let reason = reason_override.or(cand.reason_code.as_deref());
    inspect_text_clean(&cand.target)?;
    inspect_md_clean(&cand.target)?;
    inspect_text_clean(&cand.task)?;
    inspect_md_clean(&cand.task)?;
    inspect_json_str_clean(&mids_json)?;
    inspect_json_str_clean(&erefs_json)?;
    inspect_json_str_clean(&vev_json)?;
    if let Some(r) = reason {
        inspect_text_clean(r)?;
        inspect_md_clean(r)?;
    }
    tx.execute(
        "INSERT INTO improvement_candidates (report_id, revision, candidate_id, check_scope, check_key, action_kind, target, task, risk, base_sha, evidence_digest, measurement_ids_json, evidence_refs_json, verified_evidence_json, proposal_turn_id, proposer_id, verdict, reason_code, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 'needs_check', ?17, ?18, ?18)",
        params![
            report_id,
            revision as i64,
            cand.candidate_id,
            cand.check_scope,
            cand.check_key,
            cand.action_kind,
            cand.target,
            cand.task,
            cand.risk.as_str(),
            cand.base_sha.as_deref(),
            cand.evidence_digest,
            mids_json,
            erefs_json,
            vev_json,
            cand.proposal_turn_id.as_deref(),
            cand.proposer_id,
            reason,
            now,
        ],
    )?;
    Ok(())
}

impl BotsDb<'_> {
    pub fn create_improvement_report(
        &self,
        input: CreateImprovementReportDbInput<'_>,
    ) -> Result<CreateImprovementReportDbOutcome, DbError> {
        if !is_sha256_hex(input.payload_sha256) || !is_sha256_hex(input.evidence_digest) {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Invalid report digest".to_string(),
            });
        }
        if let Some(sha) = input.base_sha
            && !is_full_commit_hex(sha)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Invalid report baseSha".to_string(),
            });
        }
        if input.candidates.len() > MAX_IMPROVEMENT_CANDIDATES_PER_REPORT {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "At most 3 candidates are allowed per report".to_string(),
            });
        }
        check_secret_verdict(inspect_text_for_persistence(input.client_message_id))?;
        inspect_md_clean(input.client_message_id)?;
        let now = now_millis();
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            let project_exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
                    params![input.project_id],
                    |row| row.get(0),
                )?;
            if !project_exists {
                return Err(not_found_report("Project not found"));
            }
            let bot_state: Option<String> = tx
                .query_row(
                    "SELECT state FROM bots WHERE bot_id = ?1 LIMIT 1",
                    params![input.bot_id],
                    |row| row.get(0),
                )
                .optional()?;
            if bot_state.is_none() {
                return Err(not_found_report("Bot not found"));
            }
            let conv_bot: Option<String> = tx
                .query_row(
                    "SELECT bot_id FROM bot_conversations WHERE conversation_id = ?1 LIMIT 1",
                    params![input.conversation_id],
                    |row| row.get(0),
                )
                .optional()?;
            if conv_bot.as_deref() != Some(input.bot_id) {
                return Err(not_found_report("Conversation not found for bot"));
            }
            if let Some((report_id, revision, message_id, stored_sha)) = tx
                .query_row(
                    "SELECT report_id, revision, message_id, payload_sha256 \
                     FROM improvement_reports \
                     WHERE project_id = ?1 AND bot_id = ?2 AND conversation_id = ?3 AND client_message_id = ?4 \
                     LIMIT 1",
                    params![
                        input.project_id,
                        input.bot_id,
                        input.conversation_id,
                        input.client_message_id,
                    ],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?.max(1) as u64,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?
            {
                if stored_sha == input.payload_sha256 {
                    return Ok(CreateImprovementReportDbOutcome::Replayed {
                        report_id,
                        revision,
                        message_id,
                    });
                }
                return Err(DbError::Conflict {
                    code: "request_conflict",
                    message: "Idempotency key reused with a different report payload".to_string(),
                });
            }
            if let Some(src_mid) = input.source_message_id {
                let src_ok: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM bot_chat_messages WHERE message_id = ?1 AND conversation_id = ?2 AND bot_id = ?3 AND linked_project_id = ?4)",
                    params![src_mid, input.conversation_id, input.bot_id, input.project_id],
                    |row| row.get(0),
                )?;
                if !src_ok {
                    return Err(not_found_report("Referenced report message not found"));
                }
            }
            let report_id = format!("impr_{}", new_uuid().replace('-', ""));
            let message_id = format!("msg_{}", new_uuid().replace('-', ""));
            let next_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_chat_messages WHERE conversation_id = ?1",
                params![input.conversation_id],
                |row| row.get(0),
            )?;
            let report_val: Value = serde_json::from_str(input.report_json).unwrap_or(Value::Null);
            let mut marker_obj = json!({
                "kind": "project_improvement_report",
                "reportId": report_id,
                "projectId": input.project_id,
                "revision": 1,
                "statusCode": input.status_code.as_str(),
                "report": report_val,
            });
            if let Some(pt_id) = input.proposal_turn_id
                && let Some(map) = marker_obj.as_object_mut()
            {
                map.insert("proposalTurnId".to_string(), Value::String(pt_id.to_string()));
            }
            let marker = serde_json::to_string(&vec![marker_obj])?;
            inspect_json_str_clean(input.report_json)?;
            inspect_text_clean(input.message_content)?;
            inspect_md_clean(input.message_content)?;
            inspect_json_str_clean(&marker)?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, status_code, tool_events_json, phase, created_at) \
                 VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6, ?7, ?8, 'done', ?9)",
                params![
                    message_id,
                    input.conversation_id,
                    input.bot_id,
                    next_seq,
                    input.message_content,
                    input.project_id,
                    input.status_code.as_str(),
                    marker,
                    now,
                ],
            )?;
            tx.execute(
                "INSERT INTO improvement_reports (report_id, project_id, bot_id, conversation_id, message_id, client_message_id, payload_sha256, revision, status_code, base_sha, source_kind, source_message_id, proposal_turn_id, report_json, evidence_digest, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)",
                params![
                    report_id,
                    input.project_id,
                    input.bot_id,
                    input.conversation_id,
                    message_id,
                    input.client_message_id,
                    input.payload_sha256,
                    input.status_code.as_str(),
                    input.base_sha,
                    input.source_kind,
                    input.source_message_id,
                    input.proposal_turn_id,
                    input.report_json,
                    input.evidence_digest,
                    now,
                ],
            )?;
            for cand in input.candidates {
                insert_candidate_row(tx, &report_id, 1, cand, None, now)?;
            }
            Ok(CreateImprovementReportDbOutcome::Created {
                report_id,
                revision: 1,
                message_id,
            })
        }))
    }

    pub fn get_improvement_report(
        &self,
        project_id: &str,
        report_id: &str,
    ) -> Result<ImprovementReportRecord, DbError> {
        self.with_conn(|conn| get_report_on_conn(conn, project_id, report_id))
    }

    pub fn get_improvement_source_message(
        &self,
        bot_id: &str,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<Option<ImprovementSourceMessageRow>, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT role, linked_project_id, tool_events_json, content \
                     FROM bot_chat_messages \
                     WHERE message_id = ?1 AND bot_id = ?2 AND conversation_id = ?3 LIMIT 1",
                    params![message_id, bot_id, conversation_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?)
        })
    }
}

fn list_verified_tool_call_events_on_conn(
    conn: &Connection,
    bot_id: &str,
    conversation_id: &str,
    project_id: &str,
) -> Result<Vec<(String, serde_json::Map<String, Value>)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT tool_events_json FROM bot_chat_messages \
         WHERE bot_id = ?1 AND conversation_id = ?2 AND linked_project_id = ?3 AND tool_events_json IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![bot_id, conversation_id, project_id], |row| {
        row.get::<_, String>(0)
    })?;
    let mut out = Vec::new();
    for r in rows {
        let raw = r?;
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            if let Some(kind) = obj
                .get("kind")
                .or_else(|| obj.get("type"))
                .and_then(Value::as_str)
            {
                let norm = kind.trim().to_ascii_lowercase();
                if !matches!(
                    norm.as_str(),
                    "tool_call" | "tool_result" | "tool" | "tool_use"
                ) {
                    continue;
                }
            }
            let call_id = obj
                .get("callId")
                .or_else(|| obj.get("toolCallId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(call_id) = call_id else {
                continue;
            };
            let has_tool_descriptor = ["tool", "toolName", "name", "kind"].iter().any(|key| {
                obj.get(*key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty())
            });
            if !has_tool_descriptor {
                continue;
            }
            let status = obj
                .get("status")
                .or_else(|| obj.get("phase"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase());
            let completed = matches!(
                status.as_deref(),
                Some("done" | "completed" | "ok" | "succeeded")
            );
            if !completed {
                continue;
            }
            out.push((call_id.to_string(), obj.clone()));
        }
    }
    Ok(out)
}

fn list_verified_tool_call_ids_on_conn(
    conn: &Connection,
    bot_id: &str,
    conversation_id: &str,
    project_id: &str,
) -> Result<HashSet<String>, DbError> {
    Ok(
        list_verified_tool_call_events_on_conn(conn, bot_id, conversation_id, project_id)?
            .into_iter()
            .map(|(call_id, _)| call_id)
            .collect(),
    )
}

fn is_passing_status_str(raw: Option<&str>) -> bool {
    matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("done_verified" | "passed" | "pass" | "ok" | "succeeded" | "verified")
    )
}

fn is_failing_status_str(raw: Option<&str>) -> bool {
    matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some(
            "failed"
                | "fail"
                | "error"
                | "errored"
                | "cancelled"
                | "canceled"
                | "timed_out"
                | "timeout"
                | "aborted"
                | "rejected"
                | "blocked"
        )
    )
}

fn obj_has_failure_flag(obj: &serde_json::Map<String, Value>) -> bool {
    obj.get("passed").and_then(Value::as_bool) == Some(false)
        || obj.get("success").and_then(Value::as_bool) == Some(false)
        || obj
            .get("exitCode")
            .and_then(Value::as_i64)
            .is_some_and(|c| c != 0)
        || obj
            .get("failed")
            .and_then(Value::as_u64)
            .is_some_and(|f| f > 0)
        || is_failing_status_str(obj.get("status").and_then(Value::as_str))
        || is_failing_status_str(obj.get("verdict").and_then(Value::as_str))
}

fn obj_has_passing_proof(obj: &serde_json::Map<String, Value>) -> bool {
    obj.get("passed").and_then(Value::as_bool) == Some(true)
        || obj.get("success").and_then(Value::as_bool) == Some(true)
        || obj.get("exitCode").and_then(Value::as_i64) == Some(0)
        || obj
            .get("passed")
            .and_then(Value::as_u64)
            .is_some_and(|p| p > 0)
        || is_passing_status_str(
            obj.get("status")
                .or_else(|| obj.get("verdict"))
                .and_then(Value::as_str),
        )
}

enum ChecksEntryEval {
    NoMatch,
    Passed,
    Rejected,
}

fn receipt_has_any_failed_check(obj: &serde_json::Map<String, Value>) -> bool {
    let Some(Value::Array(checks)) = obj.get("checks") else {
        return false;
    };
    checks
        .iter()
        .any(|entry| entry.as_object().is_some_and(obj_has_failure_flag))
}

fn eval_matching_checks_entry(
    obj: &serde_json::Map<String, Value>,
    accepted_kinds: &[&str],
) -> ChecksEntryEval {
    let Some(Value::Array(checks)) = obj.get("checks") else {
        return ChecksEntryEval::NoMatch;
    };
    let mut matched = false;
    for entry in checks {
        let Some(cobj) = entry.as_object() else {
            continue;
        };
        let label = ["kind", "check", "checkKey", "name", "id"]
            .iter()
            .filter_map(|k| cobj.get(*k).and_then(Value::as_str))
            .map(|s| s.trim().to_ascii_lowercase())
            .find(|s| !s.is_empty());
        if label
            .as_deref()
            .is_some_and(|l| accepted_kinds.contains(&l))
        {
            if obj_has_failure_flag(cobj) || !obj_has_passing_proof(cobj) {
                return ChecksEntryEval::Rejected;
            }
            matched = true;
        }
    }
    if matched {
        ChecksEntryEval::Passed
    } else {
        ChecksEntryEval::NoMatch
    }
}

fn is_lower_hex_exact(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_verified_real_af_run_receipt(
    obj: &serde_json::Map<String, Value>,
    project_id: &str,
    commit_sha: &str,
    row_run_done_sha: Option<&str>,
    row_tamper_sha: Option<&str>,
) -> bool {
    if obj.get("type").and_then(Value::as_str) != Some("af_run")
        || obj.get("terminalStatus").and_then(Value::as_str) != Some("done")
        || obj.get("runDoneVerified").and_then(Value::as_bool) != Some(true)
        || obj.get("tamperPassed").and_then(Value::as_bool) != Some(true)
        || obj.get("verificationPending").and_then(Value::as_bool) != Some(false)
    {
        return false;
    }
    if obj.get("repoId").and_then(Value::as_str) != Some(project_id) {
        return false;
    }
    if let Some(pid) = obj.get("projectId").and_then(Value::as_str)
        && pid != project_id
    {
        return false;
    }
    for key in ["delegationId", "stepId", "afRunId"] {
        if !obj
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            return false;
        }
    }
    if !obj
        .get("headCommitSha")
        .and_then(Value::as_str)
        .is_some_and(|s| is_full_commit_hex(s) && s.eq_ignore_ascii_case(commit_sha))
    {
        return false;
    }
    if let Some(summary_sha) = obj.get("summarySha").and_then(Value::as_str)
        && (!is_full_commit_hex(summary_sha) || !summary_sha.eq_ignore_ascii_case(commit_sha))
    {
        return false;
    }
    for key in [
        "runDoneEventSha256",
        "tamperVerdictSha256",
        "scopeExecOutputSha256",
        "compositeArtifactSha256",
    ] {
        if !obj
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| is_lower_hex_exact(s, 64))
        {
            return false;
        }
    }
    let receipt_done_sha = obj.get("runDoneEventSha256").and_then(Value::as_str);
    let receipt_tamper_sha = obj.get("tamperVerdictSha256").and_then(Value::as_str);
    match (row_run_done_sha, receipt_done_sha) {
        (Some(row_sha), Some(rec_sha)) if row_sha.eq_ignore_ascii_case(rec_sha) => {}
        _ => return false,
    }
    match (row_tamper_sha, receipt_tamper_sha) {
        (Some(row_sha), Some(rec_sha)) if row_sha.eq_ignore_ascii_case(rec_sha) => {}
        _ => return false,
    }
    true
}

fn receipt_binds_commit_and_passed(
    receipt_json: &str,
    project_id: &str,
    commit_sha: &str,
    check_key: &str,
    row_run_done_sha: Option<&str>,
    row_tamper_sha: Option<&str>,
) -> bool {
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(receipt_json) else {
        return false;
    };
    if let Some(repo_id) = obj.get("repoId").and_then(Value::as_str)
        && repo_id != project_id
    {
        return false;
    }
    if let Some(pid) = obj.get("projectId").and_then(Value::as_str)
        && pid != project_id
    {
        return false;
    }
    let commit_keys = [
        "headCommitSha",
        "headSha",
        "commitSha",
        "commit",
        "baseSha",
        "gitCommit",
        "summarySha",
    ];
    let mut matched_expected = false;
    for key in commit_keys {
        if let Some(val) = obj.get(key).and_then(Value::as_str).map(str::trim)
            && is_full_commit_hex(val)
        {
            if !val.eq_ignore_ascii_case(commit_sha) {
                return false;
            }
            matched_expected = true;
        }
    }
    if !matched_expected || obj_has_failure_flag(&obj) {
        return false;
    }
    if let Some(checks_val) = obj.get("checks")
        && !checks_val.is_array()
    {
        return false;
    }
    if receipt_has_any_failed_check(&obj) {
        return false;
    }
    let is_af_run_type = obj
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("af_run"));
    let is_real_af_run = is_verified_real_af_run_receipt(
        &obj,
        project_id,
        commit_sha,
        row_run_done_sha,
        row_tamper_sha,
    );
    if is_af_run_type && !is_real_af_run {
        return false;
    }
    let top_passed = obj_has_passing_proof(&obj) || is_real_af_run;
    if check_key == "tests" {
        if let Some(tests) = obj.get("tests").and_then(Value::as_object) {
            return !obj_has_failure_flag(tests) && obj_has_passing_proof(tests);
        }
        match eval_matching_checks_entry(&obj, &["tests", "test"]) {
            ChecksEntryEval::Passed => return true,
            ChecksEntryEval::Rejected => return false,
            ChecksEntryEval::NoMatch => {}
        }
        let explicit_tests = ["check", "checkKey", "kind"].iter().any(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "tests" | "test"))
        }) || ["testCommand", "testsCommand"].iter().any(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
        });
        return (explicit_tests && top_passed)
            || (is_real_af_run && !obj.contains_key("tests") && !obj.contains_key("checks"));
    }
    if check_key == "ci" {
        if let Some(ci) = obj.get("ci").and_then(Value::as_object) {
            return !obj_has_failure_flag(ci) && obj_has_passing_proof(ci);
        }
        match eval_matching_checks_entry(&obj, &["ci", "github_actions", "workflow"]) {
            ChecksEntryEval::Passed => return true,
            ChecksEntryEval::Rejected => return false,
            ChecksEntryEval::NoMatch => {}
        }
        let explicit_ci = ["check", "checkKey", "kind"].iter().any(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("ci"))
        }) || ["ciRunId", "workflowRunId", "runUrl"].iter().any(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
        });
        return (explicit_ci && top_passed)
            || (is_real_af_run && !obj.contains_key("ci") && !obj.contains_key("checks"));
    }
    top_passed
}

fn has_verified_commit_execution_ref_on_conn(
    conn: &Connection,
    project_id: &str,
    check_key: &str,
    evidence_ref: &str,
    commit_sha: Option<&str>,
) -> Result<bool, DbError> {
    let Some(sha) = commit_sha.filter(|s| is_full_commit_hex(s)) else {
        return Ok(false);
    };
    let mut stmt = conn.prepare(
        "SELECT receipt_json, run_done_event_sha256, tamper_verdict_sha256 FROM af_delegations \
         WHERE repo_id = ?1 AND status = 'DONE_VERIFIED' AND receipt_json IS NOT NULL \
           AND (delegation_id = ?2 OR af_run_id = ?2)",
    )?;
    let rows = stmt.query_map(params![project_id, evidence_ref], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    for r in rows {
        let (receipt, run_done_sha, tamper_sha) = r?;
        if receipt_binds_commit_and_passed(
            &receipt,
            project_id,
            sha,
            check_key,
            run_done_sha.as_deref(),
            tamper_sha.as_deref(),
        ) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn f64_matches(actual: f64, expected: f64) -> bool {
    actual.is_finite() && expected.is_finite() && (actual - expected).abs() <= METRIC_MATCH_EPSILON
}

fn is_valid_count_unit(unit: &str) -> bool {
    matches!(unit.trim().to_ascii_lowercase().as_str(), "count")
}

fn exact_u64_from_f64(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value >= (u64::MAX as f64) {
        return None;
    }
    let rounded = value as u64;
    ((rounded as f64) == value).then_some(rounded)
}

fn canonical_f64(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let len = values.len();
    if len % 2 == 1 {
        values[len / 2]
    } else {
        let a = values[len / 2 - 1];
        let b = values[len / 2];
        canonical_f64(a.midpoint(b))
    }
}

fn unit_to_ms_factor(unit: &str) -> Option<f64> {
    match unit.trim().to_ascii_lowercase().as_str() {
        "ms" | "millis" | "milliseconds" => Some(1.0),
        "s" | "sec" | "secs" | "second" | "seconds" => Some(1000.0),
        _ => None,
    }
}

fn extract_duration_ms(obj: &serde_json::Map<String, Value>) -> Option<f64> {
    if let Some(ms) = obj
        .get("durationMs")
        .or_else(|| obj.get("duration_ms"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
    {
        return Some(ms);
    }
    obj.get("seconds")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|s| s * 1000.0)
}

fn verify_tool_observation_on_conn(
    conn: &Connection,
    project_id: &str,
    bot_id: &str,
    conversation_id: &str,
    target: &str,
    metric: &str,
    unit: &str,
    obs: &Observation,
) -> Result<bool, DbError> {
    if obs.evidence_refs.is_empty() {
        return Ok(false);
    }
    let events = list_verified_tool_call_events_on_conn(conn, bot_id, conversation_id, project_id)?;
    let metric_norm = metric.trim().to_ascii_lowercase();
    let mut seen_refs = HashSet::new();
    let mut total_duration_ms = 0.0_f64;
    let mut count = 0u32;
    for ev_ref in &obs.evidence_refs {
        if !seen_refs.insert(ev_ref.as_str()) {
            continue;
        }
        let matching_event = events.iter().find(|(cid, obj)| {
            cid == ev_ref
                && obj
                    .get("tool")
                    .or_else(|| obj.get("toolName"))
                    .or_else(|| obj.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    == Some(target.trim())
        });
        let Some((_, obj)) = matching_event else {
            return Ok(false);
        };
        count += 1;
        match metric_norm.as_str() {
            "duration_ms" | "duration_sum" | "duration" | "latency_ms" | "latency" | "seconds" => {
                let Some(ms) = extract_duration_ms(obj) else {
                    return Ok(false);
                };
                total_duration_ms += ms;
            }
            "call_count" | "count" | "calls" => {}
            _ => return Ok(false),
        }
    }
    if count == 0 || obs.samples != count {
        return Ok(false);
    }
    match metric_norm.as_str() {
        "duration_ms" | "duration_sum" | "duration" | "latency_ms" | "latency" | "seconds" => {
            let Some(factor) = unit_to_ms_factor(unit) else {
                return Ok(false);
            };
            Ok(f64_matches(total_duration_ms / factor, obs.value))
        }
        "call_count" | "count" | "calls" => Ok(
            is_valid_count_unit(unit) && exact_u64_from_f64(obs.value) == Some(u64::from(count))
        ),
        _ => Ok(false),
    }
}

enum DelegationMetricSample {
    DurationSumMs(f64),
    DurationMedianMs(f64),
    Count(u64),
    Bool(bool),
    ExitCode(f64),
}

enum DelegationMetricAccum {
    Empty,
    DurationSumMs(f64),
    DurationMedianMs {
        values: Vec<f64>,
        multi_sample_seen: bool,
    },
    Count(u64),
    Bool(bool),
    ExitCode(bool),
}

fn extract_delegation_metric_in_obj(
    obj: &serde_json::Map<String, Value>,
    sub: Option<&serde_json::Map<String, Value>>,
    target: &str,
    metric_norm: &str,
    unit: &str,
    passed: bool,
) -> Option<DelegationMetricSample> {
    let stored_target = sub
        .and_then(|s| {
            s.get("target")
                .or_else(|| s.get("suite"))
                .or_else(|| s.get("jobId"))
        })
        .or_else(|| {
            obj.get("target")
                .or_else(|| obj.get("suite"))
                .or_else(|| obj.get("jobId"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if stored_target != Some(target.trim()) {
        return None;
    }
    let lookup_u64 = |keys: &[&str]| -> Option<u64> {
        for key in keys {
            if let Some(v) = sub.and_then(|s| s.get(*key)) {
                return v
                    .as_u64()
                    .or_else(|| v.as_f64().and_then(exact_u64_from_f64));
            }
            if let Some(v) = obj.get(*key) {
                return v
                    .as_u64()
                    .or_else(|| v.as_f64().and_then(exact_u64_from_f64));
            }
        }
        None
    };
    let lookup_f64 = |keys: &[&str]| -> Option<f64> {
        for key in keys {
            if let Some(v) = sub.and_then(|s| s.get(*key)).and_then(Value::as_f64)
                && v.is_finite()
            {
                return Some(v);
            }
            if let Some(v) = obj.get(*key).and_then(Value::as_f64)
                && v.is_finite()
            {
                return Some(v);
            }
        }
        None
    };
    match metric_norm {
        "duration_ms" | "duration_sum" | "duration" | "seconds" => {
            unit_to_ms_factor(unit)?;
            sub.and_then(extract_duration_ms)
                .or_else(|| extract_duration_ms(obj))
                .map(DelegationMetricSample::DurationSumMs)
        }
        "test_total" | "critical_path" => {
            unit_to_ms_factor(unit)?;
            sub.and_then(extract_duration_ms)
                .or_else(|| extract_duration_ms(obj))
                .map(DelegationMetricSample::DurationMedianMs)
        }
        "status" | "passed" | "run_done_verified" => {
            if matches!(
                unit.trim().to_ascii_lowercase().as_str(),
                "bool" | "status" | "flag" | "pass"
            ) {
                Some(DelegationMetricSample::Bool(passed))
            } else if is_valid_count_unit(unit) {
                lookup_u64(&["passed"]).map(DelegationMetricSample::Count)
            } else {
                None
            }
        }
        "passed_count" => {
            if !is_valid_count_unit(unit) {
                return None;
            }
            lookup_u64(&["passed"]).map(DelegationMetricSample::Count)
        }
        "failed" | "failed_count" => {
            if !is_valid_count_unit(unit) {
                return None;
            }
            lookup_u64(&["failed"]).map(DelegationMetricSample::Count)
        }
        "ignored" | "ignored_count" => {
            if !is_valid_count_unit(unit) {
                return None;
            }
            lookup_u64(&["ignored"]).map(DelegationMetricSample::Count)
        }
        "exit_code" => lookup_f64(&["exitCode", "exit_code"]).map(DelegationMetricSample::ExitCode),
        _ => None,
    }
}

fn extract_delegation_samples(
    obj: &serde_json::Map<String, Value>,
    sub: Option<&serde_json::Map<String, Value>>,
) -> Option<u64> {
    match sub
        .and_then(|s| s.get("samples"))
        .or_else(|| obj.get("samples"))
    {
        Some(v) => v.as_u64().filter(|n| *n > 0),
        None => Some(1),
    }
}

fn verify_commit_execution_observation_on_conn(
    conn: &Connection,
    project_id: &str,
    check_key: &str,
    target: &str,
    metric: &str,
    unit: &str,
    obs: &Observation,
    commit_sha: Option<&str>,
) -> Result<bool, DbError> {
    let Some(sha) = commit_sha.filter(|s| is_full_commit_hex(s)) else {
        return Ok(false);
    };
    if let Some(obs_commit) = obs.commit.as_deref()
        && !obs_commit.eq_ignore_ascii_case(sha)
    {
        return Ok(false);
    }
    if obs.evidence_refs.is_empty() || obs.samples == 0 {
        return Ok(false);
    }
    let metric_norm = metric.trim().to_ascii_lowercase();
    let mut stmt = conn.prepare(
        "SELECT delegation_id, af_run_id, receipt_json, run_done_event_sha256, tamper_verdict_sha256 FROM af_delegations \
         WHERE repo_id = ?1 AND status = 'DONE_VERIFIED' AND receipt_json IS NOT NULL \
           AND (delegation_id = ?2 OR af_run_id = ?2)",
    )?;
    let mut seen_refs = HashSet::new();
    let mut seen_delegations = HashSet::new();
    let mut seen_runs = HashSet::new();
    let mut total_samples = 0u64;
    let mut accum = DelegationMetricAccum::Empty;
    for ev_ref in &obs.evidence_refs {
        if !seen_refs.insert(ev_ref.as_str()) {
            continue;
        }
        let rows = stmt.query_map(params![project_id, ev_ref], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut matched_sample: Option<(u64, DelegationMetricSample)> = None;
        let mut matched_already_seen = false;
        for r in rows {
            let (delegation_id, af_run_id, receipt, run_done_sha, tamper_sha) = r?;
            if !receipt_binds_commit_and_passed(
                &receipt,
                project_id,
                sha,
                check_key,
                run_done_sha.as_deref(),
                tamper_sha.as_deref(),
            ) {
                continue;
            }
            let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&receipt) else {
                continue;
            };
            let sub = obj.get(check_key).and_then(Value::as_object).or_else(|| {
                obj.get("checks").and_then(Value::as_array).and_then(|arr| {
                    arr.iter().filter_map(Value::as_object).find(|entry| {
                        ["kind", "check", "checkKey", "name", "id"].iter().any(|k| {
                            entry
                                .get(*k)
                                .and_then(Value::as_str)
                                .is_some_and(|s| s.trim().eq_ignore_ascii_case(check_key))
                        })
                    })
                })
            });
            if let Some(metric_sample) =
                extract_delegation_metric_in_obj(&obj, sub, target, &metric_norm, unit, true)
                && let Some(sample_count) = extract_delegation_samples(&obj, sub)
            {
                let run_id = af_run_id.as_deref().filter(|s| !s.is_empty());
                if seen_delegations.contains(&delegation_id)
                    || run_id.is_some_and(|id| seen_runs.contains(id))
                {
                    matched_already_seen = true;
                    continue;
                }
                seen_delegations.insert(delegation_id);
                if let Some(id) = run_id {
                    seen_runs.insert(id.to_string());
                }
                matched_sample = Some((sample_count, metric_sample));
                break;
            }
        }
        if let Some((sample_count, metric_sample)) = matched_sample {
            total_samples = total_samples.saturating_add(sample_count);
            accum = match (accum, metric_sample) {
                (DelegationMetricAccum::Empty, DelegationMetricSample::DurationSumMs(ms)) => {
                    DelegationMetricAccum::DurationSumMs(ms)
                }
                (
                    DelegationMetricAccum::DurationSumMs(sum),
                    DelegationMetricSample::DurationSumMs(ms),
                ) => DelegationMetricAccum::DurationSumMs(sum + ms),
                (DelegationMetricAccum::Empty, DelegationMetricSample::DurationMedianMs(ms)) => {
                    DelegationMetricAccum::DurationMedianMs {
                        values: vec![ms],
                        multi_sample_seen: sample_count > 1,
                    }
                }
                (
                    DelegationMetricAccum::DurationMedianMs {
                        mut values,
                        multi_sample_seen,
                    },
                    DelegationMetricSample::DurationMedianMs(ms),
                ) => {
                    if multi_sample_seen || sample_count > 1 {
                        return Ok(false);
                    }
                    values.push(ms);
                    DelegationMetricAccum::DurationMedianMs {
                        values,
                        multi_sample_seen: false,
                    }
                }
                (DelegationMetricAccum::Empty, DelegationMetricSample::Count(v)) => {
                    DelegationMetricAccum::Count(v)
                }
                (DelegationMetricAccum::Count(sum), DelegationMetricSample::Count(v)) => {
                    let Some(next) = sum.checked_add(v) else {
                        return Ok(false);
                    };
                    DelegationMetricAccum::Count(next)
                }
                (DelegationMetricAccum::Empty, DelegationMetricSample::Bool(b)) => {
                    DelegationMetricAccum::Bool(b)
                }
                (DelegationMetricAccum::Bool(all), DelegationMetricSample::Bool(b)) => {
                    DelegationMetricAccum::Bool(all && b)
                }
                (DelegationMetricAccum::Empty, DelegationMetricSample::ExitCode(code)) => {
                    DelegationMetricAccum::ExitCode(f64_matches(code, obs.value))
                }
                (DelegationMetricAccum::ExitCode(all), DelegationMetricSample::ExitCode(code)) => {
                    DelegationMetricAccum::ExitCode(all && f64_matches(code, obs.value))
                }
                _ => return Ok(false),
            };
        } else if !matched_already_seen {
            return Ok(false);
        }
    }
    if total_samples == 0 || total_samples != u64::from(obs.samples) {
        return Ok(false);
    }
    let value_ok = match accum {
        DelegationMetricAccum::Empty => false,
        DelegationMetricAccum::DurationSumMs(sum_ms) => {
            unit_to_ms_factor(unit).is_some_and(|factor| f64_matches(sum_ms / factor, obs.value))
        }
        DelegationMetricAccum::DurationMedianMs { mut values, .. } => {
            let median_ms = median_f64(&mut values);
            unit_to_ms_factor(unit).is_some_and(|factor| f64_matches(median_ms / factor, obs.value))
        }
        DelegationMetricAccum::Count(sum) => {
            is_valid_count_unit(unit) && exact_u64_from_f64(obs.value) == Some(sum)
        }
        DelegationMetricAccum::Bool(all_passed) => all_passed && f64_matches(1.0, obs.value),
        DelegationMetricAccum::ExitCode(all_match) => all_match,
    };
    Ok(value_ok)
}

fn structured_entry_matches_measurement(
    entry: &serde_json::Map<String, Value>,
    project_id: &str,
    check_key: &str,
    target: &str,
    metric: &str,
    unit: &str,
    obs: &Observation,
) -> bool {
    if let Some(pid) = entry.get("projectId").and_then(Value::as_str)
        && pid != project_id
    {
        return false;
    }
    let check_match = entry
        .get("check")
        .or_else(|| entry.get("checkKey"))
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim() == check_key);
    let target_match = entry
        .get("target")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim() == target.trim());
    let metric_match = entry
        .get("metric")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim() == metric.trim());
    let unit_match = entry
        .get("unit")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim() == unit.trim());
    let value_match = entry
        .get("value")
        .and_then(Value::as_f64)
        .is_some_and(|v| f64_matches(v, obs.value));
    let samples_match = entry
        .get("samples")
        .and_then(Value::as_u64)
        .is_some_and(|v| v > 0 && v == u64::from(obs.samples));
    let input_digest_match = entry
        .get("inputDigest")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty() && s == obs.input_digest.trim());
    check_match
        && target_match
        && metric_match
        && unit_match
        && value_match
        && samples_match
        && input_digest_match
}

fn verify_general_observation_on_conn(
    conn: &Connection,
    project_id: &str,
    check_key: &str,
    target: &str,
    metric: &str,
    unit: &str,
    obs: &Observation,
) -> Result<bool, DbError> {
    if obs.evidence_refs.is_empty() {
        return Ok(false);
    }
    for ev_ref in &obs.evidence_refs {
        let mut matched = false;
        let tool_events: Option<String> = conn
            .query_row(
                "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1 AND linked_project_id = ?2 LIMIT 1",
                params![ev_ref, project_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if let Some(raw) = tool_events
            && let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw)
        {
            for item in items {
                if let Some(obj) = item.as_object()
                    && obj.get("kind").and_then(Value::as_str)
                        == Some("project_improvement_measurement")
                    && structured_entry_matches_measurement(
                        obj, project_id, check_key, target, metric, unit, obs,
                    )
                {
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            let lesson_raw: Option<String> = conn
                .query_row(
                    "SELECT lesson FROM self_improvement_lessons WHERE project_id = ?1 AND id = ?2 AND removed_at IS NULL LIMIT 1",
                    params![project_id, ev_ref],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(raw) = lesson_raw
                && let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw)
                && structured_entry_matches_measurement(
                    &obj, project_id, check_key, target, metric, unit, obs,
                )
            {
                matched = true;
            }
        }
        if !matched {
            return Ok(false);
        }
    }
    Ok(true)
}

fn verify_measurement_observation_on_conn(
    conn: &Connection,
    project_id: &str,
    bot_id: &str,
    conversation_id: &str,
    check_key: &str,
    target: &str,
    metric: &str,
    unit: &str,
    obs: &Observation,
    commit_sha: Option<&str>,
) -> Result<bool, DbError> {
    if check_key == "tools" {
        return verify_tool_observation_on_conn(
            conn,
            project_id,
            bot_id,
            conversation_id,
            target,
            metric,
            unit,
            obs,
        );
    }
    if matches!(check_key, "tests" | "ci") {
        return verify_commit_execution_observation_on_conn(
            conn, project_id, check_key, target, metric, unit, obs, commit_sha,
        );
    }
    verify_general_observation_on_conn(conn, project_id, check_key, target, metric, unit, obs)
}

pub fn verify_measurement_record_on_conn(
    conn: &Connection,
    project_id: &str,
    bot_id: &str,
    conversation_id: &str,
    record: &ImprovementMeasurementRecord,
    commit_sha: Option<&str>,
) -> Result<bool, DbError> {
    if record.project_id != project_id {
        return Ok(false);
    }
    let before_ok = verify_measurement_observation_on_conn(
        conn,
        project_id,
        bot_id,
        conversation_id,
        &record.check,
        &record.target,
        &record.metric,
        &record.unit,
        &record.before,
        record.before.commit.as_deref().or(commit_sha),
    )?;
    if !before_ok {
        return Ok(false);
    }
    if let Some(ref after) = record.after {
        return verify_measurement_observation_on_conn(
            conn,
            project_id,
            bot_id,
            conversation_id,
            &record.check,
            &record.target,
            &record.metric,
            &record.unit,
            after,
            after.commit.as_deref().or(commit_sha),
        );
    }
    Ok(true)
}

fn candidate_digest_matches_report(
    cand: &ImprovementCandidateRecord,
    report: &ImprovementReport,
    project_id: &str,
) -> bool {
    let Some(finding) = report.findings.iter().find(|f| {
        f.check == cand.check_key
            && f.target == cand.target
            && f.measurement_ids == cand.measurement_ids
    }) else {
        return false;
    };
    let mut measurements = Vec::new();
    for mid in &cand.measurement_ids {
        if let Some(m) = report.measurements.iter().find(|m| &m.id == mid) {
            measurements.push(m);
        } else {
            return false;
        }
    }
    let verified_refs: Vec<String> = cand
        .verified_evidence
        .get("verifiedRefs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let payload = canonical_candidate_evidence_payload(
        project_id,
        finding,
        report.commit.as_deref(),
        &cand.measurement_ids,
        &cand.evidence_refs,
        &verified_refs,
        &measurements,
    );
    sha256_lower_hex(payload.as_bytes()) == cand.evidence_digest
}

fn verify_candidate_measurements_on_conn(
    conn: &Connection,
    project_id: &str,
    bot_id: &str,
    conversation_id: &str,
    cand: &ImprovementCandidateRecord,
    report: &ImprovementReport,
) -> Result<bool, DbError> {
    if cand.measurement_ids.is_empty() {
        return Ok(false);
    }
    for mid in &cand.measurement_ids {
        let Some(record) = report.measurements.iter().find(|m| &m.id == mid) else {
            return Ok(false);
        };
        if record.check != cand.check_key || record.target != cand.target {
            return Ok(false);
        }
        if !verify_measurement_record_on_conn(
            conn,
            project_id,
            bot_id,
            conversation_id,
            record,
            cand.base_sha.as_deref().or(report.commit.as_deref()),
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn has_verified_project_evidence_ref_for_check_on_conn(
    conn: &Connection,
    project_id: &str,
    bot_id: &str,
    conversation_id: &str,
    check_key: &str,
    evidence_ref: &str,
    commit_sha: Option<&str>,
) -> Result<bool, DbError> {
    if check_key == "tools" {
        let tool_ids =
            list_verified_tool_call_ids_on_conn(conn, bot_id, conversation_id, project_id)?;
        return Ok(tool_ids.contains(evidence_ref));
    }
    if matches!(check_key, "tests" | "ci") {
        return has_verified_commit_execution_ref_on_conn(
            conn,
            project_id,
            check_key,
            evidence_ref,
            commit_sha,
        );
    }
    let msg_has_structured: Option<String> = conn
        .query_row(
            "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1 AND linked_project_id = ?2 LIMIT 1",
            params![evidence_ref, project_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    if let Some(raw) = msg_has_structured
        && let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw)
        && items.iter().any(|item| {
            item.as_object().is_some_and(|obj| {
                obj.get("kind").and_then(Value::as_str) == Some("project_improvement_measurement")
                    && obj.get("check").and_then(Value::as_str) == Some(check_key)
                    && obj
                        .get("projectId")
                        .and_then(Value::as_str)
                        .is_none_or(|p| p == project_id)
            })
        })
    {
        return Ok(true);
    }
    let lesson_raw: Option<String> = conn
        .query_row(
            "SELECT lesson FROM self_improvement_lessons WHERE project_id = ?1 AND id = ?2 AND removed_at IS NULL LIMIT 1",
            params![project_id, evidence_ref],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(raw) = lesson_raw
        && let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw)
        && obj.get("check").and_then(Value::as_str) == Some(check_key)
        && obj.get("target").and_then(Value::as_str).is_some()
        && obj.get("metric").and_then(Value::as_str).is_some()
        && obj.get("value").and_then(Value::as_f64).is_some()
    {
        return Ok(true);
    }
    Ok(false)
}

fn refute_request_payload_sha256(input: &StartRefutationDbInput<'_>) -> String {
    let payload = json!({
        "projectId": input.project_id,
        "reportId": input.report_id,
        "candidateId": input.candidate_id,
        "expectedRevision": input.expected_revision,
        "clientMessageId": input.client_message_id,
    });
    sha256_lower_hex(
        serde_json::to_string(&payload)
            .unwrap_or_default()
            .as_bytes(),
    )
}

fn is_reviewer_quota_blocked_on_conn(conn: &Connection, bot_id: &str) -> Result<bool, DbError> {
    let binding: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT pb.harness, pb.account_id FROM bots b \
             INNER JOIN provider_bindings pb ON pb.binding_id = b.binding_id \
             WHERE b.bot_id = ?1 LIMIT 1",
            params![bot_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((harness, bound_account_id)) = binding else {
        return Ok(true);
    };
    let (target_account_id, norm_provider, expected_gen) = match bound_account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(acc_id) => {
            let acc_row: Option<(String, i64, bool, bool)> = conn
                .query_row(
                    "SELECT provider_kind, auth_generation, enabled, archived_at IS NOT NULL \
                     FROM provider_accounts WHERE id = ?1 LIMIT 1",
                    params![acc_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            let Some((provider_kind, auth_gen, enabled, archived)) = acc_row else {
                return Ok(true);
            };
            if !enabled || archived {
                return Ok(true);
            }
            let norm =
                normalize_provider_id(&provider_kind.trim().to_ascii_lowercase()).to_string();
            (acc_id.to_string(), norm, auth_gen.max(1))
        }
        None => {
            let norm = normalize_provider_id(&harness.trim().to_ascii_lowercase()).to_string();
            (format!("default:{norm}"), norm, 0i64)
        }
    };
    let mut stmt = conn.prepare(
        "SELECT provider, status, used_percent, resets_at, observed_at \
         FROM rate_limit_windows \
         WHERE account_id = ?1 AND auth_generation = ?2",
    )?;
    let rows = stmt.query_map(params![target_account_id, expected_gen], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<f64>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let now = chrono::Utc::now();
    let max_age = chrono::Duration::seconds(QUOTA_WINDOW_MAX_AGE_SECS);
    let max_future_skew = chrono::Duration::seconds(QUOTA_FUTURE_SKEW_SECS);
    let mut has_fresh_active_unblocked = false;
    for r in rows {
        let (row_provider, status, used_percent, resets_at, observed_at) = r?;
        let row_lower = row_provider.trim().to_ascii_lowercase();
        let row_norm = normalize_provider_id(&row_lower);
        if row_norm != norm_provider {
            continue;
        }
        let status_norm = status.trim().to_ascii_lowercase();
        let blocked_status = matches!(
            status_norm.as_str(),
            "limited" | "restricted" | "rejected" | "blocked" | "exhausted" | "rate_limited"
        );
        let reset_opt = resets_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let parsed_reset = reset_opt.and_then(|raw| {
            chrono::DateTime::parse_from_rfc3339(raw)
                .ok()
                .map(|dt| dt.with_timezone(&chrono::Utc))
        });
        let exhausted_pct = used_percent.is_some_and(|p| !p.is_finite() || p >= 100.0);
        if blocked_status {
            if parsed_reset.is_none_or(|dt| dt > now) {
                return Ok(true);
            }
            continue;
        }
        if !matches!(status_norm.as_str(), "ok" | "warning") {
            continue;
        }
        if !matches!(used_percent, Some(p) if p.is_finite() && p < 100.0) {
            if exhausted_pct && parsed_reset.is_none_or(|dt| dt > now) {
                return Ok(true);
            }
            continue;
        }
        let Ok(obs_dt) = chrono::DateTime::parse_from_rfc3339(observed_at.trim()) else {
            continue;
        };
        let obs_utc = obs_dt.with_timezone(&chrono::Utc);
        if obs_utc > now + max_future_skew || now - obs_utc > max_age {
            continue;
        }
        let window_active = match (reset_opt, parsed_reset) {
            (Some(_), Some(dt)) => dt > now,
            (Some(_), None) => false,
            (None, _) => true,
        };
        if window_active {
            has_fresh_active_unblocked = true;
        }
    }
    Ok(!has_fresh_active_unblocked)
}

impl BotsDb<'_> {
    pub fn list_verified_tool_call_ids_for_project_conv(
        &self,
        bot_id: &str,
        conversation_id: &str,
        project_id: &str,
    ) -> Result<HashSet<String>, DbError> {
        self.with_conn(|conn| {
            list_verified_tool_call_ids_on_conn(conn, bot_id, conversation_id, project_id)
        })
    }

    pub fn has_verified_project_evidence_ref_for_check(
        &self,
        project_id: &str,
        bot_id: &str,
        conversation_id: &str,
        check_key: &str,
        evidence_ref: &str,
        commit_sha: Option<&str>,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            has_verified_project_evidence_ref_for_check_on_conn(
                conn,
                project_id,
                bot_id,
                conversation_id,
                check_key,
                evidence_ref,
                commit_sha,
            )
        })
    }

    pub fn verify_improvement_measurement_evidence(
        &self,
        project_id: &str,
        bot_id: &str,
        conversation_id: &str,
        record: &ImprovementMeasurementRecord,
        commit_sha: Option<&str>,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            verify_measurement_record_on_conn(
                conn,
                project_id,
                bot_id,
                conversation_id,
                record,
                commit_sha,
            )
        })
    }

    pub fn start_improvement_refutation(
        &self,
        input: StartRefutationDbInput<'_>,
    ) -> Result<StartRefutationDbOutcome, DbError> {
        check_secret_verdict(inspect_text_for_persistence(input.client_message_id))?;
        inspect_md_clean(input.client_message_id)?;
        let now = now_millis();
        let payload_sha256 = refute_request_payload_sha256(&input);
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            let report = get_report_on_conn(tx, input.project_id, input.report_id)?;
            if let Some((stored_cid, stored_turn, stored_sha, stored_rev, stored_expected_rev, stored_created_at)) = tx
                .query_row(
                    "SELECT candidate_id, review_turn_id, payload_sha256, revision, expected_revision, created_at \
                     FROM improvement_refutation_requests \
                     WHERE project_id = ?1 AND report_id = ?2 AND client_message_id = ?3 LIMIT 1",
                    params![input.project_id, input.report_id, input.client_message_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, i64>(4)?,
                            row.get::<_, i64>(5)?,
                        ))
                    },
                )
                .optional()?
            {
                if stored_sha == payload_sha256
                    && stored_cid == input.candidate_id
                    && stored_expected_rev == input.expected_revision as i64
                    && stored_rev >= 1
                    && stored_created_at > 0
                {
                    return Ok(StartRefutationDbOutcome::Replayed {
                        report_id: input.report_id.to_string(),
                        candidate_id: stored_cid,
                        review_turn_id: stored_turn,
                    });
                }
                return Err(DbError::Conflict {
                    code: "request_conflict",
                    message: "clientMessageId already used for another refutation request"
                        .to_string(),
                });
            }
            if report.source_evidence_invalidated {
                return Err(stale_report("Source evidence message was deleted"));
            }
            if report.status_code != ImprovementReportStatus::Ready {
                return Err(stale_report("Only ready reports can be refuted"));
            }
            if report.revision != input.expected_revision {
                return Err(stale_report("Report revision does not match expectedRevision"));
            }
            let Some(cand) = get_candidate_on_conn(
                tx,
                input.report_id,
                report.revision,
                input.candidate_id,
            )?
            else {
                return Err(not_found_report("Improvement candidate not found"));
            };
            if cand.reason_code.as_deref() == Some("refutation_running")
                && cand.review_turn_id.is_some()
                && !is_refutation_lease_expired(&cand, now)
            {
                return Err(DbError::Conflict {
                    code: "request_conflict",
                    message: "A refutation turn is already running for this candidate".to_string(),
                });
            }
            if ensure_not_estopped_on_conn(tx).is_err() {
                return Err(DbError::Conflict {
                    code: "reviewer_unavailable",
                    message: "Independent reviewer is unavailable during emergency stop"
                        .to_string(),
                });
            }
            let candidate_reviewers: Vec<String> = match input.preferred_reviewer_id {
                Some(pref) => tx
                    .query_row(
                        "SELECT b.bot_id \
                         FROM bots b \
                         INNER JOIN desk_flags f ON f.key = 'bot_project_id:' || b.bot_id \
                         WHERE b.bot_id = ?1 AND b.state = 'active' AND lower(b.bot_id) <> lower(?2) \
                           AND b.binding_id IS NOT NULL AND trim(f.value) = ?3 \
                         LIMIT 1",
                        params![pref, cand.proposer_id, input.project_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .into_iter()
                    .collect(),
                None => {
                    let mut stmt = tx.prepare(
                        "SELECT b.bot_id \
                         FROM bots b \
                         INNER JOIN desk_flags f ON f.key = 'bot_project_id:' || b.bot_id \
                         WHERE b.state = 'active' AND lower(b.bot_id) <> lower(?1) \
                           AND b.binding_id IS NOT NULL AND trim(f.value) = ?2 \
                         ORDER BY b.created_at ASC, b.bot_id ASC",
                    )?;
                    let rows =
                        stmt.query_map(params![cand.proposer_id, input.project_id], |row| {
                            row.get(0)
                        })?;
                    let mut ids = Vec::new();
                    for r in rows {
                        ids.push(r?);
                    }
                    ids
                }
            };
            let mut chosen_reviewer: Option<String> = None;
            for bot_id in candidate_reviewers {
                if !is_reviewer_quota_blocked_on_conn(tx, &bot_id)? {
                    chosen_reviewer = Some(bot_id);
                    break;
                }
            }
            let Some(reviewer_id) = chosen_reviewer else {
                return Err(DbError::Conflict {
                    code: "reviewer_unavailable",
                    message: "No independent active reviewer bot is available".to_string(),
                });
            };
            let review_turn_id = format!("revturn_{}", new_uuid().replace('-', ""));
            tx.execute(
                "INSERT INTO improvement_refutation_requests \
                 (project_id, report_id, revision, client_message_id, candidate_id, expected_revision, payload_sha256, review_turn_id, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    input.project_id,
                    input.report_id,
                    report.revision as i64,
                    input.client_message_id,
                    input.candidate_id,
                    input.expected_revision as i64,
                    payload_sha256,
                    review_turn_id,
                    now,
                ],
            )?;
            tx.execute(
                "UPDATE improvement_candidates \
                 SET reviewer_id = ?1, review_turn_id = ?2, verdict = 'needs_check', reason_code = 'refutation_running', updated_at = ?3 \
                 WHERE report_id = ?4 AND revision = ?5 AND candidate_id = ?6",
                params![
                    reviewer_id,
                    review_turn_id,
                    now,
                    input.report_id,
                    report.revision as i64,
                    input.candidate_id,
                ],
            )?;
            Ok(StartRefutationDbOutcome::Started {
                report_id: input.report_id.to_string(),
                candidate_id: input.candidate_id.to_string(),
                review_turn_id,
                reviewer_id,
            })
        }))
    }

    pub fn apply_host_refutation_result(
        &self,
        input: ApplyHostRefutationDbInput<'_>,
    ) -> Result<ImprovementCandidateRecord, DbError> {
        let Some(parsed_verdict) = RefutationVerdict::parse_strict(input.verdict_raw) else {
            return Err(DbError::InvalidInput {
                code: "invalid_verdict",
                message: "Unknown refutation verdict".to_string(),
            });
        };
        let now = now_millis();
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            let report = get_report_on_conn(tx, input.project_id, input.report_id)?;
            if report.status_code != ImprovementReportStatus::Ready {
                return Err(stale_report("Only ready reports can accept refutation results"));
            }
            if report.revision != input.expected_revision {
                return Err(stale_report("Report revision changed during refutation"));
            }
            let Some(cand) = get_candidate_on_conn(
                tx,
                input.report_id,
                report.revision,
                input.candidate_id,
            )?
            else {
                return Err(not_found_report("Improvement candidate not found"));
            };
            if cand.review_turn_id.as_deref() != Some(input.review_turn_id) {
                return Err(stale_report("Refutation turn does not match candidate"));
            }
            if cand.reason_code.as_deref() != Some("refutation_running") {
                return Err(stale_report("Candidate refutation is already finalized or not running"));
            }
            if is_refutation_lease_expired(&cand, now) {
                return Err(stale_report("Refutation turn exceeded its lease timeout"));
            }
            let proposer = input.proposer_id.trim();
            let reviewer = input.reviewer_id.trim();
            if proposer.is_empty()
                || reviewer.is_empty()
                || proposer.eq_ignore_ascii_case(reviewer)
                || cand.proposer_id.trim().eq_ignore_ascii_case(reviewer)
            {
                return Err(DbError::Conflict {
                    code: "self_review_forbidden",
                    message: "Proposer cannot refute its own candidate".to_string(),
                });
            }
            if cand.reviewer_id.as_deref() != Some(reviewer) {
                return Err(DbError::Conflict {
                    code: "reviewer_mismatch",
                    message: "Reviewer does not match the assigned independent reviewer"
                        .to_string(),
                });
            }
            let reviewer_project = bot_flag_on_conn(tx, "bot_project_id", reviewer)?
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if reviewer_project.as_deref() != Some(input.project_id) {
                return Err(DbError::Conflict {
                    code: "reviewer_mismatch",
                    message: "Reviewer is not bound to the target project".to_string(),
                });
            }
            inspect_string_slice_clean(input.checks)?;
            inspect_string_slice_clean(input.counter_evidence)?;
            inspect_string_slice_clean(input.unchecked)?;
            let checks_json = serde_json::to_string(input.checks)?;
            let counter_json = serde_json::to_string(input.counter_evidence)?;
            let unchecked_json = serde_json::to_string(input.unchecked)?;
            inspect_json_str_clean(&checks_json)?;
            inspect_json_str_clean(&counter_json)?;
            inspect_json_str_clean(&unchecked_json)?;
            if report.source_evidence_invalidated {
                invalidate_candidates_for_deleted_source_on_conn(
                    tx,
                    input.report_id,
                    report.revision,
                    now,
                )?;
                return get_candidate_on_conn(tx, input.report_id, report.revision, input.candidate_id)?
                    .ok_or_else(|| not_found_report("Updated candidate not found"));
            }
            let cand_verified_flag = cand
                .verified_evidence
                .get("verified")
                .and_then(Value::as_bool)
                == Some(true);
            let mut cand_db_refs_verified = !cand.evidence_refs.is_empty();
            if cand_db_refs_verified {
                for ev_ref in &cand.evidence_refs {
                    let ok = has_verified_project_evidence_ref_for_check_on_conn(
                        tx,
                        input.project_id,
                        &report.bot_id,
                        &report.conversation_id,
                        &cand.check_key,
                        ev_ref,
                        cand.base_sha.as_deref(),
                    )?;
                    if !ok {
                        cand_db_refs_verified = false;
                        break;
                    }
                }
            }
            let expected_refs: HashSet<&str> =
                cand.evidence_refs.iter().map(String::as_str).collect();
            let submitted_refs: HashSet<&str> =
                input.evidence_refs.iter().map(String::as_str).collect();
            let refs_match_candidate =
                !expected_refs.is_empty() && submitted_refs == expected_refs;
            let parsed_report = serde_json::from_str::<ImprovementReport>(&report.report_json).ok();
            let (digest_matches_report, measurements_verified) = if let Some(ref rep) = parsed_report {
                let d_ok = candidate_digest_matches_report(&cand, rep, input.project_id);
                let m_ok = verify_candidate_measurements_on_conn(
                    tx,
                    input.project_id,
                    &report.bot_id,
                    &report.conversation_id,
                    &cand,
                    rep,
                )?;
                (d_ok, m_ok)
            } else {
                (false, false)
            };
            let required_checks = required_refutation_checks(&cand.check_scope);
            let checks_complete = required_checks
                .iter()
                .all(|req| input.checks.iter().any(|c| c == req));
            let base_sha_drifted = cand.base_sha.as_deref() != input.base_sha
                || (cand.check_scope == "coding" && report.base_sha.as_deref() != input.base_sha);
            let head_unreadable =
                cand.check_scope == "coding" && input.unchecked.iter().any(|u| u == "head_unreadable");
            let missing_commit = cand.check_scope == "coding"
                && cand
                    .base_sha
                    .as_deref()
                    .is_none_or(|s| !is_full_commit_hex(s));
            let (effective_verdict, reason_code) = if base_sha_drifted {
                (RefutationVerdict::NeedsCheck, Some("stale_base_sha"))
            } else if cand.evidence_digest != input.evidence_digest || !digest_matches_report {
                (RefutationVerdict::NeedsCheck, Some("stale_evidence"))
            } else if missing_commit {
                (RefutationVerdict::NeedsCheck, Some("missing_commit"))
            } else if head_unreadable {
                (RefutationVerdict::NeedsCheck, Some("head_unreadable"))
            } else if !input.counter_evidence.is_empty() {
                (RefutationVerdict::Keep, Some("counter_evidence_found"))
            } else {
                match parsed_verdict {
                    RefutationVerdict::Keep => {
                        (RefutationVerdict::Keep, Some("counter_evidence_found"))
                    }
                    RefutationVerdict::NeedsCheck => {
                        if !input.evidence_verified
                            || !cand_verified_flag
                            || !cand_db_refs_verified
                            || !measurements_verified
                        {
                            (RefutationVerdict::NeedsCheck, Some("evidence_unverified"))
                        } else if !refs_match_candidate
                            || input.unchecked.iter().any(|u| {
                                u.starts_with("missing_required_checks:")
                                    || u == "reviewer_evidence_refs_mismatch"
                            })
                        {
                            (RefutationVerdict::NeedsCheck, Some("incomplete_refutation"))
                        } else {
                            (
                                RefutationVerdict::NeedsCheck,
                                Some("refutation_needs_check"),
                            )
                        }
                    }
                    RefutationVerdict::Proceed => {
                        if !input.evidence_verified
                            || !cand_verified_flag
                            || !cand_db_refs_verified
                            || !measurements_verified
                        {
                            (RefutationVerdict::NeedsCheck, Some("evidence_unverified"))
                        } else if !refs_match_candidate
                            || !checks_complete
                            || !input.unchecked.is_empty()
                            || input.evidence_refs.is_empty()
                        {
                            (RefutationVerdict::NeedsCheck, Some("incomplete_refutation"))
                        } else {
                            (RefutationVerdict::Proceed, None)
                        }
                    }
                }
            };
            tx.execute(
                "UPDATE improvement_candidates \
                 SET refutation_checks_json = ?1, counter_evidence_json = ?2, unchecked_json = ?3, verdict = ?4, reason_code = ?5, updated_at = ?6 \
                 WHERE report_id = ?7 AND revision = ?8 AND candidate_id = ?9 \
                   AND reviewer_id = ?10 AND review_turn_id = ?11 AND reason_code = 'refutation_running'",
                params![
                    checks_json,
                    counter_json,
                    unchecked_json,
                    effective_verdict.as_str(),
                    reason_code,
                    now,
                    input.report_id,
                    report.revision as i64,
                    input.candidate_id,
                    reviewer,
                    input.review_turn_id,
                ],
            )?;
            get_candidate_on_conn(tx, input.report_id, report.revision, input.candidate_id)?
                .ok_or_else(|| not_found_report("Updated candidate not found"))
        }))
    }

    pub fn fail_improvement_refutation(
        &self,
        input: FailImprovementRefutationDbInput<'_>,
    ) -> Result<bool, DbError> {
        let now = now_millis();
        let safe_detail = input.detail.trim();
        let unchecked_json = if safe_detail.is_empty() {
            "[]".to_string()
        } else {
            inspect_text_clean(safe_detail)?;
            inspect_md_clean(safe_detail)?;
            serde_json::to_string(&vec![safe_detail])?
        };
        inspect_json_str_clean(&unchecked_json)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE improvement_candidates \
                     SET verdict = 'needs_check', reason_code = ?1, unchecked_json = ?2, updated_at = ?3 \
                     WHERE report_id = ?4 AND candidate_id = ?5 \
                       AND reviewer_id = ?6 AND review_turn_id = ?7 \
                       AND reason_code = 'refutation_running' \
                       AND EXISTS (SELECT 1 FROM improvement_reports r WHERE r.report_id = improvement_candidates.report_id AND r.project_id = ?8 AND r.revision = improvement_candidates.revision)",
                    params![
                        input.reason_code,
                        unchecked_json,
                        now,
                        input.report_id,
                        input.candidate_id,
                        input.reviewer_id,
                        input.review_turn_id,
                        input.project_id,
                    ],
                )?;
                Ok(changed == 1)
            })
        })
    }

    pub fn select_improvement_candidate(
        &self,
        input: SelectImprovementCandidateDbInput<'_>,
    ) -> Result<SelectImprovementCandidateDbOutcome, DbError> {
        check_secret_verdict(inspect_text_for_persistence(input.client_message_id))?;
        inspect_md_clean(input.client_message_id)?;
        let now = now_millis();
        let request_sha256 = sha256_lower_hex(
            json!({
                "projectId": input.project_id,
                "reportId": input.report_id,
                "candidateId": input.candidate_id,
                "expectedRevision": input.expected_revision,
            })
            .to_string()
            .as_bytes(),
        );
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            if let Some((stored_cid, stored_req_sha, stored_approval_id, stored_epoch, stored_payload_sha)) = tx
                .query_row(
                    "SELECT candidate_id, request_sha256, approval_id, policy_epoch, payload_sha256 \
                     FROM improvement_selection_requests \
                     WHERE project_id = ?1 AND report_id = ?2 AND client_message_id = ?3 LIMIT 1",
                    params![input.project_id, input.report_id, input.client_message_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?
            {
                if stored_req_sha == request_sha256 && stored_cid == input.candidate_id {
                    return Ok(SelectImprovementCandidateDbOutcome::Replayed {
                        report_id: input.report_id.to_string(),
                        candidate_id: stored_cid,
                        approval_id: stored_approval_id,
                        policy_epoch: stored_epoch,
                        payload_sha256: stored_payload_sha,
                    });
                }
                return Err(DbError::Conflict {
                    code: "request_conflict",
                    message: "clientMessageId already used for another selection request"
                        .to_string(),
                });
            }
            let report = get_report_on_conn(tx, input.project_id, input.report_id)?;
            if report.source_evidence_invalidated {
                return Err(stale_report("Source evidence message was deleted"));
            }
            if report.status_code != ImprovementReportStatus::Ready {
                return Err(stale_report("Only ready reports can be selected"));
            }
            if report.revision != input.expected_revision {
                return Err(stale_report("Report revision does not match expectedRevision"));
            }
            let Some(cand) = report
                .candidates
                .iter()
                .find(|c| c.candidate_id == input.candidate_id)
                .cloned()
            else {
                return Err(not_found_report("Improvement candidate not found"));
            };
            let existing_selection: Option<String> = tx
                .query_row(
                    "SELECT candidate_id FROM improvement_selection_requests \
                     WHERE report_id = ?1 AND revision = ?2 LIMIT 1",
                    params![input.report_id, report.revision as i64],
                    |row| row.get(0),
                )
                .optional()?;
            if existing_selection.is_some() || report.selected_candidate_id.is_some() {
                return Err(DbError::Conflict {
                    code: "selection_conflict",
                    message: "A candidate has already been selected for this report".to_string(),
                });
            }
            if is_report_only_candidate_with_risk(
                &cand.check_key,
                &cand.action_kind,
                &cand.target,
                &cand.task,
                Some(cand.risk.as_str()),
            ) {
                return Err(DbError::Forbidden {
                    code: "report_only",
                    message: "This proposal is report-only in P0 and cannot be selected"
                        .to_string(),
                });
            }
            if cand.verdict != RefutationVerdict::Proceed {
                return Err(DbError::Conflict {
                    code: "refutation_required",
                    message: "Independent refutation with verdict 'proceed' is required before selection".to_string(),
                });
            }
            let (Some(review_turn_id), Some(reviewer_id)) = (
                cand.review_turn_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
                cand.reviewer_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) else {
                return Err(DbError::Conflict {
                    code: "refutation_required",
                    message: "Independent review record is missing for selected candidate"
                        .to_string(),
                });
            };
            if reviewer_id.eq_ignore_ascii_case(cand.proposer_id.trim()) {
                return Err(DbError::Conflict {
                    code: "refutation_required",
                    message: "Self-review cannot authorize candidate selection".to_string(),
                });
            }
            let review_req_exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM improvement_refutation_requests \
                 WHERE report_id = ?1 AND revision = ?2 AND candidate_id = ?3 AND review_turn_id = ?4)",
                params![
                    input.report_id,
                    report.revision as i64,
                    cand.candidate_id,
                    review_turn_id
                ],
                |row| row.get(0),
            )?;
            if !review_req_exists {
                return Err(stale_report(
                    "Pinned independent review request record is missing",
                ));
            }
            if !has_complete_proceed_review(&cand) {
                return Err(stale_report(
                    "Pinned independent review checks are incomplete or contain counter-evidence",
                ));
            }
            if cand.approval_id.is_some() {
                return Err(DbError::Conflict {
                    code: "selection_conflict",
                    message: "Candidate already has an approval binding".to_string(),
                });
            }
            let project_mode: String = tx
                .query_row(
                    "SELECT project_mode FROM projects WHERE id = ?1 LIMIT 1",
                    [input.project_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| not_found_report("Project not found"))?;
            if cand.check_scope == "coding" {
                if project_mode != "coding" {
                    return Err(stale_report(
                        "Coding improvement candidates require a coding project",
                    ));
                }
                let Some(expected_base) = cand.base_sha.as_deref() else {
                    return Err(stale_report("Coding candidate missing baseSha"));
                };
                if !is_full_commit_hex(expected_base) {
                    return Err(stale_report("Coding candidate has invalid baseSha"));
                }
                if !input.head_readable || input.head_sha != Some(expected_base) {
                    return Err(stale_report(
                        "Repository HEAD commit does not match candidate baseSha",
                    ));
                }
            }
            ensure_not_estopped_on_conn(tx)?;
            let (bot_state, live_epoch): (String, i64) = tx
                .query_row(
                    "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                    [&report.bot_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| not_found_report("Bot not found"))?;
            if bot_state != "active" {
                return Err(DbError::Conflict {
                    code: "bot_not_active",
                    message: format!("Bot {} is not active (state={bot_state})", report.bot_id),
                });
            }
            let action_class = if cand.check_scope == "coding" {
                "af_delegate"
            } else if cand.action_kind == "lesson_add"
                || cand.check_key == "recurrence"
                || cand.action_kind == "bot_instruction_proposal"
            {
                "write_scoped"
            } else if matches!(cand.action_kind.as_str(), "doc_draft" | "general_proposal") {
                "draft_local"
            } else {
                return Err(DbError::Forbidden {
                    code: "report_only",
                    message: "Unknown improvement action kind is report-only in P0".to_string(),
                });
            };
            let payload_sha256 = if action_class == "af_delegate" {
                crate::af_delegations::af_delegate_payload_sha256(
                    input.public_project_id,
                    &cand.task,
                )
            } else {
                sha256_lower_hex(
                    json!([
                        input.project_id,
                        report.report_id,
                        report.revision,
                        cand.candidate_id,
                        action_class,
                        cand.target,
                        cand.task,
                        cand.evidence_digest,
                    ])
                    .to_string()
                    .as_bytes(),
                )
            };
            let run_id = format!("impr_run_{}", new_uuid().replace('-', ""));
            let step_id = format!("impr_{}", &new_uuid().replace('-', "")[..16]);
            tx.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, tokens_used, created_at, updated_at) \
                 VALUES (?1, ?2, 'research', ?1, 'owner', 1, 1, ?3, 'WAITING_APPROVAL', 1, 0, ?4, ?4)",
                params![run_id, report.bot_id, live_epoch, now],
            )?;
            let explicit_approval_id = format!("{IMPROVEMENT_APPROVAL_ID_PREFIX}{}", new_uuid());
            let approval = crate::write_bots::insert_bot_approval_with_id_on_tx(
                tx,
                &crate::write_bots::CreateBotApprovalBoundInput {
                    bot_id: &report.bot_id,
                    run_id: &run_id,
                    action_id: &step_id,
                    action_class,
                    reversible: false,
                    tainted: true,
                    payload_sha256: &payload_sha256,
                    ttl_sec: GENERAL_APPROVAL_TTL_SEC,
                    channel: None,
                },
                now,
                Some(&explicit_approval_id),
            )?;
            let approval_id = approval["approvalId"]
                .as_str()
                .ok_or_else(|| DbError::Conflict {
                    code: "approval_create_failed",
                    message: "Missing approvalId after approval insert".to_string(),
                })?
                .to_string();
            let policy_epoch = approval["policyEpoch"].as_i64().unwrap_or(live_epoch);
            tx.execute(
                "INSERT INTO improvement_selection_requests \
                 (project_id, report_id, revision, client_message_id, candidate_id, expected_revision, request_sha256, approval_id, run_id, step_id, action_class, policy_epoch, payload_sha256, base_sha, evidence_digest, review_turn_id, reviewer_id, review_evidence_digest, handoff_status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 'pending', ?19, ?19)",
                params![
                    input.project_id,
                    input.report_id,
                    report.revision as i64,
                    input.client_message_id,
                    cand.candidate_id,
                    input.expected_revision as i64,
                    request_sha256,
                    approval_id,
                    run_id,
                    step_id,
                    action_class,
                    policy_epoch,
                    payload_sha256,
                    cand.base_sha.as_deref(),
                    cand.evidence_digest,
                    review_turn_id,
                    reviewer_id,
                    cand.evidence_digest,
                    now,
                ],
            )?;
            let report_changed = tx.execute(
                "UPDATE improvement_reports \
                 SET selected_candidate_id = ?1, updated_at = ?2 \
                 WHERE report_id = ?3 AND revision = ?4 AND selected_candidate_id IS NULL",
                params![cand.candidate_id, now, input.report_id, report.revision as i64],
            )?;
            if report_changed != 1 {
                return Err(DbError::Conflict {
                    code: "selection_conflict",
                    message: "Report selection already committed concurrently".to_string(),
                });
            }
            let cand_changed = tx.execute(
                "UPDATE improvement_candidates \
                 SET approval_id = ?1, updated_at = ?2 \
                 WHERE report_id = ?3 AND revision = ?4 AND candidate_id = ?5 AND approval_id IS NULL",
                params![
                    approval_id,
                    now,
                    input.report_id,
                    report.revision as i64,
                    cand.candidate_id
                ],
            )?;
            if cand_changed != 1 {
                return Err(DbError::Conflict {
                    code: "selection_conflict",
                    message: "Candidate approval binding already exists".to_string(),
                });
            }
            append_event_on_conn(
                tx,
                Some(input.project_id),
                "improvement.candidate.selected",
                &json!({
                    "reportId": input.report_id,
                    "candidateId": cand.candidate_id,
                    "approvalId": approval_id,
                    "actionClass": action_class,
                    "policyEpoch": policy_epoch,
                }),
            )?;
            Ok(SelectImprovementCandidateDbOutcome::Selected {
                report_id: input.report_id.to_string(),
                candidate_id: cand.candidate_id,
                approval_id,
                policy_epoch,
                payload_sha256,
            })
        }))
    }

    pub fn is_improvement_approval(&self, approval_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_improvement_approval_on_conn(conn, approval_id))
    }

    pub fn lookup_improvement_selection_by_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<ImprovementSelectionRecord>, DbError> {
        self.with_conn(|conn| {
            let rec = load_selection_by_approval_on_conn(conn, approval_id)?;
            if let Some(ref sel) = rec {
                if !bot_id.is_empty() && sel.bot_id != bot_id {
                    return Err(DbError::Conflict {
                        code: "approval_bot_mismatch",
                        message: "Approval does not belong to requested bot".to_string(),
                    });
                }
                return Ok(Some(sel.clone()));
            }
            if is_improvement_approval_on_conn(conn, approval_id)? {
                if !bot_id.is_empty() {
                    let stored_bot: Option<String> = conn
                        .query_row(
                            "SELECT bot_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                            [approval_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(b) = stored_bot
                        && b != bot_id
                    {
                        return Err(DbError::Conflict {
                            code: "approval_bot_mismatch",
                            message: "Approval does not belong to requested bot".to_string(),
                        });
                    }
                }
                return Err(stale_report(
                    "Improvement report or candidate for this approval no longer exists",
                ));
            }
            Ok(None)
        })
    }

    pub fn get_improvement_handoff_map(
        &self,
        report_id: &str,
        revision: u64,
    ) -> Result<HashMap<String, ImprovementCandidateHandoffInfo>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT candidate_id, approval_id, handoff_status, handoff_ref \
                 FROM improvement_selection_requests \
                 WHERE report_id = ?1 AND revision = ?2",
            )?;
            let rows = stmt.query_map(params![report_id, revision as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    ImprovementCandidateHandoffInfo {
                        approval_id: row.get(1)?,
                        handoff_status: row.get(2)?,
                        handoff_ref: row.get(3)?,
                    },
                ))
            })?;
            let mut out = HashMap::new();
            for r in rows {
                let (cid, info) = r?;
                out.insert(cid, info);
            }
            Ok(out)
        })
    }

    pub fn deny_improvement_approval(
        &self,
        input: DenyImprovementApprovalDbInput<'_>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(sel) = load_selection_by_approval_on_conn(tx, input.approval_id)? else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Improvement selection approval not found".to_string(),
                    });
                };
                if sel.bot_id != input.bot_id {
                    return Err(DbError::Conflict {
                        code: "approval_bot_mismatch",
                        message: "Approval does not belong to requested bot".to_string(),
                    });
                }
                if sel.payload_sha256 != input.expected_payload_sha256
                    || sel.policy_epoch != input.expected_policy_epoch
                {
                    return Err(DbError::Conflict {
                        code: "approval_binding_mismatch",
                        message: "expectedPayloadSha256 or expectedPolicyEpoch does not match"
                            .to_string(),
                    });
                }
                let res = BotsDb::consume_bot_approval_on_tx(
                    tx,
                    &crate::write_bots::ConsumeBotApprovalInput {
                        bot_id: input.bot_id,
                        approval_id: input.approval_id,
                        decision: "deny",
                        run_id: Some(&sel.run_id),
                        step_id: Some(&sel.step_id),
                        expected_payload_sha256: Some(input.expected_payload_sha256),
                        expected_policy_epoch: Some(input.expected_policy_epoch),
                        channel: None,
                        actor: input.actor,
                    },
                    None,
                    false,
                    true,
                    self.deps.reject_personal_action,
                )??;
                tx.execute(
                    "UPDATE improvement_selection_requests \
                     SET handoff_status = 'denied', updated_at = ?1 \
                     WHERE approval_id = ?2 AND handoff_status = 'pending'",
                    params![now, input.approval_id],
                )?;
                Ok(json!({
                    "ok": true,
                    "status": "denied",
                    "approvalId": res["approvalId"],
                    "botId": sel.bot_id,
                    "runId": sel.run_id,
                    "actionId": sel.step_id,
                }))
            })
        })
    }

    pub fn execute_general_improvement_approval(
        &self,
        input: ExecuteGeneralImprovementApprovalDbInput<'_>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        let mut created_draft_path: Option<std::path::PathBuf> = None;
        let result = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(sel) = verify_improvement_approval_on_conn(
                    tx,
                    input.approval_id,
                    input.expected_project_id,
                    input.expected_run_id,
                    input.expected_step_id,
                    input.bot_id,
                    None,
                    false,
                )?
                else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Improvement selection approval not found".to_string(),
                    });
                };
                if sel.action_class == "af_delegate" {
                    return Err(DbError::Conflict {
                        code: "improvement_wrong_execution_path",
                        message: "Coding improvement approvals must use code delegation"
                            .to_string(),
                    });
                }
                if sel.payload_sha256 != input.expected_payload_sha256
                    || sel.policy_epoch != input.expected_policy_epoch
                {
                    return Err(DbError::Conflict {
                        code: "approval_binding_mismatch",
                        message: "expectedPayloadSha256 or expectedPolicyEpoch does not match"
                            .to_string(),
                    });
                }
                BotsDb::consume_bot_approval_on_tx(
                    tx,
                    &crate::write_bots::ConsumeBotApprovalInput {
                        bot_id: input.bot_id,
                        approval_id: input.approval_id,
                        decision: "approve",
                        run_id: Some(&sel.run_id),
                        step_id: Some(&sel.step_id),
                        expected_payload_sha256: Some(input.expected_payload_sha256),
                        expected_policy_epoch: Some(input.expected_policy_epoch),
                        channel: None,
                        actor: input.actor,
                    },
                    None,
                    false,
                    true,
                    self.deps.reject_personal_action,
                )??;
                let deliverable_id = format!("deliv_{}", new_uuid().replace('-', ""));
                let artifact_payload = json!({
                    "kind": "project_improvement_handoff",
                    "reportId": sel.report_id,
                    "revision": sel.revision,
                    "candidateId": sel.candidate_id,
                    "checkKey": sel.check_key,
                    "actionKind": sel.action_kind,
                    "actionClass": sel.action_class,
                    "target": sel.target,
                    "task": sel.task,
                    "evidenceDigest": sel.evidence_digest,
                    "reviewTurnId": sel.review_turn_id,
                    "reviewerId": sel.reviewer_id,
                })
                .to_string();
                let artifact_bytes = artifact_payload.as_bytes();
                let artifact_sha256 = sha256_lower_hex(artifact_bytes);
                let validators_json = json!([
                    { "validator": "independent_refutation", "status": "passed", "verdict": "proceed", "reviewTurnId": sel.review_turn_id, "reviewerId": sel.reviewer_id },
                    { "validator": "evidence_digest", "status": "passed", "sha256": sel.evidence_digest }
                ])
                .to_string();
                let validators_sha256 = sha256_lower_hex(validators_json.as_bytes());
                let is_lesson_action =
                    sel.action_kind == "lesson_add" || sel.check_key == "recurrence";
                let is_instruction_action = sel.action_kind == "bot_instruction_proposal";
                let is_draft_action =
                    matches!(sel.action_kind.as_str(), "doc_draft" | "general_proposal");
                let mut lesson_id: Option<String> = None;
                let mut playbook_id: Option<String> = None;
                let mut playbook_revision: Option<i64> = None;
                let mut shared_bot_scope_blocked = false;
                let mut draft_ref: Option<String> = None;
                let handoff_kind: &'static str;
                let vault_ref: String;
                let external_effect_ref: Option<String>;

                if is_lesson_action {
                    if sel.action_class != "write_scoped" {
                        return Err(DbError::Conflict {
                            code: "improvement_wrong_action_class",
                            message: "Lesson actions require write_scoped approval class"
                                .to_string(),
                        });
                    }
                    let lessons_exists: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'self_improvement_lessons')",
                        [],
                        |row| row.get(0),
                    )?;
                    if !lessons_exists {
                        return Err(DbError::Conflict {
                            code: "lesson_store_unavailable",
                            message: "Lesson persistence table is unavailable".to_string(),
                        });
                    }
                    let lid = format!("les_{}", new_uuid().replace('-', ""));
                    let key = format!("improvement:{}:{}", sel.report_id, sel.candidate_id);
                    let seen_at = chrono::Utc::now().to_rfc3339();
                    let safe_lesson_text = format!("{} — {}", sel.target, sel.task);
                    let lesson_json = json!({
                        "text": safe_lesson_text,
                        "sourceRef": format!("improvement_lesson:{lid}"),
                        "reportId": sel.report_id,
                        "candidateId": sel.candidate_id,
                        "approvalId": input.approval_id,
                        "reviewTurnId": sel.review_turn_id,
                    })
                    .to_string();
                    inspect_text_clean(&safe_lesson_text)?;
                    inspect_md_clean(&safe_lesson_text)?;
                    inspect_json_str_clean(&lesson_json)?;
                    tx.execute(
                        "INSERT INTO self_improvement_lessons (id, project_id, key, lesson, last_seen_at, removed_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                        params![lid, sel.project_id, key, lesson_json, seen_at],
                    )?;
                    vault_ref = format!("improvement_lesson:{lid}");
                    external_effect_ref = Some(vault_ref.clone());
                    lesson_id = Some(lid);
                    handoff_kind = "lesson_add";
                } else if is_instruction_action {
                    if sel.action_class != "write_scoped" {
                        return Err(DbError::Conflict {
                            code: "improvement_wrong_action_class",
                            message:
                                "Bot instruction proposals require write_scoped approval class"
                                    .to_string(),
                        });
                    }
                    let bot_bound_project = bot_flag_on_conn(tx, "bot_project_id", &sel.bot_id)?
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let has_other_project_msgs: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM bot_chat_messages WHERE bot_id = ?1 AND linked_project_id IS NOT NULL AND linked_project_id != ?2)",
                        params![sel.bot_id, sel.project_id],
                        |row| row.get(0),
                    )?;
                    shared_bot_scope_blocked = has_other_project_msgs
                        || bot_bound_project
                            .as_deref()
                            .is_some_and(|p| p != sel.project_id);
                    let pb_name = format!("improvement:{}:{}", sel.report_id, sel.candidate_id);
                    let prev_rev: i64 = tx.query_row(
                        "SELECT COALESCE(MAX(revision), 0) FROM bot_playbooks WHERE bot_id = ?1 AND name = ?2",
                        params![sel.bot_id, pb_name],
                        |row| row.get(0),
                    )?;
                    let next_rev = prev_rev + 1;
                    let pid = format!("pb_impr_{}", new_uuid().replace('-', ""));
                    let parameters_json = json!({
                        "projectId": sel.project_id,
                        "reportId": sel.report_id,
                        "reportRevision": sel.revision,
                        "candidateId": sel.candidate_id,
                        "target": sel.target,
                        "evidenceDigest": sel.evidence_digest,
                        "reviewTurnId": sel.review_turn_id,
                        "sharedBotScopeBlocked": shared_bot_scope_blocked,
                    })
                    .to_string();
                    let steps_json = json!([
                        {
                            "kind": "instruction_proposal",
                            "target": sel.target,
                            "task": sel.task,
                        }
                    ])
                    .to_string();
                    inspect_text_clean(&sel.target)?;
                    inspect_text_clean(&sel.task)?;
                    inspect_json_str_clean(&parameters_json)?;
                    inspect_json_str_clean(&steps_json)?;
                    let playbook_sha256 = sha256_lower_hex(
                        format!("{pb_name}:{next_rev}:{parameters_json}:{steps_json}").as_bytes(),
                    );
                    tx.execute(
                        "INSERT INTO bot_playbooks \
                         (playbook_id, bot_id, name, revision, status, parameters_json, steps_json, playbook_sha256, approval_id, supervised_first_run_completed, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, 'draft', ?5, ?6, ?7, ?8, 0, ?9, ?9)",
                        params![
                            pid,
                            sel.bot_id,
                            pb_name,
                            next_rev,
                            parameters_json,
                            steps_json,
                            playbook_sha256,
                            input.approval_id,
                            now,
                        ],
                    )?;
                    vault_ref = format!("improvement_playbook:{pid}:r{next_rev}");
                    external_effect_ref = Some(vault_ref.clone());
                    playbook_id = Some(pid);
                    playbook_revision = Some(next_rev);
                    handoff_kind = "bot_instruction_proposal";
                } else if is_draft_action {
                    if sel.action_class != "draft_local" {
                        return Err(DbError::Conflict {
                            code: "improvement_wrong_action_class",
                            message: "Document draft actions require draft_local approval class"
                                .to_string(),
                        });
                    }
                    let Some(draft_base) = input.draft_dir else {
                        return Err(DbError::Conflict {
                            code: "draft_store_unavailable",
                            message: "Draft storage directory is unavailable".to_string(),
                        });
                    };
                    inspect_json_str_clean(&artifact_payload)?;
                    let draft_dir = draft_base.join("improvement-drafts");
                    std::fs::create_dir_all(&draft_dir).map_err(|err| DbError::Conflict {
                        code: "draft_write_failed",
                        message: format!("Failed to create draft directory: {err}"),
                    })?;
                    let draft_path = draft_dir.join(format!("{deliverable_id}.json"));
                    std::fs::write(&draft_path, artifact_bytes).map_err(|err| {
                        DbError::Conflict {
                            code: "draft_write_failed",
                            message: format!("Failed to persist document draft: {err}"),
                        }
                    })?;
                    created_draft_path = Some(draft_path);
                    vault_ref = format!("improvement_draft:{deliverable_id}");
                    external_effect_ref = Some(format!("impr_draft:{deliverable_id}"));
                    draft_ref = Some(vault_ref.clone());
                    handoff_kind = "doc_draft";
                } else {
                    return Err(DbError::Forbidden {
                        code: "report_only",
                        message: "Unknown improvement action kind is report-only in P0".to_string(),
                    });
                }

                let sealed_sha256 = sha256_lower_hex(
                    json!([
                        artifact_sha256,
                        validators_sha256,
                        input.approval_id,
                        external_effect_ref.as_deref().unwrap_or("")
                    ])
                    .to_string()
                    .as_bytes(),
                );
                tx.execute(
                    "INSERT INTO bot_deliverables \
                     (deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, vault_ref, receipt_state, required, validators_json, validators_sha256, signoff_required, signoff_approval_id, external_effect_ref, sealed_sha256, sealed_at) \
                     VALUES (?1, ?2, ?3, NULL, 'desk', 'research_report', ?4, ?5, ?6, 'SEALED', 1, ?7, ?8, 1, ?9, ?10, ?11, ?12)",
                    params![
                        deliverable_id,
                        sel.run_id,
                        sel.bot_id,
                        artifact_sha256,
                        artifact_bytes.len() as i64,
                        vault_ref,
                        validators_json,
                        validators_sha256,
                        input.approval_id,
                        external_effect_ref,
                        sealed_sha256,
                        now,
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sel.project_id),
                    "deliverable.sealed",
                    &json!({
                        "deliverableId": deliverable_id,
                        "runId": sel.run_id,
                        "botId": sel.bot_id,
                        "approvalId": input.approval_id,
                        "sealedSha256": sealed_sha256,
                        "reportId": sel.report_id,
                        "candidateId": sel.candidate_id,
                        "handoffKind": handoff_kind,
                    }),
                )?;
                tx.execute(
                    "UPDATE bot_runs SET state = 'DONE', updated_at = ?2, finished_at = ?2 WHERE run_id = ?1",
                    params![sel.run_id, now],
                )?;
                let sel_changed = tx.execute(
                    "UPDATE improvement_selection_requests \
                     SET handoff_status = 'executed', handoff_ref = ?1, updated_at = ?2 \
                     WHERE approval_id = ?3 AND handoff_status = 'pending'",
                    params![deliverable_id, now, input.approval_id],
                )?;
                if sel_changed != 1 {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: "Improvement selection is no longer pending".to_string(),
                    });
                }
                Ok(json!({
                    "ok": true,
                    "status": "executed",
                    "approvalId": input.approval_id,
                    "botId": sel.bot_id,
                    "runId": sel.run_id,
                    "actionClass": sel.action_class,
                    "handoffKind": handoff_kind,
                    "deliverableId": deliverable_id,
                    "handoffRef": deliverable_id,
                    "draftRef": draft_ref,
                    "lessonId": lesson_id,
                    "playbookId": playbook_id,
                    "playbookRevision": playbook_revision,
                    "sharedBotScopeBlocked": shared_bot_scope_blocked,
                    "sealedSha256": sealed_sha256,
                    "sealedEvent": true,
                }))
            })
        });
        if result.is_err()
            && let Some(path) = created_draft_path
        {
            let _ = std::fs::remove_file(path);
        }
        result
    }

    pub fn mark_improvement_selection_handoff(
        &self,
        approval_id: &str,
        status: &str,
        delegation_id: Option<&str>,
        handoff_ref: Option<&str>,
    ) -> Result<(), DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE improvement_selection_requests \
                     SET handoff_status = ?1, delegation_id = COALESCE(?2, delegation_id), handoff_ref = COALESCE(?3, handoff_ref), updated_at = ?4 \
                     WHERE approval_id = ?5",
                    params![status, delegation_id, handoff_ref, now, approval_id],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "improvement_selection_missing",
                        message: format!(
                            "Improvement selection for approval {approval_id} not found"
                        ),
                    });
                }
                if let Some(sel) = load_selection_by_approval_on_conn(tx, approval_id)?
                    && status == "submitted"
                {
                    let run_changed = tx.execute(
                        "UPDATE bot_runs SET state = 'WAITING_DELEGATION', updated_at = ?2 \
                         WHERE run_id = ?1 AND state IN ('WAITING_APPROVAL', 'RUNNING', 'WAITING_DELEGATION')",
                        params![sel.run_id, now],
                    )?;
                    if run_changed != 1 {
                        return Err(DbError::Conflict {
                            code: "run_state_transition_failed",
                            message: format!(
                                "Bot run {} could not transition to WAITING_DELEGATION",
                                sel.run_id
                            ),
                        });
                    }
                }
                Ok(())
            })
        })
    }
}

#[derive(Debug, Clone)]
pub struct SelectImprovementCandidateDbInput<'a> {
    pub project_id: &'a str,
    pub public_project_id: &'a str,
    pub report_id: &'a str,
    pub candidate_id: &'a str,
    pub expected_revision: u64,
    pub client_message_id: &'a str,
    pub head_sha: Option<&'a str>,
    pub head_readable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectImprovementCandidateDbOutcome {
    Selected {
        report_id: String,
        candidate_id: String,
        approval_id: String,
        policy_epoch: i64,
        payload_sha256: String,
    },
    Replayed {
        report_id: String,
        candidate_id: String,
        approval_id: String,
        policy_epoch: i64,
        payload_sha256: String,
    },
}

#[derive(Debug, Clone)]
pub struct ImprovementCandidateHandoffInfo {
    pub approval_id: String,
    pub handoff_status: String,
    pub handoff_ref: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ImprovementSelectionRecord {
    pub project_id: String,
    pub report_id: String,
    pub revision: u64,
    pub candidate_id: String,
    pub approval_id: String,
    pub run_id: String,
    pub step_id: String,
    pub action_class: String,
    pub policy_epoch: i64,
    pub payload_sha256: String,
    pub base_sha: Option<String>,
    pub evidence_digest: String,
    pub review_turn_id: String,
    pub reviewer_id: String,
    pub review_evidence_digest: String,
    pub delegation_id: Option<String>,
    pub handoff_status: String,
    pub handoff_ref: Option<String>,
    pub bot_id: String,
    pub conversation_id: String,
    pub check_scope: String,
    pub check_key: String,
    pub action_kind: String,
    pub target: String,
    pub task: String,
}

#[derive(Debug, Clone)]
pub struct DenyImprovementApprovalDbInput<'a> {
    pub bot_id: &'a str,
    pub approval_id: &'a str,
    pub expected_payload_sha256: &'a str,
    pub expected_policy_epoch: i64,
    pub actor: &'a str,
}

#[derive(Debug, Clone)]
pub struct ExecuteGeneralImprovementApprovalDbInput<'a> {
    pub bot_id: &'a str,
    pub approval_id: &'a str,
    pub expected_project_id: &'a str,
    pub expected_run_id: &'a str,
    pub expected_step_id: &'a str,
    pub expected_payload_sha256: &'a str,
    pub expected_policy_epoch: i64,
    pub actor: &'a str,
    pub draft_dir: Option<&'a Path>,
}

pub(crate) fn is_improvement_approval_on_conn(
    conn: &Connection,
    approval_id: &str,
) -> Result<bool, DbError> {
    let aid = approval_id.trim();
    if aid.is_empty() {
        return Ok(false);
    }
    if is_improvement_approval_id(aid) {
        return Ok(true);
    }
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'improvement_selection_requests')",
        [],
        |r| r.get(0),
    )?;
    if !has_table {
        return Ok(false);
    }
    let found: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM improvement_selection_requests WHERE approval_id = ?1)",
        [aid],
        |r| r.get(0),
    )?;
    Ok(found)
}

pub(crate) fn sync_improvement_selection_denied_on_tx(
    tx: &Connection,
    approval_id: &str,
    now: i64,
) -> Result<(), DbError> {
    let has_table: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'improvement_selection_requests')",
        [],
        |r| r.get(0),
    )?;
    if !has_table {
        return Ok(());
    }
    tx.execute(
        "UPDATE improvement_selection_requests \
         SET handoff_status = 'denied', updated_at = ?1 \
         WHERE approval_id = ?2 AND handoff_status = 'pending'",
        params![now, approval_id],
    )?;
    Ok(())
}

fn has_complete_proceed_review(cand: &ImprovementCandidateRecord) -> bool {
    if cand.verdict != RefutationVerdict::Proceed {
        return false;
    }
    let required = required_refutation_checks(&cand.check_scope);
    let checks_ok = cand
        .refutation_checks
        .as_ref()
        .is_some_and(|checks| required.iter().all(|req| checks.iter().any(|c| c == req)));
    let no_counter = cand.counter_evidence.as_ref().is_none_or(Vec::is_empty);
    let no_unchecked = cand.unchecked.as_ref().is_none_or(Vec::is_empty);
    checks_ok && no_counter && no_unchecked
}

fn load_selection_by_approval_on_conn(
    conn: &Connection,
    approval_id: &str,
) -> Result<Option<ImprovementSelectionRecord>, DbError> {
    Ok(conn
        .query_row(
            "SELECT s.project_id, s.report_id, s.revision, s.candidate_id, s.approval_id, s.run_id, s.step_id, \
                    s.action_class, s.policy_epoch, s.payload_sha256, s.base_sha, s.evidence_digest, \
                    s.review_turn_id, s.reviewer_id, s.review_evidence_digest, \
                    s.delegation_id, s.handoff_status, s.handoff_ref, r.bot_id, r.conversation_id, \
                    c.check_scope, c.check_key, c.action_kind, c.target, c.task \
             FROM improvement_selection_requests s \
             INNER JOIN improvement_reports r ON r.report_id = s.report_id \
             INNER JOIN improvement_candidates c ON c.report_id = s.report_id AND c.revision = s.revision AND c.candidate_id = s.candidate_id \
             WHERE s.approval_id = ?1 LIMIT 1",
            [approval_id],
            |row| {
                Ok(ImprovementSelectionRecord {
                    project_id: row.get(0)?,
                    report_id: row.get(1)?,
                    revision: row.get::<_, i64>(2)?.max(1) as u64,
                    candidate_id: row.get(3)?,
                    approval_id: row.get(4)?,
                    run_id: row.get(5)?,
                    step_id: row.get(6)?,
                    action_class: row.get(7)?,
                    policy_epoch: row.get(8)?,
                    payload_sha256: row.get(9)?,
                    base_sha: row.get(10)?,
                    evidence_digest: row.get(11)?,
                    review_turn_id: row.get(12)?,
                    reviewer_id: row.get(13)?,
                    review_evidence_digest: row.get(14)?,
                    delegation_id: row.get(15)?,
                    handoff_status: row.get(16)?,
                    handoff_ref: row.get(17)?,
                    bot_id: row.get(18)?,
                    conversation_id: row.get(19)?,
                    check_scope: row.get(20)?,
                    check_key: row.get(21)?,
                    action_kind: row.get(22)?,
                    target: row.get(23)?,
                    task: row.get(24)?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn verify_improvement_approval_on_conn(
    conn: &Connection,
    approval_id: &str,
    expected_repo_id: &str,
    expected_run_id: &str,
    expected_step_id: &str,
    expected_bot_id: &str,
    current_head_sha: Option<&str>,
    require_coding_scope: bool,
) -> Result<Option<ImprovementSelectionRecord>, DbError> {
    let Some(sel) = load_selection_by_approval_on_conn(conn, approval_id)? else {
        if is_improvement_approval_on_conn(conn, approval_id)? {
            return Err(stale_report(
                "Improvement report or candidate for this approval no longer exists",
            ));
        }
        return Ok(None);
    };
    if sel.bot_id != expected_bot_id {
        return Err(DbError::Conflict {
            code: "approval_bot_mismatch",
            message: "Approval does not belong to requested bot".to_string(),
        });
    }
    if sel.handoff_status != "pending" {
        return Err(DbError::Conflict {
            code: "approval_already_consumed",
            message: format!(
                "Improvement approval {approval_id} already settled (status={})",
                sel.handoff_status
            ),
        });
    }
    if sel.project_id != expected_repo_id {
        return Err(stale_report(
            "Approval project does not match execution project",
        ));
    }
    if sel.run_id != expected_run_id || sel.step_id != expected_step_id {
        return Err(DbError::Conflict {
            code: "approval_binding_mismatch",
            message: "Approval runId or stepId does not match selection binding".to_string(),
        });
    }
    let report = get_report_on_conn(conn, &sel.project_id, &sel.report_id).map_err(|_| {
        stale_report("Improvement report for this approval is missing or inaccessible")
    })?;
    if report.source_evidence_invalidated {
        return Err(stale_report("Source evidence message was deleted"));
    }
    if report.status_code != ImprovementReportStatus::Ready {
        return Err(stale_report("Improvement report is no longer ready"));
    }
    if report.revision != sel.revision {
        return Err(stale_report("Improvement report revision has changed"));
    }
    let Some(cand) = report
        .candidates
        .iter()
        .find(|c| c.candidate_id == sel.candidate_id)
    else {
        return Err(stale_report(
            "Selected improvement candidate no longer exists",
        ));
    };
    if cand.approval_id.as_deref() != Some(approval_id) {
        return Err(stale_report("Candidate approval binding has changed"));
    }
    if is_report_only_candidate_with_risk(
        &cand.check_key,
        &cand.action_kind,
        &cand.target,
        &cand.task,
        Some(cand.risk.as_str()),
    ) {
        return Err(DbError::Forbidden {
            code: "report_only",
            message: "Selected proposal is report-only in P0".to_string(),
        });
    }
    if cand.evidence_digest != sel.evidence_digest
        || cand.evidence_digest != sel.review_evidence_digest
    {
        return Err(stale_report("Candidate evidence digest has changed"));
    }
    if cand.review_turn_id.as_deref() != Some(sel.review_turn_id.as_str())
        || cand.reviewer_id.as_deref() != Some(sel.reviewer_id.as_str())
        || sel
            .reviewer_id
            .trim()
            .eq_ignore_ascii_case(cand.proposer_id.trim())
    {
        return Err(stale_report(
            "Pinned independent review record no longer matches candidate",
        ));
    }
    let review_req_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM improvement_refutation_requests \
         WHERE report_id = ?1 AND revision = ?2 AND candidate_id = ?3 AND review_turn_id = ?4)",
        params![
            sel.report_id,
            sel.revision as i64,
            sel.candidate_id,
            sel.review_turn_id
        ],
        |row| row.get(0),
    )?;
    if !review_req_exists {
        return Err(stale_report(
            "Pinned independent review request record no longer exists",
        ));
    }
    if !has_complete_proceed_review(cand) {
        return Err(stale_report(
            "Candidate no longer satisfies independent refutation verdict 'proceed'",
        ));
    }
    if require_coding_scope {
        if cand.check_scope != "coding" {
            return Err(stale_report(
                "Only coding improvement candidates can be delegated via af",
            ));
        }
        let project_mode: Option<String> = conn
            .query_row(
                "SELECT project_mode FROM projects WHERE id = ?1 LIMIT 1",
                [&sel.project_id],
                |row| row.get(0),
            )
            .optional()?;
        if project_mode.as_deref() != Some("coding") {
            return Err(stale_report(
                "Project mode is no longer coding for this improvement delegation",
            ));
        }
        if cand.base_sha != sel.base_sha
            || sel
                .base_sha
                .as_deref()
                .is_none_or(|s| !is_full_commit_hex(s))
        {
            return Err(stale_report(
                "Coding candidate baseSha has drifted or is missing",
            ));
        }
        let Some(head) = current_head_sha else {
            return Err(stale_report(
                "Repository HEAD commit could not be verified for improvement delegation",
            ));
        };
        if sel.base_sha.as_deref() != Some(head) {
            return Err(stale_report(
                "Repository HEAD commit no longer matches candidate baseSha",
            ));
        }
    }
    Ok(Some(sel))
}
