use std::collections::{BTreeMap, BTreeSet};

use af_protocol::swarm_scalars::{
    APPROVED, UNAPPROVED, WITHDRAWN, can_dispatch_slice, classify_slice_approval,
    slice_edge_allowed,
};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::SessionsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::models::ProjectRecord;
use af_desk_db_core::now_iso;
use af_desk_db_core::{PROJECT_SELECT, row_to_project};
use af_desk_db_core::{estop_epoch_on_conn, is_estop_on_conn};

macro_rules! str_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        str_enum!("camelCase" $name { $($variant => $text),+ });
    };
    ($case:tt $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = $case)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub fn parse(raw: &str) -> Option<Self> {
                match raw {
                    $($text => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

pub mod coordination;
pub mod work;

str_enum!(SliceMode {
    Single => "single",
    Plan => "plan",
});

str_enum!(SliceState {
    Draft => "draft",
    Scoped => "scoped",
    Approved => "approved",
    Submitting => "submitting",
    Submitted => "submitted",
    Withdrawn => "withdrawn",
    Unknown => "unknown",
});

impl SliceState {
    fn scalar_tag(self) -> u8 {
        use af_protocol::swarm_scalars;
        match self {
            Self::Draft => swarm_scalars::SLICE_DRAFT,
            Self::Scoped => swarm_scalars::SLICE_SCOPED,
            Self::Approved => swarm_scalars::SLICE_APPROVED,
            Self::Submitting => swarm_scalars::SLICE_SUBMITTING,
            Self::Submitted => swarm_scalars::SLICE_SUBMITTED,
            Self::Withdrawn => swarm_scalars::SLICE_WITHDRAWN,
            Self::Unknown => swarm_scalars::SLICE_UNKNOWN,
        }
    }
}

str_enum!(SliceProvenance {
    User => "user",
    TransitionNotice => "transition_notice",
    Relay => "relay",
});

str_enum!(BindingStatus {
    PendingConfirmation => "pending_confirmation",
    Bound => "bound",
    Consumed => "consumed",
    Rejected => "rejected",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmSwarmSlice {
    pub slice_id: String,
    pub project_id: String,
    pub mode: SliceMode,
    pub state: SliceState,
    pub provenance: SliceProvenance,
    pub declared_owned_paths_json: String,
    pub plan_id: Option<String>,
    pub plan_sha: Option<String>,
    pub authorized_estop_epoch: i64,
    pub start_attempted: bool,
    pub request_id: String,
    pub af_run_id: Option<String>,
    pub pinned_provider: String,
    pub pinned_model: String,
    pub pinned_effort: Option<String>,
    pub model_observation_status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPmSwarmSlice {
    pub slice_id: String,
    pub project_id: String,
    pub mode: SliceMode,
    pub provenance: SliceProvenance,
    pub declared_owned_paths_json: String,
    pub plan_id: Option<String>,
    pub plan_sha: Option<String>,
    pub authorized_estop_epoch: i64,
    pub request_id: String,
    pub pinned_provider: String,
    pub pinned_model: String,
    pub pinned_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmSwarmPlan {
    pub note_id: String,
    pub project_id: String,
    pub plan_id: String,
    pub plan_sha: String,
    pub body_json: String,
    pub approved_at: Option<String>,
    pub approved_estop_epoch: Option<i64>,
    pub consumed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmSwarmNote {
    pub note_id: String,
    pub project_id: String,
    pub body_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeTargetBinding {
    pub binding_id: String,
    pub home_message_id: String,
    pub target_project_id: Option<String>,
    pub target_epoch: Option<String>,
    pub request_id: String,
    pub raw_sha256: String,
    pub status: BindingStatus,
    pub candidates: Vec<String>,
    pub turn_count: i64,
    pub wake_estop_epoch: Option<i64>,
    pub consumed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewHomeTargetBinding {
    pub home_message_id: String,
    pub request_id: String,
    pub raw_sha256: String,
    pub target: Option<(String, String)>,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsumedHomeBinding {
    pub binding: HomeTargetBinding,
    pub estop_epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HomeRelay {
    pub home_session: String,
    pub home_turn: String,
    pub project_id: String,
    pub turn_no: i64,
    pub original_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleTurnGuard {
    pub home_relay: Option<HomeRelay>,
    pub estop_epoch: i64,
    pub binding: Option<(String, String)>,
    pub pm_wake: bool,
    pub pm_wake_only_failures: bool,
}

pub enum Committed<T> {
    Done(T),
    Refused(DbError),
}

pub fn plan_slice_request_id(plan_id: &str, slice_ref: &str, attempt: u32) -> String {
    format!("{plan_id}:attempt-{attempt}:{slice_ref}")
}

pub fn slice_attempt_for_plan<'a>(plan_id: &str, request_id: &'a str) -> Option<(&'a str, u32)> {
    let tail = request_id.strip_prefix(plan_id)?.strip_prefix(':')?;
    if let Some(after_prefix) = tail.strip_prefix("attempt-")
        && let Some((num, rest)) = after_prefix.split_once(':')
        && !rest.is_empty()
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
        && let Ok(attempt) = num.parse::<u32>()
    {
        return Some((rest, attempt));
    }
    (!tail.is_empty()).then_some((tail, 0))
}

pub fn slice_ref_for_plan<'a>(plan_id: &str, request_id: &'a str) -> Option<&'a str> {
    slice_attempt_for_plan(plan_id, request_id).map(|(slice_ref, _)| slice_ref)
}

pub fn finish<T>(outcome: Result<Committed<T>, DbError>) -> Result<T, DbError> {
    match outcome? {
        Committed::Done(value) => Ok(value),
        Committed::Refused(err) => Err(err),
    }
}

fn conflict(code: &'static str, message: &str) -> DbError {
    DbError::Conflict {
        code,
        message: message.to_string(),
    }
}

fn bad_column(idx: usize, raw: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        idx,
        Type::Text,
        format!("unrecognized value '{raw}'").into(),
    )
}

fn parse_column<T>(row: &Row<'_>, idx: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let raw: String = row.get(idx)?;
    parse(&raw).ok_or_else(|| bad_column(idx, &raw))
}

const SLICE_COLUMNS: &str = "slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, af_run_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at";
const SUBMITTED_RUN_LOOKUP_CHUNK_SIZE: usize = 500;

fn list_submitted_pm_slice_runs_on_conn(
    conn: &Connection,
    project_ids: &[String],
) -> Result<BTreeMap<String, BTreeMap<String, String>>, DbError> {
    let unique: Vec<&str> = {
        let set: BTreeSet<&str> = project_ids.iter().map(String::as_str).collect();
        set.into_iter().collect()
    };
    if unique.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for chunk in unique.chunks(SUBMITTED_RUN_LOOKUP_CHUNK_SIZE) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT project_id, af_run_id, pinned_provider \
             FROM pm_swarm_slices \
             WHERE project_id IN ({placeholders}) \
               AND state = 'submitted' \
               AND af_run_id IS NOT NULL \
             ORDER BY created_at ASC, rowid ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (project_id, run_id, provider) = row?;
            out.entry(project_id).or_default().insert(run_id, provider);
        }
    }
    Ok(out)
}

fn row_to_slice(row: &Row<'_>) -> rusqlite::Result<PmSwarmSlice> {
    Ok(PmSwarmSlice {
        slice_id: row.get(0)?,
        project_id: row.get(1)?,
        mode: parse_column(row, 2, SliceMode::parse)?,
        state: parse_column(row, 3, SliceState::parse)?,
        provenance: parse_column(row, 4, SliceProvenance::parse)?,
        declared_owned_paths_json: row.get(5)?,
        plan_id: row.get(6)?,
        plan_sha: row.get(7)?,
        authorized_estop_epoch: row.get(8)?,
        start_attempted: row.get::<_, i64>(9)? != 0,
        request_id: row.get(10)?,
        af_run_id: row.get(11)?,
        pinned_provider: row.get(12)?,
        pinned_model: row.get(13)?,
        pinned_effort: row.get(14)?,
        model_observation_status: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

const PLAN_COLUMNS: &str = "note_id, project_id, plan_id, plan_sha, body_json, approved_at, approved_estop_epoch, consumed_at, created_at, updated_at";

fn row_to_plan(row: &Row<'_>) -> rusqlite::Result<PmSwarmPlan> {
    Ok(PmSwarmPlan {
        note_id: row.get(0)?,
        project_id: row.get(1)?,
        plan_id: row.get(2)?,
        plan_sha: row.get(3)?,
        body_json: row.get(4)?,
        approved_at: row.get(5)?,
        approved_estop_epoch: row.get(6)?,
        consumed_at: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

const BINDING_COLUMNS: &str = "binding_id, home_message_id, target_project_id, target_epoch, request_id, raw_sha256, status, candidates_json, turn_count, wake_estop_epoch, consumed_at, created_at, updated_at";

fn row_to_binding(row: &Row<'_>) -> rusqlite::Result<HomeTargetBinding> {
    let candidates_raw: String = row.get(7)?;
    let candidates: Vec<String> =
        serde_json::from_str(&candidates_raw).map_err(|_| bad_column(7, &candidates_raw))?;
    Ok(HomeTargetBinding {
        binding_id: row.get(0)?,
        home_message_id: row.get(1)?,
        target_project_id: row.get(2)?,
        target_epoch: row.get(3)?,
        request_id: row.get(4)?,
        raw_sha256: row.get(5)?,
        status: parse_column(row, 6, BindingStatus::parse)?,
        candidates,
        turn_count: row.get(8)?,
        wake_estop_epoch: row.get(9)?,
        consumed_at: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn project_target_epoch_on_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<Option<String>, DbError> {
    conn.query_row(
        "SELECT created_at FROM projects WHERE id = ?1 AND archived_at IS NULL LIMIT 1",
        [project_id],
        |r| r.get(0),
    )
    .optional()
    .map_err(DbError::from)
}

fn epoch_is_current(
    conn: &Connection,
    project_id: &str,
    target_epoch: &str,
) -> Result<bool, DbError> {
    Ok(project_target_epoch_on_conn(conn, project_id)?.as_deref() == Some(target_epoch))
}

fn load_binding(conn: &Connection, binding_id: &str) -> Result<Option<HomeTargetBinding>, DbError> {
    conn.query_row(
        &format!("SELECT {BINDING_COLUMNS} FROM home_target_bindings WHERE binding_id = ?1"),
        [binding_id],
        row_to_binding,
    )
    .optional()
    .map_err(DbError::from)
}

fn require_binding(conn: &Connection, binding_id: &str) -> Result<HomeTargetBinding, DbError> {
    load_binding(conn, binding_id)?
        .ok_or_else(|| conflict("binding_not_found", "Home target binding not found"))
}

fn insert_plan_on_conn(
    conn: &Connection,
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
    body_json: &str,
) -> Result<PmSwarmPlan, DbError> {
    if load_plan(conn, plan_id)?.is_some() {
        return Err(conflict("plan_already_exists", "PM plan already exists"));
    }
    let note_id = Uuid::new_v4().to_string();
    let now = now_iso();
    conn.execute(
        "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, \
         plan_sha, created_at, updated_at) VALUES (?1, ?2, 'plan', ?3, ?4, ?5, ?6, ?6)",
        params![note_id, project_id, body_json, plan_id, plan_sha, now],
    )?;
    require_plan(conn, plan_id)
}

pub struct PmRevisePlanArgs<'a> {
    pub project_id: &'a str,
    pub plan_id: &'a str,
    pub expected_plan_sha: Option<&'a str>,
    pub new_plan_sha: &'a str,
    pub body_json: &'a str,
    pub slices: Vec<NewPmSwarmSlice>,
}

pub struct PmBatchRetryArgs<'a> {
    pub project_id: &'a str,
    pub plan_id: &'a str,
    pub plan_sha: &'a str,
    pub expected_latest_by_ref: &'a [(String, String)],
    pub new_slices: Vec<NewPmSwarmSlice>,
}

fn validate_new_slice(
    input: &NewPmSwarmSlice,
    validate_provider: fn(&str) -> Result<(), DbError>,
) -> Result<(), DbError> {
    validate_provider(&input.pinned_provider)?;
    if serde_json::from_str::<serde_json::Value>(&input.declared_owned_paths_json).is_err() {
        return Err(DbError::InvalidInput {
            code: "invalid_declared_owned_paths",
            message: "declared owned paths must be valid JSON".to_string(),
        });
    }
    Ok(())
}

fn insert_slice_on_conn(
    conn: &Connection,
    input: &NewPmSwarmSlice,
) -> Result<PmSwarmSlice, DbError> {
    if load_slice(conn, &input.slice_id)?.is_some() {
        return Err(conflict("slice_already_exists", "PM slice already exists"));
    }
    let request_taken: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM pm_swarm_slices WHERE request_id = ?1",
            [&input.request_id],
            |r| r.get(0),
        )
        .optional()?;
    if request_taken.is_some() {
        return Err(conflict(
            "request_id_reused",
            "request_id already used by another slice",
        ));
    }
    let now = now_iso();
    conn.execute(
        "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, \
         declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, \
         start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, \
         created_at, updated_at) \
         VALUES (?1, ?2, ?3, 'draft', ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            input.slice_id,
            input.project_id,
            input.mode.as_str(),
            input.provenance.as_str(),
            input.declared_owned_paths_json,
            input.plan_id,
            input.plan_sha,
            input.authorized_estop_epoch,
            input.request_id,
            input.pinned_provider,
            input.pinned_model,
            input.pinned_effort,
            now
        ],
    )?;
    require_slice(conn, &input.slice_id)
}

fn transition_slice_on_conn(
    conn: &Connection,
    slice_id: &str,
    from: SliceState,
    to: SliceState,
) -> Result<PmSwarmSlice, DbError> {
    let slice = require_slice(conn, slice_id)?;
    if slice.state != from {
        return Err(conflict(
            "slice_state_changed",
            "slice is no longer in the expected state",
        ));
    }
    if to == SliceState::Withdrawn && from == SliceState::Unknown && slice.af_run_id.is_some() {
        return Err(conflict(
            "slice_has_run",
            "an unknown slice with a recorded run cannot be withdrawn",
        ));
    }
    conn.execute(
        "UPDATE pm_swarm_slices SET state = ?3, updated_at = ?4 \
         WHERE slice_id = ?1 AND state = ?2",
        params![slice_id, from.as_str(), to.as_str(), now_iso()],
    )?;
    require_slice(conn, slice_id)
}

fn load_plan(conn: &Connection, plan_id: &str) -> Result<Option<PmSwarmPlan>, DbError> {
    conn.query_row(
        &format!("SELECT {PLAN_COLUMNS} FROM pm_swarm_notes WHERE kind = 'plan' AND plan_id = ?1"),
        [plan_id],
        row_to_plan,
    )
    .optional()
    .map_err(DbError::from)
}

fn require_plan(conn: &Connection, plan_id: &str) -> Result<PmSwarmPlan, DbError> {
    load_plan(conn, plan_id)?.ok_or_else(|| conflict("plan_not_found", "PM plan not found"))
}

fn classify_plan_update_failure(
    conn: &Connection,
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
) -> DbError {
    let plan = match load_plan(conn, plan_id) {
        Ok(Some(plan)) if plan.project_id == project_id => plan,
        Ok(_) => return conflict("plan_not_found", "PM plan not found"),
        Err(err) => return err,
    };
    if plan.consumed_at.is_some() {
        return conflict("plan_already_consumed", "PM plan was consumed");
    }
    if plan.plan_sha != plan_sha {
        return conflict("plan_sha_mismatch", "plan hash differs");
    }
    if plan.approved_at.is_none() || plan.approved_estop_epoch.is_none() {
        return conflict("plan_not_approved", "PM plan is not approved");
    }
    conflict(
        "plan_update_failed",
        "PM plan update did not affect exactly one row",
    )
}

pub fn approve_pm_plan(
    conn: &Connection,
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
) -> Result<PmSwarmPlan, DbError> {
    let plan = require_plan(conn, plan_id)?;
    if plan.project_id != project_id {
        return Err(conflict("plan_not_found", "PM plan not found"));
    }
    if plan.consumed_at.is_some() {
        return Err(conflict("plan_already_consumed", "PM plan was consumed"));
    }
    if plan.plan_sha != plan_sha {
        return Err(conflict("plan_sha_mismatch", "plan hash differs"));
    }
    if is_estop_on_conn(conn)? {
        return Err(conflict("estop_active", "Nara emergency stop is active"));
    }
    let epoch = estop_epoch_on_conn(conn)?;
    let now = now_iso();
    let changed = conn.execute(
        "UPDATE pm_swarm_notes SET approved_at = ?4, approved_estop_epoch = ?5, updated_at = ?4 \
         WHERE kind = 'plan' AND project_id = ?1 AND plan_id = ?2 AND plan_sha = ?3 \
         AND consumed_at IS NULL",
        params![project_id, plan_id, plan_sha, now, epoch],
    )?;
    if changed != 1 {
        return Err(classify_plan_update_failure(
            conn, project_id, plan_id, plan_sha,
        ));
    }
    require_plan(conn, plan_id)
}

pub fn consume_pm_plan_approval(
    conn: &Connection,
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
) -> Result<Committed<PmSwarmPlan>, DbError> {
    let plan = require_plan(conn, plan_id)?;
    if plan.project_id != project_id {
        return Err(conflict("plan_not_found", "PM plan not found"));
    }
    if plan.consumed_at.is_some() {
        return Err(conflict("plan_already_consumed", "PM plan was consumed"));
    }
    if plan.plan_sha != plan_sha {
        return Err(conflict("plan_sha_mismatch", "plan hash differs"));
    }
    let Some(approved_epoch) = plan
        .approved_estop_epoch
        .filter(|_| plan.approved_at.is_some())
    else {
        return Err(conflict("plan_not_approved", "PM plan is not approved"));
    };
    if is_estop_on_conn(conn)? {
        return Err(conflict("estop_active", "Nara emergency stop is active"));
    }
    let now = now_iso();
    let current_epoch = estop_epoch_on_conn(conn)?;
    if classify_slice_approval(
        current_epoch.cast_unsigned(),
        approved_epoch.cast_unsigned(),
    ) == WITHDRAWN
    {
        let cleared = conn.execute(
            "UPDATE pm_swarm_notes SET approved_at = NULL, approved_estop_epoch = NULL, \
             updated_at = ?4 \
             WHERE kind = 'plan' AND project_id = ?1 AND plan_id = ?2 AND plan_sha = ?3 \
             AND consumed_at IS NULL",
            params![project_id, plan_id, plan_sha, now],
        )?;
        if cleared != 1 {
            return Err(classify_plan_update_failure(
                conn, project_id, plan_id, plan_sha,
            ));
        }
        return Ok(Committed::Refused(conflict(
            "estop_epoch_changed",
            "emergency stop epoch changed since approval",
        )));
    }
    let changed = conn.execute(
        "UPDATE pm_swarm_notes SET consumed_at = ?5, updated_at = ?5 \
         WHERE kind = 'plan' AND project_id = ?1 AND plan_id = ?2 AND plan_sha = ?3 \
         AND consumed_at IS NULL AND approved_at IS NOT NULL AND approved_estop_epoch = ?4",
        params![project_id, plan_id, plan_sha, current_epoch, now],
    )?;
    if changed != 1 {
        return Err(classify_plan_update_failure(
            conn, project_id, plan_id, plan_sha,
        ));
    }
    Ok(Committed::Done(require_plan(conn, plan_id)?))
}

fn load_slice(conn: &Connection, slice_id: &str) -> Result<Option<PmSwarmSlice>, DbError> {
    conn.query_row(
        &format!("SELECT {SLICE_COLUMNS} FROM pm_swarm_slices WHERE slice_id = ?1"),
        [slice_id],
        row_to_slice,
    )
    .optional()
    .map_err(DbError::from)
}

fn require_slice(conn: &Connection, slice_id: &str) -> Result<PmSwarmSlice, DbError> {
    load_slice(conn, slice_id)?.ok_or_else(|| conflict("slice_not_found", "PM slice not found"))
}

fn is_project_paused_on_conn(conn: &Connection, project_id: &str) -> Result<bool, DbError> {
    let flag: Option<i64> = conn
        .query_row(
            "SELECT kill_switch FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(flag.is_some_and(|v| v != 0))
}

fn claim_slot_on_conn(
    conn: &Connection,
    slice_id: &str,
    user_turn_id: Option<&str>,
) -> Result<Committed<PmSwarmSlice>, DbError> {
    let slice = require_slice(conn, slice_id)?;
    let approved = slice.state == SliceState::Approved;
    if approved && slice.start_attempted {
        return Err(conflict(
            "start_already_attempted",
            "slice start was already attempted",
        ));
    }
    if approved && user_turn_id.is_some() && slice.mode != SliceMode::Single {
        return Err(DbError::InvalidInput {
            code: "slice_not_single",
            message: "only single-mode slices claim a user-turn slot".to_string(),
        });
    }
    if approved && is_project_paused_on_conn(conn, &slice.project_id)? {
        return Err(conflict("project_paused", "Project is paused"));
    }
    let estop = approved && is_estop_on_conn(conn)?;
    let approval = if approved && !estop {
        Some(classify_slice_approval(
            estop_epoch_on_conn(conn)?.cast_unsigned(),
            slice.authorized_estop_epoch.cast_unsigned(),
        ))
    } else {
        None
    };
    let state = if approved { APPROVED } else { UNAPPROVED };
    let now = now_iso();
    if !can_dispatch_slice(state, estop, approval == Some(APPROVED)) {
        if approval == Some(WITHDRAWN) {
            conn.execute(
                "UPDATE pm_swarm_slices SET state = 'withdrawn', updated_at = ?2 \
                 WHERE slice_id = ?1 AND state = 'approved' AND parent_session_id IS NULL",
                params![slice_id, now],
            )?;
            return Ok(Committed::Refused(conflict(
                "estop_epoch_changed",
                "emergency stop epoch changed since authorization",
            )));
        }
        if estop {
            return Err(conflict("estop_active", "Nara emergency stop is active"));
        }
        return Err(conflict("slice_not_approved", "slice is not approved"));
    }
    if slice.mode == SliceMode::Plan {
        let Some(plan_id) = slice.plan_id.as_deref() else {
            return Err(conflict(
                "plan_not_approved",
                "plan slice is missing an approved consumed plan",
            ));
        };
        let Some(plan_sha) = slice.plan_sha.as_deref() else {
            return Err(conflict(
                "plan_not_approved",
                "plan slice is missing an approved consumed plan",
            ));
        };
        let Some(plan) = load_plan(conn, plan_id)? else {
            return Err(conflict(
                "plan_not_approved",
                "plan slice is missing an approved consumed plan",
            ));
        };
        if plan.project_id != slice.project_id
            || plan.plan_sha != plan_sha
            || plan.approved_at.is_none()
            || plan.consumed_at.is_none()
            || plan.approved_estop_epoch != Some(slice.authorized_estop_epoch)
        {
            return Err(conflict(
                "plan_not_approved",
                "plan approval evidence is missing or does not match the slice",
            ));
        }
    }
    if let Some(user_turn_id) = user_turn_id {
        let inserted = conn.execute(
            "INSERT INTO pm_swarm_user_turn_slots (user_turn_id, slice_id, project_id, created_at) \
             VALUES (?1, ?2, ?3, ?4) ON CONFLICT(user_turn_id) DO NOTHING",
            params![user_turn_id, slice_id, slice.project_id, now],
        )?;
        if inserted == 0 {
            let existing: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT slice_id, project_id, created_at \
                     FROM pm_swarm_user_turn_slots WHERE user_turn_id = ?1 LIMIT 1",
                    [user_turn_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let detail = match existing {
                Some((existing_slice, existing_project, created_at)) => format!(
                    "this user turn already started slice {existing_slice} in project {existing_project} at {created_at}; further parallel starts need human approval"
                ),
                None => "this user turn already started a worker; further parallel starts need human approval".to_string(),
            };
            return Err(conflict("stage4_approval_required", &detail));
        }
    }
    let changed = conn.execute(
        "UPDATE pm_swarm_slices SET state = 'submitting', start_attempted = 1, \
         updated_at = ?2 WHERE slice_id = ?1 AND state = 'approved' AND start_attempted = 0",
        params![slice_id, now],
    )?;
    if changed == 0 {
        return Err(conflict(
            "start_already_attempted",
            "slice start was already attempted",
        ));
    }
    Ok(Committed::Done(require_slice(conn, slice_id)?))
}

fn create_plan_on_conn(
    conn: &Connection,
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
    body_json: &str,
    slices: &[NewPmSwarmSlice],
    validate_provider: fn(&str) -> Result<(), DbError>,
) -> Result<Vec<PmSwarmSlice>, DbError> {
    for slice in slices {
        validate_new_slice(slice, validate_provider)?;
    }
    insert_plan_on_conn(conn, project_id, plan_id, plan_sha, body_json)?;
    let mut out = Vec::with_capacity(slices.len());
    for input in slices {
        let created = insert_slice_on_conn(conn, input)?;
        out.push(transition_slice_on_conn(
            conn,
            &created.slice_id,
            SliceState::Draft,
            SliceState::Scoped,
        )?);
    }
    Ok(out)
}

fn revise_plan_on_conn(
    conn: &Connection,
    args: PmRevisePlanArgs<'_>,
    validate_provider: fn(&str) -> Result<(), DbError>,
) -> Result<(PmSwarmPlan, Vec<PmSwarmSlice>), DbError> {
    let PmRevisePlanArgs {
        project_id,
        plan_id,
        expected_plan_sha,
        new_plan_sha,
        body_json,
        slices,
    } = args;
    if slices.is_empty() {
        return Err(conflict(
            "batch_not_proposed",
            "A revised batch requires at least one slice",
        ));
    }
    for slice in &slices {
        validate_new_slice(slice, validate_provider)?;
        if slice.project_id != project_id
            || slice.mode != SliceMode::Plan
            || slice.plan_id.as_deref() != Some(plan_id)
            || slice.plan_sha.as_deref() != Some(new_plan_sha)
            || slice.provenance != SliceProvenance::User
        {
            return Err(conflict(
                "batch_plan_mismatch",
                "Revised slice does not match target plan",
            ));
        }
    }
    let plan = require_plan(conn, plan_id)?;
    if plan.project_id != project_id {
        return Err(conflict("plan_not_found", "PM plan not found"));
    }
    if plan.consumed_at.is_some() {
        return Err(conflict("plan_already_consumed", "PM plan was consumed"));
    }
    if let Some(want) = expected_plan_sha
        && plan.plan_sha != want
    {
        return Err(conflict("plan_sha_mismatch", "Plan hash differs"));
    }
    if is_estop_on_conn(conn)? {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "Nara emergency stop is active".to_string(),
        });
    }
    let epoch = estop_epoch_on_conn(conn)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {SLICE_COLUMNS} FROM pm_swarm_slices \
         WHERE project_id = ?1 AND plan_id = ?2 ORDER BY rowid ASC"
    ))?;
    let existing = stmt
        .query_map(params![project_id, plan_id], row_to_slice)?
        .collect::<Result<Vec<_>, _>>()?;
    if existing.is_empty()
        || existing.iter().any(|s| {
            s.mode != SliceMode::Plan
                || s.state != SliceState::Scoped
                || s.plan_sha.as_deref() != Some(plan.plan_sha.as_str())
        })
    {
        return Err(conflict(
            "batch_not_proposed",
            "Batch is no longer proposed",
        ));
    }
    conn.execute(
        "DELETE FROM pm_swarm_slices WHERE project_id = ?1 AND plan_id = ?2 AND state = 'scoped'",
        params![project_id, plan_id],
    )?;
    let now = now_iso();
    let changed = conn.execute(
        "UPDATE pm_swarm_notes SET plan_sha = ?3, body_json = ?4, approved_at = NULL, \
         approved_estop_epoch = NULL, updated_at = ?5 \
         WHERE kind = 'plan' AND project_id = ?1 AND plan_id = ?2 AND consumed_at IS NULL",
        params![project_id, plan_id, new_plan_sha, body_json, now],
    )?;
    if changed != 1 {
        return Err(classify_plan_update_failure(
            conn,
            project_id,
            plan_id,
            &plan.plan_sha,
        ));
    }
    let mut out = Vec::with_capacity(slices.len());
    for mut input in slices {
        input.authorized_estop_epoch = epoch;
        let created = insert_slice_on_conn(conn, &input)?;
        out.push(transition_slice_on_conn(
            conn,
            &created.slice_id,
            SliceState::Draft,
            SliceState::Scoped,
        )?);
    }
    let updated = require_plan(conn, plan_id)?;
    Ok((updated, out))
}

fn recover_slices_on_conn(
    conn: &Connection,
    keep_work_plans: bool,
) -> Result<Vec<PmSwarmSlice>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT slice_id FROM pm_swarm_slices WHERE af_run_id IS NULL AND
         ((state = 'submitting' AND start_attempted = 1) OR
          (state = 'approved' AND mode = 'plan' AND start_attempted = 0
           AND (?1 = 0 OR parent_session_id IS NULL) AND plan_id IN
           (SELECT plan_id FROM pm_swarm_notes WHERE kind = 'plan' AND consumed_at IS NOT NULL)))
         ORDER BY slice_id",
    )?;
    let ids = stmt
        .query_map([i64::from(keep_work_plans)], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let slice = require_slice(conn, &id)?;
        let next = if slice.start_attempted {
            SliceState::Unknown
        } else {
            SliceState::Withdrawn
        };
        out.push(transition_slice_on_conn(conn, &id, slice.state, next)?);
    }
    Ok(out)
}

fn is_role_session(role: &str) -> bool {
    matches!(
        role.trim().to_ascii_lowercase().as_str(),
        "pm" | "orchestrator"
    )
}

fn check_bound_binding(
    conn: &Connection,
    binding_id: &str,
    raw_sha256: &str,
) -> Result<Committed<HomeTargetBinding>, DbError> {
    let binding = require_binding(conn, binding_id)?;
    match binding.status {
        BindingStatus::Consumed => {
            return Err(conflict(
                "binding_already_consumed",
                "binding was already consumed",
            ));
        }
        BindingStatus::Bound => {}
        _ => return Err(conflict("binding_not_bound", "binding is not bound")),
    }
    if binding.raw_sha256 != raw_sha256 {
        return Err(conflict(
            "raw_sha256_mismatch",
            "message hash differs from the bound message",
        ));
    }
    if is_estop_on_conn(conn)? {
        return Err(conflict("estop_active", "Nara emergency stop is active"));
    }
    let epoch_ok = match (&binding.target_project_id, &binding.target_epoch) {
        (Some(project_id), Some(epoch)) => epoch_is_current(conn, project_id, epoch)?,
        _ => false,
    };
    if !epoch_ok {
        conn.execute(
            "UPDATE home_target_bindings SET status = 'rejected', updated_at = ?2 \
             WHERE binding_id = ?1 AND status = 'bound'",
            params![binding_id, now_iso()],
        )?;
        return Ok(Committed::Refused(conflict(
            "target_epoch_mismatch",
            "target project epoch is no longer valid",
        )));
    }
    Ok(Committed::Done(binding))
}

fn consume_bound_binding_on_conn(
    conn: &Connection,
    binding_id: &str,
    raw_sha256: &str,
) -> Result<Committed<ConsumedHomeBinding>, DbError> {
    if let Committed::Refused(err) = check_bound_binding(conn, binding_id, raw_sha256)? {
        return Ok(Committed::Refused(err));
    }
    let estop_epoch = estop_epoch_on_conn(conn)?;
    let now = now_iso();
    let changed = conn.execute(
        "UPDATE home_target_bindings SET status = 'consumed', consumed_at = ?2, \
         turn_count = 1, wake_estop_epoch = ?3, updated_at = ?2 \
         WHERE binding_id = ?1 AND status = 'bound'",
        params![binding_id, now, estop_epoch],
    )?;
    if changed == 0 {
        return Err(conflict(
            "binding_already_consumed",
            "binding was already consumed",
        ));
    }
    Ok(Committed::Done(ConsumedHomeBinding {
        binding: require_binding(conn, binding_id)?,
        estop_epoch,
    }))
}

pub fn guard_role_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    role: &str,
    guard: Option<&RoleTurnGuard>,
) -> Result<(), DbError> {
    if guard.is_none() && !is_role_session(role) {
        return Ok(());
    }
    if is_estop_on_conn(conn)? {
        return Err(conflict("estop_active", "Nara emergency stop is active"));
    }
    let Some(guard) = guard else {
        return Ok(());
    };
    if estop_epoch_on_conn(conn)? != guard.estop_epoch {
        return Err(conflict(
            "estop_epoch_changed",
            "emergency stop epoch changed since the wake was authorized",
        ));
    }
    if let Some(relay) = &guard.home_relay {
        let active: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM turns t JOIN sessions s ON s.id = t.session_id
             WHERE s.id = ?1 AND s.role = 'orchestrator' AND s.archived_at IS NULL
             AND t.id = ?2 AND t.status IN ('starting','running')
             AND EXISTS (SELECT 1 FROM items i WHERE i.session_id = t.session_id AND i.turn_id = t.id
               AND i.kind = 'user_message' AND json_extract(i.data,'$.input.origin') = 'owner'
               AND json_extract(i.data,'$.input.text') = ?3)
             AND EXISTS (SELECT 1 FROM sessions pm JOIN projects p ON p.id = pm.project_id WHERE pm.id = ?4 AND pm.project_id = ?5 AND pm.role = 'pm' AND pm.archived_at IS NULL AND p.archived_at IS NULL))",
            params![relay.home_session, relay.home_turn, relay.original_message, session_id, relay.project_id], |r| r.get(0))?;
        if !active {
            return Err(conflict(
                "origin_inactive",
                "Home turn or target project is no longer active",
            ));
        }
        let note_id = format!("home-relay:{}:{}", relay.home_turn, relay.turn_no);
        let note = serde_json::json!({"event":"message_pm","userTurnId":relay.home_turn,"turnNo":relay.turn_no,"sessionId":session_id,"messageSha256":af_desk_db_core::sha256_lower_hex(relay.original_message.as_bytes())});
        let changed = conn.execute(
            "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, created_at, updated_at)
             VALUES (?1, ?2, 'note', ?3, ?4, ?4) ON CONFLICT(note_id) DO NOTHING",
            params![note_id, relay.project_id, note.to_string(), now_iso()],
        )?;
        if changed != 1 {
            return Err(conflict(
                "turn_budget_exhausted",
                "Home relay turn was already used",
            ));
        }
    }
    if let Some((binding_id, raw_sha256)) = &guard.binding
        && let Committed::Refused(err) =
            consume_bound_binding_on_conn(conn, binding_id, raw_sha256)?
    {
        return Err(err);
    }
    Ok(())
}

impl SessionsDb<'_> {
    pub fn project_target_epoch(&self, project_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| project_target_epoch_on_conn(conn, project_id))
    }

    pub fn find_active_projects_by_name(&self, name: &str) -> Result<Vec<ProjectRecord>, DbError> {
        let needle = name.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let sql = format!(
                "{PROJECT_SELECT} WHERE archived_at IS NULL \
                 AND (lower(trim(name)) = ?1 OR lower(trim(slug)) = ?1 \
                      OR slug GLOB '*[^a-z0-9-]*' OR instr(slug, char(0)) > 0 \
                      OR (?2 AND (length(CAST(slug AS BLOB)) > {} \
                          OR slug NOT GLOB '[a-z0-9]*'))) \
                 ORDER BY id ASC",
                af_desk_db_core::models::PROJECT_SLUG_LIMIT
            );
            let mut stmt = conn.prepare(&sql)?;
            let alias = ProjectRecord::is_slug_alias(&needle);
            let rows = stmt.query_map(params![needle, alias], row_to_project)?;
            let mut out = Vec::new();
            for row in rows {
                let project = row?;
                if project.matches_normalized_target(&needle) {
                    out.push(project);
                }
            }
            Ok(out)
        })
    }

    pub fn create_home_target_binding(
        &self,
        input: NewHomeTargetBinding,
    ) -> Result<HomeTargetBinding, DbError> {
        let candidates_json = serde_json::to_string(&input.candidates)?;
        self.with_write_tx(|conn| {
            let by_request: Option<HomeTargetBinding> = conn
                .query_row(
                    &format!(
                        "SELECT {BINDING_COLUMNS} FROM home_target_bindings WHERE request_id = ?1"
                    ),
                    [&input.request_id],
                    row_to_binding,
                )
                .optional()?;
            if let Some(existing) = by_request {
                let same_target = existing.target_project_id.as_deref()
                    == input
                        .target
                        .as_ref()
                        .map(|(project_id, _)| project_id.as_str())
                    && existing.target_epoch.as_deref()
                        == input.target.as_ref().map(|(_, epoch)| epoch.as_str());
                if existing.home_message_id == input.home_message_id
                    && existing.raw_sha256 == input.raw_sha256
                    && same_target
                {
                    return Ok(existing);
                }
                return Err(conflict(
                    "request_id_reused",
                    "request_id already used for a different home message",
                ));
            }
            let message_taken: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM home_target_bindings WHERE home_message_id = ?1",
                    [&input.home_message_id],
                    |r| r.get(0),
                )
                .optional()?;
            if message_taken.is_some() {
                return Err(conflict(
                    "home_message_already_bound",
                    "home message already has a target binding",
                ));
            }
            let (status, target_project_id, target_epoch) = match &input.target {
                Some((project_id, epoch)) => {
                    if !epoch_is_current(conn, project_id, epoch)? {
                        return Err(conflict(
                            "target_epoch_mismatch",
                            "target project epoch is no longer valid",
                        ));
                    }
                    (
                        BindingStatus::Bound,
                        Some(project_id.clone()),
                        Some(epoch.clone()),
                    )
                }
                None => (BindingStatus::PendingConfirmation, None, None),
            };
            let binding_id = Uuid::new_v4().to_string();
            let now = now_iso();
            conn.execute(
                "INSERT INTO home_target_bindings (binding_id, home_message_id, target_project_id, \
                 target_epoch, request_id, raw_sha256, status, candidates_json, turn_count, \
                 created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?9)",
                params![
                    binding_id,
                    input.home_message_id,
                    target_project_id,
                    target_epoch,
                    input.request_id,
                    input.raw_sha256,
                    status.as_str(),
                    candidates_json,
                    now
                ],
            )?;
            require_binding(conn, &binding_id)
        })
    }

    pub fn get_home_target_binding(
        &self,
        binding_id: &str,
    ) -> Result<Option<HomeTargetBinding>, DbError> {
        self.with_conn(|conn| load_binding(conn, binding_id))
    }

    pub fn confirm_home_target_binding(
        &self,
        binding_id: &str,
        project_id: &str,
        target_epoch: &str,
    ) -> Result<HomeTargetBinding, DbError> {
        self.with_write_tx(|conn| {
            let binding = require_binding(conn, binding_id)?;
            if is_estop_on_conn(conn)? {
                return Err(conflict("estop_active", "Nara emergency stop is active"));
            }
            if binding.status == BindingStatus::Bound
                && binding.target_project_id.as_deref() == Some(project_id)
                && binding.target_epoch.as_deref() == Some(target_epoch)
                && epoch_is_current(conn, project_id, target_epoch)?
            {
                return Ok(binding);
            }
            if binding.status != BindingStatus::PendingConfirmation {
                return Err(conflict(
                    "binding_not_pending",
                    "binding is not awaiting confirmation",
                ));
            }
            if !binding.candidates.is_empty() && !binding.candidates.iter().any(|c| c == project_id)
            {
                return Err(conflict(
                    "target_not_candidate",
                    "project is not among the offered candidates",
                ));
            }
            if !epoch_is_current(conn, project_id, target_epoch)? {
                return Err(conflict(
                    "target_epoch_mismatch",
                    "target project epoch is no longer valid",
                ));
            }
            let changed = conn.execute(
                "UPDATE home_target_bindings SET status = 'bound', target_project_id = ?2, \
                 target_epoch = ?3, updated_at = ?4 \
                 WHERE binding_id = ?1 AND status = 'pending_confirmation'",
                params![binding_id, project_id, target_epoch, now_iso()],
            )?;
            if changed == 0 {
                return Err(conflict(
                    "binding_not_pending",
                    "binding is not awaiting confirmation",
                ));
            }
            require_binding(conn, binding_id)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn consume_home_target_binding(
        &self,
        binding_id: &str,
        raw_sha256: &str,
    ) -> Result<ConsumedHomeBinding, DbError> {
        finish(
            self.with_write_tx(|conn| consume_bound_binding_on_conn(conn, binding_id, raw_sha256)),
        )
    }

    pub fn check_home_target_binding_deliverable(
        &self,
        binding_id: &str,
        raw_sha256: &str,
    ) -> Result<HomeTargetBinding, DbError> {
        finish(self.with_write_tx(|conn| check_bound_binding(conn, binding_id, raw_sha256)))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_role_session_ids(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM sessions WHERE lower(trim(role)) IN ('pm', 'orchestrator') \
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            Ok(ids)
        })
    }

    pub fn home_relay_count(&self, turn_id: &str, max_turns: i64) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM pm_swarm_notes WHERE
                 note_id >= ?1 || '0' AND note_id < ?1 || ':'
                 AND note_id = ?1 || json_extract(body_json, '$.turnNo')
                 AND json_extract(body_json, '$.turnNo') BETWEEN 2 AND ?2",
                params![format!("home-relay:{turn_id}:"), max_turns],
                |r| r.get(0),
            )?)
        })
    }

    pub fn reserve_home_binding_turn(
        &self,
        binding_id: &str,
        max_turns: i64,
    ) -> Result<i64, DbError> {
        self.with_write_tx(|conn| {
            let binding = require_binding(conn, binding_id)?;
            if binding.status != BindingStatus::Consumed {
                return Err(conflict("binding_not_consumed", "binding is not consumed"));
            }
            let changed = conn.execute(
                "UPDATE home_target_bindings SET turn_count = turn_count + 1, updated_at = ?3 \
                 WHERE binding_id = ?1 AND status = 'consumed' AND turn_count < ?2",
                params![binding_id, max_turns, now_iso()],
            )?;
            if changed == 0 {
                return Err(conflict(
                    "turn_budget_exhausted",
                    "binding turn budget is exhausted",
                ));
            }
            Ok(binding.turn_count + 1)
        })
    }

    pub fn proposed_pm_batches(&self, project: &str) -> Result<Vec<PmSwarmPlan>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!("SELECT {PLAN_COLUMNS} FROM pm_swarm_notes AS n
                WHERE n.project_id = ?1 AND n.kind = 'plan' AND n.consumed_at IS NULL
                AND (SELECT count(*) FROM pm_swarm_slices s WHERE s.project_id = n.project_id AND s.plan_id = n.plan_id
                    AND s.plan_sha = n.plan_sha AND s.state = 'scoped' AND s.provenance = 'user') >= 1
                ORDER BY n.created_at, n.plan_id"))?;
            Ok(stmt.query_map([project],row_to_plan)?.collect::<Result<Vec<_>,_>>()?)
        })
    }

    pub fn list_pm_batches(
        &self,
        project: &str,
        limit: usize,
    ) -> Result<Vec<PmSwarmPlan>, DbError> {
        let clamped = af_desk_db_core::validation::clamp_page_limit(limit);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {PLAN_COLUMNS} FROM pm_swarm_notes AS n \
                 WHERE n.project_id = ?1 AND n.kind = 'plan' \
                 AND (SELECT count(*) FROM pm_swarm_slices s \
                      WHERE s.project_id = n.project_id AND s.plan_id = n.plan_id \
                      AND s.provenance = 'user') >= 1 \
                 ORDER BY n.updated_at DESC, n.created_at DESC, n.plan_id DESC LIMIT ?2"
            ))?;
            Ok(stmt
                .query_map(params![project, clamped as i64], row_to_plan)?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn get_pm_plan(&self, plan_id: &str) -> Result<Option<PmSwarmPlan>, DbError> {
        self.with_conn(|conn| load_plan(conn, plan_id))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn create_pm_plan(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        body_json: &str,
    ) -> Result<PmSwarmPlan, DbError> {
        self.with_write_tx(|conn| {
            insert_plan_on_conn(conn, project_id, plan_id, plan_sha, body_json)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn revise_pm_plan(
        &self,
        plan_id: &str,
        new_plan_sha: &str,
        body_json: &str,
    ) -> Result<PmSwarmPlan, DbError> {
        self.with_write_tx(|conn| {
            let plan = require_plan(conn, plan_id)?;
            if plan.consumed_at.is_some() {
                return Err(conflict("plan_already_consumed", "PM plan was consumed"));
            }
            conn.execute(
                "UPDATE pm_swarm_notes SET plan_sha = ?2, body_json = ?3, approved_at = NULL, \
                 approved_estop_epoch = NULL, updated_at = ?4 \
                 WHERE kind = 'plan' AND plan_id = ?1 AND consumed_at IS NULL",
                params![plan_id, new_plan_sha, body_json, now_iso()],
            )?;
            require_plan(conn, plan_id)
        })
    }

    pub fn revise_pm_plan_with_scoped_slices(
        &self,
        args: PmRevisePlanArgs<'_>,
        validate_provider: fn(&str) -> Result<(), DbError>,
    ) -> Result<(PmSwarmPlan, Vec<PmSwarmSlice>), DbError> {
        self.with_write_tx(|conn| revise_plan_on_conn(conn, args, validate_provider))
    }

    pub fn decide_pm_batch(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        approve: bool,
        validate: impl FnOnce(&[PmSwarmSlice], bool) -> Result<(), DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        finish(self.with_write_tx(|conn| {
            let plan = require_plan(conn, plan_id)?;
            if plan.project_id != project_id {
                return Err(conflict("plan_not_found", "PM plan not found"));
            }
            if plan.consumed_at.is_some() {
                return Err(conflict("plan_already_consumed", "PM plan was consumed"));
            }
            if plan.plan_sha != plan_sha {
                return Err(conflict("plan_sha_mismatch", "Plan hash differs"));
            }
            let mut stmt = conn.prepare(&format!(
                "SELECT {SLICE_COLUMNS} FROM pm_swarm_slices WHERE project_id = ?1 ORDER BY rowid ASC"
            ))?;
            let project = stmt
                .query_map([project_id], row_to_slice)?
                .collect::<Result<Vec<_>, _>>()?;
            let batch: Vec<_> = project
                .iter()
                .filter(|s| s.plan_id.as_deref() == Some(plan_id))
                .collect();
            if batch.is_empty()
                || batch.iter().any(|s| {
                    s.mode != SliceMode::Plan
                        || s.state != SliceState::Scoped
                        || s.plan_sha.as_deref() != Some(plan_sha)
                })
            {
                return Err(conflict(
                    "batch_not_proposed",
                    "Batch is no longer proposed",
                ));
            }
            if approve && batch.iter().any(|s| s.provenance != SliceProvenance::User) {
                return Err(conflict(
                    "provenance_not_user",
                    "Batch requires a user-authored plan",
                ));
            }
            let epoch = estop_epoch_on_conn(conn)?;
            let stale = batch.iter().any(|s| s.authorized_estop_epoch != epoch);
            let approved = approve && !stale;
            if approved {
                let estop = is_estop_on_conn(conn)?;
                if estop {
                    return Err(conflict("estop_active", "Nara emergency stop is active"));
                }
                if is_project_paused_on_conn(conn, project_id)? {
                    return Err(conflict("project_paused", "Project is paused"));
                }
                validate(&project, estop)?;
                approve_pm_plan(conn, project_id, plan_id, plan_sha)?;
                if let Committed::Refused(err) =
                    consume_pm_plan_approval(conn, project_id, plan_id, plan_sha)?
                {
                    return Ok(Committed::Refused(err));
                }
            } else {
                let now = now_iso();
                let changed = conn.execute(
                    "UPDATE pm_swarm_notes SET consumed_at = ?4, updated_at = ?4, \
                     approved_at = NULL, approved_estop_epoch = NULL \
                     WHERE kind = 'plan' AND project_id = ?1 AND plan_id = ?2 AND plan_sha = ?3 \
                     AND consumed_at IS NULL",
                    params![project_id, plan_id, plan_sha, now],
                )?;
                if changed != 1 {
                    return Err(classify_plan_update_failure(
                        conn, project_id, plan_id, plan_sha,
                    ));
                }
            }
            let state = if approved {
                SliceState::Approved
            } else {
                SliceState::Withdrawn
            };
            let slices = batch
                .into_iter()
                .map(|slice| {
                    transition_slice_on_conn(conn, &slice.slice_id, SliceState::Scoped, state)
                })
                .collect::<Result<Vec<_>, _>>()?;
            if approve && stale {
                return Ok(Committed::Refused(conflict(
                    "estop_epoch_changed",
                    "Emergency stop epoch changed since proposal",
                )));
            }
            Ok(Committed::Done(slices))
        }))
    }

    pub fn get_pm_swarm_slice(&self, slice_id: &str) -> Result<Option<PmSwarmSlice>, DbError> {
        self.with_conn(|conn| load_slice(conn, slice_id))
    }

    pub fn list_pm_swarm_slices(&self, project_id: &str) -> Result<Vec<PmSwarmSlice>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SLICE_COLUMNS} FROM pm_swarm_slices WHERE project_id = ?1 \
                 ORDER BY created_at ASC, rowid ASC"
            ))?;
            let rows = stmt.query_map([project_id], row_to_slice)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_submitted_pm_slice_runs(
        &self,
        project_ids: &[String],
    ) -> Result<BTreeMap<String, BTreeMap<String, String>>, DbError> {
        self.with_conn(|conn| list_submitted_pm_slice_runs_on_conn(conn, project_ids))
    }

    pub fn list_pm_plan_slices(
        &self,
        project_id: &str,
        plan_id: &str,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SLICE_COLUMNS} FROM pm_swarm_slices \
                 WHERE project_id = ?1 AND plan_id = ?2 \
                 ORDER BY rowid ASC"
            ))?;
            let rows = stmt.query_map(params![project_id, plan_id], row_to_slice)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn record_pm_swarm_slice_model_observation(
        &self,
        slice_id: &str,
        status: &str,
    ) -> Result<PmSwarmSlice, DbError> {
        if !matches!(status, "none" | "match" | "mismatch" | "flagged") {
            return Err(DbError::InvalidInput {
                code: "invalid_observation_status",
                message: "model observation status must be none, match, mismatch, or flagged"
                    .to_string(),
            });
        }
        self.with_write_tx(|conn| {
            let _ = require_slice(conn, slice_id)?;
            conn.execute(
                "UPDATE pm_swarm_slices SET model_observation_status = ?2, updated_at = ?3 \
                 WHERE slice_id = ?1",
                params![slice_id, status, now_iso()],
            )?;
            require_slice(conn, slice_id)
        })
    }

    pub fn prepare_pm_batch_retry(
        &self,
        args: PmBatchRetryArgs<'_>,
        validate_provider: fn(&str) -> Result<(), DbError>,
        validate: impl FnOnce(&[PmSwarmSlice], bool) -> Result<(), DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        let PmBatchRetryArgs {
            project_id,
            plan_id,
            plan_sha,
            expected_latest_by_ref,
            new_slices,
        } = args;
        if new_slices.is_empty() {
            return Err(conflict(
                "nothing_to_retry",
                "no failed slices selected for retry",
            ));
        }
        for slice in &new_slices {
            validate_new_slice(slice, validate_provider)?;
            if slice.project_id != project_id
                || slice.mode != SliceMode::Plan
                || slice.plan_id.as_deref() != Some(plan_id)
                || slice.plan_sha.as_deref() != Some(plan_sha)
                || slice.provenance != SliceProvenance::User
            {
                return Err(conflict(
                    "batch_plan_mismatch",
                    "retry slice does not match approved batch",
                ));
            }
        }
        self.with_write_tx(|conn| {
            let plan = require_plan(conn, plan_id)?;
            if plan.project_id != project_id {
                return Err(conflict("plan_not_found", "PM plan not found"));
            }
            if plan.plan_sha != plan_sha {
                return Err(conflict("plan_sha_mismatch", "Plan hash differs"));
            }
            if plan.consumed_at.is_none() {
                return Err(conflict(
                    "batch_not_consumed",
                    "Batch has not been approved yet",
                ));
            }
            let Some(approved_epoch) = plan
                .approved_estop_epoch
                .filter(|_| plan.approved_at.is_some())
            else {
                return Err(conflict(
                    "batch_rejected",
                    "Rejected batch cannot be retried",
                ));
            };
            let estop = is_estop_on_conn(conn)?;
            if estop {
                return Err(DbError::Forbidden {
                    code: "estop_active",
                    message: "Nara emergency stop is active".to_string(),
                });
            }
            if is_project_paused_on_conn(conn, project_id)? {
                return Err(conflict("project_paused", "Project is paused"));
            }
            let epoch = estop_epoch_on_conn(conn)?;
            if approved_epoch != epoch {
                return Err(conflict(
                    "estop_epoch_changed",
                    "Emergency stop epoch changed since batch approval",
                ));
            }
            let mut stmt = conn.prepare(&format!(
                "SELECT {SLICE_COLUMNS} FROM pm_swarm_slices WHERE project_id = ?1 ORDER BY rowid ASC"
            ))?;
            let project = stmt
                .query_map([project_id], row_to_slice)?
                .collect::<Result<Vec<_>, _>>()?;
            for (slice_ref, expected_id) in expected_latest_by_ref {
                let latest = project
                    .iter()
                    .rev()
                    .find(|s| {
                        s.plan_id.as_deref() == Some(plan_id)
                            && slice_ref_for_plan(plan_id, &s.request_id)
                                == Some(slice_ref.as_str())
                    })
                    .map(|s| s.slice_id.as_str());
                if latest != Some(expected_id.as_str()) {
                    return Err(conflict(
                        "retry_already_in_progress",
                        "Slice state changed; retry is already in progress or completed",
                    ));
                }
            }
            validate(&project, estop)?;
            let mut out = Vec::with_capacity(new_slices.len());
            for mut input in new_slices {
                input.authorized_estop_epoch = epoch;
                let created = insert_slice_on_conn(conn, &input)?;
                work::copy_plan_columns_on_conn(conn, plan_id, &created)?;
                let _ = transition_slice_on_conn(
                    conn,
                    &created.slice_id,
                    SliceState::Draft,
                    SliceState::Scoped,
                )?;
                out.push(transition_slice_on_conn(
                    conn,
                    &created.slice_id,
                    SliceState::Scoped,
                    SliceState::Approved,
                )?);
            }
            Ok(out)
        })
    }

    pub fn create_pm_swarm_slice(
        &self,
        input: NewPmSwarmSlice,
        validate_provider: fn(&str) -> Result<(), DbError>,
    ) -> Result<PmSwarmSlice, DbError> {
        validate_new_slice(&input, validate_provider)?;
        self.with_write_tx(|conn| insert_slice_on_conn(conn, &input))
    }

    /// Stores a plan note and its Draft->Scoped slices in one transaction; any failure leaves nothing behind.
    pub fn create_pm_plan_with_scoped_slices(
        &self,
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        body_json: &str,
        slices: Vec<NewPmSwarmSlice>,
        validate_provider: fn(&str) -> Result<(), DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        self.with_write_tx(|conn| {
            create_plan_on_conn(
                conn,
                project_id,
                plan_id,
                plan_sha,
                body_json,
                &slices,
                validate_provider,
            )
        })
    }

    pub fn transition_pm_swarm_slice(
        &self,
        slice_id: &str,
        from: SliceState,
        to: SliceState,
    ) -> Result<PmSwarmSlice, DbError> {
        if !slice_edge_allowed(from.scalar_tag(), to.scalar_tag()) {
            return Err(conflict(
                "invalid_slice_transition",
                "slice transition is not allowed",
            ));
        }
        self.with_write_tx(|conn| transition_slice_on_conn(conn, slice_id, from, to))
    }

    pub fn requeue_pm_slice_after_pause(&self, slice_id: &str) -> Result<bool, DbError> {
        self.with_write_tx(|conn| {
            let now = now_iso();
            let changed = conn.execute(
                "UPDATE pm_swarm_slices \
                 SET state = 'approved', start_attempted = 0, started_at = NULL, \
                     failure_code = NULL, failure_detail = NULL, updated_at = ?2 \
                 WHERE slice_id = ?1 AND state = 'submitting' AND af_run_id IS NULL \
                   AND parent_session_id IS NOT NULL \
                   AND parent_session_id NOT IN (SELECT id FROM sessions WHERE deleted_at IS NOT NULL)",
                params![slice_id, now],
            )?;
            if changed > 0 {
                conn.execute(
                    "DELETE FROM pm_swarm_user_turn_slots WHERE slice_id = ?1",
                    [slice_id],
                )?;
            }
            Ok(changed > 0)
        })
    }

    pub fn claim_pm_swarm_slice_slot(&self, slice_id: &str) -> Result<PmSwarmSlice, DbError> {
        finish(self.with_write_tx(|conn| {
            work::refuse_plain_claim_on_conn(conn, slice_id)?;
            claim_slot_on_conn(conn, slice_id, None)
        }))
    }

    pub fn claim_pm_swarm_single_slice_slot(
        &self,
        slice_id: &str,
        user_turn_id: &str,
    ) -> Result<PmSwarmSlice, DbError> {
        finish(self.with_write_tx(|conn| claim_slot_on_conn(conn, slice_id, Some(user_turn_id))))
    }

    pub fn count_pm_user_turn_slots(&self, user_turn_id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM pm_swarm_user_turn_slots WHERE user_turn_id = ?1",
                [user_turn_id],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
    }

    pub fn recheck_estop_epoch(&self, expected: i64) -> Result<(), DbError> {
        self.with_conn(|conn| {
            let estop = is_estop_on_conn(conn)?;
            if let Some(reason) =
                af_protocol::policy::stop_decision(&af_protocol::policy::StopInput {
                    host_mode: af_protocol::HostMode::Normal,
                    estop,
                    scope_paused: false,
                    project_paused: false,
                })
            {
                return Err(DbError::Forbidden {
                    code: reason.as_str(),
                    message: "Nara emergency stop is active".to_string(),
                });
            }
            if estop_epoch_on_conn(conn)? != expected {
                return Err(conflict(
                    "estop_epoch_changed",
                    "emergency stop epoch changed since authorization",
                ));
            }
            Ok(())
        })
    }

    pub fn get_pm_swarm_slice_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Option<PmSwarmSlice>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                &format!("SELECT {SLICE_COLUMNS} FROM pm_swarm_slices WHERE request_id = ?1"),
                [request_id],
                row_to_slice,
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn create_pm_swarm_note(
        &self,
        project_id: &str,
        body_json: &str,
    ) -> Result<PmSwarmNote, DbError> {
        if serde_json::from_str::<serde_json::Value>(body_json).is_err() {
            return Err(DbError::InvalidInput {
                code: "invalid_note_body",
                message: "note body must be valid JSON".to_string(),
            });
        }
        self.with_write_tx(|conn| {
            let note_id = Uuid::new_v4().to_string();
            let now = now_iso();
            conn.execute(
                "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, created_at, \
                 updated_at) VALUES (?1, ?2, 'note', ?3, ?4, ?4)",
                params![note_id, project_id, body_json, now],
            )?;
            Ok(PmSwarmNote {
                note_id,
                project_id: project_id.to_string(),
                body_json: body_json.to_string(),
                created_at: now,
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_pm_swarm_notes(&self, project_id: &str) -> Result<Vec<PmSwarmNote>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT note_id, project_id, body_json, created_at FROM pm_swarm_notes \
                 WHERE project_id = ?1 AND kind = 'note' ORDER BY created_at ASC, rowid ASC",
            )?;
            let rows = stmt.query_map([project_id], |r| {
                Ok(PmSwarmNote {
                    note_id: r.get(0)?,
                    project_id: r.get(1)?,
                    body_json: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn record_pm_swarm_slice_run(
        &self,
        slice_id: &str,
        af_run_id: &str,
    ) -> Result<PmSwarmSlice, DbError> {
        self.with_write_tx(|conn| {
            let slice = require_slice(conn, slice_id)?;
            if !matches!(slice.state, SliceState::Submitting | SliceState::Unknown) {
                return Err(conflict(
                    "slice_not_submitting",
                    "slice is not awaiting a run id",
                ));
            }
            if slice
                .af_run_id
                .as_deref()
                .is_some_and(|existing| existing != af_run_id)
            {
                return Err(conflict(
                    "slice_run_already_recorded",
                    "slice already has a different recorded run id",
                ));
            }
            conn.execute(
                "UPDATE pm_swarm_slices SET state = 'submitted', af_run_id = ?2, updated_at = ?3 \
                 WHERE slice_id = ?1 AND state IN ('submitting', 'unknown') \
                 AND (af_run_id IS NULL OR af_run_id = ?2)",
                params![slice_id, af_run_id, now_iso()],
            )?;
            require_slice(conn, slice_id)
        })
    }

    pub fn recover_pm_swarm_slices_on_restart(&self) -> Result<Vec<PmSwarmSlice>, DbError> {
        self.with_write_tx(|conn| recover_slices_on_conn(conn, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_slice_test_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("in-memory sqlite");
        conn.execute_batch(
            "CREATE TABLE pm_swarm_slices (
                slice_id TEXT PRIMARY KEY NOT NULL,
                project_id TEXT NOT NULL,
                state TEXT NOT NULL,
                af_run_id TEXT,
                pinned_provider TEXT NOT NULL,
                created_at TEXT NOT NULL
             );
             CREATE INDEX idx_pm_swarm_slices_project_state
                ON pm_swarm_slices (project_id, state);",
        )
        .expect("schema");
        conn
    }

    fn insert_slice(
        conn: &Connection,
        slice_id: &str,
        project_id: &str,
        state: &str,
        af_run_id: Option<&str>,
        provider: &str,
        created_at: &str,
    ) {
        conn.execute(
            "INSERT INTO pm_swarm_slices (slice_id, project_id, state, af_run_id, pinned_provider, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![slice_id, project_id, state, af_run_id, provider, created_at],
        )
        .expect("insert slice");
    }

    #[test]
    fn list_submitted_pm_slice_runs_filters_and_chunks_over_500() {
        let conn = open_slice_test_conn();
        assert!(
            list_submitted_pm_slice_runs_on_conn(&conn, &[])
                .expect("empty")
                .is_empty()
        );

        insert_slice(
            &conn,
            "s-1",
            "proj-a",
            "submitted",
            Some("r-1"),
            "claude",
            "2026-01-01T00:00:01Z",
        );
        insert_slice(
            &conn,
            "s-2",
            "proj-a",
            "submitted",
            None,
            "codex",
            "2026-01-01T00:00:02Z",
        );
        insert_slice(
            &conn,
            "s-3",
            "proj-a",
            "approved",
            Some("r-2"),
            "codex",
            "2026-01-01T00:00:03Z",
        );
        insert_slice(
            &conn,
            "s-4",
            "proj-a",
            "submitted",
            Some("r-1"),
            "codex",
            "2026-01-01T00:00:04Z",
        );
        insert_slice(
            &conn,
            "s-5",
            "proj-a",
            "withdrawn",
            Some("r-3"),
            "claude",
            "2026-01-01T00:00:05Z",
        );
        insert_slice(
            &conn,
            "s-6",
            "proj-untracked",
            "submitted",
            Some("r-9"),
            "claude",
            "2026-01-01T00:00:06Z",
        );

        let single =
            list_submitted_pm_slice_runs_on_conn(&conn, &["proj-a".to_string()]).expect("single");
        assert_eq!(
            single,
            BTreeMap::from([(
                "proj-a".to_string(),
                BTreeMap::from([("r-1".to_string(), "codex".to_string())]),
            )])
        );

        let mut project_ids = Vec::with_capacity(1007);
        for i in 0..1005 {
            project_ids.push(format!("p-{i:04}"));
        }
        project_ids.push("p-0000".to_string());
        project_ids.push("p-1004".to_string());
        insert_slice(
            &conn,
            "c-0",
            "p-0000",
            "submitted",
            Some("run-0"),
            "claude",
            "2026-01-01T00:00:10Z",
        );
        insert_slice(
            &conn,
            "c-500",
            "p-0500",
            "submitted",
            Some("run-500"),
            "codex",
            "2026-01-01T00:00:11Z",
        );
        insert_slice(
            &conn,
            "c-1004",
            "p-1004",
            "submitted",
            Some("run-1004"),
            "gemini",
            "2026-01-01T00:00:12Z",
        );
        insert_slice(
            &conn,
            "c-skip",
            "p-0750",
            "submitting",
            Some("run-skip"),
            "claude",
            "2026-01-01T00:00:13Z",
        );

        let chunked = list_submitted_pm_slice_runs_on_conn(&conn, &project_ids).expect("chunked");
        assert_eq!(
            chunked,
            BTreeMap::from([
                (
                    "p-0000".to_string(),
                    BTreeMap::from([("run-0".to_string(), "claude".to_string())]),
                ),
                (
                    "p-0500".to_string(),
                    BTreeMap::from([("run-500".to_string(), "codex".to_string())]),
                ),
                (
                    "p-1004".to_string(),
                    BTreeMap::from([("run-1004".to_string(), "gemini".to_string())]),
                ),
            ])
        );
    }
}
