use std::collections::{BTreeMap, BTreeSet, HashSet};

use af_protocol::review_verdict::ReviewVerdict;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::SessionsDb;
use crate::session_read::{get_session_on_conn, row_to_turn};
use af_desk_db_core::DbError;
use af_desk_db_core::append_event_on_conn;
use af_desk_db_core::models::TurnRecord;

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

#[derive(Debug, Clone)]
pub struct DerivedSourceSnapshot {
    pub turns_count: i64,
    pub has_active_turn: bool,
    pub root_items: Vec<Value>,
    pub last_turn: Option<TurnRecord>,
    pub edited_paths: Vec<String>,
}

fn collect_edited_paths_from_item(item: &Value, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "file_edit"
        && let Some(changes) = item.get("changes").and_then(Value::as_array)
    {
        for change in changes {
            if let Some(p) = change.get("path").and_then(Value::as_str)
                && !p.trim().is_empty()
                && seen.insert(p.to_string())
            {
                out.push(p.to_string());
            }
        }
    }
    if kind == "file_edit"
        && let Some(p) = item.get("path").and_then(Value::as_str)
        && !p.trim().is_empty()
        && seen.insert(p.to_string())
    {
        out.push(p.to_string());
    }
}

pub struct PriorSessionReview {
    pub reviewed_sha: Option<String>,
    pub summary: String,
}

impl SessionsDb<'_> {
    pub fn turn_request_text(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let text: Option<Option<String>> = conn
                .query_row(
                    "SELECT coalesce(json_extract(data, '$.input.text'), json_extract(data, '$.text'))
                     FROM items
                     WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message'
                     ORDER BY position ASC LIMIT 1",
                    params![session_id, turn_id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(text
                .flatten()
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty()))
        })
    }

    pub fn recorded_edit_paths(
        &self,
        session_ids: &[String],
    ) -> Result<BTreeMap<String, BTreeSet<String>>, DbError> {
        let session_ids = serde_json::to_string(session_ids)?;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT i.session_id, edited.value
                 FROM items i, json_tree(i.data, '$.changes') edited
                 WHERE i.session_id IN (SELECT value FROM json_each(?1))
                   AND i.kind = 'file_edit'
                   AND json_extract(i.data, '$.status') = 'completed'
                   AND edited.key IN ('path', 'previousPath')
                   AND edited.type = 'text'",
            )?;
            let mut paths: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for row in stmt.query_map([session_ids], |row| Ok((row.get(0)?, row.get(1)?)))? {
                let (session_id, path) = row?;
                paths.entry(session_id).or_default().insert(path);
            }
            Ok(paths)
        })
    }

    pub fn prior_session_reviews(
        &self,
        source_id: &str,
    ) -> Result<Vec<PriorSessionReview>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT (EXISTS(
                            SELECT 1 FROM turns active
                            WHERE active.session_id = s.id
                              AND active.status IN ('queued', 'starting', 'running', 'waiting')
                        ) OR s.status IN ('queued', 'starting', 'running', 'waiting')),
                        s.id,
                        s.root_thread_id,
                        COALESCE(json_extract(s.forked_from, '$.reviewedSha'), c.commit_sha)
                 FROM sessions s
                 LEFT JOIN checkpoints c ON c.session_id = ?1
                    AND c.idx = json_extract(s.forked_from, '$.checkpoint')
                 WHERE json_valid(s.forked_from) AND json_extract(s.forked_from, '$.sessionId') = ?1
                    AND json_extract(s.forked_from, '$.kind') = 'review'
                    AND s.deleted_at IS NULL
                 ORDER BY s.created_at DESC, s.rowid DESC",
            )?;
            let mut summaries = conn.prepare(
                "SELECT json_extract(i.data, '$.text') FROM items i
                 JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id
                 WHERE i.session_id = ?1 AND i.thread_id = ?2 AND t.status = 'completed'
                   AND i.kind = 'assistant_message' AND i.status = 'completed'
                 ORDER BY i.position DESC",
            )?;
            let mut rows = stmt.query([source_id])?;
            let mut prior = Vec::new();
            'sessions: while let Some(row) = rows.next()? {
                if row.get::<_, bool>(0)? {
                    return Err(DbError::Conflict {
                        code: "turn_running",
                        message: "Wait for the current review to finish first".into(),
                    });
                }
                let Some(root_thread_id) = row.get::<_, Option<String>>(2)? else {
                    continue;
                };
                let mut responses =
                    summaries.query(params![row.get::<_, String>(1)?, root_thread_id])?;
                while let Some(response) = responses.next()? {
                    let Some(summary) = response.get::<_, Option<String>>(0)? else {
                        continue;
                    };
                    match summary.lines().rev().find_map(ReviewVerdict::from_line) {
                        Some(ReviewVerdict::Approve) => break 'sessions,
                        Some(ReviewVerdict::RequestChanges) => {
                            prior.push(PriorSessionReview {
                                reviewed_sha: row.get(3)?,
                                summary,
                            });
                            break;
                        }
                        None => continue,
                    }
                }
                if prior.len() == usize::from(af_protocol::MAX_REVIEW_ROUNDS) {
                    break;
                }
            }
            prior.reverse();
            Ok(prior)
        })
    }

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

    pub fn load_derived_source_snapshot(
        &self,
        session_id: &str,
    ) -> Result<DerivedSourceSnapshot, DbError> {
        self.with_conn(|conn| {
            let session = get_session_on_conn(conn, session_id)?;
            let turns_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                [session_id],
                |r| r.get(0),
            )?;
            let has_active_turn: bool = conn.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM turns
                    WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued', 'waiting')
                )",
                [session_id],
                |r| r.get(0),
            )?;

            let mut root_items = Vec::new();
            let mut seen_paths = HashSet::new();
            let mut edited_paths = Vec::new();
            let last_turn = if let Some(ref tid) = session.root_thread_id {
                let mut stmt = conn.prepare(
                    "SELECT data FROM items
                     WHERE session_id = ?1 AND thread_id = ?2
                     ORDER BY position ASC",
                )?;
                let rows = stmt.query_map(params![session_id, tid], |row| row.get::<_, String>(0))?;
                for raw in rows {
                    if let Ok(item) = serde_json::from_str::<Value>(&raw?) {
                        collect_edited_paths_from_item(&item, &mut seen_paths, &mut edited_paths);
                        root_items.push(item);
                    }
                }
                conn.query_row(
                    "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, stop_reason
                     FROM turns
                     WHERE session_id = ?1 AND thread_id = ?2
                     ORDER BY started_at DESC, rowid DESC
                     LIMIT 1",
                    params![session_id, tid],
                    row_to_turn,
                )
                .optional()?
            } else {
                None
            };

            Ok(DerivedSourceSnapshot {
                turns_count,
                has_active_turn,
                root_items,
                last_turn,
                edited_paths,
            })
        })
    }

    pub fn load_conversation_messages_for_promote(
        &self,
        session_id: &str,
    ) -> Result<Vec<(String, String)>, DbError> {
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            let mut stmt = conn.prepare(
                "SELECT data FROM items
                 WHERE session_id = ?1
                 ORDER BY position ASC",
            )?;
            let rows = stmt.query_map([session_id], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for raw in rows {
                let Ok(item) = serde_json::from_str::<Value>(&raw?) else {
                    continue;
                };
                let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
                if kind == "user_message" {
                    let text = item
                        .get("input")
                        .and_then(|v| v.get("text"))
                        .or_else(|| item.get("text"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    if !text.is_empty() {
                        out.push(("user".to_string(), text.to_string()));
                    }
                } else if kind == "assistant_message" {
                    let text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    if !text.is_empty() {
                        out.push(("assistant".to_string(), text.to_string()));
                    }
                }
            }
            Ok(out)
        })
    }
}
