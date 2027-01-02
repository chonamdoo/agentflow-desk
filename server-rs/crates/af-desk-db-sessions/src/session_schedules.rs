use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use af_desk_db_core::models::{SessionRecord, is_read_only_chat};
use af_desk_db_core::{DbError, has_table, now_millis, sha256_lower_hex, with_write_tx};

use crate::pm_swarm::work::pm_work_task_for_session_on_conn;

pub const REVISION_CONFLICT: &str = "schedule_revision_conflict";
pub const DRAFT_CLOSED: &str = "schedule_draft_closed";
pub const RUN_TAKEN: &str = "schedule_run_taken";
pub const ACTIVE_SCHEDULES: &str = "session_has_active_schedules";

const REVISION_HEX_LEN: usize = 16;

macro_rules! wire_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $wire),+ }
            }

            pub fn from_wire(raw: &str) -> Option<Self> {
                match raw { $($wire => Some(Self::$variant),)+ _ => None }
            }

            fn from_column(raw: &str) -> Result<Self, DbError> {
                Self::from_wire(raw).ok_or_else(|| {
                    invalid_row(concat!("unknown ", stringify!($name)), raw)
                })
            }
        }
    };
}

wire_enum!(PauseReason {
    User => "user",
    SessionArchived => "session_archived",
    ProjectArchived => "project_archived",
    HostRestored => "host_restored",
});

wire_enum!(ScheduleQuestion {
    MissingCycle => "missing_cycle",
    MissingTime => "missing_time",
    MissingWeekday => "missing_weekday",
    MissingDay => "missing_day",
    OneTime => "one_time",
    UnsupportedCycle => "unsupported_cycle",
});

wire_enum!(ProposedBy {
    Person => "person",
    Agent => "agent",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleState {
    Active { next_slot_ms: i64 },
    Paused(PauseReason),
}

#[derive(Debug, Clone, PartialEq)]
pub enum DraftTiming {
    Ready(Value),
    Ask(ScheduleQuestion),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftState {
    Open,
    Confirmed { schedule_id: String },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunTrigger<'a> {
    Slot(i64),
    Manual { request_id: &'a str },
}

impl RunTrigger<'_> {
    pub fn run_key(self, schedule_id: &str) -> String {
        match self {
            Self::Slot(slot_ms) => format!("schedule:{schedule_id}:{slot_ms}"),
            Self::Manual { request_id } => format!("manual:{request_id}"),
        }
    }

    const fn slot_ms(self) -> Option<i64> {
        match self {
            Self::Slot(slot_ms) => Some(slot_ms),
            Self::Manual { .. } => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Slot(_) => "schedule",
            Self::Manual { .. } => "manual",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunDecision<'a> {
    Started { turn_id: &'a str },
    Held { reason: &'a str, missed: u32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Authority {
    pub autonomy: String,
    pub elevation_grant: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub id: String,
    pub session_id: String,
    pub state: ScheduleState,
    pub revision: String,
    pub title: String,
    pub prompt_md: String,
    pub schedule: Value,
    pub authority: Authority,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub id: String,
    pub session_id: String,
    pub state: DraftState,
    pub proposed_by: ProposedBy,
    pub source_message_id: Option<String>,
    pub revision: String,
    pub title: String,
    pub prompt_md: String,
    pub timing: DraftTiming,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewDraft {
    pub proposed_by: ProposedBy,
    pub source_message_id: Option<String>,
    pub title: String,
    pub prompt_md: String,
    pub timing: DraftTiming,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub id: String,
    pub schedule_id: String,
    pub session_id: String,
    pub run_key: String,
    pub trigger: String,
    pub slot_ms: Option<i64>,
    pub decision: String,
    pub reason: Option<String>,
    pub missed_count: i64,
    pub turn_id: Option<String>,
    pub resumed_turn_id: Option<String>,
    pub turn_status: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub error: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub session_id: &'a str,
    pub request_id: &'a str,
    pub fingerprint: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub result_id: String,
    pub is_replay: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleEdit {
    pub title: String,
    pub prompt_md: String,
    pub schedule: Value,
    pub reapproved: Option<(Authority, i64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteSchedules<'a> {
    RefuseActive,
    Cascade { expected_revision: &'a str },
}

fn invalid_row(what: &str, raw: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_schedule_row",
        message: format!("{what}: {raw}"),
    }
}

fn conflict(code: &'static str, message: &str) -> DbError {
    DbError::Conflict {
        code,
        message: message.to_string(),
    }
}

fn revision_conflict() -> DbError {
    conflict(
        REVISION_CONFLICT,
        "다른 곳에서 예약이 바뀌었어요. 다시 확인해 주세요.",
    )
}

fn schedule_not_found(id: &str) -> DbError {
    DbError::NotFound {
        code: "schedule_not_found",
        message: format!("No such schedule {id}"),
    }
}

fn draft_not_found(id: &str) -> DbError {
    DbError::NotFound {
        code: "schedule_draft_not_found",
        message: format!("No such schedule draft {id}"),
    }
}

fn run_taken() -> DbError {
    conflict(RUN_TAKEN, "This scheduled time already has a run")
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

fn new_revision() -> String {
    uuid::Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(REVISION_HEX_LEN)
        .collect()
}

const SCHEDULE_COLUMNS: &str = "id, session_id, state, pause_reason, revision, title, prompt_md, \
     schedule_json, autonomy, elevation_grant, next_slot_ms";

type ScheduleRow = (
    (String, String, String, Option<String>, String),
    (String, String, String, String, String, Option<i64>),
);

fn schedule_row(r: &Row<'_>) -> rusqlite::Result<ScheduleRow> {
    Ok((
        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
        (
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
            r.get(10)?,
        ),
    ))
}

fn read_schedule(row: ScheduleRow) -> Result<Schedule, DbError> {
    let (
        (id, session_id, state, pause_reason, revision),
        (title, prompt_md, schedule, autonomy, elevation_grant, next_slot_ms),
    ) = row;
    let state = match (state.as_str(), pause_reason, next_slot_ms) {
        ("active", None, Some(next_slot_ms)) => ScheduleState::Active { next_slot_ms },
        ("paused", Some(reason), _) => ScheduleState::Paused(PauseReason::from_column(&reason)?),
        _ => return Err(invalid_row("schedule state", &id)),
    };
    Ok(Schedule {
        schedule: serde_json::from_str(&schedule)?,
        id,
        session_id,
        state,
        revision,
        title,
        prompt_md,
        authority: Authority {
            autonomy,
            elevation_grant,
        },
    })
}

fn select_schedules(
    conn: &Connection,
    tail: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<Schedule>, DbError> {
    conn.prepare(&format!(
        "SELECT {SCHEDULE_COLUMNS} FROM session_schedules {tail}"
    ))?
    .query_map(args, schedule_row)?
    .map(|row| read_schedule(row?))
    .collect()
}

pub fn schedules_of(conn: &Connection, session_id: &str) -> Result<Vec<Schedule>, DbError> {
    select_schedules(
        conn,
        "WHERE session_id = ?1 ORDER BY created_at_ms, id",
        [session_id],
    )
}

pub fn all_schedules(conn: &Connection) -> Result<Vec<Schedule>, DbError> {
    select_schedules(
        conn,
        "WHERE session_id IN (SELECT id FROM sessions WHERE deleted_at IS NULL) \
         ORDER BY created_at_ms DESC, id DESC",
        [],
    )
}

pub fn due_schedules(conn: &Connection, now_ms: i64) -> Result<Vec<Schedule>, DbError> {
    select_schedules(
        conn,
        "WHERE state = 'active' AND next_slot_ms <= ?1 ORDER BY next_slot_ms, id",
        [now_ms],
    )
}

pub fn schedule(conn: &Connection, session_id: &str, id: &str) -> Result<Schedule, DbError> {
    select_schedules(conn, "WHERE session_id = ?1 AND id = ?2", [session_id, id])?
        .pop()
        .ok_or_else(|| schedule_not_found(id))
}

pub fn list_revision(schedules: &[Schedule], drafts: &[Draft]) -> String {
    let joined: Vec<String> = schedules
        .iter()
        .map(|item| format!("{}:{}", item.id, item.revision))
        .chain(
            drafts
                .iter()
                .map(|item| format!("{}:{}", item.id, item.revision)),
        )
        .collect();
    sha256_lower_hex(joined.join("\n").as_bytes())
        .chars()
        .take(REVISION_HEX_LEN)
        .collect()
}

const DRAFT_COLUMNS: &str = "id, session_id, state, proposed_by, source_message_id, revision, \
     title, prompt_md, schedule_json, question, schedule_id";

type DraftRow = (
    (String, String, String, String, Option<String>, String),
    (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
);

fn draft_row(r: &Row<'_>) -> rusqlite::Result<DraftRow> {
    Ok((
        (
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
        ),
        (r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?),
    ))
}

fn read_draft(row: DraftRow) -> Result<Draft, DbError> {
    let (
        (id, session_id, state, proposed_by, source_message_id, revision),
        (title, prompt_md, schedule, question, schedule_id),
    ) = row;
    let state = match (state.as_str(), schedule_id) {
        ("open", None) => DraftState::Open,
        ("confirmed", Some(schedule_id)) => DraftState::Confirmed { schedule_id },
        ("cancelled", None) => DraftState::Cancelled,
        _ => return Err(invalid_row("draft state", &id)),
    };
    let timing = match (schedule, question) {
        (Some(schedule), None) => DraftTiming::Ready(serde_json::from_str(&schedule)?),
        (None, Some(question)) => DraftTiming::Ask(ScheduleQuestion::from_column(&question)?),
        _ => return Err(invalid_row("draft timing", &id)),
    };
    Ok(Draft {
        id,
        session_id,
        state,
        proposed_by: ProposedBy::from_column(&proposed_by)?,
        source_message_id,
        revision,
        title,
        prompt_md,
        timing,
    })
}

pub fn open_drafts_of(conn: &Connection, session_id: &str) -> Result<Vec<Draft>, DbError> {
    conn.prepare(&format!(
        "SELECT {DRAFT_COLUMNS} FROM session_schedule_drafts \
         WHERE session_id = ?1 AND state = 'open' ORDER BY created_at_ms, id"
    ))?
    .query_map([session_id], draft_row)?
    .map(|row| read_draft(row?))
    .collect()
}

pub fn draft(conn: &Connection, session_id: &str, id: &str) -> Result<Draft, DbError> {
    let row = conn
        .query_row(
            &format!(
                "SELECT {DRAFT_COLUMNS} FROM session_schedule_drafts \
                 WHERE session_id = ?1 AND id = ?2"
            ),
            [session_id, id],
            draft_row,
        )
        .optional()?;
    read_draft(row.ok_or_else(|| draft_not_found(id))?)
}

fn open_draft(
    tx: &Connection,
    session_id: &str,
    id: &str,
    expected_revision: &str,
) -> Result<Draft, DbError> {
    let found = draft(tx, session_id, id)?;
    if found.state != DraftState::Open {
        return Err(conflict(
            DRAFT_CLOSED,
            "이미 확인했거나 취소한 예약 초안이에요.",
        ));
    }
    if found.revision != expected_revision {
        return Err(revision_conflict());
    }
    Ok(found)
}

pub fn earlier_receipt(
    conn: &Connection,
    request: Request<'_>,
) -> Result<Option<Receipt>, DbError> {
    let earlier: Option<(String, String)> = conn
        .query_row(
            "SELECT fingerprint, result_id FROM session_schedule_requests \
             WHERE session_id = ?1 AND request_id = ?2",
            [request.session_id, request.request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match earlier {
        None => Ok(None),
        Some((fingerprint, result_id)) if fingerprint == request.fingerprint => Ok(Some(Receipt {
            result_id,
            is_replay: true,
        })),
        Some(_) => Err(conflict(
            "request_id_reused",
            "requestId was already used for a different request",
        )),
    }
}

fn save_request(tx: &Connection, request: Request<'_>, result_id: &str) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO session_schedule_requests \
         (session_id, request_id, fingerprint, result_id, created_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            request.session_id,
            request.request_id,
            request.fingerprint,
            result_id,
            now_millis()
        ],
    )?;
    Ok(())
}

fn once(
    conn: &Connection,
    request: Request<'_>,
    apply: impl FnOnce(&Connection) -> Result<String, DbError>,
) -> Result<Receipt, DbError> {
    with_write_tx(conn, |tx| {
        if let Some(receipt) = earlier_receipt(tx, request)? {
            return Ok(receipt);
        }
        let result_id = apply(tx)?;
        save_request(tx, request, &result_id)?;
        Ok(Receipt {
            result_id,
            is_replay: false,
        })
    })
}

fn ensure_open_session(tx: &Connection, session_id: &str) -> Result<(), DbError> {
    match archived_because(tx, session_id)? {
        None => Ok(()),
        Some(PauseReason::ProjectArchived) => {
            Err(conflict("project_archived", "보관한 프로젝트예요."))
        }
        Some(_) => Err(conflict("session_archived", "보관한 대화예요.")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotAllowed {
    ProjectLeader,
    BoundWork,
    Automated,
    ReadOnlyChat,
    Archived(PauseReason),
}

impl NotAllowed {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectLeader => "pm_conversation",
            Self::BoundWork => "work_conversation",
            Self::Automated => "automated_conversation",
            Self::ReadOnlyChat => "read_only_conversation",
            Self::Archived(reason) => reason.as_str(),
        }
    }

    const fn message(self) -> &'static str {
        match self {
            Self::ProjectLeader => {
                "PM 대화에는 대화 예약을 만들 수 없어요. 프로젝트 자동화를 써 주세요."
            }
            Self::BoundWork | Self::Automated | Self::ReadOnlyChat => {
                "일반 대화에서만 예약을 만들 수 있어요."
            }
            Self::Archived(_) => "보관한 대화예요.",
        }
    }

    pub fn into_error(self) -> DbError {
        DbError::Conflict {
            code: match self {
                Self::Archived(PauseReason::ProjectArchived) => "project_archived",
                Self::Archived(_) => "session_archived",
                _ => "schedule_session_not_allowed",
            },
            message: self.message().to_string(),
        }
    }
}

pub fn archived_because(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<PauseReason>, DbError> {
    let (session, project): (bool, bool) = conn
        .query_row(
            "SELECT s.archived_at IS NOT NULL OR s.status = 'archived' OR s.deleted_at IS NOT NULL, \
                    p.archived_at IS NOT NULL \
             FROM sessions s LEFT JOIN projects p ON p.id = s.project_id WHERE s.id = ?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "session_not_found",
            message: format!("No such session {session_id}"),
        })?;
    Ok(if project {
        Some(PauseReason::ProjectArchived)
    } else if session {
        Some(PauseReason::SessionArchived)
    } else {
        None
    })
}

pub fn not_allowed(
    conn: &Connection,
    session: &SessionRecord,
) -> Result<Option<NotAllowed>, DbError> {
    if let Some(reason) = archived_because(conn, &session.id)? {
        return Ok(Some(NotAllowed::Archived(reason)));
    }
    let started_by = session.started_by["kind"]
        .as_str()
        .or_else(|| session.started_by.as_str())
        .unwrap_or_default();
    Ok(if matches!(session.role.as_str(), "pm" | "orchestrator") {
        Some(NotAllowed::ProjectLeader)
    } else if session.is_af_bound()
        || pm_work_task_for_session_on_conn(conn, &session.id)?.is_some()
    {
        Some(NotAllowed::BoundWork)
    } else if session.automation_run_id.is_some() || !matches!(started_by, "user" | "") {
        Some(NotAllowed::Automated)
    } else if is_read_only_chat(session.forked_from.as_ref()) {
        Some(NotAllowed::ReadOnlyChat)
    } else {
        None
    })
}

fn timing_columns(timing: &DraftTiming) -> Result<(Option<String>, Option<&'static str>), DbError> {
    Ok(match timing {
        DraftTiming::Ready(schedule) => (Some(serde_json::to_string(schedule)?), None),
        DraftTiming::Ask(question) => (None, Some(question.as_str())),
    })
}

pub fn create_draft(
    conn: &Connection,
    request: Request<'_>,
    new: &NewDraft,
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        ensure_open_session(tx, request.session_id)?;
        let now = now_millis();
        if new.proposed_by == ProposedBy::Agent {
            tx.execute(
                "UPDATE session_schedule_drafts \
                 SET state = 'cancelled', revision = ?3, updated_at_ms = ?4 \
                 WHERE session_id = ?1 AND source_message_id = ?2 \
                   AND proposed_by = 'agent' AND state = 'open'",
                params![
                    request.session_id,
                    new.source_message_id,
                    new_revision(),
                    now
                ],
            )?;
        }
        let id = new_id("sdr");
        let (schedule, question) = timing_columns(&new.timing)?;
        tx.execute(
            "INSERT INTO session_schedule_drafts \
             (id, session_id, state, proposed_by, source_message_id, revision, title, prompt_md, \
              schedule_json, question, created_at_ms, updated_at_ms) \
             VALUES (?1, ?2, 'open', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                id,
                request.session_id,
                new.proposed_by.as_str(),
                new.source_message_id,
                new_revision(),
                new.title,
                new.prompt_md,
                schedule,
                question,
                now
            ],
        )?;
        Ok(id)
    })
}

pub fn update_draft(
    conn: &Connection,
    request: Request<'_>,
    draft_id: &str,
    expected_revision: &str,
    (title, prompt_md, timing): (&str, &str, &DraftTiming),
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        ensure_open_session(tx, request.session_id)?;
        open_draft(tx, request.session_id, draft_id, expected_revision)?;
        let (schedule, question) = timing_columns(timing)?;
        tx.execute(
            "UPDATE session_schedule_drafts SET title = ?2, prompt_md = ?3, schedule_json = ?4, \
             question = ?5, revision = ?6, updated_at_ms = ?7 WHERE id = ?1",
            params![
                draft_id,
                title,
                prompt_md,
                schedule,
                question,
                new_revision(),
                now_millis()
            ],
        )?;
        Ok(draft_id.to_string())
    })
}

pub fn cancel_draft(
    conn: &Connection,
    request: Request<'_>,
    draft_id: &str,
    expected_revision: &str,
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        open_draft(tx, request.session_id, draft_id, expected_revision)?;
        tx.execute(
            "UPDATE session_schedule_drafts \
             SET state = 'cancelled', revision = ?2, updated_at_ms = ?3 WHERE id = ?1",
            params![draft_id, new_revision(), now_millis()],
        )?;
        Ok(draft_id.to_string())
    })
}

pub fn confirm_draft(
    conn: &Connection,
    request: Request<'_>,
    draft_id: &str,
    expected_revision: &str,
    (authority, next_slot_ms): (&Authority, i64),
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        ensure_open_session(tx, request.session_id)?;
        let found = open_draft(tx, request.session_id, draft_id, expected_revision)?;
        let DraftTiming::Ready(schedule) = &found.timing else {
            return Err(conflict(
                "schedule_draft_incomplete",
                "언제 반복할지 아직 정해지지 않았어요.",
            ));
        };
        let id = new_id("sch");
        let now = now_millis();
        tx.execute(
            "INSERT INTO session_schedules \
             (id, session_id, state, revision, title, prompt_md, schedule_json, autonomy, \
              elevation_grant, next_slot_ms, created_at_ms, updated_at_ms) \
             VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                id,
                request.session_id,
                new_revision(),
                found.title,
                found.prompt_md,
                serde_json::to_string(schedule)?,
                authority.autonomy,
                authority.elevation_grant,
                next_slot_ms,
                now
            ],
        )?;
        tx.execute(
            "UPDATE session_schedule_drafts \
             SET state = 'confirmed', schedule_id = ?2, revision = ?3, updated_at_ms = ?4 \
             WHERE id = ?1",
            params![draft_id, id, new_revision(), now],
        )?;
        Ok(id)
    })
}

fn expected_schedule(
    tx: &Connection,
    session_id: &str,
    id: &str,
    expected_revision: &str,
) -> Result<Schedule, DbError> {
    let found = schedule(tx, session_id, id)?;
    if found.revision == expected_revision {
        Ok(found)
    } else {
        Err(revision_conflict())
    }
}

pub fn update_schedule(
    conn: &Connection,
    request: Request<'_>,
    schedule_id: &str,
    expected_revision: &str,
    edit: &ScheduleEdit,
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        ensure_open_session(tx, request.session_id)?;
        let found = expected_schedule(tx, request.session_id, schedule_id, expected_revision)?;
        let authority = edit
            .reapproved
            .as_ref()
            .map_or(&found.authority, |(authority, _)| authority);
        tx.execute(
            "UPDATE session_schedules SET title = ?2, prompt_md = ?3, schedule_json = ?4, \
             autonomy = ?5, elevation_grant = ?6, next_slot_ms = COALESCE(?7, next_slot_ms), \
             revision = ?8, updated_at_ms = ?9 WHERE id = ?1",
            params![
                schedule_id,
                edit.title,
                edit.prompt_md,
                serde_json::to_string(&edit.schedule)?,
                authority.autonomy,
                authority.elevation_grant,
                edit.reapproved.as_ref().map(|(_, next)| next),
                new_revision(),
                now_millis()
            ],
        )?;
        Ok(schedule_id.to_string())
    })
}

pub fn set_schedule_state(
    conn: &Connection,
    request: Request<'_>,
    schedule_id: &str,
    expected_revision: &str,
    state: ScheduleState,
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        if matches!(state, ScheduleState::Active { .. }) {
            ensure_open_session(tx, request.session_id)?;
        }
        expected_schedule(tx, request.session_id, schedule_id, expected_revision)?;
        let (wire, reason, next_slot_ms) = match state {
            ScheduleState::Active { next_slot_ms } => ("active", None, Some(next_slot_ms)),
            ScheduleState::Paused(reason) => ("paused", Some(reason.as_str()), None),
        };
        tx.execute(
            "UPDATE session_schedules SET state = ?2, pause_reason = ?3, next_slot_ms = ?4, \
             revision = ?5, updated_at_ms = ?6 WHERE id = ?1",
            params![
                schedule_id,
                wire,
                reason,
                next_slot_ms,
                new_revision(),
                now_millis()
            ],
        )?;
        Ok(schedule_id.to_string())
    })
}

pub fn delete_schedule(
    conn: &Connection,
    request: Request<'_>,
    schedule_id: &str,
    expected_revision: &str,
) -> Result<Receipt, DbError> {
    once(conn, request, |tx| {
        expected_schedule(tx, request.session_id, schedule_id, expected_revision)?;
        tx.execute("DELETE FROM session_schedules WHERE id = ?1", [schedule_id])?;
        Ok(schedule_id.to_string())
    })
}

pub fn new_run_id() -> String {
    new_id("srun")
}

pub fn record_run_on_tx(
    tx: &Connection,
    schedule: &Schedule,
    run_id: &str,
    trigger: RunTrigger<'_>,
    decision: RunDecision<'_>,
) -> Result<(), DbError> {
    let (wire, reason, missed, turn_id) = match (decision, trigger) {
        (RunDecision::Started { turn_id }, _) => ("started", None, 0, Some(turn_id)),
        (RunDecision::Held { reason, missed }, RunTrigger::Slot(_)) => {
            ("skipped", Some(reason), missed, None)
        }
        (RunDecision::Held { reason, .. }, RunTrigger::Manual { .. }) => {
            ("rejected", Some(reason), 0, None)
        }
    };
    let added = tx.execute(
        "INSERT INTO session_schedule_runs \
         (id, schedule_id, session_id, run_key, trigger, slot_ms, decision, reason, missed_count, \
          autonomy, turn_id, created_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT(schedule_id, run_key) DO NOTHING",
        params![
            run_id,
            schedule.id,
            schedule.session_id,
            trigger.run_key(&schedule.id),
            trigger.as_str(),
            trigger.slot_ms(),
            wire,
            reason,
            missed,
            schedule.authority.autonomy,
            turn_id,
            now_millis()
        ],
    )?;
    match decision {
        RunDecision::Started { .. } if added == 0 => Err(run_taken()),
        _ => Ok(()),
    }
}

pub fn take_slot_on_tx(
    tx: &Connection,
    schedule: &Schedule,
    next_slot_ms: i64,
) -> Result<(), DbError> {
    let ScheduleState::Active {
        next_slot_ms: taken,
    } = schedule.state
    else {
        return Err(revision_conflict());
    };
    let changed = tx.execute(
        "UPDATE session_schedules SET next_slot_ms = ?4 \
         WHERE id = ?1 AND revision = ?2 AND state = 'active' AND next_slot_ms = ?3",
        params![schedule.id, schedule.revision, taken, next_slot_ms],
    )?;
    if changed == 1 {
        Ok(())
    } else {
        Err(revision_conflict())
    }
}

pub fn finish_manual_run_on_tx(
    tx: &Connection,
    request: Request<'_>,
    schedule: &Schedule,
    run_id: &str,
) -> Result<(), DbError> {
    if earlier_receipt(tx, request)?.is_some() {
        return Err(run_taken());
    }
    expected_schedule(tx, &schedule.session_id, &schedule.id, &schedule.revision)?;
    save_request(tx, request, run_id)
}

const RUN_SELECT: &str = "SELECT r.id, r.schedule_id, r.session_id, r.run_key, r.trigger, \
     r.slot_ms, r.decision, r.reason, r.missed_count, r.turn_id, r.resumed_turn_id, \
     COALESCE(t.status, r.settled_status), t.started_at, COALESCE(t.completed_at, r.settled_at), \
     t.error, r.created_at_ms \
     FROM session_schedule_runs r \
     LEFT JOIN turns t ON t.session_id = r.session_id \
      AND t.id = COALESCE(r.resumed_turn_id, r.turn_id)";

fn run_row(r: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        schedule_id: r.get(1)?,
        session_id: r.get(2)?,
        run_key: r.get(3)?,
        trigger: r.get(4)?,
        slot_ms: r.get(5)?,
        decision: r.get(6)?,
        reason: r.get(7)?,
        missed_count: r.get(8)?,
        turn_id: r.get(9)?,
        resumed_turn_id: r.get(10)?,
        turn_status: r.get(11)?,
        started_at: r.get(12)?,
        ended_at: r.get(13)?,
        error: r.get(14)?,
        created_at_ms: r.get(15)?,
    })
}

pub fn run(conn: &Connection, session_id: &str, run_id: &str) -> Result<Run, DbError> {
    conn.query_row(
        &format!("{RUN_SELECT} WHERE r.session_id = ?1 AND r.id = ?2"),
        [session_id, run_id],
        run_row,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "schedule_run_not_found",
        message: format!("No such schedule run {run_id}"),
    })
}

pub fn runs_of(
    conn: &Connection,
    session_id: &str,
    schedule_id: &str,
    before: Option<(i64, &str)>,
    limit: usize,
) -> Result<Vec<Run>, DbError> {
    let (before_ms, before_id) = before.unwrap_or((i64::MAX, ""));
    Ok(conn
        .prepare(&format!(
            "{RUN_SELECT} WHERE r.schedule_id = ?1 AND r.session_id = ?2 \
             AND (r.created_at_ms, r.id) < (?3, ?4) \
             ORDER BY r.created_at_ms DESC, r.id DESC LIMIT ?5"
        ))?
        .query_map(
            params![
                schedule_id,
                session_id,
                before_ms,
                before_id,
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            run_row,
        )?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn active_run(conn: &Connection, schedule_id: &str) -> Result<Option<Run>, DbError> {
    Ok(conn
        .query_row(
            &format!(
                "{RUN_SELECT} WHERE r.schedule_id = ?1 \
                 AND t.status IN ('queued', 'starting', 'running', 'waiting') \
                 ORDER BY r.created_at_ms DESC LIMIT 1"
            ),
            [schedule_id],
            run_row,
        )
        .optional()?)
}

pub fn running_schedule_autonomies_on_conn(
    conn: &Connection,
) -> Result<Vec<(String, String)>, DbError> {
    if !has_table(conn, "session_schedule_runs")? {
        return Ok(Vec::new());
    }
    Ok(conn
        .prepare(
            "SELECT t.session_id, r.autonomy FROM turns t \
             JOIN session_schedule_runs r ON r.session_id = t.session_id \
              AND t.id IN (r.turn_id, r.resumed_turn_id) \
             WHERE t.status IN ('running', 'starting')",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn approved_autonomy_of_turn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT autonomy FROM session_schedule_runs \
             WHERE session_id = ?1 AND ?2 IN (turn_id, resumed_turn_id) LIMIT 1",
            [session_id, turn_id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn follow_resumed_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    cut_turn_id: &str,
    new_turn_id: &str,
) -> Result<(), DbError> {
    if cut_turn_id != new_turn_id && has_table(conn, "session_schedule_runs")? {
        conn.execute(
            "UPDATE session_schedule_runs SET resumed_turn_id = ?3 \
             WHERE session_id = ?1 AND ?2 IN (turn_id, resumed_turn_id)",
            [session_id, cut_turn_id, new_turn_id],
        )?;
    }
    Ok(())
}

pub fn check_delete_on_tx(
    tx: &Connection,
    session_id: &str,
    mode: DeleteSchedules<'_>,
) -> Result<(), DbError> {
    let schedules = schedules_of(tx, session_id)?;
    let has_active = schedules
        .iter()
        .any(|item| matches!(item.state, ScheduleState::Active { .. }));
    match mode {
        DeleteSchedules::RefuseActive if has_active => Err(conflict(
            ACTIVE_SCHEDULES,
            "켜진 예약이 있어요. 예약도 함께 지울지 확인해 주세요.",
        )),
        DeleteSchedules::Cascade { expected_revision }
            if list_revision(&schedules, &[]) != expected_revision =>
        {
            Err(revision_conflict())
        }
        DeleteSchedules::RefuseActive | DeleteSchedules::Cascade { .. } => Ok(()),
    }
}

pub fn settle_runs_of_deleted_session_on_tx(
    tx: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if has_table(tx, "session_schedule_runs")? {
        tx.execute(
            "UPDATE session_schedule_runs SET (settled_status, settled_at) = ( \
                 SELECT t.status, t.completed_at FROM turns t \
                 WHERE t.session_id = session_schedule_runs.session_id \
                   AND t.id = COALESCE(session_schedule_runs.resumed_turn_id, \
                                       session_schedule_runs.turn_id)) \
             WHERE session_id = ?1 AND turn_id IS NOT NULL",
            [session_id],
        )?;
    }
    Ok(())
}
