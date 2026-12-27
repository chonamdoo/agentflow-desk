use af_desk_db_core::{DbError, append_event_on_conn, with_write_tx};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::SessionsDb;

pub const SECRET_REQUEST_STATUS_PENDING: &str = "pending";
pub const SECRET_REQUEST_STATUS_SAVED: &str = "saved";
pub const SECRET_REQUEST_STATUS_DECLINED: &str = "declined";
pub const SECRET_REQUEST_STATUS_CANCELLED: &str = "cancelled";
pub const SECRET_REQUEST_STATUS_TIMED_OUT: &str = "timed_out";

pub const SECRET_REQUEST_EVENT_UPDATED: &str = "session.secret_request.updated";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestFieldSpec {
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    pub secret: bool,
    pub optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestRecord {
    pub request_id: String,
    pub session_id: String,
    pub project_id: Option<String>,
    pub turn_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_request_id: Option<String>,
    pub label: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    pub delivery: String,
    pub fields: Vec<SecretRequestFieldSpec>,
    pub status: String,
    pub card_json: String,
    pub surface_id: String,
    pub template_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_reason: Option<String>,
    pub expires_at_ms: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateSecretRequestInput {
    pub request_id: String,
    pub session_id: String,
    pub project_id: Option<String>,
    pub turn_id: String,
    pub client_request_id: Option<String>,
    pub label: String,
    pub reason: String,
    pub url: Option<String>,
    pub placeholder: Option<String>,
    pub delivery: String,
    pub fields: Vec<SecretRequestFieldSpec>,
    pub card_json: String,
    pub surface_id: String,
    pub template_id: String,
    pub expires_at_ms: i64,
    pub now_rfc3339: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRefRecord {
    pub handle: String,
    pub request_id: String,
    pub session_id: String,
    pub project_id: Option<String>,
    pub field_name: String,
    pub vault_key: String,
    pub delivery: String,
    pub file_path: Option<String>,
    pub expires_at_ms: i64,
    pub consumed_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionSecretRequestInput<'a> {
    pub session_id: &'a str,
    pub request_id: &'a str,
    pub target_status: &'a str,
    pub close_reason: Option<&'a str>,
    pub now_ms: i64,
    pub now_rfc3339: &'a str,
    pub set_answered_at: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRequestTransitionOutcome {
    Updated(SecretRequestRecord),
    NotFound,
    AlreadyAnswered(SecretRequestRecord),
    AgentStopped(SecretRequestRecord),
    Expired(SecretRequestRecord),
}

fn secret_request_event_payload(
    session_id: &str,
    request_id: &str,
    status: &str,
    updated_at: &str,
) -> serde_json::Value {
    json!({
        "sessionId": session_id,
        "requestId": request_id,
        "status": status,
        "updatedAt": updated_at,
    })
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<SecretRequestRecord> {
    let fields_json: String = row.get(10)?;
    let fields: Vec<SecretRequestFieldSpec> = serde_json::from_str(&fields_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(SecretRequestRecord {
        request_id: row.get(0)?,
        session_id: row.get(1)?,
        project_id: row.get(2)?,
        turn_id: row.get(3)?,
        client_request_id: row.get(4)?,
        label: row.get(5)?,
        reason: row.get(6)?,
        url: row.get(7)?,
        placeholder: row.get(8)?,
        delivery: row.get(9)?,
        fields,
        status: row.get(11)?,
        card_json: row.get(12)?,
        surface_id: row.get(13)?,
        template_id: row.get(14)?,
        close_reason: row.get(15)?,
        expires_at_ms: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
        answered_at: row.get(19)?,
    })
}

const SELECT_COLS: &str = "request_id, session_id, project_id, turn_id, client_request_id, \
    label, reason, url, placeholder, delivery, fields_json, status, card_json, surface_id, \
    template_id, close_reason, expires_at_ms, created_at, updated_at, answered_at";

fn select_request_by_id(
    conn: &rusqlite::Connection,
    request_id: &str,
    session_id: &str,
) -> Result<Option<SecretRequestRecord>, DbError> {
    conn.query_row(
        &format!(
            "SELECT {SELECT_COLS} FROM session_secret_requests \
             WHERE request_id = ?1 AND session_id = ?2 LIMIT 1"
        ),
        params![request_id, session_id],
        row_to_record,
    )
    .optional()
    .map_err(Into::into)
}

fn select_request_by_client_id(
    conn: &rusqlite::Connection,
    session_id: &str,
    client_request_id: &str,
) -> Result<Option<SecretRequestRecord>, DbError> {
    conn.query_row(
        &format!(
            "SELECT {SELECT_COLS} FROM session_secret_requests \
             WHERE session_id = ?1 AND client_request_id = ?2 LIMIT 1"
        ),
        params![session_id, client_request_id],
        row_to_record,
    )
    .optional()
    .map_err(Into::into)
}

fn row_to_secret_ref(row: &rusqlite::Row<'_>) -> rusqlite::Result<SecretRefRecord> {
    Ok(SecretRefRecord {
        handle: row.get(0)?,
        request_id: row.get(1)?,
        session_id: row.get(2)?,
        project_id: row.get(3)?,
        field_name: row.get(4)?,
        vault_key: row.get(5)?,
        delivery: row.get(6)?,
        file_path: row.get(7)?,
        expires_at_ms: row.get(8)?,
        consumed_at: row.get(9)?,
        created_at: row.get(10)?,
    })
}

impl SessionsDb<'_> {
    pub fn create_secret_request(
        &self,
        input: &CreateSecretRequestInput,
    ) -> Result<(SecretRequestRecord, bool), DbError> {
        let fields_json =
            serde_json::to_string(&input.fields).map_err(|e| DbError::InvalidInput {
                code: "invalid_value",
                message: format!("serialize fields: {e}"),
            })?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(cid) = input.client_request_id.as_deref()
                    && let Some(existing) = select_request_by_client_id(tx, &input.session_id, cid)?
                {
                    return Ok((existing, false));
                }
                tx.execute(
                    "INSERT INTO session_secret_requests (\
                        request_id, session_id, project_id, turn_id, client_request_id, \
                        label, reason, url, placeholder, delivery, fields_json, status, \
                        card_json, surface_id, template_id, close_reason, expires_at_ms, \
                        created_at, updated_at, answered_at\
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, NULL, ?16, ?17, ?17, NULL)",
                    params![
                        input.request_id,
                        input.session_id,
                        input.project_id,
                        input.turn_id,
                        input.client_request_id,
                        input.label,
                        input.reason,
                        input.url,
                        input.placeholder,
                        input.delivery,
                        fields_json,
                        SECRET_REQUEST_STATUS_PENDING,
                        input.card_json,
                        input.surface_id,
                        input.template_id,
                        input.expires_at_ms,
                        input.now_rfc3339,
                    ],
                )?;
                let rec = select_request_by_id(tx, &input.request_id, &input.session_id)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "not_found",
                        message: "created secret request not found".to_string(),
                    })?;
                let payload = secret_request_event_payload(
                    &rec.session_id,
                    &rec.request_id,
                    &rec.status,
                    &rec.updated_at,
                );
                append_event_on_conn(
                    tx,
                    Some(&rec.session_id),
                    SECRET_REQUEST_EVENT_UPDATED,
                    &payload,
                )?;
                Ok((rec, true))
            })
        })
    }

    pub fn get_secret_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<SecretRequestRecord>, DbError> {
        self.with_conn(|conn| select_request_by_id(conn, request_id, session_id))
    }

    pub fn list_secret_requests(
        &self,
        session_id: &str,
    ) -> Result<Vec<SecretRequestRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SELECT_COLS} FROM session_secret_requests \
                 WHERE session_id = ?1 ORDER BY created_at ASC, request_id ASC"
            ))?;
            let rows = stmt.query_map(params![session_id], row_to_record)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn transition_secret_request_cas(
        &self,
        input: &TransitionSecretRequestInput<'_>,
    ) -> Result<SecretRequestTransitionOutcome, DbError> {
        let session_id = input.session_id;
        let request_id = input.request_id;
        let target_status = input.target_status;
        let close_reason = input.close_reason;
        let now_ms = input.now_ms;
        let now_rfc3339 = input.now_rfc3339;
        let answered_at = input.set_answered_at.then_some(now_rfc3339);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE session_secret_requests \
                     SET status = ?1, close_reason = ?2, updated_at = ?3, answered_at = ?4 \
                     WHERE request_id = ?5 AND session_id = ?6 \
                       AND status = 'pending' AND expires_at_ms > ?7",
                    params![
                        target_status,
                        close_reason,
                        now_rfc3339,
                        answered_at,
                        request_id,
                        session_id,
                        now_ms,
                    ],
                )?;
                if updated == 1 {
                    let rec =
                        select_request_by_id(tx, request_id, session_id)?.ok_or_else(|| {
                            DbError::NotFound {
                                code: "not_found",
                                message: "updated secret request not found".to_string(),
                            }
                        })?;
                    let payload = secret_request_event_payload(
                        &rec.session_id,
                        &rec.request_id,
                        &rec.status,
                        &rec.updated_at,
                    );
                    append_event_on_conn(
                        tx,
                        Some(&rec.session_id),
                        SECRET_REQUEST_EVENT_UPDATED,
                        &payload,
                    )?;
                    return Ok(SecretRequestTransitionOutcome::Updated(rec));
                }
                let Some(existing) = select_request_by_id(tx, request_id, session_id)? else {
                    return Ok(SecretRequestTransitionOutcome::NotFound);
                };
                if existing.status == SECRET_REQUEST_STATUS_PENDING
                    && existing.expires_at_ms <= now_ms
                {
                    let expired_updated = tx.execute(
                        "UPDATE session_secret_requests \
                         SET status = 'timed_out', close_reason = 'expired', updated_at = ?1 \
                         WHERE request_id = ?2 AND session_id = ?3 AND status = 'pending'",
                        params![now_rfc3339, request_id, session_id],
                    )?;
                    if expired_updated == 1 {
                        let rec =
                            select_request_by_id(tx, request_id, session_id)?.unwrap_or(existing);
                        let payload = secret_request_event_payload(
                            &rec.session_id,
                            &rec.request_id,
                            &rec.status,
                            &rec.updated_at,
                        );
                        append_event_on_conn(
                            tx,
                            Some(&rec.session_id),
                            SECRET_REQUEST_EVENT_UPDATED,
                            &payload,
                        )?;
                        return Ok(SecretRequestTransitionOutcome::Expired(rec));
                    }
                    let refreshed =
                        select_request_by_id(tx, request_id, session_id)?.unwrap_or(existing);
                    return Ok(classify_non_pending(refreshed));
                }
                Ok(classify_non_pending(existing))
            })
        })
    }

    pub fn cancel_pending_secret_requests_for_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let ids: Vec<String> = {
                    let mut stmt = tx.prepare(
                        "SELECT request_id FROM session_secret_requests \
                         WHERE session_id = ?1 AND turn_id = ?2 AND status = 'pending'",
                    )?;
                    let rows = stmt.query_map(params![session_id, turn_id], |r| r.get(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                tx.execute(
                    "UPDATE session_secret_requests \
                     SET status = 'cancelled', close_reason = ?1, updated_at = ?2 \
                     WHERE session_id = ?3 AND turn_id = ?4 AND status = 'pending'",
                    params![reason, now_rfc3339, session_id, turn_id],
                )?;
                for req_id in &ids {
                    let payload = secret_request_event_payload(
                        session_id,
                        req_id,
                        SECRET_REQUEST_STATUS_CANCELLED,
                        now_rfc3339,
                    );
                    append_event_on_conn(
                        tx,
                        Some(session_id),
                        SECRET_REQUEST_EVENT_UPDATED,
                        &payload,
                    )?;
                }
                Ok(ids)
            })
        })
    }

    pub fn cancel_all_pending_secret_requests_on_boot(
        &self,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<usize, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let rows: Vec<(String, String)> = {
                    let mut stmt = tx.prepare(
                        "SELECT session_id, request_id FROM session_secret_requests WHERE status = 'pending'",
                    )?;
                    let iter = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    iter.collect::<Result<Vec<_>, _>>()?
                };
                if rows.is_empty() {
                    return Ok(0);
                }
                tx.execute(
                    "UPDATE session_secret_requests \
                     SET status = 'cancelled', close_reason = ?1, updated_at = ?2 \
                     WHERE status = 'pending'",
                    params![reason, now_rfc3339],
                )?;
                for (sid, rid) in &rows {
                    let payload = secret_request_event_payload(
                        sid,
                        rid,
                        SECRET_REQUEST_STATUS_CANCELLED,
                        now_rfc3339,
                    );
                    append_event_on_conn(tx, Some(sid), SECRET_REQUEST_EVENT_UPDATED, &payload)?;
                }
                Ok(rows.len())
            })
        })
    }

    pub fn expire_pending_secret_requests(
        &self,
        now_ms: i64,
        now_rfc3339: &str,
    ) -> Result<Vec<(String, String)>, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let rows: Vec<(String, String)> = {
                    let mut stmt = tx.prepare(
                        "SELECT session_id, request_id FROM session_secret_requests \
                         WHERE status = 'pending' AND expires_at_ms <= ?1",
                    )?;
                    let iter = stmt.query_map(params![now_ms], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    iter.collect::<Result<Vec<_>, _>>()?
                };
                if rows.is_empty() {
                    return Ok(Vec::new());
                }
                tx.execute(
                    "UPDATE session_secret_requests \
                     SET status = 'timed_out', close_reason = 'expired', updated_at = ?1 \
                     WHERE status = 'pending' AND expires_at_ms <= ?2",
                    params![now_rfc3339, now_ms],
                )?;
                for (sid, rid) in &rows {
                    let payload = secret_request_event_payload(
                        sid,
                        rid,
                        SECRET_REQUEST_STATUS_TIMED_OUT,
                        now_rfc3339,
                    );
                    append_event_on_conn(tx, Some(sid), SECRET_REQUEST_EVENT_UPDATED, &payload)?;
                }
                Ok(rows)
            })
        })
    }

    pub fn record_secret_refs(&self, refs: &[SecretRefRecord]) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for item in refs {
                    tx.execute(
                        "INSERT INTO session_secret_refs (\
                            handle, request_id, session_id, project_id, field_name, \
                            vault_key, delivery, file_path, expires_at_ms, consumed_at, created_at\
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10)",
                        params![
                            item.handle,
                            item.request_id,
                            item.session_id,
                            item.project_id,
                            item.field_name,
                            item.vault_key,
                            item.delivery,
                            item.file_path,
                            item.expires_at_ms,
                            item.created_at,
                        ],
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn consume_secret_ref_cas(
        &self,
        handle: &str,
        session_id: &str,
        project_id: Option<&str>,
        now_ms: i64,
        now_rfc3339: &str,
    ) -> Result<Option<SecretRefRecord>, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = match project_id {
                    Some(pid) => tx.execute(
                        "UPDATE session_secret_refs SET consumed_at = ?1 \
                         WHERE handle = ?2 AND session_id = ?3 AND project_id = ?4 \
                           AND consumed_at IS NULL AND expires_at_ms > ?5",
                        params![now_rfc3339, handle, session_id, pid, now_ms],
                    )?,
                    None => tx.execute(
                        "UPDATE session_secret_refs SET consumed_at = ?1 \
                         WHERE handle = ?2 AND session_id = ?3 AND project_id IS NULL \
                           AND consumed_at IS NULL AND expires_at_ms > ?4",
                        params![now_rfc3339, handle, session_id, now_ms],
                    )?,
                };
                if updated != 1 {
                    return Ok(None);
                }
                tx.query_row(
                    "SELECT handle, request_id, session_id, project_id, field_name, vault_key, \
                            delivery, file_path, expires_at_ms, consumed_at, created_at \
                     FROM session_secret_refs WHERE handle = ?1 LIMIT 1",
                    params![handle],
                    row_to_secret_ref,
                )
                .optional()
                .map_err(Into::into)
            })
        })
    }

    pub fn list_expired_or_session_secret_ref_files(
        &self,
        session_id: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<(String, String)>, DbError> {
        self.with_conn(|conn| match session_id {
            Some(sid) => {
                let mut stmt = conn.prepare(
                    "SELECT handle, file_path FROM session_secret_refs \
                         WHERE session_id = ?1 AND file_path IS NOT NULL",
                )?;
                let rows = stmt.query_map(params![sid], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT handle, file_path FROM session_secret_refs \
                         WHERE file_path IS NOT NULL AND expires_at_ms <= ?1",
                )?;
                let rows = stmt.query_map(params![now_ms], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
            }
        })
    }

    pub fn clear_secret_ref_files(&self, handles: &[String]) -> Result<(), DbError> {
        if handles.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for handle in handles {
                    tx.execute(
                        "UPDATE session_secret_refs SET file_path = NULL WHERE handle = ?1",
                        params![handle],
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn set_secret_ref_file_path(&self, handle: &str, file_path: &str) -> Result<(), DbError> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE session_secret_refs SET file_path = ?1 WHERE handle = ?2",
                params![file_path, handle],
            )?;
            Ok(())
        })
    }

    pub fn save_secret_request_with_refs_cas(
        &self,
        input: &TransitionSecretRequestInput<'_>,
        refs: &[SecretRefRecord],
    ) -> Result<SecretRequestTransitionOutcome, DbError> {
        let session_id = input.session_id;
        let request_id = input.request_id;
        let close_reason = input.close_reason;
        let now_ms = input.now_ms;
        let now_rfc3339 = input.now_rfc3339;
        let answered_at = input.set_answered_at.then_some(now_rfc3339);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE session_secret_requests \
                     SET status = 'saved', close_reason = ?1, updated_at = ?2, answered_at = ?3 \
                     WHERE request_id = ?4 AND session_id = ?5 \
                       AND status = 'pending' AND expires_at_ms > ?6",
                    params![
                        close_reason,
                        now_rfc3339,
                        answered_at,
                        request_id,
                        session_id,
                        now_ms,
                    ],
                )?;
                if updated == 1 {
                    for item in refs {
                        tx.execute(
                            "INSERT INTO session_secret_refs (\
                                handle, request_id, session_id, project_id, field_name, \
                                vault_key, delivery, file_path, expires_at_ms, consumed_at, created_at\
                            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                            params![
                                item.handle,
                                item.request_id,
                                item.session_id,
                                item.project_id,
                                item.field_name,
                                item.vault_key,
                                item.delivery,
                                item.file_path,
                                item.expires_at_ms,
                                item.consumed_at,
                                item.created_at,
                            ],
                        )?;
                    }
                    let rec = select_request_by_id(tx, request_id, session_id)?.ok_or_else(
                        || DbError::NotFound {
                            code: "not_found",
                            message: "updated secret request not found".to_string(),
                        },
                    )?;
                    let payload = secret_request_event_payload(
                        &rec.session_id,
                        &rec.request_id,
                        &rec.status,
                        &rec.updated_at,
                    );
                    append_event_on_conn(
                        tx,
                        Some(&rec.session_id),
                        SECRET_REQUEST_EVENT_UPDATED,
                        &payload,
                    )?;
                    return Ok(SecretRequestTransitionOutcome::Updated(rec));
                }
                let Some(existing) = select_request_by_id(tx, request_id, session_id)? else {
                    return Ok(SecretRequestTransitionOutcome::NotFound);
                };
                if existing.status == SECRET_REQUEST_STATUS_PENDING
                    && existing.expires_at_ms <= now_ms
                {
                    let expired_updated = tx.execute(
                        "UPDATE session_secret_requests \
                         SET status = 'timed_out', close_reason = 'expired', updated_at = ?1 \
                         WHERE request_id = ?2 AND session_id = ?3 AND status = 'pending'",
                        params![now_rfc3339, request_id, session_id],
                    )?;
                    if expired_updated == 1 {
                        let rec = select_request_by_id(tx, request_id, session_id)?
                            .unwrap_or(existing);
                        let payload = secret_request_event_payload(
                            &rec.session_id,
                            &rec.request_id,
                            &rec.status,
                            &rec.updated_at,
                        );
                        append_event_on_conn(
                            tx,
                            Some(&rec.session_id),
                            SECRET_REQUEST_EVENT_UPDATED,
                            &payload,
                        )?;
                        return Ok(SecretRequestTransitionOutcome::Expired(rec));
                    }
                    let refreshed = select_request_by_id(tx, request_id, session_id)?
                        .unwrap_or(existing);
                    return Ok(classify_non_pending(refreshed));
                }
                Ok(classify_non_pending(existing))
            })
        })
    }

    pub fn list_secret_refs_for_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Vec<SecretRefRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT handle, request_id, session_id, project_id, field_name, vault_key, \
                        delivery, file_path, expires_at_ms, consumed_at, created_at \
                 FROM session_secret_refs \
                 WHERE session_id = ?1 AND request_id = ?2 \
                 ORDER BY created_at ASC, field_name ASC",
            )?;
            let rows = stmt.query_map(params![session_id, request_id], row_to_secret_ref)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn cancel_pending_secret_requests_for_session(
        &self,
        session_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let ids: Vec<String> = {
                    let mut stmt = tx.prepare(
                        "SELECT request_id FROM session_secret_requests \
                         WHERE session_id = ?1 AND status = 'pending'",
                    )?;
                    let rows = stmt.query_map(params![session_id], |r| r.get(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                tx.execute(
                    "UPDATE session_secret_requests \
                     SET status = 'cancelled', close_reason = ?1, updated_at = ?2 \
                     WHERE session_id = ?3 AND status = 'pending'",
                    params![reason, now_rfc3339, session_id],
                )?;
                for req_id in &ids {
                    let payload = secret_request_event_payload(
                        session_id,
                        req_id,
                        SECRET_REQUEST_STATUS_CANCELLED,
                        now_rfc3339,
                    );
                    append_event_on_conn(
                        tx,
                        Some(session_id),
                        SECRET_REQUEST_EVENT_UPDATED,
                        &payload,
                    )?;
                }
                Ok(ids)
            })
        })
    }

    pub fn list_session_secret_ref_vault_keys(
        &self,
        session_id: &str,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT vault_key FROM session_secret_refs \
                 WHERE session_id = ?1 AND consumed_at IS NULL",
            )?;
            let rows = stmt.query_map(params![session_id], |r| r.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn list_expired_secret_ref_vault_keys(&self, now_ms: i64) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT vault_key FROM session_secret_refs \
                 WHERE consumed_at IS NULL AND expires_at_ms <= ?1",
            )?;
            let rows = stmt.query_map(params![now_ms], |r| r.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }
}

fn classify_non_pending(existing: SecretRequestRecord) -> SecretRequestTransitionOutcome {
    match existing.status.as_str() {
        SECRET_REQUEST_STATUS_CANCELLED => SecretRequestTransitionOutcome::AgentStopped(existing),
        SECRET_REQUEST_STATUS_TIMED_OUT => SecretRequestTransitionOutcome::Expired(existing),
        _ => SecretRequestTransitionOutcome::AlreadyAnswered(existing),
    }
}
