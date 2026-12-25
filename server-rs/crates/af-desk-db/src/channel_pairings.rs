use std::collections::HashSet;
use std::hint::black_box;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, new_uuid, with_write_tx};

pub const CHANNEL_PROVIDERS: [&str; 6] = [
    "telegram", "slack", "discord", "whatsapp", "matrix", "webhook",
];
pub const CHANNEL_ALLOWED_SCOPES: [&str; 4] =
    ["board:read", "request:start", "action:approve", "run:abort"];
pub const DEFAULT_PENDING_PAIRING_TTL_MS: i64 = 5 * 60_000;
pub const MIN_PENDING_PAIRING_TTL_MS: i64 = 1_000;
pub const MAX_PENDING_PAIRING_TTL_MS: i64 = 15 * 60_000;
pub const DEFAULT_PAIRING_TOKEN_TTL_MS: i64 = 30 * 24 * 60 * 60_000;
pub const MIN_PAIRING_TOKEN_TTL_MS: i64 = 60_000;
pub const MAX_PAIRING_TOKEN_TTL_MS: i64 = 90 * 24 * 60 * 60_000;
pub const MAX_CONFIRM_ATTEMPTS: i64 = 5;
pub const MAX_PENDING_PAIRINGS: i64 = 64;
pub const MAX_PENDING_PER_PROVIDER: i64 = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingChannelPairingRecord {
    pub id: String,
    pub pairing_id: String,
    pub status: String,
    pub provider: String,
    pub sender_id: String,
    pub display_name: String,
    pub requested_scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_projects: Option<Vec<String>>,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedChannelRecord {
    pub id: String,
    pub provider: String,
    pub sender_id: String,
    pub display_name: String,
    pub provenance: String,
    pub scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_projects: Option<Vec<String>>,
    pub is_owner: bool,
    pub created_at: String,
    pub expires_at: String,
    pub revoked_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPairingsList {
    pub pairings: Vec<PairedChannelRecord>,
    pub pending: Vec<PendingChannelPairingRecord>,
}

#[derive(Debug, Clone)]
pub struct CreateChannelPairingRequestInput {
    pub provider: String,
    pub sender_id: String,
    pub display_name: String,
    pub requested_scopes: Vec<String>,
    pub allowed_projects: Option<Vec<String>>,
    pub confirmation_code_hash: String,
    pub ttl_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ConfirmChannelPairingInput {
    pub pairing_id: String,
    pub candidate_code_hash: String,
    pub granted_scopes: Option<Vec<String>>,
    pub granted_projects: Option<Vec<String>>,
    pub is_owner: bool,
    pub token_hash: String,
    pub ttl_ms: Option<i64>,
}

fn bad_input(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

fn conflict(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::Conflict {
        code,
        message: msg.into(),
    }
}

fn forbidden(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::Forbidden {
        code,
        message: msg.into(),
    }
}

pub fn ct_eq_hex_64(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != 64 || bb.len() != 64 {
        return false;
    }
    let mut diff: u8 = 0;
    for idx in 0..64 {
        diff |= black_box(ab[idx]) ^ black_box(bb[idx]);
    }
    black_box(diff) == 0
}

fn validate_provider(raw: &str) -> Result<String, DbError> {
    let t = raw.trim();
    CHANNEL_PROVIDERS
        .contains(&t)
        .then(|| t.to_string())
        .ok_or_else(|| bad_input("invalid_provider", format!("Unsupported provider: {t}")))
}

fn validate_sender_id(raw: &str) -> Result<String, DbError> {
    let t = raw.trim();
    let ok = !t.is_empty()
        && t.len() <= 160
        && t.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'@' | b'+' | b'-')
        });
    ok.then(|| t.to_string())
        .ok_or_else(|| bad_input("invalid_sender_id", "Invalid channel senderId"))
}

fn validate_display_name(raw: &str) -> Result<String, DbError> {
    let t = raw.trim();
    let n = t.chars().count();
    (n > 0 && n <= 128 && !t.chars().any(char::is_control))
        .then(|| t.to_string())
        .ok_or_else(|| bad_input("invalid_display_name", "Invalid displayName"))
}

fn validate_scopes(raw: &[String]) -> Result<Vec<String>, DbError> {
    if raw.is_empty() {
        return Err(bad_input(
            "empty_channel_scopes",
            "At least one scope required",
        ));
    }
    let (mut out, mut seen) = (Vec::with_capacity(raw.len()), HashSet::new());
    for item in raw {
        let s = item.trim();
        if !CHANNEL_ALLOWED_SCOPES.contains(&s) {
            return Err(forbidden(
                "channel_scope_forbidden",
                format!("Forbidden scope: {s}"),
            ));
        }
        if seen.insert(s.to_string()) {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

fn validate_allowed_projects(raw: Option<&[String]>) -> Result<Option<Vec<String>>, DbError> {
    let Some(items) = raw else {
        return Ok(None);
    };
    if items.is_empty() {
        return Err(bad_input(
            "empty_allowed_projects",
            "allowedProjects must be non-empty",
        ));
    }
    let (mut out, mut seen) = (Vec::with_capacity(items.len()), HashSet::new());
    for item in items {
        let t = item.trim();
        let ok = !t.is_empty()
            && t.len() <= 128
            && !t.contains("..")
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !ok {
            return Err(bad_input(
                "invalid_project_id",
                format!("Invalid projectId: {t}"),
            ));
        }
        if seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    }
    Ok(Some(out))
}

fn validate_sha256_hex(raw: &str, code: &'static str) -> Result<String, DbError> {
    let ok = raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    ok.then(|| raw.to_string())
        .ok_or_else(|| bad_input(code, "Hash must be 64 lowercase hex characters"))
}

fn format_ts(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn is_expired_iso(iso: &str, now: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(iso)
        .map(|p| now >= p.with_timezone(&Utc))
        .unwrap_or(true)
}

fn map_paired_row(row: &Row<'_>) -> Result<PairedChannelRecord, DbError> {
    let scopes_json: String = row.get(5)?;
    let projects_json: Option<String> = row.get(6)?;
    let is_owner: i64 = row.get(7)?;
    Ok(PairedChannelRecord {
        id: row.get(0)?,
        provider: row.get(1)?,
        sender_id: row.get(2)?,
        display_name: row.get(3)?,
        provenance: row.get(4)?,
        scopes: serde_json::from_str(&scopes_json)?,
        allowed_projects: projects_json
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        is_owner: is_owner != 0,
        created_at: row.get(8)?,
        expires_at: row.get(9)?,
        revoked_at: row.get(10)?,
    })
}

const PAIRED_SELECT: &str = "SELECT id, provider, sender_id, display_name, provenance, scopes_json, allowed_projects_json, is_owner, created_at, expires_at, revoked_at FROM channel_pairings";

impl DeskDb {
    pub fn list_channel_pairings(&self) -> Result<ChannelPairingsList, DbError> {
        let now = Utc::now();
        self.with_conn(|conn| {
            let mut ps = conn.prepare(&format!("{PAIRED_SELECT} ORDER BY created_at ASC, id ASC"))?;
            let (mut pairings, mut pr) = (Vec::new(), ps.query([])?);
            while let Some(row) = pr.next()? {
                pairings.push(map_paired_row(row)?);
            }
            let mut qs = conn.prepare(
                "SELECT pairing_id, provider, sender_id, display_name, requested_scopes_json, allowed_projects_json, created_at, expires_at FROM channel_pairing_requests WHERE consumed_at IS NULL ORDER BY created_at ASC, pairing_id ASC",
            )?;
            let (mut pending, mut qr) = (Vec::new(), qs.query([])?);
            while let Some(row) = qr.next()? {
                let expires_at: String = row.get(7)?;
                if is_expired_iso(&expires_at, now) {
                    continue;
                }
                let pairing_id: String = row.get(0)?;
                let scopes_json: String = row.get(4)?;
                let projects_json: Option<String> = row.get(5)?;
                pending.push(PendingChannelPairingRecord {
                    id: pairing_id.clone(),
                    pairing_id,
                    status: "pending".to_string(),
                    provider: row.get(1)?,
                    sender_id: row.get(2)?,
                    display_name: row.get(3)?,
                    requested_scopes: serde_json::from_str(&scopes_json)?,
                    allowed_projects: projects_json.map(|s| serde_json::from_str(&s)).transpose()?,
                    created_at: row.get(6)?,
                    expires_at,
                });
            }
            Ok(ChannelPairingsList { pairings, pending })
        })
    }

    pub fn create_channel_pairing_request(
        &self,
        input: &CreateChannelPairingRequestInput,
    ) -> Result<PendingChannelPairingRecord, DbError> {
        let provider = validate_provider(&input.provider)?;
        let sender_id = validate_sender_id(&input.sender_id)?;
        let display_name = validate_display_name(&input.display_name)?;
        let requested_scopes = validate_scopes(&input.requested_scopes)?;
        let allowed_projects = validate_allowed_projects(input.allowed_projects.as_deref())?;
        let code_hash = validate_sha256_hex(
            &input.confirmation_code_hash,
            "invalid_confirmation_code_hash",
        )?;
        let ttl_ms = match input.ttl_ms {
            None => DEFAULT_PENDING_PAIRING_TTL_MS,
            Some(v) if (MIN_PENDING_PAIRING_TTL_MS..=MAX_PENDING_PAIRING_TTL_MS).contains(&v) => v,
            Some(_) => {
                return Err(bad_input(
                    "invalid_ttl",
                    "Pending pairing TTL out of bounds",
                ));
            }
        };
        let now = Utc::now();
        let (created_at, expires_at) = (
            format_ts(now),
            format_ts(now + Duration::milliseconds(ttl_ms)),
        );
        let pairing_id = format!("pair_{}", new_uuid());
        let scopes_json = serde_json::to_string(&requested_scopes)?;
        let projects_json = allowed_projects
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare("SELECT pairing_id, provider, sender_id, expires_at FROM channel_pairing_requests WHERE consumed_at IS NULL")?;
                let rows: Vec<(String, String, String, String)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let (mut total, mut per_provider) = (0_i64, 0_i64);
                for (eid, ep, es, eexp) in rows {
                    if is_expired_iso(&eexp, now) {
                        tx.execute("DELETE FROM channel_pairing_requests WHERE pairing_id = ?1 AND consumed_at IS NULL", [eid])?;
                        continue;
                    }
                    if ep == provider && es == sender_id {
                        return Err(conflict("pairing_already_pending", "Sender already has a pending request"));
                    }
                    if ep == provider {
                        per_provider += 1;
                    }
                    total += 1;
                }
                if per_provider >= MAX_PENDING_PER_PROVIDER {
                    return Err(conflict("pairing_provider_queue_full", "Provider pairing queue full"));
                }
                if total >= MAX_PENDING_PAIRINGS {
                    return Err(conflict("pairing_queue_full", "Pending pairing queue full"));
                }
                tx.execute(
                    "INSERT INTO channel_pairing_requests (pairing_id, provider, sender_id, display_name, requested_scopes_json, allowed_projects_json, confirmation_code_hash, failed_attempts, created_at, expires_at, consumed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, NULL)",
                    params![pairing_id, provider, sender_id, display_name, scopes_json, projects_json, code_hash, created_at, expires_at],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "channel_pairing.requested",
                    &json!({
                        "id": pairing_id,
                        "provider": provider,
                        "status": "pending",
                    }),
                )?;
                Ok(PendingChannelPairingRecord {
                    id: pairing_id.clone(),
                    pairing_id,
                    status: "pending".to_string(),
                    provider,
                    sender_id,
                    display_name,
                    requested_scopes,
                    allowed_projects,
                    created_at,
                    expires_at,
                })
            })
        })
    }

    pub fn confirm_channel_pairing(
        &self,
        input: &ConfirmChannelPairingInput,
    ) -> Result<PairedChannelRecord, DbError> {
        let pairing_id = input.pairing_id.trim();
        if pairing_id.is_empty() || pairing_id.len() > 160 {
            return Err(bad_input(
                "invalid_pairing_id",
                "pairingId must be non-empty",
            ));
        }
        let candidate_hash =
            validate_sha256_hex(&input.candidate_code_hash, "invalid_confirmation_code_hash")?;
        let token_hash = validate_sha256_hex(&input.token_hash, "invalid_token_hash")?;
        let ttl_ms = match input.ttl_ms {
            None => DEFAULT_PAIRING_TOKEN_TTL_MS,
            Some(v) if (MIN_PAIRING_TOKEN_TTL_MS..=MAX_PAIRING_TOKEN_TTL_MS).contains(&v) => v,
            Some(_) => return Err(bad_input("invalid_ttl", "Pairing token TTL out of bounds")),
        };
        let now = Utc::now();
        let (now_iso, token_expires_at) = (
            format_ts(now),
            format_ts(now + Duration::milliseconds(ttl_ms)),
        );

        self.with_conn(|conn| {
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            let row_res = conn
                .query_row(
                    "SELECT provider, sender_id, display_name, requested_scopes_json, allowed_projects_json, confirmation_code_hash, failed_attempts, expires_at, consumed_at FROM channel_pairing_requests WHERE pairing_id = ?1",
                    [pairing_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, i64>(6)?, r.get::<_, String>(7)?, r.get::<_, Option<String>>(8)?)),
                )
                .optional();
            let Some((provider, sender_id, display_name, req_scopes_json, req_projects_json, stored_hash, failed_attempts, expires_at, consumed_at)) = (match row_res {
                Ok(v) => v,
                Err(err) => {
                    let _ = conn.execute_batch("ROLLBACK;");
                    return Err(err.into());
                }
            }) else {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(DbError::NotFound { code: "pairing_not_found", message: "Pending pairing not found".to_string() });
            };

            if consumed_at.is_some() {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(if failed_attempts >= MAX_CONFIRM_ATTEMPTS {
                    conflict("pairing_locked", "Too many failed pairing confirmation attempts")
                } else {
                    conflict("pairing_already_confirmed", "Channel pairing already confirmed")
                });
            }
            if is_expired_iso(&expires_at, now) {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(conflict("pairing_expired", "Pending pairing request has expired"));
            }
            if !ct_eq_hex_64(&stored_hash, &candidate_hash) {
                let next = failed_attempts.saturating_add(1);
                let upd = if next >= MAX_CONFIRM_ATTEMPTS {
                    conn.execute("UPDATE channel_pairing_requests SET failed_attempts = ?1, consumed_at = ?2 WHERE pairing_id = ?3", params![next, now_iso, pairing_id])
                } else {
                    conn.execute("UPDATE channel_pairing_requests SET failed_attempts = ?1 WHERE pairing_id = ?2", params![next, pairing_id])
                };
                if let Err(err) = upd {
                    let _ = conn.execute_batch("ROLLBACK;");
                    return Err(err.into());
                }
                conn.execute_batch("COMMIT;")?;
                return Err(if next >= MAX_CONFIRM_ATTEMPTS {
                    conflict("pairing_locked", "Too many failed pairing confirmation attempts")
                } else {
                    bad_input("invalid_confirmation_code", "Confirmation code does not match")
                });
            }

            let finalize = (|| -> Result<PairedChannelRecord, DbError> {
                let req_scopes: Vec<String> = serde_json::from_str(&req_scopes_json)?;
                let req_projects: Option<Vec<String>> = req_projects_json.map(|s| serde_json::from_str(&s)).transpose()?;
                let granted_scopes = match input.granted_scopes.as_deref() {
                    Some(raw) => validate_scopes(raw)?,
                    None => req_scopes.clone(),
                };
                if let Some(s) = granted_scopes.iter().find(|s| !req_scopes.contains(s)) {
                    return Err(forbidden("channel_scope_escalation", format!("Scope {s} exceeds requested")));
                }
                let granted_projects = match input.granted_projects.as_deref() {
                    Some(raw) => validate_allowed_projects(Some(raw))?,
                    None => req_projects.clone(),
                };
                if let (Some(rp), Some(gp)) = (&req_projects, &granted_projects)
                    && let Some(p) = gp.iter().find(|p| !rp.contains(p))
                {
                    return Err(forbidden("channel_project_escalation", format!("Project {p} exceeds requested")));
                }
                let updated = conn.execute(
                    "UPDATE channel_pairing_requests SET consumed_at = ?1 WHERE pairing_id = ?2 AND consumed_at IS NULL",
                    params![now_iso, pairing_id],
                )?;
                if updated != 1 {
                    return Err(conflict("pairing_already_confirmed", "Channel pairing already confirmed"));
                }
                let record_id = new_uuid();
                let provenance = format!("channel:{provider}");
                let scopes_json = serde_json::to_string(&granted_scopes)?;
                let projects_json = granted_projects.as_ref().map(serde_json::to_string).transpose()?;
                conn.execute(
                    "INSERT INTO channel_pairings (id, pairing_id, provider, sender_id, display_name, provenance, scopes_json, allowed_projects_json, is_owner, token_hash, created_at, expires_at, revoked_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL)",
                    params![record_id, pairing_id, provider, sender_id, display_name, provenance, scopes_json, projects_json, i64::from(input.is_owner), token_hash, now_iso, token_expires_at],
                )?;
                append_event_on_conn(
                    conn,
                    None,
                    "channel_pairing.confirmed",
                    &json!({
                        "id": record_id,
                        "provider": provider,
                        "status": "confirmed",
                    }),
                )?;
                Ok(PairedChannelRecord {
                    id: record_id,
                    provider,
                    sender_id,
                    display_name,
                    provenance,
                    scopes: granted_scopes,
                    allowed_projects: granted_projects,
                    is_owner: input.is_owner,
                    created_at: now_iso,
                    expires_at: token_expires_at,
                    revoked_at: None,
                })
            })();
            match finalize {
                Ok(record) => {
                    conn.execute_batch("COMMIT;")?;
                    Ok(record)
                }
                Err(err) => {
                    let _ = conn.execute_batch("ROLLBACK;");
                    Err(err)
                }
            }
        })
    }

    pub fn resolve_channel_pairing_lock_id(&self, id: &str) -> Result<String, DbError> {
        let t = id.trim();
        if t.is_empty() {
            return Ok(String::new());
        }
        self.with_conn(|conn| {
            let found: Option<String> = conn
                .query_row(
                    "SELECT id FROM channel_pairings WHERE id = ?1 OR pairing_id = ?1 LIMIT 1",
                    [t],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(found.unwrap_or_else(|| t.to_string()))
        })
    }

    pub fn revoke_channel_pairing(&self, id: &str) -> Result<bool, DbError> {
        let t = id.trim();
        if t.is_empty() {
            return Ok(false);
        }
        let revoked_at = format_ts(Utc::now());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let paired_meta: Option<(Option<String>, String)> = tx
                    .query_row(
                        "SELECT pairing_id, provider FROM channel_pairings WHERE id = ?1 AND revoked_at IS NULL",
                        [t],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let paired_req_id = paired_meta.as_ref().and_then(|(pid, _)| pid.clone());
                let revoked = tx.execute(
                    "UPDATE channel_pairings SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                    params![revoked_at, t],
                )?;
                if revoked > 0 {
                    tx.execute(
                        "UPDATE channel_action_tickets \
                         SET status = 'revoked', revoked_at = ?1 \
                         WHERE status = 'pending' AND (record_id = ?2 OR (?3 IS NOT NULL AND record_id = ?3))",
                        params![revoked_at, t, paired_req_id],
                    )?;
                    if let Some((_, provider)) = paired_meta {
                        append_event_on_conn(
                            tx,
                            None,
                            "channel_pairing.revoked",
                            &json!({
                                "id": t,
                                "provider": provider,
                                "status": "revoked",
                            }),
                        )?;
                    }
                    return Ok(true);
                }
                let pending_provider: Option<String> = tx
                    .query_row(
                        "SELECT provider FROM channel_pairing_requests WHERE pairing_id = ?1 AND consumed_at IS NULL",
                        [t],
                        |r| r.get(0),
                    )
                    .optional()?;
                let cancelled = tx.execute(
                    "DELETE FROM channel_pairing_requests WHERE pairing_id = ?1 AND consumed_at IS NULL",
                    [t],
                )?;
                if cancelled > 0 {
                    tx.execute(
                        "UPDATE channel_action_tickets \
                         SET status = 'revoked', revoked_at = ?1 \
                         WHERE status = 'pending' AND record_id = ?2",
                        params![revoked_at, t],
                    )?;
                    if let Some(provider) = pending_provider {
                        append_event_on_conn(
                            tx,
                            None,
                            "channel_pairing.revoked",
                            &json!({
                                "id": t,
                                "provider": provider,
                                "status": "revoked",
                            }),
                        )?;
                    }
                }
                Ok(cancelled > 0)
            })
        })
    }

    pub fn verify_channel_pairing_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<PairedChannelRecord>, DbError> {
        let Ok(validated) = validate_sha256_hex(token_hash, "invalid_token_hash") else {
            return Ok(None);
        };
        let now = Utc::now();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{PAIRED_SELECT} WHERE token_hash = ?1 AND revoked_at IS NULL"
            ))?;
            let mut rows = stmt.query([validated])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            let record = map_paired_row(row)?;
            Ok((!is_expired_iso(&record.expires_at, now)).then_some(record))
        })
    }
}
