use crate::DeskClient;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

fn active(msg: &Value) -> Result<&str, &'static str> {
    if msg["engine"] != "runner" {
        return Err("not_runner");
    }
    msg["tabs"]
        .as_array()
        .and_then(|tabs| tabs.iter().find(|t| t["active"] == true))
        .and_then(|tab| tab["tabId"].as_str())
        .filter(|id| !id.is_empty())
        .ok_or("missing_tab")
}

fn prediction(msg: &Value) -> Result<(&str, &str), &'static str> {
    let time = |key: &str| msg["video"][key].as_f64().ok_or("missing_frame");
    let span = time("to")? - time("from")?;
    if msg["mediaType"] != "image/jpeg"
        || !(0.049..=1.5).contains(&span)
        || !(0.0..2200.0).contains(&time("ageMs")?)
        || msg["validForMs"].as_u64().unwrap_or(0) == 0
    {
        return Err("expired_frame");
    }
    let choice = msg["prediction"]
        .as_str()
        .filter(|v| matches!(*v, "jab" | "cross" | "block" | "wait" | "stop"))
        .ok_or("invalid_move")?;
    let id = msg["observationId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("missing_observation")?;
    Ok((id, choice))
}

impl DeskClient {
    pub async fn play_live_game(
        &self,
        session: &str,
        mut progress: impl FnMut(Value) + Send,
    ) -> Result<usize, &'static str> {
        if self.config().is_remote_attach()
            || session.is_empty()
            || session.len() > 128
            || !session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        {
            return Err("invalid_target");
        }
        let path = format!("/ws/browser?sessionId={session}");
        let req = self
            .build_ws_request(&path)
            .map_err(|_| "connection_unavailable")?;
        let cycle = self.gate().connection_cycle();
        let check = || {
            if self.is_session_revoked() || self.gate().connection_cycle() != cycle {
                Err("connection_changed")
            } else {
                Ok(())
            }
        };
        let play = async {
            let (mut ws, _) = connect_async(req).await.map_err(|_| "connection_failed")?;
            let mut tab = None;
            let mut pending = None;
            let mut sent = 0;
            let mut steps = 0;
            while let Some(message) = ws.next().await {
                check()?;
                let Message::Text(raw) = message.map_err(|_| "connection_lost")? else {
                    continue;
                };
                let msg: Value = serde_json::from_str(&raw).map_err(|_| "invalid_message")?;
                match msg["type"].as_str() {
                    Some("state")
                        if tab.is_none() && msg["open"] == true && msg["watching"] == true =>
                    {
                        tab = Some(active(&msg)?.to_owned());
                    }
                    Some("state")
                        if msg["open"] == true
                            && msg["watching"] == true
                            && tab.as_deref() == Some(active(&msg)?) =>
                    {
                        continue;
                    }
                    Some("tabs") if tab.as_deref() == Some(active(&msg)?) => continue,
                    Some("tabs" | "state") => return Err("target_changed"),
                    Some("dialogs") if msg["dialogs"].as_array().is_none_or(|d| !d.is_empty()) => {
                        return Err("dialog");
                    }
                    Some("error") if msg["code"] == "game_inactive" && sent > 0 => return Ok(sent),
                    Some("error") => {
                        return Err(match msg["code"].as_str() {
                            Some("game_inactive") => "game_inactive",
                            Some("game_unavailable") => "game_unavailable",
                            Some("video_unavailable") => "video_unavailable",
                            Some("stale_observation") => "stale_observation",
                            Some("local_model_unavailable") => "local_model_unavailable",
                            _ => "decision_failed",
                        });
                    }
                    Some("decision.observed") => {
                        if pending.is_some()
                            || tab.is_none()
                            || tab.as_deref() != msg["tabId"].as_str()
                        {
                            return Err("target_changed");
                        }
                        let (id, choice) = prediction(&msg)?;
                        let command = json!({"type":"decision.apply","observationId":id,"answer":json!({"choice":choice}).to_string()});
                        check()?;
                        ws.send(Message::text(command.to_string()))
                            .await
                            .map_err(|_| "delivery_unknown")?;
                        pending = Some((id.to_owned(), choice.to_owned(), msg["video"].clone()));
                        continue;
                    }
                    Some("decision.applied") => {
                        let (id, choice, video) = pending.take().ok_or("unexpected_receipt")?;
                        let pressed = !matches!(choice.as_str(), "stop" | "wait");
                        if msg["observationId"] != id
                            || msg["choice"] != choice
                            || msg["sent"] != pressed
                        {
                            return Err("invalid_receipt");
                        }
                        steps += 1;
                        sent += usize::from(pressed);
                        progress(json!({"step":steps,"choice":choice,"video":video,"sent":sent}));
                        if steps >= 8 || choice == "stop" {
                            return Ok(sent);
                        }
                    }
                    _ => continue,
                }
                check()?;
                ws.send(Message::text(
                    r#"{"type":"decision.observe","game":"live"}"#,
                ))
                .await
                .map_err(|_| "connection_lost")?;
            }
            Err("connection_lost")
        };
        tokio::time::timeout(Duration::from_secs(60), play)
            .await
            .map_err(|_| "timeout")?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn live_sequence_ends_at_eight_or_stop_and_checks_the_receipt() {
        for (choice, steps, expected) in [
            ("jab", 8, Ok(8)),
            ("stop", 1, Ok(0)),
            ("cross", 1, Err("invalid_receipt")),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let config = crate::DeskConfig::new(
                format!("http://{}", listener.local_addr().unwrap()),
                "test",
            )
            .unwrap();
            let client = DeskClient::new(config).unwrap();
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                let state = json!({"type":"state","open":true,"watching":true,"engine":"runner","tabs":[{"tabId":"t1","active":true}]});
                ws.send(Message::text(state.to_string())).await.unwrap();
                for step in 1..=steps {
                    let next = ws.next().await.unwrap().unwrap().into_text().unwrap();
                    assert_eq!(
                        serde_json::from_str::<Value>(&next).unwrap(),
                        json!({"type":"decision.observe","game":"live"})
                    );
                    ws.send(Message::text(state.to_string())).await.unwrap();
                    let observation = json!({"type":"decision.observed","tabId":"t1","observationId":step.to_string(),"mediaType":"image/jpeg","prediction":choice,"video":{"from":step,"to":step as f64+0.4,"ageMs":111},"validForMs":2089});
                    ws.send(Message::text(observation.to_string()))
                        .await
                        .unwrap();
                    let apply = ws.next().await.unwrap().unwrap().into_text().unwrap();
                    let applied: Value = serde_json::from_str(&apply).unwrap();
                    assert_eq!(applied["observationId"], step.to_string());
                    assert_eq!(applied["answer"], json!({"choice":choice}).to_string());
                    let ack = json!({"type":"decision.applied","observationId":step.to_string(),"choice":choice,"sent":choice=="jab"});
                    ws.send(Message::text(ack.to_string())).await.unwrap();
                }
            });
            let mut seen = 0;
            assert_eq!(
                client.play_live_game("match", |_| seen += 1).await,
                expected
            );
            assert_eq!(seen, if expected.is_ok() { steps } else { 0 });
            server.await.unwrap();
        }
    }

    #[test]
    fn heartbeat_preserves_the_same_session_gate() {
        let gate = crate::SessionGate::open();
        assert!(gate.same_connection(&gate.clone()));
        assert!(!gate.same_connection(&crate::SessionGate::open()));
    }

    #[test]
    fn rejects_outdated_video_and_unknown_inputs() {
        let base = json!({"video":{"from":1.0,"to":1.2,"ageMs":610},"validForMs":1590,"prediction":"cross","observationId":"one","mediaType":"image/jpeg"});
        assert_eq!(prediction(&base), Ok(("one", "cross")));
        for (key, value) in [
            ("prediction", json!("Escape")),
            ("validForMs", json!(0)),
            ("video", json!({"from":1,"to":1,"ageMs":1})),
            ("video", json!({"from":1,"to":2,"ageMs":2200})),
        ] {
            let mut changed = base.clone();
            changed[key] = value;
            assert!(prediction(&changed).is_err());
        }
    }
}
