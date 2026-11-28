use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, new_uuid, now_iso, sha256_lower_hex, with_write_tx};

impl DeskDb {
    pub fn upsert_runner(
        &self,
        id: &str,
        backend: &str,
        is_home: bool,
        runner_id: Option<&str>,
        state: &str,
        version: Option<&str>,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO runners (id, backend, is_home, runner_id, state, version, created_at, last_seen_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7) \
                     ON CONFLICT(id) DO UPDATE SET backend = excluded.backend, is_home = excluded.is_home, \
                     runner_id = COALESCE(excluded.runner_id, runners.runner_id), state = excluded.state, \
                     version = COALESCE(excluded.version, runners.version), last_seen_at = excluded.last_seen_at",
                    params![id, backend, i64::from(is_home), runner_id, state, version, now],
                )?;
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "runner.connected",
                    &json!({ "id": id, "runnerId": runner_id, "backend": backend, "state": state }),
                )?;
                Ok(json!({
                    "id": id,
                    "backend": backend,
                    "isHome": is_home,
                    "runnerId": runner_id,
                    "state": state,
                    "version": version,
                    "lastSeenAt": now,
                    "seq": seq
                }))
            })
        })
    }

    pub fn touch_runner_heartbeat(&self, id: &str, state: Option<&str>) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE runners SET last_seen_at = ?2, state = COALESCE(?3, state) WHERE id = ?1 OR runner_id = ?1",
                    params![id, now, state],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn update_runner_ack(&self, runner_id: &str, last_acked_seq: i64) -> Result<(), DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO runner_state (runner_id, last_acked_seq, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(runner_id) DO UPDATE SET last_acked_seq = MAX(runner_state.last_acked_seq, excluded.last_acked_seq), updated_at = excluded.updated_at",
                    params![runner_id, last_acked_seq, now],
                )?;
                Ok(())
            })
        })
    }

    pub fn issue_mcp_token(
        &self,
        raw_token: &str,
        role: &str,
        session_id: &str,
        project_id: Option<&str>,
    ) -> Result<Value, DbError> {
        let id = new_uuid();
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO mcp_tokens (id, token_hash, role, session_id, project_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, token_hash, role, session_id, project_id, now],
                )?;
                Ok(json!({
                    "id": id,
                    "role": role,
                    "sessionId": session_id,
                    "projectId": project_id,
                    "createdAt": now
                }))
            })
        })
    }

    pub fn verify_mcp_token(&self, raw_token: &str) -> Result<Option<(String, String)>, DbError> {
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT role, session_id FROM mcp_tokens WHERE token_hash = ?1 AND revoked_at IS NULL LIMIT 1",
                    [&token_hash],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn list_bot_run_events_after(
        &self,
        bot_id: &str,
        after_seq: i64,
    ) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT e.run_id, e.seq, e.type, e.payload_json, e.at \
                 FROM bot_run_events e \
                 INNER JOIN bot_runs r ON r.run_id = e.run_id \
                 WHERE r.bot_id = ?1 AND e.seq > ?2 \
                 ORDER BY e.at ASC, e.seq ASC LIMIT 200",
            )?;
            let rows = stmt
                .query_map(params![bot_id, after_seq], |r| {
                    let raw: String = r.get(3)?;
                    Ok(json!({
                        "runId": r.get::<_, String>(0)?,
                        "seq": r.get::<_, i64>(1)?,
                        "type": r.get::<_, String>(2)?,
                        "payload": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        "at": r.get::<_, i64>(4)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}
