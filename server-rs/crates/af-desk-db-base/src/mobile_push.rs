use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use af_desk_db_core::DbError;

use crate::BaseDb;
use af_desk_db_core::now_millis;

pub const MAX_MOBILE_PUSH_TOKEN_LEN: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobilePushQuietHours {
    pub enabled: bool,
    pub start: String,
    pub end: String,
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobilePushTokenRecord {
    pub device_id: String,
    pub platform: String,
    pub token: String,
    pub updated_at: i64,
    pub quiet_hours: Option<MobilePushQuietHours>,
}

fn quiet_hours_enabled_from_ref(val: Result<ValueRef<'_>, rusqlite::Error>) -> Option<bool> {
    match val {
        Ok(ValueRef::Integer(0)) => Some(false),
        Ok(ValueRef::Integer(1)) => Some(true),
        _ => None,
    }
}

fn quiet_hours_text_from_ref(val: Result<ValueRef<'_>, rusqlite::Error>) -> Option<String> {
    match val {
        Ok(ValueRef::Text(bytes)) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        _ => None,
    }
}

fn quiet_hours_from_row(row: &rusqlite::Row<'_>) -> Option<MobilePushQuietHours> {
    let enabled = quiet_hours_enabled_from_ref(row.get_ref(4))?;
    let start = quiet_hours_text_from_ref(row.get_ref(5))?;
    let end = quiet_hours_text_from_ref(row.get_ref(6))?;
    let timezone = quiet_hours_text_from_ref(row.get_ref(7))?;
    Some(MobilePushQuietHours {
        enabled,
        start,
        end,
        timezone,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalPushSummary {
    pub action_class: String,
    pub action_id: String,
    pub bot_id: String,
    pub bot_name: String,
    pub bot_kind: String,
}

fn validate_device_id(device_id: &str) -> Result<&str, DbError> {
    let trimmed = device_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 256
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(DbError::InvalidInput {
            code: "invalid_device_id",
            message: "Device ID is invalid".to_string(),
        });
    }
    Ok(trimmed)
}

fn validate_platform(platform: &str) -> Result<&'static str, DbError> {
    match platform.trim() {
        "apns" => Ok("apns"),
        "fcm" => Ok("fcm"),
        _ => Err(DbError::InvalidInput {
            code: "invalid_push_platform",
            message: "Push platform must be 'apns' or 'fcm'".to_string(),
        }),
    }
}

fn validate_push_token(token: &str) -> Result<&str, DbError> {
    let trimmed = token.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_MOBILE_PUSH_TOKEN_LEN {
        return Err(DbError::InvalidInput {
            code: "invalid_push_token",
            message: "Push token must be between 1 and 4096 characters".to_string(),
        });
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(DbError::InvalidInput {
            code: "invalid_push_token",
            message: "Push token must not contain whitespace or control characters".to_string(),
        });
    }
    Ok(trimmed)
}

impl BaseDb<'_> {
    pub fn upsert_mobile_push_token(
        &self,
        device_id: &str,
        platform: &str,
        token: &str,
    ) -> Result<MobilePushTokenRecord, DbError> {
        self.upsert_mobile_push_token_with_quiet_hours(device_id, platform, token, None)
    }

    pub fn upsert_mobile_push_token_with_quiet_hours(
        &self,
        device_id: &str,
        platform: &str,
        token: &str,
        quiet_hours: Option<MobilePushQuietHours>,
    ) -> Result<MobilePushTokenRecord, DbError> {
        let device_id = validate_device_id(device_id)?.to_string();
        let platform = validate_platform(platform)?.to_string();
        let token = validate_push_token(token)?.to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            let (qh_enabled, qh_start, qh_end, qh_timezone) = match &quiet_hours {
                Some(qh) => (
                    Some(i64::from(qh.enabled)),
                    Some(qh.start.as_str()),
                    Some(qh.end.as_str()),
                    Some(qh.timezone.as_str()),
                ),
                None => (None, None, None, None),
            };
            conn.execute(
                "INSERT INTO mobile_push_tokens (
                     device_id,
                     platform,
                     token,
                     created_at,
                     updated_at,
                     quiet_hours_enabled,
                     quiet_hours_start,
                     quiet_hours_end,
                     quiet_hours_timezone
                 )
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(device_id) DO UPDATE SET
                     platform = excluded.platform,
                     token = excluded.token,
                     updated_at = excluded.updated_at,
                     quiet_hours_enabled = excluded.quiet_hours_enabled,
                     quiet_hours_start = excluded.quiet_hours_start,
                     quiet_hours_end = excluded.quiet_hours_end,
                     quiet_hours_timezone = excluded.quiet_hours_timezone",
                params![
                    device_id,
                    platform,
                    token,
                    now,
                    qh_enabled,
                    qh_start,
                    qh_end,
                    qh_timezone
                ],
            )?;
            Ok(MobilePushTokenRecord {
                device_id,
                platform,
                token,
                updated_at: now,
                quiet_hours,
            })
        })
    }

    pub fn delete_mobile_push_token(&self, device_id: &str) -> Result<bool, DbError> {
        let trimmed = device_id.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        self.with_conn(|conn| {
            let deleted = conn.execute(
                "DELETE FROM mobile_push_tokens WHERE device_id = ?1",
                params![trimmed],
            )?;
            Ok(deleted > 0)
        })
    }

    pub fn delete_mobile_push_token_entry(
        &self,
        device_id: &str,
        platform: &str,
        token: &str,
    ) -> Result<bool, DbError> {
        let device_id = device_id.trim();
        let platform = platform.trim();
        let token = token.trim();
        if device_id.is_empty() || platform.is_empty() || token.is_empty() {
            return Ok(false);
        }
        self.with_conn(|conn| {
            let deleted = conn.execute(
                "DELETE FROM mobile_push_tokens WHERE device_id = ?1 AND platform = ?2 AND token = ?3",
                params![device_id, platform, token],
            )?;
            Ok(deleted > 0)
        })
    }

    pub fn list_mobile_push_tokens(&self) -> Result<Vec<MobilePushTokenRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT device_id, platform, token, updated_at, quiet_hours_enabled, quiet_hours_start, quiet_hours_end, quiet_hours_timezone
                 FROM mobile_push_tokens
                 ORDER BY updated_at DESC, device_id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(MobilePushTokenRecord {
                    device_id: row.get(0)?,
                    platform: row.get(1)?,
                    token: row.get(2)?,
                    updated_at: row.get(3)?,
                    quiet_hours: quiet_hours_from_row(row),
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_approval_push_summary(
        &self,
        approval_id: &str,
    ) -> Result<Option<ApprovalPushSummary>, DbError> {
        let trimmed = approval_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT a.action_class, a.action_id, a.bot_id, COALESCE(b.display_name, a.bot_id), COALESCE(b.kind, '')
                 FROM bot_approvals a
                 LEFT JOIN bots b ON b.bot_id = a.bot_id
                 WHERE a.approval_id = ?1",
                params![trimmed],
                |row| {
                    Ok(ApprovalPushSummary {
                        action_class: row.get(0)?,
                        action_id: row.get(1)?,
                        bot_id: row.get(2)?,
                        bot_name: row.get(3)?,
                        bot_kind: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(DbError::from)
        })
    }
}
