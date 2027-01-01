use std::path::{Component, Path};

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::migrate::{DbError, DeskDb};
use crate::models::ArtifactRecord;
use crate::write::{append_event_on_conn, now_iso, with_write_tx};
use crate::write_sessions::sync_item_search_by_id_on_conn;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TurnItemAnchor {
    thread_id: String,
    item_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnResultArtifactInput<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub media_type: &'a str,
    pub rel_path: &'a str,
    pub size_bytes: i64,
    pub sha256: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct TurnResultsRegistration {
    pub inserted: Vec<ArtifactRecord>,
}

#[derive(Debug, Clone)]
pub struct TurnNoticeInput<'a> {
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub thread_id: Option<&'a str>,
    pub level: &'a str,
    pub code: &'a str,
    pub message: &'a str,
    pub data: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct TurnNoticeRegistration {
    pub inserted: bool,
}

fn turn_result_artifact_id(session_id: &str, turn_id: &str, name: &str) -> String {
    deterministic_prefixed_id("tres-", "turn-result-v1", session_id, turn_id, name)
}

fn turn_notice_item_id(session_id: &str, turn_id: &str, code: &str) -> String {
    deterministic_prefixed_id("tnot-", "turn-notice-v1", session_id, turn_id, code)
}

fn deterministic_prefixed_id(prefix: &str, domain: &str, a: &str, b: &str, c: &str) -> String {
    let mut hasher = Sha256::new();
    for part in [domain, a, b, c] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{prefix}{:x}", hasher.finalize())
}

fn row_to_turn_artifact(row: &Row<'_>) -> rusqlite::Result<ArtifactRecord> {
    Ok(ArtifactRecord {
        id: row.get(0)?,
        kind: row.get(1)?,
        name: row.get(2)?,
        media_type: row.get(3)?,
        path: row.get(4)?,
        size_bytes: row.get(5)?,
        sha256: row.get(6)?,
        project_id: row.get(7)?,
        session_id: row.get(8)?,
        thread_id: row.get(9)?,
        item_id: row.get(10)?,
        created_at: row.get(11)?,
    })
}

fn validate_non_empty<'a>(
    raw: &'a str,
    code: &'static str,
    field: &str,
) -> Result<&'a str, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(DbError::InvalidInput {
            code,
            message: format!("{field} must be non-empty"),
        });
    }
    Ok(trimmed)
}

fn is_safe_rel_path(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.contains('\0')
        && !raw.contains('\\')
        && !raw.split('/').any(str::is_empty)
        && Path::new(raw)
            .components()
            .all(|comp| matches!(comp, Component::Normal(_)))
}

fn is_lower_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_turn_result_input(entry: &TurnResultArtifactInput<'_>) -> Result<(), DbError> {
    if !matches!(entry.kind, "image" | "file") {
        return Err(DbError::InvalidInput {
            code: "invalid_artifact_kind",
            message: format!("Unsupported turn result kind: {}", entry.kind),
        });
    }
    if entry.name.trim().is_empty() || entry.name.contains('\0') {
        return Err(DbError::InvalidInput {
            code: "invalid_artifact_name",
            message: "Artifact name must be non-empty".to_string(),
        });
    }
    if entry.media_type.trim().is_empty() || entry.media_type.contains('\0') {
        return Err(DbError::InvalidInput {
            code: "invalid_media_type",
            message: "Artifact media type must be non-empty".to_string(),
        });
    }
    if !is_safe_rel_path(entry.rel_path) {
        return Err(DbError::InvalidInput {
            code: "invalid_artifact_path",
            message: "Artifact path must be a safe relative path".to_string(),
        });
    }
    if entry.size_bytes < 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_artifact_size",
            message: "Artifact sizeBytes must be non-negative".to_string(),
        });
    }
    if let Some(sha) = entry.sha256
        && !is_lower_sha256_hex(sha)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_artifact_sha256",
            message: "Artifact sha256 must be 64 lowercase hex characters".to_string(),
        });
    }
    Ok(())
}

fn resolve_turn_item_anchor_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<TurnItemAnchor>, DbError> {
    let reply: Option<(String, String)> = conn
        .query_row(
            "SELECT thread_id, id
             FROM items
             WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'assistant_message'
             ORDER BY position DESC, rowid DESC
             LIMIT 1",
            params![session_id, turn_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let chosen = match reply {
        Some(found) => Some(found),
        None => conn
            .query_row(
                "SELECT thread_id, id
                 FROM items
                 WHERE session_id = ?1 AND turn_id = ?2
                 ORDER BY position DESC, rowid DESC
                 LIMIT 1",
                params![session_id, turn_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?,
    };
    Ok(chosen.map(|(thread_id, item_id)| TurnItemAnchor { thread_id, item_id }))
}

impl DeskDb {
    pub fn register_turn_results(
        &self,
        session_id: &str,
        turn_id: &str,
        entries: &[TurnResultArtifactInput<'_>],
    ) -> Result<TurnResultsRegistration, DbError> {
        let sid = validate_non_empty(session_id, "invalid_session_id", "sessionId")?;
        let tid = validate_non_empty(turn_id, "invalid_turn_id", "turnId")?;
        for entry in entries {
            validate_turn_result_input(entry)?;
        }
        if entries.is_empty() {
            return Ok(TurnResultsRegistration {
                inserted: Vec::new(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let project_id: Option<String> = tx
                    .query_row(
                        "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                        [sid],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "session_not_found",
                        message: format!("No session {sid}"),
                    })?;
                let anchor = resolve_turn_item_anchor_on_conn(tx, sid, tid)?.ok_or_else(|| {
                    DbError::NotFound {
                        code: "turn_item_not_found",
                        message: format!("No item found for session {sid} turn {tid}"),
                    }
                })?;
                let mut inserted = Vec::new();
                for entry in entries {
                    let id = turn_result_artifact_id(sid, tid, entry.name);
                    let created_at = now_iso();
                    let changed = tx.execute(
                        "INSERT OR IGNORE INTO artifacts
                         (id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                        params![
                            id,
                            entry.kind,
                            entry.name,
                            entry.media_type,
                            entry.rel_path,
                            entry.size_bytes,
                            entry.sha256,
                            project_id,
                            sid,
                            anchor.thread_id,
                            anchor.item_id,
                            created_at,
                        ],
                    )?;
                    if changed == 1 {
                        let record = ArtifactRecord {
                            id,
                            kind: entry.kind.to_string(),
                            name: entry.name.to_string(),
                            media_type: entry.media_type.to_string(),
                            path: entry.rel_path.to_string(),
                            size_bytes: entry.size_bytes,
                            sha256: entry.sha256.map(ToString::to_string),
                            project_id: project_id.clone(),
                            session_id: Some(sid.to_string()),
                            thread_id: Some(anchor.thread_id.clone()),
                            item_id: Some(anchor.item_id.clone()),
                            created_at,
                        };
                        append_event_on_conn(
                            tx,
                            Some(sid),
                            "artifact.created",
                            &json!({ "artifact": &record }),
                        )?;
                        inserted.push(record);
                    }
                }
                Ok(TurnResultsRegistration { inserted })
            })
        })
    }

    pub fn list_turn_artifacts(
        &self,
        session_id: Option<&str>,
        project_id: Option<&str>,
    ) -> Result<Vec<ArtifactRecord>, DbError> {
        self.with_conn(|conn| {
            let mut clauses = vec![
                "thread_id IS NOT NULL".to_string(),
                "TRIM(thread_id) != ''".to_string(),
                "item_id IS NOT NULL".to_string(),
                "TRIM(item_id) != ''".to_string(),
            ];
            let mut args: Vec<SqlValue> = Vec::new();
            if let Some(sid) = session_id {
                args.push(SqlValue::Text(sid.to_string()));
                clauses.push(format!("session_id = ?{}", args.len()));
            }
            if let Some(pid) = project_id {
                args.push(SqlValue::Text(pid.to_string()));
                clauses.push(format!("project_id = ?{}", args.len()));
            }
            let sql = format!(
                "SELECT id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at
                 FROM artifacts WHERE {} ORDER BY created_at DESC, rowid DESC",
                clauses.join(" AND ")
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_turn_artifact)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_image_engine_artifacts(&self) -> Result<Vec<ArtifactRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at
                 FROM artifacts
                 WHERE LOWER(kind) = 'image' AND item_id IS NULL
                 ORDER BY created_at DESC, rowid DESC",
            )?;
            let rows = stmt.query_map([], row_to_turn_artifact)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn record_turn_notice(
        &self,
        input: &TurnNoticeInput<'_>,
    ) -> Result<TurnNoticeRegistration, DbError> {
        let sid = validate_non_empty(input.session_id, "invalid_session_id", "sessionId")?;
        let tid = validate_non_empty(input.turn_id, "invalid_turn_id", "turnId")?;
        let code = validate_non_empty(input.code, "invalid_notice_code", "code")?;
        let message = validate_non_empty(input.message, "invalid_notice_message", "message")?;
        if !matches!(input.level, "info" | "warning") {
            return Err(DbError::InvalidInput {
                code: "invalid_notice_level",
                message: format!("Unsupported notice level: {}", input.level),
            });
        }
        let explicit_thread = input
            .thread_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('\0'));
        let item_id = turn_notice_item_id(sid, tid, code);
        self.with_conn(|conn| {
            let recorded = |conn: &Connection| {
                conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM items WHERE session_id = ?1 AND id = ?2)",
                    params![sid, item_id],
                    |row| row.get::<_, bool>(0),
                )
            };
            if recorded(conn)? {
                return Ok(TurnNoticeRegistration { inserted: false });
            }
            with_write_tx(conn, |tx| {
                let root_thread_id: Option<String> = tx
                    .query_row(
                        "SELECT root_thread_id FROM sessions WHERE id = ?1 LIMIT 1",
                        [sid],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "session_not_found",
                        message: format!("No session {sid}"),
                    })?;
                let turn_thread_id: Option<String> = if explicit_thread.is_some() {
                    None
                } else {
                    tx.query_row(
                        "SELECT thread_id FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                        params![sid, tid],
                        |row| row.get(0),
                    )
                    .optional()?
                };
                let thread_id = explicit_thread
                    .map(ToString::to_string)
                    .or_else(|| {
                        turn_thread_id
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .or_else(|| {
                        root_thread_id
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or_else(|| sid.to_string());
                if recorded(tx)? {
                    return Ok(TurnNoticeRegistration { inserted: false });
                }
                let now = now_iso();
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, thread_id, now],
                )?;
                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                    [sid],
                    |row| row.get(0),
                )?;
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "notice",
                    "status": "completed",
                    "level": input.level,
                    "code": code,
                    "message": message,
                });
                if let Some(data) = &input.data {
                    item_json["data"] = data.clone();
                }
                let data_json = serde_json::to_string(&item_json)?;
                let changed = tx.execute(
                    "INSERT OR IGNORE INTO items
                     (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'notice', 'completed', ?6, ?7, ?7)",
                    params![sid, item_id, thread_id, tid, next_pos, data_json, now],
                )?;
                if changed == 1 {
                    sync_item_search_by_id_on_conn(tx, sid, &item_id)?;
                    append_event_on_conn(
                        tx,
                        Some(sid),
                        "agent.item.completed",
                        &json!({
                            "type": "item.completed",
                            "sessionId": sid,
                            "threadId": thread_id,
                            "turnId": tid,
                            "item": item_json,
                        }),
                    )?;
                }
                Ok(TurnNoticeRegistration {
                    inserted: changed == 1,
                })
            })
        })
    }
}
