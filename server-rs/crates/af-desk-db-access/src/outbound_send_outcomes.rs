use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::connectors::{
    CreateOutboundSendApprovalInput, OutboundSendApprovalRecord, OutboundSendPreviewData,
    create_outbound_send_approval_on_tx,
};
use af_desk_db_core::DbError;
use af_desk_db_core::is_estop_on_conn;
use af_desk_db_core::{append_event_on_conn, now_millis, with_write_tx};

const CLOSED_BEFORE_SENDING: &str = "approval_closed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    Sent,
    NotSent,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboundSendDelivery {
    pub state: DeliveryState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_approval_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OutboundSendKey {
    pub approval_id: String,
    pub connector_id: String,
    pub bot_id: String,
    pub run_id: String,
}

#[derive(Debug, Clone)]
pub struct FailedOutboundSend {
    pub approval_id: String,
    pub connector_id: String,
    pub reason_code: String,
    pub reason: String,
    pub nothing_was_sent: bool,
    pub request_again: bool,
}

impl FailedOutboundSend {
    pub fn delivery(&self, retry_approval_id: Option<String>) -> OutboundSendDelivery {
        OutboundSendDelivery {
            state: if self.nothing_was_sent {
                DeliveryState::NotSent
            } else {
                DeliveryState::Unknown
            },
            effect_id: None,
            delivered_at: None,
            reason_code: Some(self.reason_code.clone()),
            reason: Some(self.reason.clone()),
            retry_approval_id,
        }
    }
}

fn request_again_on_tx(
    tx: &Connection,
    failed: &OutboundSendApprovalRecord,
) -> Result<Option<String>, DbError> {
    let bot_may_ask: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bots WHERE bot_id = ?1 AND state = 'active')",
        [&failed.bot_id],
        |r| r.get(0),
    )?;
    if !bot_may_ask || is_estop_on_conn(tx)? {
        return Ok(None);
    }
    let requested = create_outbound_send_approval_on_tx(
        tx,
        &CreateOutboundSendApprovalInput {
            bot_id: failed.bot_id.clone(),
            run_id: failed.run_id.clone(),
            action_id: None,
            action_class: failed.action_class.clone(),
            preview: OutboundSendPreviewData {
                connector_id: failed.connector_id.clone(),
                kind: failed.kind.clone(),
                account_label: failed.account_label.clone(),
                recipients_or_target: failed.recipients.clone(),
                subject: failed.subject.clone(),
                body_preview: failed.body_preview.clone(),
                attachment_count: failed.attachment_sha256s.len() as u64,
                attachment_sha256s: failed.attachment_sha256s.clone(),
                thread_id: failed.thread_id.clone(),
            },
            ttl_ms: None,
        },
    );
    match requested {
        Ok((approval, _)) => Ok(Some(approval.approval_id)),
        Err(
            DbError::NotFound { .. }
            | DbError::Forbidden { .. }
            | DbError::Conflict { .. }
            | DbError::InvalidInput { .. },
        ) => Ok(None),
        Err(err) => Err(err),
    }
}

fn recorded_delivery_on_conn(
    conn: &Connection,
    approval_id: &str,
    effect_id: String,
) -> Result<OutboundSendDelivery, DbError> {
    let recorded: Option<(String, String)> = conn
        .query_row(
            "SELECT type, payload FROM events \
             WHERE type IN ('connector.send_executed', 'connector.send_failed') \
             AND json_extract(payload, '$.approvalId') = ?1 \
             ORDER BY seq DESC LIMIT 1",
            [approval_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((event, raw)) = recorded else {
        return Ok(OutboundSendDelivery {
            state: DeliveryState::Unknown,
            effect_id: None,
            delivered_at: None,
            reason_code: Some("result_not_recorded".to_string()),
            reason: Some("Sending started, but its result was never recorded".to_string()),
            retry_approval_id: None,
        });
    };
    let payload = serde_json::from_str::<Value>(&raw)?;
    let text = |key: &str| payload[key].as_str().map(ToString::to_string);
    let sent = event == "connector.send_executed";
    Ok(OutboundSendDelivery {
        state: if sent {
            DeliveryState::Sent
        } else if payload["nothingWasSent"] == true {
            DeliveryState::NotSent
        } else {
            DeliveryState::Unknown
        },
        effect_id: sent.then_some(effect_id),
        delivered_at: text("deliveredAt"),
        reason_code: text("reasonCode"),
        reason: text("reason"),
        retry_approval_id: text("retryApprovalId"),
    })
}

impl crate::AccessDb<'_> {
    pub fn fail_outbound_send(
        &self,
        failed: &FailedOutboundSend,
    ) -> Result<OutboundSendDelivery, DbError> {
        let again = if failed.nothing_was_sent && failed.request_again {
            self.load_outbound_send_approval(&failed.approval_id)?
        } else {
            None
        };
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE outbound_send_approvals SET status = 'void' \
                     WHERE approval_id = ?1 AND connector_id = ?2 AND status = 'executed'",
                    params![failed.approval_id, failed.connector_id],
                )?;
                tx.execute(
                    "UPDATE external_connectors SET last_error = ?2, updated_at = ?3 \
                     WHERE id = ?1",
                    params![failed.connector_id, failed.reason, now],
                )?;
                let retry_approval_id = match &again {
                    Some(approval) => request_again_on_tx(tx, approval)?,
                    None => None,
                };
                append_event_on_conn(
                    tx,
                    None,
                    "connector.send_failed",
                    &json!({
                        "approvalId": failed.approval_id,
                        "connectorId": failed.connector_id,
                        "nothingWasSent": failed.nothing_was_sent,
                        "reasonCode": failed.reason_code,
                        "reason": failed.reason,
                        "retryApprovalId": retry_approval_id,
                    }),
                )?;
                Ok(failed.delivery(retry_approval_id))
            })
        })
    }

    pub fn started_outbound_send_delivery(
        &self,
        key: &OutboundSendKey,
    ) -> Result<Option<OutboundSendDelivery>, DbError> {
        Ok(self
            .closed_outbound_send_delivery(key)?
            .filter(|delivery| delivery.reason_code.as_deref() != Some(CLOSED_BEFORE_SENDING)))
    }

    pub fn closed_outbound_send_delivery(
        &self,
        key: &OutboundSendKey,
    ) -> Result<Option<OutboundSendDelivery>, DbError> {
        self.with_conn(|conn| {
            let effect_id: Option<Option<String>> = conn
                .query_row(
                    "SELECT o.effect_id FROM outbound_send_approvals o \
                     JOIN bot_approvals b ON b.approval_id = o.approval_id \
                     WHERE o.approval_id = ?1 AND o.connector_id = ?2 \
                     AND b.bot_id = ?3 AND b.run_id = ?4 \
                     AND (o.status != 'pending' OR b.status = 'consumed')",
                    params![key.approval_id, key.connector_id, key.bot_id, key.run_id],
                    |r| r.get(0),
                )
                .optional()?;
            match effect_id {
                None => Ok(None),
                Some(None) => Ok(Some(OutboundSendDelivery {
                    state: DeliveryState::NotSent,
                    effect_id: None,
                    delivered_at: None,
                    reason_code: Some(CLOSED_BEFORE_SENDING.to_string()),
                    reason: Some("The approval was closed before the message was sent".to_string()),
                    retry_approval_id: None,
                })),
                Some(Some(effect_id)) => {
                    recorded_delivery_on_conn(conn, &key.approval_id, effect_id).map(Some)
                }
            }
        })
    }

    pub fn outbound_send_owner(
        &self,
        approval_id: &str,
    ) -> Result<Option<(String, String)>, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT b.bot_id, o.connector_id FROM outbound_send_approvals o \
                     JOIN bot_approvals b ON b.approval_id = o.approval_id \
                     WHERE o.approval_id = ?1",
                    [approval_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
    }
}
