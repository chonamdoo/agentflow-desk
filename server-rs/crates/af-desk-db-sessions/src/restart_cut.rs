use std::collections::HashSet;

use rusqlite::OptionalExtension;

use crate::SessionsDb;
use af_desk_db_core::DbError;

macro_rules! later_ran_after_cut {
    () => {
        "(later.started_at >= cut.completed_at \
          OR EXISTS (\
              SELECT 1 FROM items \
              WHERE items.session_id = later.session_id AND items.thread_id = later.thread_id \
                AND items.turn_id = later.id AND items.kind = 'user_message' \
                AND items.updated_at >= cut.completed_at))"
    };
}

pub const CUT_BY_RESTART_SQL: &str = concat!(
    "(NOT EXISTS (\
         SELECT 1 FROM turns \
         WHERE turns.session_id = sessions.id \
           AND (turns.status IN ('running', 'starting') \
                OR (turns.status = 'queued' AND turns.kind = 'resume_recovery'))) \
     AND EXISTS (\
         SELECT 1 FROM turns AS cut \
         WHERE cut.session_id = sessions.id \
           AND CASE WHEN json_valid(cut.error) THEN json_extract(cut.error, '$.code') END = 'server_restarted' \
           AND NOT EXISTS (\
               SELECT 1 FROM turns AS later \
               WHERE later.session_id = cut.session_id AND later.status != 'queued' \
                 AND COALESCE(CASE WHEN json_valid(later.error) THEN json_extract(later.error, '$.code') END, '') != 'server_restarted' \
                 AND ",
    later_ran_after_cut!(),
    " \
                 AND NOT EXISTS (\
                     SELECT 1 FROM items \
                     WHERE items.session_id = later.session_id AND items.thread_id = later.thread_id \
                       AND items.turn_id = later.id AND items.kind = 'user_message' \
                       AND items.status = 'cancelled'))))"
);

const DROPPED_WHILE_WAITING_SQL: &str = concat!(
    "SELECT later.id FROM turns AS later \
     JOIN turns AS cut ON cut.session_id = later.session_id \
     WHERE later.session_id = ?1 AND later.status = 'interrupted' \
       AND CASE WHEN json_valid(cut.error) THEN json_extract(cut.error, '$.code') END = 'server_restarted' \
       AND later.completed_at > cut.completed_at \
       AND NOT ",
    later_ran_after_cut!()
);

impl SessionsDb<'_> {
    pub fn turns_dropped_while_waiting(
        &self,
        session_id: &str,
    ) -> Result<HashSet<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(DROPPED_WHILE_WAITING_SQL)?;
            let turn_ids = stmt
                .query_map([session_id], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(turn_ids)
        })
    }

    pub fn session_cut_by_restart(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let sql = format!("SELECT {CUT_BY_RESTART_SQL} FROM sessions WHERE id = ?1");
            let cut = conn
                .query_row(&sql, [session_id], |row| row.get(0))
                .optional()?;
            Ok(cut.unwrap_or(false))
        })
    }

    pub fn session_restart_cut_turn_ids(
        &self,
        session_id: &str,
        exclude_turn_id: Option<&str>,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let sql = concat!(
                "SELECT cut.id FROM turns AS cut ",
                "WHERE cut.session_id = ?1 ",
                "  AND CASE WHEN json_valid(cut.error) THEN json_extract(cut.error, '$.code') END = 'server_restarted' ",
                "  AND NOT EXISTS (",
                "      SELECT 1 FROM turns AS later ",
                "      WHERE later.session_id = cut.session_id AND later.status != 'queued' ",
                "        AND (?2 IS NULL OR later.id != ?2) ",
                "        AND COALESCE(CASE WHEN json_valid(later.error) THEN json_extract(later.error, '$.code') END, '') != 'server_restarted' ",
                "        AND ",
                later_ran_after_cut!(),
                " ",
                "        AND NOT EXISTS (",
                "            SELECT 1 FROM items ",
                "            WHERE items.session_id = later.session_id AND items.thread_id = later.thread_id ",
                "              AND items.turn_id = later.id AND items.kind = 'user_message' ",
                "              AND items.status = 'cancelled')) ",
                "ORDER BY cut.completed_at DESC, cut.rowid DESC"
            );
            let mut stmt = conn.prepare(sql)?;
            let ids = stmt
                .query_map(rusqlite::params![session_id, exclude_turn_id], |row| {
                    row.get(0)
                })?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(ids)
        })
    }
}
