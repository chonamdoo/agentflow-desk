use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use af_desk_db_core::DbError;

use crate::BaseDb;
use af_desk_db_core::models::EventRecord;
use af_desk_db_core::{append_event_on_conn, new_uuid, now_iso, sha256_lower_hex, with_write_tx};

/// Maximum number of per-(runner, stream_epoch) sequence digests retained in SQLite.
pub const RUNNER_DIGEST_RETENTION_WINDOW: i64 = 4096;

/// Persisted per-run event row paired with its monotonic SQLite `rowid`.
#[derive(Debug, Clone)]
pub struct BotRunEventRecord {
    pub rowid: i64,
    pub run_id: String,
    pub seq: i64,
    pub event_type: String,
    pub payload: Value,
    pub at: i64,
}

/// Snapshot of live SQLite and event-store readiness signals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeReadiness {
    pub event_head_seq: i64,
    pub event_min_seq: Option<i64>,
    pub estop: bool,
}

/// Validated bot metadata extracted from a structured runner event frame.
#[derive(Debug, Clone)]
pub struct RunnerBotMeta<'a> {
    pub bot_id_raw: &'a str,
    pub binding_generation: i64,
    pub policy_epoch: i64,
}

/// Parameters for atomically validating and committing a structured runner event.
#[derive(Debug, Clone)]
pub struct RunnerStructuredEventInput<'a> {
    pub runner_id: &'a str,
    pub stream_epoch: i64,
    pub seq: i64,
    pub payload_sha256: &'a str,
    pub event_type: &'a str,
    pub raw_event: &'a Value,
    pub bot_meta: Result<RunnerBotMeta<'a>, (&'static str, Option<String>)>,
}

/// Outcome of an atomic runner structured event transaction.
#[derive(Debug, Clone)]
pub enum RunnerCommitOutcome {
    Committed {
        db_seq: i64,
        canonical_bot_id: String,
        persist_payload: Value,
    },
    Duplicate,
    PayloadConflict,
    ResumeRequired {
        last_seq: i64,
    },
    Gap {
        from_seq: i64,
        to_seq: i64,
    },
    StaleStreamEpoch {
        current_epoch: i64,
    },
    Rejected {
        code: &'static str,
        reason: Option<String>,
    },
}

fn ensure_runner_checkpoint_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS runner_stream_checkpoints (
            runner_id TEXT NOT NULL,
            stream_epoch INTEGER NOT NULL,
            last_seq INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (runner_id, stream_epoch)
        );
        CREATE TABLE IF NOT EXISTS runner_stream_digests (
            runner_id TEXT NOT NULL,
            stream_epoch INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            payload_sha256 TEXT NOT NULL,
            event_seq INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            PRIMARY KEY (runner_id, stream_epoch, seq)
        );",
    )?;
    Ok(())
}

pub(crate) use af_desk_db_core::is_estop_on_conn as read_estop_flag_on_conn;

pub fn list_events_page_on_conn(
    conn: &Connection,
    after_seq: i64,
    up_to_seq: i64,
    limit: i64,
) -> Result<Vec<EventRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT seq, session_id, type, payload, ts FROM events \
         WHERE seq > ?1 AND seq <= ?2 ORDER BY seq ASC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![after_seq, up_to_seq, limit], |row| {
        let raw_payload: String = row.get(3)?;
        let mut payload = serde_json::from_str::<Value>(&raw_payload).unwrap_or_else(|_| json!({}));
        let event_type: String = row.get(2)?;
        if matches!(event_type.as_str(), "project.created" | "project.updated") {
            if let Some(Value::String(slug)) = payload.pointer_mut("/project/slug")
                && let std::borrow::Cow::Owned(alias) = af_desk_db_core::models::wire_slug(slug)
            {
                *slug = alias;
            }
            if let Some(limits) = payload.pointer_mut("/project/factoryLimits") {
                *limits = af_protocol::factory::filter_known_factory_limit_keys(limits);
            }
        }
        Ok(EventRecord {
            seq: row.get(0)?,
            session_id: row.get(1)?,
            event_type,
            payload,
            ts: row.get(4)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

impl BaseDb<'_> {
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

    /// Persists a runner's outbound ACK checkpoint monotonically and returns the committed seq.
    pub fn record_runner_ack(&self, runner_id: &str, last_acked_seq: i64) -> Result<i64, DbError> {
        let now = now_iso();
        let clamped = last_acked_seq.max(0);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO runner_state (runner_id, last_acked_seq, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(runner_id) DO UPDATE SET last_acked_seq = MAX(runner_state.last_acked_seq, excluded.last_acked_seq), updated_at = excluded.updated_at",
                    params![runner_id, clamped, now],
                )?;
                let persisted: i64 = tx.query_row(
                    "SELECT last_acked_seq FROM runner_state WHERE runner_id = ?1",
                    [runner_id],
                    |r| r.get(0),
                )?;
                Ok(persisted)
            })
        })
    }

    /// Returns the persisted outbound ACK checkpoint for a runner (0 if none recorded).
    pub fn get_runner_ack(&self, runner_id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            let seq: Option<i64> = conn
                .query_row(
                    "SELECT last_acked_seq FROM runner_state WHERE runner_id = ?1 LIMIT 1",
                    [runner_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(seq.unwrap_or(0))
        })
    }

    /// Returns the durable highest accepted inbound sequence for `(runner_id, stream_epoch)`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn get_runner_stream_checkpoint(
        &self,
        runner_id: &str,
        stream_epoch: i64,
    ) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            ensure_runner_checkpoint_schema(conn)?;
            let seq: Option<i64> = conn
                .query_row(
                    "SELECT last_seq FROM runner_stream_checkpoints \
                     WHERE runner_id = ?1 AND stream_epoch = ?2 LIMIT 1",
                    params![runner_id, stream_epoch],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(seq.unwrap_or(0))
        })
    }

    /// Atomically checks sequence ordering, deduplicates against durable digests, validates bot
    /// epochs/state, appends the global event, updates the checkpoint, and prunes old digests.
    pub fn commit_runner_structured_event(
        &self,
        input: RunnerStructuredEventInput<'_>,
    ) -> Result<RunnerCommitOutcome, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            ensure_runner_checkpoint_schema(conn)?;
            with_write_tx(conn, |tx| {
                let max_epoch: Option<i64> = tx
                    .query_row(
                        "SELECT MAX(stream_epoch) FROM runner_stream_checkpoints WHERE runner_id = ?1",
                        [input.runner_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                if let Some(current_epoch) = max_epoch
                    && input.stream_epoch < current_epoch
                {
                    return Ok(RunnerCommitOutcome::StaleStreamEpoch { current_epoch });
                }

                let last_seq: i64 = tx
                    .query_row(
                        "SELECT last_seq FROM runner_stream_checkpoints \
                         WHERE runner_id = ?1 AND stream_epoch = ?2 LIMIT 1",
                        params![input.runner_id, input.stream_epoch],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(0);

                if input.seq <= last_seq {
                    let existing_sha: Option<String> = tx
                        .query_row(
                            "SELECT payload_sha256 FROM runner_stream_digests \
                             WHERE runner_id = ?1 AND stream_epoch = ?2 AND seq = ?3 LIMIT 1",
                            params![input.runner_id, input.stream_epoch, input.seq],
                            |r| r.get(0),
                        )
                        .optional()?;
                    return match existing_sha {
                        Some(sha) if sha == input.payload_sha256 => {
                            Ok(RunnerCommitOutcome::Duplicate)
                        }
                        Some(_) => Ok(RunnerCommitOutcome::PayloadConflict),
                        None => Ok(RunnerCommitOutcome::ResumeRequired { last_seq }),
                    };
                }

                if input.seq > last_seq + 1 {
                    return Ok(RunnerCommitOutcome::Gap {
                        from_seq: last_seq + 1,
                        to_seq: input.seq - 1,
                    });
                }

                let meta = match input.bot_meta {
                    Ok(meta) => meta,
                    Err((code, reason)) => {
                        return Ok(RunnerCommitOutcome::Rejected { code, reason });
                    }
                };

                let bot_row: Option<(String, i64, i64, String)> = tx
                    .query_row(
                        "SELECT bot_id, binding_generation, policy_epoch, state FROM bots \
                         WHERE bot_id = ?1 OR slug = ?1 ORDER BY bot_id = ?1 DESC LIMIT 1",
                        [meta.bot_id_raw],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((canonical_bot_id, current_binding_gen, current_policy_epoch, bot_state)) =
                    bot_row
                else {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "bot_not_found",
                        reason: None,
                    });
                };

                if meta.binding_generation != current_binding_gen {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "stale_binding_generation",
                        reason: None,
                    });
                }
                if meta.policy_epoch != current_policy_epoch {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "stale_policy_epoch",
                        reason: None,
                    });
                }
                if bot_state == "estopped" {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "estop_active",
                        reason: None,
                    });
                }
                if bot_state == "archived" {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "bot_archived",
                        reason: None,
                    });
                }

                let persist_payload = json!({
                    "runnerId": input.runner_id,
                    "streamEpoch": input.stream_epoch,
                    "seq": input.seq,
                    "botId": canonical_bot_id,
                    "bindingGeneration": meta.binding_generation,
                    "policyEpoch": meta.policy_epoch,
                    "payloadSha256": input.payload_sha256,
                    "event": input.raw_event
                });
                let db_seq =
                    append_event_on_conn(tx, None, input.event_type, &persist_payload)?;

                tx.execute(
                    "INSERT INTO runner_stream_checkpoints (runner_id, stream_epoch, last_seq, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(runner_id, stream_epoch) DO UPDATE SET \
                     last_seq = MAX(runner_stream_checkpoints.last_seq, excluded.last_seq), \
                     updated_at = excluded.updated_at",
                    params![input.runner_id, input.stream_epoch, input.seq, now],
                )?;
                tx.execute(
                    "INSERT INTO runner_stream_digests \
                     (runner_id, stream_epoch, seq, payload_sha256, event_seq, recorded_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        input.runner_id,
                        input.stream_epoch,
                        input.seq,
                        input.payload_sha256,
                        db_seq,
                        now
                    ],
                )?;
                if input.seq > RUNNER_DIGEST_RETENTION_WINDOW {
                    let prune_through = input.seq - RUNNER_DIGEST_RETENTION_WINDOW;
                    tx.execute(
                        "DELETE FROM runner_stream_digests \
                         WHERE runner_id = ?1 AND stream_epoch = ?2 AND seq <= ?3",
                        params![input.runner_id, input.stream_epoch, prune_through],
                    )?;
                }

                Ok(RunnerCommitOutcome::Committed {
                    db_seq,
                    canonical_bot_id,
                    persist_payload,
                })
            })
        })
    }

    /// Returns global events in the half-open/closed range `(after_seq, up_to_seq]`, bounded by `limit`.
    pub fn list_events_in_range(
        &self,
        after_seq: i64,
        up_to_seq: i64,
        limit: usize,
    ) -> Result<Vec<EventRecord>, DbError> {
        if up_to_seq <= after_seq {
            return Ok(Vec::new());
        }
        let cap = limit.clamp(1, 2000) as i64;
        self.with_conn(|conn| list_events_page_on_conn(conn, after_seq, up_to_seq, cap))
    }

    /// Returns the lowest retained `events.seq` currently present in SQLite, if any.
    pub fn min_event_seq(&self) -> Result<Option<i64>, DbError> {
        self.with_conn(|conn| {
            let min_seq: Option<i64> =
                conn.query_row("SELECT MIN(seq) FROM events", [], |r| r.get(0))?;
            Ok(min_seq)
        })
    }

    /// Returns the highest monotonic `bot_stream.stream_id` for all runs belonging to `bot_id`.
    pub fn head_bot_run_event_rowid(&self, bot_id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            let head: i64 = conn.query_row(
                "SELECT COALESCE(MAX(s.stream_id), 0) \
                 FROM bot_stream s \
                 INNER JOIN bot_runs r ON r.run_id = s.run_id \
                 WHERE r.bot_id = ?1",
                [bot_id],
                |r| r.get(0),
            )?;
            Ok(head)
        })
    }

    /// Returns per-run events for `bot_id` in `(after_rowid, up_to_rowid]` ordered by `VACUUM`-invariant `bot_stream.stream_id`.
    pub fn list_bot_run_events_in_range(
        &self,
        bot_id: &str,
        after_rowid: i64,
        up_to_rowid: i64,
        limit: usize,
    ) -> Result<Vec<BotRunEventRecord>, DbError> {
        if up_to_rowid <= after_rowid {
            return Ok(Vec::new());
        }
        let cap = limit.clamp(1, 2000) as i64;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.stream_id, e.run_id, e.seq, e.type, e.payload_json, e.at \
                 FROM bot_stream s \
                 INNER JOIN bot_run_events e ON e.run_id = s.run_id AND e.seq = s.seq \
                 INNER JOIN bot_runs r ON r.run_id = e.run_id \
                 WHERE r.bot_id = ?1 AND s.stream_id > ?2 AND s.stream_id <= ?3 \
                 ORDER BY s.stream_id ASC LIMIT ?4",
            )?;
            let rows = stmt
                .query_map(params![bot_id, after_rowid, up_to_rowid, cap], |r| {
                    let raw: String = r.get(4)?;
                    Ok(BotRunEventRecord {
                        rowid: r.get(0)?,
                        run_id: r.get(1)?,
                        seq: r.get(2)?,
                        event_type: r.get(3)?,
                        payload: serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        at: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Reads live global `estop` status directly from `desk_flags`.
    pub fn is_estop_active(&self) -> Result<bool, DbError> {
        self.with_conn(read_estop_flag_on_conn)
    }

    /// Verifies live SQLite readability and core event-store tables for `/readyz`.
    pub fn check_realtime_readiness(&self) -> Result<RealtimeReadiness, DbError> {
        self.with_conn(|conn| {
            let ping: i64 = conn.query_row("SELECT 1", [], |r| r.get(0))?;
            if ping != 1 {
                return Err(DbError::InvalidInput {
                    code: "sqlite_probe_failed",
                    message: "SQLite liveness query returned unexpected value".to_string(),
                });
            }
            let (event_head_seq, event_min_seq) = read_event_seq_bounds_on_conn(conn)?;
            let _: i64 = conn.query_row("SELECT COUNT(*) FROM runner_state", [], |r| r.get(0))?;
            let _: i64 = conn.query_row("SELECT COUNT(*) FROM bots", [], |r| r.get(0))?;
            let estop = read_estop_flag_on_conn(conn)?;
            Ok(RealtimeReadiness {
                event_head_seq,
                event_min_seq,
                estop,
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

    pub fn issue_mcp_token_if_turn_active(
        &self,
        raw_token: &str,
        role: &str,
        session_id: &str,
        project_id: Option<&str>,
        turn_id: &str,
    ) -> Result<Option<Value>, DbError> {
        let id = new_uuid();
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                        params![session_id, turn_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if !matches!(status.as_deref(), Some("running" | "starting")) {
                    return Ok(None);
                }
                tx.execute(
                    "INSERT INTO mcp_tokens (id, token_hash, role, session_id, project_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, token_hash, role, session_id, project_id, now],
                )?;
                Ok(Some(json!({
                    "id": id,
                    "role": role,
                    "sessionId": session_id,
                    "projectId": project_id,
                    "createdAt": now
                })))
            })
        })
    }

    pub fn verify_mcp_token(&self, raw_token: &str) -> Result<Option<(String, String)>, DbError> {
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        self.with_conn(|conn| {
            let row: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT role, session_id, project_id \
                     FROM mcp_tokens \
                     WHERE token_hash = ?1 AND revoked_at IS NULL \
                     LIMIT 1",
                    [&token_hash],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((role, session_id, project_id)) = row else {
                return Ok(None);
            };
            if let Some(pid) = project_id.as_deref() {
                let trimmed = pid.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                if matches!(
                    role.as_str(),
                    "session"
                        | "session_work_items"
                        | "session_harness_report"
                        | "session_work_items_and_report"
                        | "session_work_items_and_schedule"
                        | "session_schedule"
                        | "session_side_chat_deliver"
                        | "session_todo_fallback"
                        | "session_secret_request"
                ) {
                    let session_project: Option<Option<String>> = conn
                        .query_row(
                            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                            [&session_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(actual_project) = session_project
                        && actual_project.as_deref() != Some(trimmed)
                    {
                        return Ok(None);
                    }
                }
            }
            Ok(Some((role, session_id)))
        })
    }

    /// Marks an issued MCP bearer token as revoked so subsequent `/mcp` calls are rejected.
    pub fn revoke_mcp_token(&self, raw_token: &str) -> Result<bool, DbError> {
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE mcp_tokens SET revoked_at = ?1 WHERE token_hash = ?2 AND revoked_at IS NULL",
                    params![now, token_hash],
                )?;
                Ok(updated > 0)
            })
        })
    }

    /// Deletes all persisted per-turn `session_work_items` MCP tokens left behind by prior runs.
    pub fn revoke_all_session_work_items_tokens(&self) -> Result<usize, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let deleted = tx.execute(
                    "DELETE FROM mcp_tokens WHERE role IN ('session_work_items','session_harness_report','session_work_items_and_report','session_work_items_and_schedule','session_schedule','session_side_chat_deliver','session_todo_fallback','session_secret_request','session_work_task')",
                    [],
                )?;
                Ok(deleted)
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_bot_run_events_after(
        &self,
        bot_id: &str,
        after_rowid: i64,
    ) -> Result<Vec<Value>, DbError> {
        let head = self.head_bot_run_event_rowid(bot_id)?;
        let records = self.list_bot_run_events_in_range(bot_id, after_rowid, head, 500)?;
        Ok(records
            .into_iter()
            .map(|r| {
                json!({
                    "runRowId": r.rowid,
                    "runId": r.run_id,
                    "seq": r.seq,
                    "runSeq": r.seq,
                    "type": r.event_type,
                    "payload": r.payload,
                    "at": r.at
                })
            })
            .collect())
    }
}

const EVENT_SEQ_BOUNDS_SQL: &str =
    "SELECT COALESCE((SELECT MAX(seq) FROM events), 0), (SELECT MIN(seq) FROM events)";

fn read_event_seq_bounds_on_conn(conn: &Connection) -> Result<(i64, Option<i64>), DbError> {
    Ok(conn.query_row(EVENT_SEQ_BOUNDS_SQL, [], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_events_page_filters_legacy_factory_limit_keys() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(
            "CREATE TABLE events (
                seq INTEGER PRIMARY KEY,
                session_id TEXT,
                type TEXT NOT NULL,
                payload TEXT NOT NULL,
                ts TEXT NOT NULL
            );",
        )
        .expect("create events table");
        let payload = json!({
            "project": {
                "slug": "demo",
                "factoryLimits": {
                    "dailyBudgetUsd": 25.0,
                    "maxConcurrent": 2,
                    "watchTimeoutMin": 45,
                    "autoMerge": true
                }
            }
        })
        .to_string();
        conn.execute(
            "INSERT INTO events (seq, session_id, type, payload, ts) VALUES (1, NULL, 'project.updated', ?1, '2026-12-27T00:00:00Z')",
            [&payload],
        )
        .expect("insert event");
        let events = list_events_page_on_conn(&conn, 0, 10, 10).expect("list events");
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].payload["project"]["factoryLimits"],
            json!({ "dailyBudgetUsd": 25.0 })
        );
    }

    #[test]
    fn event_seq_bounds_matches_combined_aggregate_and_uses_index_seeks() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(
            "CREATE TABLE events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT,
                type TEXT NOT NULL,
                payload TEXT NOT NULL,
                ts TEXT NOT NULL
            );",
        )
        .expect("create events table");

        let legacy_sql = "SELECT COALESCE(MAX(seq), 0), MIN(seq) FROM events";
        let read_legacy = || -> (i64, Option<i64>) {
            conn.query_row(legacy_sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
                .expect("legacy bounds query")
        };

        assert_eq!(
            read_event_seq_bounds_on_conn(&conn).expect("empty bounds"),
            (0, None)
        );
        assert_eq!(read_legacy(), (0, None));

        conn.execute(
            "INSERT INTO events (seq, session_id, type, payload, ts) VALUES (7, NULL, 'evt', '{}', '2026-12-27T00:00:00Z')",
            [],
        )
        .expect("insert first event");
        assert_eq!(
            read_event_seq_bounds_on_conn(&conn).expect("single-row bounds"),
            (7, Some(7))
        );
        assert_eq!(read_legacy(), (7, Some(7)));

        conn.execute(
            "INSERT INTO events (seq, session_id, type, payload, ts) VALUES (100, NULL, 'evt', '{}', '2026-12-27T00:00:01Z')",
            [],
        )
        .expect("insert second event");
        conn.execute(
            "INSERT INTO events (seq, session_id, type, payload, ts) VALUES (42, NULL, 'evt', '{}', '2026-12-27T00:00:02Z')",
            [],
        )
        .expect("insert middle event");
        assert_eq!(
            read_event_seq_bounds_on_conn(&conn).expect("multi-row bounds"),
            (100, Some(7))
        );
        assert_eq!(read_legacy(), (100, Some(7)));

        let explain = |sql: &str| -> Vec<String> {
            let mut stmt = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .expect("prepare explain");
            stmt.query_map([], |r| r.get::<_, String>(3))
                .expect("run explain")
                .collect::<Result<Vec<_>, _>>()
                .expect("collect explain rows")
        };
        let legacy_plan = explain(legacy_sql);
        let split_plan = explain(EVENT_SEQ_BOUNDS_SQL);
        assert!(legacy_plan.iter().any(|d| d.contains("SCAN events")));
        assert!(!split_plan.iter().any(|d| d.contains("SCAN events")));
        assert_eq!(
            split_plan
                .iter()
                .filter(|d| d.contains("SEARCH events"))
                .count(),
            2
        );
        println!("SQLITE_VERSION={}", rusqlite::version());
        println!("EQP_BEFORE={legacy_plan:?}");
        println!("EQP_AFTER={split_plan:?}");
    }
}
