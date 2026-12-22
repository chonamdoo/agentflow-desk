use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::channel_pairings::ct_eq_hex_64;
use crate::migrate::{DbError, DeskDb};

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
    })
}

const SELECT_COLUMNS: &str = "approval_id, session_id, turn_id, provider, request_id, tool_name, \
    tool_input_json, risk_level, action_hash, status, decision, decision_reason, decided_by, \
    created_at, expires_at, decided_at, consumed_at";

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

impl DeskDb {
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
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO session_tool_approvals \
                 (approval_id, session_id, turn_id, provider, request_id, tool_name, \
                  tool_input_json, risk_level, action_hash, status, created_at, expires_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
        let tool_input_json = serde_json::to_string(&canonicalize_json(input.tool_input))?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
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
        let created_estop_epoch = crate::write_bots::estop_epoch_on_conn(&tx)?;
        let session = crate::read::get_session_on_conn(&tx, session_id).ok();
        let af_bound = session.as_ref().is_some_and(|s| s.is_af_bound());
        if !af_bound && estop_active {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: "Emergency stop is active; new tool approvals are blocked".to_string(),
            });
        }
        tx.execute(
            "INSERT INTO session_tool_approvals \
             (approval_id, session_id, turn_id, provider, request_id, tool_name, \
              tool_input_json, risk_level, action_hash, status, created_at, expires_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
            ],
        )?;
        let rec = select_by_id(&tx, approval_id)?.ok_or_else(|| DbError::NotFound {
            code: "tool_approval_not_found",
            message: "Created tool approval could not be reloaded".to_string(),
        })?;
        let payload = session_tool_approval_requested_event_payload(&rec);
        crate::write::append_event_on_conn(
            &tx,
            Some(session_id),
            "session.tool_approval.requested",
            &payload,
        )?;
        if let Some(session) = &session {
            crate::automation_events::emit_session_automation_event(
                &tx,
                session,
                crate::automation_events::SESSION_NEEDS_INPUT,
                Some(turn_id),
            )?;
        }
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
        self.with_conn(|conn| {
            expire_stale_pending_rows(conn, now_rfc3339)?;
            let status_filter = status
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
            let session_filter = session_id.map(str::trim).filter(|s| !s.is_empty());
            let mut rows = Vec::new();
            match (session_filter, status_filter) {
                (Some(sid), Some(st)) => {
                    let sql = format!(
                        "SELECT {SELECT_COLUMNS} FROM session_tool_approvals \
                         WHERE session_id = ?1 AND status = ?2 \
                         ORDER BY created_at DESC LIMIT 200"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let iter = stmt.query_map(params![sid, st], map_row)?;
                    for item in iter {
                        rows.push(item?);
                    }
                }
                (Some(sid), None) => {
                    let sql = format!(
                        "SELECT {SELECT_COLUMNS} FROM session_tool_approvals \
                         WHERE session_id = ?1 ORDER BY created_at DESC LIMIT 200"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let iter = stmt.query_map(params![sid], map_row)?;
                    for item in iter {
                        rows.push(item?);
                    }
                }
                (None, Some(st)) => {
                    let sql = format!(
                        "SELECT {SELECT_COLUMNS} FROM session_tool_approvals \
                         WHERE status = ?1 ORDER BY created_at DESC LIMIT 200"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let iter = stmt.query_map(params![st], map_row)?;
                    for item in iter {
                        rows.push(item?);
                    }
                }
                (None, None) => {
                    let sql = format!(
                        "SELECT {SELECT_COLUMNS} FROM session_tool_approvals \
                         ORDER BY created_at DESC LIMIT 200"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let iter = stmt.query_map([], map_row)?;
                    for item in iter {
                        rows.push(item?);
                    }
                }
            }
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
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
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
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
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
        tx.commit()?;
        Ok(updated)
    }

    pub fn expire_unconsumed_session_tool_approval(
        &self,
        approval_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        let approval_id = approval_id.trim();
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE session_tool_approvals \
             SET status = ?1, decision = ?2, decision_reason = ?3, \
                 decided_by = 'system:stop', decided_at = ?4 \
             WHERE approval_id = ?5 AND status IN (?6, ?7) AND consumed_at IS NULL",
            params![
                TOOL_APPROVAL_STATUS_EXPIRED,
                TOOL_APPROVAL_DECISION_DENY,
                reason.trim(),
                now_rfc3339,
                approval_id,
                TOOL_APPROVAL_STATUS_PENDING,
                TOOL_APPROVAL_STATUS_APPROVED,
            ],
        )?;
        let updated = if changed == 1 {
            select_by_id(&tx, approval_id)?
        } else {
            None
        };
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
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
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
                ids.push(item?);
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
                expired.push(rec);
            }
        }
        tx.commit()?;
        Ok(expired)
    }
}

fn session_tool_approval_requested_event_payload(rec: &SessionToolApprovalRecord) -> Value {
    json!({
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
    })
}

pub(crate) fn session_tool_approval_resolved_event_payload(
    rec: &SessionToolApprovalRecord,
) -> Value {
    json!({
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
    })
}

pub(crate) fn expire_pending_session_tool_approvals_on_conn(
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
            && let Ok(sess) = crate::read::get_session_on_conn(conn, &sid)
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

impl DeskDb {
    pub fn expire_pending_session_tool_approvals(
        &self,
        non_af_only: bool,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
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
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(existing) = select_by_id(&tx, input.approval_id.trim())? else {
            return Ok(false);
        };
        if !ct_eq_hex_64(&existing.action_hash, &normalized_hash) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open memory db")
    }

    #[test]
    fn action_hash_is_canonical_across_json_key_order_and_sensitive_to_tampering() {
        let a = compute_tool_action_hash(
            "s1",
            "t1",
            "claude",
            "req-1",
            "Edit",
            &json!({"path": "a.rs", "content": "hi", "nested": {"b": 2, "a": 1}}),
        );
        let b = compute_tool_action_hash(
            "s1",
            "t1",
            "claude",
            "req-1",
            "Edit",
            &json!({"nested": {"a": 1, "b": 2}, "content": "hi", "path": "a.rs"}),
        );
        let tampered = compute_tool_action_hash(
            "s1",
            "t1",
            "claude",
            "req-1",
            "Edit",
            &json!({"path": "b.rs", "content": "hi", "nested": {"a": 1, "b": 2}}),
        );
        assert_eq!(a.len(), 64);
        assert_eq!(a, b);
        assert_ne!(a, tampered);
    }

    #[test]
    fn single_use_cas_blocks_tamper_replay_and_expiry() {
        let db = test_db();
        let input = json!({"file_path": "/ws/src/main.rs"});
        let hash = compute_tool_action_hash("s1", "t1", "claude", "req-1", "Edit", &input);
        let created = db
            .create_session_tool_approval(&CreateSessionToolApprovalInput {
                approval_id: "appr-1",
                session_id: "s1",
                turn_id: "t1",
                provider: "claude",
                request_id: "req-1",
                tool_name: "Edit",
                tool_input: &input,
                risk_level: ToolApprovalRiskLevel::Medium,
                action_hash: &hash,
                created_at: "2026-12-07T10:00:00Z",
                expires_at: "2026-12-07T10:02:00Z",
            })
            .expect("create");
        assert_eq!(created.status, TOOL_APPROVAL_STATUS_PENDING);
        assert!(created.mobile_approvable);

        let wrong_hash = "0".repeat(64);
        assert!(matches!(
            db.decide_session_tool_approval(&DecideSessionToolApprovalInput {
                approval_id: "appr-1",
                expected_session_id: Some("s1"),
                action_hash: &wrong_hash,
                decision: TOOL_APPROVAL_DECISION_APPROVE,
                decision_reason: None,
                decided_by: "desktop_owner:local-human",
                now_rfc3339: "2026-12-07T10:00:30Z",
            }),
            Err(DbError::Conflict {
                code: "approval_action_hash_mismatch",
                ..
            })
        ));

        let approved = db
            .decide_session_tool_approval(&DecideSessionToolApprovalInput {
                approval_id: "appr-1",
                expected_session_id: Some("s1"),
                action_hash: &hash,
                decision: TOOL_APPROVAL_DECISION_APPROVE,
                decision_reason: Some("looks safe"),
                decided_by: "mobile:standard",
                now_rfc3339: "2026-12-07T10:00:31Z",
            })
            .expect("approve");
        assert_eq!(approved.status, TOOL_APPROVAL_STATUS_APPROVED);

        assert!(matches!(
            db.decide_session_tool_approval(&DecideSessionToolApprovalInput {
                approval_id: "appr-1",
                expected_session_id: Some("s1"),
                action_hash: &hash,
                decision: TOOL_APPROVAL_DECISION_DENY,
                decision_reason: None,
                decided_by: "desktop_owner:local-human",
                now_rfc3339: "2026-12-07T10:00:32Z",
            }),
            Err(DbError::Conflict {
                code: "approval_already_decided",
                ..
            })
        ));

        let mismatched_consume = db
            .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
                approval_id: "appr-1",
                session_id: "s1",
                turn_id: "t1",
                provider: "claude",
                request_id: "req-2",
                action_hash: &hash,
                now_rfc3339: "2026-12-07T10:00:33Z",
            })
            .expect("consume mismatch");
        assert!(!mismatched_consume);

        let first_consume = db
            .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
                approval_id: "appr-1",
                session_id: "s1",
                turn_id: "t1",
                provider: "claude",
                request_id: "req-1",
                action_hash: &hash,
                now_rfc3339: "2026-12-07T10:00:34Z",
            })
            .expect("first consume");
        assert!(first_consume);

        let replay_consume = db
            .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
                approval_id: "appr-1",
                session_id: "s1",
                turn_id: "t1",
                provider: "claude",
                request_id: "req-1",
                action_hash: &hash,
                now_rfc3339: "2026-12-07T10:00:35Z",
            })
            .expect("replay consume");
        assert!(!replay_consume);

        let hash2 = compute_tool_action_hash("s1", "t1", "agy", "req-2", "Bash", &json!({}));
        db.create_session_tool_approval(&CreateSessionToolApprovalInput {
            approval_id: "appr-2",
            session_id: "s1",
            turn_id: "t1",
            provider: "agy",
            request_id: "req-2",
            tool_name: "Bash",
            tool_input: &json!({}),
            risk_level: ToolApprovalRiskLevel::High,
            action_hash: &hash2,
            created_at: "2026-12-07T10:00:00Z",
            expires_at: "2026-12-07T10:01:00Z",
        })
        .expect("create 2");
        assert!(matches!(
            db.decide_session_tool_approval(&DecideSessionToolApprovalInput {
                approval_id: "appr-2",
                expected_session_id: Some("s1"),
                action_hash: &hash2,
                decision: TOOL_APPROVAL_DECISION_APPROVE,
                decision_reason: None,
                decided_by: "desktop_owner:local-human",
                now_rfc3339: "2026-12-07T10:01:05Z",
            }),
            Err(DbError::Conflict {
                code: "approval_expired",
                ..
            })
        ));
    }

    #[test]
    fn create_unless_estopped_blocks_non_af_and_allows_af_bound_atomically() {
        let db = test_db();
        let (non_af_sess, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "claude",
                    "title": "Desk Session",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create non-af session");
        let (af_sess, _) = db
            .create_session(
                &json!({
                    "role": "worker",
                    "provider": "claude",
                    "title": "AF Session",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create af session");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET af_run = 'run-af-1' WHERE id = ?1",
                params![af_sess.id],
            )?;
            Ok(())
        })
        .expect("mark af session");

        db.set_estop_with_expired_approvals(true)
            .expect("enable estop");
        let epoch = db.get_estop_epoch().expect("estop epoch");

        let non_af_hash = compute_tool_action_hash(
            &non_af_sess.id,
            "t1",
            "claude",
            "req-e1",
            "Bash",
            &json!({}),
        );
        let blocked =
            db.create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
                approval_id: "appr-blocked",
                session_id: &non_af_sess.id,
                turn_id: "t1",
                provider: "claude",
                request_id: "req-e1",
                tool_name: "Bash",
                tool_input: &json!({}),
                risk_level: ToolApprovalRiskLevel::High,
                action_hash: &non_af_hash,
                created_at: "2026-12-07T10:00:00Z",
                expires_at: "2026-12-07T10:05:00Z",
            });
        assert!(matches!(
            blocked,
            Err(DbError::Forbidden {
                code: "estop_active",
                ..
            })
        ));
        assert!(
            db.list_session_tool_approvals(
                Some(&non_af_sess.id),
                Some("pending"),
                "2026-12-07T10:00:01Z"
            )
            .expect("list non-af")
            .is_empty()
        );

        let af_hash =
            compute_tool_action_hash(&af_sess.id, "t1", "claude", "req-e2", "Bash", &json!({}));
        let (rec, rec_epoch) = db
            .create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
                approval_id: "appr-af-ok",
                session_id: &af_sess.id,
                turn_id: "t1",
                provider: "claude",
                request_id: "req-e2",
                tool_name: "Bash",
                tool_input: &json!({}),
                risk_level: ToolApprovalRiskLevel::High,
                action_hash: &af_hash,
                created_at: "2026-12-07T10:00:00Z",
                expires_at: "2026-12-07T10:05:00Z",
            })
            .expect("af-bound session allowed under estop");
        assert_eq!(rec.approval_id, "appr-af-ok");
        assert_eq!(rec.status, TOOL_APPROVAL_STATUS_PENDING);
        assert_eq!(rec_epoch, epoch);
    }
}
