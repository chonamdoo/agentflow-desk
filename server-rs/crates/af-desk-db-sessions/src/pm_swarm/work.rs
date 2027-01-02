use std::collections::HashSet;

use serde_json::{Value, json};

use super::*;
use crate::session_read::get_session_on_conn;
use af_desk_db_core::LimitResumeReason;
use af_desk_db_core::UsageInitiatorKind;
use af_desk_db_core::append_event_on_conn;
use af_desk_db_core::models::TURN_STOP_REASON_USER_STOP;
use af_desk_db_core::team_budget::{
    TEAM_BUDGET_SPENT, TEAM_BUDGET_SPENT_MESSAGE, is_key_spent_on_conn, plan_team_key,
};

pub const WORK_REQUEST_PREFIX: &str = "wreq-";
pub const WORK_REQUEST_TURN_FLAG_NAME: &str = "pm_work_req_turn";
pub const WORK_SESSION_PURPOSE: &str = "work_task";
pub const TEAM_COMMAND_TASK_KIND: &str = "team_command";
pub const WORK_RUN_FAILED_SUFFIX: &str = "run_failed";
pub const MCP_ROLE_SESSION_WORK_TASK: &str = "session_work_task";
pub const PAUSED_BY_USER: &str = "user";
pub const PAUSED_BY_RESTART: &str = "server_restarted";
pub const PAUSED_BY_INTERRUPT: &str = "turn_interrupted";
pub const PAUSED_BY_BUDGET: &str = "budget";
pub const START_FAILED: &str = "start_failed";
pub const COMPOSITION_CHANGED: &str = "composition_changed";

const CONTINUE_TEXT: &str = "멈췄던 작업을 이어서 진행해 주세요.";
pub const STOPPED_BEFORE_SEND: &str = "비상 정지 때문에 보내지 않았어요.";
pub const MISSING_FULL_RESULT_BEFORE_SEND: &str =
    "필수 선행 작업의 원문 결과가 없거나 잘려서 보내지 않았어요.";
pub const MAX_EARLIER_RESULT_CHARS: usize = 20_000;
const MAX_REF_CHARS: usize = 64;
const MAX_DEPENDENCIES: usize = 16;
const SEND_SENT: &str = "sent";
const SEND_NOT_SENT: &str = "not_sent";

str_enum!("snake_case" WorkCompletion {
    Checks => "checks",
    HumanChoice => "human_choice",
    HumanApproval => "human_approval",
});

impl WorkCompletion {
    fn executor(self) -> &'static str {
        match self {
            Self::Checks => "af_run",
            Self::HumanChoice | Self::HumanApproval => "desk_session",
        }
    }
}

str_enum!("snake_case" WorkRequestType {
    Result => "result",
    Question => "question",
    Send => "send",
    SendCheck => "send_check",
});

str_enum!("snake_case" WorkRequestPhase {
    Open => "open",
    Approved => "approved",
    Sending => "sending",
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPmWorkTask {
    pub slice: NewPmSwarmSlice,
    pub completion: WorkCompletion,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct PmWorkPlanInput<'a> {
    pub parent_session_id: &'a str,
    pub project_id: &'a str,
    pub plan_id: &'a str,
    pub plan_sha: &'a str,
    pub body_json: &'a str,
    pub tasks: &'a [NewPmWorkTask],
}

impl PmWorkPlanInput<'_> {
    fn reject_reserved_kind(&self) -> Result<(), DbError> {
        if self
            .tasks
            .iter()
            .any(|task| task.kind.as_deref() == Some(TEAM_COMMAND_TASK_KIND))
        {
            return Err(DbError::InvalidInput {
                code: "reserved_task_kind",
                message: "Task kind `team_command` is reserved".to_string(),
            });
        }
        Ok(())
    }

    fn slices(&self) -> Vec<NewPmSwarmSlice> {
        self.tasks.iter().map(|task| task.slice.clone()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkMessage {
    pub key: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkOption {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkRequest {
    pub id: String,
    #[serde(rename = "type")]
    pub request_type: WorkRequestType,
    pub phase: WorkRequestPhase,
    pub title: String,
    pub content: Value,
    pub options: Vec<WorkOption>,
    pub created_at: String,
    #[serde(default)]
    pub turn_id: Option<String>,
    pub approved_epoch: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorkRequest {
    pub request_type: WorkRequestType,
    pub title: String,
    pub body: String,
    pub content: Value,
    pub options: Vec<WorkOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTurn {
    pub id: String,
    pub status: String,
    pub started_at: String,
    pub completed_at: Option<String>,
    pub first_started_at: String,
}

impl WorkTurn {
    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "starting" | "running")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkSessionNotes {
    pub todo_list: Option<Value>,
    pub last_text: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PmAnswerSummary {
    pub count: i64,
    pub latest_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkSendChannel {
    pub connector_id: String,
    pub kind: String,
    pub label: String,
    pub bot_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkOwnerMessage {
    pub text: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkSendOutcome {
    Sent,
    NotSent { reason: String },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmWorkTask {
    pub slice: PmSwarmSlice,
    pub slice_ref: String,
    pub attempt: u32,
    pub completion: WorkCompletion,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub depends_on: Vec<String>,
    pub requires_full_results: Vec<String>,
    pub parent_session_id: String,
    pub session_id: Option<String>,
    pub stopped_at: Option<String>,
    pub stop_reason: Option<String>,
    pub outbox: Vec<WorkMessage>,
    pub request: Option<WorkRequest>,
    pub result: Option<Value>,
    pub accepted_at: Option<String>,
    pub failure_code: Option<String>,
    pub failure_detail: Option<String>,
    pub failure_seen: Option<String>,
    pub plan_approved: bool,
    pub started_at: Option<String>,
    pub turn: Option<WorkTurn>,
    pub owner_message: Option<WorkOwnerMessage>,
}

impl PmWorkTask {
    pub fn runs_in_session(&self) -> bool {
        self.completion != WorkCompletion::Checks
    }

    pub fn is_team_command(&self) -> bool {
        self.kind.as_deref() == Some(TEAM_COMMAND_TASK_KIND)
    }

    pub fn is_start_refused(&self) -> bool {
        self.slice.state == SliceState::Withdrawn
            && !self.runs_in_session()
            && self.failure_code.is_some()
    }

    pub fn is_accepted(&self) -> bool {
        self.accepted_at.is_some()
    }

    pub fn has_active_turn(&self) -> bool {
        self.turn.as_ref().is_some_and(WorkTurn::is_active)
    }

    pub fn open_request(&self) -> Option<&WorkRequest> {
        self.request
            .as_ref()
            .filter(|request| request.phase == WorkRequestPhase::Open)
    }

    pub fn pause(&self) -> Option<&str> {
        let stopped_at = self.stopped_at.as_deref()?;
        let spoken_after = self
            .owner_message
            .as_ref()
            .is_some_and(|message| message.at.as_str() > stopped_at);
        (!spoken_after)
            .then_some(self.stop_reason.as_deref())
            .flatten()
    }

    pub fn is_paused_by_user(&self) -> bool {
        self.pause() == Some(PAUSED_BY_USER)
    }

    fn was_interrupted_unnoticed(&self) -> bool {
        self.runs_in_session()
            && !self.is_accepted()
            && self.request.is_none()
            && self.outbox.is_empty()
            && self.pause().is_none()
            && self
                .turn
                .as_ref()
                .is_some_and(|turn| turn.status == "interrupted")
    }
}

fn require_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn needs_answer() -> DbError {
    conflict(
        "work_request_needs_answer",
        "Work task requests close only with an owner answer on the task session",
    )
}

pub fn refuse_direct_inbox_change<'a>(
    ids: impl IntoIterator<Item = &'a str>,
) -> Result<(), DbError> {
    if ids
        .into_iter()
        .any(|id| id.trim().starts_with(WORK_REQUEST_PREFIX))
    {
        return Err(needs_answer());
    }
    Ok(())
}

fn work_columns() -> String {
    let slice = SLICE_COLUMNS
        .split(", ")
        .map(|column| format!("s.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{slice}, s.completion_kind, s.task_kind, s.title, s.depends_on_json, \
         s.parent_session_id, s.session_id, s.stopped_at, s.stop_reason, s.outbox_json, \
         s.request_json, s.result_json, s.accepted_at, s.failure_code, \
         n.approved_at IS NOT NULL AND n.consumed_at IS NOT NULL, s.started_at, s.failure_seen, n.body_json, \
         s.failure_detail"
    )
}

const WORK_FROM: &str = "FROM pm_swarm_slices s JOIN pm_swarm_notes n \
     ON n.kind = 'plan' AND n.plan_id = s.plan_id AND n.project_id = s.project_id \
     AND n.plan_sha = s.plan_sha WHERE s.parent_session_id IS NOT NULL";

fn json_column<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    idx: usize,
) -> rusqlite::Result<Option<T>> {
    let raw: Option<String> = row.get(idx)?;
    raw.map(|text| serde_json::from_str(&text).map_err(|_| bad_column(idx, &text)))
        .transpose()
}

fn row_to_work_task(row: &Row<'_>) -> rusqlite::Result<PmWorkTask> {
    let slice = row_to_slice(row)?;
    let plan_id = slice.plan_id.as_deref().unwrap_or_default();
    let (slice_ref, attempt) = slice_attempt_for_plan(plan_id, &slice.request_id)
        .map(|(slice_ref, attempt)| (slice_ref.to_string(), attempt))
        .ok_or_else(|| bad_column(10, &slice.request_id))?;
    let mut task = PmWorkTask {
        slice_ref,
        requires_full_results: Vec::new(),
        attempt,
        completion: parse_column(row, 18, WorkCompletion::parse)?,
        kind: row.get(19)?,
        title: row.get(20)?,
        depends_on: json_column(row, 21)?.unwrap_or_default(),
        parent_session_id: row.get(22)?,
        session_id: row.get(23)?,
        stopped_at: row.get(24)?,
        stop_reason: row.get(25)?,
        outbox: json_column(row, 26)?.unwrap_or_default(),
        request: json_column(row, 27)?,
        result: json_column(row, 28)?,
        accepted_at: row.get(29)?,
        failure_code: row.get(30)?,
        failure_detail: row.get(35)?,
        plan_approved: row.get(31)?,
        started_at: row.get(32)?,
        failure_seen: row.get(33)?,
        turn: None,
        owner_message: None,
        slice,
    };
    let plan = row
        .get_ref(34)?
        .as_str()
        .map_err(|_| bad_column(34, "plan"))?;
    if plan.trim() != "{}" {
        task.requires_full_results = parse_requires_full_results(plan, &task)
            .map_err(|_| bad_column(34, "requiresFullResults"))?;
    }
    Ok(task)
}

fn session_is_deleted(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 AND deleted_at IS NOT NULL)",
        [session_id],
        |r| r.get(0),
    )?)
}

pub fn work_session_notes_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<WorkSessionNotes, DbError> {
    if session_is_deleted(conn, session_id)? {
        return Ok(WorkSessionNotes::default());
    }
    let latest = |kind: &str| -> Result<Option<Value>, DbError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT data FROM items WHERE session_id = ?1 AND kind = ?2 \
                 ORDER BY position DESC LIMIT 1",
                params![session_id, kind],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|text| serde_json::from_str(&text).ok()))
    };
    let error = latest("error")?;
    Ok(WorkSessionNotes {
        todo_list: latest("todo_list")?,
        last_text: latest("assistant_message")?
            .as_ref()
            .and_then(|item| require_text(item, "text"))
            .map(str::to_string),
        last_error: error
            .as_ref()
            .and_then(|item| item.get("error"))
            .and_then(|error| require_text(error, "message"))
            .map(str::to_string),
    })
}

fn attach_session_facts(conn: &Connection, task: &mut PmWorkTask) -> Result<(), DbError> {
    let Some(session_id) = task.session_id.as_deref() else {
        return Ok(());
    };
    if session_is_deleted(conn, session_id)? {
        return Ok(());
    }
    task.turn = conn
        .query_row(
            "SELECT id, status, started_at, completed_at, \
             (SELECT MIN(started_at) FROM turns WHERE session_id = ?1) \
             FROM turns WHERE session_id = ?1 \
             ORDER BY status IN ('queued', 'starting', 'running') DESC, \
             started_at DESC, rowid DESC LIMIT 1",
            [session_id],
            |r| {
                Ok(WorkTurn {
                    id: r.get(0)?,
                    status: r.get(1)?,
                    started_at: r.get(2)?,
                    completed_at: r.get(3)?,
                    first_started_at: r.get(4)?,
                })
            },
        )
        .optional()?;
    task.owner_message = conn
        .query_row(
            "SELECT COALESCE(json_extract(data, '$.input.text'), ''), created_at FROM items \
             WHERE session_id = ?1 AND kind = 'user_message' \
             AND json_extract(data, '$.input.origin') = 'owner' \
             ORDER BY position DESC LIMIT 1",
            [session_id],
            |r| {
                Ok(WorkOwnerMessage {
                    text: r.get(0)?,
                    at: r.get(1)?,
                })
            },
        )
        .optional()?;
    Ok(())
}

pub fn pm_work_task_for_session_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<PmWorkTask>, DbError> {
    load_work_task(conn, "session_id", session_id)
}

fn load_work_task(
    conn: &Connection,
    column: &str,
    value: &str,
) -> Result<Option<PmWorkTask>, DbError> {
    let mut task = conn
        .query_row(
            &format!(
                "SELECT {} {WORK_FROM} AND s.{column} = ?1 LIMIT 1",
                work_columns()
            ),
            [value],
            row_to_work_task,
        )
        .optional()?;
    if let Some(task) = task.as_mut() {
        attach_session_facts(conn, task)?;
    }
    Ok(task)
}

pub struct DeleteWork {
    pub own_task: Option<String>,
    pub tasks: Vec<PmWorkTask>,
    pub estop: bool,
    pub estop_epoch: i64,
}

pub fn delete_work_on_conn(conn: &Connection, session_id: &str) -> Result<DeleteWork, DbError> {
    let (parent, own_task) = match load_work_task(conn, "session_id", session_id)? {
        Some(task) => (task.parent_session_id, Some(task.slice.slice_id)),
        None => (session_id.to_string(), None),
    };
    Ok(DeleteWork {
        own_task,
        tasks: list_on_conn(conn, &parent)?,
        estop: af_desk_db_core::is_estop_on_conn(conn)?,
        estop_epoch: af_desk_db_core::estop_epoch_on_conn(conn)?,
    })
}

fn require_work_task(conn: &Connection, task_id: &str) -> Result<PmWorkTask, DbError> {
    load_work_task(conn, "slice_id", task_id)?.ok_or_else(|| DbError::NotFound {
        code: "work_task_not_found",
        message: "Work task not found".to_string(),
    })
}

fn require_session_task(conn: &Connection, session_id: &str) -> Result<PmWorkTask, DbError> {
    load_work_task(conn, "session_id", session_id)?.ok_or_else(|| DbError::NotFound {
        code: "work_task_not_found",
        message: "This session does not run a work task".to_string(),
    })
}

pub fn list_on_conn(
    conn: &Connection,
    parent_session_id: &str,
) -> Result<Vec<PmWorkTask>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {} {WORK_FROM} AND s.parent_session_id = ?1 \
         AND NOT (n.consumed_at IS NOT NULL AND n.approved_at IS NULL) \
         ORDER BY n.created_at ASC, n.rowid ASC, s.rowid ASC",
        work_columns()
    ))?;
    let rows = stmt
        .query_map([parent_session_id], row_to_work_task)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut tasks: Vec<PmWorkTask> = Vec::with_capacity(rows.len());
    for row in rows {
        match tasks
            .iter_mut()
            .find(|task| task.slice.plan_id == row.slice.plan_id && task.slice_ref == row.slice_ref)
        {
            Some(earlier) => *earlier = row,
            None => tasks.push(row),
        }
    }
    for task in &mut tasks {
        attach_session_facts(conn, task)?;
    }
    Ok(tasks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalReach {
    ThisTask,
    WaitingTasks,
}

fn withdraw_waiting_on_conn(conn: &Connection, refused: &PmWorkTask) -> Result<(), DbError> {
    let siblings = list_on_conn(conn, &refused.parent_session_id)?;
    let mut over = HashSet::from([refused.slice_ref.clone()]);
    loop {
        let next: Vec<&PmWorkTask> = siblings
            .iter()
            .filter(|other| {
                other.slice.plan_id == refused.slice.plan_id
                    && !over.contains(&other.slice_ref)
                    && other.depends_on.iter().any(|needed| over.contains(needed))
            })
            .collect();
        if next.is_empty() {
            return Ok(());
        }
        for other in next {
            over.insert(other.slice_ref.clone());
            if other.slice.state == SliceState::Approved {
                transition_slice_on_conn(
                    conn,
                    &other.slice.slice_id,
                    SliceState::Approved,
                    SliceState::Withdrawn,
                )?;
            }
        }
    }
}

fn check_parent_on_conn(
    conn: &Connection,
    project_id: &str,
    parent_session_id: &str,
    allow_archived: bool,
) -> Result<(), DbError> {
    let matches: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 AND project_id = ?2 \
         AND role = 'pm' AND deleted_at IS NULL AND (?3 OR archived_at IS NULL))",
        params![parent_session_id, project_id, allow_archived],
        |r| r.get(0),
    )?;
    if matches {
        Ok(())
    } else {
        Err(conflict(
            "parent_session_mismatch",
            "The parent must be an open PM session of the same project",
        ))
    }
}

fn write_plan_columns(
    conn: &Connection,
    parent_session_id: &str,
    tasks: &[NewPmWorkTask],
) -> Result<(), DbError> {
    for task in tasks {
        let plan_id = task.slice.plan_id.as_deref().unwrap_or_default();
        let team_key = plan_key_on_conn(conn, plan_id)?;
        conn.execute(
            "UPDATE pm_swarm_slices SET executor = ?2, completion_kind = ?3, task_kind = ?4, \
             title = ?5, depends_on_json = ?6, parent_session_id = ?7, wake_seen = '[]', \
             team_key = ?8 WHERE slice_id = ?1",
            params![
                task.slice.slice_id,
                task.completion.executor(),
                task.completion.as_str(),
                task.kind,
                task.title,
                serde_json::to_string(&task.depends_on)?,
                parent_session_id,
                team_key,
            ],
        )?;
    }
    Ok(())
}

fn plan_key_on_conn(conn: &Connection, plan_id: &str) -> Result<String, DbError> {
    let latest: Option<String> = conn
        .query_row(
            "SELECT team_key FROM pm_swarm_slices WHERE plan_id = ?1 AND team_key IS NOT NULL \
             ORDER BY accepted_at IS NULL DESC, rowid DESC LIMIT 1",
            [plan_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(latest.unwrap_or_else(|| plan_team_key(plan_id)))
}

pub fn pause_spent_team_on_conn(conn: &Connection, team_key: &str) -> Result<usize, DbError> {
    let now = now_iso();
    Ok(conn.execute(
        "UPDATE pm_swarm_slices SET stopped_at = ?2, stop_reason = ?3, updated_at = ?2 \
         WHERE team_key = ?1 AND accepted_at IS NULL AND request_json IS NULL \
           AND COALESCE(stop_reason, '') NOT IN (?3, ?4) \
           AND (state = 'approved' OR (session_id IS NOT NULL AND state <> 'withdrawn'))",
        params![team_key, now, PAUSED_BY_BUDGET, PAUSED_BY_USER],
    )?)
}

pub fn renew_spent_plan_team_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let Some(task) = load_work_task(conn, "session_id", session_id)? else {
        return Ok(false);
    };
    renew_spent_team_of_task(conn, &task)
}

fn renew_spent_team_of_task(conn: &Connection, task: &PmWorkTask) -> Result<bool, DbError> {
    let (Some(key), Some(plan_id)) = (
        team_key_of_slice(conn, &task.slice.slice_id)?,
        task.slice.plan_id.as_deref(),
    ) else {
        return Ok(false);
    };
    if !is_key_spent_on_conn(conn, &key)? {
        return Ok(false);
    }
    let paused: Vec<PmWorkTask> = list_on_conn(conn, &task.parent_session_id)?
        .into_iter()
        .filter(|other| {
            other.slice.plan_id == task.slice.plan_id
                && other.slice.slice_id != task.slice.slice_id
                && other.stop_reason.as_deref() == Some(PAUSED_BY_BUDGET)
        })
        .collect();
    conn.execute(
        "UPDATE pm_swarm_slices SET team_key = ?2, \
           stopped_at = CASE WHEN stop_reason = ?3 THEN NULL ELSE stopped_at END, \
           stop_reason = CASE WHEN stop_reason = ?3 THEN NULL ELSE stop_reason END \
         WHERE team_key = ?1 AND accepted_at IS NULL",
        params![
            key,
            format!("{}:{}", plan_team_key(plan_id), af_desk_db_core::new_uuid()),
            PAUSED_BY_BUDGET
        ],
    )?;
    for other in paused {
        let was_cut = other.turn.as_ref().is_some_and(|turn| {
            matches!(turn.status.as_str(), "interrupted" | "running" | "starting")
        });
        if was_cut && other.outbox.is_empty() {
            push_message(conn, &other, CONTINUE_TEXT.to_string())?;
        }
    }
    Ok(true)
}

fn is_task_team_spent(conn: &Connection, task: &PmWorkTask) -> Result<bool, DbError> {
    match team_key_of_slice(conn, &task.slice.slice_id)? {
        Some(key) => is_key_spent_on_conn(conn, &key),
        None => Ok(false),
    }
}

fn push_answer(conn: &Connection, task: &PmWorkTask, text: String) -> Result<(), DbError> {
    renew_spent_team_of_task(conn, task)?;
    push_message(conn, task, text)
}

fn team_key_of_slice(conn: &Connection, slice_id: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT team_key FROM pm_swarm_slices WHERE slice_id = ?1",
            [slice_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

pub(super) fn copy_plan_columns_on_conn(
    conn: &Connection,
    plan_id: &str,
    created: &PmSwarmSlice,
) -> Result<(), DbError> {
    let Some(slice_ref) = slice_ref_for_plan(plan_id, &created.request_id) else {
        return Ok(());
    };
    let mut stmt = conn.prepare(
        "SELECT slice_id, request_id FROM pm_swarm_slices \
         WHERE plan_id = ?1 AND slice_id <> ?2 ORDER BY rowid DESC",
    )?;
    let earlier = stmt
        .query_map(params![plan_id, created.slice_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let Some((from, _)) = earlier
        .into_iter()
        .find(|(_, request_id)| slice_ref_for_plan(plan_id, request_id) == Some(slice_ref))
    else {
        return Ok(());
    };
    conn.execute(
        "UPDATE pm_swarm_slices SET (executor, completion_kind, task_kind, title, \
         depends_on_json, parent_session_id, wake_seen, team_key) = (SELECT executor, \
         completion_kind, task_kind, title, depends_on_json, parent_session_id, '[]', team_key \
         FROM pm_swarm_slices WHERE slice_id = ?2) \
         WHERE slice_id = ?1",
        params![created.slice_id, from],
    )?;
    Ok(())
}

pub(super) fn refuse_plain_claim_on_conn(conn: &Connection, slice_id: &str) -> Result<(), DbError> {
    let is_work_task: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pm_swarm_slices \
         WHERE slice_id = ?1 AND parent_session_id IS NOT NULL)",
        [slice_id],
        |r| r.get(0),
    )?;
    if is_work_task {
        return Err(conflict(
            "work_task_claim_required",
            "Work tasks start only through their own order and pause checks",
        ));
    }
    Ok(())
}

fn check_place_on_conn(conn: &Connection, task: &PmWorkTask) -> Result<(), DbError> {
    let (project_archived, session_archived): (bool, bool) = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND archived_at IS NOT NULL), \
         EXISTS(SELECT 1 FROM sessions WHERE id = ?2 AND archived_at IS NOT NULL)",
        params![task.slice.project_id, task.session_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if project_archived {
        return Err(conflict(
            "project_archived",
            "The project of this work task is archived",
        ));
    }
    if session_archived {
        return Err(conflict(
            "work_session_archived",
            "The session of this work task is archived. Restore it first",
        ));
    }
    Ok(())
}

pub fn is_work_task_closed_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let Some(task) = load_work_task(conn, "session_id", session_id)? else {
        return Ok(false);
    };
    let is_project_removed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND archived_at IS NOT NULL)",
        [&task.slice.project_id],
        |r| r.get(0),
    )?;
    Ok(is_project_removed
        || task.pause().is_some()
        || task.is_accepted()
        || task.slice.state == SliceState::Withdrawn
        || attempts::is_prior_work_attempt_on_conn(conn, session_id)?)
}

pub fn chosen_work_result_content(result: &Value) -> Option<&str> {
    let content = result.get("content")?;
    let chosen = result.pointer("/choice/id").and_then(Value::as_str);
    match (chosen, content.get("options").and_then(Value::as_array)) {
        (Some(chosen), Some(options)) => options
            .iter()
            .find(|option| option["id"] == chosen)
            .and_then(|option| option["content"].as_str()),
        _ => content.get("content").and_then(Value::as_str),
    }
}

pub fn accepted_work_result_content(task: &PmWorkTask) -> Option<&str> {
    if !task.runs_in_session()
        || !task.plan_approved
        || !task.is_accepted()
        || task.slice.state == SliceState::Withdrawn
    {
        return None;
    }
    let result = task.result.as_ref()?;
    match result.get("type").and_then(Value::as_str) {
        Some("result") => match task.completion {
            WorkCompletion::HumanChoice => {
                let chosen = result.pointer("/choice/id").and_then(Value::as_str)?;
                let options = result
                    .pointer("/content/options")
                    .and_then(Value::as_array)?;
                options
                    .iter()
                    .find(|option| option.get("id").and_then(Value::as_str) == Some(chosen))
                    .and_then(|option| option.get("content").and_then(Value::as_str))
            }
            WorkCompletion::HumanApproval if result["choice"].is_null() => {
                result.pointer("/content/content").and_then(Value::as_str)
            }
            _ => None,
        },
        Some("send" | "send_check") if result["choice"].is_null() => {
            result.pointer("/content/body").and_then(Value::as_str)
        }
        _ => None,
    }
}

pub fn has_untruncated_work_result(task: &PmWorkTask) -> bool {
    let Some(raw) = accepted_work_result_content(task) else {
        return false;
    };
    !raw.trim().is_empty() && raw.char_indices().nth(MAX_EARLIER_RESULT_CHARS).is_none()
}

fn missing_full_result_error() -> DbError {
    conflict(
        "task_dependency_waiting",
        "A required full result from an earlier work task is missing or truncated",
    )
}

fn invalid_plan_error(message: &str) -> DbError {
    conflict("invalid_plan", message)
}

fn parse_requires_full_results(body_json: &str, task: &PmWorkTask) -> Result<Vec<String>, DbError> {
    let body: Value = serde_json::from_str(body_json)
        .map_err(|_| invalid_plan_error("Stored plan JSON is invalid"))?;
    let Some(slices_value) = body.get("slices") else {
        return Ok(Vec::new());
    };
    let slices = slices_value
        .as_array()
        .ok_or_else(|| invalid_plan_error("Stored plan `slices` must be an array"))?;
    let planned = slices
        .iter()
        .find(|entry| entry.get("ref").and_then(Value::as_str) == Some(task.slice_ref.as_str()))
        .ok_or_else(|| invalid_plan_error("Stored plan is missing the work task slice"))?;
    let Some(raw_required) = planned.get("requiresFullResults") else {
        return Ok(Vec::new());
    };
    if !task.runs_in_session() {
        return Err(invalid_plan_error(
            "`requiresFullResults` is only supported for human_choice or human_approval tasks",
        ));
    }
    let items = raw_required
        .as_array()
        .filter(|items| items.len() <= MAX_DEPENDENCIES)
        .ok_or_else(|| {
            invalid_plan_error("Stored `requiresFullResults` must be a short array of slice refs")
        })?;
    let mut seen = HashSet::with_capacity(items.len());
    let mut required = Vec::with_capacity(items.len());
    for item in items {
        let reference = item
            .as_str()
            .map(str::trim)
            .filter(|text| {
                !text.is_empty()
                    && text.chars().count() <= MAX_REF_CHARS
                    && !text.chars().any(char::is_control)
            })
            .ok_or_else(|| {
                invalid_plan_error("Stored `requiresFullResults` contains an invalid slice ref")
            })?;
        if !seen.insert(reference.to_string()) {
            return Err(invalid_plan_error(
                "Stored `requiresFullResults` contains duplicate slice refs",
            ));
        }
        if !task.depends_on.iter().any(|dep| dep == reference) {
            return Err(invalid_plan_error(
                "Stored `requiresFullResults` must be a subset of `dependsOn`",
            ));
        }
        required.push(reference.to_string());
    }
    Ok(required)
}

fn missing_full_results_on_conn(
    conn: &Connection,
    task: &PmWorkTask,
) -> Result<Vec<String>, DbError> {
    if !task.runs_in_session() || task.requires_full_results.is_empty() {
        return Ok(Vec::new());
    }
    let siblings = list_on_conn(conn, &task.parent_session_id)?;
    Ok(task
        .requires_full_results
        .iter()
        .filter(|needed| {
            !siblings.iter().any(|other| {
                other.slice.plan_id == task.slice.plan_id
                    && other.slice.project_id == task.slice.project_id
                    && other.slice.plan_sha == task.slice.plan_sha
                    && &other.slice_ref == *needed
                    && has_untruncated_work_result(other)
            })
        })
        .cloned()
        .collect())
}

fn check_startable(
    conn: &Connection,
    task: &PmWorkTask,
    done_checks: &[String],
) -> Result<(), DbError> {
    if task.pause().is_some() {
        return Err(conflict("task_paused", "The work task is paused"));
    }
    if is_task_team_spent(conn, task)? {
        return Err(conflict(TEAM_BUDGET_SPENT, TEAM_BUDGET_SPENT_MESSAGE));
    }
    check_place_on_conn(conn, task)?;
    let siblings = list_on_conn(conn, &task.parent_session_id)?;
    let waiting = task.depends_on.iter().any(|needed| {
        !siblings.iter().any(|other| {
            other.slice.plan_id == task.slice.plan_id
                && other.slice.project_id == task.slice.project_id
                && other.slice.plan_sha == task.slice.plan_sha
                && other.slice_ref == *needed
                && (other.is_accepted()
                    || (other.completion == WorkCompletion::Checks
                        && done_checks.contains(&other.slice.slice_id)))
        })
    });
    if waiting {
        return Err(conflict(
            "task_dependency_waiting",
            "An earlier work task is not complete",
        ));
    }
    if !missing_full_results_on_conn(conn, task)?.is_empty() {
        return Err(missing_full_result_error());
    }
    Ok(())
}

fn store_outbox(conn: &Connection, task_id: &str, outbox: &[WorkMessage]) -> Result<(), DbError> {
    let raw = (!outbox.is_empty())
        .then(|| serde_json::to_string(outbox))
        .transpose()?;
    conn.execute(
        "UPDATE pm_swarm_slices SET outbox_json = ?2, updated_at = ?3 WHERE slice_id = ?1",
        params![task_id, raw, now_iso()],
    )?;
    Ok(())
}

fn push_message(conn: &Connection, task: &PmWorkTask, text: String) -> Result<(), DbError> {
    let mut outbox = task.outbox.clone();
    outbox.push(WorkMessage {
        key: format!("work-message-{}", Uuid::new_v4()),
        text,
    });
    store_outbox(conn, &task.slice.slice_id, &outbox)?;
    conn.execute(
        "UPDATE pm_swarm_slices SET stopped_at = NULL, stop_reason = NULL \
         WHERE slice_id = ?1 AND stop_reason IS NOT NULL AND stop_reason <> ?2",
        params![task.slice.slice_id, PAUSED_BY_USER],
    )?;
    Ok(())
}

fn store_request(
    conn: &Connection,
    task_id: &str,
    request: Option<&WorkRequest>,
) -> Result<(), DbError> {
    let raw = request.map(serde_json::to_string).transpose()?;
    conn.execute(
        "UPDATE pm_swarm_slices SET request_json = ?2, updated_at = ?3 WHERE slice_id = ?1",
        params![task_id, raw, now_iso()],
    )?;
    Ok(())
}

fn accept(conn: &Connection, task: &PmWorkTask, result: &Value) -> Result<(), DbError> {
    let changed = conn.execute(
        "UPDATE pm_swarm_slices SET accepted_at = ?2, result_json = ?3, request_json = NULL, \
         outbox_json = NULL, stopped_at = NULL, stop_reason = NULL, failure_code = NULL, \
         updated_at = ?2 WHERE slice_id = ?1 AND accepted_at IS NULL \
         AND state = 'submitted' AND executor = 'desk_session'",
        params![
            task.slice.slice_id,
            now_iso(),
            serde_json::to_string(result)?
        ],
    )?;
    if changed == 1 {
        Ok(())
    } else {
        Err(conflict(
            "task_already_done",
            "The work task is already complete",
        ))
    }
}

fn close_inbox_row(
    conn: &Connection,
    request_id: &str,
    resolution: &Value,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<(), DbError> {
    let now = now_iso();
    conn.execute(
        "UPDATE inbox_items SET status = 'dismissed', resolution = ?2, resolved_at = ?3, \
         updated_at = ?3 WHERE id = ?1 AND status = 'open'",
        params![request_id, resolution.to_string(), now],
    )?;
    let item = get_inbox(conn, request_id)?;
    append_event_on_conn(
        conn,
        None,
        "inbox.updated",
        &json!({ "id": request_id, "status": "dismissed", "item": item }),
    )?;
    Ok(())
}

fn open_request_on_conn(
    conn: &Connection,
    task: &PmWorkTask,
    input: &NewWorkRequest,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<WorkRequest, DbError> {
    let session_id = task
        .session_id
        .as_deref()
        .ok_or_else(|| conflict("work_task_not_started", "The work task has no session"))?;
    let session = get_session_on_conn(conn, session_id)?;
    let request = WorkRequest {
        id: format!("{WORK_REQUEST_PREFIX}{}", Uuid::new_v4()),
        request_type: input.request_type,
        phase: WorkRequestPhase::Open,
        title: input.title.clone(),
        content: input.content.clone(),
        options: input.options.clone(),
        created_at: now_iso(),
        turn_id: running_turn_id(conn, session_id)?,
        approved_epoch: None,
    };
    store_request(conn, &task.slice.slice_id, Some(&request))?;
    if matches!(
        request.request_type,
        WorkRequestType::Result | WorkRequestType::Question | WorkRequestType::Send
    ) && let Some(turn_id) = request.turn_id.as_deref()
    {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, '1', ?2) \
             ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = excluded.updated_at",
            params![
                work_request_turn_flag_key(session_id, turn_id),
                request.created_at
            ],
        )?;
    }
    conn.execute(
        "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, \
         session_id, thread_id, request_id, attempts, created_at, updated_at) \
         VALUES (?1, ?2, 'open', 'high', 'needs_you', ?3, ?4, ?5, ?6, ?7, ?1, 1, ?8, ?8)",
        params![
            request.id,
            inbox_kind(task.completion, input.request_type),
            input.title,
            input.body,
            task.slice.project_id,
            session_id,
            session.root_thread_id,
            request.created_at,
        ],
    )?;
    let item = get_inbox(conn, &request.id)?;
    append_event_on_conn(conn, None, "inbox.created", &json!({ "item": item }))?;
    Ok(request)
}

fn running_turn_id(conn: &Connection, session_id: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting') \
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn work_request_turn_flag_key(session_id: &str, turn_id: &str) -> String {
    format!("{WORK_REQUEST_TURN_FLAG_NAME}:{session_id}:{turn_id}")
}

pub fn clear_work_request_turn_flag_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [work_request_turn_flag_key(session_id, turn_id)],
    )?;
    Ok(())
}

pub fn clear_session_work_request_turn_flags_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags WHERE key >= ?1 AND key < ?2",
        [
            format!("{WORK_REQUEST_TURN_FLAG_NAME}:{session_id}:"),
            format!("{WORK_REQUEST_TURN_FLAG_NAME}:{session_id};"),
        ],
    )?;
    Ok(())
}

pub fn clear_all_work_request_turn_flags_on_conn(conn: &Connection) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags WHERE key >= ?1 AND key < ?2",
        [
            format!("{WORK_REQUEST_TURN_FLAG_NAME}:"),
            format!("{WORK_REQUEST_TURN_FLAG_NAME};"),
        ],
    )?;
    Ok(())
}

pub fn has_pm_work_request_for_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1 AND value = '1')",
        [work_request_turn_flag_key(session_id, turn_id)],
        |r| r.get(0),
    )?)
}

pub fn withdraw_requests_of_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<(), DbError> {
    let Some(task) = pm_work_task_for_session_on_conn(conn, session_id)? else {
        return Ok(());
    };
    clear_work_request_turn_flag_on_conn(conn, session_id, turn_id)?;
    let Some(request) = task.open_request().filter(|request| {
        matches!(
            request.request_type,
            WorkRequestType::Result | WorkRequestType::Send
        ) && request.turn_id.as_deref() == Some(turn_id)
    }) else {
        return Ok(());
    };
    store_request(conn, &task.slice.slice_id, None)?;
    close_inbox_row(
        conn,
        &request.id,
        &json!({ "kind": "team_result_missing" }),
        get_inbox,
    )
}

pub fn withdraw_requests_of_cut_teams_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<(), DbError> {
    let cut = conn
        .prepare(
            "SELECT t.session_id, t.id FROM pm_swarm_slices s \
             JOIN turns t ON t.session_id = s.session_id \
               AND t.id = json_extract(s.request_json, '$.turnId') \
             WHERE t.status IN ('failed', 'interrupted') AND (?1 IS NULL OR s.session_id = ?1) \
               AND EXISTS(SELECT 1 FROM items i WHERE i.session_id = t.session_id \
                          AND i.turn_id = t.id AND i.kind = 'subagent')",
        )?
        .query_map([session_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (session_id, turn_id) in cut {
        withdraw_requests_of_turn_on_conn(conn, &session_id, &turn_id, get_inbox)?;
    }
    Ok(())
}

fn require_team_at_rest(
    conn: &Connection,
    task: &PmWorkTask,
    request: &WorkRequest,
) -> Result<(), DbError> {
    let team_still_works: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns t JOIN items i \
           ON i.session_id = t.session_id AND i.turn_id = t.id AND i.kind = 'subagent' \
         WHERE t.session_id = ?1 AND t.id = ?2 AND t.status IN ('running', 'starting'))",
        params![task.session_id, request.turn_id],
        |r| r.get(0),
    )?;
    if team_still_works {
        return Err(conflict(
            "team_still_working",
            "팀이 아직 일하고 있어요. 팀이 끝난 뒤 승인해 주세요.",
        ));
    }
    Ok(())
}

fn inbox_kind(completion: WorkCompletion, request_type: WorkRequestType) -> &'static str {
    match request_type {
        WorkRequestType::Send => "approval",
        WorkRequestType::Result if completion == WorkCompletion::HumanApproval => "approval",
        WorkRequestType::Result | WorkRequestType::Question | WorkRequestType::SendCheck => {
            "question"
        }
    }
}

pub fn work_request_questions_on_conn(
    conn: &Connection,
    request_id: &str,
) -> Result<Option<Vec<Value>>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT request_json FROM pm_swarm_slices \
             WHERE json_extract(request_json, '$.id') = ?1 LIMIT 1",
            [request_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(request) = raw
        .map(|text| serde_json::from_str::<WorkRequest>(&text))
        .transpose()?
    else {
        return Ok(None);
    };
    let options: Vec<Value> = request
        .options
        .iter()
        .map(|option| json!({ "id": option.id, "label": option.title }))
        .collect();
    let (id, free_text) = match request.request_type {
        WorkRequestType::Question => ("answer", true),
        WorkRequestType::Result | WorkRequestType::SendCheck => ("choice", false),
        WorkRequestType::Send => return Ok(None),
    };
    Ok(Some(vec![json!({
        "id": id,
        "question": request.title,
        "options": options,
        "multiSelect": false,
        "allowFreeText": free_text,
    })]))
}

enum WorkAnswer<'a> {
    Choice(&'a str),
    Feedback(&'a str),
    Text(&'a str),
    Allow,
    Deny(Option<&'a str>),
}

fn invalid_answer(message: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_question_answer",
        message: message.to_string(),
    }
}

fn read_answer(response: &Value) -> Result<WorkAnswer<'_>, DbError> {
    match response.get("kind").and_then(Value::as_str) {
        Some("approval") => match response.get("decision").and_then(Value::as_str) {
            Some("allow_once") => Ok(WorkAnswer::Allow),
            Some("deny") => Ok(WorkAnswer::Deny(require_text(response, "message"))),
            _ => Err(needs_answer()),
        },
        Some("answer") => {
            let single = response
                .get("answers")
                .and_then(Value::as_object)
                .filter(|answers| answers.len() == 1)
                .and_then(|answers| answers.iter().next())
                .and_then(|(key, values)| {
                    let values = values.as_array().filter(|values| values.len() == 1)?;
                    let text = values.first()?.as_str()?.trim();
                    (!text.is_empty()).then_some((key.as_str(), text))
                });
            match single {
                Some(("choice", text)) => Ok(WorkAnswer::Choice(text)),
                Some(("feedback", text)) => Ok(WorkAnswer::Feedback(text)),
                Some(("answer", text)) => Ok(WorkAnswer::Text(text)),
                _ => Err(invalid_answer(
                    "Answer exactly one of choice, feedback, or answer",
                )),
            }
        }
        _ => Err(needs_answer()),
    }
}

fn accepted_result(request: &WorkRequest, choice: Option<&WorkOption>) -> Value {
    json!({
        "type": request.request_type.as_str(),
        "title": request.title,
        "content": request.content,
        "choice": choice,
    })
}

pub fn apply_work_answer_on_conn(
    conn: &Connection,
    session_id: &str,
    request_id: &str,
    response: &Value,
) -> Result<(), DbError> {
    let task = require_session_task(conn, session_id)?;
    let task_id = task.slice.slice_id.as_str();
    let request = task
        .open_request()
        .filter(|request| request.id == request_id)
        .cloned()
        .ok_or_else(|| {
            conflict(
                "request_already_settled",
                "The work task request is no longer open",
            )
        })?;
    let answer = read_answer(response)?;
    if matches!(
        (request.request_type, &answer),
        (
            WorkRequestType::Result,
            WorkAnswer::Choice(_) | WorkAnswer::Allow
        ) | (WorkRequestType::Send, WorkAnswer::Allow)
    ) {
        require_team_at_rest(conn, &task, &request)?;
    }
    match (request.request_type, answer) {
        (WorkRequestType::Result, WorkAnswer::Choice(choice))
            if task.completion == WorkCompletion::HumanChoice =>
        {
            if !missing_full_results_on_conn(conn, &task)?.is_empty() {
                return Err(missing_full_result_error());
            }
            let option = request
                .options
                .iter()
                .find(|option| option.id == choice)
                .ok_or_else(|| invalid_answer("The choice is not one of the offered results"))?;
            accept(conn, &task, &accepted_result(&request, Some(option)))
        }
        (WorkRequestType::Result, WorkAnswer::Allow)
            if task.completion == WorkCompletion::HumanApproval =>
        {
            if !missing_full_results_on_conn(conn, &task)?.is_empty() {
                return Err(missing_full_result_error());
            }
            accept(conn, &task, &accepted_result(&request, None))
        }
        (WorkRequestType::Result, WorkAnswer::Feedback(text))
            if task.completion == WorkCompletion::HumanChoice =>
        {
            store_request(conn, task_id, None)?;
            push_answer(
                conn,
                &task,
                format!("결과를 고쳐 주세요. 사용자의 말:\n{text}"),
            )
        }
        (WorkRequestType::Result, WorkAnswer::Deny(message)) => {
            store_request(conn, task_id, None)?;
            push_answer(
                conn,
                &task,
                match message {
                    Some(text) => format!("결과를 승인하지 않았어요. 사용자의 말:\n{text}"),
                    None => "결과를 승인하지 않았어요. 무엇을 고칠지 물어봐 주세요.".to_string(),
                },
            )
        }
        (WorkRequestType::Question, WorkAnswer::Text(text)) => {
            store_request(conn, task_id, None)?;
            let shown = request
                .options
                .iter()
                .find(|option| option.id == text)
                .map_or(text, |option| option.title.as_str());
            push_answer(
                conn,
                &task,
                format!("질문: {}\n사용자의 답: {shown}", request.title),
            )
        }
        (WorkRequestType::Send, WorkAnswer::Allow) => {
            if is_estop_on_conn(conn)? {
                return Err(conflict("estop_active", "Nara emergency stop is active"));
            }
            if !missing_full_results_on_conn(conn, &task)?.is_empty() {
                return Err(missing_full_result_error());
            }
            let approved = WorkRequest {
                phase: WorkRequestPhase::Approved,
                approved_epoch: Some(estop_epoch_on_conn(conn)?),
                ..request
            };
            store_request(conn, task_id, Some(&approved))
        }
        (WorkRequestType::Send, WorkAnswer::Deny(message)) => {
            store_request(conn, task_id, None)?;
            push_answer(
                conn,
                &task,
                match message {
                    Some(text) => format!("발송을 승인하지 않았어요. 사용자의 말:\n{text}"),
                    None => "발송을 승인하지 않았어요. 보내지 마세요.".to_string(),
                },
            )
        }
        (WorkRequestType::SendCheck, WorkAnswer::Choice(SEND_SENT)) => {
            accept(conn, &task, &accepted_result(&request, None))
        }
        (WorkRequestType::SendCheck, WorkAnswer::Choice(SEND_NOT_SENT)) => {
            store_request(conn, task_id, None)?;
            push_answer(
                conn,
                &task,
                "사용자가 확인했어요. 발송은 되지 않았어요. 다시 보내려면 승인을 새로 요청하세요."
                    .to_string(),
            )
        }
        _ => Err(invalid_answer("This request does not accept that answer")),
    }
}

fn finish_send_on_conn(
    conn: &Connection,
    task: &PmWorkTask,
    outcome: &WorkSendOutcome,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<(), DbError> {
    let request = task
        .request
        .as_ref()
        .filter(|request| {
            request.request_type == WorkRequestType::Send && request.phase != WorkRequestPhase::Open
        })
        .ok_or_else(|| conflict("send_not_approved", "No approved send is waiting"))?;
    match outcome {
        WorkSendOutcome::Sent => accept(conn, task, &accepted_result(request, None)),
        WorkSendOutcome::NotSent { reason } => {
            store_request(conn, &task.slice.slice_id, None)?;
            push_message(
                conn,
                task,
                format!("발송하지 못했어요. 이유: {reason}\n다시 보내려면 승인을 새로 요청하세요."),
            )
        }
        WorkSendOutcome::Unknown => open_request_on_conn(
            conn,
            task,
            &NewWorkRequest {
                request_type: WorkRequestType::SendCheck,
                title: format!("보냈는지 확인해 주세요: {}", request.title),
                body: "발송 결과를 확인하지 못했어요. 다시 보내지 않고 기다리고 있어요."
                    .to_string(),
                content: request.content.clone(),
                options: vec![
                    WorkOption {
                        id: SEND_SENT.to_string(),
                        title: "보내졌어요".to_string(),
                    },
                    WorkOption {
                        id: SEND_NOT_SENT.to_string(),
                        title: "보내지지 않았어요".to_string(),
                    },
                ],
            },
            get_inbox,
        )
        .map(|_| ()),
    }
}

fn require_manual_resume(conn: &Connection, task_id: &str) -> Result<PmWorkTask, DbError> {
    let task = require_resumable(conn, task_id)?;
    let open: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 AND archived_at IS NULL AND status <> 'archived' AND deleted_at IS NULL)",
        [&task.parent_session_id],
        |row| row.get(0),
    )?;
    if !open {
        return Err(conflict(
            "work_task_not_resumable",
            "The parent conversation is archived or unavailable",
        ));
    }
    Ok(task)
}

fn require_resumable(conn: &Connection, task_id: &str) -> Result<PmWorkTask, DbError> {
    let task = require_work_task(conn, task_id)?;
    ensure_unfinished(&task)?;
    if is_estop_on_conn(conn)? {
        return Err(conflict("estop_active", "Nara emergency stop is active"));
    }
    check_place_on_conn(conn, &task)?;
    if !missing_full_results_on_conn(conn, &task)?.is_empty() {
        return Err(missing_full_result_error());
    }
    Ok(task)
}

fn ensure_unfinished(task: &PmWorkTask) -> Result<(), DbError> {
    if task.is_accepted() {
        return Err(conflict(
            "task_already_done",
            "The work task is already complete",
        ));
    }
    if !task.plan_approved || task.slice.state == SliceState::Withdrawn {
        return Err(conflict(
            "work_task_not_running",
            "The work task is not part of an approved plan",
        ));
    }
    Ok(())
}

fn mark_paused(conn: &Connection, task_id: &str, at: &str, reason: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE pm_swarm_slices SET stopped_at = ?2, stop_reason = ?3, updated_at = ?4 \
         WHERE slice_id = ?1",
        params![task_id, at, reason, now_iso()],
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRunStop {
    pub task_id: String,
    stopped_at: String,
    was: (Option<String>, Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedPmStop {
    pub parent_turns: Vec<String>,
    pub runs: Vec<RecordedRunStop>,
}

pub fn clear_auto_pause_for_session_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    let Some(task) = load_work_task(conn, "session_id", session_id)? else {
        return Ok(false);
    };
    if !task.plan_approved || task.is_accepted() || task.slice.state == SliceState::Withdrawn {
        return Ok(false);
    }
    if attempts::is_prior_work_attempt_on_conn(conn, session_id)? {
        return Ok(false);
    }
    let updated = conn.execute(
        "UPDATE pm_swarm_slices SET stopped_at = NULL, stop_reason = NULL \
         WHERE slice_id = ?1 AND accepted_at IS NULL AND state <> 'withdrawn' \
         AND stop_reason IS NOT NULL AND stop_reason <> ?2",
        params![task.slice.slice_id, PAUSED_BY_USER],
    )?;
    Ok(updated > 0)
}

pub fn revoke_session_work_task_tokens_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE mcp_tokens SET revoked_at = ?1 \
         WHERE role = ?2 AND session_id = ?3 AND revoked_at IS NULL",
        params![now_iso(), MCP_ROLE_SESSION_WORK_TASK, session_id],
    )?)
}

fn is_work_task_token_active_on_conn(
    conn: &Connection,
    token_hash: &str,
    session_id: &str,
) -> Result<bool, DbError> {
    let active: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM mcp_tokens \
             WHERE token_hash = ?1 AND role = ?2 AND session_id = ?3 AND revoked_at IS NULL \
             LIMIT 1",
            params![token_hash, MCP_ROLE_SESSION_WORK_TASK, session_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(active.is_some())
}

fn unfinished_session_tasks(conn: &Connection) -> Result<Vec<PmWorkTask>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {} {WORK_FROM} AND s.session_id IS NOT NULL AND s.accepted_at IS NULL \
         ORDER BY s.rowid ASC",
        work_columns()
    ))?;
    let mut tasks = stmt
        .query_map([], row_to_work_task)?
        .collect::<Result<Vec<_>, _>>()?;
    for task in &mut tasks {
        attach_session_facts(conn, task)?;
    }
    Ok(tasks)
}

pub type CreateSessionWithDataDirFn =
    fn(
        &Connection,
        &Value,
        Option<&std::path::Path>,
        UsageInitiatorKind,
    ) -> Result<(af_desk_db_core::models::SessionRecord, i64), DbError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PmWorkParentTarget {
    Live(String),
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmWorkRunFailedItem {
    pub project_id: String,
    pub task_id: String,
    pub title: String,
    pub parent_session_id: String,
    pub run_id: Option<String>,
    pub reason: String,
    pub token: String,
    pub attempt: u32,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRunFailedTarget {
    pub raw_id: String,
    pub project_id: String,
    pub task_id: String,
}

pub fn work_run_failed_inbox_id(project_id: &str, task_id: &str) -> String {
    format!("af:{project_id}:{task_id}:{WORK_RUN_FAILED_SUFFIX}")
}

pub fn parse_work_run_failed_inbox_id(id: &str) -> Option<(&str, &str)> {
    let body = id
        .strip_prefix("af:")?
        .strip_suffix(&format!(":{WORK_RUN_FAILED_SUFFIX}"))?;
    let (project_id, task_id) = body.rsplit_once(':')?;
    (!project_id.is_empty() && !task_id.is_empty()).then_some((project_id, task_id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkRunOutcome {
    Running,
    NeedsYou,
    Blocked {
        provider_block_error_seq: Option<u64>,
    },
    Unknown,
    Failed,
    Refused,
    Cancelled,
    Done,
}

struct BoardRunFacts {
    outcome: WorkRunOutcome,
    run_id: Option<String>,
    attempt_n: u64,
    ended_at: Option<String>,
    paused: bool,
}

fn canonical_path(path: &str) -> String {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .unwrap_or_else(|| path.to_owned())
}

fn project_path_for_id(conn: &Connection, project_id: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT path FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .optional()?)
}

fn board_attempt_n(run: Option<&Value>) -> u64 {
    run.and_then(|r| r.get("attempt"))
        .and_then(|a| a.get("n"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

struct PmWorkFailure {
    reason: String,
    token: String,
    run_id: Option<String>,
    at: String,
}

fn af_request_id_for_slice(slice: &PmSwarmSlice) -> &str {
    if Uuid::parse_str(&slice.request_id).is_ok() {
        &slice.request_id
    } else {
        &slice.slice_id
    }
}

fn eq_any_ci(value: Option<&str>, names: &[&str]) -> bool {
    value.is_some_and(|v| names.iter().any(|n| v.eq_ignore_ascii_case(n)))
}

fn run_is_aborted(run: &Value) -> bool {
    eq_any_ci(run.get("desired").and_then(Value::as_str), &["aborted"])
        || eq_any_ci(
            run.get("card_state").and_then(Value::as_str),
            &["cancelled", "canceled", "aborted"],
        )
}

fn card_is_aborted(card: &Value) -> bool {
    eq_any_ci(
        card.get("card_state").and_then(Value::as_str),
        &["cancelled", "canceled", "aborted"],
    )
}

fn run_is_failed(run: &Value) -> bool {
    !run_is_aborted(run)
        && eq_any_ci(
            run.get("card_state").and_then(Value::as_str),
            &["failed", "error"],
        )
}

fn card_is_failed(card: &Value) -> bool {
    eq_any_ci(
        card.get("card_state").and_then(Value::as_str),
        &["failed", "error"],
    )
}

fn run_is_done(run: &Value) -> bool {
    !run_is_aborted(run)
        && (eq_any_ci(run.get("desired").and_then(Value::as_str), &["done"])
            || eq_any_ci(run.get("card_state").and_then(Value::as_str), &["done"]))
}

fn card_is_done(card: &Value) -> bool {
    eq_any_ci(card.get("card_state").and_then(Value::as_str), &["done"])
}

fn run_is_merged(run: &Value) -> bool {
    eq_any_ci(run.get("card_state").and_then(Value::as_str), &["merged"])
}

fn card_is_merged(card: &Value) -> bool {
    eq_any_ci(card.get("card_state").and_then(Value::as_str), &["merged"])
}

fn board_request_refused(project: &Value, slice: &PmSwarmSlice) -> bool {
    let req_id = af_request_id_for_slice(slice);
    let origin = format!("card:{}", slice.slice_id);
    project
        .get("requests")
        .and_then(Value::as_array)
        .is_some_and(|requests| {
            requests.iter().any(|request| {
                let matches = match request.get("request_id").and_then(Value::as_str) {
                    Some(id) => id == req_id,
                    None => request.get("origin").and_then(Value::as_str) == Some(origin.as_str()),
                };
                matches && request.get("refused").is_some_and(|v| !v.is_null())
            })
        })
}

fn board_run_facts_for_slice(
    board_json: Option<&Value>,
    slice: &PmSwarmSlice,
    project_path: Option<&str>,
) -> BoardRunFacts {
    let target_path = project_path.map(canonical_path);
    let Some(project) = board_json
        .and_then(|root| root.get("projects"))
        .and_then(Value::as_array)
        .and_then(|projects| {
            projects
                .iter()
                .find(|p| p.get("id").and_then(Value::as_str) == Some(slice.project_id.as_str()))
                .or_else(|| {
                    let target = target_path.as_deref()?;
                    projects.iter().find(|p| {
                        p.get("path")
                            .and_then(Value::as_str)
                            .is_some_and(|path| canonical_path(path) == target)
                    })
                })
        })
    else {
        return BoardRunFacts {
            outcome: if slice.state == SliceState::Unknown && slice.af_run_id.is_none() {
                WorkRunOutcome::Unknown
            } else {
                WorkRunOutcome::Running
            },
            run_id: slice.af_run_id.clone(),
            attempt_n: 0,
            ended_at: None,
            paused: false,
        };
    };
    let runs = project
        .get("runs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cards = project
        .get("cards")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let requests = project
        .get("requests")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let origin = format!("card:{}", slice.slice_id);
    let req_id = af_request_id_for_slice(slice);

    let (run_id, run, card, request_cancelled) = if let Some(id) = slice.af_run_id.as_deref() {
        let run = runs
            .iter()
            .find(|r| r.get("run").and_then(Value::as_str) == Some(id));
        let card = cards.iter().find(|c| {
            c.get("run").and_then(Value::as_str) == Some(id)
                || c.get("origin").and_then(Value::as_str) == Some(origin.as_str())
        });
        (Some(id.to_string()), run, card, false)
    } else if let Some(run) = runs.iter().find(|r| {
        r.get("origin").and_then(Value::as_str) == Some(origin.as_str())
            || r.get("request_id").and_then(Value::as_str) == Some(req_id)
    }) {
        let id = run
            .get("run")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let card = cards.iter().find(|c| {
            (id.is_some() && c.get("run").and_then(Value::as_str) == id.as_deref())
                || c.get("origin").and_then(Value::as_str) == Some(origin.as_str())
                || c.get("request_id").and_then(Value::as_str) == Some(req_id)
        });
        (id, Some(run), card, false)
    } else if let Some(card) = cards.iter().find(|c| {
        c.get("origin").and_then(Value::as_str) == Some(origin.as_str())
            || c.get("key").and_then(Value::as_str) == Some(origin.as_str())
            || c.get("request_id").and_then(Value::as_str) == Some(req_id)
    }) {
        if let Some(id) = card.get("run").and_then(Value::as_str) {
            let run = runs
                .iter()
                .find(|r| r.get("run").and_then(Value::as_str) == Some(id));
            (Some(id.to_string()), run, Some(card), false)
        } else {
            (None, None, Some(card), card_is_aborted(card))
        }
    } else if let Some(request) = requests.iter().find(|r| {
        r.get("request_id").and_then(Value::as_str) == Some(req_id)
            || r.get("origin").and_then(Value::as_str) == Some(origin.as_str())
    }) {
        if let Some(id) = request.get("run").and_then(Value::as_str) {
            let run = runs
                .iter()
                .find(|r| r.get("run").and_then(Value::as_str) == Some(id));
            let card = cards
                .iter()
                .find(|c| c.get("run").and_then(Value::as_str) == Some(id));
            (Some(id.to_string()), run, card, false)
        } else {
            let cancelled = eq_any_ci(
                request.get("state").and_then(Value::as_str),
                &["cancelled", "canceled", "aborted"],
            );
            (None, None, None, cancelled)
        }
    } else {
        (None, None, None, false)
    };

    let refused = board_request_refused(project, slice);
    let paused = run.is_some_and(|r| {
        eq_any_ci(r.get("desired").and_then(Value::as_str), &["paused"])
            || eq_any_ci(r.get("card_state").and_then(Value::as_str), &["paused"])
    });
    let ended_at = run
        .and_then(|r| r.get("completed_at").and_then(Value::as_str))
        .map(ToString::to_string);
    let provider_block_exhausted = run.is_some_and(|r| {
        r.get("provider_block")
            .and_then(|b| b.get("exhausted"))
            .and_then(Value::as_bool)
            == Some(true)
    });
    let is_blocked = run
        .and_then(|r| r.get("card_state").and_then(Value::as_str))
        .or_else(|| card.and_then(|c| c.get("card_state").and_then(Value::as_str)))
        .is_some_and(|s| s.eq_ignore_ascii_case("blocked"))
        || provider_block_exhausted;
    let provider_block_error_seq = provider_block_exhausted
        .then(|| {
            run.and_then(|r| r.get("provider_block"))
                .and_then(|b| b.get("error_seq"))
                .and_then(Value::as_u64)
        })
        .flatten();
    let waits_for_person = run.is_some_and(|r| {
        r.get("waiting")
            .and_then(|w| w.get("kind"))
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case("human"))
    });
    let outcome = if request_cancelled
        || run.is_some_and(run_is_aborted)
        || card.is_some_and(card_is_aborted)
    {
        if refused {
            WorkRunOutcome::Refused
        } else {
            WorkRunOutcome::Cancelled
        }
    } else if run.is_some_and(run_is_merged)
        || card.is_some_and(card_is_merged)
        || run.is_some_and(run_is_done)
        || card.is_some_and(card_is_done)
    {
        WorkRunOutcome::Done
    } else if run.is_some_and(run_is_failed) || card.is_some_and(card_is_failed) {
        WorkRunOutcome::Failed
    } else if is_blocked {
        WorkRunOutcome::Blocked {
            provider_block_error_seq,
        }
    } else if waits_for_person {
        WorkRunOutcome::NeedsYou
    } else if run.is_none() && refused {
        WorkRunOutcome::Refused
    } else if slice.state == SliceState::Unknown && run.is_none() && card.is_none() {
        WorkRunOutcome::Unknown
    } else {
        WorkRunOutcome::Running
    };
    let attempt_n = board_attempt_n(run);
    BoardRunFacts {
        outcome,
        run_id,
        attempt_n,
        ended_at,
        paused,
    }
}

fn failure_token_for_run(
    slice: &PmSwarmSlice,
    attempt: u32,
    board_attempt_n: u64,
    run_id: Option<&str>,
    reason: &str,
    error_seq: Option<u64>,
) -> String {
    let base = match run_id {
        Some(id) => format!("run:{id}:{attempt}:{board_attempt_n}:{reason}"),
        None => format!("req:{}:{attempt}:{reason}", slice.request_id),
    };
    match error_seq {
        Some(seq) => format!("{base}:err:{seq}"),
        None => base,
    }
}

fn compute_pm_work_failure(
    task: &PmWorkTask,
    board_json: Option<&Value>,
    project_path: Option<&str>,
    estop: Option<(bool, i64)>,
) -> Option<PmWorkFailure> {
    if task.is_accepted() {
        return None;
    }
    if task.slice.state == SliceState::Withdrawn {
        if task.is_start_refused() {
            return Some(PmWorkFailure {
                reason: START_FAILED.to_string(),
                token: format!(
                    "req:{}:{}:{START_FAILED}",
                    task.slice.request_id, task.attempt
                ),
                run_id: task.slice.af_run_id.clone(),
                at: task.slice.updated_at.clone(),
            });
        }
        return None;
    }
    if !task.runs_in_session() {
        let facts = board_run_facts_for_slice(board_json, &task.slice, project_path);
        let at = facts
            .ended_at
            .or_else(|| task.started_at.clone())
            .unwrap_or_else(|| task.slice.updated_at.clone());
        match facts.outcome {
            WorkRunOutcome::Failed => {
                let reason = "run_failed";
                return Some(PmWorkFailure {
                    reason: reason.to_string(),
                    token: failure_token_for_run(
                        &task.slice,
                        task.attempt,
                        facts.attempt_n,
                        facts.run_id.as_deref(),
                        reason,
                        None,
                    ),
                    run_id: facts.run_id,
                    at,
                });
            }
            WorkRunOutcome::Refused => {
                return Some(PmWorkFailure {
                    reason: START_FAILED.to_string(),
                    token: format!(
                        "req:{}:{}:{START_FAILED}",
                        task.slice.request_id, task.attempt
                    ),
                    run_id: facts.run_id,
                    at,
                });
            }
            WorkRunOutcome::Blocked {
                provider_block_error_seq,
            } => {
                if !task.plan_approved || task.open_request().is_some() || facts.paused {
                    return None;
                }
                if task.pause().is_some() {
                    return None;
                }
                if let Some((estop_on, estop_epoch)) = estop
                    && (estop_on
                        || (task.slice.state == SliceState::Approved
                            && task.slice.authorized_estop_epoch != estop_epoch))
                {
                    return None;
                }
                let reason = "run_blocked";
                return Some(PmWorkFailure {
                    reason: reason.to_string(),
                    token: failure_token_for_run(
                        &task.slice,
                        task.attempt,
                        facts.attempt_n,
                        facts.run_id.as_deref(),
                        reason,
                        provider_block_error_seq,
                    ),
                    run_id: facts.run_id,
                    at,
                });
            }
            WorkRunOutcome::Cancelled
            | WorkRunOutcome::Done
            | WorkRunOutcome::NeedsYou
            | WorkRunOutcome::Unknown
            | WorkRunOutcome::Running => return None,
        }
    }
    if !task.plan_approved || task.open_request().is_some() || task.pause().is_some() {
        return None;
    }
    if let Some((estop_on, estop_epoch)) = estop
        && (estop_on
            || (!task.has_active_turn() && task.slice.authorized_estop_epoch != estop_epoch))
    {
        return None;
    }
    let sending = task
        .request
        .as_ref()
        .is_some_and(|request| request.phase != WorkRequestPhase::Open);
    if task.has_active_turn() || sending {
        return None;
    }
    if let (false, Some(code)) = (task.outbox.is_empty(), task.failure_code.as_deref()) {
        let key = task
            .outbox
            .first()
            .map(|message| message.key.as_str())
            .unwrap_or("");
        return Some(PmWorkFailure {
            reason: code.to_string(),
            token: format!(
                "start:{}:{}:{key}:{code}",
                task.slice.slice_id, task.attempt
            ),
            run_id: None,
            at: task.slice.updated_at.clone(),
        });
    }
    if task.session_id.is_some()
        && task.outbox.is_empty()
        && let Some(turn) = task.turn.as_ref()
        && !matches!(turn.status.as_str(), "completed" | "interrupted")
    {
        return Some(PmWorkFailure {
            reason: "turn_failed".to_string(),
            token: format!("turn:{}:{}:turn_failed", turn.id, task.attempt),
            run_id: None,
            at: turn
                .completed_at
                .clone()
                .unwrap_or_else(|| turn.started_at.clone()),
        });
    }
    None
}

pub fn has_unfinished_checks_for_parent_on_conn(
    conn: &Connection,
    parent_session_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pm_swarm_slices \
         WHERE parent_session_id = ?1 AND accepted_at IS NULL AND completion_kind = 'checks')",
        [parent_session_id],
        |r| r.get(0),
    )?)
}

pub fn pm_work_archived_parents_for_project_on_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT s.parent_session_id FROM pm_swarm_slices s \
         WHERE s.project_id = ?1 AND s.parent_session_id IS NOT NULL AND s.accepted_at IS NULL \
         AND EXISTS(SELECT 1 FROM sessions p WHERE p.id = s.parent_session_id \
           AND p.deleted_at IS NULL AND (p.archived_at IS NOT NULL OR p.status = 'archived')) \
         ORDER BY s.parent_session_id",
    )?;
    Ok(stmt
        .query_map([project_id], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn mark_archived_parent_failures_seen_on_conn(
    conn: &Connection,
    parent_session_id: &str,
    board_json: Option<&Value>,
) -> Result<usize, DbError> {
    let tasks = list_on_conn(conn, parent_session_id)?;
    let mut paths: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    let mut marked = 0usize;
    for task in &tasks {
        let project_path = if !task.runs_in_session() && board_json.is_some() {
            paths
                .entry(task.slice.project_id.clone())
                .or_insert_with(|| {
                    project_path_for_id(conn, &task.slice.project_id)
                        .ok()
                        .flatten()
                })
                .as_deref()
        } else {
            None
        };
        if let Some(failure) = compute_pm_work_failure(task, board_json, project_path, None)
            && task.failure_seen.as_deref() != Some(failure.token.as_str())
        {
            conn.execute(
                "UPDATE pm_swarm_slices SET failure_seen = ?2 WHERE slice_id = ?1",
                params![task.slice.slice_id, failure.token],
            )?;
            marked += 1;
        }
    }
    Ok(marked)
}

fn list_archived_parent_tasks_on_conn(conn: &Connection) -> Result<Vec<PmWorkTask>, DbError> {
    let mut accepted_stmt = conn.prepare(
        "SELECT s.parent_session_id, s.plan_id, s.request_id FROM pm_swarm_slices s \
         JOIN pm_swarm_notes n ON n.kind = 'plan' AND n.plan_id = s.plan_id \
           AND n.project_id = s.project_id AND n.plan_sha = s.plan_sha \
         WHERE s.parent_session_id IS NOT NULL AND s.accepted_at IS NOT NULL \
         AND NOT (n.consumed_at IS NOT NULL AND n.approved_at IS NULL) \
         AND EXISTS(SELECT 1 FROM sessions p WHERE p.id = s.parent_session_id \
           AND p.deleted_at IS NULL AND (p.archived_at IS NOT NULL OR p.status = 'archived')) \
         AND EXISTS(SELECT 1 FROM projects pr WHERE pr.id = s.project_id AND pr.archived_at IS NULL)",
    )?;
    let accepted_keys: HashSet<(String, Option<String>, String)> = accepted_stmt
        .query_map([], |r| {
            let parent: String = r.get(0)?;
            let plan_id: Option<String> = r.get(1)?;
            let request_id: String = r.get(2)?;
            let slice_ref = plan_id
                .as_deref()
                .and_then(|pid| slice_ref_for_plan(pid, &request_id))
                .unwrap_or(&request_id)
                .to_string();
            Ok((parent, plan_id, slice_ref))
        })?
        .collect::<Result<HashSet<_>, _>>()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {} {WORK_FROM} \
         AND s.accepted_at IS NULL \
         AND NOT (n.consumed_at IS NOT NULL AND n.approved_at IS NULL) \
         AND EXISTS(SELECT 1 FROM sessions p WHERE p.id = s.parent_session_id \
           AND p.deleted_at IS NULL AND (p.archived_at IS NOT NULL OR p.status = 'archived')) \
         AND EXISTS(SELECT 1 FROM projects pr WHERE pr.id = s.project_id AND pr.archived_at IS NULL) \
         ORDER BY n.created_at ASC, n.rowid ASC, s.rowid ASC",
        work_columns()
    ))?;
    let rows = stmt
        .query_map([], row_to_work_task)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut tasks: Vec<PmWorkTask> = Vec::with_capacity(rows.len());
    for row in rows {
        let key = (
            row.parent_session_id.clone(),
            row.slice.plan_id.clone(),
            row.slice_ref.clone(),
        );
        if accepted_keys.contains(&key) {
            continue;
        }
        match tasks.iter_mut().find(|task| {
            task.parent_session_id == row.parent_session_id
                && task.slice.plan_id == row.slice.plan_id
                && task.slice_ref == row.slice_ref
        }) {
            Some(earlier) => *earlier = row,
            None => tasks.push(row),
        }
    }
    for task in &mut tasks {
        attach_session_facts(conn, task)?;
    }
    Ok(tasks)
}

fn task_is_archived_parent_active(conn: &Connection, task: &PmWorkTask) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions p WHERE p.id = ?1 \
           AND p.deleted_at IS NULL AND (p.archived_at IS NOT NULL OR p.status = 'archived')) \
         AND EXISTS(SELECT 1 FROM projects pr WHERE pr.id = ?2 AND pr.archived_at IS NULL)",
        params![task.parent_session_id, task.slice.project_id],
        |r| r.get(0),
    )?)
}

impl SessionsDb<'_> {
    pub fn create_pm_work_plan(
        &self,
        input: &PmWorkPlanInput<'_>,
        validate_provider: fn(&str) -> Result<(), DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        input.reject_reserved_kind()?;
        self.with_write_tx(|conn| {
            check_parent_on_conn(conn, input.project_id, input.parent_session_id, false)?;
            let created = create_plan_on_conn(
                conn,
                input.project_id,
                input.plan_id,
                input.plan_sha,
                input.body_json,
                &input.slices(),
                validate_provider,
            )?;
            write_plan_columns(conn, input.parent_session_id, input.tasks)?;
            Ok(created)
        })
    }

    pub fn create_pm_team_command_task(
        &self,
        input: &PmWorkPlanInput<'_>,
        auto_approve: bool,
        validate_provider: fn(&str) -> Result<(), DbError>,
        before_on_tx: impl FnOnce(&Connection) -> Result<Option<Value>, DbError>,
        after_on_tx: impl FnOnce(&Connection, &PmWorkTask) -> Result<Value, DbError>,
    ) -> Result<(Option<PmWorkTask>, Value), DbError> {
        if input.tasks.len() != 1
            || input.tasks[0].completion != WorkCompletion::HumanApproval
            || input.tasks[0].kind.as_deref() != Some(TEAM_COMMAND_TASK_KIND)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_team_command_task",
                message: "A team command creates exactly one team_command work task".to_string(),
            });
        }
        self.with_write_tx(|conn| {
            check_parent_on_conn(conn, input.project_id, input.parent_session_id, false)?;
            if let Some(existing) = before_on_tx(conn)? {
                return Ok((None, existing));
            }
            let created = create_plan_on_conn(
                conn,
                input.project_id,
                input.plan_id,
                input.plan_sha,
                input.body_json,
                &input.slices(),
                validate_provider,
            )?;
            write_plan_columns(conn, input.parent_session_id, input.tasks)?;
            let slice_id = &created[0].slice_id;
            if auto_approve {
                if is_estop_on_conn(conn)? {
                    return Err(conflict("estop_active", "Nara emergency stop is active"));
                }
                if is_project_paused_on_conn(conn, input.project_id)? {
                    return Err(conflict("project_paused", "Project is paused"));
                }
                approve_pm_plan(conn, input.project_id, input.plan_id, input.plan_sha)?;
                if let Committed::Refused(err) =
                    consume_pm_plan_approval(conn, input.project_id, input.plan_id, input.plan_sha)?
                {
                    return Err(err);
                }
                transition_slice_on_conn(conn, slice_id, SliceState::Scoped, SliceState::Approved)?;
            }
            let task = require_work_task(conn, slice_id)?;
            let extra = after_on_tx(conn, &task)?;
            Ok((Some(task), extra))
        })
    }

    pub fn revise_pm_work_plan(
        &self,
        input: &PmWorkPlanInput<'_>,
        expected_plan_sha: Option<&str>,
        validate_provider: fn(&str) -> Result<(), DbError>,
    ) -> Result<(PmSwarmPlan, Vec<PmSwarmSlice>), DbError> {
        input.reject_reserved_kind()?;
        self.with_write_tx(|conn| {
            check_parent_on_conn(conn, input.project_id, input.parent_session_id, false)?;
            let revised = revise_plan_on_conn(
                conn,
                PmRevisePlanArgs {
                    project_id: input.project_id,
                    plan_id: input.plan_id,
                    expected_plan_sha,
                    new_plan_sha: input.plan_sha,
                    body_json: input.body_json,
                    slices: input.slices(),
                },
                validate_provider,
            )?;
            write_plan_columns(conn, input.parent_session_id, input.tasks)?;
            Ok(revised)
        })
    }

    pub fn pm_work_task_ids(
        &self,
        parent: &str,
        task_id: Option<&str>,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT slice_id FROM pm_swarm_slices WHERE parent_session_id = ?1 AND (?2 IS NULL OR slice_id = ?2)",
            )?;
            Ok(stmt.query_map(params![parent, task_id], |row| row.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    pub fn list_pm_work_tasks(&self, parent_session_id: &str) -> Result<Vec<PmWorkTask>, DbError> {
        self.with_conn(|conn| list_on_conn(conn, parent_session_id))
    }

    pub fn pm_work_session_notes(&self, session_id: &str) -> Result<WorkSessionNotes, DbError> {
        self.with_conn(|conn| work_session_notes_on_conn(conn, session_id))
    }

    pub fn latest_pm_work_skill_telemetry(
        &self,
        parent_session_id: &str,
        project_id: &str,
        task_id: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<Value>, DbError> {
        if parent_session_id.is_empty()
            || project_id.is_empty()
            || task_id.is_empty()
            || session_id.is_empty()
            || turn_id.is_empty()
        {
            return Ok(None);
        }
        self.with_conn(|conn| {
            let owned: bool = conn.query_row(
                "SELECT EXISTS( \
                    SELECT 1 FROM pm_swarm_slices s \
                    JOIN sessions sess ON sess.id = s.session_id \
                    JOIN turns t ON t.session_id = s.session_id AND t.id = ?5 \
                    WHERE s.slice_id = ?3 \
                      AND s.parent_session_id = ?1 \
                      AND s.project_id = ?2 \
                      AND s.session_id = ?4 \
                      AND sess.parent_session_id = ?1 \
                      AND sess.project_id = ?2 \
                      AND sess.purpose = ?6 \
                      AND sess.deleted_at IS NULL \
                      AND sess.archived_at IS NULL \
                )",
                params![
                    parent_session_id,
                    project_id,
                    task_id,
                    session_id,
                    turn_id,
                    WORK_SESSION_PURPOSE,
                ],
                |r| r.get(0),
            )?;
            if !owned {
                return Ok(None);
            }
            let mut stmt = conn.prepare(
                "SELECT payload FROM events INDEXED BY events_session_seq \
                 WHERE session_id = ?1 AND type = 'provider.model_telemetry' \
                 ORDER BY seq DESC LIMIT 64",
            )?;
            let rows = stmt.query_map([session_id], |r| r.get::<_, String>(0))?;
            for row in rows {
                let raw = row?;
                let Ok(payload) = serde_json::from_str::<Value>(&raw) else {
                    return Ok(None);
                };
                if payload.get("scope").and_then(Value::as_str) == Some("session")
                    && payload.get("sessionId").and_then(Value::as_str) == Some(session_id)
                    && payload.get("projectId").and_then(Value::as_str) == Some(project_id)
                    && payload.get("turnId").and_then(Value::as_str) == Some(turn_id)
                {
                    return Ok(Some(payload));
                }
            }
            Ok(None)
        })
    }

    pub fn pm_answer_summary(&self, session_id: &str) -> Result<PmAnswerSummary, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(DISTINCT i.turn_id), MAX(i.created_at) FROM items i \
                 JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
                 WHERE i.session_id = ?1 AND i.kind = 'assistant_message' \
                 AND t.status = 'completed'",
                [session_id],
                |r| {
                    Ok(PmAnswerSummary {
                        count: r.get(0)?,
                        latest_at: r.get(1)?,
                    })
                },
            )?)
        })
    }

    pub fn list_pm_work_send_channels(&self) -> Result<Vec<WorkSendChannel>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.id, c.kind, c.label, b.bot_id FROM external_connectors c \
                 JOIN bot_channel_bindings b ON b.connector_id = c.id \
                 JOIN bots o ON o.bot_id = b.bot_id AND o.state = 'active' \
                 WHERE b.mode IN ('send_with_approval', 'owner_chat') \
                 ORDER BY c.id ASC, b.bot_id ASC",
            )?;
            Ok(stmt
                .query_map([], |r| {
                    Ok(WorkSendChannel {
                        connector_id: r.get(0)?,
                        kind: r.get(1)?,
                        label: r.get(2)?,
                        bot_id: r.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn list_pm_work_parents(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT parent_session_id FROM pm_swarm_slices \
                 WHERE parent_session_id IS NOT NULL \
                 AND parent_session_id NOT IN (SELECT id FROM sessions WHERE deleted_at IS NOT NULL) \
                 ORDER BY parent_session_id",
            )?;
            Ok(stmt
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn pause_spent_pm_teams(&self, parent_session_id: &str) -> Result<usize, DbError> {
        let spent = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT team_key FROM pm_swarm_slices \
                 WHERE parent_session_id = ?1 AND team_key IS NOT NULL AND accepted_at IS NULL",
            )?;
            let keys = stmt
                .query_map([parent_session_id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            let mut spent = Vec::new();
            for key in keys {
                if is_key_spent_on_conn(conn, &key)? {
                    spent.push(key);
                }
            }
            Ok(spent)
        })?;
        if spent.is_empty() {
            return Ok(0);
        }
        self.with_write_tx(|conn| {
            let mut paused = 0;
            for key in &spent {
                if is_key_spent_on_conn(conn, key)? {
                    paused += pause_spent_team_on_conn(conn, key)?;
                }
            }
            Ok(paused)
        })
    }

    pub fn pm_work_plan_parent(&self, plan_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT parent_session_id FROM pm_swarm_slices \
                     WHERE plan_id = ?1 AND parent_session_id IS NOT NULL LIMIT 1",
                    [plan_id],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    pub fn pm_work_parent_for_run(
        &self,
        project_id: &str,
        run_id: &str,
        origin: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<Option<PmWorkParentTarget>, DbError> {
        let origin_key = origin
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.strip_prefix("card:").unwrap_or(s));
        let request_key = request_id.map(str::trim).filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            let row: Option<(String, i64)> = conn
                .query_row(
                    "SELECT s.parent_session_id, \
                     CASE WHEN p.id IS NOT NULL \
                       AND p.project_id = ?1 \
                       AND p.role = 'pm' \
                       AND p.deleted_at IS NULL \
                       AND p.archived_at IS NULL \
                       AND p.status != 'archived' \
                     THEN 1 ELSE 0 END \
                     FROM pm_swarm_slices s \
                     LEFT JOIN sessions p ON p.id = s.parent_session_id \
                     WHERE s.project_id = ?1 \
                     AND s.parent_session_id IS NOT NULL \
                     AND (s.af_run_id = ?2 \
                       OR s.slice_id = ?2 \
                       OR s.request_id = ?2 \
                       OR (?3 IS NOT NULL AND (s.slice_id = ?3 OR s.request_id = ?3)) \
                       OR (?4 IS NOT NULL AND (s.request_id = ?4 OR s.slice_id = ?4))) \
                     ORDER BY CASE \
                       WHEN s.af_run_id = ?2 THEN 0 \
                       WHEN ?3 IS NOT NULL AND s.slice_id = ?3 THEN 1 \
                       WHEN ?4 IS NOT NULL AND s.request_id = ?4 THEN 2 \
                       ELSE 3 \
                     END, s.rowid DESC \
                     LIMIT 1",
                    params![project_id, run_id, origin_key, request_key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            Ok(row.map(|(parent_id, live)| {
                if live == 1 {
                    PmWorkParentTarget::Live(parent_id)
                } else {
                    PmWorkParentTarget::Archived
                }
            }))
        })
    }

    pub fn list_archived_parent_run_failed(
        &self,
        board_json: Option<&Value>,
    ) -> Result<Vec<PmWorkRunFailedItem>, DbError> {
        self.with_conn(|conn| {
            let estop = (is_estop_on_conn(conn)?, estop_epoch_on_conn(conn)?);
            let tasks = list_archived_parent_tasks_on_conn(conn)?;
            let mut paths: std::collections::HashMap<String, Option<String>> =
                std::collections::HashMap::new();
            let mut items = Vec::new();
            for task in tasks {
                let project_path = if !task.runs_in_session() && board_json.is_some() {
                    paths
                        .entry(task.slice.project_id.clone())
                        .or_insert_with(|| {
                            project_path_for_id(conn, &task.slice.project_id)
                                .ok()
                                .flatten()
                        })
                        .as_deref()
                } else {
                    None
                };
                let Some(failure) =
                    compute_pm_work_failure(&task, board_json, project_path, Some(estop))
                else {
                    continue;
                };
                if task.failure_seen.as_deref() == Some(failure.token.as_str()) {
                    continue;
                }
                items.push(PmWorkRunFailedItem {
                    project_id: task.slice.project_id.clone(),
                    task_id: task.slice.slice_id.clone(),
                    title: task.title.unwrap_or_else(|| task.slice_ref.clone()),
                    parent_session_id: task.parent_session_id,
                    run_id: failure.run_id,
                    reason: failure.reason,
                    token: failure.token,
                    attempt: task.attempt,
                    at: failure.at,
                });
            }
            Ok(items)
        })
    }

    pub fn set_pm_work_failure_seen(
        &self,
        targets: &[WorkRunFailedTarget],
        dismiss: bool,
        allowed_project_ids: Option<&[String]>,
        board_json: Option<&Value>,
    ) -> Result<(usize, Vec<String>), DbError> {
        if targets.is_empty() {
            return Ok((0, Vec::new()));
        }
        self.with_write_tx(|conn| {
            let estop = (is_estop_on_conn(conn)?, estop_epoch_on_conn(conn)?);
            let mut paths: std::collections::HashMap<String, Option<String>> =
                std::collections::HashMap::new();
            let mut updated = 0usize;
            let mut skipped = Vec::new();
            for target in targets {
                if let Some(allowed) = allowed_project_ids
                    && !allowed.iter().any(|pid| pid == &target.project_id)
                {
                    skipped.push(target.raw_id.clone());
                    continue;
                }
                let Some(loaded) = load_work_task(conn, "slice_id", &target.task_id)? else {
                    skipped.push(target.raw_id.clone());
                    continue;
                };
                if loaded.slice.project_id != target.project_id
                    || !task_is_archived_parent_active(conn, &loaded)?
                {
                    skipped.push(target.raw_id.clone());
                    continue;
                }
                let Some(task) = list_on_conn(conn, &loaded.parent_session_id)?
                    .into_iter()
                    .find(|candidate| candidate.slice.slice_id == loaded.slice.slice_id)
                else {
                    skipped.push(target.raw_id.clone());
                    continue;
                };
                let project_path = if !task.runs_in_session() && board_json.is_some() {
                    paths
                        .entry(task.slice.project_id.clone())
                        .or_insert_with(|| {
                            project_path_for_id(conn, &task.slice.project_id)
                                .ok()
                                .flatten()
                        })
                        .as_deref()
                } else {
                    None
                };
                let Some(failure) =
                    compute_pm_work_failure(&task, board_json, project_path, Some(estop))
                else {
                    skipped.push(target.raw_id.clone());
                    continue;
                };
                if dismiss {
                    if task.failure_seen.as_deref() == Some(failure.token.as_str()) {
                        skipped.push(target.raw_id.clone());
                        continue;
                    }
                    conn.execute(
                        "UPDATE pm_swarm_slices SET failure_seen = ?2 WHERE slice_id = ?1",
                        params![task.slice.slice_id, failure.token],
                    )?;
                    updated += 1;
                } else {
                    if task.failure_seen.as_deref() != Some(failure.token.as_str()) {
                        skipped.push(target.raw_id.clone());
                        continue;
                    }
                    conn.execute(
                        "UPDATE pm_swarm_slices SET failure_seen = NULL WHERE slice_id = ?1",
                        [&task.slice.slice_id],
                    )?;
                    updated += 1;
                }
            }
            Ok((updated, skipped))
        })
    }

    pub fn accepted_pm_work_slices(&self, plan_id: &str) -> Result<HashSet<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT slice_id FROM pm_swarm_slices \
                 WHERE plan_id = ?1 AND accepted_at IS NOT NULL",
            )?;
            Ok(stmt
                .query_map([plan_id], |r| r.get(0))?
                .collect::<Result<HashSet<_>, _>>()?)
        })
    }

    pub fn get_pm_work_task(&self, task_id: &str) -> Result<Option<PmWorkTask>, DbError> {
        self.with_conn(|conn| load_work_task(conn, "slice_id", task_id))
    }

    pub fn pm_work_task_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<PmWorkTask>, DbError> {
        self.with_conn(|conn| load_work_task(conn, "session_id", session_id))
    }

    pub fn has_pm_work_request_for_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| has_pm_work_request_for_turn_on_conn(conn, session_id, turn_id))
    }

    pub fn is_open_approved_pm_work_session(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let Some(task) = load_work_task(conn, "session_id", session_id)? else {
                return Ok(false);
            };
            let is_project_active: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND archived_at IS NULL)",
                [&task.slice.project_id],
                |r| r.get(0),
            )?;
            let holds_epoch = !is_estop_on_conn(conn)?
                && task.slice.authorized_estop_epoch == estop_epoch_on_conn(conn)?;
            let parent_visible = attempts::session_is_visible(conn, Some(&task.parent_session_id))?;
            Ok(task.plan_approved
                && is_project_active
                && holds_epoch
                && parent_visible
                && attempts::session_is_visible(conn, Some(session_id))?
                && !is_work_task_closed_on_conn(conn, session_id)?)
        })
    }

    pub fn note_pm_slice_start_failure(
        &self,
        slice_id: &str,
        code: &str,
        detail: &str,
    ) -> Result<(), DbError> {
        let detail = af_redact::redact_sensitive_text_untruncated(detail);
        self.with_write_tx(|conn| {
            conn.execute(
                "UPDATE pm_swarm_slices SET failure_code = ?2, failure_detail = ?3 \
                 WHERE slice_id = ?1 AND state = 'unknown'",
                params![slice_id, code, detail],
            )?;
            Ok(())
        })
    }

    pub fn refuse_pm_slice_start(
        &self,
        slice_id: &str,
        code: &str,
        detail: &str,
        reach: RefusalReach,
    ) -> Result<(), DbError> {
        let detail = af_redact::redact_sensitive_text_untruncated(detail);
        self.with_write_tx(|conn| {
            let slice = require_slice(conn, slice_id)?;
            if !matches!(slice.state, SliceState::Approved | SliceState::Unknown) {
                return Ok(());
            }
            transition_slice_on_conn(conn, slice_id, slice.state, SliceState::Withdrawn)?;
            conn.execute(
                "UPDATE pm_swarm_slices SET failure_code = ?2, failure_detail = ?3 \
                 WHERE slice_id = ?1",
                params![slice_id, code, detail],
            )?;
            match load_work_task(conn, "slice_id", slice_id)? {
                Some(task) if reach == RefusalReach::WaitingTasks => {
                    withdraw_waiting_on_conn(conn, &task)
                }
                _ => Ok(()),
            }
        })
    }

    pub fn claim_pm_work_run(
        &self,
        task_id: &str,
        done_checks: &[String],
    ) -> Result<PmSwarmSlice, DbError> {
        finish(self.with_write_tx(|conn| {
            let task = require_work_task(conn, task_id)?;
            if task.runs_in_session() {
                return Err(conflict(
                    "work_task_runs_in_session",
                    "This work task does not start a run",
                ));
            }
            check_startable(conn, &task, done_checks)?;
            let claimed = claim_slot_on_conn(conn, task_id, None)?;
            if matches!(claimed, Committed::Done(_)) {
                conn.execute(
                    "UPDATE pm_swarm_slices SET started_at = ?2 WHERE slice_id = ?1",
                    params![task_id, now_iso()],
                )?;
            }
            Ok(claimed)
        }))
    }

    pub fn start_pm_work_session(
        &self,
        task_id: &str,
        done_checks: &[String],
        first_message: &str,
        create_session: CreateSessionWithDataDirFn,
    ) -> Result<PmWorkTask, DbError> {
        let data_dir = self.data_dir().map(std::path::Path::to_path_buf);
        finish(self.with_write_tx(|conn| {
            let task = require_work_task(conn, task_id)?;
            if !task.runs_in_session() {
                return Err(conflict(
                    "work_task_needs_run",
                    "This work task completes with checks and starts as a run",
                ));
            }
            check_parent_on_conn(conn, &task.slice.project_id, &task.parent_session_id, true)?;
            check_startable(conn, &task, done_checks)?;
            if let Committed::Refused(err) = claim_slot_on_conn(conn, task_id, None)? {
                return Ok(Committed::Refused(err));
            }
            let mut session_body = json!({
                "projectId": task.slice.project_id,
                "role": "worker",
                "parentSessionId": task.parent_session_id,
                "startedBy": { "kind": "user" },
                "purpose": WORK_SESSION_PURPOSE,
                "workKey": format!("work-task:{task_id}"),
                "title": task.title.as_deref().unwrap_or(&task.slice_ref),
                "provider": task.slice.pinned_provider,
                "model": task.slice.pinned_model,
                "effort": task.slice.pinned_effort,
                "autonomy": "read_only",
            });
            if task.is_team_command() {
                let plan = require_plan(conn, task.slice.plan_id.as_deref().unwrap_or_default())?;
                let body: Value = serde_json::from_str(&plan.body_json)?;
                if let Some(account) = body.pointer("/slices/0/accountId").and_then(Value::as_str) {
                    let row: Option<(String, Option<String>)> = conn.query_row(
                        "SELECT provider_kind, archived_at FROM provider_accounts WHERE id = ?1",
                        [account], |row| Ok((row.get(0)?, row.get(1)?)),
                    ).optional()?;
                    let Some((kind, None)) = row else {
                        return Err(conflict(
                            "account_unavailable",
                            "Pinned account is unavailable",
                        ));
                    };
                    if af_desk_db_core::normalize_provider_id(&kind.to_ascii_lowercase())
                        != af_desk_db_core::normalize_provider_id(
                            &task.slice.pinned_provider.to_ascii_lowercase(),
                        )
                    {
                        return Err(conflict(
                            "account_provider_mismatch",
                            "Pinned account belongs to another provider",
                        ));
                    }
                    session_body["accountId"] = json!(account);
                }
            }
            let (session, _) = create_session(
                conn,
                &session_body,
                data_dir.as_deref(),
                UsageInitiatorKind::Owner,
            )?;
            conn.execute(
                "UPDATE pm_swarm_slices SET state = 'submitted', session_id = ?2, updated_at = ?3 \
                 WHERE slice_id = ?1 AND state = 'submitting' AND session_id IS NULL",
                params![task_id, session.id, now_iso()],
            )?;
            store_outbox(
                conn,
                task_id,
                &[WorkMessage {
                    key: format!("work-start-{task_id}"),
                    text: first_message.to_string(),
                }],
            )?;
            Ok(Committed::Done(require_work_task(conn, task_id)?))
        }))
    }

    pub fn finish_pm_work_message(&self, task_id: &str, key: &str) -> Result<(), DbError> {
        self.with_write_tx(|conn| {
            let task = require_work_task(conn, task_id)?;
            let left: Vec<_> = task
                .outbox
                .into_iter()
                .filter(|message| message.key != key)
                .collect();
            store_outbox(conn, task_id, &left)?;
            conn.execute(
                "UPDATE pm_swarm_slices SET failure_code = NULL WHERE slice_id = ?1",
                [task_id],
            )?;
            Ok(())
        })
    }

    pub fn fail_pm_work_message(&self, task_id: &str) -> Result<(), DbError> {
        self.with_write_tx(|conn| {
            conn.execute(
                "UPDATE pm_swarm_slices SET failure_code = ?2, updated_at = ?3 \
                 WHERE slice_id = ?1 AND accepted_at IS NULL",
                params![task_id, START_FAILED, now_iso()],
            )?;
            Ok(())
        })
    }

    pub fn open_pm_work_request(
        &self,
        session_id: &str,
        input: &NewWorkRequest,
        get_inbox: fn(
            &Connection,
            &str,
        ) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
    ) -> Result<WorkRequest, DbError> {
        self.open_pm_work_request_inner(session_id, None, input, get_inbox)
    }

    pub fn open_pm_work_request_with_token_hash(
        &self,
        session_id: &str,
        token_hash: &str,
        input: &NewWorkRequest,
        get_inbox: fn(
            &Connection,
            &str,
        ) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
    ) -> Result<WorkRequest, DbError> {
        self.open_pm_work_request_inner(session_id, Some(token_hash), input, get_inbox)
    }

    fn open_pm_work_request_inner(
        &self,
        session_id: &str,
        token_hash: Option<&str>,
        input: &NewWorkRequest,
        get_inbox: fn(
            &Connection,
            &str,
        ) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
    ) -> Result<WorkRequest, DbError> {
        self.with_write_tx(|conn| {
            if let Some(token_hash) = token_hash
                && !is_work_task_token_active_on_conn(conn, token_hash, session_id)?
            {
                return Err(DbError::Forbidden {
                    code: "mcp_token_revoked",
                    message: "The work task token is no longer active".to_string(),
                });
            }
            let task = require_session_task(conn, session_id)?;
            if attempts::is_prior_work_attempt_on_conn(conn, session_id)? {
                return Err(conflict(
                    "session_read_only",
                    "지난 시도의 대화는 읽기만 할 수 있어요. 새 말, 답, 멈춤, 이어 가기는 최신 시도에서 해 주세요.",
                ));
            }
            ensure_unfinished(&task)?;
            if task.pause().is_some() {
                return Err(conflict("task_paused", "The work task is paused"));
            }
            if matches!(
                input.request_type,
                WorkRequestType::Result | WorkRequestType::Send
            ) && !missing_full_results_on_conn(conn, &task)?.is_empty()
            {
                return Err(missing_full_result_error());
            }
            if let Some(current) = &task.request {
                let replaces = current.phase == WorkRequestPhase::Open
                    && current.request_type == WorkRequestType::Result
                    && input.request_type == WorkRequestType::Result;
                if !replaces {
                    return Err(conflict(
                        "request_already_open",
                        "Another request of this work task is still open",
                    ));
                }
                close_inbox_row(conn, &current.id, &json!({ "kind": "superseded" }), get_inbox)?;
            }
            open_request_on_conn(conn, &task, input, get_inbox)
        })
    }

    pub fn begin_pm_work_send(
        &self,
        task_id: &str,
        get_inbox: fn(
            &Connection,
            &str,
        ) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
    ) -> Result<Option<WorkRequest>, DbError> {
        self.with_write_tx(|conn| {
            let task = require_work_task(conn, task_id)?;
            let Some(request) = task.request.as_ref().filter(|request| {
                request.request_type == WorkRequestType::Send
                    && request.phase == WorkRequestPhase::Approved
            }) else {
                return Ok(None);
            };
            if is_estop_on_conn(conn)? || request.approved_epoch != Some(estop_epoch_on_conn(conn)?)
            {
                finish_send_on_conn(
                    conn,
                    &task,
                    &WorkSendOutcome::NotSent {
                        reason: STOPPED_BEFORE_SEND.to_string(),
                    },
                    get_inbox,
                )?;
                return Ok(None);
            }
            if !missing_full_results_on_conn(conn, &task)?.is_empty() {
                finish_send_on_conn(
                    conn,
                    &task,
                    &WorkSendOutcome::NotSent {
                        reason: MISSING_FULL_RESULT_BEFORE_SEND.to_string(),
                    },
                    get_inbox,
                )?;
                return Ok(None);
            }
            let sending = WorkRequest {
                phase: WorkRequestPhase::Sending,
                ..request.clone()
            };
            store_request(conn, task_id, Some(&sending))?;
            Ok(Some(sending))
        })
    }

    pub fn finish_pm_work_send(
        &self,
        task_id: &str,
        outcome: &WorkSendOutcome,
        get_inbox: fn(
            &Connection,
            &str,
        ) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|conn| {
            let task = require_work_task(conn, task_id)?;
            if task
                .request
                .as_ref()
                .is_none_or(|request| request.phase != WorkRequestPhase::Sending)
            {
                return Err(conflict("send_not_started", "No send is in progress"));
            }
            finish_send_on_conn(conn, &task, outcome, get_inbox)
        })
    }

    pub fn list_open_pm_conversations(&self, project_id: &str) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id FROM sessions s \
                 WHERE s.project_id = ?1 AND s.role = 'pm' AND s.deleted_at IS NULL \
                   AND (EXISTS (SELECT 1 FROM turns t WHERE t.session_id = s.id \
                                AND t.status IN ('running', 'starting')) \
                        OR EXISTS (SELECT 1 FROM session_cli_processes p \
                                   WHERE p.session_id = s.id)) \
                 ORDER BY s.id",
            )?;
            Ok(stmt
                .query_map([project_id], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn pause_pm_work_task(
        &self,
        task_id: &str,
        end_limit_resume: fn(&Connection, &str, LimitResumeReason) -> Result<(), DbError>,
    ) -> Result<PmWorkTask, DbError> {
        self.with_write_tx(|conn| {
            let task = require_work_task(conn, task_id)?;
            ensure_unfinished(&task)?;
            if !task.is_paused_by_user() {
                mark_paused(conn, task_id, &now_iso(), PAUSED_BY_USER)?;
            }
            if let Some(session_id) = task.session_id.as_deref() {
                revoke_session_work_task_tokens_on_conn(conn, session_id)?;
                end_limit_resume(conn, session_id, LimitResumeReason::Stopped)?;
            }
            require_work_task(conn, task_id)
        })
    }

    pub fn record_pm_work_stop(
        &self,
        parents: &[String],
        task_ids: &[String],
        end_limit_resume: fn(&Connection, &str, LimitResumeReason) -> Result<(), DbError>,
    ) -> Result<RecordedPmStop, DbError> {
        self.with_write_tx(|conn| {
            let now = now_iso();
            let mut stop_running = conn.prepare(
                "UPDATE turns SET stop_reason = ?2 \
                 WHERE session_id = ?1 AND status IN ('running', 'starting') \
                   AND (stop_reason IS NULL OR stop_reason <> ?2) RETURNING id",
            )?;
            let mut stop = |session_id: &str| {
                stop_running
                    .query_map(params![session_id, TURN_STOP_REASON_USER_STOP], |r| {
                        r.get(0)
                    })?
                    .collect::<Result<Vec<String>, _>>()
            };
            let mut parent_turns = Vec::new();
            for parent in parents {
                parent_turns.extend(stop(parent)?);
            }
            let mut runs = Vec::new();
            for task_id in task_ids {
                let task = require_work_task(conn, task_id)?;
                let waits_for_desk =
                    task.runs_in_session() || task.slice.state == SliceState::Approved;
                let has_run =
                    task.slice.state == SliceState::Submitted && task.slice.af_run_id.is_some();
                if !(waits_for_desk || has_run) || ensure_unfinished(&task).is_err() {
                    continue;
                }
                if !waits_for_desk && !task.is_paused_by_user() {
                    runs.push(RecordedRunStop {
                        task_id: task_id.clone(),
                        stopped_at: now.clone(),
                        was: (task.stopped_at.clone(), task.stop_reason.clone()),
                    });
                }
                if !task.is_paused_by_user() {
                    mark_paused(conn, task_id, &now, PAUSED_BY_USER)?;
                }
                if let Some(session_id) = &task.session_id {
                    end_limit_resume(conn, session_id, LimitResumeReason::Stopped)?;
                    stop(session_id)?;
                }
            }
            Ok(RecordedPmStop { parent_turns, runs })
        })
    }

    pub fn take_back_pm_stop(&self, recorded: &RecordedPmStop) -> Result<(), DbError> {
        self.with_write_tx(|conn| {
            for run in &recorded.runs {
                conn.execute(
                    "UPDATE pm_swarm_slices SET stopped_at = ?2, stop_reason = ?3, updated_at = ?4 \
                     WHERE slice_id = ?1 AND stopped_at = ?5 AND stop_reason = ?6",
                    params![
                        run.task_id,
                        run.was.0,
                        run.was.1,
                        now_iso(),
                        run.stopped_at,
                        PAUSED_BY_USER
                    ],
                )?;
            }
            for turn_id in &recorded.parent_turns {
                conn.execute(
                    "UPDATE turns SET stop_reason = NULL \
                     WHERE id = ?1 AND stop_reason = ?2 AND status IN ('running', 'starting')",
                    params![turn_id, TURN_STOP_REASON_USER_STOP],
                )?;
            }
            Ok(())
        })
    }

    pub fn check_pm_work_task_delivery(&self, task_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| require_resumable(conn, task_id).map(|_| ()))
    }

    pub fn check_pm_work_task_resumable(&self, task_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| require_manual_resume(conn, task_id).map(|_| ()))
    }

    pub fn resume_pm_work_task(&self, task_id: &str) -> Result<PmWorkTask, DbError> {
        self.with_write_tx(|conn| {
            let task = require_manual_resume(conn, task_id)?;
            let is_renewed = renew_spent_team_of_task(conn, &task)?;
            if let Some(session_id) = task.session_id.as_deref()
                && !task.has_active_turn()
            {
                revoke_session_work_task_tokens_on_conn(conn, session_id)?;
            }
            let epoch = estop_epoch_on_conn(conn)?;
            let now = now_iso();
            conn.execute(
                "UPDATE pm_swarm_slices SET stopped_at = NULL, stop_reason = NULL, \
                 failure_code = NULL, failure_seen = NULL, authorized_estop_epoch = ?2, updated_at = ?3 \
                 WHERE slice_id = ?1",
                params![task_id, epoch, now],
            )?;
            conn.execute(
                "UPDATE pm_swarm_notes SET approved_estop_epoch = ?3, updated_at = ?4 \
                 WHERE kind = 'plan' AND plan_id = ?1 AND plan_sha = ?2 \
                 AND approved_at IS NOT NULL AND consumed_at IS NOT NULL",
                params![task.slice.plan_id, task.slice.plan_sha, epoch, now],
            )?;
            let is_stopping = is_renewed
                && task
                    .turn
                    .as_ref()
                    .is_some_and(|turn| matches!(turn.status.as_str(), "starting" | "running"));
            let needs_word = task.session_id.is_some()
                && task.outbox.is_empty()
                && task.request.is_none()
                && (is_stopping || !task.has_active_turn());
            if needs_word {
                push_message(conn, &task, CONTINUE_TEXT.to_string())?;
            }
            require_work_task(conn, task_id)
        })
    }

    pub fn note_interrupted_pm_work_turns(&self) -> Result<usize, DbError> {
        self.with_write_tx(|conn| note_interruptions(conn, PAUSED_BY_INTERRUPT))
    }

    pub fn recover_pm_work_tasks_on_restart(
        &self,
        get_inbox: fn(
            &Connection,
            &str,
        ) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        self.with_write_tx(|conn| {
            let recovered = recover_slices_on_conn(conn, true)?;
            note_interruptions(conn, PAUSED_BY_RESTART)?;
            for task in unfinished_session_tasks(conn)? {
                if task
                    .request
                    .as_ref()
                    .is_some_and(|request| request.phase == WorkRequestPhase::Sending)
                {
                    finish_send_on_conn(conn, &task, &WorkSendOutcome::Unknown, get_inbox)?;
                }
            }
            Ok(recovered)
        })
    }

    pub fn active_pm_work_sessions(&self) -> Result<Vec<(String, String)>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT provider FROM sessions WHERE id = ?1")?;
            unfinished_session_tasks(conn)?
                .into_iter()
                .filter(PmWorkTask::has_active_turn)
                .filter_map(|task| task.session_id)
                .map(|session_id| -> Result<(String, String), DbError> {
                    let provider = stmt.query_row([&session_id], |r| r.get(0))?;
                    Ok((session_id, provider))
                })
                .collect()
        })
    }

    pub fn pm_work_session_provider(&self, slice_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| pm_work_session_provider_on_conn(conn, slice_id))
    }
}

pub fn pm_work_session_provider_on_conn(
    conn: &Connection,
    slice_id: &str,
) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT s.provider FROM pm_swarm_slices p \
                     JOIN sessions s ON s.id = p.session_id WHERE p.slice_id = ?1",
            [slice_id],
            |r| r.get(0),
        )
        .optional()?)
}

fn note_interruptions(conn: &Connection, reason: &str) -> Result<usize, DbError> {
    let mut noted = 0;
    for task in unfinished_session_tasks(conn)? {
        if task.was_interrupted_unnoticed() {
            let at = task
                .turn
                .as_ref()
                .and_then(|turn| turn.completed_at.clone())
                .unwrap_or_else(now_iso);
            mark_paused(conn, &task.slice.slice_id, &at, reason)?;
            noted += 1;
        }
    }
    Ok(noted)
}

#[path = "agent_facts.rs"]
pub mod agent_facts;
#[path = "attempts.rs"]
pub mod attempts;
