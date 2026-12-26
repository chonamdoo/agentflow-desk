use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::migrate::{DbError, DeskDb};
use crate::read::{allowed_projects_param, in_allowed_projects, session_in_allowed_projects};
use crate::validation::{SearchQueryMatcher, build_utf8_safe_snippet, clamp_page_limit};
use crate::write::{new_uuid, now_iso, with_write_tx};

pub const VISIBILITY_SCOPE_PRIVATE_SESSION: &str = "private_session";
pub const VISIBILITY_SCOPE_SHARED_ROOM: &str = "shared_room";
pub const SPEAKER_ORIGIN_OWNER: &str = "owner";
pub const MAX_ONE_SHOT_QUOTE_REFS: usize = 8;
pub const MAX_ONE_SHOT_QUOTE_BYTES: usize = 16 * 1024;
pub const MAX_RECALL_ID_CHARS: usize = 200;

pub const ERR_SOURCE_ITEM_NOT_FOUND: &str = "source_item_not_found";
pub const ERR_SOURCE_REVISION_MISMATCH: &str = "source_revision_mismatch";
pub const ERR_CROSS_SCOPE_RECALL_FORBIDDEN: &str = "cross_scope_recall_forbidden";
pub const ERR_RECALL_PERMISSION_DENIED: &str = "recall_permission_denied";
pub const ERR_RECALL_BUDGET_EXCEEDED: &str = "recall_budget_exceeded";
pub const ERR_IDEMPOTENCY_KEY_CONFLICT: &str = "idempotency_key_conflict";
pub const ERR_APPROVAL_REVOKED: &str = "approval_revoked";

#[derive(Default)]
pub struct OwnerTranscriptSearchScope<'a> {
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub role: Option<&'a str>,
    pub exclude_archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerTranscriptSearchHit {
    pub session_id: String,
    pub thread_id: String,
    pub item_id: String,
    pub anchor_item_id: String,
    pub kind: String,
    pub speaker_origin: String,
    pub project_id: Option<String>,
    pub visibility_scope: String,
    pub snippet: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerTranscriptSearchResponse {
    pub query: String,
    pub hits: Vec<OwnerTranscriptSearchHit>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerItemSourceRecord {
    pub session_id: String,
    pub thread_id: String,
    pub item_id: String,
    pub kind: String,
    pub speaker_origin: String,
    pub project_id: Option<String>,
    pub visibility_scope: String,
    pub content_revision: i64,
    pub content_sha256: String,
    pub text: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteRef {
    pub session_id: String,
    pub item_id: String,
    pub content_revision: i64,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedQuoteRecord {
    pub session_id: String,
    pub item_id: String,
    pub content_revision: i64,
    pub promoted_to_memory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOneShotQuote {
    pub source: OwnerItemSourceRecord,
    pub applied: AppliedQuoteRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallAuditEntry {
    pub audit_id: String,
    pub actor: String,
    pub action: String,
    pub source_session_id: Option<String>,
    pub source_item_id: Option<String>,
    pub memory_id: Option<String>,
    pub target_session_id: Option<String>,
    pub client_message_id: Option<String>,
    pub at: String,
    pub decision: String,
    pub reason_code: Option<String>,
}

impl RecallAuditEntry {
    pub fn new(
        actor: impl Into<String>,
        action: impl Into<String>,
        decision: impl Into<String>,
        reason_code: Option<String>,
    ) -> Self {
        Self {
            audit_id: new_uuid(),
            actor: actor.into(),
            action: action.into(),
            source_session_id: None,
            source_item_id: None,
            memory_id: None,
            target_session_id: None,
            client_message_id: None,
            at: now_iso(),
            decision: decision.into(),
            reason_code,
        }
    }
}

pub fn compute_content_sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn ct_eq_sha256_hex(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.as_bytes().iter().zip(b.as_bytes().iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn extract_item_content_revision(item_json: &Value) -> i64 {
    item_json
        .get("contentRevision")
        .and_then(Value::as_i64)
        .filter(|&rev| rev >= 1)
        .unwrap_or(1)
}

pub fn parse_and_validate_quote_refs(raw: &Value) -> Result<Vec<QuoteRef>, DbError> {
    let Some(arr) = raw.as_array() else {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "quoteRefs must be an array".to_string(),
        });
    };
    if arr.len() > MAX_ONE_SHOT_QUOTE_REFS {
        return Err(DbError::InvalidInput {
            code: ERR_RECALL_BUDGET_EXCEEDED,
            message: format!(
                "Quoted references exceed the maximum of {MAX_ONE_SHOT_QUOTE_REFS} items per request."
            ),
        });
    }
    let mut refs = Vec::with_capacity(arr.len());
    for entry in arr {
        let Some(obj) = entry.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Each quoteRef must be an object".to_string(),
            });
        };
        let session_id = obj
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_RECALL_ID_CHARS)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "quoteRef.sessionId must be a non-empty string".to_string(),
            })?;
        let item_id = obj
            .get("itemId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= MAX_RECALL_ID_CHARS)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "quoteRef.itemId must be a non-empty string".to_string(),
            })?;
        let content_revision = obj
            .get("contentRevision")
            .and_then(Value::as_i64)
            .filter(|&rev| rev >= 1)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "quoteRef.contentRevision must be a positive integer".to_string(),
            })?;
        let content_sha256 = obj
            .get("contentSha256")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| is_valid_sha256_hex(s))
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "quoteRef.contentSha256 must be a 64-character lowercase hex digest"
                    .to_string(),
            })?;
        refs.push(QuoteRef {
            session_id: session_id.to_string(),
            item_id: item_id.to_string(),
            content_revision,
            content_sha256: content_sha256.to_string(),
        });
    }
    Ok(refs)
}

pub fn canonicalize_quote_refs(refs: Vec<QuoteRef>) -> Vec<QuoteRef> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(refs.len());
    for qref in refs {
        if seen.insert((qref.session_id.clone(), qref.item_id.clone())) {
            out.push(qref);
        }
    }
    out
}

pub fn parse_stored_quote_refs(item_json: &Value) -> Result<Vec<QuoteRef>, DbError> {
    let Some(raw) = item_json.get("quoteRefs") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    parse_and_validate_quote_refs(raw).map(canonicalize_quote_refs)
}

pub fn check_client_message_idempotency(
    existing_data_raw: &str,
    incoming_text: &str,
    incoming_payload: &Value,
) -> Result<Option<Value>, DbError> {
    let existing: Value = serde_json::from_str(existing_data_raw)?;
    let existing_text = existing
        .pointer("/input/text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let existing_quotes = parse_stored_quote_refs(&existing)?;
    let incoming_quotes = match incoming_payload.get("quoteRefs") {
        None | Some(Value::Null) => Vec::new(),
        Some(raw) => canonicalize_quote_refs(parse_and_validate_quote_refs(raw)?),
    };
    let existing_excludes =
        crate::approved_recall::parse_exclude_memory_ids(existing.get("excludeMemoryIds"))?;
    let incoming_excludes =
        crate::approved_recall::parse_exclude_memory_ids(incoming_payload.get("excludeMemoryIds"))?;
    let existing_material = crate::material_refs::MaterialRef::from_payload(&existing)?;
    let incoming_material = crate::material_refs::MaterialRef::from_payload(incoming_payload)?;
    if existing_text != incoming_text
        || existing_quotes != incoming_quotes
        || existing_excludes != incoming_excludes
        || existing_material != incoming_material
    {
        return Err(DbError::Conflict {
            code: ERR_IDEMPOTENCY_KEY_CONFLICT,
            message: "clientMessageId was already used with different text, quote references, memory exclusions, or project material."
                .to_string(),
        });
    }
    Ok(existing.get("appliedQuotes").cloned())
}

fn resolve_anchor_item_id_on_conn(
    conn: &Connection,
    session_id: &str,
    thread_id: &str,
    item_id: &str,
) -> String {
    let mut cur_tid = thread_id.to_string();
    let mut cur_item = item_id.to_string();
    for _ in 0..16 {
        let row: Option<(Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT parent_thread_id, parent_item_id FROM threads \
                 WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![session_id, cur_tid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let Some((Some(pt), Some(pi))) = row else {
            break;
        };
        cur_tid = pt;
        cur_item = pi;
    }
    cur_item
}

fn session_purge_queued_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let table_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'history_purge')",
        [],
        |r| r.get(0),
    )?;
    if !table_exists {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'session' AND owner_id = ?1)",
        params![session_id],
        |r| r.get(0),
    )?)
}

fn ensure_recall_audit_table_on_conn(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS conversation_recall_audit (
            audit_id TEXT PRIMARY KEY,
            actor TEXT NOT NULL,
            action TEXT NOT NULL,
            source_session_id TEXT,
            source_item_id TEXT,
            memory_id TEXT,
            target_session_id TEXT,
            client_message_id TEXT,
            at TEXT NOT NULL,
            decision TEXT NOT NULL,
            reason_code TEXT
        );
        CREATE INDEX IF NOT EXISTS conversation_recall_audit_at_idx
            ON conversation_recall_audit (at DESC);",
    )?;
    Ok(())
}

pub fn get_owner_item_source_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
) -> Result<OwnerItemSourceRecord, DbError> {
    if session_purge_queued_on_conn(conn, session_id)? {
        return Err(DbError::NotFound {
            code: ERR_SOURCE_ITEM_NOT_FOUND,
            message: "Referenced source item was not found or has been deleted.".to_string(),
        });
    }
    let session_row: Option<Option<String>> = conn
        .query_row(
            "SELECT project_id FROM sessions \
             WHERE id = ?1 AND TRIM(role) IN ('orchestrator', 'pm', 'agent', 'worker') LIMIT 1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(project_id) = session_row else {
        return Err(DbError::NotFound {
            code: ERR_SOURCE_ITEM_NOT_FOUND,
            message: "Referenced source item was not found or has been deleted.".to_string(),
        });
    };
    let item_row: Option<(String, String, String, String, String)> = conn
        .query_row(
            "SELECT thread_id, kind, data, created_at, updated_at \
             FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((thread_id, kind, raw_data, created_at, updated_at)) = item_row else {
        return Err(DbError::NotFound {
            code: ERR_SOURCE_ITEM_NOT_FOUND,
            message: "Referenced source item was not found or has been deleted.".to_string(),
        });
    };
    let data: Value = serde_json::from_str(&raw_data)?;
    let origin = data
        .pointer("/input/origin")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = data.pointer("/input/text").and_then(Value::as_str);
    if kind != "user_message" || origin != SPEAKER_ORIGIN_OWNER || text.is_none() {
        return Err(DbError::Forbidden {
            code: ERR_RECALL_PERMISSION_DENIED,
            message: "Only owner-authored user messages can be recalled or quoted.".to_string(),
        });
    }
    let verbatim_text = text.unwrap_or_default().to_string();
    let content_revision = extract_item_content_revision(&data);
    let content_sha256 = compute_content_sha256(&verbatim_text);
    Ok(OwnerItemSourceRecord {
        session_id: session_id.to_string(),
        thread_id,
        item_id: item_id.to_string(),
        kind,
        speaker_origin: SPEAKER_ORIGIN_OWNER.to_string(),
        project_id,
        visibility_scope: VISIBILITY_SCOPE_PRIVATE_SESSION.to_string(),
        content_revision,
        content_sha256,
        text: verbatim_text,
        created_at,
        updated_at,
    })
}

pub fn resolve_one_shot_quotes_for_scope_on_conn(
    conn: &Connection,
    target_session_id: Option<&str>,
    target_project_id: Option<&str>,
    refs: &[QuoteRef],
) -> Result<Vec<ResolvedOneShotQuote>, DbError> {
    if refs.len() > MAX_ONE_SHOT_QUOTE_REFS {
        return Err(DbError::InvalidInput {
            code: ERR_RECALL_BUDGET_EXCEEDED,
            message: format!(
                "Quoted references exceed the maximum of {MAX_ONE_SHOT_QUOTE_REFS} items per request."
            ),
        });
    }

    let mut seen = BTreeSet::new();
    let mut resolved = Vec::new();
    let mut total_bytes = 0usize;

    for qref in refs {
        let source = get_owner_item_source_on_conn(conn, &qref.session_id, &qref.item_id)?;
        let same_scope = match (source.project_id.as_deref(), target_project_id) {
            (Some(src_pid), Some(tgt_pid)) => src_pid == tgt_pid,
            (None, None) => target_session_id.is_some_and(|tgt_sid| source.session_id == tgt_sid),
            _ => false,
        };
        if source.visibility_scope != VISIBILITY_SCOPE_PRIVATE_SESSION || !same_scope {
            return Err(DbError::Forbidden {
                code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
                message: "Referenced message belongs to a different project or visibility scope."
                    .to_string(),
            });
        }
        if source.content_revision != qref.content_revision
            || !ct_eq_sha256_hex(&source.content_sha256, &qref.content_sha256)
        {
            return Err(DbError::Conflict {
                code: ERR_SOURCE_REVISION_MISMATCH,
                message:
                    "Referenced message changed after selection; re-select the updated source."
                        .to_string(),
            });
        }
        if !seen.insert((source.session_id.clone(), source.item_id.clone())) {
            continue;
        }
        total_bytes = total_bytes.saturating_add(source.text.len());
        if total_bytes > MAX_ONE_SHOT_QUOTE_BYTES {
            return Err(DbError::InvalidInput {
                code: ERR_RECALL_BUDGET_EXCEEDED,
                message:
                    "Quoted reference exceeds the per-request byte budget and was not truncated."
                        .to_string(),
            });
        }
        let applied = AppliedQuoteRecord {
            session_id: source.session_id.clone(),
            item_id: source.item_id.clone(),
            content_revision: source.content_revision,
            promoted_to_memory: false,
        };
        resolved.push(ResolvedOneShotQuote { source, applied });
    }

    Ok(resolved)
}

pub fn resolve_one_shot_quotes_for_session_on_conn(
    conn: &Connection,
    target_session_id: &str,
    refs: &[QuoteRef],
) -> Result<Vec<ResolvedOneShotQuote>, DbError> {
    if session_purge_queued_on_conn(conn, target_session_id)? {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: format!("Session {target_session_id} not found"),
        });
    }
    let target_row: Option<Option<String>> = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
            params![target_session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(target_project_id) = target_row else {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: format!("Session {target_session_id} not found"),
        });
    };
    resolve_one_shot_quotes_for_scope_on_conn(
        conn,
        Some(target_session_id),
        target_project_id.as_deref(),
        refs,
    )
}

impl DeskDb {
    pub fn search_owner_transcripts(
        &self,
        query: &str,
        scope: OwnerTranscriptSearchScope<'_>,
        limit: usize,
        cursor: Option<i64>,
    ) -> Result<OwnerTranscriptSearchResponse, DbError> {
        self.search_owner_transcripts_scoped(query, scope, limit, cursor, |_| true)
    }

    pub fn search_owner_transcripts_scoped(
        &self,
        query: &str,
        scope: OwnerTranscriptSearchScope<'_>,
        limit: usize,
        cursor: Option<i64>,
        mut project_visible: impl FnMut(Option<&str>) -> bool,
    ) -> Result<OwnerTranscriptSearchResponse, DbError> {
        let q = query.trim().to_string();
        let clamped = clamp_page_limit(limit);
        let matcher = SearchQueryMatcher::new(&q);
        if matcher.is_empty() {
            return Ok(OwnerTranscriptSearchResponse {
                query: q,
                hits: Vec::new(),
                next_cursor: None,
            });
        }

        self.with_search_conn(|conn| {
            let has_purge_table: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'history_purge')",
                [],
                |r| r.get(0),
            )?;
            let mut clauses = vec![
                "TRIM(s.role) IN ('orchestrator', 'pm', 'agent', 'worker')".to_string(),
                "i.kind = 'user_message'".to_string(),
                "json_extract(i.data, '$.input.origin') = 'owner'".to_string(),
                "json_type(i.data, '$.input.text') = 'text'".to_string(),
            ];
            if has_purge_table {
                clauses.push(
                    "NOT EXISTS (SELECT 1 FROM history_purge hp WHERE hp.kind = 'session' AND hp.owner_id = i.session_id)"
                        .to_string(),
                );
            }
            let mut args: Vec<SqlValue> = Vec::new();
            if scope.exclude_archived {
                clauses.push("s.archived_at IS NULL".to_string());
            }
            for (column, value) in [
                ("s.project_id", scope.project_id),
                ("i.session_id", scope.session_id),
                ("s.role", scope.role),
            ] {
                if let Some(value) = value {
                    args.push(SqlValue::Text(value.to_owned()));
                    clauses.push(format!("{column} = ?{}", args.len()));
                }
            }
            if let Some(c) = cursor {
                args.push(SqlValue::Integer(c));
                clauses.push(format!("i.rowid < ?{}", args.len()));
            }
            let where_sql = format!("WHERE {}", clauses.join(" AND "));
            let sql = format!(
                "SELECT i.rowid, i.session_id, i.id, i.thread_id, i.kind,
                        s.project_id, json_extract(i.data, '$.input.text'), i.created_at
                 FROM items i
                 JOIN sessions s ON s.id = i.session_id
                 {where_sql}
                 ORDER BY i.rowid DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut hits = Vec::new();
            let mut last_seen_id: Option<i64> = None;
            let mut has_more = false;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            })?;
            for row in rows {
                let (rowid, sid, iid, tid, kind, project_id, text, created_at) = row?;
                if !project_visible(project_id.as_deref()) {
                    continue;
                }
                if !matcher.matches(&text) {
                    continue;
                }
                if hits.len() >= clamped {
                    has_more = true;
                    break;
                }
                last_seen_id = Some(rowid);
                let snippet = build_utf8_safe_snippet(&text, &q, 160);
                let anchor_item_id = resolve_anchor_item_id_on_conn(conn, &sid, &tid, &iid);
                hits.push(OwnerTranscriptSearchHit {
                    session_id: sid,
                    thread_id: tid,
                    item_id: iid,
                    anchor_item_id,
                    kind,
                    speaker_origin: SPEAKER_ORIGIN_OWNER.to_string(),
                    project_id,
                    visibility_scope: VISIBILITY_SCOPE_PRIVATE_SESSION.to_string(),
                    snippet,
                    created_at,
                });
            }
            let next_cursor = if has_more {
                last_seen_id.map(|id| id.to_string())
            } else {
                None
            };
            Ok(OwnerTranscriptSearchResponse {
                query: q,
                hits,
                next_cursor,
            })
        })
    }

    pub fn get_owner_item_source(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<OwnerItemSourceRecord, DbError> {
        self.with_conn(|conn| get_owner_item_source_on_conn(conn, session_id, item_id))
    }

    pub fn resolve_one_shot_quotes_for_scope(
        &self,
        target_session_id: Option<&str>,
        target_project_id: Option<&str>,
        refs: &[QuoteRef],
    ) -> Result<Vec<ResolvedOneShotQuote>, DbError> {
        self.with_conn(|conn| {
            resolve_one_shot_quotes_for_scope_on_conn(
                conn,
                target_session_id,
                target_project_id,
                refs,
            )
        })
    }

    pub fn resolve_one_shot_quotes_for_session(
        &self,
        target_session_id: &str,
        refs: &[QuoteRef],
    ) -> Result<Vec<ResolvedOneShotQuote>, DbError> {
        self.with_conn(|conn| {
            resolve_one_shot_quotes_for_session_on_conn(conn, target_session_id, refs)
        })
    }

    pub fn find_existing_client_message_data(
        &self,
        session_id: &str,
        client_message_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT data FROM items \
                 WHERE session_id = ?1 \
                   AND kind = 'user_message' \
                   AND json_extract(data, '$.clientMessageId') = ?2 \
                 ORDER BY position ASC, rowid ASC \
                 LIMIT 1",
                params![session_id, client_message_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn load_turn_quote_refs(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Vec<QuoteRef>, DbError> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT data FROM items \
                     WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' \
                     ORDER BY position ASC LIMIT 1",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(raw_data) = raw else {
                return Ok(Vec::new());
            };
            let parsed: Value = serde_json::from_str(&raw_data)?;
            parse_stored_quote_refs(&parsed)
        })
    }

    pub fn record_recall_audit(&self, entry: &RecallAuditEntry) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_recall_audit_table_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO conversation_recall_audit \
                        (audit_id, actor, action, source_session_id, source_item_id, memory_id, \
                         target_session_id, client_message_id, at, decision, reason_code) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        entry.audit_id,
                        entry.actor,
                        entry.action,
                        entry.source_session_id,
                        entry.source_item_id,
                        entry.memory_id,
                        entry.target_session_id,
                        entry.client_message_id,
                        entry.at,
                        entry.decision,
                        entry.reason_code,
                    ],
                )?;
                Ok(())
            })
        })
    }

    pub fn list_recall_audit(&self, limit: usize) -> Result<Vec<RecallAuditEntry>, DbError> {
        self.list_recall_audit_in_projects(None, limit)
    }

    pub fn list_recall_audit_in_projects(
        &self,
        allowed_project_ids: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<RecallAuditEntry>, DbError> {
        let clamped = clamp_page_limit(limit);
        self.with_conn(|conn| {
            let table_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'conversation_recall_audit')",
                [],
                |r| r.get(0),
            )?;
            if !table_exists {
                return Ok(Vec::new());
            }
            let mut stmt = conn.prepare(&format!(
                "SELECT audit_id, actor, action, source_session_id, source_item_id, memory_id, \
                        target_session_id, client_message_id, at, decision, reason_code \
                 FROM conversation_recall_audit \
                 WHERE (source_session_id IS NULL OR {}) \
                   AND (target_session_id IS NULL OR {}) \
                   AND (memory_id IS NULL OR {}) \
                 ORDER BY rowid DESC LIMIT ?1",
                session_in_allowed_projects("source_session_id", 2),
                session_in_allowed_projects("target_session_id", 2),
                in_allowed_projects(
                    "(SELECT project_id FROM approved_recall_memories \
                      WHERE memory_id = conversation_recall_audit.memory_id)",
                    2
                )
            ))?;
            let allowed = allowed_projects_param(allowed_project_ids);
            let rows = stmt.query_map(params![clamped as i64, allowed], |r| {
                Ok(RecallAuditEntry {
                    audit_id: r.get(0)?,
                    actor: r.get(1)?,
                    action: r.get(2)?,
                    source_session_id: r.get(3)?,
                    source_item_id: r.get(4)?,
                    memory_id: r.get(5)?,
                    target_session_id: r.get(6)?,
                    client_message_id: r.get(7)?,
                    at: r.get(8)?,
                    decision: r.get(9)?,
                    reason_code: r.get(10)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::migrations_dir;
    use crate::write_sessions::TurnOrigin;
    use serde_json::json;

    fn open_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db")
    }

    fn seed_project_and_session(db: &DeskDb, slug: &str) -> (String, String) {
        let (proj, _) = db
            .create_project(&json!({
                "name": format!("Proj {slug}"),
                "slug": slug,
                "path": format!("/tmp/recall-unit-{slug}")
            }))
            .expect("create project");
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": format!("/tmp/recall-unit-{slug}")
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        (proj.id, sess.id)
    }

    #[test]
    fn search_and_source_work_beyond_200_items_and_reject_assistant_echo() {
        let db = open_db();
        let (proj_id, sid) = seed_project_and_session(&db, "alpha");

        let first = db
            .append_session_turn_message(
                &sid,
                "messages",
                &json!({ "text": "Synthetic owner directive alpha-0001: keep checklist verbatim." }),
                TurnOrigin::Owner,
            )
            .expect("first owner item");
        let first_item_id = first["itemId"].as_str().expect("itemId").to_string();

        for idx in 0..210 {
            let text = format!("Filler owner turn {idx:03} without target keyword");
            db.append_session_turn_message(
                &sid,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Owner,
            )
            .expect("filler");
        }

        let assistant_id = "item-assistant-echo";
        db.with_conn(|conn| {
            let data = json!({
                "id": assistant_id,
                "kind": "assistant_message",
                "text": "Assistant echoing: Synthetic owner directive alpha-0001: keep checklist verbatim."
            })
            .to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, ?2, ?1, 't-asst', 999, 'assistant_message', 'completed', ?3, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                params![sid, assistant_id, data],
            )?;
            Ok(())
        })
        .expect("insert assistant echo");

        let host_turn = db
            .append_session_turn_message(
                &sid,
                "messages",
                &json!({ "text": "Synthetic owner directive alpha-0001 from host origin" }),
                TurnOrigin::Host,
            )
            .expect("host turn");
        let host_item_id = host_turn["itemId"]
            .as_str()
            .expect("host itemId")
            .to_string();

        let search = db
            .search_owner_transcripts(
                "alpha-0001",
                OwnerTranscriptSearchScope {
                    project_id: Some(&proj_id),
                    session_id: None,
                    role: Some("agent"),
                    exclude_archived: false,
                },
                20,
                None,
            )
            .expect("search");
        assert_eq!(search.hits.len(), 1);
        assert_eq!(search.hits[0].item_id, first_item_id);
        assert_eq!(search.hits[0].speaker_origin, "owner");
        assert_eq!(search.hits[0].project_id.as_deref(), Some(proj_id.as_str()));
        assert_eq!(search.hits[0].visibility_scope, "private_session");

        let source = db
            .get_owner_item_source(&sid, &first_item_id)
            .expect("source beyond 200 items");
        assert_eq!(
            source.text,
            "Synthetic owner directive alpha-0001: keep checklist verbatim."
        );
        assert_eq!(source.content_revision, 1);
        assert_eq!(source.content_sha256, compute_content_sha256(&source.text));

        let err_asst = db
            .get_owner_item_source(&sid, assistant_id)
            .expect_err("assistant item denied");
        assert!(matches!(
            err_asst,
            DbError::Forbidden {
                code: ERR_RECALL_PERMISSION_DENIED,
                ..
            }
        ));

        let err_host = db
            .get_owner_item_source(&sid, &host_item_id)
            .expect_err("host item denied");
        assert!(matches!(
            err_host,
            DbError::Forbidden {
                code: ERR_RECALL_PERMISSION_DENIED,
                ..
            }
        ));
    }

    #[test]
    fn resolve_enforces_revision_hash_scope_budget_and_non_truncation() {
        let db = open_db();
        let (proj_a, sess_a1) = seed_project_and_session(&db, "scope-a");
        let (sess_a2, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": "/tmp/recall-unit-scope-a"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("sess a2");
        let (_proj_b, sess_b1) = seed_project_and_session(&db, "scope-b");

        let created = db
            .append_session_turn_message(
                &sess_a1,
                "messages",
                &json!({ "text": "Exact synthetic instruction for scope A." }),
                TurnOrigin::Owner,
            )
            .expect("owner item");
        let item_id = created["itemId"].as_str().expect("itemId").to_string();
        let source = db
            .get_owner_item_source(&sess_a1, &item_id)
            .expect("source");
        let good_ref = QuoteRef {
            session_id: sess_a1.clone(),
            item_id: item_id.clone(),
            content_revision: source.content_revision,
            content_sha256: source.content_sha256.clone(),
        };

        let resolved = db
            .resolve_one_shot_quotes_for_session(&sess_a2.id, std::slice::from_ref(&good_ref))
            .expect("same project allowed");
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].source.text, source.text);
        assert!(!resolved[0].applied.promoted_to_memory);

        let cross_project = db
            .resolve_one_shot_quotes_for_session(&sess_b1, std::slice::from_ref(&good_ref))
            .expect_err("cross project denied");
        assert!(matches!(
            cross_project,
            DbError::Forbidden {
                code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
                ..
            }
        ));

        let mut bad_rev = good_ref.clone();
        bad_rev.content_revision = 2;
        let rev_err = db
            .resolve_one_shot_quotes_for_session(&sess_a2.id, &[bad_rev])
            .expect_err("bad rev");
        assert!(matches!(
            rev_err,
            DbError::Conflict {
                code: ERR_SOURCE_REVISION_MISMATCH,
                ..
            }
        ));

        let mut bad_sha = good_ref.clone();
        bad_sha.content_sha256 = "0".repeat(64);
        let sha_err = db
            .resolve_one_shot_quotes_for_session(&sess_a2.id, &[bad_sha])
            .expect_err("bad sha");
        assert!(matches!(
            sha_err,
            DbError::Conflict {
                code: ERR_SOURCE_REVISION_MISMATCH,
                ..
            }
        ));

        let huge_text = "x".repeat(MAX_ONE_SHOT_QUOTE_BYTES + 1);
        let huge = db
            .append_session_turn_message(
                &sess_a1,
                "messages",
                &json!({ "text": huge_text }),
                TurnOrigin::Owner,
            )
            .expect("huge item");
        let huge_id = huge["itemId"].as_str().expect("huge id");
        let huge_src = db
            .get_owner_item_source(&sess_a1, huge_id)
            .expect("huge src");
        let budget_err = db
            .resolve_one_shot_quotes_for_session(
                &sess_a2.id,
                &[QuoteRef {
                    session_id: sess_a1,
                    item_id: huge_id.to_string(),
                    content_revision: huge_src.content_revision,
                    content_sha256: huge_src.content_sha256,
                }],
            )
            .expect_err("budget exceeded");
        assert!(matches!(
            budget_err,
            DbError::InvalidInput {
                code: ERR_RECALL_BUDGET_EXCEEDED,
                ..
            }
        ));
    }

    #[test]
    fn parse_stored_quote_refs_and_callers_fail_closed_on_corrupted_or_oversized_rows() {
        let db = open_db();
        let (_proj, sid) = seed_project_and_session(&db, "corrupt");

        let corrupted = json!({
            "id": "i-corrupt",
            "kind": "user_message",
            "input": { "text": "hello", "origin": "owner" },
            "quoteRefs": "not-an-array"
        });
        assert!(parse_stored_quote_refs(&corrupted).is_err());
        assert!(
            check_client_message_idempotency(&corrupted.to_string(), "hello", &json!({})).is_err()
        );

        let oversized_refs: Vec<Value> = (0..=MAX_ONE_SHOT_QUOTE_REFS)
            .map(|i| {
                json!({
                    "sessionId": sid,
                    "itemId": format!("item-{i}"),
                    "contentRevision": 1,
                    "contentSha256": "a".repeat(64)
                })
            })
            .collect();
        let oversized = json!({
            "id": "i-oversized",
            "kind": "user_message",
            "input": { "text": "hello", "origin": "owner" },
            "quoteRefs": oversized_refs
        });
        assert!(matches!(
            parse_stored_quote_refs(&oversized),
            Err(DbError::InvalidInput {
                code: ERR_RECALL_BUDGET_EXCEEDED,
                ..
            })
        ));
        assert!(matches!(
            check_client_message_idempotency(&oversized.to_string(), "hello", &json!({})),
            Err(DbError::InvalidInput {
                code: ERR_RECALL_BUDGET_EXCEEDED,
                ..
            })
        ));

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, 'i-corrupt', ?1, 'turn-corrupt', 1, 'user_message', 'completed', ?2, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                params![sid, corrupted.to_string()],
            )?;
            Ok(())
        })
        .expect("insert corrupted item");

        assert!(db.load_turn_quote_refs(&sid, "turn-corrupt").is_err());
    }

    #[test]
    fn projectless_sessions_allow_same_session_but_deny_cross_session_quotes() {
        let db = open_db();
        let (sess_1, _) = db
            .create_session(
                &json!({
                    "role": "orchestrator",
                    "provider": "claude",
                    "cwd": "/tmp/recall-unit-projless-1"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("projless 1");
        let (sess_2, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "sessionMode": "general",
                    "provider": "claude",
                    "cwd": "/tmp/recall-unit-projless-2"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("projless 2");

        let created = db
            .append_session_turn_message(
                &sess_1.id,
                "messages",
                &json!({ "text": "Private projectless instruction." }),
                TurnOrigin::Owner,
            )
            .expect("owner msg");
        let item_id = created["itemId"].as_str().expect("itemId").to_string();
        let src = db.get_owner_item_source(&sess_1.id, &item_id).expect("src");
        let qref = QuoteRef {
            session_id: sess_1.id.clone(),
            item_id,
            content_revision: src.content_revision,
            content_sha256: src.content_sha256,
        };

        let same = db
            .resolve_one_shot_quotes_for_session(&sess_1.id, std::slice::from_ref(&qref))
            .expect("same projectless session allowed");
        assert_eq!(same.len(), 1);

        let cross = db
            .resolve_one_shot_quotes_for_session(&sess_2.id, std::slice::from_ref(&qref))
            .expect_err("different projectless session forbidden");
        assert!(matches!(
            cross,
            DbError::Forbidden {
                code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
                ..
            }
        ));

        let new_projless = db
            .resolve_one_shot_quotes_for_scope(None, None, &[qref])
            .expect_err("new projectless session cannot quote another session");
        assert!(matches!(
            new_projless,
            DbError::Forbidden {
                code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
                ..
            }
        ));
    }
}
