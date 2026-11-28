use std::sync::Arc;

use af_desk_db::DeskDb;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::routes_batch1::run_db;
use crate::routes_batch4::{Batch4HttpContext, Batch4State};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn handle_status(ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    match run_db(ctx.db, |db| db.list_runners()).await {
        Ok(runners) => json_response_opts(
            StatusCode::OK,
            &json!({ "runners": runners }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database_error",
            &err.to_string(),
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

pub async fn serve_runner_ws(upgraded: Upgraded, db: Arc<DeskDb>, realtime: Arc<Batch4State>) {
    let mut ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
    let mut active_runner_id = "home-runner".to_string();

    while let Some(incoming) = ws.next().await {
        match incoming {
            Ok(Message::Text(txt)) => {
                let msg = serde_json::from_str::<Value>(&txt).unwrap_or(Value::Null);
                let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
                match kind {
                    "welcome" => {
                        let id = msg
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("home-runner")
                            .to_string();
                        let rid = msg
                            .get("runnerId")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .unwrap_or_else(|| id.clone());
                        let backend = msg
                            .get("backend")
                            .and_then(Value::as_str)
                            .unwrap_or("local")
                            .to_string();
                        let is_home = msg.get("isHome").and_then(Value::as_bool).unwrap_or(true);
                        let version = msg
                            .get("version")
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        active_runner_id = rid.clone();
                        let db_id = id.clone();
                        let db_rid = rid.clone();
                        let _ = run_db(&db, move |d| {
                            d.upsert_runner(
                                &db_id,
                                &backend,
                                is_home,
                                Some(&db_rid),
                                "ready",
                                version.as_deref(),
                            )
                        })
                        .await;
                        realtime.publish_event(
                            0,
                            "runner.welcome",
                            None,
                            None,
                            json!({ "id": id, "runnerId": rid, "state": "ready" }),
                        );
                        realtime.notify_db_changed();
                        let ack = json!({ "type": "welcome_ack", "runnerId": active_runner_id });
                        if ws
                            .send(Message::Text(ack.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    "heartbeat" => {
                        let rid = msg
                            .get("runnerId")
                            .and_then(Value::as_str)
                            .unwrap_or(&active_runner_id)
                            .to_string();
                        let _ = run_db(&db, move |d| d.touch_runner_heartbeat(&rid, Some("ready")))
                            .await;
                        let pong = json!({ "type": "heartbeat_ack" });
                        if ws
                            .send(Message::Text(pong.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    "ack" => {
                        let rid = msg
                            .get("runnerId")
                            .and_then(Value::as_str)
                            .unwrap_or(&active_runner_id)
                            .to_string();
                        let seq = msg.get("seq").and_then(Value::as_i64).unwrap_or(0);
                        let _ = run_db(&db, move |d| d.update_runner_ack(&rid, seq)).await;
                        let reply = json!({ "type": "ack_recorded", "seq": seq });
                        if ws
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ => {
                        realtime.publish_event(0, "runner.event", None, None, msg);
                    }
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
