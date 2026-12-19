use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

use crate::{DbError, DeskDb};

pub const FEATURE_REPLY_STYLE: &str = "reply_style";
pub const TASK_KIND_PERSONAL_REPLY: &str = "personal_reply";
pub const TRIGGER_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const TRIGGER_WINDOW_DAYS: i64 = 7;
pub const TRIGGER_MIN_SUCCESSES: i64 = 3;
pub const GLOBAL_CAP_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
pub const DISMISS_COOLDOWN_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const EXPOSURE_LEASE_MS: i64 = 10 * 60 * 1000;
pub const MAX_STYLE_EXAMPLES: i64 = 10;
pub const MAX_STYLE_EXAMPLE_CHARS: usize = 1000;
pub const MAX_OPAQUE_ID_LEN: usize = 128;

pub const NONE_ALREADY_CLAIMED: &str = "already_claimed";
pub const NONE_OPTED_OUT: &str = "opted_out";
pub const NONE_COOLDOWN: &str = "cooldown";
pub const NONE_STYLE_EXISTS: &str = "style_exists";
pub const NONE_UNKNOWN_REQUEST: &str = "unknown_request";
pub const NONE_INSUFFICIENT_SIGNALS: &str = "insufficient_signals";
pub const NONE_DAILY_CAP: &str = "daily_cap";

pub const STATUS_RESERVED: &str = "reserved";
pub const STATUS_SHOWN: &str = "shown";
pub const STATUS_DISMISSED: &str = "dismissed";
pub const STATUS_OPTED_OUT: &str = "opted_out";
pub const STATUS_INVALIDATED: &str = "invalidated";

pub const ERR_SUGGESTION_NOT_FOUND: &str = "suggestion_not_found";
pub const ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE: &str = "suggestion_claimed_by_other_device";
pub const ERR_SUGGESTION_CLOSED: &str = "suggestion_closed";
pub const ERR_SUGGESTION_EXPIRED: &str = "suggestion_expired";
pub const ERR_STYLE_EXAMPLE_NOT_FOUND: &str = "style_example_not_found";
pub const ERR_STYLE_EXAMPLE_EMPTY: &str = "style_example_empty";
pub const ERR_STYLE_EXAMPLE_TOO_LONG: &str = "style_example_too_long";
pub const ERR_STYLE_EXAMPLE_LIMIT: &str = "style_example_limit_reached";
pub const ERR_STYLE_EXAMPLE_INVALID_CHAR: &str = "style_example_invalid_char";
pub const ERR_UNSUPPORTED_TASK_KIND: &str = "unsupported_task_kind";
pub const ERR_INVALID_OUTCOME: &str = "invalid_outcome";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

impl SignalOutcome {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackAction {
    Dismiss,
    OptOut,
}

impl FeedbackAction {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "dismiss" => Some(Self::Dismiss),
            "opt_out" => Some(Self::OptOut),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalRecord {
    pub recorded: bool,
    pub duplicate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub suggestion_id: String,
    pub account_id: String,
    pub feature: String,
    pub request_id: String,
    pub device_id: String,
    pub status: String,
    pub completed_count: i64,
    pub window_days: i64,
    pub claimed_at_ms: i64,
    pub lease_expires_at_ms: i64,
    pub shown_at_ms: Option<i64>,
    #[serde(skip)]
    pub closed_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionDecision {
    Show {
        suggestion: Suggestion,
        reused: bool,
    },
    Quiet {
        reason: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeaturePrefs {
    pub account_id: String,
    pub feature: String,
    pub opted_out: bool,
    pub snoozed_until_ms: Option<i64>,
    pub dismissed_at_ms: Option<i64>,
    #[serde(skip)]
    pub updated_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleExample {
    pub example_id: String,
    pub account_id: String,
    pub text: String,
    pub created_at_ms: i64,
}

pub(crate) fn ensure_personal_assist_schema(conn: &Connection) -> Result<(), DbError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_assist_install_owner (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
            account_id TEXT NOT NULL UNIQUE,
            binding_id TEXT NOT NULL DEFAULT (lower(hex(randomblob(16))))
        );
        CREATE TRIGGER IF NOT EXISTS personal_owner_changed AFTER UPDATE OF account_id
        ON personal_assist_install_owner WHEN OLD.account_id <> NEW.account_id
        BEGIN
            UPDATE personal_assist_install_owner SET binding_id = lower(hex(randomblob(16))) WHERE singleton = 1;
        END;
        CREATE TABLE IF NOT EXISTS personal_assist_signals (
            account_id TEXT NOT NULL,
            request_id TEXT NOT NULL,
            task_kind TEXT NOT NULL,
            outcome TEXT NOT NULL,
            completed_at_ms INTEGER NOT NULL,
            PRIMARY KEY (account_id, request_id),
            CHECK (task_kind IN ('personal_reply')),
            CHECK (outcome IN ('succeeded', 'failed', 'cancelled'))
        );
        CREATE INDEX IF NOT EXISTS personal_assist_signals_account_completed
            ON personal_assist_signals (account_id, completed_at_ms);
        CREATE TABLE IF NOT EXISTS personal_assist_server_receipts (
            account_id TEXT NOT NULL,
            request_id TEXT NOT NULL,
            received_at_ms INTEGER NOT NULL,
            PRIMARY KEY (account_id, request_id),
            FOREIGN KEY (account_id, request_id) REFERENCES personal_assist_signals(account_id, request_id)
        );
        CREATE TABLE IF NOT EXISTS personal_assist_feature_prefs (
            account_id TEXT NOT NULL,
            feature TEXT NOT NULL,
            opted_out INTEGER NOT NULL DEFAULT 0,
            snoozed_until_ms INTEGER,
            dismissed_at_ms INTEGER,
            updated_at_ms INTEGER NOT NULL,
            PRIMARY KEY (account_id, feature),
            CHECK (feature IN ('reply_style')),
            CHECK (opted_out IN (0, 1))
        );
        CREATE TABLE IF NOT EXISTS personal_assist_exposures (
            suggestion_id TEXT PRIMARY KEY NOT NULL,
            account_id TEXT NOT NULL,
            feature TEXT NOT NULL,
            request_id TEXT NOT NULL,
            device_id TEXT NOT NULL,
            status TEXT NOT NULL,
            evidence_count INTEGER NOT NULL,
            claimed_at_ms INTEGER NOT NULL,
            lease_expires_at_ms INTEGER NOT NULL,
            shown_at_ms INTEGER,
            closed_at_ms INTEGER,
            UNIQUE (account_id, feature, request_id),
            CHECK (feature IN ('reply_style')),
            CHECK (status IN ('reserved', 'shown', 'dismissed', 'opted_out', 'invalidated')),
            CHECK (evidence_count >= 0),
            CHECK (lease_expires_at_ms > claimed_at_ms)
        );
        CREATE INDEX IF NOT EXISTS personal_assist_exposures_account_claimed
            ON personal_assist_exposures (account_id, claimed_at_ms);
        CREATE TABLE IF NOT EXISTS personal_assist_style_examples (
            example_id TEXT PRIMARY KEY NOT NULL,
            account_id TEXT NOT NULL,
            text TEXT NOT NULL,
            created_at_ms INTEGER NOT NULL,
            CHECK (length(text) BETWEEN 1 AND 1000)
        );
        CREATE INDEX IF NOT EXISTS personal_assist_style_examples_account
            ON personal_assist_style_examples (account_id, created_at_ms);
        CREATE TABLE IF NOT EXISTS personal_assist_feature_state (
            singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
            enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
            clean_shutdown INTEGER NOT NULL DEFAULT 0 CHECK (clean_shutdown IN (0, 1)),
            feature_generation TEXT NOT NULL,
            enabled_deployment TEXT,
            enabled_revision INTEGER
        );
        INSERT OR IGNORE INTO personal_assist_feature_state
            (singleton, enabled, clean_shutdown, feature_generation)
            VALUES (1, 0, 0, 'initial');",
    )?;
    crate::personal_drafts::ensure_schema(&tx)?;
    crate::personal_safety::ensure_schema(&tx)?;
    let valid_receipts: bool = tx.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check('personal_assist_server_receipts'))
         AND (SELECT COUNT(*) FROM pragma_table_info('personal_assist_server_receipts')
             WHERE [notnull] = 1 AND ((name = 'account_id' AND pk = 1)
                OR (name = 'request_id' AND pk = 2)
                OR (name = 'received_at_ms' AND type = 'INTEGER' AND pk = 0))) = 3
         AND (SELECT COUNT(*) FROM pragma_foreign_key_list('personal_assist_server_receipts')
             WHERE [table] = 'personal_assist_signals' AND [from] = [to]
               AND [from] IN ('account_id','request_id') AND id = 0) = 2",
        [],
        |row| row.get(0),
    )?;
    if !valid_receipts {
        return Err(DbError::ForeignKeyCheck(
            "table=personal_assist_server_receipts".into(),
        ));
    }
    let pending = "status IN ('reserved','shown') AND NOT EXISTS (
        SELECT 1 FROM personal_assist_server_receipts r
        WHERE r.account_id = e.account_id AND r.request_id = e.request_id
    )";
    tx.execute(
        &format!("UPDATE personal_assist_exposures AS e SET status='invalidated', closed_at_ms=?1 WHERE {pending}"),
        [chrono::Utc::now().timestamp_millis()],
    )?;
    let incomplete: bool = tx.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM personal_assist_exposures AS e WHERE {pending})"),
        [],
        |row| row.get(0),
    )?;
    if incomplete {
        return Err(DbError::Conflict {
            code: "assist_transition_failed",
            message: "Open suggestions lack server receipts.".to_owned(),
        });
    }
    tx.commit()?;
    Ok(())
}

pub fn validate_opaque_id(raw: &str, code: &'static str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= MAX_OPAQUE_ID_LEN
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    if valid {
        Ok(trimmed.to_string())
    } else {
        Err(DbError::InvalidInput {
            code,
            message: format!(
                "Expected 1 to {MAX_OPAQUE_ID_LEN} characters of letters, digits, '-', '_', '.', or ':'."
            ),
        })
    }
}

pub fn validate_style_example_text(raw: &str) -> Result<String, DbError> {
    if raw
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(DbError::InvalidInput {
            code: ERR_STYLE_EXAMPLE_INVALID_CHAR,
            message: "Example text must not contain NUL or control characters.".to_string(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code: ERR_STYLE_EXAMPLE_EMPTY,
            message: "Example text must not be empty.".to_string(),
        });
    }
    if trimmed.chars().count() > MAX_STYLE_EXAMPLE_CHARS {
        return Err(DbError::InvalidInput {
            code: ERR_STYLE_EXAMPLE_TOO_LONG,
            message: format!("Example text must be at most {MAX_STYLE_EXAMPLE_CHARS} characters."),
        });
    }
    crate::write_bots::inspect_text_clean(trimmed)?;
    Ok(trimmed.to_string())
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4())
}

fn suggestion_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Suggestion> {
    Ok(Suggestion {
        suggestion_id: row.get(0)?,
        account_id: row.get(1)?,
        feature: row.get(2)?,
        request_id: row.get(3)?,
        device_id: row.get(4)?,
        status: row.get(5)?,
        completed_count: row.get(6)?,
        window_days: TRIGGER_WINDOW_DAYS,
        claimed_at_ms: row.get(7)?,
        lease_expires_at_ms: row.get(8)?,
        shown_at_ms: row.get(9)?,
        closed_at_ms: row.get(10)?,
    })
}

const SUGGESTION_COLUMNS: &str = "suggestion_id, account_id, feature, request_id, device_id, \
     status, evidence_count, claimed_at_ms, lease_expires_at_ms, shown_at_ms, closed_at_ms";

fn suggestion_by_id_on_conn(
    conn: &Connection,
    suggestion_id: &str,
) -> Result<Option<Suggestion>, DbError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {SUGGESTION_COLUMNS} FROM personal_assist_exposures WHERE suggestion_id = ?1"
            ),
            params![suggestion_id],
            suggestion_from_row,
        )
        .optional()?)
}

fn suggestion_for_request_on_conn(
    conn: &Connection,
    account_id: &str,
    request_id: &str,
) -> Result<Option<Suggestion>, DbError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {SUGGESTION_COLUMNS} FROM personal_assist_exposures e
                 WHERE e.account_id = ?1 AND feature = ?2 AND e.request_id = ?3
                   AND (status != 'invalidated' OR EXISTS (SELECT 1 FROM personal_assist_server_receipts r
                        WHERE r.account_id = e.account_id AND r.request_id = e.request_id))"
            ),
            params![account_id, FEATURE_REPLY_STYLE, request_id],
            suggestion_from_row,
        )
        .optional()?)
}

fn prefs_on_conn(conn: &Connection, account_id: &str) -> Result<FeaturePrefs, DbError> {
    let row = conn
        .query_row(
            "SELECT opted_out, snoozed_until_ms, dismissed_at_ms, updated_at_ms \
             FROM personal_assist_feature_prefs WHERE account_id = ?1 AND feature = ?2",
            params![account_id, FEATURE_REPLY_STYLE],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .optional()?;
    let (opted_out, snoozed_until_ms, dismissed_at_ms, updated_at_ms) =
        row.unwrap_or((0, None, None, None));
    Ok(FeaturePrefs {
        account_id: account_id.to_string(),
        feature: FEATURE_REPLY_STYLE.to_string(),
        opted_out: opted_out == 1,
        snoozed_until_ms,
        dismissed_at_ms,
        updated_at_ms,
    })
}

fn recent_successes_on_conn(
    conn: &Connection,
    account_id: &str,
    request_id: &str,
    now_ms: i64,
) -> Result<(i64, Option<i64>), DbError> {
    Ok(conn.query_row(
        "SELECT COUNT(*), MAX(CASE WHEN s.request_id = ?5 THEN s.completed_at_ms END)
         FROM personal_assist_signals s JOIN personal_assist_server_receipts r USING(account_id, request_id)
         WHERE s.account_id = ?1 AND s.task_kind = ?2 AND s.outcome = 'succeeded'
           AND s.completed_at_ms > ?3 AND s.completed_at_ms <= r.received_at_ms AND r.received_at_ms <= ?4",
        params![account_id, TASK_KIND_PERSONAL_REPLY, now_ms.saturating_sub(TRIGGER_WINDOW_MS), now_ms, request_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

fn count_cap_exposures_on_conn(
    conn: &Connection,
    account_id: &str,
    now_ms: i64,
) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM personal_assist_exposures e
         WHERE e.account_id = ?1 AND claimed_at_ms > ?2
           AND (status != 'invalidated' OR EXISTS (SELECT 1 FROM personal_assist_server_receipts r
                WHERE r.account_id = e.account_id AND r.request_id = e.request_id))
           AND (shown_at_ms IS NOT NULL OR (status = 'reserved' AND lease_expires_at_ms > ?3))",
        params![account_id, now_ms - GLOBAL_CAP_WINDOW_MS, now_ms],
        |r| r.get(0),
    )?)
}

pub(crate) fn prompt_examples(
    conn: &Connection,
    account_id: &str,
) -> Result<Option<Vec<String>>, DbError> {
    let mut statement=conn.prepare("SELECT text FROM personal_assist_style_examples WHERE account_id=?1 ORDER BY created_at_ms ASC,example_id ASC")?;
    let texts = statement
        .query_map([account_id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok((!texts.is_empty()).then_some(texts))
}

fn style_example_count_on_conn(conn: &Connection, account_id: &str) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM personal_assist_style_examples WHERE account_id = ?1",
        params![account_id],
        |r| r.get(0),
    )?)
}

fn invalidate_open_suggestions_on_conn(
    conn: &Connection,
    account_id: &str,
    now_ms: i64,
) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE personal_assist_exposures SET status = 'invalidated', closed_at_ms = ?2 \
         WHERE account_id = ?1 AND status IN ('reserved', 'shown')",
        params![account_id, now_ms],
    )?)
}

pub(crate) fn invalidate_all_open_suggestions_on_conn(
    conn: &Connection,
    now_ms: i64,
) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE main.personal_assist_exposures SET status = 'invalidated', closed_at_ms = ?1 \
         WHERE status IN ('reserved', 'shown')",
        [now_ms],
    )?)
}

fn upsert_prefs_on_conn(
    conn: &Connection,
    prefs: &FeaturePrefs,
    now_ms: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO personal_assist_feature_prefs \
         (account_id, feature, opted_out, snoozed_until_ms, dismissed_at_ms, updated_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (account_id, feature) DO UPDATE SET \
           opted_out = excluded.opted_out, \
           snoozed_until_ms = excluded.snoozed_until_ms, \
           dismissed_at_ms = excluded.dismissed_at_ms, \
           updated_at_ms = excluded.updated_at_ms",
        params![
            prefs.account_id,
            prefs.feature,
            i64::from(prefs.opted_out),
            prefs.snoozed_until_ms,
            prefs.dismissed_at_ms,
            now_ms
        ],
    )?;
    Ok(())
}

pub(crate) fn record_on_conn(
    tx: &Connection,
    account_id: &str,
    request_id: &str,
    outcome: SignalOutcome,
    completed_at_ms: i64,
    received_at_ms: i64,
) -> Result<SignalRecord, DbError> {
    let inserted = tx.execute(
        "INSERT INTO personal_assist_signals
             (account_id, request_id, task_kind, outcome, completed_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(account_id, request_id) DO NOTHING",
        params![
            account_id,
            request_id,
            TASK_KIND_PERSONAL_REPLY,
            outcome.as_str(),
            completed_at_ms
        ],
    )?;
    if inserted == 1 {
        let receipt = tx.execute(
            "INSERT INTO personal_assist_server_receipts (account_id, request_id, received_at_ms)
                 VALUES (?1, ?2, ?3)",
            params![account_id, request_id, received_at_ms],
        )?;
        if receipt != 1 {
            return Err(DbError::Conflict {
                code: "receipt_missing",
                message: "The server receipt was not stored.".to_owned(),
            });
        }
    }

    Ok(SignalRecord {
        recorded: inserted == 1,
        duplicate: inserted == 0,
    })
}

impl DeskDb {
    pub fn personal_assist_ready(&self) -> bool {
        self.personal_assist_ready
    }

    fn require_personal_assist_ready(&self) -> Result<(), DbError> {
        if !self.personal_assist_ready {
            return Err(DbError::Conflict {
                code: "assist_transition_failed",
                message: "Server receipts are unavailable.".to_owned(),
            });
        }
        Ok(())
    }

    #[cfg(test)]
    fn record_personal_assist_signal(
        &self,
        account_id: &str,
        request_id: &str,
        task_kind: &str,
        outcome: &str,
        completed_at_ms: i64,
        received_at_ms: i64,
    ) -> Result<SignalRecord, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        let request_id = validate_opaque_id(request_id, "invalid_request_id")?;
        if task_kind != TASK_KIND_PERSONAL_REPLY {
            return Err(DbError::InvalidInput {
                code: ERR_UNSUPPORTED_TASK_KIND,
                message: format!("taskKind must be '{TASK_KIND_PERSONAL_REPLY}'."),
            });
        }
        let outcome = SignalOutcome::parse(outcome).ok_or_else(|| DbError::InvalidInput {
            code: ERR_INVALID_OUTCOME,
            message: "outcome must be one of succeeded, failed, cancelled.".to_string(),
        })?;
        let mut conn = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = record_on_conn(
            &tx,
            &account_id,
            &request_id,
            outcome,
            completed_at_ms,
            received_at_ms,
        )?;
        tx.commit()?;
        Ok(result)
    }

    pub fn evaluate_and_claim_reply_style(
        &self,
        account_id: &str,
        device_id: &str,
        request_id: &str,
        now_ms: i64,
    ) -> Result<SuggestionDecision, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        let device_id = validate_opaque_id(device_id, "invalid_device_id")?;
        let request_id = validate_opaque_id(request_id, "invalid_request_id")?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        if let Some(existing) = suggestion_for_request_on_conn(&tx, &account_id, &request_id)? {
            let open_for_device = existing.device_id == device_id
                && (existing.status == STATUS_SHOWN
                    || (existing.status == STATUS_RESERVED
                        && existing.lease_expires_at_ms > now_ms));
            tx.commit()?;
            return Ok(if open_for_device {
                SuggestionDecision::Show {
                    suggestion: existing,
                    reused: true,
                }
            } else {
                SuggestionDecision::Quiet {
                    reason: NONE_ALREADY_CLAIMED,
                }
            });
        }
        let prefs = prefs_on_conn(&tx, &account_id)?;
        let quiet = |reason: &'static str| Ok(SuggestionDecision::Quiet { reason });
        if prefs.opted_out {
            return quiet(NONE_OPTED_OUT);
        }
        if style_example_count_on_conn(&tx, &account_id)? > 0 {
            return quiet(NONE_STYLE_EXISTS);
        }
        let (completed, request_completed_at) =
            recent_successes_on_conn(&tx, &account_id, &request_id, now_ms)?;
        let Some(request_completed_at) = request_completed_at else {
            return quiet(NONE_UNKNOWN_REQUEST);
        };
        if prefs.snoozed_until_ms.is_some_and(|until| now_ms < until)
            || prefs
                .dismissed_at_ms
                .is_some_and(|at| request_completed_at <= at)
        {
            return quiet(NONE_COOLDOWN);
        }
        if completed < TRIGGER_MIN_SUCCESSES {
            return quiet(NONE_INSUFFICIENT_SIGNALS);
        }
        if count_cap_exposures_on_conn(&tx, &account_id, now_ms)? > 0 {
            return quiet(NONE_DAILY_CAP);
        }
        let suggestion_id = new_id("pa-sug");
        tx.execute(
            "INSERT INTO personal_assist_exposures \
             (suggestion_id, account_id, feature, request_id, device_id, status, \
              evidence_count, claimed_at_ms, lease_expires_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, 'reserved', ?6, ?7, ?8)",
            params![
                suggestion_id,
                account_id,
                FEATURE_REPLY_STYLE,
                request_id,
                device_id,
                completed,
                now_ms,
                now_ms + EXPOSURE_LEASE_MS
            ],
        )?;
        let suggestion =
            suggestion_by_id_on_conn(&tx, &suggestion_id)?.ok_or_else(|| DbError::NotFound {
                code: ERR_SUGGESTION_NOT_FOUND,
                message: "Suggestion was not stored.".to_string(),
            })?;
        tx.commit()?;
        Ok(SuggestionDecision::Show {
            suggestion,
            reused: false,
        })
    }

    pub fn mark_personal_assist_suggestion_shown(
        &self,
        account_id: &str,
        suggestion_id: &str,
        device_id: &str,
        now_ms: i64,
    ) -> Result<Suggestion, DbError> {
        self.require_personal_assist_ready()?;
        let suggestion_id = validate_opaque_id(suggestion_id, "invalid_suggestion_id")?;
        let device_id = validate_opaque_id(device_id, "invalid_device_id")?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        let existing = suggestion_by_id_on_conn(&tx, &suggestion_id)?
            .filter(|row| row.account_id == account_id)
            .ok_or_else(|| DbError::NotFound {
                code: ERR_SUGGESTION_NOT_FOUND,
                message: "Suggestion not found.".to_string(),
            })?;
        if existing.status != STATUS_INVALIDATED && existing.device_id != device_id {
            return Err(DbError::Conflict {
                code: ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE,
                message: "Another device holds the display right for this suggestion.".to_string(),
            });
        }
        if existing.status == STATUS_SHOWN {
            tx.commit()?;
            return Ok(existing);
        }
        if existing.status != STATUS_RESERVED {
            return Err(DbError::Conflict {
                code: ERR_SUGGESTION_CLOSED,
                message: "This suggestion is no longer open.".to_string(),
            });
        }
        if existing.lease_expires_at_ms <= now_ms {
            return Err(DbError::Gone {
                code: ERR_SUGGESTION_EXPIRED,
                message: "The display right for this suggestion expired.".to_string(),
            });
        }
        tx.execute(
            "UPDATE personal_assist_exposures SET status = 'shown', shown_at_ms = ?2 \
             WHERE suggestion_id = ?1",
            params![suggestion_id, now_ms],
        )?;
        let updated = suggestion_by_id_on_conn(&tx, &suggestion_id)?
            .filter(|row| row.account_id == account_id)
            .ok_or_else(|| DbError::NotFound {
                code: ERR_SUGGESTION_NOT_FOUND,
                message: "Suggestion not found.".to_string(),
            })?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn record_personal_assist_feedback(
        &self,
        account_id: &str,
        suggestion_id: &str,
        device_id: &str,
        action: FeedbackAction,
        now_ms: i64,
    ) -> Result<FeaturePrefs, DbError> {
        self.require_personal_assist_ready()?;
        let suggestion_id = validate_opaque_id(suggestion_id, "invalid_suggestion_id")?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        let existing = suggestion_by_id_on_conn(&tx, &suggestion_id)?
            .filter(|row| row.account_id == account_id)
            .ok_or_else(|| DbError::NotFound {
                code: ERR_SUGGESTION_NOT_FOUND,
                message: "Suggestion not found.".to_string(),
            })?;
        if existing.status != STATUS_INVALIDATED && existing.device_id != device_id {
            return Err(DbError::Conflict {
                code: ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE,
                message: "Another device holds the display right for this suggestion.".to_string(),
            });
        }
        if existing.status != STATUS_RESERVED && existing.status != STATUS_SHOWN {
            return Err(DbError::Conflict {
                code: ERR_SUGGESTION_CLOSED,
                message: "This suggestion is no longer open.".to_string(),
            });
        }
        if existing.status == STATUS_RESERVED && existing.lease_expires_at_ms <= now_ms {
            return Err(DbError::Gone {
                code: ERR_SUGGESTION_EXPIRED,
                message: "The display right for this suggestion expired.".to_string(),
            });
        }
        let status = match action {
            FeedbackAction::Dismiss => STATUS_DISMISSED,
            FeedbackAction::OptOut => STATUS_OPTED_OUT,
        };
        tx.execute(
            "UPDATE personal_assist_exposures \
             SET status = ?2, shown_at_ms = COALESCE(shown_at_ms, ?3), closed_at_ms = ?3 \
             WHERE suggestion_id = ?1",
            params![suggestion_id, status, now_ms],
        )?;
        let mut prefs = prefs_on_conn(&tx, &existing.account_id)?;
        prefs.dismissed_at_ms = Some(now_ms);
        prefs.updated_at_ms = Some(now_ms);
        match action {
            FeedbackAction::Dismiss => prefs.snoozed_until_ms = Some(now_ms + DISMISS_COOLDOWN_MS),
            FeedbackAction::OptOut => prefs.opted_out = true,
        }
        upsert_prefs_on_conn(&tx, &prefs, now_ms)?;
        tx.commit()?;
        Ok(prefs)
    }

    pub fn opt_in_personal_assist_reply_style(
        &self,
        account_id: &str,
        now_ms: i64,
    ) -> Result<FeaturePrefs, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        let mut prefs = prefs_on_conn(&tx, &account_id)?;
        prefs.opted_out = false;
        prefs.updated_at_ms = Some(now_ms);
        upsert_prefs_on_conn(&tx, &prefs, now_ms)?;
        tx.commit()?;
        Ok(prefs)
    }

    pub fn personal_assist_reply_style_prefs(
        &self,
        account_id: &str,
    ) -> Result<FeaturePrefs, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        self.with_conn(|conn| prefs_on_conn(conn, &account_id))
    }

    pub fn add_personal_style_example(
        &self,
        account_id: &str,
        text: &str,
        now_ms: i64,
    ) -> Result<StyleExample, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        let text = validate_style_example_text(text)?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        if style_example_count_on_conn(&tx, &account_id)? >= MAX_STYLE_EXAMPLES {
            return Err(DbError::InvalidInput {
                code: ERR_STYLE_EXAMPLE_LIMIT,
                message: format!("At most {MAX_STYLE_EXAMPLES} examples can be stored."),
            });
        }
        let example = StyleExample {
            example_id: new_id("pa-ex"),
            account_id,
            text,
            created_at_ms: now_ms,
        };
        tx.execute(
            "INSERT INTO personal_assist_style_examples \
             (example_id, account_id, text, created_at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![
                example.example_id,
                example.account_id,
                example.text,
                example.created_at_ms
            ],
        )?;
        crate::personal_drafts::style::rotate(&tx, &example.account_id)?;
        invalidate_open_suggestions_on_conn(&tx, &example.account_id, now_ms)?;
        tx.commit()?;
        Ok(example)
    }

    pub fn list_personal_style_examples(
        &self,
        account_id: &str,
    ) -> Result<Vec<StyleExample>, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT example_id, account_id, text, created_at_ms \
                 FROM personal_assist_style_examples WHERE account_id = ?1 \
                 ORDER BY created_at_ms ASC, example_id ASC",
            )?;
            let rows = stmt.query_map(params![account_id], |r| {
                Ok(StyleExample {
                    example_id: r.get(0)?,
                    account_id: r.get(1)?,
                    text: r.get(2)?,
                    created_at_ms: r.get(3)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn delete_personal_style_example(
        &self,
        account_id: &str,
        example_id: &str,
    ) -> Result<(), DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        let example_id = validate_opaque_id(example_id, "invalid_example_id")?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        let removed = tx.execute(
            "DELETE FROM personal_assist_style_examples \
                 WHERE account_id = ?1 AND example_id = ?2",
            params![account_id, example_id],
        )?;
        if removed == 0 {
            return Err(DbError::NotFound {
                code: ERR_STYLE_EXAMPLE_NOT_FOUND,
                message: "Style example not found.".to_string(),
            });
        }
        crate::personal_drafts::style::rotate(&tx, &account_id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn revoke_personal_style(&self, account_id: &str, now_ms: i64) -> Result<usize, DbError> {
        self.require_personal_assist_ready()?;
        let account_id = validate_opaque_id(account_id, "invalid_account_id")?;
        let mut guard = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        crate::personal_safety::require_clear(&tx)?;
        let removed = tx.execute(
            "DELETE FROM personal_assist_style_examples WHERE account_id = ?1",
            params![account_id],
        )?;
        invalidate_open_suggestions_on_conn(&tx, &account_id, now_ms)?;
        crate::personal_drafts::style::rotate(&tx, &account_id)?;
        tx.commit()?;
        Ok(removed)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn personal_style_prompt_examples(
        &self,
        account_id: &str,
    ) -> Result<Option<Vec<String>>, DbError> {
        self.require_personal_assist_ready()?;
        let account = validate_opaque_id(account_id, "invalid_account_id")?;
        self.with_conn(|conn| prompt_examples(conn, &account))
    }
}

#[cfg(test)]
mod tests {
    mod claim_tests;
    mod receipt_tests;
    use std::sync::{Arc, Barrier};

    use super::*;

    const HOUR: i64 = 60 * 60 * 1000;
    const DAY: i64 = 24 * HOUR;
    const T0: i64 = 1_800_000_000_000;

    fn test_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open memory db")
    }

    fn seed_successes(db: &DeskDb, account: &str, ids: &[&str], at: i64) {
        for id in ids {
            let rec = db
                .record_personal_assist_signal(account, id, "personal_reply", "succeeded", at, at)
                .expect("record");
            assert!(rec.recorded);
        }
    }

    fn table_count(db: &DeskDb, sql: &str, account: &str) -> i64 {
        db.with_conn(|conn| Ok(conn.query_row(sql, params![account], |r| r.get(0))?))
            .expect("count")
    }

    fn show(decision: SuggestionDecision) -> Suggestion {
        match decision {
            SuggestionDecision::Show { suggestion, .. } => suggestion,
            SuggestionDecision::Quiet { reason } => panic!("expected show, got {reason}"),
        }
    }

    fn quiet(decision: SuggestionDecision) -> &'static str {
        match decision {
            SuggestionDecision::Quiet { reason } => reason,
            SuggestionDecision::Show { suggestion, .. } => {
                panic!("expected quiet, got {}", suggestion.suggestion_id)
            }
        }
    }

    #[test]
    fn signals_dedupe_and_only_successes_in_window_count() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2"], T0);
        let dup = db
            .record_personal_assist_signal("acct-a", "r2", "personal_reply", "succeeded", T0, T0)
            .expect("dup");
        assert_eq!(
            dup,
            SignalRecord {
                recorded: false,
                duplicate: true
            }
        );
        db.record_personal_assist_signal("acct-a", "r3", "personal_reply", "failed", T0, T0)
            .expect("failed");
        db.record_personal_assist_signal("acct-a", "r4", "personal_reply", "cancelled", T0, T0)
            .expect("cancelled");
        seed_successes(&db, "acct-b", &["rb1"], T0);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r2", T0 + 1)
                    .expect("eval")
            ),
            NONE_INSUFFICIENT_SIGNALS
        );
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-b", "dev-1", "rb1", T0 + 1)
                    .expect("eval")
            ),
            NONE_INSUFFICIENT_SIGNALS
        );
        seed_successes(&db, "acct-a", &["r5"], T0 + 2);
        let s = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r5", T0 + 3)
                .expect("eval"),
        );
        assert_eq!(s.completed_count, 3);
        assert_eq!(s.window_days, 7);
        assert_eq!(s.status, STATUS_RESERVED);

        let err = db
            .record_personal_assist_signal("acct-a", "r9", "group_reply", "succeeded", T0, T0)
            .expect_err("kind");
        assert!(
            matches!(err, DbError::InvalidInput { code, .. } if code == ERR_UNSUPPORTED_TASK_KIND)
        );
        let err = db
            .record_personal_assist_signal("acct a", "r9", "personal_reply", "succeeded", T0, T0)
            .expect_err("account");
        assert!(matches!(err, DbError::InvalidInput { code, .. } if code == "invalid_account_id"));
    }

    #[test]
    fn seven_day_window_boundary_excludes_old_signals() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["old"], T0);
        seed_successes(&db, "acct-a", &["n1", "n2"], T0 + 7 * DAY);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n2", T0 + 7 * DAY)
                    .expect("eval")
            ),
            NONE_INSUFFICIENT_SIGNALS
        );
        let db = test_db();
        seed_successes(&db, "acct-a", &["old"], T0 + 1);
        seed_successes(&db, "acct-a", &["n1", "n2"], T0 + 7 * DAY);
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n2", T0 + 7 * DAY)
                .expect("eval"),
        );
    }

    #[test]
    fn global_proactive_cap_allows_one_per_24_hours() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let first = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        db.mark_personal_assist_suggestion_shown(
            &first.account_id,
            &first.suggestion_id,
            "dev-1",
            T0 + 1,
        )
        .expect("shown");
        seed_successes(&db, "acct-a", &["r4"], T0 + HOUR);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", T0 + HOUR)
                    .expect("eval")
            ),
            NONE_DAILY_CAP
        );
        seed_successes(&db, "acct-a", &["r5"], T0 + DAY - 1);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r5", T0 + DAY - 1)
                    .expect("eval")
            ),
            NONE_DAILY_CAP
        );
        seed_successes(&db, "acct-a", &["r6"], T0 + DAY);
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r6", T0 + DAY)
                .expect("eval"),
        );
    }

    #[test]
    fn expired_unshown_reservation_frees_cap_but_never_reoffers_request() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let first = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        let after = T0 + EXPOSURE_LEASE_MS;
        let err = db
            .mark_personal_assist_suggestion_shown(
                &first.account_id,
                &first.suggestion_id,
                "dev-1",
                after,
            )
            .expect_err("expired");
        assert!(matches!(err, DbError::Gone { code, .. } if code == ERR_SUGGESTION_EXPIRED));
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-2", "r3", after)
                    .expect("eval")
            ),
            NONE_ALREADY_CLAIMED
        );
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", after)
                    .expect("eval")
            ),
            NONE_ALREADY_CLAIMED
        );
        seed_successes(&db, "acct-a", &["r4"], after);
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", after)
                .expect("eval"),
        );
    }

    #[test]
    fn dismiss_sets_seven_day_cooldown_and_requires_new_request() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let s = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        let prefs = db
            .record_personal_assist_feedback(
                &s.account_id,
                &s.suggestion_id,
                &s.device_id,
                FeedbackAction::Dismiss,
                T0 + 1,
            )
            .expect("dismiss");
        assert_eq!(prefs.snoozed_until_ms, Some(T0 + 1 + DISMISS_COOLDOWN_MS));
        assert!(!prefs.opted_out);
        let err = db
            .record_personal_assist_feedback(
                &s.account_id,
                &s.suggestion_id,
                &s.device_id,
                FeedbackAction::Dismiss,
                T0 + 2,
            )
            .expect_err("closed");
        assert!(matches!(err, DbError::Conflict { code, .. } if code == ERR_SUGGESTION_CLOSED));

        let mid = T0 + 3 * DAY;
        seed_successes(&db, "acct-a", &["r4", "r5", "r6"], mid);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r6", mid)
                    .expect("eval")
            ),
            NONE_COOLDOWN
        );
        let edge = T0 + 1 + DISMISS_COOLDOWN_MS - 1;
        seed_successes(&db, "acct-a", &["r7"], edge);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r7", edge)
                    .expect("eval")
            ),
            NONE_COOLDOWN
        );
        let end = T0 + 1 + DISMISS_COOLDOWN_MS;
        let after = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r6", end)
                .expect("eval"),
        );
        assert_eq!(after.completed_count, 4);
    }

    #[test]
    fn dismiss_cooldown_ends_after_seven_days_for_new_request() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let s = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        db.record_personal_assist_feedback(
            &s.account_id,
            &s.suggestion_id,
            &s.device_id,
            FeedbackAction::Dismiss,
            T0,
        )
        .expect("dismiss");
        let end = T0 + DISMISS_COOLDOWN_MS;
        seed_successes(&db, "acct-a", &["n1", "n2", "n3"], end);
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n3", end)
                .expect("eval"),
        );
    }

    #[test]
    fn opt_out_persists_until_opt_in() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let s = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        let prefs = db
            .record_personal_assist_feedback(
                &s.account_id,
                &s.suggestion_id,
                &s.device_id,
                FeedbackAction::OptOut,
                T0,
            )
            .expect("opt out");
        assert!(prefs.opted_out);
        let later = T0 + 30 * DAY;
        seed_successes(&db, "acct-a", &["n1", "n2", "n3"], later);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n3", later)
                    .expect("eval")
            ),
            NONE_OPTED_OUT
        );
        let prefs = db
            .opt_in_personal_assist_reply_style("acct-a", later)
            .expect("opt in");
        assert!(!prefs.opted_out);
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n3", later)
                .expect("eval"),
        );
    }

    #[test]
    fn sequential_two_device_claim_grants_exactly_one_device() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let first = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-2", "r3", T0 + 1)
                    .expect("eval")
            ),
            NONE_ALREADY_CLAIMED
        );
        match db
            .evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0 + 2)
            .expect("eval")
        {
            SuggestionDecision::Show { suggestion, reused } => {
                assert!(reused);
                assert_eq!(suggestion.suggestion_id, first.suggestion_id);
            }
            SuggestionDecision::Quiet { reason } => panic!("{reason}"),
        }
        let err = db
            .mark_personal_assist_suggestion_shown(
                &first.account_id,
                &first.suggestion_id,
                "dev-2",
                T0 + 3,
            )
            .expect_err("other device");
        assert!(
            matches!(err, DbError::Conflict { code, .. } if code == ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE)
        );
        assert_eq!(
            table_count(
                &db,
                "SELECT COUNT(*) FROM personal_assist_exposures WHERE account_id = ?1",
                "acct-a"
            ),
            1
        );
    }

    #[test]
    fn concurrent_two_device_claim_on_separate_connections_grants_one() {
        let dir = std::env::temp_dir().join(format!(
            "af-personal-assist-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("desk.db");
        let migrations = crate::test_support::migrations_dir();
        let seed = DeskDb::open(&path, Some(&migrations)).expect("open seed");
        seed_successes(&seed, "acct-a", &["r1", "r2", "r3"], T0);
        let dbs: Vec<DeskDb> = (0..2)
            .map(|_| DeskDb::open(&path, Some(&migrations)).expect("open"))
            .collect();
        let barrier = Arc::new(Barrier::new(dbs.len()));
        let decisions: Vec<SuggestionDecision> = std::thread::scope(|scope| {
            let handles: Vec<_> = dbs
                .iter()
                .enumerate()
                .map(|(i, db)| {
                    let barrier = Arc::clone(&barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        db.evaluate_and_claim_reply_style(
                            "acct-a",
                            &format!("dev-{i}"),
                            "r3",
                            T0 + 1,
                        )
                        .expect("eval")
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("join"))
                .collect()
        });
        let winners = decisions
            .iter()
            .filter(|d| matches!(d, SuggestionDecision::Show { .. }))
            .count();
        assert_eq!(winners, 1, "{decisions:?}");
        assert!(decisions.iter().any(|d| matches!(
            d,
            SuggestionDecision::Quiet { reason } if *reason == NONE_ALREADY_CLAIMED
        )));
        assert_eq!(
            table_count(
                &seed,
                "SELECT COUNT(*) FROM personal_assist_exposures WHERE account_id = ?1",
                "acct-a"
            ),
            1
        );
        drop(dbs);
        drop(seed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn style_examples_are_bounded_and_revoke_removes_every_row() {
        let db = test_db();
        let err = db
            .add_personal_style_example("acct-a", "   ", T0)
            .expect_err("empty");
        assert!(
            matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_EMPTY)
        );
        let too_long = "가".repeat(MAX_STYLE_EXAMPLE_CHARS + 1);
        let err = db
            .add_personal_style_example("acct-a", &too_long, T0)
            .expect_err("long");
        assert!(
            matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_TOO_LONG)
        );
        let max_len = "가".repeat(MAX_STYLE_EXAMPLE_CHARS);
        db.add_personal_style_example("acct-a", &max_len, T0)
            .expect("max length");
        for i in 1..MAX_STYLE_EXAMPLES {
            db.add_personal_style_example(
                "acct-a",
                &format!("좋아요, 목요일 {i}시에 뵐게요!"),
                T0 + i,
            )
            .expect("add");
        }
        let err = db
            .add_personal_style_example("acct-a", "one more", T0 + 100)
            .expect_err("limit");
        assert!(
            matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_LIMIT)
        );
        db.add_personal_style_example("acct-b", "다른 계정 예문", T0)
            .expect("other account");

        let listed = db.list_personal_style_examples("acct-a").expect("list");
        assert_eq!(listed.len() as i64, MAX_STYLE_EXAMPLES);
        db.delete_personal_style_example("acct-a", &listed[0].example_id)
            .expect("delete one");
        let err = db
            .delete_personal_style_example("acct-a", &listed[0].example_id)
            .expect_err("gone");
        assert!(
            matches!(err, DbError::NotFound { code, .. } if code == ERR_STYLE_EXAMPLE_NOT_FOUND)
        );
        let err = db
            .delete_personal_style_example("acct-b", &listed[1].example_id)
            .expect_err("cross account");
        assert!(
            matches!(err, DbError::NotFound { code, .. } if code == ERR_STYLE_EXAMPLE_NOT_FOUND)
        );
        assert!(
            db.personal_style_prompt_examples("acct-a")
                .expect("prompt")
                .is_some_and(|v| v.len() as i64 == MAX_STYLE_EXAMPLES - 1)
        );

        let removed = db
            .revoke_personal_style("acct-a", T0 + 200)
            .expect("revoke");
        assert_eq!(removed as i64, MAX_STYLE_EXAMPLES - 1);
        assert_eq!(
            table_count(
                &db,
                "SELECT COUNT(*) FROM personal_assist_style_examples WHERE account_id = ?1",
                "acct-a"
            ),
            0
        );
        assert!(
            db.list_personal_style_examples("acct-a")
                .expect("list")
                .is_empty()
        );
        assert_eq!(
            db.personal_style_prompt_examples("acct-a").expect("prompt"),
            None
        );
        assert_eq!(
            db.list_personal_style_examples("acct-b")
                .expect("list b")
                .len(),
            1
        );
    }

    #[test]
    fn saved_style_hides_and_invalidates_suggestions() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let s = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        db.add_personal_style_example("acct-a", "목요일 오후 2시에 뵙겠습니다", T0 + 1)
            .expect("add");
        let err = db
            .mark_personal_assist_suggestion_shown(&s.account_id, &s.suggestion_id, "dev-1", T0 + 2)
            .expect_err("invalidated");
        assert!(matches!(err, DbError::Conflict { code, .. } if code == ERR_SUGGESTION_CLOSED));
        seed_successes(&db, "acct-a", &["r4"], T0 + 2 * DAY);
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", T0 + 2 * DAY)
                    .expect("eval")
            ),
            NONE_STYLE_EXISTS
        );
        db.revoke_personal_style("acct-a", T0 + 2 * DAY)
            .expect("revoke");
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", T0 + 2 * DAY)
                .expect("eval"),
        );
    }

    #[test]
    fn unknown_or_unsuccessful_request_never_triggers() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        db.record_personal_assist_signal("acct-a", "rf", "personal_reply", "failed", T0, T0)
            .expect("failed");
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "rf", T0)
                    .expect("eval")
            ),
            NONE_UNKNOWN_REQUEST
        );
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-a", "dev-1", "missing", T0)
                    .expect("eval")
            ),
            NONE_UNKNOWN_REQUEST
        );
        assert_eq!(
            quiet(
                db.evaluate_and_claim_reply_style("acct-b", "dev-1", "r3", T0)
                    .expect("eval")
            ),
            NONE_UNKNOWN_REQUEST
        );
    }

    fn example_rows(db: &DeskDb, account: &str) -> i64 {
        table_count(
            db,
            "SELECT COUNT(*) FROM personal_assist_style_examples WHERE account_id = ?1",
            account,
        )
    }

    #[test]
    fn style_examples_reject_nul_and_control_chars_without_writing() {
        let db = test_db();
        for bad in [
            "\0hello".to_string(),
            "hi\0<hidden>".to_string(),
            format!("ring{}bell", '\u{0007}'),
            format!("csi{}seq", '\u{009B}'),
        ] {
            let err = db
                .add_personal_style_example("acct-a", &bad, T0)
                .expect_err("control char");
            assert!(
                matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_INVALID_CHAR),
                "{bad:?}"
            );
        }
        assert_eq!(example_rows(&db, "acct-a"), 0);
        for ok in ["줄\n바꿈", "탭\t구분", "캐리지\r\n리턴"] {
            let saved = db
                .add_personal_style_example("acct-a", ok, T0)
                .expect("whitespace controls stay allowed");
            assert_eq!(saved.text, ok);
        }
        assert_eq!(example_rows(&db, "acct-a"), 3);
    }

    #[test]
    fn style_examples_reject_secrets_without_writing() {
        let db = test_db();
        for secret in [
            format!("토큰은 ghp_{} 이에요", "a".repeat(30)),
            format!("key AKIA{} 입니다", "A1".repeat(8)),
        ] {
            let err = db
                .add_personal_style_example("acct-a", &secret, T0)
                .expect_err("secret");
            assert!(
                matches!(err, DbError::InvalidInput { code, .. } if code == "secret_detected"),
                "{err:?}"
            );
        }
        assert_eq!(example_rows(&db, "acct-a"), 0);
    }

    #[test]
    fn feedback_and_display_require_the_claimed_account_and_device() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let claim = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("claim"),
        );
        let id = &claim.suggestion_id;
        for (account, device, expected) in [
            ("acct-b", "dev-1", ERR_SUGGESTION_NOT_FOUND),
            ("acct-a", "dev-2", ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE),
        ] {
            let display = db
                .mark_personal_assist_suggestion_shown(account, id, device, T0)
                .expect_err("display denied");
            let feedback = db
                .record_personal_assist_feedback(account, id, device, FeedbackAction::OptOut, T0)
                .expect_err("feedback denied");
            for err in [display, feedback] {
                match err {
                    DbError::NotFound { code, .. } | DbError::Conflict { code, .. } => {
                        assert_eq!(code, expected)
                    }
                    other => panic!("unexpected error {other:?}"),
                }
            }
        }
        assert!(
            !db.personal_assist_reply_style_prefs("acct-a")
                .expect("prefs")
                .opted_out
        );
        db.mark_personal_assist_suggestion_shown("acct-a", id, "dev-1", T0)
            .expect("owner display");
        db.record_personal_assist_feedback("acct-a", id, "dev-1", FeedbackAction::Dismiss, T0)
            .expect("owner feedback");
    }

    #[test]
    fn feedback_on_expired_unshown_reservation_is_gone_and_frees_cap() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let first = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        let after = T0 + EXPOSURE_LEASE_MS;
        for action in [FeedbackAction::Dismiss, FeedbackAction::OptOut] {
            let err = db
                .record_personal_assist_feedback(
                    &first.account_id,
                    &first.suggestion_id,
                    &first.device_id,
                    action,
                    after,
                )
                .expect_err("expired");
            assert!(matches!(err, DbError::Gone { code, .. } if code == ERR_SUGGESTION_EXPIRED));
        }
        let prefs = db
            .personal_assist_reply_style_prefs("acct-a")
            .expect("prefs");
        assert!(!prefs.opted_out);
        assert_eq!(prefs.snoozed_until_ms, None);
        seed_successes(&db, "acct-a", &["r4"], after);
        show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", after)
                .expect("eval"),
        );
    }

    #[test]
    fn suggestion_and_prefs_wire_json_omit_internal_audit_timestamps() {
        let db = test_db();
        seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
        let suggestion = show(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
                .expect("eval"),
        );
        let prefs = db
            .record_personal_assist_feedback(
                &suggestion.account_id,
                &suggestion.suggestion_id,
                &suggestion.device_id,
                FeedbackAction::Dismiss,
                T0 + 1000,
            )
            .expect("dismiss");
        assert_eq!(prefs.updated_at_ms, Some(T0 + 1000));
        let stored_prefs = db
            .personal_assist_reply_style_prefs("acct-a")
            .expect("prefs");
        assert_eq!(stored_prefs.updated_at_ms, Some(T0 + 1000));

        let suggestion_json = serde_json::to_value(&suggestion).expect("serialize suggestion");
        assert!(suggestion_json.get("closedAtMs").is_none());
        let prefs_json = serde_json::to_value(&stored_prefs).expect("serialize prefs");
        assert!(prefs_json.get("updatedAtMs").is_none());
    }
}
