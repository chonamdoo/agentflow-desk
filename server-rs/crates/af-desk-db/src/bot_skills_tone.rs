use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::{bot_flag_on_conn, get_bot_on_conn};
use crate::write::{append_event_on_conn, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::inspect_text_clean;

const BOT_TONE_FLAG_PREFIX: &str = "bot_tone";
pub const MAX_TONE_FILE_BYTES: usize = 64 * 1024;
pub const MAX_TONE_FILENAME_BYTES: usize = 128;

/// Uploaded tone guidance file stored per bot (`Bot G-1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotToneFile {
    pub file_name: String,
    pub content: String,
    pub sha256: String,
    pub bytes: usize,
    pub updated_at: i64,
}

fn validate_tone_file_payload(file_name: &str, content: &str) -> Result<(String, String), DbError> {
    let clean_name = file_name.trim();
    if clean_name.is_empty()
        || clean_name.len() > MAX_TONE_FILENAME_BYTES
        || clean_name == "."
        || clean_name == ".."
        || clean_name.contains('/')
        || clean_name.contains('\\')
        || clean_name.contains("..")
        || clean_name.contains('\0')
        || clean_name.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_tone_file",
            message: "Tone fileName must be a clean .md or .txt filename".to_string(),
        });
    }
    let lower = clean_name.to_ascii_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".txt")) {
        return Err(DbError::InvalidInput {
            code: "invalid_tone_file",
            message: "Tone file must have a .md or .txt extension".to_string(),
        });
    }
    inspect_text_clean(clean_name)?;

    if content.starts_with('\u{feff}') || content.contains('\0') {
        return Err(DbError::InvalidInput {
            code: "invalid_tone_file",
            message: "Tone file must be plain UTF-8 without BOM or NUL bytes".to_string(),
        });
    }
    if content.len() > MAX_TONE_FILE_BYTES {
        return Err(DbError::InvalidInput {
            code: "tone_file_too_large",
            message: format!("Tone file exceeds {MAX_TONE_FILE_BYTES} bytes"),
        });
    }
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code: "empty_tone_file",
            message: "Tone file content must not be empty".to_string(),
        });
    }
    inspect_text_clean(trimmed)?;
    Ok((clean_name.to_string(), trimmed.to_string()))
}

pub(crate) fn bot_tone_file_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<BotToneFile>, DbError> {
    let Some(raw) = bot_flag_on_conn(conn, BOT_TONE_FLAG_PREFIX, bot_id)? else {
        return Ok(None);
    };
    let parsed = serde_json::from_str::<BotToneFile>(&raw)?;
    if parsed.content.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(parsed))
}

impl DeskDb {
    /// Returns the persisted tone guidance file for a bot, if configured.
    pub fn get_bot_tone_file(&self, bot_id: &str) -> Result<Option<BotToneFile>, DbError> {
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let bid = bot["botId"].as_str().unwrap_or(bot_id);
            bot_tone_file_on_conn(conn, bid)
        })
    }

    /// Validates and persists a per-bot tone guidance file (`Bot G-1`).
    pub fn set_bot_tone_file(
        &self,
        bot_id: &str,
        file_name: &str,
        content: &str,
    ) -> Result<BotToneFile, DbError> {
        let (clean_name, clean_content) = validate_tone_file_payload(file_name, content)?;
        let bytes = clean_content.len();
        let sha256 = sha256_lower_hex(clean_content.as_bytes());
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let bid = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                let record = BotToneFile {
                    file_name: clean_name,
                    content: clean_content,
                    sha256,
                    bytes,
                    updated_at: now,
                };
                let encoded = serde_json::to_string(&record)?;
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    rusqlite::params![format!("{BOT_TONE_FLAG_PREFIX}:{bid}"), encoded, now],
                )?;
                tx.execute(
                    "UPDATE bots SET updated_at = ?2 WHERE bot_id = ?1",
                    rusqlite::params![bid, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.tone.updated",
                    &json!({
                        "botId": bid,
                        "fileName": record.file_name,
                        "sha256": record.sha256,
                        "bytes": record.bytes
                    }),
                )?;
                Ok(record)
            })
        })
    }

    /// Removes a bot's persisted tone guidance file (`Bot G-1`), returning whether one existed.
    pub fn delete_bot_tone_file(&self, bot_id: &str) -> Result<bool, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let bid = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                let removed = tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [format!("{BOT_TONE_FLAG_PREFIX}:{bid}")],
                )? > 0;
                if removed {
                    tx.execute(
                        "UPDATE bots SET updated_at = ?2 WHERE bot_id = ?1",
                        rusqlite::params![bid, now],
                    )?;
                    append_event_on_conn(tx, None, "bot.tone.removed", &json!({ "botId": bid }))?;
                }
                Ok(removed)
            })
        })
    }

    /// Returns bot instructions merged with its persisted tone file for runtime execution.
    pub fn get_bot_effective_instructions_md(
        &self,
        bot_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let bid = bot["botId"].as_str().unwrap_or(bot_id);
            let soul = bot_flag_on_conn(conn, "bot_soul", bid)?
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let tone = bot_tone_file_on_conn(conn, bid)?;
            match (soul, tone) {
                (None, None) => Ok(None),
                (Some(s), None) => Ok(Some(s)),
                (None, Some(t)) => Ok(Some(format!("[Bot Tone ({})]\n{}", t.file_name, t.content))),
                (Some(s), Some(t)) => Ok(Some(format!(
                    "{s}\n\n[Bot Tone ({})]\n{}",
                    t.file_name, t.content
                ))),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::write::new_uuid;

    fn test_db() -> (PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-db-tone-{}", new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        let migrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/migrations");
        let db = DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations)).expect("db");
        (root, db)
    }

    #[test]
    fn g1_tone_file_persists_validates_merges_and_removes() {
        let (root, db) = test_db();
        let bot = db
            .create_bot(&json!({
                "displayName": "Tone Bot",
                "role": "assistant",
                "instructionsMd": "Always cite sources."
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        assert!(db.set_bot_tone_file(&bot_id, "../bad.md", "hi").is_err());
        assert!(db.set_bot_tone_file(&bot_id, "tone.sh", "echo hi").is_err());
        assert!(db.set_bot_tone_file(&bot_id, "tone.md", "   ").is_err());
        assert!(
            db.set_bot_tone_file(&bot_id, "tone.md", "token: ghp_1234567890abcdef1234567890")
                .is_err()
        );

        let saved = db
            .set_bot_tone_file(&bot_id, "formal-ko.md", "항상 정중한 존댓말로 답합니다.")
            .expect("save tone");
        assert_eq!(saved.file_name, "formal-ko.md");

        let detail = db.get_bot_detail_payload(&bot_id).expect("detail");
        assert_eq!(detail["toneFile"]["fileName"], "formal-ko.md");
        assert_eq!(
            db.get_bot_instructions_md(&bot_id)
                .expect("raw instructions")
                .as_deref(),
            Some("Always cite sources.")
        );

        let effective = db
            .get_bot_effective_instructions_md(&bot_id)
            .expect("effective")
            .expect("merged");
        assert!(effective.contains("Always cite sources."));
        assert!(effective.contains("[Bot Tone (formal-ko.md)]"));
        assert!(effective.contains("항상 정중한 존댓말로 답합니다."));

        assert!(db.delete_bot_tone_file(&bot_id).expect("delete tone"));
        assert!(!db.delete_bot_tone_file(&bot_id).expect("idempotent delete"));
        assert_eq!(
            db.get_bot_effective_instructions_md(&bot_id)
                .expect("effective after delete")
                .as_deref(),
            Some("Always cite sources.")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
