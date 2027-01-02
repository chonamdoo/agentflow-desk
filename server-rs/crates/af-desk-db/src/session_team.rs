use rusqlite::{Connection, params};

use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_core::team_budget::{
    has_provisional_team_tokens_on_conn, ran_a_turn_without_usage_on_conn,
    recorded_team_key_on_conn, task_team_key_on_conn, team_tokens_on_conn,
};
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_team::*;
use af_desk_db_usage::TokenCells;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamUsagePrecision {
    Exact,
    Partial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamUsage {
    pub used_tokens: i64,
    pub precision: TeamUsagePrecision,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamReading {
    pub team: SessionTeam,
    pub usage: TeamUsage,
}

impl DeskDb {
    pub fn read_session_team(
        &self,
        session_id: &str,
        scope: TeamScope,
    ) -> Result<TeamReading, DbError> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            read_session_team_on_conn(&tx, session_id, scope)
        })
    }

    pub fn list_pm_team_parents(&self) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).list_pm_team_parents()
    }

    pub fn list_live_team_sessions(
        &self,
        ended_since: &str,
    ) -> Result<Vec<LiveTeamSession>, DbError> {
        SessionsDb(&self.handle).list_live_team_sessions(ended_since)
    }
}

pub fn read_session_team_on_conn(
    conn: &Connection,
    session_id: &str,
    scope: TeamScope,
) -> Result<TeamReading, DbError> {
    let team = session_team_on_conn(conn, session_id, scope)?;
    let usage = turns_usage_on_conn(conn, session_id, &team.turn_ids, scope)?;
    Ok(TeamReading { team, usage })
}

fn turns_usage_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_ids: &[String],
    scope: TeamScope,
) -> Result<TeamUsage, DbError> {
    let Some(last_turn) = turn_ids.last() else {
        return Ok(TeamUsage {
            used_tokens: 0,
            precision: TeamUsagePrecision::Exact,
        });
    };
    let task_key = match scope {
        TeamScope::AllTurns => task_team_key_on_conn(conn, session_id)?,
        TeamScope::RecentTurns => None,
    };
    let team = match task_key {
        Some(key) => Some((key, Default::default())),
        None => recorded_team_key_on_conn(conn, session_id, last_turn)?.map(|key| (key, turn_ids)),
    };
    if let Some((key, own_turns)) = team {
        let is_exact = !has_provisional_team_tokens_on_conn(conn, &key)?
            && !ran_a_turn_without_usage_on_conn(conn, session_id, &key, own_turns)?;
        return Ok(TeamUsage {
            used_tokens: team_tokens_on_conn(conn, &key)?,
            precision: precision_of(is_exact),
        });
    }
    let mut stmt = conn.prepare_cached(
        "SELECT input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, \
         provisional FROM usage_ledger \
         WHERE session_id = ?1 AND turn_id IN (SELECT value FROM json_each(?2))",
    )?;
    let mut rows = stmt.query(params![session_id, serde_json::to_string(turn_ids)?])?;
    let mut cells = TokenCells::default();
    let mut exact_turns = 0;
    while let Some(row) = rows.next()? {
        cells = cells.plus(TokenCells {
            input_tokens: row.get(0)?,
            output_tokens: row.get(1)?,
            cache_read_tokens: row.get(2)?,
            cache_write_tokens: row.get(3)?,
            ..TokenCells::default()
        });
        if row.get::<_, i64>(4)? == 0 {
            exact_turns += 1;
        }
    }
    Ok(TeamUsage {
        used_tokens: cells.weighted(),
        precision: precision_of(exact_turns == turn_ids.len()),
    })
}

fn precision_of(is_exact: bool) -> TeamUsagePrecision {
    if is_exact {
        TeamUsagePrecision::Exact
    } else {
        TeamUsagePrecision::Partial
    }
}
