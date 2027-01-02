use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::SessionsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::ct_eq_hex_64;
use af_desk_db_core::validation::validate_plan_tool;
use af_desk_db_core::{allowed_projects_param, session_in_allowed_projects};

pub const TOOL_APPROVAL_STATUS_PENDING: &str = "pending";
pub const TOOL_APPROVAL_STATUS_APPROVED: &str = "approved";
pub const TOOL_APPROVAL_STATUS_DENIED: &str = "denied";
pub const TOOL_APPROVAL_STATUS_EXPIRED: &str = "expired";
pub const TOOL_APPROVAL_STATUS_CONSUMED: &str = "consumed";

pub const TOOL_APPROVAL_DECISION_APPROVE: &str = "approve";
pub const TOOL_APPROVAL_DECISION_DENY: &str = "deny";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolApprovalRiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl ToolApprovalRiskLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }

    pub const fn is_mobile_approvable(self) -> bool {
        matches!(self, Self::Low | Self::Medium)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionToolApprovalRecord {
    pub approval_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub provider: String,
    pub request_id: String,
    pub tool_name: String,
    pub tool_input: Value,
    pub risk_level: ToolApprovalRiskLevel,
    pub mobile_approvable: bool,
    pub action_hash: String,
    pub status: String,
    pub decision: Option<String>,
    pub decision_reason: Option<String>,
    pub decided_by: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub decided_at: Option<String>,
    pub consumed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security_warning: Option<String>,
}

pub struct CreateSessionToolApprovalInput<'a> {
    pub approval_id: &'a str,
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub provider: &'a str,
    pub request_id: &'a str,
    pub tool_name: &'a str,
    pub tool_input: &'a Value,
    pub risk_level: ToolApprovalRiskLevel,
    pub security_warning: Option<&'a str>,
    pub action_hash: &'a str,
    pub created_at: &'a str,
    pub expires_at: &'a str,
}

pub struct DecideSessionToolApprovalInput<'a> {
    pub approval_id: &'a str,
    pub expected_session_id: Option<&'a str>,
    pub action_hash: &'a str,
    pub decision: &'a str,
    pub decision_reason: Option<&'a str>,
    pub decided_by: &'a str,
    pub now_rfc3339: &'a str,
}

pub struct ConsumeSessionToolApprovalInput<'a> {
    pub approval_id: &'a str,
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub provider: &'a str,
    pub request_id: &'a str,
    pub action_hash: &'a str,
    pub now_rfc3339: &'a str,
}

fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: BTreeMap<&str, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.as_str(), canonicalize_json(v));
            }
            let mut out = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.to_string(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

pub fn compute_tool_action_hash(
    session_id: &str,
    turn_id: &str,
    provider: &str,
    request_id: &str,
    tool_name: &str,
    tool_input: &Value,
) -> String {
    let payload = json!({
        "v": 1,
        "sessionId": session_id.trim(),
        "turnId": turn_id.trim(),
        "provider": provider.trim(),
        "requestId": request_id.trim(),
        "toolName": tool_name.trim(),
        "toolInput": canonicalize_json(tool_input),
    });
    let canonical = serde_json::to_string(&payload).unwrap_or_default();
    let digest = Sha256::digest(canonical.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn is_valid_hex_64(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn map_row(row: &rusqlite::Row<'_>) -> Result<SessionToolApprovalRecord, rusqlite::Error> {
    let raw_input: String = row.get(6)?;
    let raw_risk: String = row.get(7)?;
    let risk_level = ToolApprovalRiskLevel::parse(&raw_risk).unwrap_or(ToolApprovalRiskLevel::High);
    let tool_input = serde_json::from_str::<Value>(&raw_input).unwrap_or_else(|_| json!({}));
    Ok(SessionToolApprovalRecord {
        approval_id: row.get(0)?,
        session_id: row.get(1)?,
        turn_id: row.get(2)?,
        provider: row.get(3)?,
        request_id: row.get(4)?,
        tool_name: row.get(5)?,
        tool_input,
        risk_level,
        mobile_approvable: risk_level.is_mobile_approvable(),
        action_hash: row.get(8)?,
        status: row.get(9)?,
        decision: row.get(10)?,
        decision_reason: row.get(11)?,
        decided_by: row.get(12)?,
        created_at: row.get(13)?,
        expires_at: row.get(14)?,
        decided_at: row.get(15)?,
        consumed_at: row.get(16)?,
        security_warning: row
            .get::<_, Option<String>>(17)?
            .filter(|warning| !warning.trim().is_empty()),
    })
}

const SELECT_COLUMNS: &str = "approval_id, session_id, turn_id, provider, request_id, tool_name, \
    tool_input_json, risk_level, action_hash, status, decision, decision_reason, decided_by, \
    created_at, expires_at, decided_at, consumed_at, security_warning";

fn select_by_id(
    conn: &Connection,
    approval_id: &str,
) -> Result<Option<SessionToolApprovalRecord>, DbError> {
    let sql = format!("SELECT {SELECT_COLUMNS} FROM session_tool_approvals WHERE approval_id = ?1");
    conn.query_row(&sql, [approval_id], map_row)
        .optional()
        .map_err(DbError::from)
}

fn expire_stale_pending_rows(conn: &Connection, now_rfc3339: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE session_tool_approvals \
         SET status = ?1, decision = ?2, decision_reason = 'expired', \
             decided_by = 'system:timeout', decided_at = ?3 \
         WHERE status = ?4 AND expires_at <= ?3",
        params![
            TOOL_APPROVAL_STATUS_EXPIRED,
            TOOL_APPROVAL_DECISION_DENY,
            now_rfc3339,
            TOOL_APPROVAL_STATUS_PENDING,
        ],
    )?;
    Ok(())
}

impl SessionsDb<'_> {
    #[cfg(any(test, feature = "test-support"))]
    pub fn create_session_tool_approval(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
    ) -> Result<SessionToolApprovalRecord, DbError> {
        if input.approval_id.trim().is_empty()
            || input.session_id.trim().is_empty()
            || input.turn_id.trim().is_empty()
            || input.provider.trim().is_empty()
            || input.request_id.trim().is_empty()
            || input.tool_name.trim().is_empty()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_tool_approval",
                message: "Tool approval identifiers and toolName must not be empty".to_string(),
            });
        }
        if !is_valid_hex_64(input.action_hash) {
            return Err(DbError::InvalidInput {
                code: "invalid_action_hash",
                message: "actionHash must be a 64-character hex SHA-256 digest".to_string(),
            });
        }
        let tool_input_json = serde_json::to_string(&canonicalize_json(input.tool_input))?;
        let security_warning = input
            .security_warning
            .map(str::trim)
            .filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO session_tool_approvals \
                 (approval_id, session_id, turn_id, provider, request_id, tool_name, \
                  tool_input_json, risk_level, action_hash, status, created_at, expires_at, \
                  security_warning) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    input.approval_id.trim(),
                    input.session_id.trim(),
                    input.turn_id.trim(),
                    input.provider.trim(),
                    input.request_id.trim(),
                    input.tool_name.trim(),
                    tool_input_json,
                    input.risk_level.as_str(),
                    input.action_hash.to_ascii_lowercase(),
                    TOOL_APPROVAL_STATUS_PENDING,
                    input.created_at,
                    input.expires_at,
                    security_warning,
                ],
            )?;
            select_by_id(conn, input.approval_id.trim())?.ok_or_else(|| DbError::NotFound {
                code: "tool_approval_not_found",
                message: "Created tool approval could not be reloaded".to_string(),
            })
        })
    }

    pub fn create_session_tool_approval_unless_estopped(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
    ) -> Result<(SessionToolApprovalRecord, i64), DbError> {
        self.create_session_tool_approval_inner(input, false, || false)
    }

    pub fn create_session_tool_approval_unless_closed(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
        is_closed: impl FnOnce() -> bool,
    ) -> Result<(SessionToolApprovalRecord, i64), DbError> {
        self.create_session_tool_approval_inner(input, true, is_closed)
    }

    fn create_session_tool_approval_inner(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
        check_turn_active: bool,
        is_closed: impl FnOnce() -> bool,
    ) -> Result<(SessionToolApprovalRecord, i64), DbError> {
        let approval_id = input.approval_id.trim();
        let session_id = input.session_id.trim();
        let turn_id = input.turn_id.trim();
        let provider = input.provider.trim();
        let request_id = input.request_id.trim();
        let tool_name = input.tool_name.trim();
        if approval_id.is_empty()
            || session_id.is_empty()
            || turn_id.is_empty()
            || provider.is_empty()
            || request_id.is_empty()
            || tool_name.is_empty()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_tool_approval",
                message: "Tool approval identifiers and toolName must not be empty".to_string(),
            });
        }
        if !is_valid_hex_64(input.action_hash) {
            return Err(DbError::InvalidInput {
                code: "invalid_action_hash",
                message: "actionHash must be a 64-character hex SHA-256 digest".to_string(),
            });
        }
        validate_plan_tool(tool_name, None, input.tool_input)?;
        let tool_input_json = serde_json::to_string(&canonicalize_json(input.tool_input))?;
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let estop_raw: Option<String> = tx
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let estop_active = estop_raw
            .as_deref()
            .is_some_and(|v| matches!(v, "1" | "true" | "on"));
        let created_estop_epoch = af_desk_db_core::estop_epoch_on_conn(&tx)?;
        let session = crate::session_read::get_session_on_conn(&tx, session_id)?;
        let af_bound = session.is_af_bound();
        if !af_bound && estop_active {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: "Emergency stop is active; new tool approvals are blocked".to_string(),
            });
        }
        if session.archived_at.is_some() || session.status == "archived" {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: "Archived session cannot create tool approvals".to_string(),
            });
        }
        if check_turn_active {
            let turn_status: Option<String> = tx
                .query_row(
                    "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            if !matches!(turn_status.as_deref(), Some("running" | "starting")) || is_closed() {
                return Err(DbError::Conflict {
                    code: "turn_not_active",
                    message: format!("Turn {turn_id} is not active"),
                });
            }
        }
        let security_warning = input
            .security_warning
            .map(str::trim)
            .filter(|s| !s.is_empty());
        tx.execute(
            "INSERT INTO session_tool_approvals \
             (approval_id, session_id, turn_id, provider, request_id, tool_name, \
              tool_input_json, risk_level, action_hash, status, created_at, expires_at, \
              security_warning) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                approval_id,
                session_id,
                turn_id,
                provider,
                request_id,
                tool_name,
                tool_input_json,
                input.risk_level.as_str(),
                input.action_hash.to_ascii_lowercase(),
                TOOL_APPROVAL_STATUS_PENDING,
                input.created_at,
                input.expires_at,
                security_warning,
            ],
        )?;
        let rec = select_by_id(&tx, approval_id)?.ok_or_else(|| DbError::NotFound {
            code: "tool_approval_not_found",
            message: "Created tool approval could not be reloaded".to_string(),
        })?;
        let payload = session_tool_approval_requested_event_payload(&rec);
        af_desk_db_core::append_event_on_conn(
            &tx,
            Some(session_id),
            "session.tool_approval.requested",
            &payload,
        )?;
        let mut needs_input_payload = json!({
            "sessionId": session_id,
            "projectId": session.project_id,
            "turnId": turn_id,
            "approvalId": rec.approval_id,
            "toolName": rec.tool_name,
            "riskLevel": rec.risk_level.as_str(),
            "dedupKey": format!("session.needs_input:{session_id}:{}", rec.approval_id),
            "session": {
                "id": session_id,
                "purpose": session.purpose,
                "workKey": session.work_key
            }
        });
        if let Some(warning) = rec.security_warning.as_deref() {
            needs_input_payload["securityWarning"] = Value::String(warning.to_string());
        }
        af_desk_db_core::append_event_on_conn(
            &tx,
            Some(session_id),
            "session.needs_input",
            &needs_input_payload,
        )?;
        tx.commit()?;
        Ok((rec, created_estop_epoch))
    }

    pub fn get_session_tool_approval(
        &self,
        approval_id: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        self.with_conn(|conn| select_by_id(conn, approval_id.trim()))
    }

    pub fn list_session_tool_approvals(
        &self,
        session_id: Option<&str>,
        status: Option<&str>,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        self.list_session_tool_approvals_in_projects(session_id, status, None, now_rfc3339)
    }

    pub fn list_session_tool_approvals_in_projects(
        &self,
        session_id: Option<&str>,
        status: Option<&str>,
        allowed_project_ids: Option<&[String]>,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        self.with_conn(|conn| {
            expire_stale_pending_rows(conn, now_rfc3339)?;
            let status_filter = status
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
            let session_filter = session_id.map(str::trim).filter(|s| !s.is_empty());
            let mut stmt = conn.prepare(&format!(
                "SELECT {SELECT_COLUMNS} FROM session_tool_approvals \
                 WHERE (?1 IS NULL OR session_id = ?1) AND (?2 IS NULL OR status = ?2) AND {} \
                 ORDER BY created_at DESC LIMIT 200",
                session_in_allowed_projects("session_tool_approvals.session_id", 3)
            ))?;
            let rows = stmt
                .query_map(
                    params![
                        session_filter,
                        status_filter,
                        allowed_projects_param(allowed_project_ids)
                    ],
                    map_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn decide_session_tool_approval(
        &self,
        input: &DecideSessionToolApprovalInput<'_>,
    ) -> Result<SessionToolApprovalRecord, DbError> {
        let decision = input.decision.trim();
        let next_status = match decision {
            TOOL_APPROVAL_DECISION_APPROVE => TOOL_APPROVAL_STATUS_APPROVED,
            TOOL_APPROVAL_DECISION_DENY => TOOL_APPROVAL_STATUS_DENIED,
            _ => {
                return Err(DbError::InvalidInput {
                    code: "invalid_decision",
                    message: "decision must be 'approve' or 'deny'".to_string(),
                });
            }
        };
        let normalized_hash = input.action_hash.trim().to_ascii_lowercase();
        if !is_valid_hex_64(&normalized_hash) {
            return Err(DbError::InvalidInput {
                code: "invalid_action_hash",
                message: "actionHash must be a 64-character hex SHA-256 digest".to_string(),
            });
        }
        let approval_id = input.approval_id.trim();
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(existing) = select_by_id(&tx, approval_id)? else {
            return Err(DbError::NotFound {
                code: "tool_approval_not_found",
                message: format!("Tool approval {approval_id} not found"),
            });
        };
        if let Some(expected_sid) = input.expected_session_id
            && existing.session_id != expected_sid
        {
            return Err(DbError::NotFound {
                code: "tool_approval_not_found",
                message: format!("Tool approval {approval_id} does not belong to session"),
            });
        }
        if !ct_eq_hex_64(&existing.action_hash, &normalized_hash) {
            return Err(DbError::Conflict {
                code: "approval_action_hash_mismatch",
                message: "actionHash does not match the pending tool call".to_string(),
            });
        }
        if existing.status != TOOL_APPROVAL_STATUS_PENDING {
            return Err(DbError::Conflict {
                code: "approval_already_decided",
                message: format!("Tool approval is already {}", existing.status),
            });
        }
        if existing.expires_at.as_str() <= input.now_rfc3339 {
            tx.execute(
                "UPDATE session_tool_approvals \
                 SET status = ?1, decision = ?2, decision_reason = 'expired', \
                     decided_by = 'system:timeout', decided_at = ?3 \
                 WHERE approval_id = ?4 AND status = ?5",
                params![
                    TOOL_APPROVAL_STATUS_EXPIRED,
                    TOOL_APPROVAL_DECISION_DENY,
                    input.now_rfc3339,
                    approval_id,
                    TOOL_APPROVAL_STATUS_PENDING,
                ],
            )?;
            tx.commit()?;
            return Err(DbError::Conflict {
                code: "approval_expired",
                message: "Tool approval request has expired".to_string(),
            });
        }
        if decision == TOOL_APPROVAL_DECISION_APPROVE {
            validate_plan_tool(&existing.tool_name, None, &existing.tool_input)?;
        }
        let reason = input
            .decision_reason
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let changed = tx.execute(
            "UPDATE session_tool_approvals \
             SET status = ?1, decision = ?2, decision_reason = ?3, decided_by = ?4, decided_at = ?5 \
             WHERE approval_id = ?6 AND session_id = ?7 AND action_hash = ?8 \
               AND status = ?9 AND expires_at > ?10",
            params![
                next_status,
                decision,
                reason,
                input.decided_by.trim(),
                input.now_rfc3339,
                approval_id,
                existing.session_id,
                normalized_hash,
                TOOL_APPROVAL_STATUS_PENDING,
                input.now_rfc3339,
            ],
        )?;
        if changed != 1 {
            return Err(DbError::Conflict {
                code: "approval_already_decided",
                message: "Tool approval could not be transitioned atomically".to_string(),
            });
        }
        let updated = select_by_id(&tx, approval_id)?.ok_or_else(|| DbError::NotFound {
            code: "tool_approval_not_found",
            message: format!("Tool approval {approval_id} missing after update"),
        })?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn expire_session_tool_approval(
        &self,
        approval_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        let approval_id = approval_id.trim();
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE session_tool_approvals \
             SET status = ?1, decision = ?2, decision_reason = ?3, \
                 decided_by = 'system:timeout', decided_at = ?4 \
             WHERE approval_id = ?5 AND status = ?6",
            params![
                TOOL_APPROVAL_STATUS_EXPIRED,
                TOOL_APPROVAL_DECISION_DENY,
                reason.trim(),
                now_rfc3339,
                approval_id,
                TOOL_APPROVAL_STATUS_PENDING,
            ],
        )?;
        let updated = if changed == 1 {
            select_by_id(&tx, approval_id)?
        } else {
            None
        };
        if let Some(rec) = &updated {
            append_expiry_event(&tx, rec)?;
        }
        tx.commit()?;
        Ok(updated)
    }

    pub fn expire_unconsumed_session_tool_approval(
        &self,
        approval_id: &str,
        reason: &str,
        decided_by: &str,
        now_rfc3339: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        let approval_id = approval_id.trim();
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE session_tool_approvals \
             SET status = ?1, decision = ?2, decision_reason = ?3, \
                 decided_by = ?8, decided_at = ?4 \
             WHERE approval_id = ?5 AND consumed_at IS NULL \
               AND (status IN (?6, ?7) \
                    OR (status = ?1 AND decided_by = ?8 \
                        AND decision_reason = 'expired' AND ?3 <> 'expired'))",
            params![
                TOOL_APPROVAL_STATUS_EXPIRED,
                TOOL_APPROVAL_DECISION_DENY,
                reason.trim(),
                now_rfc3339,
                approval_id,
                TOOL_APPROVAL_STATUS_PENDING,
                TOOL_APPROVAL_STATUS_APPROVED,
                decided_by,
            ],
        )?;
        let updated = if changed == 1 {
            select_by_id(&tx, approval_id)?
        } else {
            None
        };
        if let Some(rec) = &updated {
            append_expiry_event(&tx, rec)?;
        }
        tx.commit()?;
        Ok(updated)
    }

    pub fn expire_pending_session_tool_approvals_for_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        self.expire_pending_session_tool_approvals_for_turn_matching(
            session_id,
            turn_id,
            reason,
            now_rfc3339,
            |_| true,
        )
    }

    pub fn expire_pending_session_tool_approvals_for_turn_matching(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        now_rfc3339: &str,
        includes: impl Fn(&str) -> bool,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut ids = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT approval_id FROM session_tool_approvals \
                 WHERE session_id = ?1 AND turn_id = ?2 AND status = ?3",
            )?;
            let rows = stmt.query_map(
                params![
                    session_id.trim(),
                    turn_id.trim(),
                    TOOL_APPROVAL_STATUS_PENDING
                ],
                |r| r.get::<_, String>(0),
            )?;
            for item in rows {
                let id = item?;
                if includes(&id) {
                    ids.push(id);
                }
            }
        }
        let mut expired = Vec::with_capacity(ids.len());
        for aid in &ids {
            let changed = tx.execute(
                "UPDATE session_tool_approvals \
                 SET status = ?1, decision = ?2, decision_reason = ?3, \
                     decided_by = 'system:timeout', decided_at = ?4 \
                 WHERE approval_id = ?5 AND status = ?6",
                params![
                    TOOL_APPROVAL_STATUS_EXPIRED,
                    TOOL_APPROVAL_DECISION_DENY,
                    reason.trim(),
                    now_rfc3339,
                    aid,
                    TOOL_APPROVAL_STATUS_PENDING,
                ],
            )?;
            if changed == 1
                && let Some(rec) = select_by_id(&tx, aid)?
            {
                append_expiry_event(&tx, &rec)?;
                expired.push(rec);
            }
        }
        tx.commit()?;
        Ok(expired)
    }
}

fn append_expiry_event(conn: &Connection, rec: &SessionToolApprovalRecord) -> Result<(), DbError> {
    af_desk_db_core::append_event_on_conn(
        conn,
        Some(&rec.session_id),
        "session.tool_approval.resolved",
        &session_tool_approval_resolved_event_payload(rec),
    )?;
    Ok(())
}

fn session_tool_approval_requested_event_payload(rec: &SessionToolApprovalRecord) -> Value {
    let mut payload = json!({
        "approvalId": rec.approval_id,
        "sessionId": rec.session_id,
        "turnId": rec.turn_id,
        "provider": rec.provider,
        "requestId": rec.request_id,
        "toolName": rec.tool_name,
        "toolInput": rec.tool_input,
        "riskLevel": rec.risk_level,
        "mobileApprovable": rec.mobile_approvable,
        "actionHash": rec.action_hash,
        "status": rec.status,
        "createdAt": rec.created_at,
        "expiresAt": rec.expires_at,
    });
    if let Some(warning) = rec.security_warning.as_deref() {
        payload["securityWarning"] = Value::String(warning.to_string());
    }
    payload
}

pub fn session_tool_approval_resolved_event_payload(rec: &SessionToolApprovalRecord) -> Value {
    let mut payload = json!({
        "approvalId": rec.approval_id,
        "sessionId": rec.session_id,
        "turnId": rec.turn_id,
        "provider": rec.provider,
        "requestId": rec.request_id,
        "toolName": rec.tool_name,
        "riskLevel": rec.risk_level,
        "mobileApprovable": rec.mobile_approvable,
        "actionHash": rec.action_hash,
        "status": rec.status,
        "decision": rec.decision,
        "reason": rec.decision_reason,
        "decidedBy": rec.decided_by,
        "decidedAt": rec.decided_at,
    });
    if let Some(warning) = rec.security_warning.as_deref() {
        payload["securityWarning"] = Value::String(warning.to_string());
    }
    payload
}

pub fn expire_pending_session_tool_approvals_on_conn(
    conn: &Connection,
    non_af_only: bool,
    reason: &str,
    now_rfc3339: &str,
) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
    let mut candidates = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT approval_id, session_id FROM session_tool_approvals \
             WHERE status IN (?1, ?2) AND consumed_at IS NULL",
        )?;
        let rows = stmt.query_map(
            params![TOOL_APPROVAL_STATUS_PENDING, TOOL_APPROVAL_STATUS_APPROVED],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        for item in rows {
            candidates.push(item?);
        }
    }
    let mut expired = Vec::new();
    for (aid, sid) in candidates {
        if non_af_only
            && let Ok(sess) = crate::session_read::get_session_on_conn(conn, &sid)
            && sess.is_af_bound()
        {
            continue;
        }
        let changed = conn.execute(
            "UPDATE session_tool_approvals \
             SET status = ?1, decision = ?2, decision_reason = ?3, \
                 decided_by = 'system:stop', decided_at = ?4 \
             WHERE approval_id = ?5 AND status IN (?6, ?7) AND consumed_at IS NULL",
            params![
                TOOL_APPROVAL_STATUS_EXPIRED,
                TOOL_APPROVAL_DECISION_DENY,
                reason.trim(),
                now_rfc3339,
                aid,
                TOOL_APPROVAL_STATUS_PENDING,
                TOOL_APPROVAL_STATUS_APPROVED,
            ],
        )?;
        if changed == 1
            && let Some(rec) = select_by_id(conn, &aid)?
        {
            expired.push(rec);
        }
    }
    Ok(expired)
}

impl SessionsDb<'_> {
    pub fn expire_pending_session_tool_approvals(
        &self,
        non_af_only: bool,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let expired =
            expire_pending_session_tool_approvals_on_conn(&tx, non_af_only, reason, now_rfc3339)?;
        tx.commit()?;
        Ok(expired)
    }

    pub fn consume_approved_session_tool_action(
        &self,
        input: &ConsumeSessionToolApprovalInput<'_>,
    ) -> Result<bool, DbError> {
        let normalized_hash = input.action_hash.trim().to_ascii_lowercase();
        if !is_valid_hex_64(&normalized_hash) {
            return Ok(false);
        }
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(existing) = select_by_id(&tx, input.approval_id.trim())? else {
            return Ok(false);
        };
        if !ct_eq_hex_64(&existing.action_hash, &normalized_hash)
            || validate_plan_tool(&existing.tool_name, None, &existing.tool_input).is_err()
        {
            return Ok(false);
        }
        let changed = tx.execute(
            "UPDATE session_tool_approvals \
             SET status = ?1, consumed_at = ?2 \
             WHERE approval_id = ?3 AND session_id = ?4 AND turn_id = ?5 \
               AND provider = ?6 AND request_id = ?7 AND action_hash = ?8 \
               AND status = ?9 AND decision = ?10 AND consumed_at IS NULL \
               AND expires_at > ?11",
            params![
                TOOL_APPROVAL_STATUS_CONSUMED,
                input.now_rfc3339,
                input.approval_id.trim(),
                input.session_id.trim(),
                input.turn_id.trim(),
                input.provider.trim(),
                input.request_id.trim(),
                normalized_hash,
                TOOL_APPROVAL_STATUS_APPROVED,
                TOOL_APPROVAL_DECISION_APPROVE,
                input.now_rfc3339,
            ],
        )?;
        tx.commit()?;
        Ok(changed == 1)
    }
}
