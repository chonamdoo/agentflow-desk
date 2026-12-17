use super::boxing::{self, Move};
use super::{
    CdpCommand, CdpConnection, LiveBrowserError, LiveBrowserResult, LiveCdpClient, Message,
    SharedCdpState, parse_ws_json,
};
use crate::features::browser_core::redaction::{
    has_active_sensitive_fields, has_sensitive_inputs_in_html,
};
use crate::visual_choice::{Choice, parse_choice};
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
    freshness: Duration,
    digest: [u8; 32],
    game: Option<String>,
    prediction: Option<Move>,
}

#[derive(Default)]
pub(in crate::features::browser_live) struct Round {
    next_epoch: Option<u64>,
    client: Weak<LiveCdpClient>,
    steps: u8,
}
impl Round {
    pub(in crate::features::browser_live) fn confirm(&mut self, result: &Value) {
        if result["sent"] == true
            && let Some(next) = self.next_epoch.as_mut()
        {
            *next += 1
        }
        if result["choice"] == "stop" {
            self.steps = 8
        }
    }
    fn advance(
        &mut self,
        weak: Weak<LiveCdpClient>,
        epoch: u64,
        prepare: bool,
    ) -> LiveBrowserResult<()> {
        if prepare && self.next_epoch.is_some() {
            return Err(stale());
        }
        if self.steps >= 8
            || self
                .next_epoch
                .is_some_and(|expected| expected != epoch || !self.client.ptr_eq(&weak))
        {
            return Err(stale());
        }
        self.steps += u8::from(!prepare);
        self.next_epoch = Some(epoch + 1);
        self.client = weak;
        Ok(())
    }
}
fn guard_game() -> Value {
    let area = std::env::var("AFDESK_BOXING_ACTIVE_ID").unwrap_or_else(|_| "gameScreen".to_owned());
    let id = json!(area);
    let expression = format!(
        "(() => {{ const arena=document.getElementById({id}); if (!arena?.checkVisibility({{opacityProperty:true,visibilityProperty:true}})) return false; return document.readyState === 'complete' && !document.querySelector('input,textarea,select,iframe,[contenteditable]') && document.activeElement === document.body ? location.href : null; }})()"
    );
    json!({"expression":expression,"returnByValue":true})
}
fn remaining_ms(budget: Duration, elapsed: Duration) -> LiveBrowserResult<u128> {
    let ms = budget.saturating_sub(elapsed).as_millis();
    if ms == 0 {
        return Err(stale());
    }
    Ok(ms)
}

fn stale() -> LiveBrowserError {
    LiveBrowserError::bad_request("stale_observation", "Observe the active tab again")
}

impl Observation {
    fn check(&self, state: &SharedCdpState) -> LiveBrowserResult<()> {
        if self.started.elapsed() >= self.freshness
            || self.epoch != state.decision_epoch
            || !state.dialogs.is_empty()
            || !state.tabs.iter().any(|t| {
                t.active
                    && t.session_id == self.session
                    && self.game.as_ref().is_none_or(|url| t.url == *url)
            })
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
        mode: Option<&str>,
        previous: Option<Move>,
        round: &mut Round,
    ) -> LiveBrowserResult<(Observation, Value)> {
        let mut observation = {
            let mut state = self.shared.lock().await;
            if mode.is_some() {
                round.advance(
                    Arc::downgrade(self),
                    state.decision_epoch,
                    mode == Some("prepare"),
                )?;
            }
            state.decision_epoch += 1;
            let tab = state.tabs.iter().find(|t| t.active).ok_or_else(stale)?;
            Observation {
                id: Uuid::new_v4().to_string(),
                client: Arc::downgrade(self),
                epoch: state.decision_epoch,
                session: tab.session_id.clone(),
                started: Instant::now(),
                freshness: VALID_FOR,
                digest: [0; 32],
                prediction: None,
                game: match mode {
                    Some("local" | "plan" | "prepare" | "live") if boxing::enabled(&tab.url) => {
                        Some(tab.url.clone())
                    }
                    None => None,
                    _ => {
                        return Err(LiveBrowserError::conflict(
                            "game_unavailable",
                            "Expected the configured loopback game",
                        ));
                    }
                },
            }
        };
        self.check_decision_page().await?;
        if let Some(game) = &observation.game {
            let guard = self
                .send(
                    "Runtime.evaluate",
                    guard_game(),
                    Some(observation.session.clone()),
                )
                .await?;
            if guard.pointer("/result/value") == Some(&Value::Bool(false)) {
                return Err(LiveBrowserError::conflict(
                    "game_inactive",
                    "The configured play area is not visible",
                ));
            }
            if guard.pointer("/result/value").and_then(Value::as_str) != Some(game.as_str()) {
                return Err(stale());
            }
        }
        let (prior, frame) = if mode == Some("live") {
            let tab = self
                .shared
                .lock()
                .await
                .tabs
                .iter()
                .find(|t| t.session_id == observation.session)
                .map(|t| t.tab_id.clone())
                .ok_or_else(stale)?;
            let permit = Arc::clone(&self.video_sampling).lock_owned().await;
            observation.check(&*self.shared.lock().await)?;
            let client = Arc::clone(self);
            let session = observation.session.clone();
            let (first, last) = tokio::spawn(async move {
                let _permit = permit;
                let visibility = |enabled: bool| {
                    client.send(
                        "Emulation.setFocusEmulationEnabled",
                        json!({"enabled":enabled}),
                        Some(session.clone()),
                    )
                };
                let pair = match visibility(true).await {
                    Ok(_) => boxing::sample(&client, &tab).await,
                    Err(e) => Err(e),
                };
                visibility(false).await?;
                pair
            })
            .await
            .map_err(|_| LiveBrowserError::gateway("Video sampling task failed"))??;
            let age = boxing::age(last.metadata.timestamp.ok_or_else(stale)?)?;
            observation.started = Instant::now().checked_sub(age).ok_or_else(stale)?;
            observation.freshness = Duration::from_millis(2200);
            (Some(first), last)
        } else {
            (None, self.capture_frame_png().await?)
        };
        self.check_decision_page().await?;
        observation.check(&*self.shared.lock().await)?;
        observation.digest = Sha256::digest(frame.data.as_bytes()).into();
        if matches!(mode, Some("local" | "live")) {
            let images: Vec<_> = prior.iter().chain(std::iter::once(&frame)).collect();
            let remaining = observation
                .freshness
                .saturating_sub(observation.started.elapsed());
            observation.prediction = Some(
                tokio::time::timeout(remaining, boxing::infer(&images, previous))
                    .await
                    .map_err(|_| stale())??,
            );
            observation.check(&*self.shared.lock().await)?;
        }
        let elapsed = observation.started.elapsed();
        let valid_for_ms = remaining_ms(observation.freshness, elapsed)?;
        let mut result = json!({"type":"decision.observed","observationId":observation.id,
            "tabId":frame.tab_id,"mediaType":frame.media_type,"data":frame.data,
            "validForMs":valid_for_ms});
        if let Some(first) = prior {
            result["video"] = json!({"from":first.metadata.timestamp,"to":frame.metadata.timestamp,"ageMs":elapsed.as_millis()});
        }
        if let Some(prediction) = observation.prediction {
            result["prediction"] = json!(prediction);
        }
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
        let raw = msg["answer"].as_str().unwrap_or_default();
        let invalid = || {
            LiveBrowserError::bad_request("invalid_visual_decision", "Expected one complete answer")
        };
        let (choice, event) = if ticket.game.is_some() {
            let action = boxing::parse(raw)
                .filter(|m| ticket.prediction.is_none_or(|expected| expected == *m))
                .ok_or_else(invalid)?;
            (
                json!(action),
                match action {
                    Move::Jab => Some(("a", "KeyA", 65)),
                    Move::Cross => Some(("d", "KeyD", 68)),
                    Move::Block => Some((" ", "Space", 32)),
                    Move::Wait | Move::Stop => None,
                },
            )
        } else {
            let action = parse_choice(raw).ok_or_else(invalid)?;
            (
                json!(action),
                match action {
                    Choice::Left => Some(("ArrowLeft", "ArrowLeft", 37)),
                    Choice::Right => Some(("ArrowRight", "ArrowRight", 39)),
                    Choice::Wait | Choice::Stop => None,
                },
            )
        };
        let Some((key, physical, code)) = event else {
            return Ok(
                json!({"type":"decision.applied","observationId":ticket.id,"sent":false,"choice":choice}),
            );
        };
        self.check_decision_page().await?;
        let (method, params) = if ticket.game.is_some() {
            ("Runtime.evaluate", guard_game())
        } else {
            ("Page.captureScreenshot", json!({"format":"png"}))
        };
        let id = ticket.id.clone();
        let (reply, ack) = tokio::sync::oneshot::channel();
        self.commands
            .try_send(CdpCommand {
                method,
                params,
                session: Some(ticket.session.clone()),
                decision: Some(KeyDecision {
                    ticket,
                    key,
                    physical,
                    code,
                }),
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
    physical: &'static str,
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
        if let Some(url) = &ticket.game {
            if frame
                .pointer("/result/result/value")
                .and_then(Value::as_str)
                != Some(url.as_str())
            {
                return Err(stale());
            }
        } else {
            let data = frame["result"]["data"].as_str().ok_or_else(stale)?;
            if <[u8; 32]>::from(Sha256::digest(data.as_bytes())) != ticket.digest {
                return Err(stale());
            }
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
                "params":{"type":kind,"key":decision.key,"code":decision.physical,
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

#[cfg(test)]
mod boxing_round_tests {
    use super::*;
    #[test]
    fn two_observations_cannot_share_an_epoch() {
        let mut round = Round::default();
        round.advance(Weak::new(), 0, true).unwrap();
        assert!(round.advance(Weak::new(), 1, true).is_err());
        for i in 0..8 {
            round.advance(Weak::new(), 1 + 2 * i, false).unwrap();
            round.confirm(&json!({"sent":true,"choice":"jab"}));
        }
        assert!(round.advance(Weak::new(), 17, false).is_err());
    }
    #[test]
    fn refuses_zero_or_submillisecond_validity() {
        let budget = Duration::from_millis(2200);
        assert_eq!(
            remaining_ms(budget, Duration::from_millis(2199)).unwrap(),
            1
        );
        assert!(remaining_ms(budget, Duration::from_micros(2199001)).is_err());
        assert!(remaining_ms(budget, budget).is_err());
    }

    #[test]
    fn foreign_input_and_stop_end_the_sequence() {
        let mut round = Round::default();
        round.advance(Weak::new(), 0, false).unwrap();
        round.confirm(&json!({"sent":false,"choice":"wait"}));
        assert!(round.advance(Weak::new(), 2, false).is_err());
        round.advance(Weak::new(), 1, false).unwrap();
        round.confirm(&json!({"sent":false,"choice":"stop"}));
        assert!(round.advance(Weak::new(), 2, false).is_err());
    }
}
