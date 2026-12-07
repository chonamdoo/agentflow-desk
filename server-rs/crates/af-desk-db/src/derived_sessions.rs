use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::read::get_session_on_conn;
use crate::write::append_event_on_conn;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRecord {
    pub session_id: String,
    pub index: i64,
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub commit: String,
    pub turn_id: Option<String>,
    pub created_at: String,
}

impl DeskDb {
    pub fn list_session_checkpoints(
        &self,
        session_id: &str,
    ) -> Result<Vec<CheckpointRecord>, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            let mut stmt = conn.prepare(
                "SELECT session_id, idx, ref, commit_sha, turn_id, created_at
                 FROM checkpoints
                 WHERE session_id = ?1
                 ORDER BY idx ASC",
            )?;
            let rows = stmt.query_map([session_id], |row| {
                Ok(CheckpointRecord {
                    session_id: row.get(0)?,
                    index: row.get(1)?,
                    ref_name: row.get(2)?,
                    commit: row.get(3)?,
                    turn_id: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn next_checkpoint_index(&self, session_id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            let next: i64 = conn.query_row(
                "SELECT COALESCE(MAX(idx) + 1, 0) FROM checkpoints WHERE session_id = ?1",
                [session_id],
                |row| row.get(0),
            )?;
            Ok(next)
        })
    }

    pub fn insert_session_checkpoint(
        &self,
        session_id: &str,
        index: i64,
        ref_name: &str,
        commit_sha: &str,
        turn_id: Option<&str>,
        created_at: &str,
    ) -> Result<(CheckpointRecord, i64), DbError> {
        self.with_write_tx(|tx| {
            let _ = get_session_on_conn(tx, session_id)?;
            tx.execute(
                "INSERT OR REPLACE INTO checkpoints
                 (session_id, idx, ref, commit_sha, turn_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![session_id, index, ref_name, commit_sha, turn_id, created_at],
            )?;
            let rec = CheckpointRecord {
                session_id: session_id.to_string(),
                index,
                ref_name: ref_name.to_string(),
                commit: commit_sha.to_string(),
                turn_id: turn_id.map(ToString::to_string),
                created_at: created_at.to_string(),
            };
            let seq = append_event_on_conn(
                tx,
                Some(session_id),
                "checkpoint.created",
                &json!({ "checkpoint": rec }),
            )?;
            Ok((rec, seq))
        })
    }

    pub fn delete_session_checkpoints(&self, session_id: &str) -> Result<usize, DbError> {
        self.with_write_tx(|tx| {
            let count = tx.execute(
                "DELETE FROM checkpoints WHERE session_id = ?1",
                [session_id],
            )?;
            Ok(count)
        })
    }
}
