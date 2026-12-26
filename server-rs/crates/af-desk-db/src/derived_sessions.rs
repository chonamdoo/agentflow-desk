use std::collections::HashSet;

use af_protocol::review_verdict::ReviewVerdict;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::TurnRecord;
use crate::read::{get_session_on_conn, row_to_turn};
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

impl DeskDb {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write_sessions::TurnOrigin;

    fn seed_requested_changes_review(db: &DeskDb) -> (String, String) {
        let (source, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "codex",
                    "purpose": "Source session",
                    "cwd": "/tmp/c56-review-src"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create source");
        let (review, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "claude",
                    "purpose": "Review round 1",
                    "autonomy": "read_only",
                    "cwd": "/tmp/c56-review-r1",
                    "forkedFrom": {
                        "sessionId": source.id,
                        "kind": "review",
                        "reviewedSha": "1".repeat(40)
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create review");
        let root_thread = review.root_thread_id.clone().expect("root thread");
        let turn1 = db
            .append_session_turn_message(
                &review.id,
                "messages",
                &json!({ "text": "Round 1 prompt" }),
                TurnOrigin::Host,
            )
            .expect("turn 1");
        let turn1_id = turn1["turnId"].as_str().expect("turn1 id").to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE turns SET status = 'completed', completed_at = '2026-01-01T00:01:00Z'
                 WHERE session_id = ?1 AND id = ?2",
                params![review.id, turn1_id],
            )?;
            tx.execute(
                "INSERT INTO items (id, session_id, thread_id, turn_id, kind, status, position, data, created_at, updated_at)
                 VALUES ('item-r1', ?1, ?2, ?3, 'assistant_message', 'completed', 2, ?4, '2026-01-01T00:01:00Z', '2026-01-01T00:01:00Z')",
                params![
                    review.id,
                    root_thread,
                    turn1_id,
                    json!({
                        "id": "item-r1",
                        "kind": "assistant_message",
                        "status": "completed",
                        "text": "BLOCKING: 1 | MAJOR: 0 | MINOR: 0\nVERDICT: REQUEST_CHANGES"
                    })
                    .to_string(),
                ],
            )?;
            tx.execute(
                "UPDATE sessions SET status = 'idle' WHERE id = ?1",
                [&review.id],
            )?;
            Ok(())
        })
        .expect("complete review turn 1");
        (source.id, review.id)
    }

    #[test]
    fn prior_session_reviews_leaves_out_a_deleted_review_before_the_purge() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let (source_id, review_id) = seed_requested_changes_review(&db);
        assert_eq!(
            db.prior_session_reviews(&source_id)
                .expect("before delete")
                .len(),
            1
        );

        db.delete_session(&review_id, |_| None)
            .expect("delete review conversation");

        assert!(
            db.prior_session_reviews(&source_id)
                .expect("after delete")
                .is_empty()
        );
    }

    #[test]
    fn c56_prior_session_reviews_keeps_completed_verdict_after_interrupted_followup() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let (source_id, review_id) = seed_requested_changes_review(&db);

        assert_eq!(
            db.prior_session_reviews(&source_id).expect("round 1").len(),
            1
        );

        let turn2 = db
            .append_session_turn_message(
                &review_id,
                "messages",
                &json!({ "text": "Follow-up question" }),
                TurnOrigin::Host,
            )
            .expect("turn 2");
        let turn2_id = turn2["turnId"].as_str().expect("turn2 id").to_string();
        let active_err = match db.prior_session_reviews(&source_id) {
            Err(err) => err,
            Ok(_) => panic!("running follow-up must block concurrent review"),
        };
        assert!(matches!(
            active_err,
            DbError::Conflict {
                code: "turn_running",
                ..
            }
        ));

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE turns SET status = 'interrupted', completed_at = '2026-01-01T00:02:00Z'
                 WHERE session_id = ?1 AND id = ?2",
                params![review_id, turn2_id],
            )?;
            tx.execute(
                "UPDATE sessions SET status = 'interrupted' WHERE id = ?1",
                [&review_id],
            )?;
            Ok(())
        })
        .expect("interrupt follow-up");

        let after_interrupt = db
            .prior_session_reviews(&source_id)
            .expect("completed verdict survives interrupted follow-up");
        assert_eq!(after_interrupt.len(), 1);
        assert!(after_interrupt[0].summary.contains("REQUEST_CHANGES"));

        let (aborted_only, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "claude",
                    "purpose": "Interrupted first turn review",
                    "autonomy": "read_only",
                    "cwd": "/tmp/c56-review-aborted",
                    "forkedFrom": {
                        "sessionId": source_id,
                        "kind": "review",
                        "reviewedSha": "2".repeat(40)
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create aborted-only review");
        let aborted_turn = db
            .append_session_turn_message(
                &aborted_only.id,
                "messages",
                &json!({ "text": "Never finished" }),
                TurnOrigin::Host,
            )
            .expect("aborted turn");
        let aborted_tid = aborted_turn["turnId"].as_str().expect("tid").to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE turns SET status = 'interrupted', completed_at = '2026-01-01T00:03:00Z'
                 WHERE session_id = ?1 AND id = ?2",
                params![aborted_only.id, aborted_tid],
            )?;
            tx.execute(
                "UPDATE sessions SET status = 'idle' WHERE id = ?1",
                [&aborted_only.id],
            )?;
            Ok(())
        })
        .expect("interrupt only turn");
        assert_eq!(
            db.prior_session_reviews(&source_id)
                .expect("aborted-only review is not counted")
                .len(),
            1
        );
    }
}
