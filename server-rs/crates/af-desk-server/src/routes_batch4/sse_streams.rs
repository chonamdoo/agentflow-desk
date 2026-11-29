use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONNECTION, CONTENT_TYPE};
use http::{Response, StatusCode};
use hyper::body::{Body, Frame};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::config::HostMode;
use crate::http1::{BoxBody, BoxBodyError};
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_batch4::{Batch4HttpContext, Batch4HttpOutcome};
use crate::routes_wave0::{HostRuntimeState, json_error_opts};

struct SseStreamBody {
    rx: mpsc::Receiver<Bytes>,
}

impl Body for SseStreamBody {
    type Data = Bytes;
    type Error = BoxBodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxBodyError>>> {
        match Pin::new(&mut self.rx).poll_recv(cx) {
            Poll::Ready(Some(chunk)) => Poll::Ready(Some(Ok(Frame::data(chunk)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

fn format_sse_event(id: Option<i64>, event: Option<&str>, data: &Value) -> Bytes {
    let mut out = String::new();
    if let Some(eid) = id {
        out.push_str(&format!("id: {eid}\n"));
    }
    if let Some(ev) = event {
        out.push_str(&format!("event: {ev}\n"));
    }
    let payload = serde_json::to_string(data).unwrap_or_else(|_| "{}".to_string());
    out.push_str(&format!("data: {payload}\n\n"));
    Bytes::from(out)
}

fn build_sse_response(rx: mpsc::Receiver<Bytes>) -> Batch4HttpOutcome {
    let body = BoxBody::new(SseStreamBody { rx });
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(CACHE_CONTROL, "no-cache, no-transform")
        .header(CONNECTION, "keep-alive")
        .header("x-accel-buffering", "no")
        .body(body)
        .unwrap_or_else(|_| Response::new(BoxBody::default()));
    Batch4HttpOutcome::Streaming(resp)
}

fn parse_once_and_after_seq(ctx: &Batch4HttpContext<'_>) -> (bool, i64) {
    let q = parse_query_map(ctx.raw_query);
    let once = q
        .get("once")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let q_seq = q
        .get("afterSeq")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    let hdr_seq = ctx
        .headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    (once, q_seq.max(hdr_seq))
}

pub async fn handle_ag_ui_stream(bot_id: &str, ctx: &Batch4HttpContext<'_>) -> Batch4HttpOutcome {
    let bid = bot_id.to_string();
    let bot_res = run_db(ctx.db, move |db| db.get_bot(&bid)).await;
    let bot = match bot_res {
        Ok(b) => b,
        Err(err) => {
            let dummy_host = HostRuntimeState::new(HostMode::Normal);
            let b1 = Batch1Context {
                db: ctx.db,
                data_dir: std::path::Path::new("."),
                version: ctx.version,
                started_at: std::time::Instant::now(),
                host_state: &dummy_host,
                model_discovery: None,
                csp_host: ctx.csp_host,
                skip_csp: ctx.skip_csp,
                host_mode: HostMode::Normal,
                raw_query: ctx.raw_query,
            };
            return Batch4HttpOutcome::Buffered(db_error_response(err, &b1));
        }
    };

    let (once, after_seq) = parse_once_and_after_seq(ctx);
    let bid_replay = bot_id.to_string();
    let replay = run_db(ctx.db, move |db| {
        db.list_bot_run_events_after(&bid_replay, after_seq)
    })
    .await
    .unwrap_or_default();

    let (tx, rx) = mpsc::channel::<Bytes>(32);
    let realtime = Arc::clone(ctx.realtime);
    let target_bot = bot_id.to_string();

    tokio::spawn(async move {
        let snap = json!({
            "type": "STATE_SNAPSHOT",
            "snapshot": {
                "bot": bot,
                "afterSeq": after_seq
            }
        });
        if tx
            .send(format_sse_event(
                Some(after_seq),
                Some("STATE_SNAPSHOT"),
                &snap,
            ))
            .await
            .is_err()
        {
            return;
        }
        for ev in replay {
            let seq = ev.get("seq").and_then(Value::as_i64);
            let ev_type = ev.get("type").and_then(Value::as_str).unwrap_or("CUSTOM");
            if tx
                .send(format_sse_event(seq, Some(ev_type), &ev))
                .await
                .is_err()
            {
                return;
            }
        }
        if once {
            return;
        }

        let mut b_rx = realtime.subscribe();
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if tx.send(Bytes::from_static(b": heartbeat\n\n")).await.is_err() {
                        break;
                    }
                }
                msg = b_rx.recv() => {
                    match msg {
                        Ok(ev) => {
                            if ev.bot_id.as_deref() == Some(target_bot.as_str()) {
                                let frame = json!({
                                    "type": "CUSTOM",
                                    "name": ev.event_type,
                                    "value": ev.payload
                                });
                                if tx.send(format_sse_event(Some(ev.seq), Some("CUSTOM"), &frame)).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    build_sse_response(rx)
}

pub async fn handle_computer_stream(
    bot_id: &str,
    ctx: &Batch4HttpContext<'_>,
) -> Batch4HttpOutcome {
    let bid = bot_id.to_string();
    let bot_check = run_db(ctx.db, move |db| db.get_bot(&bid)).await;
    if bot_check.is_err() {
        return Batch4HttpOutcome::Buffered(json_error_opts(
            StatusCode::NOT_FOUND,
            "bot_not_found",
            &format!("Bot {bot_id} not found"),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    let (once, _) = parse_once_and_after_seq(ctx);
    let (tx, rx) = mpsc::channel::<Bytes>(32);
    let realtime = Arc::clone(ctx.realtime);
    let target_bot = bot_id.to_string();

    tokio::spawn(async move {
        let initial = json!({
            "type": "status",
            "botId": target_bot,
            "computerState": "idle",
            "estop": false
        });
        if tx
            .send(format_sse_event(None, Some("status"), &initial))
            .await
            .is_err()
        {
            return;
        }
        if once {
            return;
        }

        let mut b_rx = realtime.subscribe();
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if tx.send(Bytes::from_static(b": heartbeat\n\n")).await.is_err() {
                        break;
                    }
                }
                msg = b_rx.recv() => {
                    match msg {
                        Ok(ev) => {
                            if ev.bot_id.as_deref() == Some(target_bot.as_str())
                                && tx.send(format_sse_event(Some(ev.seq), Some("status"), &ev.payload)).await.is_err()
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
    });

    build_sse_response(rx)
}
