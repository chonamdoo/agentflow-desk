use super::{
    CdpCommand, CdpConnection, LiveBrowserError, LiveBrowserResult, LiveCdpClient, Message,
    SharedCdpState, parse_ws_json,
};
use crate::bot_chat_runner::visual_decision::{Choice, parse_choice};
use crate::features::browser_core::redaction::{
    has_active_sensitive_fields, has_sensitive_inputs_in_html,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

const VALID_FOR: Duration = Duration::from_secs(15);

pub(in crate::features::browser_live) struct Observation {
    id: String,
    client: Weak<LiveCdpClient>,
    epoch: u64,
    session: String,
    started: Instant,
    digest: [u8; 32],
}

fn stale() -> LiveBrowserError {
    LiveBrowserError::bad_request("stale_observation", "Observe the active tab again")
}

impl Observation {
    fn check(&self, state: &SharedCdpState) -> LiveBrowserResult<()> {
        if self.started.elapsed() >= VALID_FOR
            || self.epoch != state.decision_epoch
            || !state.dialogs.is_empty()
            || !state
                .tabs
                .iter()
                .any(|t| t.active && t.session_id == self.session)
        {
            return Err(stale());
        }
        Ok(())
    }
}

impl LiveCdpClient {
    async fn check_decision_page(&self) -> LiveBrowserResult<()> {
        let page = self.inspect_page().await?;
        if has_active_sensitive_fields(&page.sensitive_fields)
            || has_sensitive_inputs_in_html(&page.html)
        {
            return Err(LiveBrowserError::conflict(
                "sensitive_page",
                "Cannot use a sensitive page for a decision",
            ));
        }
        Ok(())
    }

    pub(in crate::features::browser_live) async fn observe_decision(
        self: &Arc<Self>,
    ) -> LiveBrowserResult<(Observation, Value)> {
        let mut observation = {
            let mut state = self.shared.lock().await;
            state.decision_epoch += 1;
            let tab = state.tabs.iter().find(|t| t.active).ok_or_else(stale)?;
            Observation {
                id: Uuid::new_v4().to_string(),
                client: Arc::downgrade(self),
                epoch: state.decision_epoch,
                session: tab.session_id.clone(),
                started: Instant::now(),
                digest: [0; 32],
            }
        };
        self.check_decision_page().await?;
        let frame = self.capture_frame_png().await?;
        self.check_decision_page().await?;
        observation.check(&*self.shared.lock().await)?;
        observation.digest = Sha256::digest(frame.data.as_bytes()).into();
        let result = json!({"type":"decision.observed","observationId":observation.id,
            "tabId":frame.tab_id,"mediaType":frame.media_type,"data":frame.data,
            "validForMs":VALID_FOR.saturating_sub(observation.started.elapsed()).as_millis()});
        Ok((observation, result))
    }

    pub(in crate::features::browser_live) async fn apply_decision(
        self: &Arc<Self>,
        pending: Option<Observation>,
        msg: &Value,
    ) -> LiveBrowserResult<Value> {
        let ticket = pending
            .filter(|o| msg["observationId"] == o.id && o.client.ptr_eq(&Arc::downgrade(self)))
            .ok_or_else(stale)?;
        ticket.check(&*self.shared.lock().await)?;
        let choice = parse_choice(msg["answer"].as_str().unwrap_or_default()).ok_or_else(|| {
            LiveBrowserError::bad_request("invalid_visual_decision", "Expected one complete answer")
        })?;
        let (key, code) = match choice {
            Choice::Left => ("ArrowLeft", 37),
            Choice::Right => ("ArrowRight", 39),
            Choice::Wait | Choice::Stop => {
                return Ok(
                    json!({"type":"decision.applied","observationId":ticket.id,"sent":false,"choice":choice}),
                );
            }
        };
        self.check_decision_page().await?;
        let id = ticket.id.clone();
        let (reply, ack) = tokio::sync::oneshot::channel();
        self.commands
            .try_send(CdpCommand {
                method: "Page.captureScreenshot",
                params: json!({"format":"png"}),
                session: Some(ticket.session.clone()),
                decision: Some(KeyDecision { ticket, key, code }),
                reply,
            })
            .map_err(|_| stale())?;
        ack.await
            .map_err(|_| LiveBrowserError::gateway("Key delivery unconfirmed"))??;
        Ok(json!({"type":"decision.applied","observationId":id,"sent":true,"choice":choice}))
    }
}

pub(super) struct KeyDecision {
    ticket: Observation,
    key: &'static str,
    code: u8,
}

impl CdpConnection {
    pub(super) async fn execute(&mut self, command: &CdpCommand) -> LiveBrowserResult<Value> {
        if let Some(decision) = &command.decision {
            decision.ticket.check(&*self.shared.lock().await)?;
        }
        let frame = tokio::time::timeout(super::CDP_TIMEOUT, self.exchange(command))
            .await
            .map_err(|_| LiveBrowserError::timeout("Browser command timed out"))??;
        let Some(decision) = &command.decision else {
            return Ok(frame);
        };
        let ticket = &decision.ticket;
        let data = frame["result"]["data"].as_str().ok_or_else(stale)?;
        if <[u8; 32]>::from(Sha256::digest(data.as_bytes())) != ticket.digest {
            return Err(stale());
        }
        {
            let mut state = self.shared.lock().await;
            ticket.check(&state)?;
            if command.reply.is_closed() {
                return Err(stale());
            }
            state.decision_epoch += 1;
        }
        let down_id = self.sequence + 1;
        let up_id = self.sequence + 2;
        self.sequence = up_id;
        let event = |id: u64, kind: &str| {
            let request = json!({
                "id":id,"method":"Input.dispatchKeyEvent","sessionId":ticket.session,
                "params":{"type":kind,"key":decision.key,"code":decision.key,
                    "windowsVirtualKeyCode":decision.code,"nativeVirtualKeyCode":decision.code}
            });
            Message::Text(request.to_string().into())
        };
        let down = self.send_key(event(down_id, "rawKeyDown")).await;
        let up = self.send_key(event(up_id, "keyUp")).await;
        down?;
        up?;
        tokio::time::timeout(
            super::CDP_TIMEOUT,
            self.key_acknowledgements([Some(down_id), Some(up_id)]),
        )
        .await
        .map_err(|_| LiveBrowserError::timeout("Key delivery unconfirmed"))?
    }

    async fn send_key(&mut self, message: Message) -> LiveBrowserResult<()> {
        tokio::time::timeout(super::CDP_TIMEOUT, self.socket.send(message))
            .await
            .map_err(|_| LiveBrowserError::timeout("Key delivery unconfirmed"))?
            .map_err(|_| LiveBrowserError::gateway("Key delivery unconfirmed"))
    }

    async fn key_acknowledgements(
        &mut self,
        mut pending: [Option<u64>; 2],
    ) -> LiveBrowserResult<Value> {
        let mut failed = false;
        while pending.iter().any(Option::is_some) {
            let value = parse_ws_json(self.socket.next().await)?;
            if let Some(id) = value["id"].as_u64()
                && let Some(slot) = pending.iter_mut().find(|slot| **slot == Some(id))
            {
                *slot = None;
                failed |= value.get("result").is_none();
            } else {
                self.handle_event(&value).await;
            }
        }
        Ok(if failed {
            Value::Null
        } else {
            json!({"result":{}})
        })
    }
}
