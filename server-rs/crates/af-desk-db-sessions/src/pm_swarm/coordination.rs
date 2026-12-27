use af_protocol::pm_delegation::{
    PmCancelScope, PmDelegationReason, PmExecutionMode, PmObservability,
};
use serde::{Deserialize, Serialize};

str_enum!("snake_case" PmCoordinator {
    Native => "native",
    Desk => "desk",
    Denied => "denied",
});

str_enum!("snake_case" PmCoordinationStatus {
    Claimed => "claimed",
    Dispatched => "dispatched",
    CancelRequested => "cancel_requested",
    Completed => "completed",
    Aborted => "aborted",
    Unknown => "unknown",
    Denied => "denied",
});

#[cfg(any(test, feature = "test-support"))]
impl PmCoordinationStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Aborted | Self::Unknown | Self::Denied
        )
    }
}

str_enum!("snake_case" PmCoordinationSettleOutcome {
    Completed => "completed",
    Aborted => "aborted",
    Unknown => "unknown",
});

#[cfg(any(test, feature = "test-support"))]
impl PmCoordinationSettleOutcome {
    pub const fn into_status(self) -> PmCoordinationStatus {
        match self {
            Self::Completed => PmCoordinationStatus::Completed,
            Self::Aborted => PmCoordinationStatus::Aborted,
            Self::Unknown => PmCoordinationStatus::Unknown,
        }
    }

    pub const fn default_detail(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Aborted => "aborted",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmCoordinationClaim {
    pub project_id: String,
    pub user_turn_id: String,
    pub pm_session_id: String,
    pub execution_generation: i64,
    pub coordinator: PmCoordinator,
    pub status: PmCoordinationStatus,
    pub execution_mode: PmExecutionMode,
    pub decision_reason: PmDelegationReason,
    pub observability: PmObservability,
    pub cancel_scope: PmCancelScope,
    pub binding_digest: String,
    pub authorized_estop_epoch: i64,
    pub max_children: u8,
    pub active_children: u8,
    pub dispatched_count: i64,
    pub last_request_id: Option<String>,
    pub last_outcome: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub dispatched_at: Option<String>,
    pub settled_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimPmCoordinationInput {
    pub project_id: String,
    pub user_turn_id: String,
    pub pm_session_id: String,
    pub execution_generation: i64,
    pub execution_mode: PmExecutionMode,
    pub reason: PmDelegationReason,
    pub observability: PmObservability,
    pub cancel_scope: PmCancelScope,
    pub binding_digest: String,
    pub authorized_estop_epoch: i64,
    pub max_children: u8,
    pub host_harness_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PmCoordinationClaimOutcome {
    Claimed(PmCoordinationClaim),
    AlreadyClaimed(PmCoordinationClaim),
}

impl PmCoordinationClaimOutcome {
    pub fn claim(&self) -> &PmCoordinationClaim {
        match self {
            Self::Claimed(claim) | Self::AlreadyClaimed(claim) => claim,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchPmCoordinationInput {
    pub project_id: String,
    pub user_turn_id: String,
    pub pm_session_id: String,
    pub execution_generation: i64,
    pub binding_digest: String,
    pub expected_estop_epoch: i64,
    pub request_id: String,
    pub requested_children: u8,
    pub host_harness_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlePmCoordinationInput {
    pub project_id: String,
    pub user_turn_id: String,
    pub pm_session_id: String,
    pub execution_generation: i64,
    pub binding_digest: String,
    pub outcome: PmCoordinationSettleOutcome,
    pub remaining_children: u8,
    pub detail: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
mod ops {
    use af_desk_db_core::{DbError, estop_epoch_on_conn, is_estop_on_conn, now_iso};
    use af_protocol::pm_delegation::{
        PM_INITIAL_MAX_CHILDREN, PmCancelScope, PmDelegationReason, PmExecutionMode,
        PmObservability,
    };
    use rusqlite::{Connection, OptionalExtension, Row, params};

    use super::{
        ClaimPmCoordinationInput, DispatchPmCoordinationInput, PmCoordinationClaim,
        PmCoordinationClaimOutcome, PmCoordinationSettleOutcome, PmCoordinationStatus,
        PmCoordinator, SettlePmCoordinationInput,
    };
    use crate::SessionsDb;
    use crate::pm_swarm::{Committed, bad_column, conflict, finish, parse_column};

    const MAX_COORD_ID_BYTES: usize = 128;
    const MAX_COORD_DETAIL_BYTES: usize = 128;
    const BINDING_DIGEST_HEX_LEN: usize = 64;

    const CLAIM_COLUMNS: &str = "project_id, user_turn_id, pm_session_id, execution_generation, \
        coordinator, status, execution_mode, decision_reason, observability, cancel_scope, \
        binding_digest, authorized_estop_epoch, max_children, active_children, dispatched_count, \
        last_request_id, last_outcome, created_at, updated_at, dispatched_at, settled_at";

    fn invalid(code: &'static str, message: &str) -> DbError {
        DbError::InvalidInput {
            code,
            message: message.to_string(),
        }
    }

    fn forbidden(code: &'static str, message: &str) -> DbError {
        DbError::Forbidden {
            code,
            message: message.to_string(),
        }
    }

    fn parse_execution_mode(raw: &str) -> Option<PmExecutionMode> {
        match raw {
            "direct_only" => Some(PmExecutionMode::DirectOnly),
            "native_exclusive" => Some(PmExecutionMode::NativeExclusive),
            "host_exclusive" => Some(PmExecutionMode::HostExclusive),
            "denied" => Some(PmExecutionMode::Denied),
            _ => None,
        }
    }

    fn parse_delegation_reason(raw: &str) -> Option<PmDelegationReason> {
        match raw {
            "native_verified" => Some(PmDelegationReason::NativeVerified),
            "host_harness_verified" => Some(PmDelegationReason::HostHarnessVerified),
            "unknown_capability" => Some(PmDelegationReason::UnknownCapability),
            "binding_changed" => Some(PmDelegationReason::BindingChanged),
            "native_uncontrolled" => Some(PmDelegationReason::NativeUncontrolled),
            "budget_unavailable" => Some(PmDelegationReason::BudgetUnavailable),
            "policy_denied" => Some(PmDelegationReason::PolicyDenied),
            "host_harness_disabled" => Some(PmDelegationReason::HostHarnessDisabled),
            "explicit_direct_only" => Some(PmDelegationReason::ExplicitDirectOnly),
            "unknown" => Some(PmDelegationReason::Unknown),
            _ => None,
        }
    }

    fn parse_observability(raw: &str) -> Option<PmObservability> {
        match raw {
            "observable" => Some(PmObservability::Observable),
            "unobservable" => Some(PmObservability::Unobservable),
            "unknown" => Some(PmObservability::Unknown),
            _ => None,
        }
    }

    fn parse_cancel_scope(raw: &str) -> Option<PmCancelScope> {
        match raw {
            "individual_and_turn" => Some(PmCancelScope::IndividualAndTurn),
            "turn_only" => Some(PmCancelScope::TurnOnly),
            "none" => Some(PmCancelScope::None),
            "unknown" => Some(PmCancelScope::Unknown),
            _ => None,
        }
    }

    fn parse_u8_col(row: &Row<'_>, idx: usize) -> rusqlite::Result<u8> {
        let raw: i64 = row.get(idx)?;
        u8::try_from(raw).map_err(|_| bad_column(idx, &raw.to_string()))
    }

    fn row_to_claim(row: &Row<'_>) -> rusqlite::Result<PmCoordinationClaim> {
        Ok(PmCoordinationClaim {
            project_id: row.get(0)?,
            user_turn_id: row.get(1)?,
            pm_session_id: row.get(2)?,
            execution_generation: row.get(3)?,
            coordinator: parse_column(row, 4, PmCoordinator::parse)?,
            status: parse_column(row, 5, PmCoordinationStatus::parse)?,
            execution_mode: parse_column(row, 6, parse_execution_mode)?,
            decision_reason: parse_column(row, 7, parse_delegation_reason)?,
            observability: parse_column(row, 8, parse_observability)?,
            cancel_scope: parse_column(row, 9, parse_cancel_scope)?,
            binding_digest: row.get(10)?,
            authorized_estop_epoch: row.get(11)?,
            max_children: parse_u8_col(row, 12)?,
            active_children: parse_u8_col(row, 13)?,
            dispatched_count: row.get(14)?,
            last_request_id: row.get(15)?,
            last_outcome: row.get(16)?,
            created_at: row.get(17)?,
            updated_at: row.get(18)?,
            dispatched_at: row.get(19)?,
            settled_at: row.get(20)?,
        })
    }

    fn validate_opaque_id(value: &str, code: &'static str) -> Result<(), DbError> {
        let trimmed = value.trim();
        if trimmed.is_empty()
            || trimmed != value
            || value.contains('\0')
            || value.len() > MAX_COORD_ID_BYTES
        {
            return Err(invalid(
                code,
                "identifier must be non-empty, trimmed, NUL-free, and within byte limit",
            ));
        }
        Ok(())
    }

    fn validate_binding_digest(digest: &str) -> Result<(), DbError> {
        if digest.len() != BINDING_DIGEST_HEX_LEN
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid(
                "invalid_binding_digest",
                "binding digest must be a 64-character lowercase hex SHA-256",
            ));
        }
        Ok(())
    }

    fn validate_detail(detail: Option<&str>) -> Result<Option<&str>, DbError> {
        let Some(raw) = detail else {
            return Ok(None);
        };
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed != raw
            || raw.contains('\0')
            || raw.len() > MAX_COORD_DETAIL_BYTES
        {
            return Err(invalid(
                "invalid_coordination_detail",
                "detail must be non-empty, trimmed, NUL-free, and within byte limit",
            ));
        }
        Ok(Some(raw))
    }

    fn validate_generation_and_epoch(generation: i64, epoch: i64) -> Result<(), DbError> {
        if generation < 1 {
            return Err(invalid(
                "invalid_execution_generation",
                "execution generation must be at least 1",
            ));
        }
        if epoch < 0 {
            return Err(invalid(
                "invalid_estop_epoch",
                "authorized estop epoch must be non-negative",
            ));
        }
        Ok(())
    }

    fn coordinator_for_claim(input: &ClaimPmCoordinationInput) -> Result<PmCoordinator, DbError> {
        if input.max_children > PM_INITIAL_MAX_CHILDREN {
            return Err(invalid(
                "invalid_child_count",
                "max_children exceeds PM_INITIAL_MAX_CHILDREN",
            ));
        }
        if input.host_harness_disabled && input.execution_mode == PmExecutionMode::HostExclusive {
            return Err(forbidden(
                "host_harness_disabled",
                "host delegation harness is disabled",
            ));
        }
        match input.execution_mode {
            PmExecutionMode::NativeExclusive | PmExecutionMode::HostExclusive => {
                if input.observability == PmObservability::Unobservable {
                    return Err(invalid(
                        "unobservable_when_spawn_enabled",
                        "spawn-enabled coordination requires observability",
                    ));
                }
                if input.cancel_scope == PmCancelScope::None {
                    return Err(invalid(
                        "cancel_scope_none_when_spawn_enabled",
                        "spawn-enabled coordination requires a cancel scope",
                    ));
                }
                if input.max_children == 0 {
                    return Err(invalid(
                        "invalid_child_count",
                        "spawn-enabled coordination requires max_children >= 1",
                    ));
                }
                if input.execution_mode == PmExecutionMode::NativeExclusive {
                    Ok(PmCoordinator::Native)
                } else {
                    Ok(PmCoordinator::Desk)
                }
            }
            PmExecutionMode::DirectOnly | PmExecutionMode::Denied => {
                if input.max_children != 0 {
                    return Err(invalid(
                        "invalid_child_count",
                        "direct_only and denied claims must have max_children == 0",
                    ));
                }
                Ok(PmCoordinator::Denied)
            }
        }
    }

    fn load_claim_on_conn(
        conn: &Connection,
        project_id: &str,
        user_turn_id: &str,
    ) -> Result<Option<PmCoordinationClaim>, DbError> {
        conn.query_row(
            &format!(
                "SELECT {CLAIM_COLUMNS} FROM pm_coordination_claims \
                 WHERE project_id = ?1 AND user_turn_id = ?2"
            ),
            params![project_id, user_turn_id],
            row_to_claim,
        )
        .optional()
        .map_err(DbError::from)
    }

    fn require_claim_on_conn(
        conn: &Connection,
        project_id: &str,
        user_turn_id: &str,
    ) -> Result<PmCoordinationClaim, DbError> {
        load_claim_on_conn(conn, project_id, user_turn_id)?.ok_or_else(|| {
            conflict(
                "coordination_claim_not_found",
                "PM coordination claim not found",
            )
        })
    }

    fn check_existing_claim_matches(
        existing: &PmCoordinationClaim,
        input: &ClaimPmCoordinationInput,
        coordinator: PmCoordinator,
    ) -> Result<PmCoordinationClaimOutcome, DbError> {
        let matches = existing.coordinator == coordinator
            && existing.pm_session_id == input.pm_session_id
            && existing.execution_generation == input.execution_generation
            && existing.binding_digest == input.binding_digest
            && existing.authorized_estop_epoch == input.authorized_estop_epoch
            && existing.execution_mode == input.execution_mode
            && existing.observability == input.observability
            && existing.cancel_scope == input.cancel_scope
            && existing.max_children == input.max_children;
        if matches {
            Ok(PmCoordinationClaimOutcome::AlreadyClaimed(existing.clone()))
        } else {
            Err(conflict(
                "coordinator_already_claimed",
                "coordination slot for this user turn is already bound",
            ))
        }
    }

    fn claim_on_conn(
        conn: &Connection,
        input: &ClaimPmCoordinationInput,
        coordinator: PmCoordinator,
    ) -> Result<PmCoordinationClaimOutcome, DbError> {
        if let Some(existing) = load_claim_on_conn(conn, &input.project_id, &input.user_turn_id)? {
            return check_existing_claim_matches(&existing, input, coordinator);
        }
        if coordinator != PmCoordinator::Denied {
            if is_estop_on_conn(conn)? {
                return Err(forbidden("estop_active", "Nara emergency stop is active"));
            }
            if estop_epoch_on_conn(conn)? != input.authorized_estop_epoch {
                return Err(conflict(
                    "estop_epoch_changed",
                    "emergency stop epoch changed since authorization",
                ));
            }
        }
        let now = now_iso();
        let (status, settled_at, last_outcome) = if coordinator == PmCoordinator::Denied {
            (
                PmCoordinationStatus::Denied,
                Some(now.as_str()),
                Some(input.reason.as_str()),
            )
        } else {
            (PmCoordinationStatus::Claimed, None, None)
        };
        let inserted = conn.execute(
            "INSERT INTO pm_coordination_claims ( \
                project_id, user_turn_id, pm_session_id, execution_generation, \
                coordinator, status, execution_mode, decision_reason, observability, \
                cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                active_children, dispatched_count, last_request_id, last_outcome, \
                created_at, updated_at, dispatched_at, settled_at \
             ) VALUES ( \
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, \
                0, 0, NULL, ?14, ?15, ?15, NULL, ?16 \
             ) ON CONFLICT(project_id, user_turn_id) DO NOTHING",
            params![
                input.project_id,
                input.user_turn_id,
                input.pm_session_id,
                input.execution_generation,
                coordinator.as_str(),
                status.as_str(),
                input.execution_mode.as_str(),
                input.reason.as_str(),
                input.observability.as_str(),
                input.cancel_scope.as_str(),
                input.binding_digest,
                input.authorized_estop_epoch,
                i64::from(input.max_children),
                last_outcome,
                now,
                settled_at,
            ],
        )?;
        let stored = require_claim_on_conn(conn, &input.project_id, &input.user_turn_id)?;
        if inserted == 0 {
            return check_existing_claim_matches(&stored, input, coordinator);
        }
        Ok(PmCoordinationClaimOutcome::Claimed(stored))
    }

    fn abort_claimed_on_conn(
        conn: &Connection,
        claim: &PmCoordinationClaim,
        outcome: &str,
    ) -> Result<(), DbError> {
        let now = now_iso();
        conn.execute(
            "UPDATE pm_coordination_claims \
             SET status = 'aborted', active_children = 0, last_outcome = ?3, \
                 updated_at = ?4, settled_at = ?4 \
             WHERE project_id = ?1 AND user_turn_id = ?2 AND status = 'claimed'",
            params![claim.project_id, claim.user_turn_id, outcome, now],
        )?;
        Ok(())
    }

    fn dispatch_on_conn(
        conn: &Connection,
        input: &DispatchPmCoordinationInput,
    ) -> Result<Committed<PmCoordinationClaim>, DbError> {
        let claim = require_claim_on_conn(conn, &input.project_id, &input.user_turn_id)?;
        if claim.pm_session_id != input.pm_session_id
            || claim.execution_generation != input.execution_generation
            || claim.binding_digest != input.binding_digest
            || claim.authorized_estop_epoch != input.expected_estop_epoch
        {
            return Err(conflict(
                "coordination_binding_mismatch",
                "dispatch binding does not match claimed coordination slot",
            ));
        }
        if claim.status == PmCoordinationStatus::Dispatched {
            return Err(conflict(
                "coordination_already_dispatched",
                "coordination request was already dispatched for this user turn",
            ));
        }
        if claim.status != PmCoordinationStatus::Claimed
            || claim.coordinator == PmCoordinator::Denied
        {
            return Err(conflict(
                "coordination_not_dispatchable",
                "coordination claim is no longer dispatchable",
            ));
        }
        if input.host_harness_disabled && claim.coordinator == PmCoordinator::Desk {
            abort_claimed_on_conn(conn, &claim, "host_harness_disabled")?;
            return Ok(Committed::Refused(forbidden(
                "host_harness_disabled",
                "host delegation harness is disabled",
            )));
        }
        if is_estop_on_conn(conn)? {
            abort_claimed_on_conn(conn, &claim, "estop_active")?;
            return Ok(Committed::Refused(forbidden(
                "estop_active",
                "Nara emergency stop is active",
            )));
        }
        if estop_epoch_on_conn(conn)? != claim.authorized_estop_epoch {
            abort_claimed_on_conn(conn, &claim, "estop_epoch_changed")?;
            return Ok(Committed::Refused(conflict(
                "estop_epoch_changed",
                "emergency stop epoch changed since coordination claim",
            )));
        }
        if input.requested_children == 0 || input.requested_children > claim.max_children {
            return Err(invalid(
                "invalid_child_count",
                "requested_children must be within 1..=max_children",
            ));
        }
        let request_taken: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM pm_coordination_claims WHERE last_request_id = ?1 LIMIT 1",
                [&input.request_id],
                |r| r.get(0),
            )
            .optional()?;
        if request_taken.is_some() {
            return Err(conflict(
                "request_id_reused",
                "request_id was already used by another coordination claim",
            ));
        }
        let now = now_iso();
        let changed = conn.execute(
            "UPDATE pm_coordination_claims \
             SET status = 'dispatched', active_children = ?3, dispatched_count = 1, \
                 last_request_id = ?4, updated_at = ?5, dispatched_at = ?5 \
             WHERE project_id = ?1 AND user_turn_id = ?2 AND status = 'claimed' \
               AND dispatched_count = 0 AND pm_session_id = ?6 AND execution_generation = ?7 \
               AND binding_digest = ?8 AND authorized_estop_epoch = ?9",
            params![
                input.project_id,
                input.user_turn_id,
                i64::from(input.requested_children),
                input.request_id,
                now,
                input.pm_session_id,
                input.execution_generation,
                input.binding_digest,
                input.expected_estop_epoch,
            ],
        )?;
        if changed != 1 {
            return Err(conflict(
                "coordination_already_dispatched",
                "coordination request was already dispatched for this user turn",
            ));
        }
        Ok(Committed::Done(require_claim_on_conn(
            conn,
            &input.project_id,
            &input.user_turn_id,
        )?))
    }

    fn request_cancel_on_conn(
        conn: &Connection,
        project_id: &str,
        user_turn_id: &str,
        pm_session_id: &str,
        execution_generation: i64,
    ) -> Result<PmCoordinationClaim, DbError> {
        let claim = require_claim_on_conn(conn, project_id, user_turn_id)?;
        if claim.pm_session_id != pm_session_id
            || claim.execution_generation != execution_generation
        {
            return Err(conflict(
                "coordination_binding_mismatch",
                "cancel request does not match claimed session or generation",
            ));
        }
        let now = now_iso();
        match claim.status {
            PmCoordinationStatus::Claimed => {
                conn.execute(
                    "UPDATE pm_coordination_claims \
                     SET status = 'aborted', active_children = 0, last_outcome = 'cancelled', \
                         updated_at = ?3, settled_at = ?3 \
                     WHERE project_id = ?1 AND user_turn_id = ?2 AND status = 'claimed'",
                    params![project_id, user_turn_id, now],
                )?;
            }
            PmCoordinationStatus::Dispatched => {
                conn.execute(
                    "UPDATE pm_coordination_claims \
                     SET status = 'cancel_requested', last_outcome = 'cancel_requested', \
                         updated_at = ?3 \
                     WHERE project_id = ?1 AND user_turn_id = ?2 AND status = 'dispatched'",
                    params![project_id, user_turn_id, now],
                )?;
            }
            PmCoordinationStatus::CancelRequested
            | PmCoordinationStatus::Completed
            | PmCoordinationStatus::Aborted
            | PmCoordinationStatus::Unknown
            | PmCoordinationStatus::Denied => return Ok(claim),
        }
        require_claim_on_conn(conn, project_id, user_turn_id)
    }

    fn settle_on_conn(
        conn: &Connection,
        input: &SettlePmCoordinationInput,
        detail: Option<&str>,
    ) -> Result<PmCoordinationClaim, DbError> {
        let claim = require_claim_on_conn(conn, &input.project_id, &input.user_turn_id)?;
        if claim.pm_session_id != input.pm_session_id
            || claim.execution_generation != input.execution_generation
            || claim.binding_digest != input.binding_digest
        {
            return Err(conflict(
                "coordination_binding_mismatch",
                "settle request does not match claimed binding or generation",
            ));
        }
        if input.remaining_children > claim.max_children {
            return Err(invalid(
                "invalid_child_count",
                "remaining_children exceeds claimed max_children",
            ));
        }
        let target_status = input.outcome.into_status();
        if claim.status == target_status {
            if input.remaining_children != claim.active_children {
                return Err(conflict(
                    "children_count_mismatch",
                    "remaining_children does not match settled active_children",
                ));
            }
            return Ok(claim);
        }
        if claim.status.is_terminal() {
            return Err(conflict(
                "coordination_already_settled",
                "coordination claim is already in a different terminal state",
            ));
        }
        match input.outcome {
            PmCoordinationSettleOutcome::Completed => {
                if claim.status != PmCoordinationStatus::Dispatched {
                    return Err(conflict(
                        "coordination_cannot_complete",
                        "only an active dispatched claim may settle as completed",
                    ));
                }
                if input.remaining_children != 0 {
                    return Err(conflict(
                        "children_still_active",
                        "cannot settle as completed with remaining active children",
                    ));
                }
                if is_estop_on_conn(conn)?
                    || estop_epoch_on_conn(conn)? != claim.authorized_estop_epoch
                {
                    return Err(conflict(
                        "estop_epoch_changed",
                        "cannot accept completion after emergency stop or epoch change",
                    ));
                }
            }
            PmCoordinationSettleOutcome::Aborted => {
                if input.remaining_children != 0 {
                    return Err(conflict(
                        "children_still_active",
                        "cannot settle as aborted before all children are reaped",
                    ));
                }
            }
            PmCoordinationSettleOutcome::Unknown => {
                if claim.status == PmCoordinationStatus::Claimed {
                    return Err(conflict(
                        "coordination_not_dispatched",
                        "undispatched claim should abort instead of becoming unknown",
                    ));
                }
            }
        }
        let now = now_iso();
        let outcome_label = detail.unwrap_or(input.outcome.default_detail());
        conn.execute(
            "UPDATE pm_coordination_claims \
             SET status = ?3, active_children = ?4, last_outcome = ?5, \
                 updated_at = ?6, settled_at = ?6 \
             WHERE project_id = ?1 AND user_turn_id = ?2 AND status = ?7 \
               AND execution_generation = ?8 AND binding_digest = ?9",
            params![
                input.project_id,
                input.user_turn_id,
                target_status.as_str(),
                i64::from(input.remaining_children),
                outcome_label,
                now,
                claim.status.as_str(),
                input.execution_generation,
                input.binding_digest,
            ],
        )?;
        require_claim_on_conn(conn, &input.project_id, &input.user_turn_id)
    }

    fn recover_on_conn(conn: &Connection) -> Result<Vec<PmCoordinationClaim>, DbError> {
        let mut stmt = conn.prepare(
            "SELECT project_id, user_turn_id, status FROM pm_coordination_claims \
             WHERE status IN ('claimed', 'dispatched', 'cancel_requested') \
             ORDER BY project_id ASC, user_turn_id ASC",
        )?;
        let pending = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    parse_column(r, 2, PmCoordinationStatus::parse)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let now = now_iso();
        let mut out = Vec::with_capacity(pending.len());
        for (project_id, user_turn_id, status) in pending {
            let (next_status, outcome, clear_active) = match status {
                PmCoordinationStatus::Claimed => (
                    PmCoordinationStatus::Aborted,
                    "restart_before_dispatch",
                    true,
                ),
                PmCoordinationStatus::Dispatched | PmCoordinationStatus::CancelRequested => {
                    (PmCoordinationStatus::Unknown, "restart_in_flight", false)
                }
                _ => continue,
            };
            if clear_active {
                conn.execute(
                    "UPDATE pm_coordination_claims \
                     SET status = ?3, active_children = 0, last_outcome = ?4, \
                         updated_at = ?5, settled_at = ?5 \
                     WHERE project_id = ?1 AND user_turn_id = ?2 AND status = ?6",
                    params![
                        project_id,
                        user_turn_id,
                        next_status.as_str(),
                        outcome,
                        now,
                        status.as_str(),
                    ],
                )?;
            } else {
                conn.execute(
                    "UPDATE pm_coordination_claims \
                     SET status = ?3, last_outcome = ?4, updated_at = ?5, settled_at = ?5 \
                     WHERE project_id = ?1 AND user_turn_id = ?2 AND status = ?6",
                    params![
                        project_id,
                        user_turn_id,
                        next_status.as_str(),
                        outcome,
                        now,
                        status.as_str(),
                    ],
                )?;
            }
            out.push(require_claim_on_conn(conn, &project_id, &user_turn_id)?);
        }
        Ok(out)
    }

    impl SessionsDb<'_> {
        pub fn claim_pm_coordination(
            &self,
            input: ClaimPmCoordinationInput,
        ) -> Result<PmCoordinationClaimOutcome, DbError> {
            validate_opaque_id(&input.project_id, "invalid_project_id")?;
            validate_opaque_id(&input.user_turn_id, "invalid_user_turn_id")?;
            validate_opaque_id(&input.pm_session_id, "invalid_pm_session_id")?;
            validate_binding_digest(&input.binding_digest)?;
            validate_generation_and_epoch(
                input.execution_generation,
                input.authorized_estop_epoch,
            )?;
            let coordinator = coordinator_for_claim(&input)?;
            self.with_write_tx(|conn| claim_on_conn(conn, &input, coordinator))
        }

        pub fn mark_pm_coordination_dispatched(
            &self,
            input: DispatchPmCoordinationInput,
        ) -> Result<PmCoordinationClaim, DbError> {
            validate_opaque_id(&input.project_id, "invalid_project_id")?;
            validate_opaque_id(&input.user_turn_id, "invalid_user_turn_id")?;
            validate_opaque_id(&input.pm_session_id, "invalid_pm_session_id")?;
            validate_opaque_id(&input.request_id, "invalid_request_id")?;
            validate_binding_digest(&input.binding_digest)?;
            validate_generation_and_epoch(input.execution_generation, input.expected_estop_epoch)?;
            finish(self.with_write_tx(|conn| dispatch_on_conn(conn, &input)))
        }

        pub fn request_pm_coordination_cancel(
            &self,
            project_id: &str,
            user_turn_id: &str,
            pm_session_id: &str,
            execution_generation: i64,
        ) -> Result<PmCoordinationClaim, DbError> {
            validate_opaque_id(project_id, "invalid_project_id")?;
            validate_opaque_id(user_turn_id, "invalid_user_turn_id")?;
            validate_opaque_id(pm_session_id, "invalid_pm_session_id")?;
            if execution_generation < 1 {
                return Err(invalid(
                    "invalid_execution_generation",
                    "execution generation must be at least 1",
                ));
            }
            self.with_write_tx(|conn| {
                request_cancel_on_conn(
                    conn,
                    project_id,
                    user_turn_id,
                    pm_session_id,
                    execution_generation,
                )
            })
        }

        pub fn settle_pm_coordination(
            &self,
            input: SettlePmCoordinationInput,
        ) -> Result<PmCoordinationClaim, DbError> {
            validate_opaque_id(&input.project_id, "invalid_project_id")?;
            validate_opaque_id(&input.user_turn_id, "invalid_user_turn_id")?;
            validate_opaque_id(&input.pm_session_id, "invalid_pm_session_id")?;
            validate_binding_digest(&input.binding_digest)?;
            if input.execution_generation < 1 {
                return Err(invalid(
                    "invalid_execution_generation",
                    "execution generation must be at least 1",
                ));
            }
            let detail = validate_detail(input.detail.as_deref())?;
            self.with_write_tx(|conn| settle_on_conn(conn, &input, detail))
        }

        pub fn get_pm_coordination_claim(
            &self,
            project_id: &str,
            user_turn_id: &str,
        ) -> Result<Option<PmCoordinationClaim>, DbError> {
            self.with_conn(|conn| load_claim_on_conn(conn, project_id, user_turn_id))
        }

        pub fn list_pm_coordination_claims_for_session(
            &self,
            pm_session_id: &str,
        ) -> Result<Vec<PmCoordinationClaim>, DbError> {
            self.with_conn(|conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {CLAIM_COLUMNS} FROM pm_coordination_claims \
                     WHERE pm_session_id = ?1 \
                     ORDER BY created_at ASC, project_id ASC, user_turn_id ASC"
                ))?;
                let rows = stmt.query_map([pm_session_id], row_to_claim)?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
        }

        pub fn recover_pm_coordination_on_restart(
            &self,
        ) -> Result<Vec<PmCoordinationClaim>, DbError> {
            self.with_write_tx(recover_on_conn)
        }
    }
}
