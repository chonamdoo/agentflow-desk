use super::{LiveBrowserError, LiveBrowserResult, LiveCdpClient, SharedCdpState};
use crate::bot_chat_runner::visual_decision::{Choice, parse_choice};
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
        let frame = self.capture_frame_png().await?;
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
        let key = match choice {
            Choice::Left => "ArrowLeft",
            Choice::Right => "ArrowRight",
            Choice::Wait | Choice::Stop => {
                return Ok(
                    json!({"type":"decision.applied","observationId":ticket.id,"sent":false,"choice":choice}),
                );
            }
        };
        let frame = self.capture_frame_png().await?;
        if <[u8; 32]>::from(Sha256::digest(frame.data.as_bytes())) != ticket.digest {
            return Err(stale());
        }
        let (down, down_ack) = tokio::sync::oneshot::channel();
        let (up, up_ack) = tokio::sync::oneshot::channel();
        {
            let mut state = self.shared.lock().await;
            ticket.check(&state)?;
            let permits = self.commands.try_reserve_many(2).map_err(|_| stale())?;
            state.decision_epoch += 1;
            for (permit, (event, reply)) in permits.zip([("rawKeyDown", down), ("keyUp", up)]) {
                permit.send(super::CdpCommand {
                    method: "Input.dispatchKeyEvent",
                    params: json!({"type":event,"key":key,"code":key}),
                    session: Some(ticket.session.clone()),
                    reply,
                });
            }
        }
        tokio::time::timeout(super::CDP_TIMEOUT, async {
            for ack in [down_ack, up_ack] {
                ack.await
                    .map_err(|_| LiveBrowserError::gateway("Key delivery unconfirmed"))??;
            }
            Ok::<_, LiveBrowserError>(())
        })
        .await
        .map_err(|_| LiveBrowserError::timeout("Key delivery unconfirmed"))??;
        Ok(json!({"type":"decision.applied","observationId":ticket.id,"sent":true,"choice":choice}))
    }
}
