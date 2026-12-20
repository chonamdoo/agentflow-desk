use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;

use super::actions::{
    ChannelSendPayload, PersonalActionActor, PersonalActionKind, PersonalActionSummary,
    ProposePersonalActionInput, normalize_action_payload, propose_and_request_approval_on_tx,
    validate_device_scope, validate_slack_target_binding, void_personal_action_on_tx,
};
use super::{chat, denied, missing, owner_binding};
use crate::bot_workflows::personal::WorkflowServer;
use crate::write::{new_uuid, now_millis};
use crate::write_bots::is_estop_on_conn;
use crate::{DbError, DeskDb};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalReplyDraftSummary {
    pub draft_id: String,
    pub owner: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub connection_id: String,
    pub service_kind: String,
    pub account_id: String,
    pub action_kind: String,
    pub state: String,
    pub active_action_id: Option<String>,
    pub target_ref: String,
    pub payload: Option<Value>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct CreatePersonalReplyDraftInput {
    pub owner: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub connection_id: String,
    pub action_kind: PersonalActionKind,
    pub raw_payload: Value,
}

#[derive(Debug, Clone)]
pub struct EditPersonalReplyDraftInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub draft_id: String,
    pub connection_id: Option<String>,
    pub raw_payload: Value,
}

#[derive(Debug, Clone)]
pub struct RequestReplyDraftSendInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub draft_id: String,
    pub device_scope: String,
    pub ttl_ms: Option<i64>,
    pub confirm_repeat: bool,
}

pub(super) fn install_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_connector_reply_drafts (
            draft_id TEXT PRIMARY KEY NOT NULL,
            owner TEXT NOT NULL,
            binding TEXT NOT NULL,
            bot_id TEXT NOT NULL,
            conversation_id TEXT NOT NULL,
            connection_id TEXT NOT NULL,
            service_kind TEXT NOT NULL CHECK(service_kind IN ('gmail','slack')),
            account_id TEXT NOT NULL,
            action_kind TEXT NOT NULL CHECK(action_kind IN ('mail.send','channel.send')),
            state TEXT NOT NULL CHECK(state IN ('draft','approval_pending','sent','cancelled','revoked')),
            active_action_id TEXT,
            target_ref TEXT NOT NULL,
            payload_json TEXT,
            revision INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS personal_connector_reply_drafts_owner_idx
            ON personal_connector_reply_drafts(owner, binding, updated_at);
        CREATE INDEX IF NOT EXISTS personal_connector_reply_drafts_conn_idx
            ON personal_connector_reply_drafts(connection_id, state);
        CREATE TRIGGER IF NOT EXISTS personal_clear_connector_reply_drafts
        AFTER UPDATE OF status ON personal_connections WHEN NEW.status <> 'active'
        BEGIN
            UPDATE personal_connector_reply_drafts
                SET state = 'revoked', active_action_id = NULL, payload_json = NULL,
                    updated_at = (CAST(strftime('%s','now') AS INTEGER) * 1000)
                WHERE connection_id = NEW.id AND state IN ('draft','approval_pending');
        END;",
    )?;
    Ok(())
}

struct LiveDraftScope {
    binding: String,
    service_kind: String,
    account_id: String,
    allowlist_json: Option<String>,
    config_json_nonsecret: Option<String>,
}

fn check_reply_action_kind(action_kind: PersonalActionKind) -> Result<(), DbError> {
    if !matches!(
        action_kind,
        PersonalActionKind::MailSend | PersonalActionKind::ChannelSend
    ) {
        return Err(DbError::InvalidInput {
            code: "invalid_action_kind",
            message: "Reply drafts only support mail.send and channel.send".into(),
        });
    }
    Ok(())
}

fn check_live_draft_permission(
    tx: &Connection,
    owner: &str,
    connection_id: &str,
    bot_id: &str,
    conversation_id: &str,
    action_kind: PersonalActionKind,
) -> Result<LiveDraftScope, DbError> {
    check_reply_action_kind(action_kind)?;
    let binding = owner_binding(tx, owner)?;
    let conn_row: Option<(String, String, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT COALESCE(e.kind, s.kind), c.account, e.allowlist_json, e.config_json_nonsecret \
             FROM personal_connections c \
             LEFT JOIN external_connectors e ON e.id = c.connector AND e.state = 'connected' \
             LEFT JOIN personal_oauth_sources s ON s.connector = c.connector \
                  AND s.owner = c.owner AND s.binding = c.binding \
             WHERE c.id = ?1 AND c.owner = ?2 AND c.binding = ?3 AND c.status = 'active' \
               AND ((e.id IS NOT NULL) <> (s.instance IS NOT NULL))",
            params![connection_id, owner, binding],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((service_kind, account_id, allowlist_json, config_json_nonsecret)) = conn_row else {
        return Err(missing());
    };
    let suspended: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id = ?1)",
        params![connection_id],
        |r| r.get(0),
    )?;
    if suspended {
        return Err(DbError::Conflict {
            code: "account_suspended",
            message: "Personal account is suspended".into(),
        });
    }
    if service_kind != action_kind.service_kind() {
        return Err(DbError::Forbidden {
            code: "personal_read_denied",
            message: "Connection service does not match reply actionKind".into(),
        });
    }
    chat::check_conversation(tx, bot_id, conversation_id)?;

    let has_read: bool = match action_kind {
        PersonalActionKind::MailSend => tx.query_row(
            "SELECT EXISTS( \
                SELECT 1 FROM personal_read_permissions p \
                JOIN bots b ON b.bot_id = p.bot AND b.state = 'active' \
                     AND b.policy_epoch = p.policy_epoch \
                     AND b.binding_generation = p.binding_generation \
                WHERE p.connection_id = ?1 AND p.bot = ?2 \
                  AND p.context_kind = 'direct' AND p.context_id = ?3 \
                  AND p.operation IN ('mail.list', 'mail.read'))",
            params![connection_id, bot_id, conversation_id],
            |r| r.get(0),
        )?,
        PersonalActionKind::ChannelSend => tx.query_row(
            "SELECT EXISTS( \
                SELECT 1 FROM personal_read_permissions p \
                JOIN bots b ON b.bot_id = p.bot AND b.state = 'active' \
                     AND b.policy_epoch = p.policy_epoch \
                     AND b.binding_generation = p.binding_generation \
                WHERE p.connection_id = ?1 AND p.bot = ?2 \
                  AND p.context_kind = 'direct' AND p.context_id = ?3 \
                  AND p.operation = 'channel.history')",
            params![connection_id, bot_id, conversation_id],
            |r| r.get(0),
        )?,
        PersonalActionKind::CalendarCreate => false,
    };

    let has_send: bool = tx.query_row(
        "SELECT EXISTS( \
            SELECT 1 FROM personal_action_permissions p \
            JOIN bots b ON b.bot_id = p.bot AND b.state = 'active' \
                 AND b.policy_epoch = p.policy_epoch \
                 AND b.binding_generation = p.binding_generation \
            WHERE p.connection_id = ?1 AND p.bot = ?2 \
              AND p.conversation_id = ?3 AND p.action_kind = ?4)",
        params![connection_id, bot_id, conversation_id, action_kind.as_str()],
        |r| r.get(0),
    )?;

    if !has_read && !has_send {
        return Err(DbError::Forbidden {
            code: "personal_read_denied",
            message: "Read or send permission for this account and conversation is required".into(),
        });
    }

    Ok(LiveDraftScope {
        binding,
        service_kind,
        account_id,
        allowlist_json,
        config_json_nonsecret,
    })
}

fn validate_draft_target(
    scope: &LiveDraftScope,
    action_kind: PersonalActionKind,
    canonical_value: &Value,
) -> Result<(), DbError> {
    if action_kind == PersonalActionKind::ChannelSend {
        let parsed: ChannelSendPayload =
            serde_json::from_value(canonical_value.clone()).map_err(|_| DbError::InvalidInput {
                code: "invalid_action_payload",
                message: "Invalid channel.send draft payload".into(),
            })?;
        validate_slack_target_binding(
            &scope.account_id,
            scope.allowlist_json.as_deref(),
            scope.config_json_nonsecret.as_deref(),
            &parsed,
            true,
        )?;
    }
    Ok(())
}

struct StoredDraftRow {
    draft_id: String,
    owner: String,
    bot_id: String,
    conversation_id: String,
    connection_id: String,
    service_kind: String,
    account_id: String,
    action_kind: String,
    state: String,
    active_action_id: Option<String>,
    target_ref: String,
    payload_json: Option<String>,
    revision: i64,
    created_at: i64,
    updated_at: i64,
}

impl StoredDraftRow {
    fn to_summary(&self) -> PersonalReplyDraftSummary {
        let payload = if matches!(self.state.as_str(), "draft" | "approval_pending") {
            self.payload_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
        } else {
            None
        };
        PersonalReplyDraftSummary {
            draft_id: self.draft_id.clone(),
            owner: self.owner.clone(),
            bot_id: self.bot_id.clone(),
            conversation_id: self.conversation_id.clone(),
            connection_id: self.connection_id.clone(),
            service_kind: self.service_kind.clone(),
            account_id: self.account_id.clone(),
            action_kind: self.action_kind.clone(),
            state: self.state.clone(),
            active_action_id: self.active_action_id.clone(),
            target_ref: self.target_ref.clone(),
            payload,
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

fn load_draft_row(tx: &Connection, owner: &str, draft_id: &str) -> Result<StoredDraftRow, DbError> {
    let binding = owner_binding(tx, owner)?;
    tx.query_row(
        "SELECT draft_id, owner, bot_id, conversation_id, connection_id, service_kind, \
                account_id, action_kind, state, active_action_id, target_ref, payload_json, \
                revision, created_at, updated_at \
         FROM personal_connector_reply_drafts \
         WHERE draft_id = ?1 AND owner = ?2 AND binding = ?3",
        params![draft_id, owner, binding],
        |r| {
            Ok(StoredDraftRow {
                draft_id: r.get(0)?,
                owner: r.get(1)?,
                bot_id: r.get(2)?,
                conversation_id: r.get(3)?,
                connection_id: r.get(4)?,
                service_kind: r.get(5)?,
                account_id: r.get(6)?,
                action_kind: r.get(7)?,
                state: r.get(8)?,
                active_action_id: r.get(9)?,
                target_ref: r.get(10)?,
                payload_json: r.get(11)?,
                revision: r.get(12)?,
                created_at: r.get(13)?,
                updated_at: r.get(14)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "reply_draft_not_found",
        message: "Personal reply draft not found".into(),
    })
}

pub(super) fn sync_draft_with_action_on_tx(
    tx: &Connection,
    action_id: &str,
    action_state: &str,
    now: i64,
) -> Result<(), DbError> {
    if !crate::write_sessions::table_exists_on_conn(tx, "personal_connector_reply_drafts")? {
        return Ok(());
    }
    if action_state == "succeeded" {
        tx.execute(
            "UPDATE personal_connector_reply_drafts \
             SET state = 'sent', payload_json = NULL, updated_at = ?2 \
             WHERE active_action_id = ?1 AND state IN ('draft', 'approval_pending')",
            params![action_id, now],
        )?;
    } else if matches!(
        action_state,
        "rejected" | "expired" | "revoked" | "failed_confirmed"
    ) {
        tx.execute(
            "UPDATE personal_connector_reply_drafts \
             SET state = 'draft', active_action_id = NULL, updated_at = ?2 \
             WHERE active_action_id = ?1 AND state = 'approval_pending'",
            params![action_id, now],
        )?;
    }
    Ok(())
}

fn guard_active_action_before_draft_mutation(
    tx: &Connection,
    rec: &StoredDraftRow,
    now: i64,
) -> Result<(), DbError> {
    let Some(ref active_action_id) = rec.active_action_id else {
        return Ok(());
    };
    let action_state: Option<String> = tx
        .query_row(
            "SELECT state FROM personal_action_approvals WHERE action_id = ?1",
            [active_action_id],
            |r| r.get(0),
        )
        .optional()?;
    match action_state.as_deref() {
        Some("succeeded") => {
            sync_draft_with_action_on_tx(tx, active_action_id, "succeeded", now)?;
            Err(DbError::Conflict {
                code: "draft_already_sent",
                message: "Reply draft has already been sent".into(),
            })
        }
        Some("claimed" | "outcome_uncertain") => Err(DbError::Conflict {
            code: "draft_send_in_flight_or_uncertain",
            message:
                "Cannot modify, cancel, or resend draft while delivery is in flight or outcome is uncertain; reconcile first"
                    .into(),
        }),
        _ => Ok(()),
    }
}

impl DeskDb {
    pub fn personal_reply_draft_available(&self, server: &WorkflowServer) -> Result<bool, DbError> {
        Ok(self.personal_connector_available(server)? || self.personal_action_available(server)?)
    }

    pub fn create_personal_reply_draft(
        &self,
        input: CreatePersonalReplyDraftInput,
    ) -> Result<PersonalReplyDraftSummary, DbError> {
        check_reply_action_kind(input.action_kind)?;
        let normalized = normalize_action_payload(input.action_kind, input.raw_payload)?;
        let now = now_millis();
        let draft_id = format!("pa_draft_{}", new_uuid());
        self.with_write_tx(|tx| {
            let scope = check_live_draft_permission(
                tx,
                &input.owner,
                &input.connection_id,
                &input.bot_id,
                &input.conversation_id,
                input.action_kind,
            )?;
            validate_draft_target(&scope, input.action_kind, &normalized.canonical_value)?;
            tx.execute(
                "INSERT INTO personal_connector_reply_drafts \
                 (draft_id, owner, binding, bot_id, conversation_id, connection_id, service_kind, \
                  account_id, action_kind, state, active_action_id, target_ref, payload_json, \
                  revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'draft', NULL, ?10, ?11, 1, ?12, ?12)",
                params![
                    draft_id,
                    input.owner,
                    scope.binding,
                    input.bot_id,
                    input.conversation_id,
                    input.connection_id,
                    scope.service_kind,
                    scope.account_id,
                    input.action_kind.as_str(),
                    normalized.target_ref,
                    normalized.canonical_json,
                    now,
                ],
            )?;
            let row = load_draft_row(tx, &input.owner, &draft_id)?;
            Ok(row.to_summary())
        })
    }

    pub fn get_personal_reply_draft(
        &self,
        owner: &str,
        draft_id: &str,
    ) -> Result<PersonalReplyDraftSummary, DbError> {
        self.with_conn(|tx| {
            let row = load_draft_row(tx, owner, draft_id)?;
            Ok(row.to_summary())
        })
    }

    pub fn list_personal_reply_drafts(
        &self,
        owner: &str,
    ) -> Result<Vec<PersonalReplyDraftSummary>, DbError> {
        self.with_conn(|tx| {
            let binding = owner_binding(tx, owner)?;
            let mut stmt = tx.prepare(
                "SELECT draft_id FROM personal_connector_reply_drafts \
                 WHERE owner = ?1 AND binding = ?2 \
                 ORDER BY updated_at DESC, draft_id DESC LIMIT 100",
            )?;
            let ids: Vec<String> = stmt
                .query_map(params![owner, binding], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                out.push(load_draft_row(tx, owner, &id)?.to_summary());
            }
            Ok(out)
        })
    }

    pub fn edit_personal_reply_draft(
        &self,
        input: EditPersonalReplyDraftInput,
    ) -> Result<PersonalReplyDraftSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_draft_row(tx, &input.owner, &input.draft_id)?;
            if !matches!(rec.state.as_str(), "draft" | "approval_pending") {
                return Err(DbError::Conflict {
                    code: "draft_not_editable",
                    message: "Only active drafts can be edited".into(),
                });
            }
            guard_active_action_before_draft_mutation(tx, &rec, now)?;
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let normalized = normalize_action_payload(action_kind, input.raw_payload)?;
            let next_conn_id = input
                .connection_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&rec.connection_id)
                .to_string();
            let account_switched = next_conn_id != rec.connection_id;
            let scope = check_live_draft_permission(
                tx,
                &input.owner,
                &next_conn_id,
                &rec.bot_id,
                &rec.conversation_id,
                action_kind,
            )?;
            validate_draft_target(&scope, action_kind, &normalized.canonical_value)?;
            if let Some(ref old_action_id) = rec.active_action_id {
                let code = if account_switched {
                    "account_switched_reapproval_required"
                } else {
                    "draft_edited_reapproval_required"
                };
                void_personal_action_on_tx(
                    tx,
                    &input.owner,
                    &input.actor,
                    old_action_id,
                    "revoked",
                    code,
                    now,
                )?;
            }
            tx.execute(
                "UPDATE personal_connector_reply_drafts \
                 SET connection_id = ?2, account_id = ?3, state = 'draft', \
                     active_action_id = NULL, target_ref = ?4, payload_json = ?5, \
                     revision = revision + 1, updated_at = ?6 \
                 WHERE draft_id = ?1 AND state IN ('draft', 'approval_pending')",
                params![
                    rec.draft_id,
                    next_conn_id,
                    scope.account_id,
                    normalized.target_ref,
                    normalized.canonical_json,
                    now,
                ],
            )?;
            let updated = load_draft_row(tx, &input.owner, &rec.draft_id)?;
            Ok(updated.to_summary())
        })
    }

    pub fn cancel_personal_reply_draft(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        draft_id: &str,
    ) -> Result<PersonalReplyDraftSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_draft_row(tx, owner, draft_id)?;
            if !matches!(rec.state.as_str(), "draft" | "approval_pending") {
                return Err(DbError::Conflict {
                    code: "draft_not_cancellable",
                    message: format!("Cannot cancel draft in state '{}'", rec.state),
                });
            }
            guard_active_action_before_draft_mutation(tx, &rec, now)?;
            if let Some(ref old_action_id) = rec.active_action_id {
                void_personal_action_on_tx(
                    tx,
                    owner,
                    actor,
                    old_action_id,
                    "rejected",
                    "draft_cancelled",
                    now,
                )?;
            }
            tx.execute(
                "UPDATE personal_connector_reply_drafts \
                 SET state = 'cancelled', active_action_id = NULL, payload_json = NULL, \
                     updated_at = ?2 \
                 WHERE draft_id = ?1 AND state IN ('draft', 'approval_pending')",
                params![rec.draft_id, now],
            )?;
            let updated = load_draft_row(tx, owner, &rec.draft_id)?;
            Ok(updated.to_summary())
        })
    }

    pub fn request_personal_reply_draft_send(
        &self,
        input: RequestReplyDraftSendInput,
    ) -> Result<(PersonalReplyDraftSummary, PersonalActionSummary), DbError> {
        let device_scope = validate_device_scope(&input.device_scope)?;
        let now = now_millis();
        self.with_write_tx(|tx| {
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Global E-Stop is active".into(),
                });
            }
            let rec = load_draft_row(tx, &input.owner, &input.draft_id)?;
            if !matches!(rec.state.as_str(), "draft" | "approval_pending") {
                return Err(DbError::Conflict {
                    code: "draft_not_sendable",
                    message: format!("Cannot request send for draft in state '{}'", rec.state),
                });
            }
            guard_active_action_before_draft_mutation(tx, &rec, now)?;
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let raw_payload: Value = rec
                .payload_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .ok_or_else(|| DbError::Conflict {
                    code: "payload_unavailable",
                    message: "Draft payload is unavailable".into(),
                })?;
            if let Some(ref old_action_id) = rec.active_action_id {
                void_personal_action_on_tx(
                    tx,
                    &input.owner,
                    &input.actor,
                    old_action_id,
                    "revoked",
                    "superseded_by_new_send_request",
                    now,
                )?;
            }
            let action = propose_and_request_approval_on_tx(
                tx,
                ProposePersonalActionInput {
                    owner: input.owner.clone(),
                    actor: input.actor.clone(),
                    device_scope,
                    bot_id: rec.bot_id.clone(),
                    conversation_id: rec.conversation_id.clone(),
                    connection_id: rec.connection_id.clone(),
                    action_kind,
                    raw_payload,
                    ttl_ms: input.ttl_ms,
                    confirm_repeat: input.confirm_repeat,
                },
            )?;
            tx.execute(
                "UPDATE personal_connector_reply_drafts \
                 SET state = 'approval_pending', active_action_id = ?2, updated_at = ?3 \
                 WHERE draft_id = ?1 AND state IN ('draft', 'approval_pending')",
                params![rec.draft_id, action.action_id, now],
            )?;
            let updated_draft = load_draft_row(tx, &input.owner, &rec.draft_id)?;
            Ok((updated_draft.to_summary(), action))
        })
    }
}
