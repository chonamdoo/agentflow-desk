use std::sync::Arc;

use af_desk_db::DeskDb;
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::routes_batch1::run_db;
use crate::routes_batch4::Batch4State;

pub async fn serve_socket(
    path: String,
    upgraded: Upgraded,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    server_version: String,
) {
    let mut ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
    match path.as_str() {
        "/ws" => run_main_ws(&mut ws, db, realtime, server_version).await,
        "/ws/pty" => run_pty_ws(&mut ws).await,
        "/ws/browser" => run_browser_relay_ws(&mut ws, realtime, false).await,
        "/ws/browser-host" => run_browser_relay_ws(&mut ws, realtime, true).await,
        _ => {
            let _ = ws.close(None).await;
        }
    }
}

async fn run_main_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    server_version: String,
) {
    let head_seq = run_db(&db, |d| d.head_seq()).await.unwrap_or(0);
    let welcome = json!({
        "type": "hello",
        "protocolVersion": 1,
        "serverVersion": server_version,
        "seq": head_seq
    });
    if ws
        .send(Message::Text(welcome.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let mut cursor_seq = head_seq;
    let mut db_rx = realtime.db_notify_tx.subscribe();
    loop {
        tokio::select! {
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        let parsed = serde_json::from_str::<Value>(&txt).unwrap_or(Value::Null);
                        let msg_type = parsed.get("type").and_then(Value::as_str).unwrap_or("");
                        if msg_type == "ping" {
                            let ping_id = parsed.get("id").and_then(Value::as_str).unwrap_or("");
                            let pong = json!({ "type": "pong", "id": ping_id, "seq": cursor_seq });
                            if ws.send(Message::Text(pong.to_string().into())).await.is_err() {
                                break;
                            }
                        } else if msg_type == "subscribe" {
                            let from_seq = parsed
                                .get("fromSeq")
                                .and_then(Value::as_i64)
                                .unwrap_or(head_seq)
                                .max(0);
                            cursor_seq = from_seq;
                            let events = run_db(&db, move |d| d.list_events_after(from_seq, 500))
                                .await
                                .unwrap_or_default();
                            if let Some(last) = events.last() {
                                cursor_seq = last.seq;
                                let frame = json!({
                                    "type": "events",
                                    "events": events
                                });
                                if ws.send(Message::Text(frame.to_string().into())).await.is_err() {
                                    break;
                                }
                            }
                        } else if msg_type == "snapshot" {
                            let seq_now = run_db(&db, |d| d.head_seq()).await.unwrap_or(cursor_seq);
                            let snap = json!({ "type": "snapshot", "seq": seq_now });
                            if ws.send(Message::Text(snap.to_string().into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        if ws.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
            ev = db_rx.recv() => {
                match ev {
                    Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let since = cursor_seq;
                        let events = run_db(&db, move |d| d.list_events_after(since, 500))
                            .await
                            .unwrap_or_default();
                        if let Some(last) = events.last() {
                            cursor_seq = last.seq;
                            let frame = json!({
                                "type": "events",
                                "events": events
                            });
                            if ws.send(Message::Text(frame.to_string().into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn run_pty_ws(ws: &mut WebSocketStream<TokioIo<Upgraded>>) {
    let ready = json!({ "type": "pty.ready", "cols": 80, "rows": 24 });
    if ws
        .send(Message::Text(ready.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    while let Some(msg) = ws.next().await {
        match msg {
            Ok(Message::Text(txt)) => {
                let val = serde_json::from_str::<Value>(&txt).unwrap_or(Value::Null);
                let kind = val.get("type").and_then(Value::as_str).unwrap_or("input");
                let reply = match kind {
                    "resize" => json!({
                        "type": "pty.resized",
                        "cols": val.get("cols").and_then(Value::as_u64).unwrap_or(80),
                        "rows": val.get("rows").and_then(Value::as_u64).unwrap_or(24)
                    }),
                    _ => json!({
                        "type": "pty.output",
                        "data": val.get("data").and_then(Value::as_str).unwrap_or(&txt)
                    }),
                };
                if ws
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            Ok(Message::Ping(data)) => {
                if ws.send(Message::Pong(data)).await.is_err() {
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }
}

async fn run_browser_relay_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    realtime: Arc<Batch4State>,
    is_host: bool,
) {
    let role = if is_host { "host" } else { "client" };
    let hello = json!({ "type": "browser.connected", "role": role });
    if ws
        .send(Message::Text(hello.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    let mut rx = realtime.browser_relay_tx.subscribe();
    loop {
        tokio::select! {
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        let envelope = json!({ "from": role, "message": serde_json::from_str::<Value>(&txt).unwrap_or(Value::String(txt.to_string())) });
                        let _ = realtime.browser_relay_tx.send(envelope.to_string());
                    }
                    Some(Ok(Message::Ping(data))) => {
                        if ws.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
            relayed = rx.recv() => {
                match relayed {
                    Ok(raw) => {
                        let parsed = serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null);
                        if parsed.get("from").and_then(Value::as_str) != Some(role)
                            && ws.send(Message::Text(raw.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}
