use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{InboxItemRecord, QueuedMessageRecord, SessionRecord};
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

fn json_text(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| {
        if v.is_null() {
            None
        } else {
            serde_json::to_string(v).ok()
        }
    })
}

struct MutableSessionRow {
    role: String,
    root_thread_id: Option<String>,
    title: Option<String>,
    status: String,
    model: Option<String>,
    effort: Option<String>,
    autonomy: String,
    progress: Option<String>,
    plan_mode: bool,
    archived_at: Option<String>,
}

fn ensure_session_mutable(
    conn: &Connection,
    session_id: &str,
) -> Result<MutableSessionRow, DbError> {
    let mut stmt = conn.prepare(
        "SELECT role, root_thread_id, title, status, model, effort, autonomy, progress, \
         plan_mode, archived_at FROM sessions WHERE id = ?1 LIMIT 1",
    )?;
    let row = stmt
        .query_row([session_id], |r| {
            Ok(MutableSessionRow {
                role: r.get(0)?,
                root_thread_id: r.get(1)?,
                title: r.get(2)?,
                status: r.get(3)?,
                model: r.get(4)?,
                effort: r.get(5)?,
                autonomy: r.get(6)?,
                progress: r.get(7)?,
                plan_mode: r.get::<_, i64>(8)? != 0,
                archived_at: r.get(9)?,
            })
        })
        .optional()?;
    let Some(session) = row else {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: format!("Session {session_id} not found"),
        });
    };
    if session.archived_at.is_some() && matches!(session.role.as_str(), "orchestrator" | "pm") {
        return Err(DbError::Conflict {
            code: "role_session_archived",
            message: format!("Role session {session_id} is archived"),
        });
    }
    Ok(session)
}

fn load_queued_messages_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<QueuedMessageRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, session_id, input, sender, created_at FROM queued_messages \
         WHERE session_id = ?1 ORDER BY created_at ASC",
    )?;
    let rows = stmt
        .query_map([session_id], |r| {
            let raw_input: String = r.get(2)?;
            let input = serde_json::from_str(&raw_input).unwrap_or(Value::String(raw_input));
            Ok(QueuedMessageRecord {
                id: r.get(0)?,
                session_id: r.get(1)?,
                input,
                sender: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

impl DeskDb {
    pub fn create_session(&self, input: &Value) -> Result<(SessionRecord, i64), DbError> {
        let project_id = input
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let role = input
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("worker")
            .to_string();
        let parent_session_id = input
            .get("parentSessionId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let started_by = input
            .get("startedBy")
            .and_then(Value::as_str)
            .unwrap_or("human")
            .to_string();
        let purpose = input
            .get("purpose")
            .or_else(|| input.get("prompt"))
            .or_else(|| input.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("Session")
            .to_string();
        let work_key = input
            .get("workKey")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("work-{}", &new_uuid()[..8]));
        let scope = input
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("project")
            .to_string();
        let title = input
            .get("title")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let provider = input
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("codex")
            .to_string();
        let model = input
            .get("model")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let effort = input
            .get("effort")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let autonomy = input
            .get("autonomy")
            .and_then(Value::as_str)
            .unwrap_or("supervised")
            .to_string();
        let status = input
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("waiting")
            .to_string();
        let cwd = input
            .get("cwd")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| ".".to_string());
        let plan_mode = input
            .get("planMode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let forked_from = input
            .get("forkedFrom")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let account_id = input
            .get("accountId")
            .and_then(Value::as_str)
            .map(ToString::to_string);

        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let root_thread_id = input
            .get("rootThreadId")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let now = now_iso();

        let sid = id.clone();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO sessions (id, project_id, role, parent_session_id, started_by, \
                     purpose, work_key, scope, title, provider, model, effort, autonomy, status, \
                     cwd, root_thread_id, created_at, updated_at, plan_mode, forked_from, account_id) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?17, ?18, ?19, ?20)",
                    params![
                        sid,
                        project_id,
                        role,
                        parent_session_id,
                        started_by,
                        purpose,
                        work_key,
                        scope,
                        title,
                        provider,
                        model,
                        effort,
                        autonomy,
                        status,
                        cwd,
                        root_thread_id,
                        now,
                        i64::from(plan_mode),
                        forked_from,
                        account_id
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.created",
                    &json!({ "sessionId": sid, "projectId": project_id, "role": role }),
                )
            })
        })?;
        let record = self.get_session(&id)?;
        Ok((record, seq))
    }

    pub fn update_session(&self, id: &str, patch: &Value) -> Result<(SessionRecord, i64), DbError> {
        let sid = id.to_string();
        let patch_clone = patch.clone();
        let now = now_iso();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = ensure_session_mutable(tx, &sid)?;
                let title = patch_clone
                    .get("title")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.title);
                let status = patch_clone
                    .get("status")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or(current.status);
                let model = patch_clone
                    .get("model")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.model);
                let effort = patch_clone
                    .get("effort")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.effort);
                let autonomy = patch_clone
                    .get("autonomy")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or(current.autonomy);
                let progress = patch_clone
                    .get("progress")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.progress);
                let plan_mode = patch_clone
                    .get("planMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(current.plan_mode);
                tx.execute(
                    "UPDATE sessions SET title = ?2, status = ?3, model = ?4, effort = ?5, \
                     autonomy = ?6, progress = ?7, plan_mode = ?8, updated_at = ?9 WHERE id = ?1",
                    params![
                        sid,
                        title,
                        status,
                        model,
                        effort,
                        autonomy,
                        progress,
                        i64::from(plan_mode),
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "sessionId": sid, "patch": patch_clone }),
                )
            })
        })?;
        Ok((self.get_session(id)?, seq))
    }

    pub fn set_session_archived(
        &self,
        id: &str,
        archived: bool,
    ) -> Result<(SessionRecord, i64), DbError> {
        let sid = id.to_string();
        let now = now_iso();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let exists: Option<String> = tx
                    .query_row("SELECT id FROM sessions WHERE id = ?1", [&sid], |r| {
                        r.get(0)
                    })
                    .optional()?;
                if exists.is_none() {
                    return Err(DbError::NotFound {
                        code: "session_not_found",
                        message: format!("Session {sid} not found"),
                    });
                }
                let archived_val = archived.then(|| now.clone());
                let ended_val = archived.then(|| now.clone());
                let status = if archived { "archived" } else { "waiting" };
                tx.execute(
                    "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?3), \
                     status = ?4, updated_at = ?5 WHERE id = ?1",
                    params![sid, archived_val, ended_val, status, now],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    if archived {
                        "session.archived"
                    } else {
                        "session.unarchived"
                    },
                    &json!({ "sessionId": sid, "archived": archived }),
                )
            })
        })?;
        Ok((self.get_session(id)?, seq))
    }

    pub fn append_session_turn_message(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let sid = session_id.to_string();
        let act = action.to_string();
        let payload = body.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = ensure_session_mutable(tx, &sid)?;
                let thread_id = payload
                    .get("threadId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(session.root_thread_id.clone())
                    .unwrap_or_else(|| sid.clone());
                let turn_id = new_uuid();
                let item_id = new_uuid();
                let turn_status = if act == "stop" || act == "interrupt" {
                    "interrupted"
                } else {
                    "running"
                };
                let new_status = match act.as_str() {
                    "stop" | "interrupt" => "waiting",
                    "compact" => "waiting",
                    _ => "running",
                };
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![sid, turn_id, thread_id, turn_status, now, act],
                )?;
                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                    [&sid],
                    |r| r.get(0),
                )?;
                let data_json = serde_json::to_string(&payload)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                    params![sid, item_id, thread_id, turn_id, next_pos, act, "completed", data_json, now],
                )?;
                tx.execute(
                    "UPDATE sessions SET status = ?2, updated_at = ?3 WHERE id = ?1",
                    params![sid, new_status, now],
                )?;
                let event_type = format!("session.{act}");
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    &event_type,
                    &json!({
                        "sessionId": sid,
                        "threadId": thread_id,
                        "turnId": turn_id,
                        "itemId": item_id,
                        "action": act
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "itemId": item_id,
                    "status": new_status
                }))
            })
        })
    }

    pub fn fork_session(
        &self,
        source_id: &str,
        body: &Value,
    ) -> Result<(SessionRecord, i64), DbError> {
        let source = self.get_session(source_id)?;
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| source.title.clone().map(|t| format!("{t} (fork)")));
        let input = json!({
            "projectId": source.project_id,
            "role": source.role,
            "parentSessionId": source.id,
            "startedBy": "human",
            "purpose": body.get("purpose").and_then(Value::as_str).unwrap_or(&source.purpose),
            "scope": source.scope,
            "title": title,
            "provider": body.get("provider").and_then(Value::as_str).unwrap_or(&source.provider),
            "model": body.get("model").and_then(Value::as_str).or(source.model.as_deref()),
            "effort": source.effort,
            "autonomy": source.autonomy,
            "status": "waiting",
            "cwd": source.cwd,
            "forkedFrom": source_id,
            "accountId": source.account_id
        });
        self.create_session(&input)
    }

    pub fn enqueue_session_message(
        &self,
        session_id: &str,
        input: &Value,
        sender: Option<&str>,
    ) -> Result<(QueuedMessageRecord, Vec<QueuedMessageRecord>), DbError> {
        let sid = session_id.to_string();
        let input_json = serde_json::to_string(input)?;
        let sender_owned = sender.map(ToString::to_string);
        let qid = new_uuid();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = ensure_session_mutable(tx, &sid)?;
                tx.execute(
                    "INSERT INTO queued_messages (id, session_id, input, sender, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![qid, sid, input_json, sender_owned, now],
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.added",
                    &json!({ "sessionId": sid, "messageId": qid }),
                )?;
                let all = load_queued_messages_on_conn(tx, &sid)?;
                let created =
                    all.iter()
                        .find(|m| m.id == qid)
                        .cloned()
                        .ok_or(DbError::NotFound {
                            code: "queue_item_not_found",
                            message: "Queued item not found".to_string(),
                        })?;
                Ok((created, all))
            })
        })
    }

    pub fn update_queued_message(
        &self,
        session_id: &str,
        message_id: &str,
        input: &Value,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        let input_json = serde_json::to_string(input)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE queued_messages SET input = ?3 WHERE id = ?1 AND session_id = ?2",
                    params![mid, sid, input_json],
                )?;
                if changed == 0 {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queued message {mid} not found"),
                    });
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.updated",
                    &json!({ "sessionId": sid, "messageId": mid }),
                )?;
                load_queued_messages_on_conn(tx, &sid)
            })
        })
    }

    pub fn delete_or_send_queued_message(
        &self,
        session_id: &str,
        message_id: &str,
        send_now: bool,
    ) -> Result<(Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = load_queued_messages_on_conn(tx, &sid)?
                    .into_iter()
                    .find(|m| m.id == mid);
                let Some(popped) = existing else {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queued message {mid} not found"),
                    });
                };
                tx.execute(
                    "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                    params![mid, sid],
                )?;
                if send_now {
                    tx.execute(
                        "UPDATE sessions SET status = 'running', updated_at = ?2 WHERE id = ?1",
                        params![sid, now],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    if send_now {
                        "session.queue.sent_now"
                    } else {
                        "session.queue.deleted"
                    },
                    &json!({ "sessionId": sid, "messageId": mid }),
                )?;
                let remaining = load_queued_messages_on_conn(tx, &sid)?;
                Ok((Some(popped), remaining))
            })
        })
    }

    pub fn mutate_inbox_items(
        &self,
        ids: &[String],
        status: &str,
        resolution: Option<&Value>,
    ) -> Result<usize, DbError> {
        let owned_ids = ids.to_vec();
        let target_status = status.to_string();
        let res_str = json_text(resolution);
        let now = now_iso();
        let resolved_at = if matches!(target_status.as_str(), "resolved" | "dismissed") {
            Some(now.clone())
        } else {
            None
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut count = 0usize;
                for item_id in &owned_ids {
                    let changed = tx.execute(
                        "UPDATE inbox_items SET status = ?2, resolution = COALESCE(?3, resolution), \
                         resolved_at = ?4, updated_at = ?5 WHERE id = ?1",
                        params![item_id, target_status, res_str, resolved_at, now],
                    )?;
                    if changed > 0 {
                        count += changed;
                        append_event_on_conn(
                            tx,
                            None,
                            "inbox.updated",
                            &json!({ "id": item_id, "status": target_status }),
                        )?;
                    }
                }
                Ok(count)
            })
        })
    }

    pub fn retry_inbox_item(&self, id: &str) -> Result<InboxItemRecord, DbError> {
        let iid = id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE inbox_items SET status = 'open', attempts = attempts + 1, \
                     resolved_at = NULL, updated_at = ?2 WHERE id = ?1",
                    params![iid, now],
                )?;
                if changed == 0 {
                    return Err(DbError::NotFound {
                        code: "inbox_item_not_found",
                        message: format!("Inbox item {iid} not found"),
                    });
                }
                append_event_on_conn(tx, None, "inbox.retried", &json!({ "id": iid }))?;
                Ok(())
            })
        })?;
        self.get_inbox_item(id)
    }

    pub fn ensure_role_session(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        body: &Value,
    ) -> Result<(SessionRecord, i64), DbError> {
        let existing_id: Option<String> = if !force_new {
            self.with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT id FROM sessions WHERE role = ?1 \
                         AND ((?2 IS NULL AND project_id IS NULL) OR project_id = ?2) \
                         AND archived_at IS NULL ORDER BY updated_at DESC LIMIT 1",
                        params![role, project_id],
                        |r| r.get(0),
                    )
                    .optional()?)
            })?
        } else {
            None
        };
        if let Some(id) = existing_id {
            return Ok((self.get_session(&id)?, 0));
        }
        let mut payload = body.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("role".to_string(), Value::String(role.to_string()));
            if let Some(pid) = project_id {
                obj.insert("projectId".to_string(), Value::String(pid.to_string()));
            }
            obj.entry("purpose".to_string())
                .or_insert_with(|| Value::String(format!("{role} session")));
        }
        self.create_session(&payload)
    }

    pub fn list_notices(&self, project_id: Option<&str>) -> Result<Vec<Value>, DbError> {
        let pid = project_id.map(ToString::to_string);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, type, target, project_id, session_id, notice, created_at, delivered_at, not_before \
                 FROM notices WHERE (?1 IS NULL OR project_id = ?1) ORDER BY created_at DESC LIMIT 200",
            )?;
            let rows = stmt
                .query_map([pid.as_deref()], |r| {
                    let notice_raw: String = r.get(5)?;
                    let notice_json: Value =
                        serde_json::from_str(&notice_raw).unwrap_or(Value::String(notice_raw));
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "type": r.get::<_, String>(1)?,
                        "target": r.get::<_, String>(2)?,
                        "projectId": r.get::<_, Option<String>>(3)?,
                        "sessionId": r.get::<_, Option<String>>(4)?,
                        "notice": notice_json,
                        "createdAt": r.get::<_, String>(6)?,
                        "deliveredAt": r.get::<_, Option<String>>(7)?,
                        "notBefore": r.get::<_, Option<String>>(8)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn list_conflicts(&self, project_id: Option<&str>) -> Result<Vec<Value>, DbError> {
        let pid = project_id.map(ToString::to_string);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, record, created_at FROM conflicts \
                 WHERE (?1 IS NULL OR project_id = ?1) ORDER BY created_at DESC LIMIT 200",
            )?;
            let rows = stmt
                .query_map([pid.as_deref()], |r| {
                    let raw: String = r.get(2)?;
                    let record: Value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "projectId": r.get::<_, Option<String>>(1)?,
                        "record": record,
                        "createdAt": r.get::<_, String>(3)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn resolve_conflict(&self, id: &str, body: &Value) -> Result<Value, DbError> {
        let cid = id.to_string();
        let res = body.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let raw: Option<String> = tx
                    .query_row(
                        "SELECT record FROM conflicts WHERE id = ?1 LIMIT 1",
                        [&cid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(record_str) = raw else {
                    return Err(DbError::NotFound {
                        code: "conflict_not_found",
                        message: format!("Conflict {cid} not found"),
                    });
                };
                let mut record: Value =
                    serde_json::from_str(&record_str).unwrap_or_else(|_| json!({}));
                if let Some(obj) = record.as_object_mut() {
                    obj.insert("status".to_string(), Value::String("resolved".to_string()));
                    obj.insert("resolvedAt".to_string(), Value::String(now.clone()));
                    obj.insert("resolution".to_string(), res.clone());
                }
                let updated_str = serde_json::to_string(&record)?;
                tx.execute(
                    "UPDATE conflicts SET record = ?2 WHERE id = ?1",
                    params![cid, updated_str],
                )?;
                let _ = tx.execute(
                    "UPDATE inbox_items SET status = 'resolved', resolved_at = ?2, updated_at = ?2 \
                     WHERE id = ?1",
                    params![cid, now],
                );
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "conflict.resolved",
                    &json!({ "conflictId": cid }),
                )?;
                Ok(json!({ "ok": true, "seq": seq, "id": cid, "record": record }))
            })
        })
    }

    pub fn get_factory_project_state(&self, project_id: &str) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            let loop_row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT state, loop, updated_at FROM factory_loops WHERE project_id = ?1",
                    [&pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let mut item_stmt = conn.prepare(
                "SELECT id, stage, work_key, item, created_at, updated_at FROM factory_items \
                 WHERE project_id = ?1 ORDER BY updated_at DESC LIMIT 200",
            )?;
            let items = item_stmt
                .query_map([&pid], |r| {
                    let raw: String = r.get(3)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "stage": r.get::<_, String>(1)?,
                        "workKey": r.get::<_, String>(2)?,
                        "item": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        "createdAt": r.get::<_, String>(4)?,
                        "updatedAt": r.get::<_, String>(5)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut digest_stmt = conn.prepare(
                "SELECT id, day, digest, created_at FROM factory_digests \
                 WHERE project_id = ?1 ORDER BY created_at DESC LIMIT 30",
            )?;
            let digests = digest_stmt
                .query_map([&pid], |r| {
                    let raw: String = r.get(2)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "day": r.get::<_, String>(1)?,
                        "digest": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        "createdAt": r.get::<_, String>(3)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut lesson_stmt = conn.prepare(
                "SELECT id, key, lesson, last_seen_at, removed_at FROM factory_lessons \
                 WHERE project_id = ?1 AND removed_at IS NULL ORDER BY last_seen_at DESC LIMIT 100",
            )?;
            let lessons = lesson_stmt
                .query_map([&pid], |r| {
                    let raw: String = r.get(2)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "key": r.get::<_, String>(1)?,
                        "lesson": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        "lastSeenAt": r.get::<_, String>(3)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let loop_val = loop_row.map(|(state, raw, updated_at)| {
                json!({
                    "projectId": pid,
                    "state": state,
                    "loop": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                    "updatedAt": updated_at
                })
            });
            Ok(json!({
                "projectId": pid,
                "loop": loop_val,
                "items": items,
                "digests": digests,
                "lessons": lessons
            }))
        })
    }

    pub fn upsert_factory_loop_state(
        &self,
        project_id: &str,
        state: &str,
        loop_patch: &Value,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let st = state.to_string();
        let patch = loop_patch.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let loop_json = serde_json::to_string(&patch)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, st, loop_json, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": st }),
                )?;
                Ok(json!({ "projectId": pid, "state": st, "loop": patch, "updatedAt": now }))
            })
        })
    }

    pub fn upsert_factory_item(
        &self,
        project_id: &str,
        item_id: Option<&str>,
        stage: &str,
        work_key: &str,
        item: &Value,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let id = item_id
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let st = stage.to_string();
        let wk = work_key.to_string();
        let item_val = item.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let encoded = serde_json::to_string(&item_val)?;
                tx.execute(
                    "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
                     ON CONFLICT(id) DO UPDATE SET stage = excluded.stage, item = excluded.item, updated_at = excluded.updated_at",
                    params![id, pid, st, wk, encoded, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": pid, "itemId": id, "stage": st }),
                )?;
                Ok(json!({ "id": id, "projectId": pid, "stage": st, "workKey": wk, "item": item_val }))
            })
        })
    }

    pub fn remove_factory_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, DbError> {
        let pid = project_id.to_string();
        let lid = lesson_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE factory_lessons SET removed_at = ?3 WHERE id = ?1 AND project_id = ?2",
                    params![lid, pid, now],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "factory.lesson.updated",
                        &json!({ "projectId": pid, "lessonId": lid, "removed": true }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }
}
