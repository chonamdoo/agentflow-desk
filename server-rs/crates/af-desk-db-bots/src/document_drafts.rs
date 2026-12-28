use af_desk_db_core::models::{
    ProjectMode, path_matches_any_code_scope_glob, validate_normalized_relative_path,
};
use af_desk_db_core::{
    DbError, append_event_on_conn, ct_eq_hex_64, new_uuid, now_millis, sha256_lower_hex,
    with_write_tx,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::BotsDb;
use crate::bot_policy::{
    ActionClass, ActionTarget, GENERAL_APPROVAL_TTL_SEC, PolicyDecision, RegisteredTool,
    TargetKind, ToolEnvelopeV1, ToolRoute, decide,
};
use crate::read_bots::get_bot_on_conn;
use crate::write_bots::{
    ConsumeBotApprovalInput, CreateBotApprovalBoundInput, ProposeBotToolInput,
    append_bot_run_event_on_conn, create_bot_approval_bound_on_tx, ensure_not_estopped_on_conn,
    load_policy_snapshot_on_conn,
};

pub const DOC_DRAFT_COMPOSITION: &str = "doc-stage1";
pub const DOC_DRAFT_KEY_PREFIX: &str = "doc_draft:";
const DOC_DRAFT_VALIDATORS_KIND: &str = "doc_draft";

#[derive(Debug, Clone)]
pub struct CreateDocumentDraftInput<'a> {
    pub bot_id: &'a str,
    pub project_id: &'a str,
    pub conversation_id: &'a str,
    pub client_message_id: &'a str,
    pub operation: &'a str,
    pub document_id: &'a str,
    pub task: &'a str,
    pub expected_project_path: &'a str,
    pub source_rel_path: &'a str,
    pub source_sha256: &'a str,
    pub source_version: &'a str,
    pub draft_rel_path: &'a str,
    pub draft_sha256: &'a str,
    pub draft_bytes: i64,
    pub valid: bool,
    pub validator_error: Option<&'a str>,
    pub expected_policy_epoch: i64,
}

#[derive(Debug, Clone)]
pub struct DocumentDraftResult {
    pub project_id: String,
    pub bot_run_id: String,
    pub deliverable_id: String,
    pub approval_id: Option<String>,
    pub status: String,
    pub receipt_state: String,
    pub payload_sha256: Option<String>,
    pub policy_epoch: i64,
    pub idempotent_replay: bool,
    pub draft_rel_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct VerifiedDocumentDraftTarget {
    pub canonical_bot_id: String,
    pub project_path: String,
    pub project_mode: ProjectMode,
    pub code_scope_globs: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct DocumentDraftApprovalMeta {
    pub deliverable_id: String,
    pub run_id: String,
    pub bot_id: String,
    pub project_id: String,
    pub source_rel_path: String,
    pub source_sha256: String,
    pub source_version: String,
    pub draft_rel_path: String,
    pub draft_sha256: String,
    pub validators_sha256: String,
    pub receipt_state: String,
    pub policy_epoch: i64,
}

#[derive(Debug, Clone)]
pub struct StaleDocDraftPage {
    pub rel_paths: Vec<String>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SealDocumentDraftInput<'a> {
    pub bot_id: &'a str,
    pub approval_id: &'a str,
    pub run_id: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub expected_payload_sha256: Option<&'a str>,
    pub expected_policy_epoch: Option<i64>,
    pub channel: Option<&'a str>,
    pub actor: &'a str,
    pub caller_is_owner: bool,
    pub expected_project_path: &'a str,
    pub verified_source_sha256: &'a str,
    pub verified_draft_sha256: &'a str,
}

pub fn document_draft_idempotency_key(conversation_id: &str, client_message_id: &str) -> String {
    let serialized = json!([conversation_id, client_message_id]).to_string();
    format!(
        "{DOC_DRAFT_KEY_PREFIX}{}",
        sha256_lower_hex(serialized.as_bytes())
    )
}

pub fn document_draft_payload_sha256(
    project_id: &str,
    source_rel_path: &str,
    source_sha256: &str,
    source_version: &str,
    draft_sha256: &str,
) -> String {
    let serialized = json!([
        project_id,
        source_rel_path,
        source_sha256,
        source_version,
        draft_sha256,
    ])
    .to_string();
    sha256_lower_hex(serialized.as_bytes())
}

pub fn document_draft_sealed_sha256(
    artifact_sha256: &str,
    validators_sha256: &str,
    signoff_approval_id: Option<&str>,
    external_effect_ref: Option<&str>,
) -> String {
    let serialized = json!([
        artifact_sha256,
        validators_sha256,
        signoff_approval_id.unwrap_or(""),
        external_effect_ref.unwrap_or(""),
    ])
    .to_string();
    sha256_lower_hex(serialized.as_bytes())
}

fn resolve_canonical_bot_id(conn: &Connection, bot_id: &str) -> String {
    let trimmed = bot_id.trim();
    get_bot_on_conn(conn, trimmed)
        .ok()
        .and_then(|b| {
            b.get("botId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| trimmed.to_string())
}

fn parse_project_mode_and_globs(
    mode_raw: &str,
    globs_raw: Option<&str>,
) -> Result<(ProjectMode, Option<Vec<String>>), DbError> {
    let mode = ProjectMode::parse(mode_raw).ok_or_else(|| DbError::Forbidden {
        code: "invalid_project_mode",
        message: "Project mode is invalid".to_string(),
    })?;
    match mode {
        ProjectMode::General => Ok((ProjectMode::General, None)),
        ProjectMode::Mixed => {
            let globs: Vec<String> = globs_raw
                .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
                .filter(|g| !g.is_empty())
                .ok_or_else(|| DbError::Forbidden {
                    code: "outside_code_scope",
                    message: "Mixed project codeScopeGlobs is missing or invalid".to_string(),
                })?;
            Ok((ProjectMode::Mixed, Some(globs)))
        }
        ProjectMode::Coding => Err(DbError::Forbidden {
            code: "coding_project_doc_draft_forbidden",
            message: "Document drafts are only allowed on general projects or outside codeScopeGlobs on mixed projects".to_string(),
        }),
    }
}

pub fn check_project_mode_allows_doc_draft_rel_path(
    mode: ProjectMode,
    code_scope_globs: Option<&[String]>,
    normalized_rel_path: &str,
) -> Result<(), DbError> {
    validate_normalized_relative_path(normalized_rel_path)?;
    match mode {
        ProjectMode::General => Ok(()),
        ProjectMode::Mixed => {
            let globs = code_scope_globs
                .filter(|g| !g.is_empty())
                .ok_or_else(|| DbError::Forbidden {
                    code: "outside_code_scope",
                    message: "Mixed project codeScopeGlobs is missing or invalid".to_string(),
                })?;
            if path_matches_any_code_scope_glob(normalized_rel_path, globs) {
                return Err(DbError::Forbidden {
                    code: "target_in_code_scope",
                    message: "Document drafts cannot target files inside mixed project codeScopeGlobs"
                        .to_string(),
                });
            }
            Ok(())
        }
        ProjectMode::Coding => Err(DbError::Forbidden {
            code: "coding_project_doc_draft_forbidden",
            message: "Document drafts are only allowed on general projects or outside codeScopeGlobs on mixed projects".to_string(),
        }),
    }
}

fn check_project_allows_doc_draft_rel_path_on_conn(
    conn: &Connection,
    project_id: &str,
    expected_project_path: Option<&str>,
    normalized_rel_path: &str,
) -> Result<(), DbError> {
    let row: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT path, project_mode, code_scope_globs FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((project_path, mode_raw, globs_raw)) = row else {
        return Err(DbError::NotFound {
            code: "project_not_found",
            message: format!("No project {project_id}"),
        });
    };
    if let Some(expected) = expected_project_path
        && project_path != expected
    {
        return Err(DbError::Conflict {
            code: "project_path_changed",
            message: "Project path changed while preparing document draft".to_string(),
        });
    }
    let (mode, globs) = parse_project_mode_and_globs(&mode_raw, globs_raw.as_deref())?;
    check_project_mode_allows_doc_draft_rel_path(mode, globs.as_deref(), normalized_rel_path)
}

fn verify_conversation_project_link_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
    conversation_id: &str,
    project_id: &str,
) -> Result<(), DbError> {
    let conv_bot: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bot_conversations WHERE conversation_id = ?1 LIMIT 1",
            [conversation_id],
            |r| r.get(0),
        )
        .optional()?;
    let session_project: Option<Option<String>> = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
            [conversation_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(ref owner_bot) = conv_bot {
        if owner_bot != canonical_bot_id {
            return Err(DbError::Forbidden {
                code: "conversation_bot_mismatch",
                message: "Conversation does not belong to this bot".to_string(),
            });
        }
        if let Some(ref sess_proj) = session_project
            && sess_proj.as_deref() != Some(project_id)
        {
            return Err(DbError::Forbidden {
                code: "conversation_project_mismatch",
                message: "Conversation is linked to a different project".to_string(),
            });
        }
        if session_project.is_none() {
            let bot_project: Option<String> =
                crate::read_bots::bot_flag_on_conn(conn, "bot_project_id", canonical_bot_id)?;
            let Some(bp) = bot_project
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Err(DbError::Forbidden {
                    code: "conversation_project_unlinked",
                    message: "Conversation is not linked to any project".to_string(),
                });
            };
            if bp != project_id {
                return Err(DbError::Forbidden {
                    code: "conversation_project_mismatch",
                    message: "Bot conversation is bound to a different project".to_string(),
                });
            }
        }
        return Ok(());
    }
    if let Some(sess_proj) = session_project {
        if sess_proj.as_deref() != Some(project_id) {
            return Err(DbError::Forbidden {
                code: "conversation_project_mismatch",
                message: "Session conversation is linked to a different project".to_string(),
            });
        }
        return Ok(());
    }
    Err(DbError::NotFound {
        code: "conversation_not_found",
        message: format!("Conversation {conversation_id} not found"),
    })
}

fn parse_and_verify_doc_draft_validators(
    validators_json: Option<&str>,
    validators_sha256: Option<&str>,
) -> Result<Value, DbError> {
    let corrupted = |msg: &str| DbError::Conflict {
        code: "document_draft_metadata_corrupted",
        message: msg.to_string(),
    };
    let (Some(raw_json), Some(stored_sha)) = (validators_json, validators_sha256) else {
        return Err(corrupted(
            "Deliverable signoff validators metadata is missing",
        ));
    };
    let computed_sha = sha256_lower_hex(raw_json.as_bytes());
    if !ct_eq_hex_64(&computed_sha, stored_sha.trim()) {
        return Err(corrupted(
            "Deliverable validators_sha256 integrity check failed",
        ));
    }
    let parsed: Value = serde_json::from_str(raw_json).map_err(|_| {
        corrupted("Deliverable signoff validators_json is corrupted or unparseable")
    })?;
    if parsed.get("kind").and_then(Value::as_str) != Some(DOC_DRAFT_VALIDATORS_KIND) {
        return Err(corrupted(
            "Deliverable validators_json is missing valid doc_draft kind",
        ));
    }
    Ok(parsed)
}

pub(crate) fn cancel_document_draft_for_approval_on_tx(
    tx: &Connection,
    approval_id: &str,
    now: i64,
) -> Result<(), DbError> {
    let aid = approval_id.trim();
    if aid.is_empty() {
        return Ok(());
    }
    let run_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT run_id FROM bot_deliverables \
             WHERE signoff_approval_id = ?1 AND substr(external_effect_ref, 1, 10) = 'doc_draft:'",
        )?;
        let rows = stmt.query_map(params![aid], |r| r.get(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    if run_ids.is_empty() {
        return Ok(());
    }
    tx.execute(
        "UPDATE bot_deliverables SET receipt_state = 'INVALID' \
         WHERE signoff_approval_id = ?1 AND substr(external_effect_ref, 1, 10) = 'doc_draft:' \
         AND receipt_state IN ('DRAFT', 'VALIDATED')",
        params![aid],
    )?;
    for run_id in run_ids {
        tx.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 \
             WHERE run_id = ?1 AND state = 'AWAITING_SIGNOFF'",
            params![run_id, now],
        )?;
    }
    Ok(())
}

pub(crate) fn cancel_document_drafts_for_bot_on_tx(
    tx: &Connection,
    bot_id: &str,
    now: i64,
) -> Result<(), DbError> {
    let bid = bot_id.trim();
    if bid.is_empty() {
        return Ok(());
    }
    let run_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT d.run_id FROM bot_deliverables d \
             WHERE d.bot_id = ?1 AND substr(d.external_effect_ref, 1, 10) = 'doc_draft:' \
               AND d.receipt_state IN ('DRAFT', 'VALIDATED')",
        )?;
        let rows = stmt.query_map(params![bid], |r| r.get(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    if run_ids.is_empty() {
        return Ok(());
    }
    tx.execute(
        "UPDATE bot_deliverables SET receipt_state = 'INVALID' \
         WHERE bot_id = ?1 AND substr(external_effect_ref, 1, 10) = 'doc_draft:' \
           AND receipt_state IN ('DRAFT', 'VALIDATED')",
        params![bid],
    )?;
    for run_id in run_ids {
        tx.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 \
             WHERE run_id = ?1 AND state = 'AWAITING_SIGNOFF'",
            params![run_id, now],
        )?;
    }
    Ok(())
}

pub(crate) fn cancel_document_drafts_for_run_on_tx(
    tx: &Connection,
    bot_id: &str,
    run_id: &str,
    now: i64,
) -> Result<(), DbError> {
    let changed = tx.execute(
        "UPDATE bot_deliverables SET receipt_state = 'INVALID' \
         WHERE bot_id = ?1 AND run_id = ?2 AND substr(external_effect_ref, 1, 10) = 'doc_draft:' \
           AND receipt_state IN ('DRAFT', 'VALIDATED')",
        params![bot_id.trim(), run_id.trim()],
    )?;
    if changed > 0 {
        tx.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 \
             WHERE run_id = ?1 AND state = 'AWAITING_SIGNOFF'",
            params![run_id.trim(), now],
        )?;
    }
    Ok(())
}

pub(crate) fn cancel_all_open_document_drafts_for_estop_on_tx(
    tx: &Connection,
    _now: i64,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE bot_deliverables SET receipt_state = 'INVALID' \
         WHERE substr(external_effect_ref, 1, 10) = 'doc_draft:' AND receipt_state IN ('DRAFT', 'VALIDATED')",
        [],
    )?;
    Ok(())
}

pub(crate) fn lookup_document_draft_by_approval_on_conn(
    conn: &Connection,
    bot_id: &str,
    approval_id: &str,
) -> Result<Option<DocumentDraftApprovalMeta>, DbError> {
    let aid = approval_id.trim();
    if aid.is_empty() {
        return Ok(None);
    }
    let approval_row: Option<(String, String, String, String, i64)> = conn
        .query_row(
            "SELECT bot_id, run_id, action_id, action_class, policy_epoch \
             FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
            [aid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let deliv_row: Option<(
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
        Option<String>,
    )> = conn
        .query_row(
            "SELECT deliverable_id, run_id, bot_id, validators_json, validators_sha256, \
                    receipt_state, external_effect_ref \
             FROM bot_deliverables \
             WHERE signoff_approval_id = ?1 LIMIT 1",
            [aid],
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
        .optional()?;

    let Some((appr_bot_id, appr_run_id, appr_action_id, action_class, policy_epoch)) = approval_row
    else {
        return Ok(None);
    };
    let req_bot = bot_id.trim();
    let resolved_req_bot = if req_bot.is_empty() {
        String::new()
    } else {
        resolve_canonical_bot_id(conn, req_bot)
    };
    let Some((
        deliverable_id,
        deliv_run_id,
        deliv_bot_id,
        validators_json,
        validators_sha256,
        receipt_state,
        external_effect_ref,
    )) = deliv_row
    else {
        if action_class == "deliverable_signoff" {
            if !resolved_req_bot.is_empty() && appr_bot_id != resolved_req_bot {
                return Err(DbError::Conflict {
                    code: "approval_bot_mismatch",
                    message: "Approval does not belong to requested bot".to_string(),
                });
            }
            return Err(DbError::Conflict {
                code: "document_draft_deliverable_missing",
                message: "Deliverable row for deliverable_signoff approval is missing".to_string(),
            });
        }
        return Ok(None);
    };
    if !resolved_req_bot.is_empty()
        && (appr_bot_id != resolved_req_bot || deliv_bot_id != resolved_req_bot)
    {
        return Err(DbError::Conflict {
            code: "approval_bot_mismatch",
            message: "Approval does not belong to requested bot".to_string(),
        });
    }
    if deliv_bot_id != appr_bot_id
        || deliv_run_id != appr_run_id
        || deliverable_id != appr_action_id
    {
        return Err(DbError::Conflict {
            code: "document_draft_deliverable_mismatch",
            message: "Approval does not match linked document draft deliverable".to_string(),
        });
    }
    let has_doc_draft_prefix = external_effect_ref
        .as_deref()
        .is_some_and(|s| s.starts_with(DOC_DRAFT_KEY_PREFIX));
    let parsed = if action_class == "deliverable_signoff" || has_doc_draft_prefix {
        if !has_doc_draft_prefix {
            return Err(DbError::Conflict {
                code: "document_draft_deliverable_mismatch",
                message: "Deliverable signoff approval is missing doc_draft external_effect_ref"
                    .to_string(),
            });
        }
        parse_and_verify_doc_draft_validators(
            validators_json.as_deref(),
            validators_sha256.as_deref(),
        )?
    } else {
        let is_doc_draft = validators_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .is_some_and(|v| {
                v.get("kind").and_then(Value::as_str) == Some(DOC_DRAFT_VALIDATORS_KIND)
            });
        if !is_doc_draft {
            return Ok(None);
        }
        parse_and_verify_doc_draft_validators(
            validators_json.as_deref(),
            validators_sha256.as_deref(),
        )?
    };
    let req = |key: &str| {
        parsed
            .get(key)
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| DbError::Conflict {
                code: "document_draft_metadata_corrupted",
                message: format!("Missing field {key} on document draft deliverable"),
            })
    };
    Ok(Some(DocumentDraftApprovalMeta {
        deliverable_id,
        run_id: deliv_run_id,
        bot_id: deliv_bot_id,
        project_id: req("projectId")?,
        source_rel_path: req("sourceRelPath")?,
        source_sha256: req("sourceSha256")?,
        source_version: req("sourceVersion")?,
        draft_rel_path: req("draftRelPath")?,
        draft_sha256: req("draftSha256")?,
        validators_sha256: validators_sha256.unwrap_or_default(),
        receipt_state,
        policy_epoch,
    }))
}

pub(crate) fn is_signoff_or_doc_draft_approval_on_conn(
    conn: &Connection,
    approval_id: &str,
) -> Result<bool, DbError> {
    let aid = approval_id.trim();
    if aid.is_empty() {
        return Ok(false);
    }
    let found: bool = conn.query_row(
        "SELECT EXISTS(\
            SELECT 1 FROM bot_approvals WHERE approval_id = ?1 AND action_class = 'deliverable_signoff' \
            UNION ALL \
            SELECT 1 FROM bot_deliverables WHERE signoff_approval_id = ?1 AND substr(external_effect_ref, 1, 10) = 'doc_draft:'\
         )",
        [aid],
        |r| r.get(0),
    )?;
    Ok(found)
}

fn load_existing_draft_by_effect_ref(
    conn: &Connection,
    bot_id: &str,
    effect_ref: &str,
) -> Result<Option<DocumentDraftResult>, DbError> {
    let row: Option<(
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<String>,
        Option<i64>,
    )> = conn
        .query_row(
            "SELECT d.deliverable_id, d.run_id, d.bot_id, d.receipt_state, d.signoff_approval_id, \
                    d.validators_json, d.validators_sha256, a.payload_sha256, a.policy_epoch, \
                    a.status, a.expires_at \
             FROM bot_deliverables d \
             LEFT JOIN bot_approvals a ON a.approval_id = d.signoff_approval_id \
             WHERE d.external_effect_ref = ?1 LIMIT 1",
            [effect_ref],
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
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                ))
            },
        )
        .optional()?;
    let Some((
        deliverable_id,
        bot_run_id,
        row_bot_id,
        receipt_state,
        approval_id,
        validators_json,
        validators_sha256,
        payload_sha256,
        policy_epoch_opt,
        approval_status,
        approval_expires_at,
    )) = row
    else {
        return Ok(None);
    };
    if row_bot_id != bot_id {
        return Err(DbError::Conflict {
            code: "idempotency_key_conflict",
            message: "Document draft idempotency key already belongs to another bot".to_string(),
        });
    }
    let parsed_validators = parse_and_verify_doc_draft_validators(
        validators_json.as_deref(),
        validators_sha256.as_deref(),
    )?;
    let project_id = parsed_validators
        .get("projectId")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_default();
    let draft_rel_path = parsed_validators
        .get("draftRelPath")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let policy_epoch = policy_epoch_opt.unwrap_or(1);
    let now = now_millis();
    let status = match receipt_state.as_str() {
        "VALIDATED" => match approval_status.as_deref() {
            Some("denied") | Some("rejected") => "rejected",
            Some("void") | Some("cancelled") => "cancelled",
            Some("expired") => "expired",
            Some("pending") if approval_expires_at.is_some_and(|exp| exp <= now) => "expired",
            Some("approved") => "approved",
            _ => "waiting_approval",
        },
        "INVALID" => match approval_status.as_deref() {
            Some("denied") | Some("rejected") => "rejected",
            Some("void") | Some("cancelled") => "cancelled",
            Some("expired") => "expired",
            _ => "invalid",
        },
        "SEALED" => "sealed",
        "SIGNED_OFF" => "signed_off",
        _ => "draft",
    }
    .to_string();
    Ok(Some(DocumentDraftResult {
        project_id,
        bot_run_id,
        deliverable_id,
        approval_id,
        status,
        receipt_state,
        payload_sha256,
        policy_epoch,
        idempotent_replay: true,
        draft_rel_path,
    }))
}

impl BotsDb<'_> {
    pub fn verify_document_draft_target(
        &self,
        bot_id: &str,
        project_id: &str,
        conversation_id: &str,
    ) -> Result<VerifiedDocumentDraftTarget, DbError> {
        self.with_conn(|conn| {
            let bot: Option<(String, String)> = conn
                .query_row(
                    "SELECT bot_id, state FROM bots WHERE bot_id = ?1 LIMIT 1",
                    [bot_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((canonical_bot_id, bot_state)) = bot else {
                return Err(DbError::NotFound {
                    code: "bot_not_found",
                    message: format!("Bot {bot_id} not found"),
                });
            };
            if bot_state != "active" {
                return Err(DbError::Conflict {
                    code: "bot_not_active",
                    message: format!("Bot {canonical_bot_id} is not active (state={bot_state})"),
                });
            }
            verify_conversation_project_link_on_conn(
                conn,
                &canonical_bot_id,
                conversation_id,
                project_id,
            )?;
            let row: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT path, project_mode, code_scope_globs FROM projects WHERE id = ?1 LIMIT 1",
                    [project_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((project_path, mode_raw, globs_raw)) = row else {
                return Err(DbError::NotFound {
                    code: "project_not_found",
                    message: format!("No project {project_id}"),
                });
            };
            let (project_mode, code_scope_globs) =
                parse_project_mode_and_globs(&mode_raw, globs_raw.as_deref())?;
            Ok(VerifiedDocumentDraftTarget {
                canonical_bot_id,
                project_path,
                project_mode,
                code_scope_globs,
            })
        })
    }

    pub fn evaluate_document_draft_policy(
        &self,
        bot_id: &str,
        source_rel_path: &str,
        tainted: bool,
    ) -> Result<(PolicyDecision, PolicyDecision, i64), DbError> {
        self.with_conn(|conn| {
            let empty_args = Value::Object(Default::default());
            let tools = [
                RegisteredTool {
                    tool: "document_draft.read_local".to_string(),
                    class: ActionClass::ReadLocal,
                    reversible: true,
                    route: Some(ToolRoute::Host),
                    schema_sha256: None,
                    connector_id: None,
                    guard_key: None,
                },
                RegisteredTool {
                    tool: "document_draft.draft_local".to_string(),
                    class: ActionClass::DraftLocal,
                    reversible: true,
                    route: Some(ToolRoute::Host),
                    schema_sha256: None,
                    connector_id: None,
                    guard_key: None,
                },
            ];
            let target = ActionTarget {
                kind: TargetKind::Path,
                value: source_rel_path.to_string(),
                url_sha256: None,
                element_sha256: None,
            };
            let probe = ProposeBotToolInput {
                bot_id,
                run_id: None,
                step_id: None,
                turn_key: "doc_draft",
                slot: 0,
                tool_name: "document_draft.read_local",
                caller_action_class: None,
                caller_reversible: Some(true),
                route: ToolRoute::Host,
                target: target.clone(),
                args: &empty_args,
                schema_sha256: None,
                tool_manifest_sha256: None,
                credential_id: None,
                amount: None,
                tainted,
                in_room_handoff: None,
                registered_tools: &tools,
                known_recipients: &[],
                scoped_write_external_targets: &[],
                allowed_repos: &[],
                credential_grants: &[],
                chain_authority_ceiling: None,
                channel: None,
                skill_binding: None,
            };
            let (snapshot, policy_epoch, binding_generation) =
                load_policy_snapshot_on_conn(conn, bot_id, &probe)?;
            let policy_epoch_u64 = u64::try_from(policy_epoch.max(1)).unwrap_or(1);
            let binding_gen_u64 = u64::try_from(binding_generation.max(1)).unwrap_or(1);
            let make_env = |tool: &str, class: ActionClass| {
                let payload_sha256 = sha256_lower_hex(
                    format!("{bot_id}:{tool}:{source_rel_path}:{tainted}").as_bytes(),
                );
                ToolEnvelopeV1 {
                    action_id: new_uuid(),
                    bot_id: bot_id.to_string(),
                    run_id: new_uuid(),
                    chain_id: new_uuid(),
                    tool: tool.to_string(),
                    class,
                    route: ToolRoute::Host,
                    reversible: Some(true),
                    target: target.clone(),
                    amount: None,
                    payload_sha256,
                    taint: tainted,
                    policy_epoch: policy_epoch_u64,
                    binding_generation: Some(binding_gen_u64),
                    schema_sha256: None,
                    tool_manifest_sha256: None,
                    credential_id: None,
                    in_room_handoff: None,
                }
            };
            let read_decision = decide(
                &make_env("document_draft.read_local", ActionClass::ReadLocal),
                &snapshot,
            );
            let draft_decision = decide(
                &make_env("document_draft.draft_local", ActionClass::DraftLocal),
                &snapshot,
            );
            Ok((read_decision, draft_decision, policy_epoch.max(1)))
        })
    }

    pub fn lookup_document_draft_by_idempotency(
        &self,
        bot_id: &str,
        conversation_id: &str,
        client_message_id: &str,
    ) -> Result<Option<DocumentDraftResult>, DbError> {
        let effect_ref = document_draft_idempotency_key(conversation_id, client_message_id);
        self.with_conn(|conn| load_existing_draft_by_effect_ref(conn, bot_id, &effect_ref))
    }

    pub fn create_document_draft(
        &self,
        input: &CreateDocumentDraftInput<'_>,
    ) -> Result<DocumentDraftResult, DbError> {
        let effect_ref =
            document_draft_idempotency_key(input.conversation_id, input.client_message_id);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(existing) =
                    load_existing_draft_by_effect_ref(tx, input.bot_id, &effect_ref)?
                {
                    if existing.project_id != input.project_id {
                        return Err(DbError::Conflict {
                            code: "idempotency_key_conflict",
                            message:
                                "Document draft idempotency key already belongs to another project"
                                    .to_string(),
                        });
                    }
                    return Ok(existing);
                }
                ensure_not_estopped_on_conn(tx)?;
                let (canonical_bot_id, bot_state, policy_epoch): (String, String, i64) = tx
                    .query_row(
                        "SELECT bot_id, state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [input.bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {} not found", input.bot_id),
                    })?;
                if bot_state != "active" {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {canonical_bot_id} is not active (state={bot_state})"),
                    });
                }
                let effective_epoch = policy_epoch.max(1);
                if effective_epoch != input.expected_policy_epoch {
                    return Err(DbError::Conflict {
                        code: "policy_epoch_changed",
                        message: "Bot policy epoch changed while preparing document draft"
                            .to_string(),
                    });
                }
                verify_conversation_project_link_on_conn(
                    tx,
                    &canonical_bot_id,
                    input.conversation_id,
                    input.project_id,
                )?;
                check_project_allows_doc_draft_rel_path_on_conn(
                    tx,
                    input.project_id,
                    Some(input.expected_project_path),
                    input.source_rel_path,
                )?;
                let run_id = format!("run_{}", new_uuid());
                let step_id = format!("step_{}", new_uuid());
                let deliverable_id = format!("deliv_{}", new_uuid());
                let chain_id = format!("doc:{}:{}", input.conversation_id, input.client_message_id);
                let vault_ref = format!("vault:doc-drafts/{deliverable_id}");
                let validators = json!({
                    "kind": DOC_DRAFT_VALIDATORS_KIND,
                    "composition": DOC_DRAFT_COMPOSITION,
                    "projectId": input.project_id,
                    "conversationId": input.conversation_id,
                    "clientMessageId": input.client_message_id,
                    "operation": input.operation,
                    "documentId": input.document_id,
                    "task": input.task,
                    "sourceRelPath": input.source_rel_path,
                    "sourceSha256": input.source_sha256,
                    "sourceVersion": input.source_version,
                    "draftRelPath": input.draft_rel_path,
                    "draftSha256": input.draft_sha256,
                    "valid": input.valid,
                    "validatorError": input.validator_error,
                });
                let validators_json = serde_json::to_string(&validators)?;
                let validators_sha256 = sha256_lower_hex(validators_json.as_bytes());
                let effective_epoch = policy_epoch.max(1);

                tx.execute(
                    "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, \
                     authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                     VALUES (?1, ?2, 'custom', ?3, NULL, 'owner', 0, 1, ?4, 'VERIFYING', 1, ?5, ?5)",
                    params![run_id, canonical_bot_id, chain_id, effective_epoch, now],
                )?;
                tx.execute(
                    "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state, started_at, ended_at) \
                     VALUES (?1, ?2, 1, 'tool', 'draft_local', 0, 'succeeded', ?3, ?3)",
                    params![step_id, run_id, now],
                )?;
                tx.execute(
                    "INSERT INTO bot_deliverables (
                        deliverable_id, run_id, bot_id, step_id, issuer, type,
                        artifact_sha256, bytes, vault_ref, receipt_state, required,
                        validators_json, validators_sha256, signoff_required,
                        signoff_approval_id, external_effect_ref
                     ) VALUES (?1, ?2, ?3, ?4, 'desk', 'post_draft', ?5, ?6, ?7, 'DRAFT', 1, ?8, ?9, 1, NULL, ?10)",
                    params![
                        deliverable_id,
                        run_id,
                        canonical_bot_id,
                        step_id,
                        input.draft_sha256,
                        input.draft_bytes.max(0),
                        vault_ref,
                        validators_json,
                        validators_sha256,
                        effect_ref,
                    ],
                )?;
                append_bot_run_event_on_conn(
                    tx,
                    &run_id,
                    "bot.document_draft.created",
                    &json!({
                        "deliverableId": deliverable_id,
                        "projectId": input.project_id,
                        "sourceRelPath": input.source_rel_path,
                        "operation": input.operation,
                    }),
                    Some(now),
                )?;

                if !input.valid {
                    tx.execute(
                        "UPDATE bot_deliverables SET receipt_state = 'INVALID' WHERE deliverable_id = ?1",
                        [&deliverable_id],
                    )?;
                    tx.execute(
                        "UPDATE bot_runs SET state = 'FAILED', updated_at = ?2, finished_at = ?2 WHERE run_id = ?1",
                        params![run_id, now],
                    )?;
                    append_bot_run_event_on_conn(
                        tx,
                        &run_id,
                        "deliverable.invalid",
                        &json!({
                            "deliverableId": deliverable_id,
                            "reason": input.validator_error.unwrap_or("validation_failed"),
                        }),
                        Some(now),
                    )?;
                    return Ok(DocumentDraftResult {
                        project_id: input.project_id.to_string(),
                        bot_run_id: run_id,
                        deliverable_id,
                        approval_id: None,
                        status: "invalid".to_string(),
                        receipt_state: "INVALID".to_string(),
                        payload_sha256: None,
                        policy_epoch: effective_epoch,
                        idempotent_replay: false,
                        draft_rel_path: None,
                    });
                }

                tx.execute(
                    "UPDATE bot_deliverables SET receipt_state = 'VALIDATED' WHERE deliverable_id = ?1 AND receipt_state = 'DRAFT'",
                    [&deliverable_id],
                )?;
                let payload_sha256 = document_draft_payload_sha256(
                    input.project_id,
                    input.source_rel_path,
                    input.source_sha256,
                    input.source_version,
                    input.draft_sha256,
                );
                let approval = create_bot_approval_bound_on_tx(
                    tx,
                    &CreateBotApprovalBoundInput {
                        bot_id: &canonical_bot_id,
                        run_id: &run_id,
                        action_id: &deliverable_id,
                        action_class: "deliverable_signoff",
                        reversible: false,
                        tainted: false,
                        payload_sha256: &payload_sha256,
                        ttl_sec: GENERAL_APPROVAL_TTL_SEC,
                        channel: Some("desktop"),
                    },
                    now,
                )?;
                let approval_id = approval["approvalId"]
                    .as_str()
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "approval_create_failed",
                        message: "Missing approvalId".to_string(),
                    })?
                    .to_string();
                let approval_epoch = approval["policyEpoch"].as_i64().unwrap_or(effective_epoch);
                tx.execute(
                    "UPDATE bot_deliverables SET signoff_approval_id = ?2 WHERE deliverable_id = ?1",
                    params![deliverable_id, approval_id],
                )?;
                tx.execute(
                    "UPDATE bot_runs SET state = 'AWAITING_SIGNOFF', updated_at = ?2 WHERE run_id = ?1",
                    params![run_id, now],
                )?;
                Ok(DocumentDraftResult {
                    project_id: input.project_id.to_string(),
                    bot_run_id: run_id,
                    deliverable_id,
                    approval_id: Some(approval_id),
                    status: "waiting_approval".to_string(),
                    receipt_state: "VALIDATED".to_string(),
                    payload_sha256: Some(payload_sha256),
                    policy_epoch: approval_epoch,
                    idempotent_replay: false,
                    draft_rel_path: (!input.draft_rel_path.is_empty())
                        .then(|| input.draft_rel_path.to_string()),
                })
            })
        })
    }

    pub fn is_signoff_or_doc_draft_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<bool>, DbError> {
        let aid = approval_id.trim();
        if aid.is_empty() {
            return Ok(None);
        }
        let req_bot = bot_id.trim();
        self.with_conn(|conn| {
            let appr_bot: Option<String> = conn
                .query_row(
                    "SELECT bot_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                    [aid],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(appr_bot_id) = appr_bot else {
                return Ok(None);
            };
            if !req_bot.is_empty() {
                let resolved = resolve_canonical_bot_id(conn, req_bot);
                if appr_bot_id != resolved {
                    return Err(DbError::Conflict {
                        code: "approval_bot_mismatch",
                        message: "Approval does not belong to requested bot".to_string(),
                    });
                }
            }
            Ok(Some(is_signoff_or_doc_draft_approval_on_conn(conn, aid)?))
        })
    }

    pub fn lookup_document_draft_by_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<DocumentDraftApprovalMeta>, DbError> {
        self.with_conn(|conn| lookup_document_draft_by_approval_on_conn(conn, bot_id, approval_id))
    }

    pub fn expire_and_check_doc_draft_terminal(
        &self,
        deliverable_id: &str,
    ) -> Result<bool, DbError> {
        let now = now_millis();
        let did = deliverable_id.trim();
        if did.is_empty() {
            return Ok(false);
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, Option<String>, Option<String>, Option<i64>)> = tx
                    .query_row(
                        "SELECT d.receipt_state, d.signoff_approval_id, a.status, a.expires_at \
                         FROM bot_deliverables d \
                         LEFT JOIN bot_approvals a ON a.approval_id = d.signoff_approval_id \
                         WHERE d.deliverable_id = ?1 \
                           AND substr(d.external_effect_ref, 1, 10) = 'doc_draft:' \
                         LIMIT 1",
                        [did],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((receipt_state, approval_id, approval_status, approval_expires_at)) = row
                else {
                    return Ok(false);
                };
                if matches!(receipt_state.as_str(), "SEALED" | "SIGNED_OFF") {
                    return Ok(false);
                }
                if receipt_state == "INVALID" {
                    return Ok(true);
                }
                if let (Some(aid), Some(status)) =
                    (approval_id.as_deref(), approval_status.as_deref())
                {
                    let mut effective_status = status.to_string();
                    if effective_status == "pending"
                        && approval_expires_at.is_some_and(|exp| exp <= now)
                    {
                        let changed = tx.execute(
                            "UPDATE bot_approvals SET status = 'expired' \
                             WHERE approval_id = ?1 AND status = 'pending' AND expires_at <= ?2",
                            params![aid, now],
                        )?;
                        if changed > 0 {
                            cancel_document_draft_for_approval_on_tx(tx, aid, now)?;
                            return Ok(true);
                        }
                        if let Some(st) = tx
                            .query_row(
                                "SELECT status FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                                [aid],
                                |r| r.get::<_, String>(0),
                            )
                            .optional()?
                        {
                            effective_status = st;
                        }
                    }
                    if matches!(
                        effective_status.as_str(),
                        "denied" | "rejected" | "void" | "cancelled" | "expired"
                    ) {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
        })
    }

    pub fn expire_stale_pending_doc_drafts(&self, limit: usize) -> Result<usize, DbError> {
        let now = now_millis();
        let cap = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let expired_ids: Vec<String> = {
                    let mut stmt = tx.prepare(
                        "SELECT a.approval_id FROM bot_approvals a \
                         WHERE a.status = 'pending' AND a.expires_at <= ?1 \
                           AND (a.action_class = 'deliverable_signoff' \
                                OR EXISTS(SELECT 1 FROM bot_deliverables d \
                                          WHERE d.signoff_approval_id = a.approval_id \
                                            AND substr(d.external_effect_ref, 1, 10) = 'doc_draft:')) \
                         ORDER BY a.expires_at ASC \
                         LIMIT ?2",
                    )?;
                    let rows = stmt.query_map(params![now, cap], |r| r.get(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                let mut expired = 0usize;
                for aid in expired_ids {
                    let changed = tx.execute(
                        "UPDATE bot_approvals SET status = 'expired' \
                         WHERE approval_id = ?1 AND status = 'pending' AND expires_at <= ?2",
                        params![aid, now],
                    )?;
                    if changed > 0 {
                        cancel_document_draft_for_approval_on_tx(tx, &aid, now)?;
                        expired += 1;
                    }
                }
                Ok(expired)
            })
        })
    }

    pub fn list_stale_doc_draft_rel_paths_page(
        &self,
        after_deliverable_id: Option<&str>,
        limit: usize,
    ) -> Result<StaleDocDraftPage, DbError> {
        let cap = limit.clamp(1, 500);
        let fetch_limit = i64::try_from(cap.saturating_add(1)).unwrap_or(501);
        let cursor = after_deliverable_id.filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT d.deliverable_id, d.validators_json, d.validators_sha256 \
                 FROM bot_deliverables d \
                 LEFT JOIN bot_approvals a ON a.approval_id = d.signoff_approval_id \
                 WHERE substr(d.external_effect_ref, 1, 10) = 'doc_draft:' \
                   AND d.receipt_state NOT IN ('SEALED', 'SIGNED_OFF') \
                   AND (?1 IS NULL OR d.deliverable_id > ?1) \
                   AND (d.receipt_state = 'INVALID' \
                        OR a.status IN ('denied', 'rejected', 'void', 'cancelled', 'expired')) \
                 ORDER BY d.deliverable_id ASC \
                 LIMIT ?2",
            )?;
            let raw_rows: Vec<(String, Option<String>, Option<String>)> = stmt
                .query_map(params![cursor, fetch_limit], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = raw_rows.len() > cap;
            let page_rows = if has_more {
                &raw_rows[..cap]
            } else {
                &raw_rows[..]
            };
            let next_cursor = if has_more {
                page_rows.last().map(|(id, _, _)| id.clone())
            } else {
                None
            };
            let mut rel_paths = Vec::new();
            for (_, vjson, vsha) in page_rows {
                let Ok(parsed) =
                    parse_and_verify_doc_draft_validators(vjson.as_deref(), vsha.as_deref())
                else {
                    continue;
                };
                if let Some(rel) = parsed
                    .get("draftRelPath")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    rel_paths.push(rel.to_string());
                }
            }
            Ok(StaleDocDraftPage {
                rel_paths,
                next_cursor,
            })
        })
    }

    pub fn list_stale_doc_draft_rel_paths(&self, limit: usize) -> Result<Vec<String>, DbError> {
        Ok(self
            .list_stale_doc_draft_rel_paths_page(None, limit)?
            .rel_paths)
    }

    pub fn seal_document_draft_approval(
        &self,
        input: &SealDocumentDraftInput<'_>,
    ) -> Result<Value, DbError> {
        self.seal_document_draft_approval_with_verify(input, || Ok(()))
    }

    pub fn seal_document_draft_approval_with_verify(
        &self,
        input: &SealDocumentDraftInput<'_>,
        verify_unchanged: impl FnOnce() -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        let bot_id = input.bot_id;
        let approval_id = input.approval_id;
        let run_id = input.run_id;
        let step_id = input.step_id;
        let expected_payload_sha256 = input.expected_payload_sha256;
        let expected_policy_epoch = input.expected_policy_epoch;
        let channel = input.channel;
        let actor = input.actor;
        let caller_is_owner = input.caller_is_owner;
        let expected_project_path = input.expected_project_path;
        let verified_source_sha256 = input.verified_source_sha256;
        let verified_draft_sha256 = input.verified_draft_sha256;
        if channel.is_some_and(|ch| ch.eq_ignore_ascii_case("email")) {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Approvals over email channel are forbidden".to_string(),
            });
        }
        let approval_id = approval_id.trim();
        let req_bot = bot_id.trim();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let approval_row: Option<(String, String, String, String, i64, String, i64)> = tx
                    .query_row(
                        "SELECT bot_id, run_id, action_id, action_class, policy_epoch, status, expires_at \
                         FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [approval_id],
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
                    .optional()?;
                let Some((
                    appr_bot_id,
                    appr_run_id,
                    appr_action_id,
                    approval_action_class,
                    approval_epoch,
                    approval_status,
                    approval_expires_at,
                )) = approval_row
                else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: format!("Document draft approval {approval_id} not found"),
                    });
                };
                if !req_bot.is_empty() {
                    let resolved_req_bot = resolve_canonical_bot_id(tx, req_bot);
                    if appr_bot_id != resolved_req_bot {
                        return Err(DbError::Conflict {
                            code: "approval_bot_mismatch",
                            message: "Approval does not belong to requested bot".to_string(),
                        });
                    }
                }
                if !caller_is_owner {
                    return Err(DbError::Forbidden {
                        code: "owner_required",
                        message: "Only the Nara owner can seal document draft approvals."
                            .to_string(),
                    });
                }
                ensure_not_estopped_on_conn(tx)?;
                if approval_action_class != "deliverable_signoff" {
                    return Err(DbError::Conflict {
                        code: "approval_action_class_mismatch",
                        message: "Document draft signoff requires action_class 'deliverable_signoff'"
                            .to_string(),
                    });
                }
                if approval_status == "pending" && approval_expires_at <= now {
                    tx.execute(
                        "UPDATE bot_approvals SET status = 'expired' \
                         WHERE approval_id = ?1 AND status = 'pending' AND expires_at <= ?2",
                        params![approval_id, now],
                    )?;
                    cancel_document_draft_for_approval_on_tx(tx, approval_id, now)?;
                    return Ok(Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Document draft approval has expired".to_string(),
                    }));
                }
                if approval_status == "expired" {
                    cancel_document_draft_for_approval_on_tx(tx, approval_id, now)?;
                    return Ok(Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Document draft approval has expired".to_string(),
                    }));
                }
                if matches!(approval_status.as_str(), "void" | "denied" | "rejected" | "cancelled") {
                    cancel_document_draft_for_approval_on_tx(tx, approval_id, now)?;
                    return Ok(Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: format!(
                            "Document draft approval is no longer executable (status={approval_status})"
                        ),
                    }));
                }
                if approval_status != "pending" {
                    return Ok(Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: format!(
                            "Document draft approval is no longer executable (status={approval_status})"
                        ),
                    }));
                }
                let bot_row: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&appr_bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((bot_state, live_epoch)) = bot_row else {
                    return Err(DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {appr_bot_id} not found"),
                    });
                };
                if bot_state != "active" {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {appr_bot_id} is not active (state={bot_state})"),
                    });
                }
                if live_epoch != approval_epoch {
                    tx.execute(
                        "UPDATE bot_approvals SET status = 'void' \
                         WHERE approval_id = ?1 AND status = 'pending'",
                        [approval_id],
                    )?;
                    cancel_document_draft_for_approval_on_tx(tx, approval_id, now)?;
                    return Ok(Err(DbError::Conflict {
                        code: "approval_epoch_mismatch",
                        message: format!(
                            "Approval {approval_id} epoch {approval_epoch} does not match live bot epoch {live_epoch}"
                        ),
                    }));
                }

                let deliv_row: Option<(
                    String,
                    String,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                    String,
                    Option<String>,
                )> = tx
                    .query_row(
                        "SELECT deliverable_id, run_id, bot_id, artifact_sha256, validators_json, \
                                validators_sha256, receipt_state, external_effect_ref \
                         FROM bot_deliverables \
                         WHERE signoff_approval_id = ?1 LIMIT 1",
                        [approval_id],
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
                    deliverable_id,
                    deliv_run_id,
                    deliv_bot_id,
                    artifact_sha256,
                    validators_json,
                    validators_sha256,
                    receipt_state,
                    external_effect_ref,
                )) = deliv_row
                else {
                    return Err(DbError::Conflict {
                        code: "document_draft_deliverable_missing",
                        message: "Deliverable row for document draft approval is missing"
                            .to_string(),
                    });
                };
                if deliv_bot_id != appr_bot_id
                    || deliv_run_id != appr_run_id
                    || deliverable_id != appr_action_id
                    || !external_effect_ref
                        .as_deref()
                        .is_some_and(|s| s.starts_with(DOC_DRAFT_KEY_PREFIX))
                {
                    return Err(DbError::Conflict {
                        code: "document_draft_deliverable_mismatch",
                        message: "Approval does not match linked document draft deliverable"
                            .to_string(),
                    });
                }
                if let Some(req_run) = run_id
                    && req_run != deliv_run_id
                {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed_or_mismatched",
                        message: "Requested runId does not match document draft".to_string(),
                    });
                }
                if let Some(req_step) = step_id
                    && req_step != deliverable_id
                {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed_or_mismatched",
                        message: "Requested stepId does not match document draft deliverable"
                            .to_string(),
                    });
                }
                if receipt_state != "VALIDATED" {
                    return Err(DbError::Conflict {
                        code: "deliverable_not_validated",
                        message: format!(
                            "Document draft deliverable is not VALIDATED (state={receipt_state})"
                        ),
                    });
                }
                let parsed = parse_and_verify_doc_draft_validators(
                    validators_json.as_deref(),
                    validators_sha256.as_deref(),
                )?;
                let validators_sha256 = validators_sha256.unwrap_or_default();
                let req = |key: &str| {
                    parsed
                        .get(key)
                        .and_then(Value::as_str)
                        .ok_or_else(|| DbError::Conflict {
                            code: "document_draft_metadata_corrupted",
                            message: format!("Missing field {key} on document draft deliverable"),
                        })
                };
                let project_id = req("projectId")?;
                let source_rel_path = req("sourceRelPath")?;
                let stored_source_sha = req("sourceSha256")?;
                let source_version = req("sourceVersion")?;
                let stored_draft_sha = req("draftSha256")?;

                check_project_allows_doc_draft_rel_path_on_conn(
                    tx,
                    project_id,
                    Some(expected_project_path),
                    source_rel_path,
                )?;
                if verified_source_sha256 != stored_source_sha
                    || source_version != format!("sha256:{stored_source_sha}")
                {
                    return Err(DbError::Conflict {
                        code: "source_version_drift",
                        message: "Source document changed after draft validation".to_string(),
                    });
                }
                if verified_draft_sha256 != stored_draft_sha
                    || verified_draft_sha256 != artifact_sha256
                {
                    return Err(DbError::Conflict {
                        code: "draft_hash_mismatch",
                        message: "Draft content hash changed after validation".to_string(),
                    });
                }
                let computed_payload_sha = document_draft_payload_sha256(
                    project_id,
                    source_rel_path,
                    stored_source_sha,
                    source_version,
                    stored_draft_sha,
                );
                if let Some(exp_sha) = expected_payload_sha256
                    && exp_sha != computed_payload_sha
                {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed_or_mismatched",
                        message: "Approval payloadSha256 does not match document draft".to_string(),
                    });
                }
                let consume_res = BotsDb::consume_bot_approval_on_tx(
                    tx,
                    &ConsumeBotApprovalInput {
                        bot_id: &deliv_bot_id,
                        approval_id,
                        decision: "approve",
                        run_id: Some(run_id.unwrap_or(&deliv_run_id)),
                        step_id: Some(step_id.unwrap_or(&deliverable_id)),
                        expected_payload_sha256: Some(
                            expected_payload_sha256.unwrap_or(&computed_payload_sha),
                        ),
                        expected_policy_epoch: Some(expected_policy_epoch.unwrap_or(approval_epoch)),
                        channel,
                        actor,
                    },
                    None,
                    false,
                    caller_is_owner,
                    self.deps.reject_personal_action,
                )?;
                if let Err(err) = consume_res {
                    return Ok(Err(err));
                }
                verify_unchanged()?;
                let signed = tx.execute(
                    "UPDATE bot_deliverables SET receipt_state = 'SIGNED_OFF' \
                     WHERE deliverable_id = ?1 AND receipt_state = 'VALIDATED'",
                    [&deliverable_id],
                )?;
                if signed != 1 {
                    return Err(DbError::Conflict {
                        code: "deliverable_signoff_conflict",
                        message: "Failed to transition deliverable VALIDATED -> SIGNED_OFF"
                            .to_string(),
                    });
                }
                let sealed_sha256 = document_draft_sealed_sha256(
                    &artifact_sha256,
                    &validators_sha256,
                    Some(approval_id),
                    external_effect_ref.as_deref(),
                );
                let sealed = tx.execute(
                    "UPDATE bot_deliverables \
                     SET receipt_state = 'SEALED', sealed_sha256 = ?2, sealed_at = ?3 \
                     WHERE deliverable_id = ?1 AND receipt_state = 'SIGNED_OFF'",
                    params![deliverable_id, sealed_sha256, now],
                )?;
                if sealed != 1 {
                    return Err(DbError::Conflict {
                        code: "deliverable_seal_conflict",
                        message: "Failed to transition deliverable SIGNED_OFF -> SEALED"
                            .to_string(),
                    });
                }
                append_bot_run_event_on_conn(
                    tx,
                    &deliv_run_id,
                    "deliverable.sealed",
                    &json!({
                        "deliverableId": deliverable_id,
                        "approvalId": approval_id,
                        "sealedSha256": sealed_sha256,
                        "projectId": project_id,
                        "sourceRelPath": source_rel_path,
                    }),
                    Some(now),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "deliverable.sealed",
                    &json!({
                        "deliverableId": deliverable_id,
                        "botId": deliv_bot_id,
                        "botRunId": deliv_run_id,
                        "approvalId": approval_id,
                        "projectId": project_id,
                        "sealedSha256": sealed_sha256,
                    }),
                )?;
                let run_updated = tx.execute(
                    "UPDATE bot_runs SET state = 'DONE', updated_at = ?2, finished_at = ?2 \
                     WHERE run_id = ?1 AND bot_id = ?3 AND state = 'AWAITING_SIGNOFF' AND policy_epoch = ?4",
                    params![deliv_run_id, now, deliv_bot_id, live_epoch],
                )?;
                if run_updated != 1 {
                    return Err(DbError::Conflict {
                        code: "bot_run_state_conflict",
                        message: "Bot run is not awaiting signoff or policy epoch changed"
                            .to_string(),
                    });
                }
                Ok(Ok(json!({
                    "ok": true,
                    "status": "sealed",
                    "approvalId": approval_id,
                    "botId": deliv_bot_id,
                    "botRunId": deliv_run_id,
                    "deliverableId": deliverable_id,
                    "receiptState": "SEALED",
                    "sealedSha256": sealed_sha256,
                    "sealedAt": now,
                })))
            })?
        })
    }
}
