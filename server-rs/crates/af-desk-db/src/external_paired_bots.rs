use std::collections::HashSet;

use af_desk_db_core::{DbError, with_write_tx};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::migrate::DeskDb;

pub const EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID: &str = "external_paired";
pub const EXTERNAL_PAIRED_BOT_STATUS_ACTIVE: &str = "active";
pub const EXTERNAL_PAIRED_BOT_STATUS_REVOKED: &str = "revoked";
pub const EXTERNAL_PAIRED_BOT_TOKEN_ACCESS: &str = "access";
pub const EXTERNAL_PAIRED_BOT_TOKEN_REFRESH: &str = "refresh";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPairedBotRow {
    pub bot_id: String,
    pub display_name: String,
    pub role: String,
    pub avatar: Option<String>,
    pub color: Option<String>,
    pub provider_id: String,
    pub endpoint_url: Option<String>,
    pub allowed_room_ids: Vec<String>,
    pub pairing_epoch: u64,
    pub status: String,
    pub availability: String,
    pub availability_reason: Option<String>,
    pub retry_after_ms: Option<u64>,
    pub revoked_at_ms: Option<u64>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPairedBotCodeRow {
    pub code_hash: String,
    pub code_id: String,
    pub grant_type: String,
    pub target_bot_id: Option<String>,
    pub code_challenge_s256: Option<String>,
    pub allowed_room_ids: Vec<String>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub attempts: u32,
    pub consumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPairedBotTokenRow {
    pub token_hash: String,
    pub token_kind: String,
    pub bot_id: String,
    pub pairing_epoch: u64,
    pub token_family_id: String,
    pub expires_at_ms: u64,
    pub consumed: bool,
    pub revoked: bool,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalPairedBotSnapshot {
    pub version: u64,
    pub bots: Vec<ExternalPairedBotRow>,
    pub codes: Vec<ExternalPairedBotCodeRow>,
    pub tokens: Vec<ExternalPairedBotTokenRow>,
}

fn bad_input(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

fn is_lower_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn to_i64(value: u64, field: &'static str) -> Result<i64, DbError> {
    i64::try_from(value).map_err(|_| bad_input("invalid_integer", format!("{field} out of range")))
}

fn to_opt_i64(value: Option<u64>, field: &'static str) -> Result<Option<i64>, DbError> {
    value.map(|v| to_i64(v, field)).transpose()
}

fn from_i64(value: i64, field: &'static str) -> Result<u64, DbError> {
    u64::try_from(value).map_err(|_| bad_input("invalid_integer", format!("{field} negative")))
}

fn from_opt_i64(value: Option<i64>, field: &'static str) -> Result<Option<u64>, DbError> {
    value.map(|v| from_i64(v, field)).transpose()
}

fn parse_rooms_json(raw: &str) -> Result<Vec<String>, DbError> {
    serde_json::from_str::<Vec<String>>(raw).map_err(|_| {
        bad_input(
            "invalid_room_ids",
            "allowed_room_ids_json must be a string array",
        )
    })
}

fn encode_rooms_json(rooms: &[String]) -> Result<String, DbError> {
    serde_json::to_string(rooms)
        .map_err(|_| bad_input("invalid_room_ids", "failed to encode allowed_room_ids"))
}

fn validate_status(status: &str) -> Result<(), DbError> {
    match status {
        EXTERNAL_PAIRED_BOT_STATUS_ACTIVE | EXTERNAL_PAIRED_BOT_STATUS_REVOKED => Ok(()),
        _ => Err(bad_input(
            "invalid_status",
            "invalid external paired bot status",
        )),
    }
}

fn validate_availability(availability: &str) -> Result<(), DbError> {
    match availability {
        "ready" | "quota_cooldown" | "subscription_suspended" | "auth_expired" | "revoked" => {
            Ok(())
        }
        _ => Err(bad_input(
            "invalid_availability",
            "invalid external paired bot availability",
        )),
    }
}

fn validate_grant_type(grant_type: &str) -> Result<(), DbError> {
    match grant_type {
        "urn:nara:bot-pairing" | "authorization_code" => Ok(()),
        _ => Err(bad_input(
            "invalid_grant_type",
            "invalid external paired bot grant_type",
        )),
    }
}

fn validate_token_kind(token_kind: &str) -> Result<(), DbError> {
    match token_kind {
        EXTERNAL_PAIRED_BOT_TOKEN_ACCESS | EXTERNAL_PAIRED_BOT_TOKEN_REFRESH => Ok(()),
        _ => Err(bad_input(
            "invalid_token_kind",
            "invalid external paired bot token_kind",
        )),
    }
}

fn validate_bot_row(row: &ExternalPairedBotRow) -> Result<(), DbError> {
    if row.bot_id.trim().is_empty()
        || row.display_name.trim().is_empty()
        || row.role.trim().is_empty()
    {
        return Err(bad_input(
            "invalid_bot_row",
            "bot_id, display_name, and role are required",
        ));
    }
    if row.provider_id.trim().is_empty() {
        return Err(bad_input("invalid_provider_id", "provider_id is required"));
    }
    if row.pairing_epoch == 0 {
        return Err(bad_input(
            "invalid_pairing_epoch",
            "pairing_epoch must be greater than zero",
        ));
    }
    validate_status(&row.status)?;
    validate_availability(&row.availability)?;
    Ok(())
}

fn validate_code_row(row: &ExternalPairedBotCodeRow) -> Result<(), DbError> {
    if !is_lower_sha256_hex(&row.code_hash) {
        return Err(bad_input(
            "invalid_code_hash",
            "code_hash must be a lowercase 64-char sha256 hex digest",
        ));
    }
    if row.code_id.trim().is_empty() {
        return Err(bad_input("invalid_code_id", "code_id is required"));
    }
    validate_grant_type(&row.grant_type)?;
    Ok(())
}

fn validate_token_row(row: &ExternalPairedBotTokenRow) -> Result<(), DbError> {
    if !is_lower_sha256_hex(&row.token_hash) {
        return Err(bad_input(
            "invalid_token_hash",
            "token_hash must be a lowercase 64-char sha256 hex digest",
        ));
    }
    validate_token_kind(&row.token_kind)?;
    if row.bot_id.trim().is_empty() || row.token_family_id.trim().is_empty() {
        return Err(bad_input(
            "invalid_token_row",
            "bot_id and token_family_id are required",
        ));
    }
    if row.pairing_epoch == 0 {
        return Err(bad_input(
            "invalid_pairing_epoch",
            "pairing_epoch must be greater than zero",
        ));
    }
    Ok(())
}

fn map_bot_row(row: &Row<'_>) -> Result<ExternalPairedBotRow, DbError> {
    let rooms_raw: String = row.get(7)?;
    let pairing_epoch = from_i64(row.get(8)?, "pairing_epoch")?;
    let retry_after_ms = from_opt_i64(row.get(12)?, "retry_after_ms")?;
    let revoked_at_ms = from_opt_i64(row.get(13)?, "revoked_at_ms")?;
    let created_at_ms = from_i64(row.get(14)?, "created_at_ms")?;
    let updated_at_ms = from_i64(row.get(15)?, "updated_at_ms")?;
    Ok(ExternalPairedBotRow {
        bot_id: row.get(0)?,
        display_name: row.get(1)?,
        role: row.get(2)?,
        avatar: row.get(3)?,
        color: row.get(4)?,
        provider_id: row.get(5)?,
        endpoint_url: row.get(6)?,
        allowed_room_ids: parse_rooms_json(&rooms_raw)?,
        pairing_epoch,
        status: row.get(9)?,
        availability: row.get(10)?,
        availability_reason: row.get(11)?,
        retry_after_ms,
        revoked_at_ms,
        created_at_ms,
        updated_at_ms,
    })
}

fn map_code_row(row: &Row<'_>) -> Result<ExternalPairedBotCodeRow, DbError> {
    let rooms_raw: String = row.get(5)?;
    let issued_at_ms = from_i64(row.get(6)?, "issued_at_ms")?;
    let expires_at_ms = from_i64(row.get(7)?, "expires_at_ms")?;
    let attempts_raw: i64 = row.get(8)?;
    let attempts = u32::try_from(attempts_raw)
        .map_err(|_| bad_input("invalid_integer", "attempts out of range"))?;
    let consumed_raw: i64 = row.get(9)?;
    Ok(ExternalPairedBotCodeRow {
        code_hash: row.get(0)?,
        code_id: row.get(1)?,
        grant_type: row.get(2)?,
        target_bot_id: row.get(3)?,
        code_challenge_s256: row.get(4)?,
        allowed_room_ids: parse_rooms_json(&rooms_raw)?,
        issued_at_ms,
        expires_at_ms,
        attempts,
        consumed: consumed_raw != 0,
    })
}

fn map_token_row(row: &Row<'_>) -> Result<ExternalPairedBotTokenRow, DbError> {
    let pairing_epoch = from_i64(row.get(3)?, "pairing_epoch")?;
    let expires_at_ms = from_i64(row.get(5)?, "expires_at_ms")?;
    let consumed_raw: i64 = row.get(6)?;
    let revoked_raw: i64 = row.get(7)?;
    let created_at_ms = from_i64(row.get(8)?, "created_at_ms")?;
    Ok(ExternalPairedBotTokenRow {
        token_hash: row.get(0)?,
        token_kind: row.get(1)?,
        bot_id: row.get(2)?,
        pairing_epoch,
        token_family_id: row.get(4)?,
        expires_at_ms,
        consumed: consumed_raw != 0,
        revoked: revoked_raw != 0,
        created_at_ms,
    })
}

const SELECT_BOT_COLS: &str = "bot_id, display_name, role, avatar, color, provider_id, endpoint_url, allowed_room_ids_json, pairing_epoch, status, availability, availability_reason, retry_after_ms, revoked_at_ms, created_at_ms, updated_at_ms";
const SELECT_CODE_COLS: &str = "code_hash, code_id, grant_type, target_bot_id, code_challenge_s256, allowed_room_ids_json, issued_at_ms, expires_at_ms, attempts, consumed";
const SELECT_TOKEN_COLS: &str = "token_hash, token_kind, bot_id, pairing_epoch, token_family_id, expires_at_ms, consumed, revoked, created_at_ms";

impl DeskDb {
    pub fn list_external_paired_bots(&self) -> Result<Vec<ExternalPairedBotRow>, DbError> {
        self.with_read_conn(|conn| {
            let sql = format!(
                "SELECT {SELECT_BOT_COLS} FROM external_paired_bots ORDER BY created_at_ms ASC, bot_id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                out.push(map_bot_row(row)?);
            }
            Ok(out)
        })
    }

    pub fn get_external_paired_bot(
        &self,
        bot_id: &str,
    ) -> Result<Option<ExternalPairedBotRow>, DbError> {
        self.with_read_conn(|conn| {
            let sql = format!(
                "SELECT {SELECT_BOT_COLS} FROM external_paired_bots WHERE bot_id = ?1 LIMIT 1"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query(params![bot_id])?;
            match rows.next()? {
                Some(row) => Ok(Some(map_bot_row(row)?)),
                None => Ok(None),
            }
        })
    }

    pub fn load_external_paired_bot_snapshot(&self) -> Result<ExternalPairedBotSnapshot, DbError> {
        self.load_external_paired_bot_snapshot_inner(None)
    }

    pub fn load_external_paired_bot_snapshot_at(
        &self,
        now_ms: u64,
    ) -> Result<ExternalPairedBotSnapshot, DbError> {
        self.load_external_paired_bot_snapshot_inner(Some(now_ms))
    }

    fn load_external_paired_bot_snapshot_inner(
        &self,
        now_ms: Option<u64>,
    ) -> Result<ExternalPairedBotSnapshot, DbError> {
        let now_i64 = to_opt_i64(now_ms, "now_ms")?;
        self.with_read_conn(|conn| {
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
            let version_raw: i64 = tx
                .query_row(
                    "SELECT version FROM external_paired_bot_state_meta WHERE singleton = 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| {
                    bad_input(
                        "missing_state_meta",
                        "external_paired_bot_state_meta row missing",
                    )
                })?;
            let version = from_i64(version_raw, "version")?;

            let bot_sql = format!(
                "SELECT {SELECT_BOT_COLS} FROM external_paired_bots ORDER BY created_at_ms ASC, bot_id ASC"
            );
            let mut bot_stmt = tx.prepare(&bot_sql)?;
            let mut bot_rows = bot_stmt.query([])?;
            let mut bots = Vec::new();
            while let Some(row) = bot_rows.next()? {
                bots.push(map_bot_row(row)?);
            }
            drop(bot_rows);
            drop(bot_stmt);

            let mut codes = Vec::new();
            if let Some(ts) = now_i64 {
                let code_sql = format!(
                    "SELECT {SELECT_CODE_COLS} FROM external_paired_bot_codes WHERE expires_at_ms > ?1 ORDER BY issued_at_ms ASC, code_id ASC"
                );
                let mut code_stmt = tx.prepare(&code_sql)?;
                let mut code_rows = code_stmt.query(params![ts])?;
                while let Some(row) = code_rows.next()? {
                    codes.push(map_code_row(row)?);
                }
            } else {
                let code_sql = format!(
                    "SELECT {SELECT_CODE_COLS} FROM external_paired_bot_codes ORDER BY issued_at_ms ASC, code_id ASC"
                );
                let mut code_stmt = tx.prepare(&code_sql)?;
                let mut code_rows = code_stmt.query([])?;
                while let Some(row) = code_rows.next()? {
                    codes.push(map_code_row(row)?);
                }
            }

            let mut tokens = Vec::new();
            if let Some(ts) = now_i64 {
                let token_sql = format!(
                    "SELECT {SELECT_TOKEN_COLS} FROM external_paired_bot_tokens WHERE expires_at_ms > ?1 ORDER BY created_at_ms ASC, token_hash ASC"
                );
                let mut token_stmt = tx.prepare(&token_sql)?;
                let mut token_rows = token_stmt.query(params![ts])?;
                while let Some(row) = token_rows.next()? {
                    tokens.push(map_token_row(row)?);
                }
            } else {
                let token_sql = format!(
                    "SELECT {SELECT_TOKEN_COLS} FROM external_paired_bot_tokens ORDER BY created_at_ms ASC, token_hash ASC"
                );
                let mut token_stmt = tx.prepare(&token_sql)?;
                let mut token_rows = token_stmt.query([])?;
                while let Some(row) = token_rows.next()? {
                    tokens.push(map_token_row(row)?);
                }
            }

            tx.commit()?;
            Ok(ExternalPairedBotSnapshot {
                version,
                bots,
                codes,
                tokens,
            })
        })
    }

    pub fn persist_external_paired_bot_snapshot(
        &self,
        snapshot: &ExternalPairedBotSnapshot,
        expected_version: u64,
    ) -> Result<(), DbError> {
        let expected_i64 = to_i64(expected_version, "expected_version")?;
        for bot in &snapshot.bots {
            validate_bot_row(bot)?;
        }
        for code in &snapshot.codes {
            validate_code_row(code)?;
        }
        for token in &snapshot.tokens {
            validate_token_row(token)?;
        }
        let kept_code_hashes: HashSet<&str> = snapshot
            .codes
            .iter()
            .map(|c| c.code_hash.as_str())
            .collect();
        let kept_token_hashes: HashSet<&str> = snapshot
            .tokens
            .iter()
            .map(|t| t.token_hash.as_str())
            .collect();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bumped = tx.execute(
                    "UPDATE external_paired_bot_state_meta
                     SET version = version + 1
                     WHERE singleton = 1 AND version = ?1",
                    params![expected_i64],
                )?;
                if bumped != 1 {
                    return Err(DbError::Conflict {
                        code: "external_paired_bot_snapshot_stale",
                        message: "external paired bot snapshot is stale".to_owned(),
                    });
                }

                for bot in &snapshot.bots {
                    let rooms_json = encode_rooms_json(&bot.allowed_room_ids)?;
                    tx.execute(
                        "INSERT INTO external_paired_bots (
                            bot_id, display_name, role, avatar, color, provider_id, endpoint_url,
                            allowed_room_ids_json, pairing_epoch, status, availability,
                            availability_reason, retry_after_ms, revoked_at_ms, created_at_ms, updated_at_ms
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                        ON CONFLICT(bot_id) DO UPDATE SET
                            display_name = excluded.display_name,
                            role = excluded.role,
                            avatar = excluded.avatar,
                            color = excluded.color,
                            provider_id = excluded.provider_id,
                            endpoint_url = excluded.endpoint_url,
                            allowed_room_ids_json = excluded.allowed_room_ids_json,
                            pairing_epoch = excluded.pairing_epoch,
                            status = excluded.status,
                            availability = excluded.availability,
                            availability_reason = excluded.availability_reason,
                            retry_after_ms = excluded.retry_after_ms,
                            revoked_at_ms = excluded.revoked_at_ms,
                            updated_at_ms = MAX(external_paired_bots.updated_at_ms, excluded.updated_at_ms)
                        WHERE excluded.pairing_epoch > external_paired_bots.pairing_epoch
                           OR (excluded.pairing_epoch = external_paired_bots.pairing_epoch
                               AND (external_paired_bots.status != 'revoked'
                                    OR excluded.status = 'revoked'))",
                        params![
                            bot.bot_id,
                            bot.display_name,
                            bot.role,
                            bot.avatar,
                            bot.color,
                            bot.provider_id,
                            bot.endpoint_url,
                            rooms_json,
                            to_i64(bot.pairing_epoch, "pairing_epoch")?,
                            bot.status,
                            bot.availability,
                            bot.availability_reason,
                            to_opt_i64(bot.retry_after_ms, "retry_after_ms")?,
                            to_opt_i64(bot.revoked_at_ms, "revoked_at_ms")?,
                            to_i64(bot.created_at_ms, "created_at_ms")?,
                            to_i64(bot.updated_at_ms, "updated_at_ms")?,
                        ],
                    )?;
                }

                let existing_code_hashes: Vec<String> = {
                    let mut stmt = tx.prepare("SELECT code_hash FROM external_paired_bot_codes")?;
                    let mut rows = stmt.query([])?;
                    let mut hashes = Vec::new();
                    while let Some(row) = rows.next()? {
                        hashes.push(row.get(0)?);
                    }
                    hashes
                };
                for hash in existing_code_hashes {
                    if !kept_code_hashes.contains(hash.as_str()) {
                        tx.execute(
                            "DELETE FROM external_paired_bot_codes WHERE code_hash = ?1",
                            params![hash],
                        )?;
                    }
                }

                for code in &snapshot.codes {
                    let rooms_json = encode_rooms_json(&code.allowed_room_ids)?;
                    tx.execute(
                        "INSERT INTO external_paired_bot_codes (
                            code_hash, code_id, grant_type, target_bot_id, code_challenge_s256,
                            allowed_room_ids_json, issued_at_ms, expires_at_ms, attempts, consumed
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                        ON CONFLICT(code_hash) DO UPDATE SET
                            attempts = MAX(external_paired_bot_codes.attempts, excluded.attempts),
                            consumed = MAX(external_paired_bot_codes.consumed, excluded.consumed)",
                        params![
                            code.code_hash,
                            code.code_id,
                            code.grant_type,
                            code.target_bot_id,
                            code.code_challenge_s256,
                            rooms_json,
                            to_i64(code.issued_at_ms, "issued_at_ms")?,
                            to_i64(code.expires_at_ms, "expires_at_ms")?,
                            i64::from(code.attempts),
                            i64::from(u8::from(code.consumed)),
                        ],
                    )?;
                }

                let existing_token_hashes: Vec<String> = {
                    let mut stmt = tx.prepare("SELECT token_hash FROM external_paired_bot_tokens")?;
                    let mut rows = stmt.query([])?;
                    let mut hashes = Vec::new();
                    while let Some(row) = rows.next()? {
                        hashes.push(row.get(0)?);
                    }
                    hashes
                };
                for hash in existing_token_hashes {
                    if !kept_token_hashes.contains(hash.as_str()) {
                        tx.execute(
                            "DELETE FROM external_paired_bot_tokens WHERE token_hash = ?1",
                            params![hash],
                        )?;
                    }
                }

                for token in &snapshot.tokens {
                    tx.execute(
                        "INSERT INTO external_paired_bot_tokens (
                            token_hash, token_kind, bot_id, pairing_epoch, token_family_id,
                            expires_at_ms, consumed, revoked, created_at_ms
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                        ON CONFLICT(token_hash) DO UPDATE SET
                            consumed = MAX(external_paired_bot_tokens.consumed, excluded.consumed),
                            revoked = MAX(external_paired_bot_tokens.revoked, excluded.revoked)",
                        params![
                            token.token_hash,
                            token.token_kind,
                            token.bot_id,
                            to_i64(token.pairing_epoch, "pairing_epoch")?,
                            token.token_family_id,
                            to_i64(token.expires_at_ms, "expires_at_ms")?,
                            i64::from(u8::from(token.consumed)),
                            i64::from(u8::from(token.revoked)),
                            to_i64(token.created_at_ms, "created_at_ms")?,
                        ],
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn revoke_external_paired_bot_row(
        &self,
        bot_id: &str,
        next_epoch: u64,
        revoked_at_ms: u64,
    ) -> Result<bool, DbError> {
        if next_epoch == 0 {
            return Err(bad_input(
                "invalid_pairing_epoch",
                "pairing_epoch must be greater than zero",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM external_paired_bots WHERE bot_id = ?1 LIMIT 1",
                        params![bot_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Ok(false);
                }
                let epoch_i64 = to_i64(next_epoch, "pairing_epoch")?;
                let ts_i64 = to_i64(revoked_at_ms, "revoked_at_ms")?;
                tx.execute(
                    "UPDATE external_paired_bots
                     SET pairing_epoch = ?1,
                         status = ?2,
                         availability = 'revoked',
                         availability_reason = NULL,
                         retry_after_ms = NULL,
                         revoked_at_ms = ?3,
                         updated_at_ms = ?3
                     WHERE bot_id = ?4",
                    params![
                        epoch_i64,
                        EXTERNAL_PAIRED_BOT_STATUS_REVOKED,
                        ts_i64,
                        bot_id
                    ],
                )?;
                tx.execute(
                    "UPDATE external_paired_bot_tokens SET revoked = 1 WHERE bot_id = ?1",
                    params![bot_id],
                )?;
                let bumped = tx.execute(
                    "UPDATE external_paired_bot_state_meta
                     SET version = version + 1
                     WHERE singleton = 1",
                    [],
                )?;
                if bumped != 1 {
                    return Err(bad_input(
                        "missing_state_meta",
                        "external_paired_bot_state_meta row missing",
                    ));
                }
                Ok(true)
            })
        })
    }

    pub fn update_external_paired_bot_availability(
        &self,
        bot_id: &str,
        availability: &str,
        availability_reason: Option<&str>,
        retry_after_ms: Option<u64>,
        updated_at_ms: u64,
    ) -> Result<bool, DbError> {
        validate_availability(availability)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let status = if availability == "revoked" {
                    EXTERNAL_PAIRED_BOT_STATUS_REVOKED
                } else {
                    EXTERNAL_PAIRED_BOT_STATUS_ACTIVE
                };
                let changed = tx.execute(
                    "UPDATE external_paired_bots
                     SET status = ?1,
                         availability = ?2,
                         availability_reason = ?3,
                         retry_after_ms = ?4,
                         revoked_at_ms = CASE WHEN ?2 = 'revoked' THEN ?5 ELSE revoked_at_ms END,
                         pairing_epoch = CASE WHEN ?2 = 'revoked' THEN pairing_epoch + 1 ELSE pairing_epoch END,
                         updated_at_ms = MAX(updated_at_ms, ?5)
                     WHERE bot_id = ?6 AND status != 'revoked'",
                    params![
                        status,
                        availability,
                        availability_reason,
                        to_opt_i64(retry_after_ms, "retry_after_ms")?,
                        to_i64(updated_at_ms, "updated_at_ms")?,
                        bot_id,
                    ],
                )?;
                if availability == "revoked" && changed > 0 {
                    tx.execute(
                        "UPDATE external_paired_bot_tokens SET revoked = 1 WHERE bot_id = ?1",
                        params![bot_id],
                    )?;
                }
                if changed > 0 {
                    let bumped = tx.execute(
                        "UPDATE external_paired_bot_state_meta
                         SET version = version + 1
                         WHERE singleton = 1",
                        [],
                    )?;
                    if bumped != 1 {
                        return Err(bad_input(
                            "missing_state_meta",
                            "external_paired_bot_state_meta row missing",
                        ));
                    }
                }
                Ok(changed > 0)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::migrations_dir;

    fn sample_hash(byte: char) -> String {
        std::iter::repeat_n(byte, 64).collect()
    }

    fn sample_snapshot() -> ExternalPairedBotSnapshot {
        ExternalPairedBotSnapshot {
            version: 0,
            bots: vec![ExternalPairedBotRow {
                bot_id: "muse-ai".to_owned(),
                display_name: "Muse External".to_owned(),
                role: "reviewer".to_owned(),
                avatar: Some("muse".to_owned()),
                color: Some("#3B82F6".to_owned()),
                provider_id: EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID.to_owned(),
                endpoint_url: Some("https://external.example.invalid/bot".to_owned()),
                allowed_room_ids: vec!["room-1".to_owned(), "room-2".to_owned()],
                pairing_epoch: 1,
                status: EXTERNAL_PAIRED_BOT_STATUS_ACTIVE.to_owned(),
                availability: "ready".to_owned(),
                availability_reason: None,
                retry_after_ms: None,
                revoked_at_ms: None,
                created_at_ms: 1_000,
                updated_at_ms: 1_000,
            }],
            codes: vec![ExternalPairedBotCodeRow {
                code_hash: sample_hash('a'),
                code_id: "code-1".to_owned(),
                grant_type: "urn:nara:bot-pairing".to_owned(),
                target_bot_id: None,
                code_challenge_s256: None,
                allowed_room_ids: vec!["room-1".to_owned()],
                issued_at_ms: 900,
                expires_at_ms: 86_400_900,
                attempts: 1,
                consumed: true,
            }],
            tokens: vec![
                ExternalPairedBotTokenRow {
                    token_hash: sample_hash('b'),
                    token_kind: EXTERNAL_PAIRED_BOT_TOKEN_ACCESS.to_owned(),
                    bot_id: "muse-ai".to_owned(),
                    pairing_epoch: 1,
                    token_family_id: "fam-1".to_owned(),
                    expires_at_ms: 901_000,
                    consumed: false,
                    revoked: false,
                    created_at_ms: 1_000,
                },
                ExternalPairedBotTokenRow {
                    token_hash: sample_hash('c'),
                    token_kind: EXTERNAL_PAIRED_BOT_TOKEN_REFRESH.to_owned(),
                    bot_id: "muse-ai".to_owned(),
                    pairing_epoch: 1,
                    token_family_id: "fam-1".to_owned(),
                    expires_at_ms: 604_801_000,
                    consumed: false,
                    revoked: false,
                    created_at_ms: 1_000,
                },
            ],
        }
    }

    #[test]
    fn external_paired_bot_roundtrip_and_revoke_preserves_history() {
        let dir = std::env::temp_dir().join(format!(
            "af-ext-paired-bot-db-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let db_path = dir.join("desk.sqlite");
        let migs = migrations_dir();

        let db = DeskDb::open(&db_path, Some(&migs)).expect("open db");
        let mut snap = sample_snapshot();
        db.persist_external_paired_bot_snapshot(&snap, 0)
            .expect("persist snapshot");

        let bots = db.list_external_paired_bots().expect("list bots");
        assert_eq!(bots, snap.bots);
        assert_eq!(
            db.get_external_paired_bot("muse-ai").expect("get bot"),
            Some(snap.bots[0].clone())
        );

        snap.bots[0].created_at_ms = 9_999;
        snap.bots[0].updated_at_ms = 2_000;
        snap.bots[0].endpoint_url = None;
        snap.codes[0].code_id = "code-different".to_owned();
        snap.codes[0].attempts = 3;
        db.persist_external_paired_bot_snapshot(&snap, 1)
            .expect("update snapshot");

        let reloaded_bot = db
            .get_external_paired_bot("muse-ai")
            .expect("get bot")
            .expect("exists");
        assert_eq!(reloaded_bot.created_at_ms, 1_000);
        assert_eq!(reloaded_bot.updated_at_ms, 2_000);
        assert_eq!(reloaded_bot.endpoint_url, None);

        let updated = db
            .update_external_paired_bot_availability(
                "muse-ai",
                "quota_cooldown",
                Some("rate_limited"),
                Some(5_000),
                2_500,
            )
            .expect("update availability");
        assert!(updated);

        let revoked = db
            .revoke_external_paired_bot_row("muse-ai", 2, 3_000)
            .expect("revoke bot");
        assert!(revoked);

        let resurrected = db
            .update_external_paired_bot_availability("muse-ai", "ready", None, None, 3_500)
            .expect("update after revoke must not resurrect");
        assert!(!resurrected);

        let mut stale_snap = snap.clone();
        stale_snap.bots[0].pairing_epoch = 1;
        stale_snap.bots[0].status = EXTERNAL_PAIRED_BOT_STATUS_ACTIVE.to_owned();
        stale_snap.bots[0].availability = "ready".to_owned();
        stale_snap.codes[0].consumed = false;
        stale_snap.codes[0].attempts = 0;
        stale_snap.tokens[0].revoked = false;
        let stale_err = db
            .persist_external_paired_bot_snapshot(&stale_snap, 1)
            .expect_err("stale persist must fail closed");
        assert!(matches!(
            stale_err,
            DbError::Conflict {
                code: "external_paired_bot_snapshot_stale",
                ..
            }
        ));

        db.close().expect("close db");

        let reopened = DeskDb::open(&db_path, Some(&migs)).expect("reopen db");
        let loaded = reopened
            .load_external_paired_bot_snapshot()
            .expect("load snapshot");
        assert_eq!(loaded.version, 4);
        assert_eq!(loaded.bots.len(), 1);
        assert_eq!(loaded.bots[0].status, EXTERNAL_PAIRED_BOT_STATUS_REVOKED);
        assert_eq!(loaded.bots[0].availability, "revoked");
        assert_eq!(loaded.bots[0].pairing_epoch, 2);
        assert_eq!(loaded.bots[0].revoked_at_ms, Some(3_000));
        assert_eq!(loaded.bots[0].retry_after_ms, None);
        assert_eq!(loaded.codes[0].code_id, "code-1");
        assert_eq!(loaded.codes[0].attempts, 3);
        assert!(loaded.codes[0].consumed);
        assert!(loaded.tokens.iter().all(|t| t.revoked));

        let mut pruned_snap = loaded.clone();
        pruned_snap.codes.clear();
        pruned_snap.tokens.truncate(1);
        reopened
            .persist_external_paired_bot_snapshot(&pruned_snap, loaded.version)
            .expect("prune snapshot");
        let after_prune = reopened
            .load_external_paired_bot_snapshot()
            .expect("load after prune");
        assert_eq!(after_prune.version, 5);
        assert!(after_prune.codes.is_empty());
        assert_eq!(after_prune.tokens.len(), 1);

        let filtered = reopened
            .load_external_paired_bot_snapshot_at(after_prune.tokens[0].expires_at_ms)
            .expect("load filtered");
        assert!(filtered.tokens.is_empty());

        reopened.close().expect("close reopened");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_paired_bot_sql_check_rejects_uppercase_or_short_hashes() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open mem db");
        let upper_code: String = std::iter::repeat_n('A', 64).collect();
        let res = db.with_conn(|conn| {
            Ok(conn.execute(
                "INSERT INTO external_paired_bot_codes (
                    code_hash, code_id, grant_type, allowed_room_ids_json, issued_at_ms, expires_at_ms
                ) VALUES (?1, 'c1', 'urn:nara:bot-pairing', '[]', 1, 2)",
                params![upper_code],
            )?)
        });
        assert!(res.is_err());
        let short_code = "abcd";
        let res2 = db.with_conn(|conn| {
            Ok(conn.execute(
                "INSERT INTO external_paired_bot_codes (
                    code_hash, code_id, grant_type, allowed_room_ids_json, issued_at_ms, expires_at_ms
                ) VALUES (?1, 'c2', 'urn:nara:bot-pairing', '[]', 1, 2)",
                params![short_code],
            )?)
        });
        assert!(res2.is_err());
    }

    #[test]
    fn external_paired_bot_rejects_plaintext_tokens_and_codes() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open mem db");
        let mut bad_code = sample_snapshot();
        bad_code.codes[0].code_hash = "pb_code_plaintext_secret".to_owned();
        assert!(
            db.persist_external_paired_bot_snapshot(&bad_code, 0)
                .is_err()
        );

        let mut bad_token = sample_snapshot();
        bad_token.tokens[0].token_hash = "pb_at_plaintext_secret".to_owned();
        assert!(
            db.persist_external_paired_bot_snapshot(&bad_token, 0)
                .is_err()
        );

        assert!(db.list_external_paired_bots().expect("list").is_empty());
    }

    #[test]
    fn external_paired_bot_stale_snapshot_never_deletes_newer_or_resurrects_pruned_tokens() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open mem db");
        let initial = sample_snapshot();
        db.persist_external_paired_bot_snapshot(&initial, 0)
            .expect("initial persist");

        let stale = db
            .load_external_paired_bot_snapshot()
            .expect("load stale snapshot");
        assert_eq!(stale.version, 1);

        let mut refreshed = stale.clone();
        refreshed.codes.clear();
        refreshed
            .tokens
            .retain(|t| t.token_hash != sample_hash('b'));
        refreshed.tokens.push(ExternalPairedBotTokenRow {
            token_hash: sample_hash('d'),
            token_kind: EXTERNAL_PAIRED_BOT_TOKEN_ACCESS.to_owned(),
            bot_id: "muse-ai".to_owned(),
            pairing_epoch: 1,
            token_family_id: "fam-1".to_owned(),
            expires_at_ms: 999_000,
            consumed: false,
            revoked: false,
            created_at_ms: 2_000,
        });
        db.persist_external_paired_bot_snapshot(&refreshed, stale.version)
            .expect("refresh persist");

        let err = db
            .persist_external_paired_bot_snapshot(&stale, stale.version)
            .expect_err("stale write must fail before pruning or inserting");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "external_paired_bot_snapshot_stale",
                ..
            }
        ));

        let current = db
            .load_external_paired_bot_snapshot()
            .expect("load current snapshot");
        assert_eq!(current.version, 2);
        assert!(current.codes.is_empty());
        let token_hashes: HashSet<&str> = current
            .tokens
            .iter()
            .map(|t| t.token_hash.as_str())
            .collect();
        assert!(token_hashes.contains(sample_hash('d').as_str()));
        assert!(token_hashes.contains(sample_hash('c').as_str()));
        assert!(!token_hashes.contains(sample_hash('b').as_str()));
    }
}
