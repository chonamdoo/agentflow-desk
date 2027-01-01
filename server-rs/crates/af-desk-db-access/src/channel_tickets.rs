use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::channel_pairings::{CHANNEL_PROVIDERS, PairedChannelRecord, ct_eq_hex_64};
use af_desk_db_core::DbError;
use af_desk_db_core::is_skill_script_action;
use af_desk_db_core::{
    append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx,
};

pub const DEFAULT_CHANNEL_TICKET_TTL_MS: i64 = 15 * 60_000;
pub const DEFAULT_BOT_TICKET_TTL_MS: i64 = 5 * 60_000;
const WEBHOOK_DEDUP_PREFIX: &str = "webhook_dedup:";
const WEBHOOK_DEDUP_UPPER: &str = "webhook_dedup;";
const MAX_WEBHOOK_DEDUP_ENTRIES: i64 = 4_096;
const CHANNEL_TICKET_DELIVERY_PREFIX: &str = "channel_ticket_delivery:";
const CHANNEL_TICKET_CONNECTOR_PREFIX: &str = "channel_ticket_connector:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedChannelTicketDelivery {
    pub ticket: ChannelActionTicketRecord,
    pub connector_id: String,
    pub delivery_attempt_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelActionTicketRecord {
    pub action_id: String,
    pub record_id: String,
    pub provider: String,
    pub channel_id: String,
    pub project: String,
    pub run: String,
    pub action_key: String,
    pub op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_key: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub consumed_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateChannelTicketInput {
    pub record_id: String,
    pub provider: String,
    pub channel_id: String,
    pub project: String,
    pub run: String,
    pub action_key: String,
    pub op: String,
    pub choice_index: Option<u32>,
    pub choice_key: Option<String>,
    pub ttl_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct IssueBotActionTicketInput {
    pub approval_id: String,
    pub action: String,
    pub payload_sha256: String,
    pub policy_epoch: i64,
    pub channel: String,
    pub device_binding: String,
    pub nonce: String,
    pub mac: String,
    pub ttl_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct AnswerNeedsYouRunInput {
    pub bot_id: String,
    pub run_id: String,
    pub selected_option: String,
    pub approval_id: Option<String>,
    pub payload_sha256: Option<String>,
    pub policy_epoch: Option<i64>,
    pub actor: String,
}

#[derive(Debug, Clone, Copy)]
pub struct RecordSignedWebhookDeliveryInput<'a> {
    pub provider: &'a str,
    pub connector_id: &'a str,
    pub envelope_digest: &'a str,
    pub body_digest: &'a str,
    pub explicit_delivery_id: Option<&'a str>,
    pub body_event_id: Option<&'a str>,
    pub ttl_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotActionTicketRecord {
    pub ticket_id: String,
    pub card_id: String,
    pub approval_id: String,
    pub action: String,
    pub payload_sha256: String,
    pub bot_id: String,
    pub policy_epoch: i64,
    pub channel: String,
    pub device_binding: String,
    pub exp: i64,
    pub nonce: String,
    pub mac: String,
    pub status: String,
    pub consumed_at: Option<i64>,
}

fn format_iso(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn record_signed_webhook_delivery_on_tx(
    tx: &rusqlite::Connection,
    input: RecordSignedWebhookDeliveryInput<'_>,
    now_ms: i64,
) -> Result<(bool, String), DbError> {
    record_signed_webhook_delivery_for_scope_on_tx(tx, input, input.connector_id, now_ms)
}

fn webhook_dedup_check_keys(
    input: &RecordSignedWebhookDeliveryInput<'_>,
    dedup_scope: &str,
) -> Vec<String> {
    let provider = input.provider;
    let key = |kind: &str, digest: &str| {
        format!("{WEBHOOK_DEDUP_PREFIX}{provider}:{dedup_scope}:{kind}:{digest}")
    };
    let mut keys = vec![key("env", input.envelope_digest)];
    if let Some(id) = input.explicit_delivery_id {
        keys.push(key("id", &sha256_lower_hex(id.as_bytes())));
        keys.push(key("nohdr", input.body_digest));
    } else {
        keys.push(key("body", input.body_digest));
        if let Some(id) = input.body_event_id {
            keys.push(key("bodyid", &sha256_lower_hex(id.as_bytes())));
        }
    }
    keys
}

pub fn record_signed_webhook_delivery_for_scope_on_tx(
    tx: &rusqlite::Connection,
    input: RecordSignedWebhookDeliveryInput<'_>,
    dedup_scope: &str,
    now_ms: i64,
) -> Result<(bool, String), DbError> {
    let RecordSignedWebhookDeliveryInput {
        provider,
        connector_id,
        envelope_digest,
        body_digest,
        explicit_delivery_id,
        body_event_id,
        ttl_ms,
    } = input;
    let expires_at = now_ms + ttl_ms.max(60_000);
    let env_key = format!("{WEBHOOK_DEDUP_PREFIX}{provider}:{dedup_scope}:env:{envelope_digest}");
    let body_key = format!("{WEBHOOK_DEDUP_PREFIX}{provider}:{dedup_scope}:body:{body_digest}");
    let nohdr_body_key =
        format!("{WEBHOOK_DEDUP_PREFIX}{provider}:{dedup_scope}:nohdr:{body_digest}");
    let id_key = explicit_delivery_id.map(|deliv| {
        let digest = sha256_lower_hex(deliv.as_bytes());
        format!("{WEBHOOK_DEDUP_PREFIX}{provider}:{dedup_scope}:id:{digest}")
    });
    let body_id_key = body_event_id.map(|body_id| {
        let digest = sha256_lower_hex(body_id.as_bytes());
        format!("{WEBHOOK_DEDUP_PREFIX}{provider}:{dedup_scope}:bodyid:{digest}")
    });

    let check_keys = webhook_dedup_check_keys(&input, dedup_scope);

    let mut primary_keys = Vec::with_capacity(2);
    primary_keys.push(env_key);
    if let Some(ref k) = id_key {
        primary_keys.push(k.clone());
    }

    let mut secondary_keys = Vec::with_capacity(3);
    secondary_keys.push(body_key);
    if id_key.is_none() {
        secondary_keys.push(nohdr_body_key);
    }
    if let Some(k) = body_id_key {
        secondary_keys.push(k);
    }

    let reported_delivery_id = explicit_delivery_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(envelope_digest)
        .to_string();

    tx.execute(
        "DELETE FROM desk_flags \
         WHERE key >= ?1 AND key < ?2 AND CAST(value AS INTEGER) <= ?3",
        params![WEBHOOK_DEDUP_PREFIX, WEBHOOK_DEDUP_UPPER, now_ms],
    )?;
    for key in &check_keys {
        let existing: Option<String> = tx
            .query_row(
                "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Ok((false, reported_delivery_id));
        }
    }
    let active_events: i64 = tx.query_row(
        "SELECT COUNT(*) FROM desk_flags \
         WHERE key >= ?1 AND key < ?2 AND key LIKE '%:env:%'",
        params![WEBHOOK_DEDUP_PREFIX, WEBHOOK_DEDUP_UPPER],
        |r| r.get(0),
    )?;
    if active_events >= MAX_WEBHOOK_DEDUP_ENTRIES {
        return Err(DbError::Conflict {
            code: "webhook_dedup_capacity_exceeded",
            message: "Signed webhook deduplication window is at capacity".to_string(),
        });
    }
    let exp_str = expires_at.to_string();
    for key in &primary_keys {
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
            params![key, &exp_str, now_ms],
        )?;
        if inserted != 1 {
            return Ok((false, reported_delivery_id));
        }
    }
    for key in &secondary_keys {
        tx.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, &exp_str, now_ms],
        )?;
    }
    append_event_on_conn(
        tx,
        None,
        "webhook.verified",
        &json!({
            "provider": provider,
            "connectorId": connector_id,
            "deliveryId": reported_delivery_id,
        }),
    )?;
    Ok((true, reported_delivery_id))
}

fn ensure_pairing_record_active_on_tx(
    tx: &rusqlite::Connection,
    record_id: &str,
    now_dt: DateTime<Utc>,
    require_existing: bool,
) -> Result<(), DbError> {
    let row: Option<(Option<String>, String)> = tx
        .query_row(
            "SELECT revoked_at, expires_at FROM channel_pairings \
             WHERE id = ?1 OR pairing_id = ?1 LIMIT 1",
            [record_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((revoked_at, expires_at)) = row else {
        if require_existing {
            return Err(DbError::Conflict {
                code: "pairing_not_found",
                message: "Channel pairing record not found".to_string(),
            });
        }
        return Ok(());
    };
    if revoked_at.is_some() {
        return Err(DbError::Conflict {
            code: "pairing_revoked",
            message: "Channel pairing has been revoked".to_string(),
        });
    }
    let expired = DateTime::parse_from_rfc3339(&expires_at)
        .map(|dt| dt.with_timezone(&Utc) <= now_dt)
        .unwrap_or(true);
    if expired {
        return Err(DbError::Conflict {
            code: "pairing_expired",
            message: "Channel pairing has expired".to_string(),
        });
    }
    Ok(())
}

fn resolve_ticket_connector_on_tx(
    tx: &rusqlite::Connection,
    provider: &str,
    explicit_connector_id: Option<&str>,
) -> Result<Option<String>, DbError> {
    let resolved = if let Some(raw) = explicit_connector_id
        && !raw.trim().is_empty()
    {
        let cid = raw.trim();
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT kind, state FROM external_connectors WHERE id = ?1 LIMIT 1",
                [cid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((kind, state)) = row else {
            return Err(DbError::NotFound {
                code: "connector_not_found",
                message: format!("Connector '{cid}' not found"),
            });
        };
        if !kind.eq_ignore_ascii_case(provider) {
            return Err(DbError::Conflict {
                code: "ticket_connector_mismatch",
                message: "Requested connector does not match ticket provider".to_string(),
            });
        }
        if state == "paused" {
            return Err(DbError::Conflict {
                code: "connector_paused",
                message: "Connector is paused and cannot issue delivery tickets".to_string(),
            });
        }
        Some(cid.to_string())
    } else {
        let mut stmt = tx.prepare(
            "SELECT id FROM external_connectors \
             WHERE id = ?1 OR LOWER(kind) = LOWER(?1) \
             ORDER BY CASE WHEN id = ?1 THEN 0 ELSE 1 END, id ASC",
        )?;
        let ids: Vec<String> = stmt
            .query_map([provider], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            None
        } else if ids[0].eq_ignore_ascii_case(provider) || ids.len() == 1 {
            Some(ids[0].clone())
        } else {
            return Err(DbError::Conflict {
                code: "ambiguous_connector",
                message: "Multiple connectors exist for provider; specify connectorId".to_string(),
            });
        }
    };
    if let Some(ref cid) = resolved
        && crate::personal_connections::is_personal_connector_on_conn(tx, cid)?
    {
        return Err(DbError::Conflict {
            code: "personal_action_approval_required",
            message: "Personal connectors must use the unified /api/personal-connections/actions approval path".to_string(),
        });
    }
    Ok(resolved)
}

fn parse_delivery_claim_state(raw: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<Value>(raw)
        && let Some(st) = parsed.get("state").and_then(Value::as_str)
    {
        return st.to_string();
    }
    raw.to_string()
}

fn ensure_connector_exists_on_tx(
    tx: &rusqlite::Connection,
    connector_id: &str,
) -> Result<(), DbError> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM external_connectors WHERE id = ?1)",
        [connector_id],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(());
    }
    Err(DbError::NotFound {
        code: "connector_not_found",
        message: format!("Connector '{connector_id}' not found"),
    })
}

fn void_pending_outbound_sends_for_bot_connector_on_tx(
    tx: &rusqlite::Connection,
    canonical_bot_id: &str,
    connector_id: &str,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE action_tickets SET status = 'void' \
         WHERE status = 'pending' AND approval_id IN ( \
             SELECT o.approval_id FROM outbound_send_approvals o \
             JOIN bot_approvals b ON b.approval_id = o.approval_id \
             WHERE o.connector_id = ?1 AND b.bot_id = ?2 AND o.status = 'pending' \
         )",
        params![connector_id, canonical_bot_id],
    )?;
    tx.execute(
        "UPDATE bot_approvals SET status = 'void' \
         WHERE bot_id = ?2 AND status IN ('pending', 'approved') AND consumed_at IS NULL \
           AND approval_id IN ( \
               SELECT approval_id FROM outbound_send_approvals \
               WHERE connector_id = ?1 AND status = 'pending' \
           )",
        params![connector_id, canonical_bot_id],
    )?;
    tx.execute(
        "UPDATE outbound_send_approvals SET status = 'void' \
         WHERE connector_id = ?1 AND status = 'pending' \
           AND approval_id IN (SELECT approval_id FROM bot_approvals WHERE bot_id = ?2)",
        params![connector_id, canonical_bot_id],
    )?;
    Ok(())
}

fn normalize_channel_binding_allowlist_atomic(
    bot_id: &str,
    owner_only: bool,
    requires_owner_only: Option<af_desk_db_core::OwnerOnlyReason>,
    allowlist: &Value,
) -> Result<Value, DbError> {
    let mut obj = allowlist
        .as_object()
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_allowlist",
            message: "allowlist must be a JSON object".to_string(),
        })?
        .clone();
    let allowlist_owner_only = match obj.get("ownerOnlyChat") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(v)) => Some(*v),
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_allowlist",
                message: "allowlist.ownerOnlyChat must be a boolean".to_string(),
            });
        }
    };
    if let Some(reason) = requires_owner_only
        && (!owner_only || allowlist_owner_only == Some(false))
    {
        return Err(DbError::ForbiddenForBot {
            code: reason.code(),
            message: format!("{} (botId: {bot_id})", reason.message()),
            bot_id: bot_id.to_string(),
        });
    }
    if let Some(explicit) = allowlist_owner_only
        && explicit != owner_only
    {
        return Err(DbError::InvalidInput {
            code: "invalid_allowlist",
            message: "allowlist.ownerOnlyChat conflicts with ownerOnlyChat".to_string(),
        });
    }
    obj.insert("ownerOnlyChat".to_string(), Value::Bool(owner_only));
    Ok(Value::Object(obj))
}

fn map_channel_ticket_row(r: &Row<'_>) -> rusqlite::Result<ChannelActionTicketRecord> {
    let choice_idx: Option<i64> = r.get(8)?;
    Ok(ChannelActionTicketRecord {
        action_id: r.get(0)?,
        record_id: r.get(1)?,
        provider: r.get(2)?,
        channel_id: r.get(3)?,
        project: r.get(4)?,
        run: r.get(5)?,
        action_key: r.get(6)?,
        op: r.get(7)?,
        choice_index: choice_idx.and_then(|v| u32::try_from(v).ok()),
        choice_key: r.get(9)?,
        created_at: r.get(10)?,
        expires_at: r.get(11)?,
        consumed_at: r.get(12)?,
    })
}

fn map_bot_ticket_row(r: &Row<'_>) -> rusqlite::Result<BotActionTicketRecord> {
    Ok(BotActionTicketRecord {
        ticket_id: r.get(0)?,
        card_id: r.get(1)?,
        approval_id: r.get(2)?,
        action: r.get(3)?,
        payload_sha256: r.get(4)?,
        bot_id: r.get(5)?,
        policy_epoch: r.get(6)?,
        channel: r.get(7)?,
        device_binding: r.get(8)?,
        exp: r.get(9)?,
        nonce: r.get(10)?,
        mac: r.get(11)?,
        status: r.get(12)?,
        consumed_at: r.get(13)?,
    })
}

fn is_improvement_approval_on_conn(conn: &Connection, approval_id: &str) -> Result<bool, DbError> {
    let aid = approval_id.trim();
    if aid.is_empty() {
        return Ok(false);
    }
    if af_protocol::is_improvement_approval_id(aid) {
        return Ok(true);
    }
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'improvement_selection_requests')",
        [],
        |r| r.get(0),
    )?;
    if !has_table {
        return Ok(false);
    }
    let found: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM improvement_selection_requests WHERE approval_id = ?1)",
        [aid],
        |r| r.get(0),
    )?;
    Ok(found)
}

fn is_signoff_or_doc_draft_approval_on_conn(
    conn: &Connection,
    approval_id: &str,
) -> Result<bool, DbError> {
    let aid = approval_id.trim();
    if aid.is_empty() {
        return Ok(false);
    }
    let found: bool = conn.query_row(
        "SELECT EXISTS(\
            SELECT 1 FROM bot_approvals WHERE approval_id = ?1 AND action_class = 'deliverable_signoff' \
            UNION ALL \
            SELECT 1 FROM bot_deliverables WHERE signoff_approval_id = ?1 AND substr(external_effect_ref, 1, 10) = 'doc_draft:'\
         )",
        [aid],
        |r| r.get(0),
    )?;
    Ok(found)
}

impl crate::AccessDb<'_> {
    pub fn list_channel_tickets(&self) -> Result<Vec<ChannelActionTicketRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                        op, choice_index, choice_key, created_at, expires_at, consumed_at \
                 FROM channel_action_tickets \
                 WHERE status != 'revoked' \
                 ORDER BY created_at DESC, action_id ASC",
            )?;
            let rows = stmt
                .query_map([], map_channel_ticket_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_channel_ticket_with_status(
        &self,
        action_id: &str,
    ) -> Result<Option<(ChannelActionTicketRecord, String)>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                        op, choice_index, choice_key, created_at, expires_at, consumed_at, status \
                 FROM channel_action_tickets \
                 WHERE action_id = ?1",
                [action_id],
                |r| {
                    let rec = map_channel_ticket_row(r)?;
                    let status: String = r.get(13)?;
                    Ok((rec, status))
                },
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn create_channel_ticket(
        &self,
        input: &CreateChannelTicketInput,
    ) -> Result<ChannelActionTicketRecord, DbError> {
        self.create_channel_ticket_scoped(input, None, true)
    }

    pub fn create_channel_ticket_scoped(
        &self,
        input: &CreateChannelTicketInput,
        connector_id: Option<&str>,
        require_existing_pairing: bool,
    ) -> Result<ChannelActionTicketRecord, DbError> {
        let provider = input.provider.trim().to_ascii_lowercase();
        if !CHANNEL_PROVIDERS.contains(&provider.as_str()) {
            return Err(DbError::InvalidInput {
                code: "invalid_provider",
                message: format!("Unsupported channel provider '{}'", input.provider),
            });
        }
        let op = input.op.trim().to_ascii_lowercase();
        if !matches!(op.as_str(), "approve" | "decide") {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_op",
                message: "op must be 'approve' or 'decide'".to_string(),
            });
        }
        let record_id = input.record_id.trim();
        let channel_id = input.channel_id.trim();
        let project = input.project.trim();
        let run = input.run.trim();
        let action_key = input.action_key.trim();
        if record_id.is_empty()
            || channel_id.is_empty()
            || project.is_empty()
            || run.is_empty()
            || action_key.is_empty()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_fields",
                message: "recordId, channelId, project, run, and actionKey must be non-empty"
                    .to_string(),
            });
        }

        let now_dt = Utc::now();
        let now_ms = now_millis();
        let ttl = input
            .ttl_ms
            .unwrap_or(DEFAULT_CHANNEL_TICKET_TTL_MS)
            .clamp(5_000, 24 * 60 * 60_000);
        let exp_dt = now_dt + Duration::milliseconds(ttl);
        let created_at = format_iso(now_dt);
        let expires_at = format_iso(exp_dt);
        let action_id = format!("tkt_{}", new_uuid());
        let choice_idx = input.choice_index.map(i64::from);
        let choice_key = input
            .choice_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_pairing_record_active_on_tx(
                    tx,
                    record_id,
                    now_dt,
                    require_existing_pairing,
                )?;
                let bound_connector = resolve_ticket_connector_on_tx(tx, &provider, connector_id)?;
                tx.execute(
                    "INSERT INTO channel_action_tickets \
                     (action_id, record_id, provider, channel_id, project, run, action_key, \
                      op, choice_index, choice_key, status, created_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11, ?12)",
                    params![
                        action_id, record_id, provider, channel_id, project, run, action_key, op,
                        choice_idx, choice_key, created_at, expires_at
                    ],
                )?;
                if let Some(ref cid) = bound_connector {
                    let conn_key = format!("{CHANNEL_TICKET_CONNECTOR_PREFIX}{action_id}");
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![&conn_key, cid, now_ms],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "channel_ticket.created",
                    &json!({
                        "actionId": action_id,
                        "provider": provider,
                        "connectorId": bound_connector,
                        "project": project,
                        "run": run,
                    }),
                )?;
                Ok(ChannelActionTicketRecord {
                    action_id,
                    record_id: record_id.to_string(),
                    provider,
                    channel_id: channel_id.to_string(),
                    project: project.to_string(),
                    run: run.to_string(),
                    action_key: action_key.to_string(),
                    op,
                    choice_index: input.choice_index,
                    choice_key,
                    created_at,
                    expires_at,
                    consumed_at: None,
                })
            })
        })
    }

    pub fn get_channel_ticket_bound_connector(
        &self,
        action_id: &str,
    ) -> Result<Option<String>, DbError> {
        let key = format!("{CHANNEL_TICKET_CONNECTOR_PREFIX}{action_id}");
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                [&key],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn get_channel_ticket_delivery_receipt(
        &self,
        action_id: &str,
    ) -> Result<Option<Value>, DbError> {
        let key = format!("{CHANNEL_TICKET_DELIVERY_PREFIX}{action_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw.map(|s| {
                serde_json::from_str::<Value>(&s).unwrap_or_else(|_| json!({ "state": s }))
            }))
        })
    }

    pub fn consume_channel_ticket(
        &self,
        action_id: &str,
    ) -> Result<ChannelActionTicketRecord, DbError> {
        let now_dt = Utc::now();
        let now_iso = format_iso(now_dt);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String, String, Option<String>)> = tx
                    .query_row(
                        "SELECT record_id, status, expires_at, revoked_at FROM channel_action_tickets WHERE action_id = ?1",
                        [action_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((record_id, status, expires_at, revoked_at)) = existing else {
                    return Err(DbError::NotFound {
                        code: "ticket_not_found",
                        message: "Channel action ticket not found".to_string(),
                    });
                };
                if status == "revoked" || revoked_at.is_some() {
                    let message = match revoked_at {
                        Some(at) if !at.trim().is_empty() => {
                            format!("Channel action ticket was revoked at {at}")
                        }
                        _ => "Channel action ticket has been revoked".to_string(),
                    };
                    return Err(DbError::Conflict {
                        code: "ticket_revoked",
                        message,
                    });
                }
                if status != "pending" {
                    return Err(DbError::Conflict {
                        code: "ticket_already_consumed",
                        message: format!("Ticket is already {status}"),
                    });
                }
                if DateTime::parse_from_rfc3339(&expires_at)
                    .map(|dt| dt.with_timezone(&Utc) <= now_dt)
                    .unwrap_or(true)
                {
                    return Err(DbError::Conflict {
                        code: "ticket_expired",
                        message: "Channel action ticket has expired".to_string(),
                    });
                }
                ensure_pairing_record_active_on_tx(tx, &record_id, now_dt, false)?;
                tx.execute(
                    "UPDATE channel_action_tickets \
                     SET status = 'consumed', consumed_at = ?2 \
                     WHERE action_id = ?1 AND status = 'pending'",
                    params![action_id, now_iso],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "channel_ticket.consumed",
                    &json!({ "actionId": action_id }),
                )?;
                tx.query_row(
                    "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                            op, choice_index, choice_key, created_at, expires_at, consumed_at \
                     FROM channel_action_tickets WHERE action_id = ?1",
                    [action_id],
                    map_channel_ticket_row,
                )
                .map_err(Into::into)
            })
        })
    }

    pub fn revoke_channel_ticket(&self, action_id: &str) -> Result<bool, DbError> {
        let now_iso = format_iso(Utc::now());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE channel_action_tickets \
                     SET status = 'revoked', revoked_at = ?2 \
                     WHERE action_id = ?1 AND status != 'revoked'",
                    params![action_id, now_iso],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "channel_ticket.revoked",
                        &json!({ "actionId": action_id }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn find_active_channel_pairing(
        &self,
        provider: &str,
        sender_id: &str,
    ) -> Result<Option<PairedChannelRecord>, DbError> {
        let list = self.list_channel_pairings()?;
        let now_dt = Utc::now();
        let prov_norm = provider.trim().to_ascii_lowercase();
        let sender_norm = sender_id.trim();
        let matched = list.pairings.into_iter().find(|p| {
            p.provider.eq_ignore_ascii_case(&prov_norm)
                && p.sender_id == sender_norm
                && p.revoked_at.is_none()
                && DateTime::parse_from_rfc3339(&p.expires_at)
                    .map(|dt| dt.with_timezone(&Utc) > now_dt)
                    .unwrap_or(false)
        });
        Ok(matched)
    }

    pub fn claim_channel_ticket_delivery(
        &self,
        action_id: &str,
        provider: &str,
        connector_id: &str,
    ) -> Result<ClaimedChannelTicketDelivery, DbError> {
        let now_dt = Utc::now();
        let now_ms = now_millis();
        let flag_key = format!("{CHANNEL_TICKET_DELIVERY_PREFIX}{action_id}");
        let conn_key = format!("{CHANNEL_TICKET_CONNECTOR_PREFIX}{action_id}");
        let attempt_id = format!("dlv_{}", new_uuid());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let estop_raw: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                if estop_raw
                    .as_deref()
                    .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"))
                    .unwrap_or(false)
                {
                    return Err(DbError::Conflict {
                        code: "estop_active",
                        message: "Global E-Stop is active; connector mutations and deliveries are blocked"
                            .to_string(),
                    });
                }
                let row: Option<(ChannelActionTicketRecord, String)> = tx
                    .query_row(
                        "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                                op, choice_index, choice_key, created_at, expires_at, consumed_at, status \
                         FROM channel_action_tickets WHERE action_id = ?1",
                        [action_id],
                        |r| {
                            let rec = map_channel_ticket_row(r)?;
                            let status: String = r.get(13)?;
                            Ok((rec, status))
                        },
                    )
                    .optional()?;
                let Some((ticket, status)) = row else {
                    return Err(DbError::NotFound {
                        code: "ticket_not_found",
                        message: "Channel action ticket not found".to_string(),
                    });
                };
                if status == "revoked" {
                    return Err(DbError::Conflict {
                        code: "ticket_revoked",
                        message: "Channel action ticket has been revoked".to_string(),
                    });
                }
                if status == "consumed" || ticket.consumed_at.is_some() {
                    return Err(DbError::Conflict {
                        code: "ticket_already_consumed",
                        message: "Channel action ticket has already been consumed".to_string(),
                    });
                }
                let expired = DateTime::parse_from_rfc3339(&ticket.expires_at)
                    .map(|dt| dt.with_timezone(&Utc) <= now_dt)
                    .unwrap_or(true);
                if expired {
                    return Err(DbError::Conflict {
                        code: "ticket_expired",
                        message: "Channel action ticket has expired".to_string(),
                    });
                }
                if !ticket.provider.eq_ignore_ascii_case(provider) {
                    return Err(DbError::Conflict {
                        code: "ticket_provider_mismatch",
                        message: "Channel action ticket provider does not match delivery provider"
                            .to_string(),
                    });
                }
                ensure_pairing_record_active_on_tx(tx, &ticket.record_id, now_dt, true)?;

                let bound_cid: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [&conn_key],
                        |r| r.get(0),
                    )
                    .optional()?;
                match bound_cid {
                    Some(bound) if bound != connector_id => {
                        return Err(DbError::Conflict {
                            code: "ticket_connector_mismatch",
                            message: "Channel action ticket is bound to a different connector"
                                .to_string(),
                        });
                    }
                    None if !connector_id.eq_ignore_ascii_case(provider) => {
                        return Err(DbError::Conflict {
                            code: "ticket_connector_unbound",
                            message: "Channel action ticket was issued without a bound connector and cannot deliver through a custom connector"
                                .to_string(),
                        });
                    }
                    _ => {}
                }

                let conn_row: Option<(String, String)> = tx
                    .query_row(
                        "SELECT kind, state FROM external_connectors WHERE id = ?1 LIMIT 1",
                        [connector_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((conn_kind, conn_state)) = conn_row else {
                    return Err(DbError::NotFound {
                        code: "connector_not_found",
                        message: "No configured connector found for provider".to_string(),
                    });
                };
                if !conn_kind.eq_ignore_ascii_case(provider) {
                    return Err(DbError::Conflict {
                        code: "ticket_connector_mismatch",
                        message: "Target connector kind does not match ticket provider".to_string(),
                    });
                }
                if conn_state == "paused" {
                    return Err(DbError::Conflict {
                        code: "connector_paused",
                        message: "Connector is paused and cannot deliver outbound messages"
                            .to_string(),
                    });
                }

                let existing_claim: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [&flag_key],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(raw_claim) = existing_claim {
                    let claim_state = parse_delivery_claim_state(&raw_claim);
                    return Err(match claim_state.as_str() {
                        "delivered" => DbError::Conflict {
                            code: "ticket_already_delivered",
                            message: "Channel action ticket has already been delivered".to_string(),
                        },
                        "failed" => DbError::Conflict {
                            code: "ticket_delivery_failed",
                            message: "Channel action ticket delivery failed before external dispatch; issue a new ticket to retry"
                                .to_string(),
                        },
                        _ => DbError::Conflict {
                            code: "ticket_delivery_indeterminate",
                            message: "Channel action ticket delivery outcome is indeterminate; inspect delivery receipt before deciding next steps"
                                .to_string(),
                        },
                    });
                }
                let claim_receipt = json!({
                    "state": "claimed",
                    "connectorId": connector_id,
                    "deliveryAttemptId": attempt_id,
                    "claimedAt": now_ms,
                })
                .to_string();
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
                    params![&flag_key, &claim_receipt, now_ms],
                )?;
                if inserted != 1 {
                    return Err(DbError::Conflict {
                        code: "ticket_delivery_indeterminate",
                        message: "Channel action ticket delivery outcome is indeterminate"
                            .to_string(),
                    });
                }
                append_event_on_conn(
                    tx,
                    None,
                    "channel_ticket.delivery_claimed",
                    &json!({
                        "actionId": action_id,
                        "connectorId": connector_id,
                        "deliveryAttemptId": attempt_id,
                    }),
                )?;
                Ok(ClaimedChannelTicketDelivery {
                    ticket,
                    connector_id: connector_id.to_string(),
                    delivery_attempt_id: attempt_id,
                })
            })
        })
    }

    pub fn finalize_channel_ticket_delivery(
        &self,
        action_id: &str,
        connector_id: &str,
        delivery_attempt_id: &str,
        final_state: &str,
        external_message_id: Option<&str>,
        error_code: Option<&str>,
    ) -> Result<(), DbError> {
        let now_ms = now_millis();
        let flag_key = format!("{CHANNEL_TICKET_DELIVERY_PREFIX}{action_id}");
        let (state, event_type) = match final_state {
            "delivered" => ("delivered", "channel_ticket.delivered"),
            "failed" => ("failed", "channel_ticket.delivery_failed"),
            _ => ("indeterminate", "channel_ticket.delivery_indeterminate"),
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let claimed_at: Option<i64> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [&flag_key],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .and_then(|v| v.get("claimedAt").and_then(Value::as_i64));
                let receipt = json!({
                    "state": state,
                    "connectorId": connector_id,
                    "deliveryAttemptId": delivery_attempt_id,
                    "claimedAt": claimed_at,
                    "externalMessageId": external_message_id,
                    "errorCode": error_code,
                    "finalizedAt": now_ms,
                })
                .to_string();
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![&flag_key, &receipt, now_ms],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    event_type,
                    &json!({
                        "actionId": action_id,
                        "connectorId": connector_id,
                        "deliveryAttemptId": delivery_attempt_id,
                        "externalMessageId": external_message_id,
                        "errorCode": error_code,
                    }),
                )?;
                Ok(())
            })
        })
    }

    pub fn signed_webhook_delivery_seen(
        &self,
        input: RecordSignedWebhookDeliveryInput<'_>,
        dedup_scope: &str,
        now_ms: i64,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            for key in webhook_dedup_check_keys(&input, dedup_scope) {
                let seen: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM desk_flags \
                     WHERE key = ?1 AND CAST(value AS INTEGER) > ?2)",
                    params![key, now_ms],
                    |r| r.get(0),
                )?;
                if seen {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn record_signed_webhook_delivery(
        &self,
        input: RecordSignedWebhookDeliveryInput<'_>,
    ) -> Result<bool, DbError> {
        let now_ms = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                record_signed_webhook_delivery_on_tx(tx, input, now_ms)
                    .map(|(inserted, _)| inserted)
            })
        })
    }

    pub fn delete_connector_atomic(
        &self,
        connector_id: &str,
        provider_hint: Option<&str>,
    ) -> Result<bool, DbError> {
        let now_iso = format_iso(Utc::now());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let stored_kind: Option<String> = tx
                    .query_row(
                        "SELECT kind FROM external_connectors WHERE id = ?1 LIMIT 1",
                        [connector_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(kind) = stored_kind else {
                    return Ok(false);
                };
                crate::personal_connections::verify_connector_owner(tx, connector_id)?;
                let resolved_provider = if kind.trim().is_empty() {
                    provider_hint.unwrap_or("")
                } else {
                    kind.as_str()
                };

                tx.execute(
                    "UPDATE action_tickets SET status = 'void' \
                     WHERE status = 'pending' AND approval_id IN ( \
                         SELECT approval_id FROM outbound_send_approvals \
                         WHERE connector_id = ?1 AND status = 'pending' \
                     )",
                    [connector_id],
                )?;
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' \
                     WHERE status IN ('pending', 'approved') AND consumed_at IS NULL \
                       AND approval_id IN ( \
                           SELECT approval_id FROM outbound_send_approvals \
                           WHERE connector_id = ?1 AND status = 'pending' \
                       )",
                    [connector_id],
                )?;
                tx.execute(
                    "UPDATE outbound_send_approvals SET status = 'void' \
                     WHERE connector_id = ?1 AND status = 'pending'",
                    [connector_id],
                )?;
                tx.execute(
                    "UPDATE channel_action_tickets \
                     SET status = 'revoked', revoked_at = ?1 \
                     WHERE status = 'pending' AND EXISTS ( \
                         SELECT 1 FROM desk_flags f \
                         WHERE f.key = ?2 || channel_action_tickets.action_id \
                           AND f.value = ?3 \
                     )",
                    params![&now_iso, CHANNEL_TICKET_CONNECTOR_PREFIX, connector_id],
                )?;
                tx.execute(
                    "DELETE FROM bot_channel_bindings WHERE connector_id = ?1",
                    [connector_id],
                )?;
                let deleted = tx.execute(
                    "DELETE FROM external_connectors WHERE id = ?1",
                    [connector_id],
                )?;
                if deleted == 0 {
                    return Ok(false);
                }
                let remaining_same_kind: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM external_connectors WHERE LOWER(kind) = LOWER(?1)",
                    [resolved_provider],
                    |r| r.get(0),
                )?;
                if remaining_same_kind == 0 {
                    tx.execute(
                        "UPDATE channel_action_tickets \
                         SET status = 'revoked', revoked_at = ?1 \
                         WHERE LOWER(provider) = LOWER(?2) AND status = 'pending' \
                           AND NOT EXISTS ( \
                               SELECT 1 FROM desk_flags f \
                               WHERE f.key = ?3 || channel_action_tickets.action_id \
                           )",
                        params![&now_iso, resolved_provider, CHANNEL_TICKET_CONNECTOR_PREFIX],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "connector.deleted",
                    &json!({ "id": connector_id }),
                )?;
                Ok(true)
            })
        })
    }

    pub fn upsert_bot_channel_binding_atomic(
        &self,
        bot_id: &str,
        connector_id: &str,
        mode: &str,
        owner_only: bool,
        allowlist: &Value,
        resolvers: (
            impl FnOnce(&Connection, &str) -> Result<Value, DbError>,
            impl FnOnce(
                &Connection,
                Option<&std::path::Path>,
                &str,
            ) -> Result<Option<af_desk_db_core::OwnerOnlyReason>, DbError>,
        ),
    ) -> Result<(String, Value), DbError> {
        let (get_bot, owner_only_reason) = resolvers;
        let checked_mode = match mode {
            "read_only" | "draft_only" | "owner_chat" | "send_with_approval" => mode,
            _ => "read_only",
        };
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot(tx, bot_id)?;
                let canonical = bot["botId"].as_str().unwrap_or(bot_id).to_string();
                let requires_owner_only = owner_only_reason(tx, self.data_dir(), &canonical)?;
                let normalized_allowlist = normalize_channel_binding_allowlist_atomic(
                    &canonical,
                    owner_only,
                    requires_owner_only,
                    allowlist,
                )?;
                ensure_connector_exists_on_tx(tx, connector_id)?;
                let allow_json = serde_json::to_string(&normalized_allowlist)?;
                tx.execute(
                    "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
                     ON CONFLICT(bot_id, connector_id) DO UPDATE SET mode = excluded.mode, \
                     owner_only_chat = excluded.owner_only_chat, allowlist_json = excluded.allowlist_json, updated_at = excluded.updated_at",
                    params![
                        canonical,
                        connector_id,
                        checked_mode,
                        i64::from(owner_only),
                        allow_json,
                        now
                    ],
                )?;
                if !matches!(checked_mode, "send_with_approval" | "owner_chat") {
                    void_pending_outbound_sends_for_bot_connector_on_tx(tx, &canonical, connector_id)?;
                }
                crate::telegram_receive::note_bot_bound_on_tx(tx, connector_id, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.channel_binding.updated",
                    &json!({
                        "botId": canonical,
                        "connectorId": connector_id,
                        "mode": checked_mode,
                    }),
                )?;
                let base = json!({
                    "botId": canonical,
                    "connectorId": connector_id,
                    "mode": checked_mode,
                    "ownerOnlyChat": owner_only,
                    "allowlist": normalized_allowlist,
                    "updatedAt": now
                });
                Ok((canonical, base))
            })
        })
    }

    pub fn delete_bot_channel_binding_atomic(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let canonical: String = tx
                    .query_row(
                        "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 \
                         ORDER BY bot_id = ?1 DESC LIMIT 1",
                        [bot_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or_else(|| bot_id.to_string());
                let changed = tx.execute(
                    "DELETE FROM bot_channel_bindings WHERE bot_id = ?1 AND connector_id = ?2",
                    params![&canonical, connector_id],
                )?;
                if changed == 0 {
                    return Ok(false);
                }
                void_pending_outbound_sends_for_bot_connector_on_tx(tx, &canonical, connector_id)?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.channel_binding.deleted",
                    &json!({ "botId": canonical, "connectorId": connector_id }),
                )?;
                Ok(true)
            })
        })
    }

    pub fn verify_bot_connector_send_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            let mode: Option<String> = conn
                .query_row(
                    "SELECT mode FROM bot_channel_bindings WHERE bot_id = ?1 AND connector_id = ?2 LIMIT 1",
                    params![bot_id, connector_id],
                    |r| r.get(0),
                )
                .optional()?;
            match mode.as_deref() {
                Some("send_with_approval" | "owner_chat") => Ok(()),
                Some(other) => Err(DbError::Forbidden {
                    code: "binding_send_forbidden",
                    message: format!(
                        "Bot channel binding mode '{other}' does not allow outbound sends"
                    ),
                }),
                None => Err(DbError::Forbidden {
                    code: "binding_not_found",
                    message: "Bot is not bound to this connector".to_string(),
                }),
            }
        })
    }

    pub fn issue_bot_action_ticket(
        &self,
        input: &IssueBotActionTicketInput,
    ) -> Result<BotActionTicketRecord, DbError> {
        if !matches!(input.action.as_str(), "approve" | "deny") {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_action",
                message: "action must be 'approve' or 'deny'".to_string(),
            });
        }
        if !is_lower_hex_64(&input.payload_sha256) {
            return Err(DbError::InvalidInput {
                code: "invalid_payload_sha256",
                message: "payloadSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        if !is_lower_hex_64(&input.mac) {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_mac",
                message: "mac must be 64 lowercase hex characters".to_string(),
            });
        }
        if input.policy_epoch < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_policy_epoch",
                message: "policyEpoch must be >= 1".to_string(),
            });
        }
        let now = now_millis();
        let approval_id = input.approval_id.trim();
        let ttl = input
            .ttl_ms
            .unwrap_or(DEFAULT_BOT_TICKET_TTL_MS)
            .clamp(5_000, 30 * 60_000);
        let exp = now + ttl;
        let ticket_id = format!("btkt_{}", new_uuid());
        let card_id = format!("card:{approval_id}");

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, String, i64, String, i64, String)> = tx
                    .query_row(
                        "SELECT bot_id, payload_sha256, policy_epoch, status, expires_at, action_class \
                         FROM bot_approvals WHERE approval_id = ?1",
                        [approval_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((bot_id, db_sha, db_epoch, db_status, db_exp, action_class)) = row else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Bot approval not found".to_string(),
                    });
                };
                if is_improvement_approval_on_conn(tx, approval_id)? {
                    return Err(DbError::Conflict {
                        code: "improvement_requires_execute",
                        message: "Improvement approvals cannot use action tickets".to_string(),
                    });
                }
                if action_class == "deliverable_signoff"
                    || is_signoff_or_doc_draft_approval_on_conn(tx, approval_id)?
                {
                    return Err(DbError::Conflict {
                        code: "document_draft_requires_execute",
                        message: "Document draft signoff approvals cannot use action tickets"
                            .to_string(),
                    });
                }
                if db_status != "pending" {
                    return Err(DbError::Conflict {
                        code: "approval_not_pending",
                        message: format!("Bot approval is already {db_status}"),
                    });
                }
                if now > db_exp {
                    return Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Bot approval has expired".to_string(),
                    });
                }
                if !ct_eq_hex_64(&db_sha, &input.payload_sha256) {
                    return Err(DbError::Conflict {
                        code: "payload_hash_mismatch",
                        message: "payloadSha256 does not match approval digest".to_string(),
                    });
                }
                if db_epoch != input.policy_epoch {
                    return Err(DbError::Conflict {
                        code: "policy_epoch_mismatch",
                        message: "policyEpoch does not match approval epoch".to_string(),
                    });
                }

                tx.execute(
                    "INSERT INTO action_tickets \
                     (ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                      policy_epoch, channel, device_binding, exp, nonce, mac, status) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'pending')",
                    params![
                        ticket_id,
                        card_id,
                        approval_id,
                        input.action,
                        input.payload_sha256,
                        bot_id,
                        input.policy_epoch,
                        input.channel,
                        input.device_binding,
                        exp,
                        input.nonce,
                        input.mac
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot_ticket.issued",
                    &json!({
                        "ticketId": ticket_id,
                        "approvalId": approval_id,
                        "action": input.action,
                    }),
                )?;
                Ok(BotActionTicketRecord {
                    ticket_id,
                    card_id,
                    approval_id: approval_id.to_string(),
                    action: input.action.clone(),
                    payload_sha256: input.payload_sha256.clone(),
                    bot_id,
                    policy_epoch: input.policy_epoch,
                    channel: input.channel.clone(),
                    device_binding: input.device_binding.clone(),
                    exp,
                    nonce: input.nonce.clone(),
                    mac: input.mac.clone(),
                    status: "pending".to_string(),
                    consumed_at: None,
                })
            })
        })
    }

    pub fn load_bot_action_ticket(
        &self,
        ticket_id: &str,
    ) -> Result<Option<BotActionTicketRecord>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                        policy_epoch, channel, device_binding, exp, nonce, mac, status, consumed_at \
                 FROM action_tickets WHERE ticket_id = ?1",
                [ticket_id],
                map_bot_ticket_row,
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn consume_bot_action_ticket(
        &self,
        ticket_id: &str,
        presented_mac: &str,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let rec = tx
                    .query_row(
                        "SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                                policy_epoch, channel, device_binding, exp, nonce, mac, status, consumed_at \
                         FROM action_tickets WHERE ticket_id = ?1",
                        [ticket_id],
                        map_bot_ticket_row,
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "ticket_not_found",
                        message: "Action ticket not found".to_string(),
                    })?;
                if !ct_eq_hex_64(&rec.mac, presented_mac) {
                    return Err(DbError::Forbidden {
                        code: "invalid_ticket_mac",
                        message: "Action ticket MAC verification failed".to_string(),
                    });
                }
                if rec.device_binding != actor {
                    return Err(DbError::Forbidden {
                        code: "ticket_actor_mismatch",
                        message: "Action ticket is bound to a different actor".to_string(),
                    });
                }
                if rec.status != "pending" {
                    return Err(DbError::Conflict {
                        code: "ticket_already_consumed",
                        message: format!("Action ticket is already {}", rec.status),
                    });
                }
                if now > rec.exp {
                    return Err(DbError::Conflict {
                        code: "ticket_expired",
                        message: "Action ticket has expired".to_string(),
                    });
                }

                let appr_row: Option<(String, i64, String, String, String, String)> = tx
                    .query_row(
                        "SELECT status, expires_at, bot_id, run_id, action_id, action_class \
                         FROM bot_approvals WHERE approval_id = ?1",
                        [&rec.approval_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((
                    appr_status,
                    appr_exp,
                    appr_bot_id,
                    appr_run_id,
                    appr_action_id,
                    appr_action_class,
                )) = appr_row
                else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Referenced bot approval not found".to_string(),
                    });
                };
                if is_improvement_approval_on_conn(tx, &rec.approval_id)? {
                    return Err(DbError::Conflict {
                        code: "improvement_requires_execute",
                        message: "Improvement approvals cannot use action tickets".to_string(),
                    });
                }
                if appr_action_class == "deliverable_signoff"
                    || is_signoff_or_doc_draft_approval_on_conn(tx, &rec.approval_id)?
                {
                    return Err(DbError::Conflict {
                        code: "document_draft_requires_execute",
                        message: "Document draft signoff approvals cannot use action tickets"
                            .to_string(),
                    });
                }
                if appr_status != "pending" {
                    return Err(DbError::Conflict {
                        code: "approval_not_pending",
                        message: "Referenced bot approval is no longer pending".to_string(),
                    });
                }
                if now > appr_exp {
                    return Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Referenced bot approval has expired".to_string(),
                    });
                }

                if rec.approval_id.starts_with("pa_appr_") {
                    return Err(DbError::Forbidden {
                        code: "personal_action_approval_required",
                        message:
                            "Personal action approvals must be decided via /api/personal-connections/actions"
                                .to_string(),
                    });
                }
                let next_approval_status = if rec.action == "approve" {
                    "approved"
                } else {
                    "denied"
                };
                let updated_approval = tx.execute(
                    "UPDATE bot_approvals \
                     SET status = ?2, approved_at = ?3, approved_by = ?4, channel = ?5 \
                     WHERE approval_id = ?1 AND status = 'pending' AND payload_sha256 = ?6 \
                       AND policy_epoch = ?7 AND expires_at >= ?8",
                    params![
                        rec.approval_id,
                        next_approval_status,
                        now,
                        actor,
                        rec.channel,
                        rec.payload_sha256,
                        rec.policy_epoch,
                        now
                    ],
                )?;
                if updated_approval == 0 {
                    return Err(DbError::Conflict {
                        code: "approval_not_pending",
                        message: "Referenced bot approval is no longer pending or changed".to_string(),
                    });
                }
                if next_approval_status == "denied" {
                    let _ = tx.execute(
                        "UPDATE outbound_send_approvals SET status = 'rejected' \
                         WHERE approval_id = ?1 AND status = 'pending'",
                        [&rec.approval_id],
                    );
                    let _ = tx.execute(
                        "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?2 \
                         WHERE approval_id = ?1 AND status = 'waiting'",
                        params![&rec.approval_id, now],
                    );
                    if !is_skill_script_action(&appr_action_id) {
                        let cancelled = tx.execute(
                            "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 \
                             WHERE run_id = ?1 AND state IN ('WAITING_APPROVAL', 'NEEDS_YOU')",
                            params![&appr_run_id, now],
                        )?;
                        if cancelled > 0 {
                            tx.execute(
                                "DELETE FROM desk_flags WHERE key = ?1",
                                [format!("routine_run_input:{appr_run_id}")],
                            )?;
                        }
                    }
                }
                let updated_ticket = tx.execute(
                    "UPDATE action_tickets SET status = 'consumed', consumed_at = ?2 \
                     WHERE ticket_id = ?1 AND status = 'pending'",
                    params![ticket_id, now],
                )?;
                if updated_ticket == 0 {
                    return Err(DbError::Conflict {
                        code: "ticket_already_consumed",
                        message: "Action ticket is no longer pending".to_string(),
                    });
                }
                if next_approval_status == "approved" {
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.approval.approved",
                        &json!({
                            "approvalId": rec.approval_id,
                            "botId": appr_bot_id,
                            "runId": appr_run_id,
                            "actionId": appr_action_id,
                            "approvedBy": actor,
                        }),
                    )?;
                } else {
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.approval.denied",
                        &json!({
                            "approvalId": rec.approval_id,
                            "botId": appr_bot_id,
                            "runId": appr_run_id,
                            "actionId": appr_action_id,
                            "actor": actor,
                            "reason": reason.map(str::trim).filter(|s| !s.is_empty()),
                        }),
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot_ticket.dispatched",
                    &json!({
                        "ticketId": ticket_id,
                        "approvalId": rec.approval_id,
                        "action": rec.action,
                        "status": next_approval_status,
                        "reason": reason,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "ticketId": ticket_id,
                    "approvalId": rec.approval_id,
                    "action": rec.action,
                    "status": next_approval_status,
                    "consumedAt": now,
                }))
            })
        })
    }

    pub fn answer_needs_you_bot_run(
        &self,
        input: &AnswerNeedsYouRunInput,
        lookup_options: impl FnOnce(&Connection, &str) -> Result<Vec<String>, DbError>,
    ) -> Result<Value, DbError> {
        let bot_id = input.bot_id.trim();
        let run_id = input.run_id.trim();
        if bot_id.is_empty() || run_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_answer_target",
                message: "botId and runId must be non-empty strings".to_string(),
            });
        }
        let requested_approval_id = input
            .approval_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(aid) = requested_approval_id {
            let owned = self.with_conn(|conn| {
                let owner_bot: Option<String> = conn
                    .query_row(
                        "SELECT bot_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [aid],
                        |r| r.get(0),
                    )
                    .optional()?;
                Ok(owner_bot.as_deref() == Some(bot_id))
            })?;
            if !owned {
                return Err(DbError::Conflict {
                    code: "resume_approval_not_found",
                    message: "Matching resume_run approval not found".to_string(),
                });
            }
        }
        let selected = input.selected_option.trim();
        let is_standard_opt = matches!(selected, "continue" | "cancel");
        if !is_standard_opt {
            let allowed_custom = if selected.is_empty() {
                false
            } else if let Some(aid) = requested_approval_id {
                self.with_conn(|conn| {
                    let opts = lookup_options(conn, aid)?;
                    Ok(opts.iter().any(|opt| opt == selected))
                })?
            } else {
                false
            };
            if !allowed_custom {
                return Err(DbError::InvalidInput {
                    code: "invalid_answer_option",
                    message:
                        "selectedOption must be 'continue', 'cancel', or a listed question option"
                            .to_string(),
                });
            }
        }
        let actor = input.actor.trim();
        let now = now_millis();

        if selected == "cancel" {
            return self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    let changed = tx.execute(
                        "UPDATE bot_runs \
                         SET state = 'CANCELLED', updated_at = ?3, finished_at = ?3 \
                         WHERE run_id = ?1 AND bot_id = ?2 AND state = 'NEEDS_YOU'",
                        params![run_id, bot_id, now],
                    )?;
                    if changed == 0 {
                        return Err(DbError::NotFound {
                            code: "needs_you_run_not_found",
                            message: "No matching NEEDS_YOU bot run found".to_string(),
                        });
                    }
                    let _ = tx.execute(
                        "UPDATE bot_approvals SET status = 'void' \
                         WHERE bot_id = ?1 AND run_id = ?2 AND action_class = 'resume_run' \
                           AND status IN ('pending', 'approved')",
                        params![bot_id, run_id],
                    );
                    let _ = tx.execute(
                        "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?3 \
                         WHERE bot_id = ?1 AND run_id = ?2 AND status = 'waiting'",
                        params![bot_id, run_id, now],
                    );
                    append_event_on_conn(
                        tx,
                        None,
                        "bot_run.needs_you.cancelled",
                        &json!({
                            "botId": bot_id,
                            "runId": run_id,
                            "actor": actor,
                        }),
                    )?;
                    Ok(json!({
                        "ok": true,
                        "kind": "answer",
                        "runId": run_id,
                        "selectedOption": "cancel",
                        "status": "CANCELLED",
                    }))
                })
            });
        }

        let approval_id = input
            .approval_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::Conflict {
                code: "resume_approval_required",
                message: "Continuing a NEEDS_YOU bot run requires a matching resume_run approval"
                    .to_string(),
            })?;
        let expected_sha = match input
            .payload_sha256
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(sha) => {
                if !is_lower_hex_64(sha) {
                    return Err(DbError::InvalidInput {
                        code: "invalid_payload_sha256",
                        message: "payloadSha256 must be 64 lowercase hex characters".to_string(),
                    });
                }
                Some(sha)
            }
            None => None,
        };
        if let Some(ep) = input.policy_epoch
            && ep < 1
        {
            return Err(DbError::InvalidInput {
                code: "invalid_policy_epoch",
                message: "policyEpoch must be >= 1".to_string(),
            });
        }

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let estop_active = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                    .as_deref()
                    .is_some_and(|v| matches!(v, "1" | "true" | "on"));
                if let Some(reason) =
                    af_protocol::policy::stop_decision(&af_protocol::policy::StopInput {
                        host_mode: af_protocol::HostMode::Normal,
                        estop: estop_active,
                        scope_paused: false,
                        project_paused: false,
                    })
                {
                    return Err(DbError::Forbidden {
                        code: reason.as_str(),
                        message: "Cannot resume bot run while E-Stop is active".to_string(),
                    });
                }

                let run_state: Option<String> = tx
                    .query_row(
                        "SELECT state FROM bot_runs WHERE run_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![run_id, bot_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if run_state.as_deref() != Some("NEEDS_YOU") {
                    return Err(DbError::NotFound {
                        code: "needs_you_run_not_found",
                        message: "No matching NEEDS_YOU bot run found".to_string(),
                    });
                }

                let bot_row: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((bot_state, live_epoch)) = bot_row else {
                    return Err(DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {bot_id} not found"),
                    });
                };
                if bot_state != "active" {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {bot_id} is not active (state={bot_state})"),
                    });
                }

                struct ResumeApprovalRow {
                    bot_id: String,
                    run_id: String,
                    action_class: String,
                    payload_sha256: String,
                    policy_epoch: i64,
                    status: String,
                    expires_at: i64,
                    consumed_at: Option<i64>,
                }

                let appr_row: Option<ResumeApprovalRow> = tx
                    .query_row(
                        "SELECT bot_id, run_id, action_class, payload_sha256, policy_epoch, \
                                status, expires_at, consumed_at \
                         FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [approval_id],
                        |r| {
                            Ok(ResumeApprovalRow {
                                bot_id: r.get(0)?,
                                run_id: r.get(1)?,
                                action_class: r.get(2)?,
                                payload_sha256: r.get(3)?,
                                policy_epoch: r.get(4)?,
                                status: r.get(5)?,
                                expires_at: r.get(6)?,
                                consumed_at: r.get(7)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(ResumeApprovalRow {
                    bot_id: row_bot_id,
                    run_id: row_run_id,
                    action_class: row_action_class,
                    payload_sha256: row_payload_sha,
                    policy_epoch: row_policy_epoch,
                    status: row_status,
                    expires_at: row_expires_at,
                    consumed_at: row_consumed_at,
                }) = appr_row
                else {
                    return Err(DbError::Conflict {
                        code: "resume_approval_not_found",
                        message: "Matching resume_run approval not found".to_string(),
                    });
                };

                if row_bot_id != bot_id {
                    return Err(DbError::Conflict {
                        code: "resume_approval_not_found",
                        message: "Matching resume_run approval not found".to_string(),
                    });
                }
                if row_run_id != run_id {
                    return Err(DbError::Conflict {
                        code: "resume_approval_mismatch",
                        message: "Resume approval does not match requested botId and runId"
                            .to_string(),
                    });
                }
                if row_action_class != "resume_run" {
                    return Err(DbError::Conflict {
                        code: "resume_approval_class_mismatch",
                        message: "Approval actionClass must be 'resume_run' to resume a NEEDS_YOU run"
                            .to_string(),
                    });
                }
                if !matches!(row_status.as_str(), "pending" | "approved")
                    || row_consumed_at.is_some()
                {
                    return Err(DbError::Conflict {
                        code: "resume_approval_not_usable",
                        message: format!("Resume approval is not usable (status={row_status})"),
                    });
                }
                if row_expires_at <= now {
                    return Err(DbError::Conflict {
                        code: "resume_approval_expired",
                        message: "Resume approval has expired".to_string(),
                    });
                }
                if row_policy_epoch != live_epoch {
                    return Err(DbError::Conflict {
                        code: "resume_approval_epoch_mismatch",
                        message: format!(
                            "Resume approval policyEpoch ({row_policy_epoch}) does not match live bot epoch ({live_epoch})"
                        ),
                    });
                }
                if let Some(req_sha) = expected_sha
                    && !ct_eq_hex_64(&row_payload_sha, req_sha)
                {
                    return Err(DbError::Conflict {
                        code: "resume_approval_payload_mismatch",
                        message: "Resume approval payloadSha256 mismatch".to_string(),
                    });
                }
                if let Some(req_epoch) = input.policy_epoch
                    && req_epoch != live_epoch
                {
                    return Err(DbError::Conflict {
                        code: "resume_approval_epoch_mismatch",
                        message: format!(
                            "Requested policyEpoch ({req_epoch}) does not match live bot epoch ({live_epoch})"
                        ),
                    });
                }

                Err(DbError::Conflict {
                    code: "action_unavailable",
                    message: "This run has stopped and cannot continue. Cancel it and ask the bot again."
                        .to_string(),
                })
            })
        })
    }
}
