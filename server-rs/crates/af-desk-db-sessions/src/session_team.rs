use std::collections::HashMap;

use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;

use crate::SessionsDb;
use crate::pm_swarm::work::WORK_SESSION_PURPOSE;
use crate::session_cli_processes::is_session_stopping_on_conn;
use af_desk_db_core::DbError;

const RAN_TURNS_SQL: &str = "SELECT id, status, stop_reason, \
     CASE WHEN json_valid(error) THEN json_extract(error, '$.code') END, completed_at \
     FROM turns WHERE session_id = ?1 AND status != 'queued' \
     AND NOT (status = 'interrupted' AND EXISTS (\
         SELECT 1 FROM items WHERE items.session_id = turns.session_id \
           AND items.thread_id = turns.thread_id AND items.turn_id = turns.id \
           AND items.kind = 'user_message' AND items.status = 'cancelled')) \
     ORDER BY started_at DESC, rowid DESC";

const CARDS_SQL: &str = "SELECT i.turn_id, i.thread_id, i.data, i.created_at, i.updated_at \
     FROM threads t CROSS JOIN items i \
       ON i.session_id = t.session_id AND i.thread_id = t.id AND i.kind = 'subagent' \
     WHERE t.session_id = ?1 AND json_valid(i.data) \
       AND i.turn_id IN (SELECT value FROM json_each(?2)) \
     ORDER BY i.position";

const TEAM_PARENTS_SQL: &str = "SELECT s.id FROM sessions s \
     WHERE s.role = 'pm' AND s.project_id IS NOT NULL AND s.deleted_at IS NULL \
       AND s.archived_at IS NULL AND s.status != 'archived' \
       AND EXISTS (SELECT 1 FROM threads t CROSS JOIN items i \
           ON i.session_id = t.session_id AND i.thread_id = t.id AND i.kind = 'subagent' \
           WHERE t.session_id = s.id) \
     ORDER BY s.id";

const LIVE_TEAM_SESSIONS_SQL: &str = "SELECT s.id, \
       CASE WHEN s.purpose = ?1 THEN s.parent_session_id END FROM sessions s \
     WHERE s.deleted_at IS NULL \
       AND EXISTS (SELECT 1 FROM threads t CROSS JOIN items i \
           ON i.session_id = t.session_id AND i.thread_id = t.id AND i.kind = 'subagent' \
           WHERE t.session_id = s.id) \
       AND EXISTS (SELECT 1 FROM turns r WHERE r.session_id = s.id \
           AND (r.status IN ('starting', 'running') OR r.completed_at >= ?2)) \
     ORDER BY s.id";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamScope {
    RecentTurns,
    AllTurns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeammateWait {
    Turn,
    Approval,
    UsageLimit,
}

impl TeammateWait {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "turn" => Some(Self::Turn),
            "approval" => Some(Self::Approval),
            "usage_limit" => Some(Self::UsageLimit),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::Approval => "approval",
            Self::UsageLimit => "usage_limit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeammateState {
    Working,
    Waiting(TeammateWait),
    Done,
    Failed,
    Declined,
    Cancelled,
    Unconfirmed,
}

impl TeammateState {
    fn of_card(card: &Value) -> Self {
        match card["status"].as_str() {
            Some("completed") => Self::Done,
            Some("failed") => Self::Failed,
            Some("declined") => Self::Declined,
            Some("cancelled") if card["unconfirmed"] != true => Self::Cancelled,
            Some("in_progress") => card["waiting"]
                .as_str()
                .and_then(TeammateWait::parse)
                .map_or(Self::Working, Self::Waiting),
            _ => Self::Unconfirmed,
        }
    }

    pub const fn is_open(self) -> bool {
        matches!(self, Self::Working | Self::Waiting(_))
    }

    pub const fn status(self) -> &'static str {
        match self {
            Self::Working | Self::Waiting(_) => "in_progress",
            Self::Done => "completed",
            Self::Failed => "failed",
            Self::Declined => "declined",
            Self::Cancelled | Self::Unconfirmed => "cancelled",
        }
    }

    pub const fn agent_status(self) -> AgentStatus {
        match self {
            Self::Working => AgentStatus::Running,
            Self::Waiting(TeammateWait::Turn | TeammateWait::Approval) => AgentStatus::Waiting,
            Self::Waiting(TeammateWait::UsageLimit) => AgentStatus::Blocked,
            Self::Done => AgentStatus::Done,
            Self::Failed => AgentStatus::Failed,
            Self::Declined | Self::Cancelled => AgentStatus::Cancelled,
            Self::Unconfirmed => AgentStatus::Unconfirmed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Running,
    Waiting,
    Blocked,
    Done,
    Failed,
    Cancelled,
    Unconfirmed,
}

impl AgentStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Unconfirmed => "unconfirmed",
        }
    }

    pub const fn is_active(self) -> bool {
        match self {
            Self::Running | Self::Waiting | Self::Blocked => true,
            Self::Done | Self::Failed | Self::Cancelled | Self::Unconfirmed => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeammateKind {
    Member,
    Watcher,
}

impl TeammateKind {
    pub fn of_role(role: Option<&str>) -> Self {
        match role {
            Some("coordinator" | "monitor" | "narrator") => Self::Watcher,
            _ => Self::Member,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Teammate {
    pub child_thread_id: String,
    pub parent_thread_id: String,
    pub item_id: String,
    pub turn_id: String,
    pub title: Option<String>,
    pub role: Option<String>,
    pub model: Option<String>,
    pub summary: Option<String>,
    pub total_tokens: Option<u64>,
    pub state: TeammateState,
    pub kind: TeammateKind,
    pub started_at: String,
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamStopReason {
    User,
    Estop,
    Timeout,
    ServerRestarted,
    Denied,
    Other,
}

impl TeamStopReason {
    fn of_stop(raw: &str, error_code: Option<&str>) -> Self {
        match (raw, error_code) {
            ("user_stop", _) => Self::User,
            ("policy_stop", None | Some("" | "estop_active")) => Self::Estop,
            ("server_restart", _) => Self::ServerRestarted,
            _ => Self::Other,
        }
    }

    fn of_failure(code: &str) -> Option<Self> {
        match code {
            "turn_timeout" | "cli_timeout" => Some(Self::Timeout),
            "tool_denied" => Some(Self::Denied),
            _ => None,
        }
    }

    pub const fn as_str(self) -> Option<&'static str> {
        match self {
            Self::User => Some("user"),
            Self::Estop => Some("estop"),
            Self::Timeout => Some("timeout"),
            Self::ServerRestarted => Some("server_restarted"),
            Self::Denied => Some("denied"),
            Self::Other => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamState {
    Running,
    Stopping(TeamStopReason),
    Stopped(TeamStopReason),
    Finished,
}

impl TeamState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping(_) => "stopping",
            Self::Stopped(_) => "stopped",
            Self::Finished => "finished",
        }
    }

    pub const fn stop_reason(self) -> Option<&'static str> {
        match self {
            Self::Stopping(reason) | Self::Stopped(reason) => reason.as_str(),
            Self::Running | Self::Finished => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TeamCounts {
    pub running: usize,
    pub waiting: usize,
    pub blocked: usize,
    pub done: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub unconfirmed: usize,
}

impl TeamCounts {
    pub fn add(&mut self, status: AgentStatus) {
        let cell = match status {
            AgentStatus::Running => &mut self.running,
            AgentStatus::Waiting => &mut self.waiting,
            AgentStatus::Blocked => &mut self.blocked,
            AgentStatus::Done => &mut self.done,
            AgentStatus::Failed => &mut self.failed,
            AgentStatus::Cancelled => &mut self.cancelled,
            AgentStatus::Unconfirmed => &mut self.unconfirmed,
        };
        *cell += 1;
    }

    pub const fn active(&self) -> usize {
        self.running + self.waiting + self.blocked
    }

    pub const fn past(&self) -> usize {
        self.done + self.failed + self.cancelled + self.unconfirmed
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTeam {
    pub members: Vec<Teammate>,
    pub state: Option<TeamState>,
    pub turn_ids: Vec<String>,
}

impl SessionTeam {
    pub fn counts(&self) -> TeamCounts {
        let mut counts = TeamCounts::default();
        for member in &self.members {
            match member.kind {
                TeammateKind::Member => counts.add(member.state.agent_status()),
                TeammateKind::Watcher => {}
            }
        }
        counts
    }
}

enum TurnPhase {
    Open { stop: Option<TeamStopReason> },
    CutShort(TeamStopReason),
    Completed,
}

struct RanTurn {
    id: String,
    phase: TurnPhase,
    completed_at: Option<String>,
}

fn ran_turns(
    conn: &Connection,
    session_id: &str,
    scope: TeamScope,
) -> Result<Vec<RanTurn>, DbError> {
    let mut stmt = conn.prepare_cached(RAN_TURNS_SQL)?;
    let mut rows = stmt.query([session_id])?;
    let mut turns = Vec::new();
    while let Some(row) = rows.next()? {
        let status: String = row.get(1)?;
        let error_code: Option<String> = row.get(3)?;
        let error_code = error_code.as_deref();
        let stop = row
            .get::<_, Option<String>>(2)?
            .map(|raw| TeamStopReason::of_stop(&raw, error_code));
        let failure = error_code.and_then(TeamStopReason::of_failure);
        let phase = match status.as_str() {
            "starting" | "running" => TurnPhase::Open { stop },
            "interrupted" => TurnPhase::CutShort(stop.unwrap_or(TeamStopReason::Other)),
            "failed" => TurnPhase::CutShort(failure.unwrap_or(TeamStopReason::Other)),
            _ => TurnPhase::Completed,
        };
        let is_over = !matches!(phase, TurnPhase::Open { .. });
        turns.push(RanTurn {
            id: row.get(0)?,
            phase,
            completed_at: row.get(4)?,
        });
        if is_over && scope == TeamScope::RecentTurns {
            break;
        }
    }
    turns.reverse();
    Ok(turns)
}

fn teammate(
    row: &rusqlite::Row<'_>,
    turns: &HashMap<&str, &RanTurn>,
) -> Result<Option<Teammate>, DbError> {
    let card: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
    let text = |key: &str| card[key].as_str().map(str::to_string);
    let turn_id: String = row.get(0)?;
    let (Some(child_thread_id), Some(item_id), Some(turn)) = (
        text("childThreadId"),
        text("id"),
        turns.get(turn_id.as_str()),
    ) else {
        return Ok(None);
    };
    let shown = TeammateState::of_card(&card);
    let is_turn_open = matches!(turn.phase, TurnPhase::Open { .. });
    let (state, ended_at) = match (shown.is_open(), is_turn_open) {
        (true, true) => (shown, None),
        (true, false) => (TeammateState::Unconfirmed, turn.completed_at.clone()),
        (false, _) => (shown, Some(row.get(4)?)),
    };
    let role = text("agentType");
    Ok(Some(Teammate {
        child_thread_id,
        parent_thread_id: row.get(1)?,
        item_id,
        turn_id,
        title: text("description"),
        kind: TeammateKind::of_role(role.as_deref()),
        role,
        model: text("model"),
        summary: text("summary"),
        total_tokens: card["stats"]["totalTokens"].as_u64(),
        state,
        started_at: row.get(3)?,
        ended_at,
    }))
}

fn latest_by_teammate(cards: Vec<Teammate>) -> Vec<Teammate> {
    let mut members: Vec<Teammate> = Vec::new();
    for card in cards {
        match members
            .iter_mut()
            .find(|known| known.child_thread_id == card.child_thread_id)
        {
            Some(known) => {
                let has_known_end =
                    !known.state.is_open() && known.state != TeammateState::Unconfirmed;
                let is_reopened_here = known.turn_id == card.turn_id && card.state.is_open();
                let is_stale =
                    has_known_end && (card.state == TeammateState::Unconfirmed || is_reopened_here);
                if !is_stale {
                    *known = card;
                }
            }
            None => members.push(card),
        }
    }
    members
}

fn team_state(turn: &RanTurn, has_live_cli: bool) -> TeamState {
    match turn.phase {
        TurnPhase::Open { stop: None } => TeamState::Running,
        TurnPhase::Open { stop: Some(reason) } => TeamState::Stopping(reason),
        TurnPhase::CutShort(reason) => {
            if has_live_cli {
                TeamState::Stopping(reason)
            } else {
                TeamState::Stopped(reason)
            }
        }
        TurnPhase::Completed => TeamState::Finished,
    }
}

pub fn session_team_on_conn(
    conn: &Connection,
    session_id: &str,
    scope: TeamScope,
) -> Result<SessionTeam, DbError> {
    let has_live_cli = is_session_stopping_on_conn(conn, session_id)?;
    let turns = ran_turns(conn, session_id, scope)?;
    let by_id: HashMap<&str, &RanTurn> =
        turns.iter().map(|turn| (turn.id.as_str(), turn)).collect();
    let ids: Vec<&str> = turns.iter().map(|turn| turn.id.as_str()).collect();
    let mut cards = Vec::new();
    let mut stmt = conn.prepare_cached(CARDS_SQL)?;
    let mut rows = stmt.query(params![session_id, serde_json::to_string(&ids)?])?;
    while let Some(row) = rows.next()? {
        cards.extend(teammate(row, &by_id)?);
    }
    let team_turns: Vec<&RanTurn> = turns
        .iter()
        .filter(|turn| {
            cards
                .iter()
                .any(|card| card.turn_id == turn.id && card.kind == TeammateKind::Member)
        })
        .collect();
    cards.sort_by_key(|card| ids.iter().position(|id| *id == card.turn_id));
    let members = latest_by_teammate(cards);
    if !members
        .iter()
        .any(|member| member.kind == TeammateKind::Member)
    {
        return Ok(SessionTeam {
            members,
            ..SessionTeam::default()
        });
    }
    Ok(SessionTeam {
        members,
        state: team_turns.last().map(|turn| team_state(turn, has_live_cli)),
        turn_ids: team_turns.iter().map(|turn| turn.id.clone()).collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTeamSession {
    pub session_id: String,
    pub work_parent_id: Option<String>,
}

impl SessionsDb<'_> {
    pub fn list_live_team_sessions(
        &self,
        ended_since: &str,
    ) -> Result<Vec<LiveTeamSession>, DbError> {
        self.with_read_conn(|conn| {
            let mut stmt = conn.prepare_cached(LIVE_TEAM_SESSIONS_SQL)?;
            Ok(stmt
                .query_map(params![WORK_SESSION_PURPOSE, ended_since], |row| {
                    Ok(LiveTeamSession {
                        session_id: row.get(0)?,
                        work_parent_id: row.get(1)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn list_pm_team_parents(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(TEAM_PARENTS_SQL)?;
            Ok(stmt
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }
}
