use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::BotsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::ct_eq_hex_64;
use af_desk_db_core::{new_uuid, now_millis, with_write_tx};

type InstallCommitApprovalRow = (
    String,
    String,
    String,
    i64,
    String,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

type InstallApprovalRow = (
    String,
    String,
    i64,
    String,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

const INSTALL_INTENT_TTL_MS: i64 = 15 * 60 * 1000;
const INSTALL_APPROVAL_TTL_MS: i64 = 10 * 60 * 1000;
const DEFAULT_OWNER_ID: &str = "local";

#[derive(Debug, Clone)]
pub struct UpsertInstallIntentInput {
    pub format: String,
    pub bundle_sha256: String,
    pub preview_sha256: String,
    pub pack_sha256: Option<String>,
    pub pack_json: Option<String>,
    pub loss_report_json: String,
    pub findings_json: String,
    pub has_blockers: bool,
}

#[derive(Debug, Clone)]
pub struct InstallIntentRecord {
    pub intent_id: String,
    pub format: String,
    pub bundle_sha256: String,
    pub preview_sha256: String,
    pub pack_sha256: Option<String>,
    pub pack_json: Option<String>,
    pub has_blockers: bool,
    pub state: String,
}

#[derive(Debug, Clone)]
pub struct CommitPackInstallInput {
    pub intent_id: String,
    pub preview_sha256: String,
    pub approval_id: String,
    pub policy_epoch: i64,
    pub bundle_sha256: String,
    pub pack_sha256: String,
    pub display_name: String,
    pub slug: String,
    pub role: String,
    pub instructions_md: String,
    pub origin_template_id: Option<String>,
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn conflict(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::Conflict {
        code,
        message: msg.into(),
    }
}

fn invalid(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

fn not_found(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::NotFound {
        code,
        message: msg.into(),
    }
}

fn insert_intent_row(
    tx: &rusqlite::Connection,
    input: &UpsertInstallIntentInput,
    expires_at: i64,
    now: i64,
) -> Result<String, DbError> {
    let new_id = format!("intent-{}", new_uuid());
    tx.execute(
        "INSERT INTO p45_install_intents (intent_id, owner_id, format, importer_version, \
         bundle_sha256, preview_sha256, pack_sha256, pack_json, loss_report_json, findings_json, \
         has_blockers, state, expires_at, created_at, updated_at) \
         VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'previewed', ?11, ?12, ?12)",
        params![
            new_id,
            DEFAULT_OWNER_ID,
            input.format,
            input.bundle_sha256,
            input.preview_sha256,
            input.pack_sha256,
            input.pack_json,
            input.loss_report_json,
            input.findings_json,
            i64::from(input.has_blockers),
            expires_at,
            now,
        ],
    )?;
    Ok(new_id)
}

fn live_policy_epoch_on_conn(conn: &rusqlite::Connection) -> Result<i64, DbError> {
    let bot_epoch_delta: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(CASE WHEN policy_epoch > 1 THEN policy_epoch - 1 ELSE 0 END), 0) FROM bots",
            [],
            |r| r.get::<_, i64>(0),
        )?
        .max(0);
    let estop_epoch = crate::write_bots::estop_epoch_on_conn(conn)?.max(0);
    Ok(1i64
        .saturating_add(bot_epoch_delta)
        .saturating_add(estop_epoch))
}

fn ensure_estop_inactive_on_conn(conn: &rusqlite::Connection) -> Result<(), DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if raw
        .as_deref()
        .is_some_and(|v| matches!(v, "1" | "true" | "on"))
    {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "Emergency stop is active; pack install is blocked".to_string(),
        });
    }
    Ok(())
}

fn has_consumed_approval_for_intent(
    conn: &rusqlite::Connection,
    intent_id: &str,
) -> Result<bool, DbError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM owner_install_approvals \
             WHERE intent_id = ?1 AND status = 'consumed' LIMIT 1",
            params![intent_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn provisioned_bot_is_active(
    conn: &rusqlite::Connection,
    bot_id: Option<&str>,
) -> Result<bool, DbError> {
    let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let state: Option<String> = conn
        .query_row(
            "SELECT state FROM bots WHERE bot_id = ?1 LIMIT 1",
            params![bid],
            |r| r.get(0),
        )
        .optional()?;
    Ok(state.is_some_and(|s| !s.eq_ignore_ascii_case("archived")))
}

fn void_open_approvals_for_intent(
    conn: &rusqlite::Connection,
    intent_id: &str,
    except_approval_id: Option<&str>,
) -> Result<(), DbError> {
    match except_approval_id {
        Some(keep_id) => {
            conn.execute(
                "UPDATE owner_install_approvals SET status = 'void' \
                 WHERE intent_id = ?1 AND approval_id != ?2 AND status IN ('pending', 'approved')",
                params![intent_id, keep_id],
            )?;
        }
        None => {
            conn.execute(
                "UPDATE owner_install_approvals SET status = 'void' \
                 WHERE intent_id = ?1 AND status IN ('pending', 'approved')",
                params![intent_id],
            )?;
        }
    }
    Ok(())
}

struct ExistingIntentRow {
    intent_id: String,
    state: String,
    provisioned_bot_id: Option<String>,
    pack_sha256: Option<String>,
    expires_at: i64,
}

struct StoredIntentRow {
    format: String,
    importer_version: i64,
    bundle_sha: String,
    preview_sha: String,
    pack_sha: Option<String>,
    pack_json: Option<String>,
    loss_report_json: String,
    findings_json: String,
    has_blockers: i64,
    state: String,
    approval_id: Option<String>,
    created_at: i64,
    updated_at: i64,
    expires_at: i64,
}

impl BotsDb<'_> {
    pub fn current_policy_epoch(&self) -> Result<i64, DbError> {
        self.with_conn(live_policy_epoch_on_conn)
    }

    pub fn upsert_p45_install_intent(
        &self,
        input: &UpsertInstallIntentInput,
    ) -> Result<InstallIntentRecord, DbError> {
        if !is_lower_hex_64(&input.bundle_sha256) || !is_lower_hex_64(&input.preview_sha256) {
            return Err(invalid(
                "invalid_digest",
                "bundleSha256 and previewSha256 must be 64-char hex",
            ));
        }
        let now = now_millis();
        let expires_at = now + INSTALL_INTENT_TTL_MS;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<ExistingIntentRow> = tx
                    .query_row(
                        "SELECT intent_id, state, provisioned_bot_id, pack_sha256, expires_at \
                         FROM p45_install_intents \
                         WHERE owner_id = ?1 AND bundle_sha256 = ?2 AND preview_sha256 = ?3",
                        params![DEFAULT_OWNER_ID, input.bundle_sha256, input.preview_sha256],
                        |r| {
                            Ok(ExistingIntentRow {
                                intent_id: r.get(0)?,
                                state: r.get(1)?,
                                provisioned_bot_id: r.get(2)?,
                                pack_sha256: r.get(3)?,
                                expires_at: r.get(4)?,
                            })
                        },
                    )
                    .optional()?;
                let (intent_id, state) = match existing {
                    Some(row) if row.state == "previewed" => {
                        if has_consumed_approval_for_intent(tx, &row.intent_id)? {
                            (row.intent_id, "committed".to_string())
                        } else {
                            tx.execute(
                                "UPDATE p45_install_intents SET format = ?1, pack_sha256 = ?2, \
                                 pack_json = ?3, loss_report_json = ?4, findings_json = ?5, \
                                 has_blockers = ?6, expires_at = ?7, updated_at = ?8 WHERE intent_id = ?9",
                                params![
                                    input.format,
                                    input.pack_sha256,
                                    input.pack_json,
                                    input.loss_report_json,
                                    input.findings_json,
                                    i64::from(input.has_blockers),
                                    expires_at,
                                    now,
                                    row.intent_id,
                                ],
                            )?;
                            if input.has_blockers
                                || row.expires_at <= now
                                || row.pack_sha256 != input.pack_sha256
                            {
                                void_open_approvals_for_intent(tx, &row.intent_id, None)?;
                            }
                            (row.intent_id, row.state)
                        }
                    }
                    Some(row) if row.state == "committed" => {
                        if provisioned_bot_is_active(tx, row.provisioned_bot_id.as_deref())? {
                            (row.intent_id, row.state)
                        } else {
                            tx.execute(
                                "DELETE FROM owner_install_approvals WHERE intent_id = ?1",
                                params![row.intent_id],
                            )?;
                            tx.execute(
                                "DELETE FROM p45_install_intents WHERE intent_id = ?1",
                                params![row.intent_id],
                            )?;
                            (
                                insert_intent_row(tx, input, expires_at, now)?,
                                "previewed".to_string(),
                            )
                        }
                    }
                    Some(row) => {
                        tx.execute(
                            "DELETE FROM owner_install_approvals WHERE intent_id = ?1",
                            params![row.intent_id],
                        )?;
                        tx.execute(
                            "DELETE FROM p45_install_intents WHERE intent_id = ?1",
                            params![row.intent_id],
                        )?;
                        (
                            insert_intent_row(tx, input, expires_at, now)?,
                            "previewed".to_string(),
                        )
                    }
                    None => (
                        insert_intent_row(tx, input, expires_at, now)?,
                        "previewed".to_string(),
                    ),
                };
                Ok(InstallIntentRecord {
                    intent_id,
                    format: input.format.clone(),
                    bundle_sha256: input.bundle_sha256.clone(),
                    preview_sha256: input.preview_sha256.clone(),
                    pack_sha256: input.pack_sha256.clone(),
                    pack_json: input.pack_json.clone(),
                    has_blockers: input.has_blockers,
                    state,
                })
            })
        })
    }

    pub fn create_owner_install_approval(
        &self,
        intent_id: &str,
        payload_sha256: &str,
        policy_epoch: Option<i64>,
    ) -> Result<Value, DbError> {
        let tid = intent_id.trim();
        let sha = payload_sha256.trim().to_ascii_lowercase();
        if tid.is_empty() || !is_lower_hex_64(&sha) {
            return Err(invalid(
                "invalid_install_approval",
                "intentId and 64-char hex payloadSha256 are required",
            ));
        }
        let now = now_millis();
        let expires_at = now + INSTALL_APPROVAL_TTL_MS;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_estop_inactive_on_conn(tx)?;
                let row: Option<(String, i64, String, i64)> = tx
                    .query_row(
                        "SELECT preview_sha256, has_blockers, state, expires_at \
                         FROM p45_install_intents WHERE intent_id = ?1",
                        params![tid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((stored_sha, has_blockers, state, exp)) = row else {
                    return Err(not_found(
                        "intent_not_found",
                        format!("Install intent '{tid}' not found"),
                    ));
                };
                if state != "previewed" {
                    return Err(conflict(
                        "intent_not_previewed",
                        format!("Install intent is '{state}'"),
                    ));
                }
                if has_blockers != 0 {
                    return Err(conflict(
                        "intent_has_blockers",
                        "Cannot approve install intent with blockers",
                    ));
                }
                if exp <= now {
                    return Err(conflict(
                        "intent_expired",
                        "Install intent expired; re-run preview",
                    ));
                }
                if !ct_eq_hex_64(&stored_sha, &sha) {
                    return Err(conflict(
                        "payload_sha256_mismatch",
                        "payloadSha256 mismatches previewSha256",
                    ));
                }
                if has_consumed_approval_for_intent(tx, tid)? {
                    return Err(conflict(
                        "intent_not_previewed",
                        "Install intent already finalized",
                    ));
                }
                let live_epoch = live_policy_epoch_on_conn(tx)?;
                let epoch = policy_epoch.unwrap_or(live_epoch);
                if epoch < 1 || epoch != live_epoch {
                    return Err(conflict(
                        "policy_epoch_mismatch",
                        format!(
                            "policyEpoch ({epoch}) mismatches live policy epoch ({live_epoch})"
                        ),
                    ));
                }
                void_open_approvals_for_intent(tx, tid, None)?;
                let aid = format!("appr-install-{}", new_uuid());
                tx.execute(
                    "INSERT INTO owner_install_approvals (approval_id, owner_id, intent_id, \
                     payload_sha256, policy_epoch, status, created_at, expires_at, channel) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6, ?7, 'desk')",
                    params![aid, DEFAULT_OWNER_ID, tid, sha, epoch, now, expires_at],
                )?;
                Ok(json!({ "approval": { "approvalId": aid, "intentId": tid, "policyEpoch": epoch } }))
            })
        })
    }

    pub fn approve_owner_install_approval(
        &self,
        approval_id: &str,
        approved_by: &str,
    ) -> Result<Value, DbError> {
        let aid = approval_id.trim();
        if aid.is_empty() {
            return Err(invalid(
                "invalid_approval_id",
                "approvalId must not be empty",
            ));
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_estop_inactive_on_conn(tx)?;
                let row: Option<InstallApprovalRow> = tx
                    .query_row(
                        "SELECT owner_id, intent_id, policy_epoch, status, created_at, expires_at, \
                                approved_at, consumed_at, approved_by, channel \
                         FROM owner_install_approvals WHERE approval_id = ?1",
                        params![aid],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                                r.get(8)?,
                                r.get(9)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((
                    a_owner,
                    a_intent,
                    a_epoch,
                    status,
                    a_created_at,
                    exp,
                    a_approved_at,
                    a_consumed_at,
                    a_approved_by,
                    a_channel,
                )) = row
                else {
                    return Err(not_found(
                        "approval_not_found",
                        format!("Install approval '{aid}' not found"),
                    ));
                };
                if a_owner != DEFAULT_OWNER_ID {
                    return Err(conflict(
                        "owner_mismatch",
                        "Install approval owner does not match desktop owner",
                    ));
                }
                if a_channel
                    .as_deref()
                    .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
                {
                    return Err(conflict(
                        "email_approval_channel_forbidden",
                        "Install approvals over email channel are forbidden",
                    ));
                }
                if a_created_at > exp {
                    return Err(conflict(
                        "approval_invalid_timestamps",
                        "Install approval timestamps are invalid",
                    ));
                }
                if exp <= now {
                    return Err(conflict("approval_expired", "Install approval has expired"));
                }
                if a_consumed_at.is_some() {
                    return Err(conflict(
                        "approval_already_consumed",
                        "Install approval already consumed",
                    ));
                }
                if a_approved_at.is_some() || a_approved_by.is_some() {
                    return Err(conflict(
                        "approval_not_pending",
                        "Install approval is already approved",
                    ));
                }
                if status != "pending" {
                    return Err(conflict(
                        "approval_not_pending",
                        format!("Install approval is '{status}'"),
                    ));
                }
                let live_epoch = live_policy_epoch_on_conn(tx)?;
                if a_epoch != live_epoch {
                    return Err(conflict(
                        "policy_epoch_mismatch",
                        "policyEpoch mismatches live policy epoch",
                    ));
                }
                let intent_row: Option<(i64, String, i64)> = tx
                    .query_row(
                        "SELECT has_blockers, state, expires_at \
                         FROM p45_install_intents WHERE intent_id = ?1",
                        params![a_intent],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((has_blockers, intent_state, intent_exp)) = intent_row else {
                    return Err(not_found(
                        "intent_not_found",
                        format!("Install intent '{a_intent}' not found"),
                    ));
                };
                if intent_state != "previewed" || has_consumed_approval_for_intent(tx, &a_intent)? {
                    return Err(conflict(
                        "intent_already_finalized",
                        format!("Install intent is '{intent_state}'"),
                    ));
                }
                if has_blockers != 0 {
                    return Err(conflict(
                        "intent_has_blockers",
                        "Cannot approve install intent with blockers",
                    ));
                }
                if intent_exp <= now {
                    return Err(conflict(
                        "intent_expired",
                        "Install intent expired; re-run preview",
                    ));
                }
                let updated = tx.execute(
                    "UPDATE owner_install_approvals SET status = 'approved', approved_at = ?1, approved_by = ?2 \
                     WHERE approval_id = ?3 AND status = 'pending' AND expires_at > ?1",
                    params![now, approved_by, aid],
                )?;
                if updated == 0 {
                    return Err(conflict(
                        "approval_not_pending",
                        "Install approval could not be approved",
                    ));
                }
                Ok(json!({ "approved": true, "approvalId": aid }))
            })
        })
    }

    pub fn commit_owner_install_pack_with_template(
        &self,
        input: &CommitPackInstallInput,
    ) -> Result<(Value, Option<String>), DbError> {
        self.commit_owner_install_pack_checked(input, |_| Ok(()))
    }

    pub fn commit_owner_install_pack_checked(
        &self,
        input: &CommitPackInstallInput,
        validate_routine: impl Fn(&Value) -> Result<(), DbError>,
    ) -> Result<(Value, Option<String>), DbError> {
        let tid = input.intent_id.trim();
        let aid = input.approval_id.trim();
        let prev_sha = input.preview_sha256.trim().to_ascii_lowercase();
        let bdl_sha = input.bundle_sha256.trim().to_ascii_lowercase();
        let pack_sha = input.pack_sha256.trim().to_ascii_lowercase();
        if tid.is_empty()
            || aid.is_empty()
            || !is_lower_hex_64(&prev_sha)
            || !is_lower_hex_64(&bdl_sha)
            || !is_lower_hex_64(&pack_sha)
        {
            return Err(invalid(
                "invalid_pack_commit",
                "intentId, approvalId, and valid digests are required",
            ));
        }
        let now = now_millis();

        let (bot_id, approved_template) = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_estop_inactive_on_conn(tx)?;
                let appr_row: Option<InstallCommitApprovalRow> = tx
                    .query_row(
                        "SELECT owner_id, intent_id, payload_sha256, policy_epoch, status, \
                                created_at, expires_at, approved_at, consumed_at, approved_by, channel \
                         FROM owner_install_approvals WHERE approval_id = ?1",
                        params![aid],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                                r.get(8)?,
                                r.get(9)?,
                                r.get(10)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((
                    a_owner,
                    a_intent,
                    a_sha,
                    a_epoch,
                    a_status,
                    a_created_at,
                    a_exp,
                    a_approved_at,
                    a_consumed_at,
                    a_approved_by,
                    a_channel,
                )) = appr_row
                else {
                    return Err(not_found(
                        "approval_not_found",
                        format!("Install approval '{aid}' not found"),
                    ));
                };
                if a_owner != DEFAULT_OWNER_ID {
                    return Err(conflict(
                        "owner_mismatch",
                        "Install approval owner does not match desktop owner",
                    ));
                }
                if a_channel
                    .as_deref()
                    .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
                {
                    return Err(conflict(
                        "email_approval_channel_forbidden",
                        "Install approvals over email channel are forbidden",
                    ));
                }
                if a_status == "consumed" || a_consumed_at.is_some() {
                    return Err(conflict(
                        "approval_already_consumed",
                        "Install approval already consumed",
                    ));
                }
                if a_status != "approved"
                    || a_approved_at.is_none()
                    || a_approved_by
                        .as_deref()
                        .is_none_or(|by| by.trim().is_empty())
                {
                    return Err(conflict(
                        "approval_not_approved",
                        format!("Install approval must be approved (got '{a_status}')"),
                    ));
                }
                if a_created_at > a_exp {
                    return Err(conflict(
                        "approval_invalid_timestamps",
                        "Install approval timestamps are invalid",
                    ));
                }
                if a_exp <= now {
                    return Err(conflict("approval_expired", "Install approval has expired"));
                }
                if a_intent != tid {
                    return Err(conflict(
                        "intent_mismatch",
                        "approvalId does not match intentId",
                    ));
                }
                let live_epoch = live_policy_epoch_on_conn(tx)?;
                if a_epoch != input.policy_epoch || a_epoch != live_epoch {
                    return Err(conflict(
                        "policy_epoch_mismatch",
                        "policyEpoch mismatches approved or live epoch",
                    ));
                }
                if !ct_eq_hex_64(&a_sha, &prev_sha) {
                    return Err(conflict(
                        "preview_sha256_mismatch",
                        "previewSha256 mismatches approved digest",
                    ));
                }

                let intent_row: Option<StoredIntentRow> = tx
                    .query_row(
                        "SELECT format, importer_version, bundle_sha256, preview_sha256, \
                                pack_sha256, pack_json, loss_report_json, findings_json, \
                                has_blockers, state, approval_id, created_at, updated_at, expires_at \
                         FROM p45_install_intents WHERE intent_id = ?1",
                        params![tid],
                        |r| {
                            Ok(StoredIntentRow {
                                format: r.get(0)?,
                                importer_version: r.get(1)?,
                                bundle_sha: r.get(2)?,
                                preview_sha: r.get(3)?,
                                pack_sha: r.get(4)?,
                                pack_json: r.get(5)?,
                                loss_report_json: r.get(6)?,
                                findings_json: r.get(7)?,
                                has_blockers: r.get(8)?,
                                state: r.get(9)?,
                                approval_id: r.get(10)?,
                                created_at: r.get(11)?,
                                updated_at: r.get(12)?,
                                expires_at: r.get(13)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(intent) = intent_row else {
                    return Err(not_found(
                        "intent_not_found",
                        format!("Install intent '{tid}' not found"),
                    ));
                };
                if intent.state != "previewed" || intent.approval_id.is_some() {
                    return Err(conflict(
                        "intent_already_finalized",
                        format!("Install intent is '{}'", intent.state),
                    ));
                }
                if intent.format.trim().is_empty() || intent.importer_version < 1 {
                    return Err(conflict(
                        "invalid_install_intent_metadata",
                        "Install intent format or importerVersion is invalid",
                    ));
                }
                if intent.created_at > intent.updated_at || intent.created_at > intent.expires_at {
                    return Err(conflict(
                        "intent_invalid_timestamps",
                        "Install intent timestamps are invalid",
                    ));
                }
                if serde_json::from_str::<Value>(&intent.loss_report_json).is_err()
                    || serde_json::from_str::<Value>(&intent.findings_json).is_err()
                {
                    return Err(conflict(
                        "invalid_install_intent_report",
                        "Install intent loss report or findings JSON is invalid",
                    ));
                }
                if intent.has_blockers != 0 {
                    return Err(conflict(
                        "intent_has_blockers",
                        "Cannot commit install intent with blockers",
                    ));
                }
                if intent.expires_at <= now {
                    return Err(conflict("intent_expired", "Install intent has expired"));
                }
                if !ct_eq_hex_64(&intent.preview_sha, &prev_sha)
                    || !ct_eq_hex_64(&intent.bundle_sha, &bdl_sha)
                {
                    return Err(conflict(
                        "bundle_tampered",
                        "Submitted bundle files do not match previewed digest",
                    ));
                }
                let Some(stored_pack_sha) = intent
                    .pack_sha
                    .as_deref()
                    .map(str::trim)
                    .map(str::to_ascii_lowercase)
                    .filter(|s| is_lower_hex_64(s))
                else {
                    return Err(conflict(
                        "pack_sha256_mismatch",
                        "Stored install intent is missing a valid packSha256 digest",
                    ));
                };
                if !ct_eq_hex_64(&stored_pack_sha, &pack_sha) {
                    return Err(conflict(
                        "pack_sha256_mismatch",
                        "Submitted packSha256 does not match previewed pack digest",
                    ));
                }
                if has_consumed_approval_for_intent(tx, tid)? {
                    return Err(conflict(
                        "intent_already_finalized",
                        "Install intent already has a consumed approval",
                    ));
                }
                let consumed = tx.execute(
                    "UPDATE owner_install_approvals SET status = 'consumed', consumed_at = ?1 \
                     WHERE approval_id = ?2 AND status = 'approved' AND expires_at > ?1",
                    params![now, aid],
                )?;
                if consumed == 0 {
                    return Err(conflict(
                        "approval_already_consumed",
                        "Install approval was already consumed",
                    ));
                }
                void_open_approvals_for_intent(tx, tid, Some(aid))?;

                let parsed: Value = intent
                    .pack_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(Value::Null);
                let pick = |key: &str, fallback: &str| {
                    parsed
                        .get(key)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(fallback)
                        .to_string()
                };
                let mut bot_payload = json!({
                    "slug": input.slug,
                    "displayName": pick("title", &input.display_name),
                    "kind": "specialist",
                    "role": pick("summary", &input.role),
                    "instructionsMd": pick("instructionsMd", &input.instructions_md),
                    "autonomyLevel": 0,
                    "writeMode": "read_only",
                    "approvalMode": "ask_every_time",
                    "execTier": 1,
                });
                let approved_template = parsed.get("originTemplateId").and_then(Value::as_str);
                if let Some(origin) = approved_template.or(input.origin_template_id.as_deref())
                    && let Some(obj) = bot_payload.as_object_mut()
                {
                    obj.insert("originTemplateId".to_string(), json!(origin));
                }

                let bot_id =
                    crate::write_bots::create_bot_on_tx(tx, &bot_payload, "desktop_owner:local")?;
                if bot_id.is_empty() {
                    return Err(invalid(
                        "bot_provision_failed",
                        "Provisioned bot did not return botId",
                    ));
                }
                if let Some(routines) = parsed.get("routines").and_then(Value::as_array) {
                    let mut seen_ids = std::collections::HashSet::new();
                    for routine in routines.iter().take(32) {
                        let Some(obj) = routine.as_object() else {
                            continue;
                        };
                        let rid_key = obj
                            .get("routineId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                        if let Some(ref key) = rid_key
                            && !seen_ids.insert(key.clone())
                        {
                            continue;
                        }
                        validate_routine(routine)?;
                        let mut sanitized = obj.clone();
                        sanitized.retain(|k, _| !k.starts_with("precheck"));
                        sanitized.insert("paused".to_string(), json!(true));
                        crate::write_bots::create_bot_routine_on_tx(
                            tx,
                            &bot_id,
                            &Value::Object(sanitized),
                        )?;
                    }
                }
                let committed = tx.execute(
                    "UPDATE p45_install_intents SET state = 'committed', provisioned_bot_id = ?1, \
                     approval_id = ?2, pack_sha256 = ?3, updated_at = ?4 \
                     WHERE intent_id = ?5 AND state = 'previewed'",
                    params![bot_id, aid, pack_sha, now, tid],
                )?;
                if committed == 0 {
                    return Err(conflict(
                        "intent_already_finalized",
                        "Install intent could not be finalized",
                    ));
                }
                Ok((bot_id, approved_template.map(str::to_owned)))
            })
        })?;
        Ok((
            json!({ "status": "committed", "intentId": tid, "botId": bot_id, "packSha256": pack_sha }),
            approved_template,
        ))
    }
}
