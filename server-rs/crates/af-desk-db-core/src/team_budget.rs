use rusqlite::{Connection, OptionalExtension, params};

use crate::models::TURN_STOP_REASON_SERVER_RESTART;
use crate::{DbError, new_uuid, now_millis};

pub const RECOVERY_TURN_KIND: &str = "resume_recovery";
pub const TEAM_LIMIT_TOKENS: i64 = 1_000_000;
pub const CACHE_READ_DISCOUNT: i64 = 10;
pub const TEAM_WARNING_PERCENT: i64 = 80;
pub const TEAM_BUDGET_SPENT: &str = "team_budget_spent";
pub const TEAM_BUDGET_WARNING: &str = "team_budget_warning";
pub const TEAM_BUDGET_SPENT_MESSAGE: &str = "이 팀이 정한 양을 모두 써서 멈췄어요. 이어 하기를 누르거나 말을 보내면 100만을 더 쓸 수 있어요.";

pub const RAN_TURN_SQL: &str = "(turns.status <> 'queued' \
     AND NOT (turns.status = 'interrupted' AND EXISTS (\
         SELECT 1 FROM items WHERE items.session_id = turns.session_id \
           AND items.thread_id = turns.thread_id AND items.turn_id = turns.id \
           AND items.kind = 'user_message' AND items.status = 'cancelled')))";
pub const RAN_AT_SQL: &str = "CASE WHEN turns.status IN ('running', 'starting') THEN '~' \
     ELSE COALESCE(turns.completed_at, turns.started_at) END";

fn period_flag(session_id: &str) -> String {
    format!("team_period:{session_id}")
}

pub fn plan_team_key(plan_id: &str) -> String {
    format!("plan:{plan_id}")
}

fn flag_on_conn(conn: &Connection, key: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row("SELECT value FROM desk_flags WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

pub fn task_team_key_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT team_key FROM pm_swarm_slices \
             WHERE session_id = ?1 AND team_key IS NOT NULL ORDER BY rowid DESC LIMIT 1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn current_team_key_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<String>, DbError> {
    match task_team_key_on_conn(conn, session_id)? {
        Some(key) => Ok(Some(key)),
        None => {
            if let Some(key) = flag_on_conn(conn, &period_flag(session_id))? {
                return Ok(Some(key));
            }
            if let Some(cut) = cut_team_turn_on_conn(conn, session_id, None)? {
                return recorded_team_key_on_conn(conn, session_id, &cut);
            }
            Ok(None)
        }
    }
}

pub fn recorded_team_key_on_conn(
    conn: &Connection,
    session_id: &str,
    ledger_turn_id: &str,
) -> Result<Option<String>, DbError> {
    let turn_id = base_turn_id(ledger_turn_id);
    Ok(conn
        .query_row(
            "SELECT team_key FROM turns WHERE session_id = ?1 AND id = ?2 AND team_key IS NOT NULL \
             UNION ALL SELECT team_key FROM usage_ledger \
             WHERE session_id = ?1 AND team_key IS NOT NULL \
               AND (turn_id = ?2 OR substr(turn_id, 1, length(?2) + 1) = ?2 || ':') \
             LIMIT 1",
            params![session_id, turn_id],
            |r| r.get(0),
        )
        .optional()?)
}

fn base_turn_id(ledger_turn_id: &str) -> &str {
    ledger_turn_id
        .split_once(':')
        .map_or(ledger_turn_id, |(turn_id, _)| turn_id)
}

pub fn has_teammate_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads t CROSS JOIN items i \
           ON i.session_id = t.session_id AND i.thread_id = t.id AND i.kind = 'subagent' \
         WHERE t.session_id = ?1 AND i.turn_id = ?2 AND json_valid(i.data) \
           AND COALESCE(json_extract(i.data, '$.agentType'), '') \
               NOT IN ('coordinator', 'monitor', 'narrator'))",
        params![session_id, turn_id],
        |r| r.get(0),
    )?)
}

pub fn previous_turn_was_cut_by_restart_on_conn(
    conn: &Connection,
    session_id: &str,
    before_turn: Option<&str>,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare_cached(&ran_before_sql("stop_reason"))?;
    let mut rows = stmt.query(params![session_id, before_turn])?;
    let stop_reason: Option<String> = match rows.next()? {
        Some(row) => row.get(0)?,
        None => None,
    };
    Ok(stop_reason.as_deref() == Some(TURN_STOP_REASON_SERVER_RESTART))
}

pub fn continues_cut_team_on_conn(
    conn: &Connection,
    session_id: &str,
    before_turn: Option<&str>,
) -> Result<bool, DbError> {
    Ok(cut_team_turn_on_conn(conn, session_id, before_turn)?.is_some())
}

pub fn cut_team_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    before_turn: Option<&str>,
) -> Result<Option<String>, DbError> {
    let mut stmt = conn.prepare_cached(&ran_before_sql(
        "id, status, COALESCE(kind, '') = ?3, team_key IS NULL AND EXISTS(SELECT 1 FROM items i \
          WHERE i.session_id = turns.session_id AND i.turn_id = turns.id AND i.kind = 'user_message' \
          AND json_extract(i.data, '$.input.origin') = 'owner')",
    ))?;
    let mut rows = stmt.query(params![session_id, before_turn, RECOVERY_TURN_KIND])?;
    let mut latest_pinned = None;
    while let Some(row) = rows.next()? {
        let (turn_id, status, is_recovery): (String, String, bool) =
            (row.get(0)?, row.get(1)?, row.get(2)?);
        if !matches!(status.as_str(), "interrupted" | "failed") {
            return Ok(None);
        }
        if has_teammate_on_conn(conn, session_id, &turn_id)? {
            return Ok(Some(latest_pinned.unwrap_or(turn_id)));
        }
        if latest_pinned.is_none()
            && recorded_team_key_on_conn(conn, session_id, &turn_id)?.is_some()
        {
            latest_pinned = Some(turn_id.clone());
        }
        if row.get::<_, bool>(3)?
            || (!is_recovery && used_tokens_outside_a_team_on_conn(conn, session_id, &turn_id)?)
        {
            return Ok(None);
        }
    }
    Ok(None)
}

fn ran_before_sql(columns: &str) -> String {
    format!(
        "SELECT {columns} FROM turns WHERE session_id = ?1 AND {RAN_TURN_SQL} \
           AND (?2 IS NULL OR ({RAN_AT_SQL}, rowid) < \
               (SELECT {RAN_AT_SQL}, rowid FROM turns WHERE session_id = ?1 AND id = ?2)) \
         ORDER BY {RAN_AT_SQL} DESC, rowid DESC"
    )
}

pub fn used_tokens_outside_a_team_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM usage_ledger \
         WHERE session_id = ?1 AND team_key IS NULL \
           AND (turn_id = ?2 OR substr(turn_id, 1, length(?2) + 1) = ?2 || ':'))",
        params![session_id, turn_id],
        |r| r.get(0),
    )? && recorded_team_key_on_conn(conn, session_id, turn_id)?.is_none())
}

fn pin_key_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
    key: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE turns SET team_key = ?3 WHERE session_id = ?1 AND id = ?2 AND team_key IS NULL",
        params![session_id, turn_id, key],
    )?;
    Ok(())
}

fn claim_provider_team_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<String, DbError> {
    let flag = period_flag(session_id);
    if let Some(key) = flag_on_conn(conn, &flag)? {
        return Ok(key);
    }
    let key = recorded_team_key_on_conn(conn, session_id, turn_id)?
        .unwrap_or_else(|| format!("team:{session_id}:{turn_id}"));
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
        params![flag, key, now_millis()],
    )?;
    pin_key_on_conn(conn, session_id, turn_id, &key)?;
    claim_usage_of_turn_on_conn(conn, session_id, turn_id, &key)?;
    Ok(key)
}

pub fn pin_turn_team_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
    continues_provider: bool,
) -> Result<(), DbError> {
    let key = if let Some(key) = task_team_key_on_conn(conn, session_id)? {
        key
    } else if continues_provider
        && let Some(cut) = cut_team_turn_on_conn(conn, session_id, Some(turn_id))?
    {
        claim_provider_team_on_conn(conn, session_id, &cut)?
    } else {
        return Ok(());
    };
    pin_key_on_conn(conn, session_id, turn_id, &key)
}

pub fn team_key_for_usage_on_conn(
    conn: &Connection,
    session_id: &str,
    ledger_turn_id: &str,
) -> Result<Option<String>, DbError> {
    if let Some(key) = recorded_team_key_on_conn(conn, session_id, ledger_turn_id)? {
        return Ok(Some(key));
    }
    let turn_id = base_turn_id(ledger_turn_id);
    if !has_teammate_on_conn(conn, session_id, turn_id)? {
        return Ok(None);
    }
    let key = if is_latest_turn_on_conn(conn, session_id, turn_id)? {
        claim_provider_team_on_conn(conn, session_id, turn_id)?
    } else {
        format!("team:{session_id}:{turn_id}")
    };
    pin_key_on_conn(conn, session_id, turn_id, &key)?;
    Ok(Some(key))
}

fn is_latest_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        &format!(
            "SELECT NOT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
               AND {RAN_TURN_SQL} AND ({RAN_AT_SQL}, rowid) > \
                   (SELECT {RAN_AT_SQL}, rowid FROM turns WHERE session_id = ?1 AND id = ?2))"
        ),
        params![session_id, turn_id],
        |r| r.get(0),
    )?)
}

pub fn team_tokens_on_conn(conn: &Connection, team_key: &str) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(input_tokens + cache_write_tokens + output_tokens), 0) \
           + COALESCE(SUM(cache_read_tokens), 0) / ?2 \
         FROM usage_ledger WHERE team_key = ?1",
        params![team_key, CACHE_READ_DISCOUNT],
        |r| r.get(0),
    )?)
}

pub fn has_provisional_team_tokens_on_conn(
    conn: &Connection,
    team_key: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM usage_ledger WHERE team_key = ?1 AND provisional <> 0)",
        [team_key],
        |r| r.get(0),
    )?)
}

pub fn is_key_spent_on_conn(conn: &Connection, team_key: &str) -> Result<bool, DbError> {
    Ok(team_tokens_on_conn(conn, team_key)? >= TEAM_LIMIT_TOKENS)
}

pub fn is_team_spent_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    match current_team_key_on_conn(conn, session_id)? {
        Some(key) => is_key_spent_on_conn(conn, &key),
        None => Ok(false),
    }
}

pub fn is_turn_team_spent_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    match recorded_team_key_on_conn(conn, session_id, turn_id)? {
        Some(key) => is_key_spent_on_conn(conn, &key),
        None => is_team_spent_on_conn(conn, session_id),
    }
}

pub fn claim_team_warning_on_conn(conn: &Connection, team_key: &str) -> Result<bool, DbError> {
    claim_once(conn, "team_warned", team_key)
}

pub fn claim_team_stop_notice_on_conn(conn: &Connection, team_key: &str) -> Result<bool, DbError> {
    claim_once(conn, "team_spent", team_key)
}

fn claim_once(conn: &Connection, prefix: &str, team_key: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, '1', ?2)",
        params![format!("{prefix}:{team_key}"), now_millis()],
    )? > 0)
}

pub fn end_session_team_period_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [period_flag(session_id)],
    )?;
    Ok(())
}

pub fn start_session_team_period_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if let Some(cut) = cut_team_turn_on_conn(conn, session_id, None)? {
        let previous = recorded_team_key_on_conn(conn, session_id, &cut)?
            .or(flag_on_conn(conn, &period_flag(session_id))?)
            .unwrap_or_else(|| format!("team:{session_id}:{cut}"));
        pin_key_on_conn(conn, session_id, &cut, &previous)?;
        claim_usage_of_turn_on_conn(conn, session_id, &cut, &previous)?;
    }
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            period_flag(session_id),
            format!("team:{session_id}:{}", new_uuid()),
            now_millis()
        ],
    )?;
    Ok(())
}

pub fn claim_usage_of_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    ledger_turn_id: &str,
    team_key: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE usage_ledger SET team_key = ?3 \
         WHERE session_id = ?1 AND team_key IS NULL \
           AND (turn_id = ?2 OR substr(turn_id, 1, length(?2) + 1) = ?2 || ':')",
        params![session_id, base_turn_id(ledger_turn_id), team_key],
    )?;
    Ok(())
}

pub fn ran_a_turn_without_usage_on_conn(
    conn: &Connection,
    session_id: &str,
    team_key: &str,
    turn_ids: &[String],
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM turns WHERE {RAN_TURN_SQL} \
               AND (team_key = ?2 OR (team_key IS NULL AND session_id = ?1 \
                    AND id IN (SELECT value FROM json_each(?3)))) \
               AND NOT EXISTS(SELECT 1 FROM usage_ledger u WHERE u.team_key = ?2 \
                   AND u.session_id = turns.session_id AND u.turn_id = turns.id))"
        ),
        params![session_id, team_key, serde_json::to_string(turn_ids)?],
        |r| r.get(0),
    )?)
}

pub fn forget_session_team_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    end_session_team_period_on_conn(conn, session_id)?;
    conn.execute(
        "DELETE FROM desk_flags \
         WHERE substr(key, 1, length(?1)) = ?1 OR substr(key, 1, length(?2)) = ?2",
        params![
            format!("team_warned:team:{session_id}:"),
            format!("team_spent:team:{session_id}:")
        ],
    )?;
    Ok(())
}
